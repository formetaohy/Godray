use lampas_core::ObjectId;
use lampas_model::ContentStage;
use lampas_model::metal as md;
use lampas_shader::metallib::container::{Library, replace_bitcode};

use crate::InstrumentedShader;
use crate::file::{Capture, Error};
use crate::probe::{
    IndirectTracePlan, indirect_slot_range, resource_inherit_buffers, resource_inherit_pipeline,
};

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
    pub instrumented: InstrumentedShader,
    pub mesh_output: lampas_shader::meshout::MeshOutput,
    pub object_output: Option<lampas_shader::meshout::TaskOutput>,
    pub mesh_buffer_index: u32,
    pub object_buffer_index: Option<u32>,
    pub mesh_buffer_bytes: u64,
    pub object_buffer_bytes: u64,
    pub meshlet_slots: u64,
    pub object_group_slots: u64,
    pub indirect: Option<IndirectTracePlan>,
}

#[derive(Clone, Debug)]
pub struct MeshStageScan {
    pub threadgroups: [u32; 3],
    pub threads_per_object: [u32; 3],
    pub threads_per_mesh: [u32; 3],
    pub pipeline: ObjectId,
    pub indirect: Option<IndirectTracePlan>,
}

fn ceil_div(threads: u32, unit: u32, label: &str) -> Result<u32, Error> {
    if threads == 0 {
        return Ok(0);
    }
    if unit == 0 {
        return Err(metal(format!(
            "Metal mesh shader draw uses zero threads per {label} threadgroup"
        )));
    }
    Ok(threads.div_ceil(unit))
}

fn threads_grid(
    threads: [u32; 3],
    threads_per_object: [u32; 3],
    threads_per_mesh: [u32; 3],
) -> Result<[u32; 3], Error> {
    let mut grid = [0u32; 3];
    for axis in 0..3 {
        let object = ceil_div(threads[axis], threads_per_object[axis], "object")?;
        let mesh = ceil_div(threads[axis], threads_per_mesh[axis], "mesh")?;
        grid[axis] = object.max(mesh);
    }
    Ok(grid)
}

fn encoder_pipeline(
    capture: &Capture,
    frame: u32,
    index: usize,
) -> Result<Option<ObjectId>, Error> {
    let frame_entry = capture.check_replayable(frame)?;
    let mut pipeline = None;
    for command in frame_entry.commands.iter().take(index) {
        match command {
            md::Command::BeginRenderPass(_) => pipeline = None,
            md::Command::SetRenderPipelineState(value) => pipeline = *value,
            _ => {}
        }
    }
    Ok(pipeline)
}

fn check_mesh_pipeline(
    capture: &Capture,
    pipeline: ObjectId,
    event: u32,
) -> Result<ObjectId, Error> {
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
            "Metal mesh shader capture of event {event} pipeline {} tile pipelines is not supported",
            pipeline.raw()
        ))),
    }
}

fn indirect_threadgroups(
    capture: &Capture,
    frame: u32,
    event: u32,
    buffer: ObjectId,
    offset: u64,
) -> Result<[u32; 3], Error> {
    let data = capture
        .content(frame, buffer, ContentStage::Start)
        .ok_or_else(|| {
            metal(format!(
                "Metal mesh shader capture of event {event} indirect buffer {} has no captured start content",
                buffer.raw()
            ))
        })?;
    let start = usize::try_from(offset)
        .map_err(|_| metal("Metal mesh shader indirect draw offset is too large".to_owned()))?;
    let end = start
        .checked_add(12)
        .ok_or_else(|| metal("Metal mesh shader indirect draw offset overflows".to_owned()))?;
    let bytes = data.get(start..end).ok_or_else(|| {
        metal(format!(
            "Metal mesh shader capture of event {event} indirect buffer {} at offset {offset} is truncated",
            buffer.raw()
        ))
    })?;
    let read = |index: usize| {
        u32::from_le_bytes(
            bytes[index * 4..index * 4 + 4]
                .try_into()
                .expect("four bytes"),
        )
    };
    Ok([read(0), read(1), read(2)])
}

