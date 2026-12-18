use std::collections::BTreeMap;

use lampas_core::ObjectId;
use lampas_frame::{Capture, DrawCall};
use lampas_model::vulkan::{DynamicKind, DynamicState, Object};

use crate::error::Error;
use crate::instrument::{Instrumentation, InstrumentedModule};
use crate::replay::{Boundary, Options, ValidationReport, merge_validation};

const STAGE_MESH_EXT: u32 = lampas_shader::ShaderStage::Mesh.vulkan_flag();
const STAGE_TASK_EXT: u32 = lampas_shader::ShaderStage::Task.vulkan_flag();
const STAGE_TESSELLATION_EVALUATION: u32 =
    lampas_shader::ShaderStage::TessellationEvaluation.vulkan_flag();

const RESTART_U8: u32 = 0xff;
const RESTART_U16: u32 = 0xffff;
const RESTART_U32: u32 = 0xffff_ffff;

#[derive(Clone, Debug)]
pub struct VertexExtraction {
    pub output: lampas_shader::vsout::VertexOutput,
    pub bytes: Vec<u8>,
    pub draws: Vec<lampas_frame::vsgeom::VsDraw>,
    pub topology: u32,
    pub patch_control_points: u32,
    pub restart: Option<u32>,
    pub mapping: lampas_shader::vsout::VertexMapping,
    pub validation: Option<ValidationReport>,
}

pub(crate) struct Sub {
    pub(crate) sub: u32,
    pub(crate) vertex_count: u32,
    pub(crate) index_count: u32,
    pub(crate) instance_count: u32,
    pub(crate) first_vertex: u32,
    pub(crate) first_index: u32,
    pub(crate) vertex_offset: i32,
    pub(crate) first_instance: u32,
    pub(crate) indexed: bool,
    pub(crate) max_index: u32,
    pub(crate) stream: Vec<u32>,
}

pub(crate) fn expand(
    index_buffer: Option<ObjectId>,
    call: &DrawCall,
    indexed: bool,
    contents: &BTreeMap<ObjectId, Vec<u8>>,
    restart: Option<u32>,
    index_offset: u64,
    index_type: u32,
) -> Result<Vec<Sub>, Error> {
    let mut raw: Vec<(u32, u32, u32, u32, u32, i32, u32)> = Vec::new();
    match call {
        DrawCall::Vertices {
            vertex_count,
            instance_count,
            first_vertex,
            first_instance,
        } => raw.push((
            *vertex_count,
            0,
            *instance_count,
            *first_vertex,
            0,
            0,
            *first_instance,
        )),
        DrawCall::Indexed {
            index_count,
            instance_count,
            first_index,
            vertex_offset,
            first_instance,
        } => raw.push((
            0,
            *index_count,
            *instance_count,
            0,
            *first_index,
            *vertex_offset,
            *first_instance,
        )),
        DrawCall::Multi {
            segments,
            instances,
            first_instance,
            indexed,
        } => {
            for segment in segments.iter() {
                raw.push((
                    if *indexed { 0 } else { segment.count },
                    if *indexed { segment.count } else { 0 },
                    *instances,
                    if *indexed { 0 } else { segment.first },
                    if *indexed { segment.first } else { 0 },
                    segment.vertex_offset,
                    *first_instance,
                ));
            }
        }
        DrawCall::Indirect {
            buffer,
            offset,
            draw_count,
            stride,
            indexed: indirect_indexed,
        } => expand_indirect(
            contents,
            *buffer,
            *offset,
            *draw_count,
            *stride,
            *indirect_indexed,
            &mut raw,
        )?,
        DrawCall::IndirectCount {
            buffer,
            offset,
            count_buffer,
            count_offset,
            max_draw_count,
            stride,
            indexed: indirect_indexed,
        } => {
            let data = contents
                .get(count_buffer)
                .ok_or(Error::MissingObject(count_buffer.raw()))?;
            let start = usize::try_from(*count_offset)
                .map_err(|_| Error::MissingObject(count_buffer.raw()))?;
            let Some(bytes) = data.get(start..start + 4) else {
                return Err(Error::MissingObject(count_buffer.raw()));
            };
            let count =
                u32::from_le_bytes(bytes.try_into().expect("four bytes")).min(*max_draw_count);
            expand_indirect(
                contents,
                *buffer,
                *offset,
                count,
                *stride,
                *indirect_indexed,
                &mut raw,
            )?;
        }
        _ => {
            return Err(Error::UnsupportedCommand(
                "vertex geometry export of this draw shape",
            ));
        }
    }
    let mut subs = Vec::new();
    for (
        sub_index,
        (
            vertex_count,
            index_count,
            instance_count,
            first_vertex,
            first_index,
            vertex_offset,
            first_instance,
        ),
    ) in raw.into_iter().enumerate()
    {
        if instance_count == 0 || (indexed && index_count == 0) || (!indexed && vertex_count == 0) {
            continue;
        }
        let mut max_index = vertex_count.saturating_sub(1);
        let mut stream = Vec::new();
        if indexed {
            let index_buffer = index_buffer.ok_or(Error::MissingObject(0))?;
            let data = contents
                .get(&index_buffer)
                .ok_or(Error::MissingObject(index_buffer.raw()))?;
            let width = index_width(index_type)?;
            let mut highest = 0u32;
            for position in 0..index_count {
                let byte = index_offset.saturating_add(
                    u64::from(first_index).saturating_add(u64::from(position)) * width,
                );
                let Some(value) = read_index(data, byte, width) else {
                    break;
                };
                if restart == Some(value) {
                    stream.push(u32::MAX);
                    continue;
                }
                highest = highest.max(value);
                stream.push(value);
            }
            max_index = highest;
        }
        subs.push(Sub {
            sub: sub_index as u32,
            vertex_count,
            index_count,
            instance_count,
            first_vertex,
            first_index,
            vertex_offset,
            first_instance,
            indexed,
            max_index,
            stream,
        });
    }
    Ok(subs)
}

