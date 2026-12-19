use std::collections::BTreeMap;

use lampas_core::ObjectId;
use lampas_frame::{Capture, DrawCall};
use lampas_model::vulkan::{DynamicKind, DynamicState, Object};
use lampas_shader::tesout::{TABLE_ENTRY_BYTES, TABLE_HEADER_BYTES};

use crate::error::Error;
use crate::instrument::{Instrumentation, InstrumentedModule};
use crate::replay::{Boundary, Options, ValidationReport, merge_validation};

const STAGE_VERTEX: u32 = lampas_shader::ShaderStage::Vertex.vulkan_flag();
const STAGE_TESSELLATION_CONTROL: u32 =
    lampas_shader::ShaderStage::TessellationControl.vulkan_flag();
const STAGE_TESSELLATION_EVALUATION: u32 =
    lampas_shader::ShaderStage::TessellationEvaluation.vulkan_flag();
const STAGE_MESH_EXT: u32 = lampas_shader::ShaderStage::Mesh.vulkan_flag();
const STAGE_TASK_EXT: u32 = lampas_shader::ShaderStage::Task.vulkan_flag();
const STAGE_GEOMETRY: u32 = lampas_shader::ShaderStage::Geometry.vulkan_flag();

#[derive(Clone, Debug)]
pub struct TessExtraction {
    pub output: lampas_shader::tesout::InstrumentedEvaluation,
    pub control: lampas_shader::tcsout::InstrumentedControl,
    pub control_bytes: Vec<u8>,
    pub bytes: Vec<u8>,
    pub vertex_base: u64,
    pub patches: u32,
    pub instances: u32,
    pub control_points: u32,
    pub mode: lampas_shader::tesout::TessMode,
    pub validation: Option<ValidationReport>,
}

struct TessPlan {
    vertex: crate::shader_probe::StageRef,
    control: crate::shader_probe::StageRef,
    evaluation: crate::shader_probe::StageRef,
    control_points: u32,
    index_buffer: Option<ObjectId>,
    index_type: u32,
    index_offset: u64,
    restart: Option<u32>,
    call: DrawCall,
    read_buffers: Vec<ObjectId>,
}