fn scan_indirect_mesh_draw(
    capture: &Capture,
    frame: u32,
    event: u32,
    buffer: ObjectId,
    range: &md::IndirectRange,
    encoder: Option<ObjectId>,
) -> Result<MeshStageScan, Error> {
    let frame_entry = capture.check_replayable(frame)?;
    let resource = capture
        .resource(buffer)
        .map_err(|error| metal(error.to_string()))?;
    let md::ResourceKind::IndirectCommandBuffer(desc) = resource.resource.kind else {
        return Err(metal(format!(
            "Metal mesh shader capture of event {event} resource {} is not an indirect command buffer",
            buffer.raw()
        )));
    };
    if desc.compute() {
        return Err(metal(format!(
            "Metal mesh shader capture of event {event} executes a compute indirect command buffer"
        )));
    }
    let (start, count) = indirect_slot_range(capture, frame, range)?;
    let slots = frame_entry
        .indirect_commands
        .get(&buffer)
        .map_or(&[][..], Vec::as_slice);
    let start_slot = start.min(slots.len() as u32) as usize;
    let end_slot = start.saturating_add(count).min(slots.len() as u32) as usize;
    let mut current = if desc.inherit_pipeline_state {
        encoder
    } else {
        None
    };
    let mut draws = Vec::new();
    for commands in &slots[start_slot..end_slot] {
        for command in commands {
            match command {
                md::IndirectCommand::Render(md::IndirectRenderCommand::SetRenderPipelineState(
                    pipeline,
                )) => current = *pipeline,
                md::IndirectCommand::Render(md::IndirectRenderCommand::DrawMeshThreadgroups {
                    threadgroups,
                    threads_per_object,
                    threads_per_mesh,
                }) => {
                    let pipeline = current.ok_or_else(|| {
                        metal(format!(
                            "Metal mesh shader capture of event {event} indirect mesh draw has no render pipeline"
                        ))
                    })?;
                    draws.push((
                        *threadgroups,
                        *threads_per_object,
                        *threads_per_mesh,
                        pipeline,
                    ));
                }
                md::IndirectCommand::Render(md::IndirectRenderCommand::DrawMeshThreads {
                    threads,
                    threads_per_object,
                    threads_per_mesh,
                }) => {
                    let pipeline = current.ok_or_else(|| {
                        metal(format!(
                            "Metal mesh shader capture of event {event} indirect mesh draw has no render pipeline"
                        ))
                    })?;
                    let grid = threads_grid(*threads, *threads_per_object, *threads_per_mesh)?;
                    draws.push((grid, *threads_per_object, *threads_per_mesh, pipeline));
                }
                md::IndirectCommand::Render(
                    md::IndirectRenderCommand::DrawPrimitives(_)
                    | md::IndirectRenderCommand::DrawIndexedPrimitives(_)
                    | md::IndirectRenderCommand::DrawPatches(_)
                    | md::IndirectRenderCommand::DrawIndexedPatches(_),
                ) => {
                    return Err(metal(format!(
                        "Metal mesh shader capture of event {event} indirect range mixes non-mesh draw commands"
                    )));
                }
                md::IndirectCommand::Render(_) => {}
                md::IndirectCommand::Compute(_) => {
                    return Err(metal(format!(
                        "Metal mesh shader capture of event {event} mixes compute commands into a render indirect command buffer"
                    )));
                }
            }
        }
    }
    let [(threadgroups, threads_per_object, threads_per_mesh, pipeline)] = draws.as_slice() else {
        return Err(match draws.len() {
            0 => metal(format!(
                "Metal mesh shader capture of event {event} executes no mesh draws"
            )),
            count => metal(format!(
                "Metal mesh shader capture of event {event} executes {count} mesh draws in its indirect range; capture a range with one mesh draw"
            )),
        });
    };
    let pipeline = check_mesh_pipeline(capture, *pipeline, event)?;
    Ok(MeshStageScan {
        threadgroups: *threadgroups,
        threads_per_object: *threads_per_object,
        threads_per_mesh: *threads_per_mesh,
        pipeline,
        indirect: Some(IndirectTracePlan {
            buffer,
            start,
            count,
            inherit_pipeline_state: resource_inherit_pipeline(capture, buffer),
            inherit_buffers: resource_inherit_buffers(capture, buffer),
        }),
    })
}

pub fn scan_mesh_draw(capture: &Capture, frame: u32, event: u32) -> Result<MeshStageScan, Error> {
    let frame_entry = capture.check_replayable(frame)?;
    if event == 0 {
        return Err(metal("Metal mesh shader capture event ids start at 1"));
    }
    let index = usize::try_from(event - 1)
        .ok()
        .filter(|index| *index < frame_entry.commands.len())
        .ok_or_else(|| metal(format!("Metal frame {frame} has no event {event}")))?;
    let encoder = encoder_pipeline(capture, frame, index)?;
    let direct = |threadgroups: [u32; 3],
                  threads_per_object: [u32; 3],
                  threads_per_mesh: [u32; 3]|
     -> Result<MeshStageScan, Error> {
        let pipeline = encoder.ok_or_else(|| {
            metal(format!(
                "Metal mesh shader capture of event {event} has no bound render pipeline"
            ))
        })?;
        let pipeline = check_mesh_pipeline(capture, pipeline, event)?;
        Ok(MeshStageScan {
            threadgroups,
            threads_per_object,
            threads_per_mesh,
            pipeline,
            indirect: None,
        })
    };
    match &frame_entry.commands[index] {
        md::Command::DrawMeshThreadgroups {
            threadgroups,
            threads_per_object,
            threads_per_mesh,
        } => direct(*threadgroups, *threads_per_object, *threads_per_mesh),
        md::Command::DrawMeshThreads {
            threads,
            threads_per_object,
            threads_per_mesh,
        } => direct(
            threads_grid(*threads, *threads_per_object, *threads_per_mesh)?,
            *threads_per_object,
            *threads_per_mesh,
        ),
        md::Command::DrawMeshThreadgroupsIndirect {
            indirect_buffer,
            indirect_buffer_offset,
            threads_per_object,
            threads_per_mesh,
        } => direct(
            indirect_threadgroups(
                capture,
                frame,
                event,
                *indirect_buffer,
                *indirect_buffer_offset,
            )?,
            *threads_per_object,
            *threads_per_mesh,
        ),
        md::Command::ExecuteIndirect { buffer, range } => {
            scan_indirect_mesh_draw(capture, frame, event, *buffer, range, encoder)
        }
        _ => Err(metal(format!(
            "Metal mesh shader capture requires a mesh threadgroup draw event, but event {event} is not one"
        ))),
    }
}