fn expand_indirect(
    contents: &BTreeMap<ObjectId, Vec<u8>>,
    buffer: ObjectId,
    offset: u64,
    count: u32,
    stride: u32,
    indexed: bool,
    raw: &mut Vec<(u32, u32, u32, u32, u32, i32, u32)>,
) -> Result<(), Error> {
    let data = contents
        .get(&buffer)
        .ok_or(Error::MissingObject(buffer.raw()))?;
    let fields = if indexed { 5u64 } else { 4u64 };
    for sub in 0..count {
        let Some(base) = offset
            .checked_add(u64::from(sub) * u64::from(stride.max((fields * 4) as u32)))
            .and_then(|base| {
                base.checked_add(fields * 4)
                    .filter(|end| *end <= data.len() as u64)
                    .map(|_| base)
            })
        else {
            break;
        };
        let base = base as usize;
        let read = |field: usize| {
            u32::from_le_bytes(
                data[base + field * 4..base + field * 4 + 4]
                    .try_into()
                    .expect("four bytes"),
            )
        };
        if indexed {
            raw.push((0, read(0), read(1), 0, read(2), read(3) as i32, read(4)));
        } else {
            raw.push((read(0), 0, read(1), read(2), 0, 0, read(3)));
        }
    }
    Ok(())
}

fn index_width(index_type: u32) -> Result<u64, Error> {
    match index_type {
        1_000_264_000 => Ok(1),
        0 => Ok(2),
        1 => Ok(4),
        kind => Err(Error::UnsupportedCapture(format!(
            "vertex export cannot read index type {kind}"
        ))),
    }
}

fn read_index(data: &[u8], byte: u64, width: u64) -> Option<u32> {
    let start = usize::try_from(byte).ok()?;
    let end = start.checked_add(width as usize)?;
    let bytes = data.get(start..end)?;
    Some(match width {
        1 => u32::from(bytes[0]),
        2 => u32::from(u16::from_le_bytes(bytes.try_into().expect("two bytes"))),
        _ => u32::from_le_bytes(bytes.try_into().expect("four bytes")),
    })
}

struct VertexPlan {
    pipeline: ObjectId,
    stage_module: ObjectId,
    stage: u32,
    call: DrawCall,
    indexed: bool,
    topology: u32,
    patch_control_points: u32,
    restart: Option<u32>,
    index_type: u32,
    index_offset: u64,
    index_buffer: Option<ObjectId>,
    read_buffers: Vec<ObjectId>,
}