fn plan(capture: &Capture, frame: u32, event: u32) -> Result<TessPlan, Error> {
    let model = lampas_frame::Frame::build(capture, frame)?;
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
            "tessellation export applies to mesh pipelines through mesh extraction".to_owned(),
        ));
    }
    if crate::shader_probe::has_stage(capture, entry, STAGE_GEOMETRY) {
        return Err(Error::UnsupportedCapture(
            "tessellation export of pipelines with a geometry shader".to_owned(),
        ));
    }
    let vertex =
        crate::shader_probe::stage_ref_opt(capture, entry, STAGE_VERTEX)?.ok_or_else(|| {
            Error::UnsupportedCapture("tessellation export found no vertex shader stage".to_owned())
        })?;
    let control = crate::shader_probe::stage_ref_opt(capture, entry, STAGE_TESSELLATION_CONTROL)?
        .ok_or_else(|| {
        Error::UnsupportedCapture(
            "tessellation export found no tessellation control shader stage".to_owned(),
        )
    })?;
    let evaluation =
        crate::shader_probe::stage_ref_opt(capture, entry, STAGE_TESSELLATION_EVALUATION)?
            .ok_or_else(|| {
                Error::UnsupportedCapture(
                    "tessellation export found no tessellation evaluation shader stage".to_owned(),
                )
            })?;
    let state = entry.state.as_ref().ok_or(Error::MissingEvent(event))?;
    let control_points = crate::shader_probe::patch_control_points(state, pipeline);
    if control_points == 0 {
        return Err(Error::UnsupportedCapture(
            "tessellation export requires tessellation patch primitives".to_owned(),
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
        let restart_enable = crate::shader_probe::primitive_restart_enable(state, pipeline);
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
            "tessellation export of an indexed draw without an index buffer".to_owned(),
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
        DrawCall::Vertices { .. } | DrawCall::Indexed { .. } | DrawCall::Multi { .. } => {}
        DrawCall::Generated {
            invocation, action, ..
        } => {
            if !matches!(
                action,
                lampas_model::vulkan::GeneratedAction::Draw
                    | lampas_model::vulkan::GeneratedAction::DrawIndexed
                    | lampas_model::vulkan::GeneratedAction::DrawCount
                    | lampas_model::vulkan::GeneratedAction::DrawIndexedCount
            ) {
                return Err(Error::UnsupportedCapture(
                    "tessellation export of this draw shape".to_owned(),
                ));
            }
            for buffer in invocation.primary_buffers() {
                push_buffer(buffer);
            }
        }
        _ => {
            return Err(Error::UnsupportedCapture(
                "tessellation export of this draw shape".to_owned(),
            ));
        }
    }
    Ok(TessPlan {
        vertex,
        control,
        evaluation,
        control_points,
        index_buffer,
        index_type,
        index_offset,
        restart,
        call,
        read_buffers,
    })
}

pub fn event_has_tessellation(capture: &Capture, event: &lampas_frame::Event) -> bool {
    crate::shader_probe::has_stage(capture, event, STAGE_TESSELLATION_EVALUATION)
}

fn options_of(event: u32, depth: u32, frame: u32, validate: bool) -> Options {
    Options {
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
        state: Default::default(),
    }
}

pub fn extract_tessellation(
    capture: &Capture,
    event: u32,
    depth: u32,
    frame: u32,
    validate: bool,
) -> Result<TessExtraction, Error> {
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
    let options = || options_of(event, depth, frame, validate);
    let mut contents: BTreeMap<ObjectId, Vec<u8>> = BTreeMap::new();
    let mut validation = None;
    if !ranges.is_empty() {
        let read = crate::replay::read_buffers(capture, &options(), &ranges)?;
        merge_validation(&mut validation, read.validation);
        for read in read.value {
            contents.insert(read.buffer, read.data);
        }
    }
    crate::postvs::complete_generated_contents(
        capture,
        &options(),
        &plan.call,
        &mut contents,
        &mut validation,
    )?;
    let indexed = matches!(
        plan.call,
        DrawCall::Indexed { .. }
            | DrawCall::Indirect { indexed: true, .. }
            | DrawCall::IndirectCount { indexed: true, .. }
            | DrawCall::Multi { indexed: true, .. }
    ) || matches!(
        &plan.call,
        DrawCall::Generated { action, .. } if action.indexed()
    );
    let subs = crate::postvs::expand(
        capture,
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
            "tessellation export found no draw to capture".to_owned(),
        ));
    }
    let points = u64::from(plan.control_points);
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
                "tessellation export found a partial patch in the draw".to_owned(),
            ));
        }
        let sub_instances = sub.instance_count.max(1);
        match layout {
            Some((first_instance, instances))
                if first_instance != sub.first_instance || instances != sub_instances =>
            {
                return Err(Error::UnsupportedCapture(
                    "tessellation export requires uniform instance ranges across sub-draws"
                        .to_owned(),
                ));
            }
            Some(_) => {}
            None => layout = Some((sub.first_instance, sub_instances)),
        }
        per_instance = per_instance.checked_add(elements / points).ok_or_else(|| {
            Error::UnsupportedCapture(
                "tessellation export patch count exceeds memory bounds".to_owned(),
            )
        })?;
    }
    let (instance_base, instances) = layout.ok_or_else(|| {
        Error::UnsupportedCapture("tessellation export found no draw to capture".to_owned())
    })?;
    let patches = per_instance
        .checked_mul(u64::from(instances))
        .ok_or_else(|| {
            Error::UnsupportedCapture(
                "tessellation export patch count exceeds memory bounds".to_owned(),
            )
        })?;
    if patches == 0 {
        return Err(Error::UnsupportedCapture(
            "tessellation export found no complete patch in the draw".to_owned(),
        ));
    }
    if patches > u64::from(u32::MAX) {
        return Err(Error::UnsupportedCapture(
            "tessellation export patch count exceeds memory bounds".to_owned(),
        ));
    }
    let patches = patches as u32;
    let needs_forwarding = instances > 1 || instance_base != 0;
    let mut vertex_forward = None;
    if needs_forwarding {
        let vertex_code = crate::shader_probe::stage_code(capture, &plan.vertex)?;
        let forwarded = lampas_shader::gsout::forward_instance(&vertex_code, instance_base)
            .map_err(|error| {
                Error::UnsupportedCapture(format!("instance forwarding instrumentation: {error}"))
            })?
            .ok_or_else(|| {
                Error::UnsupportedCapture(
                    "tessellation export found no vertex stage to forward the instance index"
                        .to_owned(),
                )
            })?;
        vertex_forward = Some(forwarded);
    }
    let instance_location = vertex_forward.as_ref().map(|forwarded| forwarded.location);
    let control_code = crate::shader_probe::stage_code(capture, &plan.control)?;
    let mapping = lampas_shader::tcsout::PatchMapping {
        span: patches,
        patch_base: 0,
        instance_span: patches / instances.max(1),
        instance_input: instance_location,
    };
    let control = lampas_shader::tcsout::instrument_control(&control_code, &mapping, None)
        .map_err(|error| Error::UnsupportedCapture(format!("control instrumentation: {error}")))?;
    let control_slots = u64::from(patches) * u64::from(control.output_vertices.max(1));
    let control_size = control_slots
        .checked_mul(u64::from(control.stride))
        .ok_or_else(|| {
            Error::UnsupportedCapture("tessellation control size overflow".to_owned())
        })?;
    let mut control_modules = Vec::new();
    if let Some(forwarded) = &vertex_forward {
        control_modules.push(InstrumentedModule {
            pipeline: plan.vertex.target,
            destination: plan.vertex.target,
            stage: plan.vertex.stage,
            module: ObjectId::from_raw(0x7fff_2000 + plan.vertex.target.raw()),
            original: plan.vertex.module,
            spirv: forwarded.spirv.clone(),
            spec_id: 0,
            patch: crate::instrument::ModulePatch::Stage,
        });
    }
    control_modules.push(InstrumentedModule {
        pipeline: plan.control.target,
        destination: plan.control.target,
        stage: plan.control.stage,
        module: ObjectId::from_raw(0x7fff_3000 + plan.control.target.raw()),
        original: plan.control.module,
        spirv: control.spirv.clone(),
        spec_id: control.spec_id,
        patch: crate::instrument::ModulePatch::Stage,
    });
    let control_instrumentation = Instrumentation {
        modules: control_modules,
        size: control_size.max(1),
        mesh_output: None,
        task_output: None,
        slots: control_slots,
        prefixes: Vec::new(),
        fill: Some(0),
        prefill: Vec::new(),
    };
    let control_executed =
        crate::replay::execute_instrumented(capture, &options(), &control_instrumentation, None)?;
    merge_validation(&mut validation, control_executed.validation);
    let control_bytes = control_executed.value;
    let evaluation_code = crate::shader_probe::stage_code(capture, &plan.evaluation)?;
    let evaluation_forward = match instance_location {
        Some(location) => Some(
            lampas_shader::tcsout::forward_instance(&control_code, location).map_err(|error| {
                Error::UnsupportedCapture(format!(
                    "tessellation control instance forwarding: {error}"
                ))
            })?,
        ),
        None => None,
    };
    let mode = lampas_shader::tesout::execution_modes(&evaluation_code)
        .map_err(|error| Error::UnsupportedCapture(format!("tessellation modes: {error}")))?;
    let config = lampas_shader::tesout::EvaluationConfig {
        patch_span: patches,
        patch_base: 0,
        instance_span: patches / instances.max(1),
        instance_input: evaluation_forward.as_ref().map(|forward| forward.location),
    };
    let output = lampas_shader::tesout::instrument_evaluation(&evaluation_code, &config, None)
        .map_err(|error| {
            Error::UnsupportedCapture(format!("evaluation instrumentation: {error}"))
        })?;
    let table_entries = patches.div_ceil(1).max(16).next_power_of_two() * 2;
    let table_bytes = TABLE_HEADER_BYTES + u64::from(table_entries) * TABLE_ENTRY_BYTES;
    let vertex_capacity = estimate_vertex_capacity(&mode, &control, &control_bytes, patches);
    let mut bases: BTreeMap<u32, (u32, u32)> = BTreeMap::new();
    let mut cursor = table_bytes;
    for ordinal in 0..patches {
        let capacity = vertex_capacity.max(1);
        bases.insert(
            ordinal,
            (u32::try_from(cursor).unwrap_or(u32::MAX), capacity),
        );
        cursor = cursor
            .checked_add(u64::from(capacity) * u64::from(output.record_bytes))
            .ok_or_else(|| {
                Error::UnsupportedCapture("tessellation vertex size overflow".to_owned())
            })?;
    }
    let size = cursor.max(1);
    let mut prefill = vec![0u8; table_bytes as usize];
    prefill[0..4].copy_from_slice(&table_entries.to_le_bytes());
    for (ordinal, (base, capacity)) in &bases {
        let entry_index = ordinal.wrapping_mul(2654435761) % table_entries;
        let mut slot =
            TABLE_HEADER_BYTES as usize + entry_index as usize * TABLE_ENTRY_BYTES as usize;
        for probe in 0..8u32 {
            let candidate = slot;
            let key = u32::from_le_bytes(
                prefill[candidate..candidate + 4]
                    .try_into()
                    .expect("four bytes"),
            );
            if key == 0 && probe > 0 || probe == 0 {
                slot = candidate;
                break;
            }
            slot = TABLE_HEADER_BYTES as usize
                + ((entry_index + probe + 1) % table_entries) as usize * TABLE_ENTRY_BYTES as usize;
        }
        prefill[slot..slot + 4].copy_from_slice(&ordinal.to_le_bytes());
        prefill[slot + 4..slot + 8].copy_from_slice(&base.to_le_bytes());
        prefill[slot + 8..slot + 12].copy_from_slice(&capacity.to_le_bytes());
    }
    let mut evaluation_modules = Vec::new();
    if let Some(forwarded) = &vertex_forward {
        evaluation_modules.push(InstrumentedModule {
            pipeline: plan.vertex.target,
            destination: plan.vertex.target,
            stage: plan.vertex.stage,
            module: ObjectId::from_raw(0x7fff_2000 + plan.vertex.target.raw()),
            original: plan.vertex.module,
            spirv: forwarded.spirv.clone(),
            spec_id: 0,
            patch: crate::instrument::ModulePatch::Stage,
        });
    }
    if let Some(forward) = &evaluation_forward {
        evaluation_modules.push(InstrumentedModule {
            pipeline: plan.control.target,
            destination: plan.control.target,
            stage: plan.control.stage,
            module: ObjectId::from_raw(0x7fff_4000 + plan.control.target.raw()),
            original: plan.control.module,
            spirv: forward.spirv.clone(),
            spec_id: 0,
            patch: crate::instrument::ModulePatch::Stage,
        });
    }
    evaluation_modules.push(InstrumentedModule {
        pipeline: plan.evaluation.target,
        destination: plan.evaluation.target,
        stage: plan.evaluation.stage,
        module: ObjectId::from_raw(0x7fff_5000 + plan.evaluation.target.raw()),
        original: plan.evaluation.module,
        spirv: output.spirv.clone(),
        spec_id: output.spec_id,
        patch: crate::instrument::ModulePatch::Stage,
    });
    let evaluation_instrumentation = Instrumentation {
        modules: evaluation_modules,
        size,
        mesh_output: None,
        task_output: None,
        slots: u64::from(patches),
        prefixes: Vec::new(),
        fill: Some(0),
        prefill: vec![(0, prefill)],
    };
    let executed = crate::replay::execute_instrumented(
        capture,
        &options(),
        &evaluation_instrumentation,
        None,
    )?;
    merge_validation(&mut validation, executed.validation);
    Ok(TessExtraction {
        output,
        control,
        control_bytes,
        bytes: executed.value,
        vertex_base: table_bytes,
        patches,
        instances,
        control_points: plan.control_points,
        mode,
        validation,
    })
}

