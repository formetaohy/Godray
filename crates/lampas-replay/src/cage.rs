use std::collections::BTreeMap;

use lampas_core::ObjectId;
use lampas_frame::Capture;
use lampas_model::vulkan::{DynamicKind, DynamicState, Object};

use crate::error::Error;
use crate::instrument::{Instrumentation, InstrumentedModule};
use crate::replay::{Boundary, Options, ValidationReport, merge_validation};

#[derive(Clone, Debug)]
pub struct CageExtraction {
    pub output: lampas_shader::tcsout::InstrumentedControl,
    pub bytes: Vec<u8>,
    pub patches: u32,
    pub instances: u32,
    pub mapping: lampas_shader::tcsout::PatchMapping,
    pub validation: Option<ValidationReport>,
}

struct CagePlan {
    pipeline: ObjectId,
    vertex_module: ObjectId,
    vertex_stage: u32,
    stage_module: ObjectId,
    stage: u32,
    patch_control_points: u32,
    index_buffer: Option<ObjectId>,
    index_type: u32,
    index_offset: u64,
    restart: Option<u32>,
    call: lampas_frame::DrawCall,
    read_buffers: Vec<ObjectId>,
}

fn plan(capture: &Capture, frame: u32, event: u32) -> Result<CagePlan, Error> {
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
    let control_flag = lampas_shader::ShaderStage::TessellationControl.vulkan_flag();
    let vertex_flag = lampas_shader::ShaderStage::Vertex.vulkan_flag();
    let vertex = graphics
        .stages
        .iter()
        .find(|stage| stage.stage == vertex_flag)
        .ok_or_else(|| {
            Error::UnsupportedCapture("control cage export found no vertex shader stage".to_owned())
        })?;
    let stage = graphics
        .stages
        .iter()
        .find(|stage| stage.stage == control_flag)
        .ok_or_else(|| {
            Error::UnsupportedCapture(
                "control cage export found no tessellation control shader stage".to_owned(),
            )
        })?;
    let state = entry.state.as_ref().ok_or(Error::MissingEvent(event))?;
    let patch_control_points = match state.dynamic_gated(graphics, DynamicKind::PatchControlPoints)
    {
        Some(DynamicState::PatchControlPoints(points)) => *points,
        _ => graphics.patch_control_points,
    };
    if patch_control_points == 0 {
        return Err(Error::UnsupportedCapture(
            "control cage export requires tessellation patch primitives".to_owned(),
        ));
    }
    let mut index_buffer = None;
    let mut index_type = 1u32;
    let mut index_offset = 0u64;
    let mut restart = None;
    if let Some(binding) = &state.index_buffer {
        index_type = binding.index_type;
        index_offset = binding.offset;
        index_buffer = Some(binding.buffer);
        let width_restart = match binding.index_type {
            0 => 0xffffu32,
            1 => 0xffff_ffff,
            1_000_264_000 => 0xff,
            _ => 0xffff_ffff,
        };
        let restart_enable =
            match state.dynamic_gated(graphics, DynamicKind::PrimitiveRestartEnable) {
                Some(DynamicState::PrimitiveRestartEnable(enable)) => *enable,
                _ => graphics.primitive_restart,
            };
        let value = match state.dynamic(DynamicKind::PrimitiveRestartIndex) {
            Some(DynamicState::PrimitiveRestartIndex(value)) => *value,
            _ => width_restart,
        };
        restart = restart_enable.then_some(value);
    }
    let indexed = matches!(
        call,
        lampas_frame::DrawCall::Indexed { .. }
            | lampas_frame::DrawCall::Indirect { indexed: true, .. }
            | lampas_frame::DrawCall::IndirectCount { indexed: true, .. }
            | lampas_frame::DrawCall::Multi { indexed: true, .. }
    );
    let mut read_buffers = Vec::new();
    if indexed {
        let buffer = index_buffer.ok_or_else(|| {
            Error::UnsupportedCapture(
                "control cage export of an indexed draw without an index buffer".to_owned(),
            )
        })?;
        read_buffers.push(buffer);
    }
    match &call {
        lampas_frame::DrawCall::Indirect { buffer, .. } => read_buffers.push(*buffer),
        lampas_frame::DrawCall::IndirectCount {
            buffer,
            count_buffer,
            ..
        } => {
            read_buffers.push(*buffer);
            read_buffers.push(*count_buffer);
        }
        lampas_frame::DrawCall::Vertices { .. }
        | lampas_frame::DrawCall::Indexed { .. }
        | lampas_frame::DrawCall::Multi { .. } => {}
        _ => {
            return Err(Error::UnsupportedCapture(
                "control cage export of this draw shape".to_owned(),
            ));
        }
    }
    Ok(CagePlan {
        pipeline,
        vertex_module: vertex.module,
        vertex_stage: vertex.stage,
        stage_module: stage.module,
        stage: stage.stage,
        patch_control_points,
        index_buffer,
        index_type,
        index_offset,
        restart,
        call,
        read_buffers,
    })
}