pub fn is_meshstage_event(capture: &Capture, frame: u32, event: u32) -> bool {
    let Ok(frame_entry) = capture.check_replayable(frame) else {
        return false;
    };
    let Some(index) = event
        .checked_sub(1)
        .and_then(|index| usize::try_from(index).ok())
    else {
        return false;
    };
    let Some(command) = frame_entry.commands.get(index) else {
        return false;
    };
    match command {
        md::Command::DrawMeshThreadgroups { .. }
        | md::Command::DrawMeshThreads { .. }
        | md::Command::DrawMeshThreadgroupsIndirect { .. } => true,
        md::Command::ExecuteIndirect { buffer, range } => {
            let Ok((start, count)) = indirect_slot_range(capture, frame, range) else {
                return false;
            };
            let slots = frame_entry
                .indirect_commands
                .get(buffer)
                .map_or(&[][..], Vec::as_slice);
            let start_slot = start.min(slots.len() as u32) as usize;
            let end_slot = start.saturating_add(count).min(slots.len() as u32) as usize;
            slots[start_slot..end_slot].iter().flatten().any(|command| {
                matches!(
                    command,
                    md::IndirectCommand::Render(
                        md::IndirectRenderCommand::DrawMeshThreadgroups { .. }
                            | md::IndirectRenderCommand::DrawMeshThreads { .. }
                    )
                )
            })
        }
        _ => false,
    }
}

pub fn scan_mesh_pipeline(capture: &Capture, frame: u32, event: u32) -> Result<ObjectId, Error> {
    Ok(scan_mesh_draw(capture, frame, event)?.pipeline)
}

fn library_source(
    capture: &Capture,
    function: ObjectId,
) -> Result<(String, String, lampas_shader::msl::CompileOptions), Error> {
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
    if library.metadata_only() {
        return Err(metal(format!(
            "Metal function {} is compiled from a library without source or metallib; mesh shader capture cannot instrument it",
            entry.name
        )));
    }
    if !library.source {
        return Err(metal(format!(
            "Metal function {} is compiled from a metallib without embedded source; mesh shader capture cannot instrument it",
            entry.name
        )));
    }
    let source = std::str::from_utf8(&library.data)
        .map_err(|_| metal("Metal mesh shader capture shader source is not valid UTF-8"))?;
    Ok((
        entry.name.clone(),
        source.to_owned(),
        crate::msl_compile_options(library),
    ))
}

fn metallib_bitcode<'a>(library: &'a Library, name: &str, label: &str) -> Result<&'a [u8], Error> {
    let function = library
        .functions
        .iter()
        .find(|entry| entry.name == name)
        .ok_or_else(|| metal(format!("Metal metallib has no function {name} for {label}")))?;
    function.bitcode.as_deref().ok_or_else(|| {
        metal(format!(
            "Metal metallib function {name} carries no AIR bitcode for {label}"
        ))
    })
}