fn plan(capture: &Capture, frame: u32, event: u32) -> Result<VertexPlan, Error> {
    let model = lampas_frame::Frame::build(capture, frame)?;
    let entry = model
        .events
        .iter()
        .find(|candidate| candidate.id.raw() == event)
        .ok_or(Error::MissingEvent(event))?;
    let call = entry.draw.clone().ok_or(Error::MissingEvent(event))?;
    let pipeline = entry.pipeline.ok_or(Error::MissingEvent(event))?;
    let Some(object) = capture.objects.get(pipeline) else {
        return Err(Error::MissingObject(pipeline.raw()));
    };
    let Object::GraphicsPipeline(graphics) = &object.object else {
        return Err(Error::MissingObject(pipeline.raw()));
    };
    if graphics
        .stages
        .iter()
        .any(|stage| stage.stage == STAGE_MESH_EXT || stage.stage == STAGE_TASK_EXT)
    {
        return Err(Error::UnsupportedCapture(
            "vertex export applies to mesh pipelines through mesh extraction".to_owned(),
        ));
    }
    let geometry_flag = lampas_shader::ShaderStage::Geometry.vulkan_flag();
    if graphics
        .stages
        .iter()
        .any(|stage| stage.stage == geometry_flag)
    {
        return Err(Error::UnsupportedCapture(
            "vertex export of pipelines with a geometry shader".to_owned(),
        ));
    }
    let vertex_stage_flag = lampas_shader::ShaderStage::Vertex.vulkan_flag();
    let stage = graphics
        .stages
        .iter()
        .find(|stage| stage.stage == STAGE_TESSELLATION_EVALUATION)
        .or_else(|| {
            graphics
                .stages
                .iter()
                .find(|stage| stage.stage == vertex_stage_flag)
        })
        .ok_or_else(|| {
            Error::UnsupportedCapture(
                "vertex export found no vertex or tessellation evaluation shader stage".to_owned(),
            )
        })?;
    let state = entry.state.as_ref().ok_or(Error::MissingEvent(event))?;
    let topology = match state.dynamic_gated(graphics, DynamicKind::PrimitiveTopology) {
        Some(DynamicState::PrimitiveTopology(value)) => *value,
        _ => graphics.topology,
    };
    let restart_enable = match state.dynamic_gated(graphics, DynamicKind::PrimitiveRestartEnable) {
        Some(DynamicState::PrimitiveRestartEnable(enable)) => *enable,
        _ => graphics.primitive_restart,
    };
    let mut restart = None;
    let mut index_type = 1u32;
    let mut index_offset = 0u64;
    let mut index_buffer = None;
    if let Some(binding) = &state.index_buffer {
        index_type = binding.index_type;
        index_offset = binding.offset;
        index_buffer = Some(binding.buffer);
        let width_restart = match binding.index_type {
            0 => RESTART_U16,
            1 => RESTART_U32,
            1_000_264_000 => RESTART_U8,
            _ => RESTART_U32,
        };
        let value = match state.dynamic(DynamicKind::PrimitiveRestartIndex) {
            Some(DynamicState::PrimitiveRestartIndex(value)) => *value,
            _ => width_restart,
        };
        restart = restart_enable.then_some(value);
    }
    let indexed = matches!(
        call,
        DrawCall::Indexed { .. }
            | DrawCall::Indirect { indexed: true, .. }
            | DrawCall::IndirectCount { indexed: true, .. }
            | DrawCall::Multi { indexed: true, .. }
    );
    let mut read_buffers = Vec::new();
    if indexed {
        let buffer = index_buffer.ok_or_else(|| {
            Error::UnsupportedCapture(
                "vertex export of an indexed draw without an index buffer".to_owned(),
            )
        })?;
        read_buffers.push(buffer);
    }
    match &call {
        DrawCall::Indirect { buffer, .. } => read_buffers.push(*buffer),
        DrawCall::IndirectCount {
            buffer,
            count_buffer,
            ..
        } => {
            read_buffers.push(*buffer);
            read_buffers.push(*count_buffer);
        }
        _ => {}
    }
    let patch_control_points = match state.dynamic_gated(graphics, DynamicKind::PatchControlPoints)
    {
        Some(DynamicState::PatchControlPoints(points)) => *points,
        _ => graphics.patch_control_points,
    };
    Ok(VertexPlan {
        pipeline,
        stage_module: stage.module,
        stage: stage.stage,
        call,
        indexed,
        topology,
        patch_control_points,
        restart,
        index_type,
        index_offset,
        index_buffer,
        read_buffers,
    })
}

