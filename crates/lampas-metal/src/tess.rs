use std::collections::BTreeSet;

use lampas_core::ObjectId;
use lampas_model::metal as md;
use lampas_shader::msltess::{TessInstrumentSpec, TessInstrumented};

use crate::file::{Capture, Error};

fn metal(message: impl Into<String>) -> Error {
    Error::Metal(message.into())
}

pub const MAX_TESS_RECORDS: u64 = 1 << 20;

#[derive(Clone, Debug)]
pub struct TessExtraction {
    pub plan: TessPlan,
    pub bytes: Vec<u8>,
}

#[derive(Clone, Debug)]
pub struct TessPlan {
    pub event: u32,
    pub pipeline: ObjectId,
    pub instrumented: TessInstrumented,
    pub buffer_bytes: u64,
    pub patch_control_points: u32,
    pub patch_start: u32,
    pub patch_count: u32,
    pub instance_count: u32,
    pub base_instance: u32,
}

#[derive(Clone, Copy, Debug)]
struct PatchDraw {
    control_points: u32,
    patch_start: u32,
    patch_count: u32,
    instance_count: u32,
    base_instance: u32,
}

fn patch_draw(capture: &Capture, frame: u32, event: u32) -> Result<PatchDraw, Error> {
    let frame_entry = capture.check_replayable(frame)?;
    if event == 0 {
        return Err(metal("Metal tessellation capture event ids start at 1"));
    }
    let commands: Vec<&md::Command> = frame_entry.commands.iter().collect();
    let index = usize::try_from(event - 1)
        .ok()
        .filter(|index| *index < commands.len())
        .ok_or_else(|| metal(format!("Metal frame {frame} has no event {event}")))?;
    let draw = match commands[index] {
        md::Command::DrawPatches(draw) => PatchDraw {
            control_points: draw.control_points,
            patch_start: draw.patch_start,
            patch_count: draw.patch_count,
            instance_count: draw.instance_count.max(1),
            base_instance: draw.base_instance,
        },
        md::Command::DrawIndexedPatches(draw) => PatchDraw {
            control_points: draw.control_points,
            patch_start: draw.patch_start,
            patch_count: draw.patch_count,
            instance_count: draw.instance_count.max(1),
            base_instance: draw.base_instance,
        },
        _ => {
            return Err(metal(format!(
                "Metal tessellation capture of event {event} requires a patch draw"
            )));
        }
    };
    if draw.control_points == 0 || draw.control_points > 32 {
        return Err(metal(format!(
            "Metal tessellation capture of event {event} draws {} control points per patch",
            draw.control_points
        )));
    }
    if draw.patch_count == 0 {
        return Err(metal(format!(
            "Metal tessellation capture of event {event} draws no patches"
        )));
    }
    Ok(draw)
}

pub fn scan_tess_pipeline(capture: &Capture, frame: u32, event: u32) -> Result<ObjectId, Error> {
    patch_draw(capture, frame, event)?;
    let frame_entry = capture.check_replayable(frame)?;
    let commands: Vec<&md::Command> = frame_entry.commands.iter().collect();
    let index = event as usize - 1;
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
            "Metal tessellation capture of event {event} has no bound render pipeline"
        ))
    })?;
    let description = capture
        .render_pipelines
        .get(&pipeline)
        .ok_or(Error::MissingObject {
            kind: "render pipeline",
            id: pipeline.raw(),
        })?;
    let md::RenderPipelineDesc::Vertex(vertex) = description else {
        return Err(metal(format!(
            "Metal tessellation capture of pipeline {} requires a vertex pipeline",
            pipeline.raw()
        )));
    };
    if vertex.tessellation.is_none() {
        return Err(metal(format!(
            "Metal tessellation capture of pipeline {} requires a post-tessellation vertex function",
            pipeline.raw()
        )));
    }
    Ok(pipeline)
}