pub fn plan_meshstage_capture(
    capture: &Capture,
    event: u32,
    scan: &MeshStageScan,
) -> Result<MeshStagePlan, Error> {
    if scan.threadgroups.iter().all(|count| *count == 0) {
        return Err(metal(format!(
            "Metal mesh shader capture of event {event} dispatches no threadgroups"
        )));
    }
    let pipeline = scan.pipeline;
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
    let mesh_entry = capture
        .functions
        .get(&mesh_function)
        .ok_or(Error::MissingObject {
            kind: "function",
            id: mesh_function.raw(),
        })?;
    let mesh_library = capture
        .libraries
        .get(&mesh_entry.library)
        .ok_or(Error::MissingObject {
            kind: "library",
            id: mesh_entry.library.raw(),
        })?;
    if mesh_library.metadata_only() {
        return Err(metal(format!(
            "Metal library {} has no embedded source or metallib for mesh shader capture",
            mesh_entry.library.raw()
        )));
    }
    let (instrumented, mesh_output, object_output, mesh_buffer_index, object_buffer_index) =
        if mesh_library.source {
            let (mesh_name, source, options) = library_source(capture, mesh_function)?;
            let mut reserved = Vec::new();
            let instrumented_mesh = lampas_shader::msl::meshshading::instrument_mesh_output(
                &source, &mesh_name, &reserved, &options,
            )
            .map_err(|error| {
                metal(format!(
                    "Metal mesh shader capture instrumentation: {error}"
                ))
            })?;
            reserved.push(instrumented_mesh.buffer_index);
            let (source, object_output, object_buffer_index) = match mesh.object_function {
                Some(object_function) => {
                    let (object_name, object_source, options) =
                        library_source(capture, object_function)?;
                    if object_source != source && object_source != instrumented_mesh.source {
                        return Err(metal(format!(
                            "Metal mesh pipeline {} object and mesh functions live in different libraries; capture requires them in one library source",
                            pipeline.raw()
                        )));
                    }
                    let instrumented_object =
                        lampas_shader::msl::meshshading::instrument_object_output(
                            &instrumented_mesh.source,
                            &object_name,
                            &reserved,
                            &options,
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
            (
                InstrumentedShader::Source(source),
                instrumented_mesh.output,
                object_output,
                instrumented_mesh.buffer_index,
                object_buffer_index,
            )
        } else {
            let library = Library::parse(&mesh_library.data)
                .map_err(|error| metal(format!("Metal metallib parsing: {error}")))?;
            let mesh_bitcode = metallib_bitcode(&library, &mesh_entry.name, "mesh capture")?;
            let mut reserved = Vec::new();
            let instrumented_mesh = lampas_shader::metallib::air::mesh::instrument_mesh_output(
                mesh_bitcode,
                &mesh_entry.name,
                &reserved,
            )
            .map_err(|error| {
                metal(format!(
                    "Metal mesh shader capture instrumentation: {error}"
                ))
            })?;
            reserved.push(instrumented_mesh.buffer_index);
            let mut updated = replace_bitcode(
                &mesh_library.data,
                &mesh_entry.name,
                &instrumented_mesh.bitcode,
            )
            .map_err(|error| metal(format!("Metal metallib rewriting: {error}")))?;
            let mut object_output = None;
            let mut object_buffer_index = None;
            if let Some(object_function) = mesh.object_function {
                let object_entry =
                    capture
                        .functions
                        .get(&object_function)
                        .ok_or(Error::MissingObject {
                            kind: "function",
                            id: object_function.raw(),
                        })?;
                if object_entry.library != mesh_entry.library {
                    return Err(metal(format!(
                        "Metal mesh pipeline {} object and mesh functions live in different libraries; capture requires them in one library",
                        pipeline.raw()
                    )));
                }
                let library = Library::parse(&updated)
                    .map_err(|error| metal(format!("Metal metallib parsing: {error}")))?;
                let object_bitcode =
                    metallib_bitcode(&library, &object_entry.name, "object capture")?;
                let instrumented_object =
                    lampas_shader::metallib::air::mesh::instrument_object_output(
                        object_bitcode,
                        &object_entry.name,
                        &reserved,
                    )
                    .map_err(|error| {
                        metal(format!(
                            "Metal object shader capture instrumentation: {error}"
                        ))
                    })?;
                updated =
                    replace_bitcode(&updated, &object_entry.name, &instrumented_object.bitcode)
                        .map_err(|error| metal(format!("Metal metallib rewriting: {error}")))?;
                object_output = Some(instrumented_object.output);
                object_buffer_index = Some(instrumented_object.buffer_index);
            }
            (
                InstrumentedShader::Metallib(updated),
                instrumented_mesh.output,
                object_output,
                instrumented_mesh.buffer_index,
                object_buffer_index,
            )
        };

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
        instrumented,
        mesh_output,
        object_output,
        mesh_buffer_index,
        object_buffer_index,
        mesh_buffer_bytes,
        object_buffer_bytes,
        meshlet_slots,
        object_group_slots,
        indirect: scan.indirect,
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
        let mesh = lampas_shader::msl::meshshading::instrument_mesh_output(
            MESH_SOURCE,
            "mesh_main",
            &[],
            &lampas_shader::msl::CompileOptions::default(),
        )
        .expect("mesh instrumented");
        let object = lampas_shader::msl::meshshading::instrument_object_output(
            &mesh.source,
            "object_main",
            &[mesh.buffer_index],
            &lampas_shader::msl::CompileOptions::default(),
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
