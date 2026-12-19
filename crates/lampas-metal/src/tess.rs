use std::collections::BTreeSet;

use lampas_core::ObjectId;
use lampas_model::metal as md;
use lampas_shader::metallib::container::{Library, replace_bitcode};
use lampas_shader::msltess::{TessInstrumentSpec, TessOutput};

use crate::InstrumentedShader;
use crate::file::{Capture, Error};
use crate::probe::{
    IndirectTracePlan, indirect_slot_range, resource_inherit_buffers, resource_inherit_pipeline,
};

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
    pub shader: InstrumentedShader,
    pub output: TessOutput,
    pub buffer_index: u32,
    pub buffer_bytes: u64,
    pub patch_control_points: u32,
    pub patch_start: u32,
    pub patch_count: u32,
    pub instance_count: u32,
    pub base_instance: u32,
    pub indirect: Option<IndirectTracePlan>,
}

#[derive(Clone, Copy, Debug)]
struct PatchDraw {
    control_points: u32,
    patch_start: u32,
    patch_count: u32,
    instance_count: u32,
    base_instance: u32,
    indirect: Option<IndirectTracePlan>,
}

fn patch_draw_arguments(draw: &md::PatchDrawArguments) -> PatchDraw {
    PatchDraw {
        control_points: draw.control_points,
        patch_start: draw.patch_start,
        patch_count: draw.patch_count,
        instance_count: draw.instance_count.max(1),
        base_instance: draw.base_instance,
        indirect: None,
    }
}

fn indexed_patch_draw_arguments(draw: &md::IndexedPatchDrawArguments) -> PatchDraw {
    PatchDraw {
        control_points: draw.control_points,
        patch_start: draw.patch_start,
        patch_count: draw.patch_count,
        instance_count: draw.instance_count.max(1),
        base_instance: draw.base_instance,
        indirect: None,
    }
}

fn indirect_patch_draw(
    capture: &Capture,
    frame: u32,
    event: u32,
    buffer: ObjectId,
    range: &md::IndirectRange,
) -> Result<PatchDraw, Error> {
    let frame_entry = capture.check_replayable(frame)?;
    let resource = capture
        .resource(buffer)
        .map_err(|error| metal(error.to_string()))?;
    let md::ResourceKind::IndirectCommandBuffer(desc) = resource.resource.kind else {
        return Err(metal(format!(
            "Metal tessellation capture of event {event} resource {} is not an indirect command buffer",
            buffer.raw()
        )));
    };
    if desc.compute() {
        return Err(metal(format!(
            "Metal tessellation capture of event {event} executes a compute indirect command buffer"
        )));
    }
    let (start, count) = indirect_slot_range(capture, frame, range)?;
    let slots = frame_entry
        .indirect_commands
        .get(&buffer)
        .map_or(&[][..], Vec::as_slice);
    let start_slot = start.min(slots.len() as u32) as usize;
    let end_slot = start.saturating_add(count).min(slots.len() as u32) as usize;
    let mut draws = Vec::new();
    for commands in &slots[start_slot..end_slot] {
        for command in commands {
            match command {
                md::IndirectCommand::Render(md::IndirectRenderCommand::DrawPatches(draw)) => {
                    draws.push(patch_draw_arguments(draw));
                }
                md::IndirectCommand::Render(md::IndirectRenderCommand::DrawIndexedPatches(
                    draw,
                )) => {
                    draws.push(indexed_patch_draw_arguments(draw));
                }
                md::IndirectCommand::Render(
                    md::IndirectRenderCommand::DrawPrimitives(_)
                    | md::IndirectRenderCommand::DrawIndexedPrimitives(_)
                    | md::IndirectRenderCommand::DrawMeshThreadgroups { .. }
                    | md::IndirectRenderCommand::DrawMeshThreads { .. },
                ) => {
                    return Err(metal(format!(
                        "Metal tessellation capture of event {event} indirect range mixes non-patch draw commands"
                    )));
                }
                md::IndirectCommand::Compute(_) => {
                    return Err(metal(format!(
                        "Metal tessellation capture of event {event} mixes compute commands into a render indirect command buffer"
                    )));
                }
                md::IndirectCommand::Render(_) => {}
            }
        }
    }
    let mut draws = draws.into_iter();
    let first = draws.next().ok_or_else(|| {
        metal(format!(
            "Metal tessellation capture of event {event} executes no patch draws"
        ))
    })?;
    let mut merged = first;
    for draw in draws {
        if draw.control_points != merged.control_points {
            return Err(metal(format!(
                "Metal tessellation capture of event {event} indirect range mixes patch draws with {} and {} control points",
                merged.control_points, draw.control_points
            )));
        }
        let draw_end = draw
            .patch_start
            .checked_add(draw.patch_count)
            .ok_or_else(|| metal("Metal tessellation patch range overflows"))?;
        let merged_end = merged
            .patch_start
            .checked_add(merged.patch_count)
            .ok_or_else(|| metal("Metal tessellation patch range overflows"))?;
        let start = merged.patch_start.min(draw.patch_start);
        let end = merged_end.max(draw_end);
        merged.patch_start = start;
        merged.patch_count = end - start;
        let merged_instance_end = merged
            .base_instance
            .checked_add(merged.instance_count)
            .ok_or_else(|| metal("Metal tessellation instance range overflows"))?;
        let draw_instance_end = draw
            .base_instance
            .checked_add(draw.instance_count)
            .ok_or_else(|| metal("Metal tessellation instance range overflows"))?;
        let base_instance = merged.base_instance.min(draw.base_instance);
        let instance_end = merged_instance_end.max(draw_instance_end);
        merged.base_instance = base_instance;
        merged.instance_count = instance_end - base_instance;
    }
    merged.indirect = Some(IndirectTracePlan {
        buffer,
        start,
        count,
        inherit_pipeline_state: resource_inherit_pipeline(capture, buffer),
        inherit_buffers: resource_inherit_buffers(capture, buffer),
    });
    Ok(merged)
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
        md::Command::DrawPatches(draw) => patch_draw_arguments(draw),
        md::Command::DrawIndexedPatches(draw) => indexed_patch_draw_arguments(draw),
        md::Command::ExecuteIndirect { buffer, range } => {
            indirect_patch_draw(capture, frame, event, *buffer, range)?
        }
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

pub fn is_tess_event(capture: &Capture, frame: u32, event: u32) -> bool {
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
        md::Command::DrawPatches(_) | md::Command::DrawIndexedPatches(_) => true,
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
                        md::IndirectRenderCommand::DrawPatches(_)
                            | md::IndirectRenderCommand::DrawIndexedPatches(_)
                    )
                )
            })
        }
        _ => false,
    }
}