pub fn extract_cage(
    capture: &Capture,
    event: u32,
    depth: u32,
    frame: u32,
    validate: bool,
) -> Result<CageExtraction, Error> {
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
    let indexed = matches!(
        plan.call,
        lampas_frame::DrawCall::Indexed { .. }
            | lampas_frame::DrawCall::Indirect { indexed: true, .. }
            | lampas_frame::DrawCall::IndirectCount { indexed: true, .. }
            | lampas_frame::DrawCall::Multi { indexed: true, .. }
    );
    let subs = crate::postvs::expand(
        plan.index_buffer,
        &plan.call,
        indexed,
        &contents,
        plan.restart,
        plan.index_offset,
        plan.index_type,
    )?;
    if subs.is_empty() {
        return Err(Error::UnsupportedCapture(
            "control cage export found no draw to capture".to_owned(),
        ));
    }
    let points = u64::from(plan.patch_control_points);
    let mut layout: Option<(u32, u32)> = None;
    let mut per_instance = 0u64;
    for sub in &subs {
        let elements = if sub.indexed {
            u64::from(sub.index_count)
        } else {
            u64::from(sub.vertex_count)
        };
        if elements % points != 0 {
            return Err(Error::UnsupportedCapture(
                "control cage export found a partial patch in the draw".to_owned(),
            ));
        }
        let sub_instances = sub.instance_count.max(1);
        match layout {
            Some((first_instance, instances))
                if first_instance != sub.first_instance || instances != sub_instances =>
            {
                return Err(Error::UnsupportedCapture(
                    "control cage export requires uniform instance ranges across sub-draws"
                        .to_owned(),
                ));
            }
            Some(_) => {}
            None => layout = Some((sub.first_instance, sub_instances)),
        }
        per_instance = per_instance.checked_add(elements / points).ok_or_else(|| {
            Error::UnsupportedCapture(
                "control cage export patch count exceeds memory bounds".to_owned(),
            )
        })?;
    }
    let (instance_base, instances) = layout.ok_or_else(|| {
        Error::UnsupportedCapture("control cage export found no draw to capture".to_owned())
    })?;
    let patches = per_instance
        .checked_mul(u64::from(instances))
        .ok_or_else(|| {
            Error::UnsupportedCapture(
                "control cage export patch count exceeds memory bounds".to_owned(),
            )
        })?;
    if patches == 0 {
        return Err(Error::UnsupportedCapture(
            "control cage export found no complete patch in the draw".to_owned(),
        ));
    }
    if patches > u64::from(u32::MAX) {
        return Err(Error::UnsupportedCapture(
            "control cage export patch count exceeds memory bounds".to_owned(),
        ));
    }
    let patches = patches as u32;
    let needs_forwarding = instances > 1 || instance_base != 0;
    let mut modules = Vec::new();
    let mut instance_location = None;
    if needs_forwarding {
        let vertex_entry = capture.objects.get(plan.vertex_module);
        let Some(vertex_entry) = vertex_entry else {
            return Err(Error::MissingObject(plan.vertex_module.raw()));
        };
        let Object::Shader(vertex_shader) = &vertex_entry.object else {
            return Err(Error::MissingObject(plan.vertex_module.raw()));
        };
        let forwarded = lampas_shader::gsout::forward_instance(&vertex_shader.code, instance_base)
            .map_err(|error| {
                Error::UnsupportedCapture(format!("instance forwarding instrumentation: {error}"))
            })?
            .ok_or_else(|| {
                Error::UnsupportedCapture(
                    "control cage export found no vertex stage to forward the instance index"
                        .to_owned(),
                )
            })?;
        instance_location = Some(forwarded.location);
        modules.push(InstrumentedModule {
            pipeline: plan.pipeline,
            destination: plan.pipeline,
            stage: plan.vertex_stage,
            module: ObjectId::from_raw(0x7fff_2000 + plan.pipeline.raw()),
            original: plan.vertex_module,
            spirv: forwarded.spirv,
            spec_id: 0,
        });
    }
    let Some(shader_entry) = capture.objects.get(plan.stage_module) else {
        return Err(Error::MissingObject(plan.stage_module.raw()));
    };
    let Object::Shader(shader) = &shader_entry.object else {
        return Err(Error::MissingObject(plan.stage_module.raw()));
    };
    let mapping = lampas_shader::tcsout::PatchMapping {
        span: patches,
        patch_base: 0,
        instance_span: patches / instances.max(1),
        instance_input: instance_location,
    };
    let instrumented = lampas_shader::tcsout::instrument_control(&shader.code, &mapping, None)
        .map_err(|error| {
            Error::UnsupportedCapture(format!("control cage instrumentation: {error}"))
        })?;
    let stride = u64::from(instrumented.stride);
    let slots = u64::from(patches) * u64::from(instrumented.output_vertices.max(1));
    let size = slots
        .checked_mul(stride)
        .ok_or_else(|| Error::UnsupportedCapture("control cage export size overflow".to_owned()))?;
    modules.push(InstrumentedModule {
        pipeline: plan.pipeline,
        destination: plan.pipeline,
        stage: plan.stage,
        module: ObjectId::from_raw(0x7fff_3000 + plan.pipeline.raw()),
        original: plan.stage_module,
        spirv: instrumented.spirv.clone(),
        spec_id: instrumented.spec_id,
    });
    let instrumentation = Instrumentation {
        modules,
        size: size.max(1),
        mesh_output: None,
        task_output: None,
        slots,
        prefixes: Vec::new(),
        fill: Some(0),
        prefill: Vec::new(),
    };
    let executed =
        crate::replay::execute_instrumented(capture, &options(), &instrumentation, None)?;
    merge_validation(&mut validation, executed.validation);
    let bytes = &executed.value;
    let bytes = bytes[..(size.min(bytes.len() as u64)) as usize].to_vec();
    Ok(CageExtraction {
        output: instrumented,
        bytes,
        patches,
        instances,
        mapping,
        validation,
    })
}