pub fn extract_vertex(
    capture: &Capture,
    event: u32,
    depth: u32,
    frame: u32,
    validate: bool,
) -> Result<VertexExtraction, Error> {
    let plan = plan(capture, frame, event)?;
    let mut ranges = Vec::new();
    for buffer in &plan.read_buffers {
        let Some(entry) = capture.objects.get(*buffer) else {
            return Err(Error::MissingObject(buffer.raw()));
        };
        let Object::Buffer(object) = &entry.object else {
            return Err(Error::MissingObject(buffer.raw()));
        };
        ranges.push(crate::replay::BufferRange {
            buffer: *buffer,
            offset: 0,
            size: object.size,
        });
    }
    let options = || Options {
        compare: false,
        validate,
        profile: false,
        boundary: Some(Boundary {
            event,
            depth,
            resource: None,
            probe: None,
        }),
        target: None,
        frame: Some(frame),
        variant: None,
        overrides: Default::default(),
    };
    let mut contents: BTreeMap<ObjectId, Vec<u8>> = BTreeMap::new();
    let mut validation = None;
    if !ranges.is_empty() {
        let read = crate::replay::read_buffers(capture, &options(), &ranges)?;
        merge_validation(&mut validation, read.validation);
        for read in read.value {
            contents.insert(read.buffer, read.data);
        }
    }
    let subs = expand(
        plan.index_buffer,
        &plan.call,
        plan.indexed,
        &contents,
        plan.restart,
        plan.index_offset,
        plan.index_type,
    )?;
    if subs.is_empty() {
        return Err(Error::UnsupportedCapture(
            "vertex export found no draw to capture".to_owned(),
        ));
    }
    let mut low = 0u64;
    let mut high = 0u64;
    let mut first_instance = u32::MAX;
    let mut last_instance = 0u64;
    for sub in &subs {
        let offset = i64::from(sub.vertex_offset);
        let first = i64::from(sub.first_vertex) + offset;
        let span_low = first.max(0) as u64;
        let end = first + i64::from(sub.max_index) + 1;
        let span_high = end.max(0) as u64;
        if first_instance == u32::MAX {
            low = span_low;
            high = span_high;
        }
        low = low.min(span_low);
        high = high.max(span_high);
        first_instance = first_instance.min(sub.first_instance);
        last_instance =
            last_instance.max(u64::from(sub.first_instance) + u64::from(sub.instance_count.max(1)));
    }
    let span = high.saturating_sub(low);
    if span == 0 {
        return Err(Error::UnsupportedCapture(
            "vertex export found an empty vertex range".to_owned(),
        ));
    }
    if span > u64::from(u32::MAX) {
        return Err(Error::UnsupportedCapture(
            "vertex export range exceeds four billion vertices".to_owned(),
        ));
    }
    let instance_span = last_instance
        .saturating_sub(u64::from(first_instance))
        .max(1);
    let total = span.saturating_mul(instance_span);
    if total > (1u64 << 31) {
        return Err(Error::UnsupportedCapture(
            "vertex export invocation count exceeds memory bounds".to_owned(),
        ));
    }
    let mapping = lampas_shader::vsout::VertexMapping {
        span: span as u32,
        vertex_base: low as u32,
        instance_base: first_instance,
    };
    let Some(shader_entry) = capture.objects.get(plan.stage_module) else {
        return Err(Error::MissingObject(plan.stage_module.raw()));
    };
    let Object::Shader(shader) = &shader_entry.object else {
        return Err(Error::MissingObject(plan.stage_module.raw()));
    };
    let instrumented = lampas_shader::vsout::instrument_vertex(&shader.code, &mapping, None)
        .map_err(|error| Error::UnsupportedCapture(format!("vertex instrumentation: {error}")))?;
    let stride = u64::from(instrumented.output.stride);
    let size = total
        .checked_mul(stride)
        .ok_or_else(|| Error::UnsupportedCapture("vertex export size overflow".to_owned()))?;
    let instrumentation = Instrumentation {
        modules: vec![InstrumentedModule {
            pipeline: plan.pipeline,
            destination: plan.pipeline,
            stage: plan.stage,
            module: ObjectId::from_raw(0x7fff_2000 + plan.pipeline.raw()),
            original: plan.stage_module,
            spirv: instrumented.spirv.clone(),
            spec_id: instrumented.output.spec_id,
        }],
        size: size.max(1),
        mesh_output: None,
        task_output: None,
        slots: total,
        prefixes: Vec::new(),
        fill: Some(0),
        prefill: Vec::new(),
    };
    let output = crate::replay::execute_instrumented(capture, &options(), &instrumentation, None)?;
    merge_validation(&mut validation, output.validation);
    let bytes = &output.value;
    let bytes = bytes[..(size.min(bytes.len() as u64)) as usize].to_vec();
    let draws = subs
        .into_iter()
        .map(|sub| lampas_frame::vsgeom::VsDraw {
            sub: sub.sub,
            indexed: sub.indexed,
            vertex_count: sub.vertex_count,
            index_count: sub.index_count,
            instance_count: sub.instance_count,
            first_vertex: sub.first_vertex,
            first_index: sub.first_index,
            vertex_offset: sub.vertex_offset,
            first_instance: sub.first_instance,
            index: sub.stream,
        })
        .collect();
    Ok(VertexExtraction {
        output: instrumented.output,
        bytes,
        draws,
        topology: plan.topology,
        patch_control_points: plan.patch_control_points,
        restart: plan.restart,
        mapping,
        validation,
    })
}
