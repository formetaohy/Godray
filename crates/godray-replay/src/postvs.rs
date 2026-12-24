use std::collections::BTreeMap;

use godray_core::ObjectId;
use godray_frame::{Capture, DrawCall};
use godray_model::vulkan::{DynamicKind, DynamicState, Object};

use crate::error::Error;
use crate::instrument::{Instrumentation, InstrumentedModule};
use crate::replay::{Boundary, Options, ValidationReport, merge_validation};

const STAGE_MESH_EXT: u32 = godray_shader::ShaderStage::Mesh.vulkan_flag();
const STAGE_TASK_EXT: u32 = godray_shader::ShaderStage::Task.vulkan_flag();
const STAGE_TESSELLATION_EVALUATION: u32 =
    godray_shader::ShaderStage::TessellationEvaluation.vulkan_flag();

const RESTART_U8: u32 = 0xff;
const RESTART_U16: u32 = 0xffff;
const RESTART_U32: u32 = 0xffff_ffff;

#[derive(Clone, Debug)]
pub struct VertexExtraction {
    pub output: godray_shader::vsout::VertexOutput,
    pub bytes: Vec<u8>,
    pub draws: Vec<godray_frame::vsgeom::VsDraw>,
    pub topology: u32,
    pub patch_control_points: u32,
    pub restart: Option<u32>,
    pub mapping: godray_shader::vsout::VertexMapping,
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

pub(crate) fn complete_generated_contents(
    capture: &Capture,
    options: &Options,
    call: &DrawCall,
    contents: &mut BTreeMap<ObjectId, Vec<u8>>,
    validation: &mut Option<ValidationReport>,
) -> Result<(), Error> {
    let DrawCall::Generated { invocation, .. } = call else {
        return Ok(());
    };
    let referenced = invocation
        .referenced_buffers(capture, contents)
        .map_err(|error| Error::UnsupportedCapture(format!("generated commands: {error}")))?;
    let mut ranges = Vec::new();
    for buffer in referenced {
        if contents.contains_key(&buffer) {
            continue;
        }
        let Some(entry) = capture.objects.get(buffer) else {
            return Err(Error::MissingObject(buffer.raw()));
        };
        let Object::Buffer(object) = &entry.object else {
            return Err(Error::MissingObject(buffer.raw()));
        };
        ranges.push(crate::replay::BufferRange {
            buffer,
            offset: 0,
            size: object.size,
        });
    }
    if ranges.is_empty() {
        return Ok(());
    }
    let read = crate::replay::read_buffers(capture, options, &ranges)?;
    merge_validation(validation, read.validation);
    for read in read.value {
        contents.insert(read.buffer, read.data);
    }
    Ok(())
}

fn read_index_stream(
    contents: &BTreeMap<ObjectId, Vec<u8>>,
    buffer: ObjectId,
    offset: u64,
    width: u64,
    count: u32,
    first_index: u32,
    restart: Option<u32>,
) -> Result<(u32, Vec<u32>), Error> {
    let data = contents
        .get(&buffer)
        .ok_or(Error::MissingObject(buffer.raw()))?;
    let mut stream = Vec::with_capacity(count as usize);
    let mut highest = 0u32;
    for position in 0..count {
        let byte = offset
            .saturating_add(u64::from(first_index).saturating_add(u64::from(position)) * width);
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
    Ok((highest, stream))
}

fn expand_generated(
    capture: &Capture,
    invocation: &godray_frame::dgc::GeneratedInvocation,
    contents: &BTreeMap<ObjectId, Vec<u8>>,
    index_buffer: Option<ObjectId>,
    restart: Option<u32>,
    index_offset: u64,
    index_type: u32,
) -> Result<Vec<Sub>, Error> {
    let decoded = invocation
        .decode(capture, contents)
        .map_err(|error| Error::UnsupportedCapture(format!("generated commands: {error}")))?;
    let mut subs = Vec::new();
    for draw in decoded {
        if draw.instance_count == 0
            || (draw.indexed && draw.index_count == 0)
            || (!draw.indexed && draw.vertex_count == 0)
        {
            continue;
        }
        let mut max_index = draw.vertex_count.saturating_sub(1);
        let mut stream = Vec::new();
        if draw.indexed {
            let (buffer, offset, width, restart) = match draw.index {
                Some(index) => (
                    index.buffer,
                    index.offset,
                    u64::from(index.format.bytes()),
                    restart.map(|_| index.format.restart()),
                ),
                None => {
                    let buffer = index_buffer.ok_or(Error::MissingObject(0))?;
                    (buffer, index_offset, index_width(index_type)?, restart)
                }
            };
            let (highest, values) = read_index_stream(
                contents,
                buffer,
                offset,
                width,
                draw.index_count,
                draw.first_index,
                restart,
            )?;
            max_index = highest;
            stream = values;
        }
        subs.push(Sub {
            sub: draw.sub,
            vertex_count: draw.vertex_count,
            index_count: draw.index_count,
            instance_count: draw.instance_count,
            first_vertex: draw.first_vertex,
            first_index: draw.first_index,
            vertex_offset: draw.vertex_offset,
            first_instance: draw.first_instance,
            indexed: draw.indexed,
            max_index,
            stream,
        });
    }
    Ok(subs)
}

pub(crate) fn expand(
    capture: &Capture,
    index_buffer: Option<ObjectId>,
    call: &DrawCall,
    indexed: bool,
    contents: &BTreeMap<ObjectId, Vec<u8>>,
    restart: Option<u32>,
    index_offset: u64,
    index_type: u32,
) -> Result<Vec<Sub>, Error> {
    if let DrawCall::Generated { invocation, .. } = call {
        return expand_generated(
            capture,
            invocation,
            contents,
            index_buffer,
            restart,
            index_offset,
            index_type,
        );
    }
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
            let width = index_width(index_type)?;
            let (highest, values) = read_index_stream(
                contents,
                index_buffer,
                index_offset,
                width,
                index_count,
                first_index,
                restart,
            )?;
            max_index = highest;
            stream = values;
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
    stride: u64,
    indexed: bool,
    raw: &mut Vec<(u32, u32, u32, u32, u32, i32, u32)>,
) -> Result<(), Error> {
    let data = contents
        .get(&buffer)
        .ok_or(Error::MissingObject(buffer.raw()))?;
    let fields = if indexed { 5u64 } else { 4u64 };
    for sub in 0..count {
        let Some(base) = offset
            .checked_add(u64::from(sub) * stride.max(fields * 4))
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
    stage: crate::shader_probe::StageRef,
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

fn plan(
    capture: &Capture,
    frame: u32,
    event: u32,
    requested: Option<godray_shader::ShaderStage>,
) -> Result<VertexPlan, Error> {
    let model = godray_frame::Frame::build(capture, frame)?;
    let entry = model
        .events
        .iter()
        .find(|candidate| candidate.id.raw() == event)
        .ok_or(Error::MissingEvent(event))?;
    let call = entry.draw.clone().ok_or(Error::MissingEvent(event))?;
    let pipeline = crate::shader_probe::graphics_pipeline(capture, entry)?;
    if crate::shader_probe::has_stage(capture, entry, STAGE_MESH_EXT)
        || crate::shader_probe::has_stage(capture, entry, STAGE_TASK_EXT)
    {
        return Err(Error::UnsupportedCapture(
            "vertex export applies to mesh pipelines through mesh extraction".to_owned(),
        ));
    }
    let vertex_stage_flag = godray_shader::ShaderStage::Vertex.vulkan_flag();
    let stage_flag = match requested {
        Some(godray_shader::ShaderStage::Vertex) => vertex_stage_flag,
        Some(godray_shader::ShaderStage::TessellationEvaluation) => STAGE_TESSELLATION_EVALUATION,
        Some(other) => {
            return Err(Error::UnsupportedCapture(format!(
                "vertex export does not support the {} shader stage",
                other.name()
            )));
        }
        None => match crate::shader_probe::has_stage(capture, entry, STAGE_TESSELLATION_EVALUATION)
        {
            true => STAGE_TESSELLATION_EVALUATION,
            false => vertex_stage_flag,
        },
    };
    let stage =
        crate::shader_probe::stage_ref_opt(capture, entry, stage_flag)?.ok_or_else(|| {
            Error::UnsupportedCapture(
                "vertex export found no vertex or tessellation evaluation shader stage".to_owned(),
            )
        })?;
    let state = entry.state.as_ref().ok_or(Error::MissingEvent(event))?;
    let topology = crate::shader_probe::topology(state, pipeline, event)?;
    let restart_enable = crate::shader_probe::primitive_restart_enable(state, pipeline);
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
    ) || match &call {
        DrawCall::Generated { action, .. } => action.indexed(),
        _ => false,
    };
    let generated = matches!(&call, DrawCall::Generated { .. });
    let mut read_buffers = Vec::new();
    let mut push_buffer = |buffer: ObjectId| {
        if !read_buffers.contains(&buffer) {
            read_buffers.push(buffer);
        }
    };
    if let Some(buffer) = index_buffer
        && (indexed || generated)
    {
        push_buffer(buffer);
    }
    if indexed && index_buffer.is_none() && !generated {
        return Err(Error::UnsupportedCapture(
            "vertex export of an indexed draw without an index buffer".to_owned(),
        ));
    }
    match &call {
        DrawCall::Indirect { buffer, .. } => push_buffer(*buffer),
        DrawCall::IndirectCount {
            buffer,
            count_buffer,
            ..
        } => {
            push_buffer(*buffer);
            push_buffer(*count_buffer);
        }
        DrawCall::Generated {
            invocation, action, ..
        } => {
            if !matches!(
                action,
                godray_model::vulkan::GeneratedAction::Draw
                    | godray_model::vulkan::GeneratedAction::DrawIndexed
                    | godray_model::vulkan::GeneratedAction::DrawCount
                    | godray_model::vulkan::GeneratedAction::DrawIndexedCount
            ) {
                return Err(Error::UnsupportedCapture(
                    "vertex export of this draw shape".to_owned(),
                ));
            }
            for buffer in invocation.primary_buffers() {
                push_buffer(buffer);
            }
        }
        _ => {}
    }
    let patch_control_points = crate::shader_probe::patch_control_points(state, pipeline);
    Ok(VertexPlan {
        stage,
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
    extract_vertex_with_stage(capture, event, depth, frame, validate, None)
}

pub fn extract_vertex_stage(
    capture: &Capture,
    event: u32,
    depth: u32,
    frame: u32,
    validate: bool,
    stage: godray_shader::ShaderStage,
) -> Result<VertexExtraction, Error> {
    extract_vertex_with_stage(capture, event, depth, frame, validate, Some(stage))
}

fn extract_vertex_with_stage(
    capture: &Capture,
    event: u32,
    depth: u32,
    frame: u32,
    validate: bool,
    requested: Option<godray_shader::ShaderStage>,
) -> Result<VertexExtraction, Error> {
    let plan = plan(capture, frame, event, requested)?;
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
        profile_counters: false,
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
        state: Default::default(),
        image_compare: None,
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
    complete_generated_contents(
        capture,
        &options(),
        &plan.call,
        &mut contents,
        &mut validation,
    )?;
    let subs = expand(
        capture,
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
    let mapping = godray_shader::vsout::VertexMapping {
        span: span as u32,
        vertex_base: low as u32,
        instance_base: first_instance,
        instance_span: instance_span as u32,
    };
    let code = crate::shader_probe::stage_code(capture, &plan.stage)?;
    let instrumented = godray_shader::vsout::instrument_vertex(&code, &mapping, None)
        .map_err(|error| Error::UnsupportedCapture(format!("vertex instrumentation: {error}")))?;
    let stride = u64::from(instrumented.output.stride);
    let reserved = total
        .checked_add(1)
        .ok_or_else(|| Error::UnsupportedCapture("vertex export size overflow".to_owned()))?;
    let size = reserved
        .checked_mul(stride)
        .ok_or_else(|| Error::UnsupportedCapture("vertex export size overflow".to_owned()))?;
    let instrumentation = Instrumentation {
        modules: vec![InstrumentedModule {
            pipeline: plan.stage.target,
            destination: plan.stage.target,
            stage: plan.stage.stage,
            module: ObjectId::from_raw(0x7fff_2000 + plan.stage.target.raw()),
            original: plan.stage.module,
            spirv: instrumented.spirv.clone(),
            spec_id: instrumented.output.spec_id,
            patch: crate::instrument::ModulePatch::Stage,
            offset: 0,
            tag: None,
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
        .map(|sub| godray_frame::vsgeom::VsDraw {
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