pub fn plan_tess_capture(capture: &Capture, frame: u32, event: u32) -> Result<TessPlan, Error> {
    let draw = patch_draw(capture, frame, event)?;
    let pipeline = scan_tess_pipeline(capture, frame, event)?;
    let description = capture
        .render_pipelines
        .get(&pipeline)
        .ok_or(Error::MissingObject {
            kind: "render pipeline",
            id: pipeline.raw(),
        })?;
    let md::RenderPipelineDesc::Vertex(vertex) = description else {
        return Err(metal(format!(
            "Metal tessellation capture pipeline {} is not a vertex pipeline",
            pipeline.raw()
        )));
    };
    let tessellation = vertex.tessellation.as_ref().ok_or_else(|| {
        metal(format!(
            "Metal tessellation capture pipeline {} is not a post-tessellation vertex pipeline",
            pipeline.raw()
        ))
    })?;
    if let Some(declared) = tessellation.patch_control_point_count
        && declared != draw.control_points
    {
        return Err(metal(format!(
            "Metal tessellation capture of pipeline {} declares {declared} control points per patch but event {event} draws {}",
            pipeline.raw(),
            draw.control_points
        )));
    }
    let entry = capture
        .functions
        .get(&vertex.vertex_function)
        .ok_or(Error::MissingObject {
            kind: "function",
            id: vertex.vertex_function.raw(),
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
            "Metal function {} is compiled from a metallib without embedded source; tessellation capture cannot instrument it",
            entry.name
        )));
    }
    let source = std::str::from_utf8(&library.data)
        .map_err(|_| metal("Metal tessellation capture shader source is not valid UTF-8"))?;
    let mut reserved_buffers = BTreeSet::new();
    if let Some(descriptor) = &vertex.vertex_descriptor {
        for attribute in descriptor.attributes.iter().flatten() {
            reserved_buffers.insert(attribute.buffer_index);
        }
    }
    let instrumented = lampas_shader::msltess::instrument_tess_output(
        source,
        &entry.name,
        &reserved_buffers.into_iter().collect::<Vec<_>>(),
        &TessInstrumentSpec {
            max_records: MAX_TESS_RECORDS,
            patch_start: draw.patch_start,
            patch_count: draw.patch_count,
            control_points: draw.control_points,
            base_instance: draw.base_instance,
        },
    )
    .map_err(|error| {
        metal(format!(
            "Metal tessellation capture instrumentation: {error}"
        ))
    })?;
    let records_bytes = MAX_TESS_RECORDS
        .checked_mul(u64::from(instrumented.output.stride.max(16)))
        .ok_or_else(|| metal("Metal tessellation capture record stride overflows"))?;
    let mut buffer_end = u64::from(lampas_shader::msltess::POSTTES_COUNTER_BYTES)
        .checked_add(records_bytes)
        .ok_or_else(|| metal("Metal tessellation capture buffer size overflows address space"))?;
    if let Some(cage) = &instrumented.output.cage {
        let cage_end = u64::from(cage.base_offset)
            .checked_add(u64::from(cage.patch_stride) * u64::from(cage.capacity))
            .ok_or_else(|| metal("Metal tessellation capture cage buffer size overflows"))?;
        buffer_end = buffer_end.max(cage_end);
    }
    let buffer_bytes = buffer_end
        .checked_add(256)
        .ok_or_else(|| metal("Metal tessellation capture buffer size overflows address space"))?;
    Ok(TessPlan {
        event,
        pipeline,
        instrumented,
        buffer_bytes,
        patch_control_points: draw.control_points,
        patch_start: draw.patch_start,
        patch_count: draw.patch_count,
        instance_count: draw.instance_count,
        base_instance: draw.base_instance,
    })
}

#[cfg(test)]
mod tests {

    const TESS_SOURCE: &str = r#"
#include <metal_stdlib>
using namespace metal;

struct ControlPoint {
    float4 position [[attribute(0)]];
};

struct TessVertex {
    float4 position [[position]];
    float3 normal;
};

[[patch(quad, 4)]]
vertex TessVertex tess_main(patch_control_point<ControlPoint> patch [[stage_in]],
                            float2 position_in_patch [[position_in_patch]],
                            uint patch_id [[patch_id]],
                            constant float4x4 &mvp [[buffer(1)]]) {
    TessVertex out;
    float u = position_in_patch.x;
    float v = position_in_patch.y;
    float4 a = mix(patch[0].position, patch[1].position, u);
    float4 b = mix(patch[2].position, patch[3].position, u);
    out.position = mvp * mix(a, b, v);
    out.normal = float3(0.0, 1.0, 0.0);
    return out;
}
"#;

    #[test]
    fn instruments_quad_patch_vertex_output() {
        let instrumented = lampas_shader::msltess::instrument_tess_output(
            TESS_SOURCE,
            "tess_main",
            &[],
            &lampas_shader::msltess::TessInstrumentSpec {
                max_records: 8,
                patch_start: 0,
                patch_count: 4,
                control_points: 4,
                base_instance: 0,
            },
        )
        .expect("instrumented");
        assert_eq!(instrumented.output.tesscoord_components, 2);
        assert!(
            instrumented
                .output
                .slot
                .iter()
                .any(|slot| slot.name == "normal")
        );
        let cage = instrumented.output.cage.as_ref().expect("cage captured");
        assert_eq!(cage.control_points, 4);
        assert!(cage.slot.iter().any(|slot| slot.name == "position"));
        let source = &instrumented.source;
        assert!(source.contains("[[patch_id]]"));
        assert!(source.contains("atomic_fetch_add_explicit"));
        assert!(source.contains("atomic_exchange_explicit"));
        assert!(source.contains("(position_in_patch).y"));
        assert!(source.contains("patch[3].position"));
    }
}