fn encoder_pipeline(capture: &Capture, frame: u32, event: u32) -> Result<Option<ObjectId>, Error> {
    let frame_entry = capture.check_replayable(frame)?;
    let index = event as usize - 1;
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

fn indirect_pipeline(
    capture: &Capture,
    frame: u32,
    event: u32,
    indirect: &IndirectTracePlan,
    inherited: Option<ObjectId>,
) -> Result<ObjectId, Error> {
    let frame_entry = capture.check_replayable(frame)?;
    let slots = frame_entry
        .indirect_commands
        .get(&indirect.buffer)
        .map_or(&[][..], Vec::as_slice);
    let start_slot = indirect.start.min(slots.len() as u32) as usize;
    let end_slot = indirect
        .start
        .saturating_add(indirect.count)
        .min(slots.len() as u32) as usize;
    let mut current = if indirect.inherit_pipeline_state {
        inherited
    } else {
        None
    };
    let mut pipeline = None;
    for commands in &slots[start_slot..end_slot] {
        for command in commands {
            match command {
                md::IndirectCommand::Render(md::IndirectRenderCommand::SetRenderPipelineState(
                    value,
                )) => current = *value,
                md::IndirectCommand::Render(
                    md::IndirectRenderCommand::DrawPatches(_)
                    | md::IndirectRenderCommand::DrawIndexedPatches(_),
                ) => {
                    let value = current.ok_or_else(|| {
                        metal(format!(
                            "Metal tessellation capture of event {event} indirect patch draw has no render pipeline"
                        ))
                    })?;
                    if let Some(existing) = pipeline
                        && existing != value
                    {
                        return Err(metal(format!(
                            "Metal tessellation capture of event {event} executes patch draws with multiple pipelines, so a single capture target is ambiguous"
                        )));
                    }
                    pipeline = Some(value);
                }
                _ => {}
            }
        }
    }
    pipeline.ok_or_else(|| {
        metal(format!(
            "Metal tessellation capture of event {event} has no indirect patch pipeline"
        ))
    })
}

pub fn scan_tess_pipeline(capture: &Capture, frame: u32, event: u32) -> Result<ObjectId, Error> {
    let draw = patch_draw(capture, frame, event)?;
    let inherited = encoder_pipeline(capture, frame, event)?;
    let pipeline = match draw.indirect.as_ref() {
        Some(indirect) => indirect_pipeline(capture, frame, event, indirect, inherited)?,
        None => inherited.ok_or_else(|| {
            metal(format!(
                "Metal tessellation capture of event {event} has no bound render pipeline"
            ))
        })?,
    };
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
    let mut reserved_buffers = BTreeSet::new();
    if let Some(descriptor) = &vertex.vertex_descriptor {
        for attribute in descriptor.attributes.iter().flatten() {
            reserved_buffers.insert(attribute.buffer_index);
        }
    }
    let reserved = reserved_buffers.into_iter().collect::<Vec<_>>();
    let spec = TessInstrumentSpec {
        max_records: MAX_TESS_RECORDS,
        patch_start: draw.patch_start,
        patch_count: draw.patch_count,
        control_points: draw.control_points,
        base_instance: draw.base_instance,
    };
    if library.metadata_only() {
        return Err(metal(format!(
            "Metal library {} has no embedded source or metallib for tessellation capture",
            entry.library.raw()
        )));
    }
    let (shader, output, buffer_index) = if library.source {
        let source = std::str::from_utf8(&library.data)
            .map_err(|_| metal("Metal tessellation capture shader source is not valid UTF-8"))?;
        let options = crate::msl_compile_options(library);
        let instrumented = lampas_shader::msltess::instrument_tess_output(
            source,
            &entry.name,
            &reserved,
            &spec,
            &options,
        )
        .map_err(|error| {
            metal(format!(
                "Metal tessellation capture instrumentation: {error}"
            ))
        })?;
        (
            InstrumentedShader::Source(instrumented.source),
            instrumented.output,
            instrumented.buffer_index,
        )
    } else {
        let parsed = Library::parse(&library.data)
            .map_err(|error| metal(format!("Metal metallib parsing: {error}")))?;
        let function = parsed
            .functions
            .iter()
            .find(|function| function.name == entry.name)
            .ok_or_else(|| {
                metal(format!(
                    "Metal metallib has no function {} for tessellation capture",
                    entry.name
                ))
            })?;
        let bitcode = function.bitcode.as_deref().ok_or_else(|| {
            metal(format!(
                "Metal metallib function {} carries no AIR bitcode for tessellation capture",
                entry.name
            ))
        })?;
        let instrumented = lampas_shader::metallib::air::tess::instrument_tess_output(
            bitcode,
            &entry.name,
            &reserved,
            &spec,
        )
        .map_err(|error| {
            metal(format!(
                "Metal tessellation capture instrumentation: {error}"
            ))
        })?;
        let updated = replace_bitcode(&library.data, &entry.name, &instrumented.bitcode)
            .map_err(|error| metal(format!("Metal metallib rewriting: {error}")))?;
        (
            InstrumentedShader::Metallib(updated),
            instrumented.output,
            instrumented.buffer_index,
        )
    };
    let records_bytes = MAX_TESS_RECORDS
        .checked_add(1)
        .and_then(|records| records.checked_mul(u64::from(output.stride.max(16))))
        .ok_or_else(|| metal("Metal tessellation capture record stride overflows"))?;
    let mut buffer_end = u64::from(lampas_shader::msltess::POSTTES_COUNTER_BYTES)
        .checked_add(records_bytes)
        .ok_or_else(|| metal("Metal tessellation capture buffer size overflows address space"))?;
    if let Some(cage) = &output.cage {
        let cage_end = u64::from(cage.base_offset)
            .checked_add(
                u64::from(cage.patch_stride)
                    .checked_mul(u64::from(cage.capacity).saturating_add(1))
                    .ok_or_else(|| {
                        metal("Metal tessellation capture cage buffer size overflows")
                    })?,
            )
            .ok_or_else(|| metal("Metal tessellation capture cage buffer size overflows"))?;
        buffer_end = buffer_end.max(cage_end);
    }
    let buffer_bytes = buffer_end
        .checked_add(256)
        .ok_or_else(|| metal("Metal tessellation capture buffer size overflows address space"))?;
    Ok(TessPlan {
        event,
        pipeline,
        shader,
        output,
        buffer_index,
        buffer_bytes,
        patch_control_points: draw.control_points,
        patch_start: draw.patch_start,
        patch_count: draw.patch_count,
        instance_count: draw.instance_count,
        base_instance: draw.base_instance,
        indirect: draw.indirect,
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
            &lampas_shader::msl::CompileOptions::default(),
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