fn estimate_vertex_capacity(
    mode: &lampas_shader::tesout::TessMode,
    control: &lampas_shader::tcsout::InstrumentedControl,
    control_bytes: &[u8],
    patches: u32,
) -> u32 {
    use lampas_shader::tesout::{DomainMode, SpacingMode};
    let spacing = match mode.spacing {
        SpacingMode::Equal => lampas_frame::tessgen::Spacing::Equal,
        SpacingMode::FractionalEven => lampas_frame::tessgen::Spacing::FractionalEven,
        SpacingMode::FractionalOdd => lampas_frame::tessgen::Spacing::FractionalOdd,
    };
    let mut highest = 1u32;
    let mut outer = [1.0f32; 4];
    let mut inner = [1.0f32; 2];
    for patch in 0..patches.min(64) {
        let levels = lampas_frame::tessgeom::read_control_levels(control, control_bytes, patch);
        if let Some(level) = levels {
            outer = level.outer;
            inner = level.inner;
        }
        let segment = |level: f32| {
            lampas_frame::tessgen::segment_count(level.clamp(1.0, 64.0), spacing, 64.0)
        };
        let count = match mode.domain {
            DomainMode::Triangle => {
                let n = segment(inner[0]).max(segment(inner[1])).max(1);
                (n + 1) * (n + 2) / 2
            }
            DomainMode::Quad => {
                let nu = segment(inner[0]).max(1);
                let nv = segment(inner[1]).max(1);
                (nu + 1) * (nv + 1)
                    + segment(outer[0])
                    + segment(outer[1])
                    + segment(outer[2])
                    + segment(outer[3])
            }
            DomainMode::Isoline => {
                let detail = segment(outer[0]).max(1);
                let density = segment(outer[1]).max(1);
                (detail + 1) * density.max(1)
            }
        };
        highest = highest.max(count.min(4096));
    }
    highest
}
