use lampas_core::ObjectId;
use lampas_model::metal as md;

use crate::file::{Capture, Error};

fn metal(message: impl Into<String>) -> Error {
    Error::Metal(message.into())
}

#[derive(Clone, Debug)]
pub struct MeshStageExtraction {
    pub plan: MeshStagePlan,
    pub mesh_bytes: Vec<u8>,
    pub object_bytes: Vec<u8>,
    pub meshlets: u64,
    pub object_groups: u64,
}

#[derive(Clone, Debug)]
pub struct MeshStagePlan {
    pub event: u32,
    pub pipeline: ObjectId,
    pub threadgroups: [u32; 3],
    pub source: String,
    pub mesh_output: lampas_shader::meshout::MeshOutput,
    pub object_output: Option<lampas_shader::meshout::TaskOutput>,
    pub mesh_buffer_index: u32,
    pub object_buffer_index: Option<u32>,
    pub mesh_buffer_bytes: u64,
    pub object_buffer_bytes: u64,
    pub meshlet_slots: u64,
    pub object_group_slots: u64,
}

#[derive(Clone, Debug)]
pub struct MeshStageScan {
    pub threadgroups: [u32; 3],
    pub threads_per_object: [u32; 3],
    pub threads_per_mesh: [u32; 3],
}

pub fn scan_mesh_draw(capture: &Capture, frame: u32, event: u32) -> Result<MeshStageScan, Error> {
    let frame_entry = capture.check_replayable(frame)?;
    if event == 0 {
        return Err(metal("Metal mesh shader capture event ids start at 1"));
    }
    let commands: Vec<&md::Command> = frame_entry.commands.iter().collect();
    let index = usize::try_from(event - 1)
        .ok()
        .filter(|index| *index < commands.len())
        .ok_or_else(|| metal(format!("Metal frame {frame} has no event {event}")))?;
    match commands[index] {
        md::Command::DrawMeshThreadgroups {
            threadgroups,
            threads_per_object,
            threads_per_mesh,
        } => Ok(MeshStageScan {
            threadgroups: *threadgroups,
            threads_per_object: *threads_per_object,
            threads_per_mesh: *threads_per_mesh,
        }),
        md::Command::DrawMeshThreads { .. } => Err(metal(format!(
            "Metal mesh shader capture of drawMeshThreads event {event} is not supported; capture a threadgroup dispatch"
        ))),
        md::Command::DrawMeshThreadgroupsIndirect { .. } => Err(metal(format!(
            "Metal mesh shader capture of indirect event {event} is not supported; capture a direct draw"
        ))),
        _ => Err(metal(format!(
            "Metal mesh shader capture requires a mesh threadgroup draw event, but event {event} is not one"
        ))),
    }
}

pub fn scan_mesh_pipeline(capture: &Capture, frame: u32, event: u32) -> Result<ObjectId, Error> {
    let frame_entry = capture.check_replayable(frame)?;
    let commands: Vec<&md::Command> = frame_entry.commands.iter().collect();
    let index = usize::try_from(event - 1)
        .ok()
        .filter(|index| *index < commands.len())
        .ok_or_else(|| metal(format!("Metal frame {frame} has no event {event}")))?;
    let mut pipeline = None;
    for command in &commands[..index] {
        match command {
            md::Command::BeginRenderPass(_) => {
                pipeline = None;
            }
            md::Command::SetRenderPipelineState(value) => {
                pipeline = *value;
            }
            _ => {}
        }
    }
    let pipeline = pipeline.ok_or_else(|| {
        metal(format!(
            "Metal mesh shader capture of event {event} has no bound render pipeline"
        ))
    })?;
    let description = capture
        .render_pipelines
        .get(&pipeline)
        .ok_or(Error::MissingObject {
            kind: "render pipeline",
            id: pipeline.raw(),
        })?;
    match description {
        md::RenderPipelineDesc::Mesh(_) => Ok(pipeline),
        md::RenderPipelineDesc::Vertex(_) => Err(metal(format!(
            "Metal mesh shader capture of pipeline {} requires a mesh render pipeline, but it is a vertex pipeline",
            pipeline.raw()
        ))),
        md::RenderPipelineDesc::Tile(_) => Err(metal(format!(
            "Metal mesh shader capture of pipeline {} tile pipelines is not supported",
            pipeline.raw()
        ))),
    }
}

fn library_source(capture: &Capture, function: ObjectId) -> Result<(String, String), Error> {
    let entry = capture
        .functions
        .get(&function)
        .ok_or(Error::MissingObject {
            kind: "function",
            id: function.raw(),
        })?;
    let library = capture
        .libraries
        .get(&entry.library)
        .ok_or(Error::MissingObject {
            kind: "library",
            id: entry.library.raw(),
        })?;
    if !library.source {
        return Err(metal(format!(
            "Metal function {} is compiled from a metallib without embedded source; mesh shader capture cannot instrument it",
            entry.name
        )));
    }
    let source = std::str::from_utf8(&library.data)
        .map_err(|_| metal("Metal mesh shader capture shader source is not valid UTF-8"))?;
    Ok((entry.name.clone(), source.to_owned()))
}

