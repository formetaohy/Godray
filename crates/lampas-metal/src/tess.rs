use lampas_core::ObjectId;
use lampas_model::metal as md;
use lampas_shader::msltess::TessInstrumented;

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
}

pub fn scan_tess_pipeline(capture: &Capture, frame: u32, event: u32) -> Result<ObjectId, Error> {
    let frame_entry = capture.check_replayable(frame)?;
    if event == 0 {
        return Err(metal("Metal tessellation capture event ids start at 1"));
    }
    let commands: Vec<&md::Command> = frame_entry.commands.iter().collect();
    let index = usize::try_from(event - 1)
        .ok()
        .filter(|index| *index < commands.len())
        .ok_or_else(|| metal(format!("Metal frame {frame} has no event {event}")))?;
    match commands[index] {
        md::Command::DrawPrimitives(_) | md::Command::DrawIndexedPrimitives(_) => {}
        _ => {
            return Err(metal(format!(
                "Metal tessellation capture of event {event} requires a patch draw"
            )));
        }
    }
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
    match description {
        md::RenderPipelineDesc::Vertex(vertex) => {
            if vertex.input_primitive_topology == 0 {
                return Err(metal(format!(
                    "Metal tessellation capture of pipeline {} requires a patch primitive topology",
                    pipeline.raw()
                )));
            }
            Ok(pipeline)
        }
        _ => Err(metal(format!(
            "Metal tessellation capture of pipeline {} requires a vertex pipeline",
            pipeline.raw()
        ))),
    }
}

pub fn plan_tess_capture(capture: &Capture, frame: u32, event: u32) -> Result<TessPlan, Error> {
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
    let patch_control_points = vertex.input_primitive_topology / 2;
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
    let instrumented = lampas_shader::msltess::instrument_tess_output(source, &entry.name, &[])
        .map_err(|error| {
            metal(format!(
                "Metal tessellation capture instrumentation: {error}"
            ))
        })?;
    let buffer_bytes = u64::from(lampas_shader::msltess::POSTTES_COUNTER_BYTES)
        .checked_add(
            MAX_TESS_RECORDS
                .checked_mul(u64::from(instrumented.output.stride.max(16)))
                .ok_or_else(|| metal("Metal tessellation capture record stride overflows"))?,
        )
        .and_then(|bytes| bytes.checked_add(256))
        .ok_or_else(|| metal("Metal tessellation capture buffer size overflows address space"))?;
    Ok(TessPlan {
        event,
        pipeline,
        instrumented,
        buffer_bytes,
        patch_control_points,
    })
}

#[cfg(test)]
mod tests {

    const TESS_SOURCE: &str = r#"
#include <metal_stdlib>
using namespace metal;

struct ControlPoint {
    float4 position [[position]];
};

struct TessVertex {
    float4 position [[position]];
    float3 normal;
};

[[patch(quad, 4)]]
vertex TessVertex tess_main(patch_control_point<ControlPoint> patch [[patch_control_point]],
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
        let instrumented =
            lampas_shader::msltess::instrument_tess_output(TESS_SOURCE, "tess_main", &[])
                .expect("instrumented");
        assert_eq!(instrumented.output.tesscoord_components, 2);
        assert!(
            instrumented
                .output
                .slot
                .iter()
                .any(|slot| slot.name == "normal")
        );
        let source = &instrumented.source;
        assert!(source.contains("[[patch_id]]"));
        assert!(source.contains("atomic_fetch_add_explicit"));
        assert!(source.contains("(position_in_patch).y"));
    }
}