pub fn plan_meshstage_capture(
    capture: &Capture,
    frame: u32,
    event: u32,
    scan: &MeshStageScan,
) -> Result<MeshStagePlan, Error> {
    if scan.threadgroups.iter().all(|count| *count == 0) {
        return Err(metal(format!(
            "Metal mesh shader capture of event {event} dispatches no threadgroups"
        )));
    }
    let pipeline = scan_mesh_pipeline(capture, frame, event)?;
    let description = capture
        .render_pipelines
        .get(&pipeline)
        .ok_or(Error::MissingObject {
            kind: "render pipeline",
            id: pipeline.raw(),
        })?;
    let md::RenderPipelineDesc::Mesh(mesh) = description else {
        return Err(metal(format!(
            "Metal mesh shader capture of pipeline {} requires a mesh render pipeline",
            pipeline.raw()
        )));
    };
    let mesh_function = mesh.mesh_function.ok_or_else(|| {
        metal(format!(
            "Metal mesh pipeline {} has no mesh function",
            pipeline.raw()
        ))
    })?;
    let (mesh_name, source) = library_source(capture, mesh_function)?;
    let mut reserved = Vec::new();
    let instrumented_mesh =
        lampas_shader::msl::meshshading::instrument_mesh_output(&source, &mesh_name, &reserved)
            .map_err(|error| {
                metal(format!(
                    "Metal mesh shader capture instrumentation: {error}"
                ))
            })?;
    reserved.push(instrumented_mesh.buffer_index);
    let (source, object_output, object_buffer_index) = match mesh.object_function {
        Some(object_function) => {
            let (object_name, object_source) = library_source(capture, object_function)?;
            if object_source != source && object_source != instrumented_mesh.source {
                return Err(metal(format!(
                    "Metal mesh pipeline {} object and mesh functions live in different libraries; capture requires them in one library source",
                    pipeline.raw()
                )));
            }
            let instrumented_object = lampas_shader::msl::meshshading::instrument_object_output(
                &instrumented_mesh.source,
                &object_name,
                &reserved,
            )
            .map_err(|error| {
                metal(format!(
                    "Metal object shader capture instrumentation: {error}"
                ))
            })?;
            (
                instrumented_object.source,
                Some(instrumented_object.output),
                Some(instrumented_object.buffer_index),
            )
        }
        None => (instrumented_mesh.source, None, None),
    };
    let mesh_output = instrumented_mesh.output;

    let [x, y, z] = scan.threadgroups;
    let meshlets = u64::from(x)
        .checked_mul(u64::from(y.max(1)))
        .and_then(|value| value.checked_mul(u64::from(z.max(1))))
        .ok_or_else(|| metal("Metal mesh shader capture grid is too large"))?;
    let max_linear = u64::from(x.saturating_sub(1))
        + u64::from(y.saturating_sub(1)) * 65_536
        + u64::from(z.saturating_sub(1)) * 65_536 * 65_536;
    let meshlet_slots = max_linear.saturating_add(1).max(meshlets);
    let mesh_buffer_bytes = meshlet_slots
        .checked_mul(u64::from(mesh_output.meshlet_stride.max(16)))
        .and_then(|bytes| bytes.checked_add(256))
        .ok_or_else(|| metal("Metal mesh shader capture buffer size overflows address space"))?;
    let (object_buffer_bytes, object_group_slots) = match &object_output {
        Some(object) => {
            let bytes = meshlet_slots
                .checked_mul(u64::from(object.slot_stride.max(16)))
                .and_then(|bytes| bytes.checked_add(256))
                .ok_or_else(|| {
                    metal("Metal object mirror capture buffer size overflows address space")
                })?;
            (bytes, meshlet_slots)
        }
        None => (0, 0),
    };
    Ok(MeshStagePlan {
        event,
        pipeline,
        threadgroups: scan.threadgroups,
        source,
        mesh_output,
        object_output,
        mesh_buffer_index: instrumented_mesh.buffer_index,
        object_buffer_index,
        mesh_buffer_bytes,
        object_buffer_bytes,
        meshlet_slots,
        object_group_slots,
    })
}

#[cfg(test)]
mod tests {

    const MESH_SOURCE: &str = r#"
#include <metal_stdlib>
using namespace metal;

struct MeshVertex {
    float4 position [[position]];
};

struct MeshPrimitive {
    uint primitive_id [[primitive_id]];
};

struct Payload {
    uint meshlet;
};

[[object]]
void object_main(object_data Payload &payload [[payload]],
                 uint lane [[thread_index_in_threadgroup]],
                 uint3 group [[threadgroup_position_in_grid]],
                 metal::mesh_grid_properties grid) {
    payload.meshlet = lane;
    if (lane == 0u) {
        grid.set_threadgroups_per_grid(uint3(2u, 1u, 1u));
    }
}

[[mesh]]
void mesh_main(metal::mesh<MeshVertex, MeshPrimitive, 4, 2, metal::topology::triangle> output,
               object_data Payload const &payload [[payload]],
               uint tid [[thread_index_in_threadgroup]],
               uint3 group [[threadgroup_position_in_grid]]) {
    if (tid < 3u) {
        MeshVertex vertex;
        vertex.position = float4(float(tid), 0.0, 0.0, 1.0);
        output.set_vertex(tid, vertex);
    }
    if (tid == 0u) {
        output.set_index(0u, 0u);
        output.set_index(1u, 1u);
        output.set_index(2u, 2u);
        output.set_primitive_count(1u);
    }
}
"#;

    #[test]
    fn plans_meshstage_instrumentation() {
        let mesh =
            lampas_shader::msl::meshshading::instrument_mesh_output(MESH_SOURCE, "mesh_main", &[])
                .expect("mesh instrumented");
        let object = lampas_shader::msl::meshshading::instrument_object_output(
            &mesh.source,
            "object_main",
            &[mesh.buffer_index],
        )
        .expect("object instrumented");
        assert!(object.buffer_index != mesh.buffer_index);
        assert!(
            mesh.output
                .vertex_slot
                .iter()
                .any(|slot| slot.name == "position")
        );
        assert!(
            mesh.output
                .primitive_slot
                .iter()
                .any(|slot| slot.name == "primitive_id")
        );
    }
}
