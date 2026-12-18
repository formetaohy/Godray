use std::collections::BTreeMap;

use lampas_core::ObjectId;
use lampas_frame::{Capture, DrawCall};
use lampas_model::vulkan::{DynamicKind, DynamicState, Object};
use lampas_shader::gsout::{CAPACITY_OFFSET, InputPrimitive, RECORD_BASE_OFFSET};

use crate::error::Error;
use crate::instrument::{Instrumentation, InstrumentedModule};
use crate::replay::{Boundary, Options, ValidationReport, merge_validation};

const STAGE_GEOMETRY: u32 = lampas_shader::ShaderStage::Geometry.vulkan_flag();
const STAGE_MESH_EXT: u32 = lampas_shader::ShaderStage::Mesh.vulkan_flag();
const STAGE_TASK_EXT: u32 = lampas_shader::ShaderStage::Task.vulkan_flag();
const STAGE_TESSELLATION_EVALUATION: u32 =
    lampas_shader::ShaderStage::TessellationEvaluation.vulkan_flag();
const STAGE_VERTEX: u32 = lampas_shader::ShaderStage::Vertex.vulkan_flag();

#[derive(Clone, Debug)]
pub struct GeometryExtraction {
    pub output: lampas_shader::gsout::InstrumentedGeometry,
    pub bytes: Vec<u8>,
    pub invocations: u32,
    pub validation: Option<ValidationReport>,
}

pub fn pipeline_has_geometry(capture: &Capture, pipeline: ObjectId) -> bool {
    capture
        .objects
        .get(pipeline)
        .is_some_and(|entry| match &entry.object {
            Object::GraphicsPipeline(graphics) => graphics
                .stages
                .iter()
                .any(|stage| stage.stage == STAGE_GEOMETRY),
            _ => false,
        })
}

struct GeometryPlan {
    pipeline: ObjectId,
    stage_module: ObjectId,
    stage: u32,
    producer_module: Option<(ObjectId, u32)>,
    call: DrawCall,
    indexed: bool,
    topology: u32,
    restart: Option<u32>,
    index_type: u32,
    index_offset: u64,
    index_buffer: Option<ObjectId>,
    read_buffers: Vec<ObjectId>,
}

fn plan(capture: &Capture, frame: u32, event: u32) -> Result<GeometryPlan, Error> {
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
            "geometry extraction applies to mesh pipelines through mesh extraction".to_owned(),
        ));
    }
    if graphics
        .stages
        .iter()
        .any(|stage| stage.stage == STAGE_TESSELLATION_EVALUATION)
    {
        return Err(Error::UnsupportedCapture(
            "geometry extraction of tessellated pipelines; input patch expansion is not statically countable".to_owned(),
        ));
    }
    let stage = graphics
        .stages
        .iter()
        .find(|stage| stage.stage == STAGE_GEOMETRY)
        .ok_or_else(|| {
            Error::UnsupportedCapture(
                "geometry extraction found no geometry shader stage".to_owned(),
            )
        })?;
    let producer_module = graphics
        .stages
        .iter()
        .find(|candidate| candidate.stage == STAGE_VERTEX)
        .map(|candidate| (candidate.module, candidate.stage));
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
            0 => 0xffffu32,
            1 => 0xffff_ffff,
            1_000_264_000 => 0xff,
            _ => 0xffff_ffff,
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
                "geometry extraction of an indexed draw without an index buffer".to_owned(),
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
        DrawCall::Vertices { .. } | DrawCall::Indexed { .. } | DrawCall::Multi { .. } => {}
        _ => {
            return Err(Error::UnsupportedCapture(
                "geometry extraction of this draw shape".to_owned(),
            ));
        }
    }
    Ok(GeometryPlan {
        pipeline,
        stage_module: stage.module,
        stage: stage.stage,
        producer_module,
        call,
        indexed,
        topology,
        restart,
        index_type,
        index_offset,
        index_buffer,
        read_buffers,
    })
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
    }
}

fn shader_code(capture: &Capture, module: ObjectId) -> Result<Vec<u32>, Error> {
    let Some(entry) = capture.objects.get(module) else {
        return Err(Error::MissingObject(module.raw()));
    };
    let Object::Shader(shader) = &entry.object else {
        return Err(Error::MissingObject(module.raw()));
    };
    Ok(shader.code.clone())
}

fn primitives_in_run(topology: u32, elements: u32) -> u64 {
    match topology {
        0 => u64::from(elements),
        1 => u64::from(elements / 2),
        2 => {
            if elements < 2 {
                0
            } else {
                u64::from(elements - 1)
            }
        }
        3 => u64::from(elements / 3),
        4 | 5 => {
            if elements < 3 {
                0
            } else {
                u64::from(elements - 2)
            }
        }
        6 => u64::from(elements / 4),
        7 => {
            if elements < 4 {
                0
            } else {
                1 + u64::from((elements - 4) / 2)
            }
        }
        8 => u64::from(elements / 6),
        9 => {
            if elements < 6 {
                0
            } else {
                1 + u64::from((elements - 6) / 4)
            }
        }
        _ => 0,
    }
}

fn input_primitives(topology: u32, stream: &[u32], restart: bool) -> u64 {
    if !restart {
        return primitives_in_run(topology, stream.len() as u32);
    }
    let mut total = 0u64;
    let mut current = 0u32;
    for index in stream {
        if *index == u32::MAX {
            total += primitives_in_run(topology, current);
            current = 0;
            continue;
        }
        current += 1;
    }
    total += primitives_in_run(topology, current);
    total
}

fn topology_compatible(input: InputPrimitive, topology: u32) -> bool {
    match input {
        InputPrimitive::Point => topology == 0,
        InputPrimitive::Line => matches!(topology, 1 | 2),
        InputPrimitive::LineAdjacency => matches!(topology, 6 | 7),
        InputPrimitive::Triangle => matches!(topology, 3..=5),
        InputPrimitive::TriangleAdjacency => matches!(topology, 8 | 9),
    }
}

pub fn extract_geometry(
    capture: &Capture,
    event: u32,
    depth: u32,
    frame: u32,
    validate: bool,
) -> Result<GeometryExtraction, Error> {
    let plan = plan(capture, frame, event)?;
    let code = shader_code(capture, plan.stage_module)?;
    let output_probe = lampas_shader::gsout::geometry_modes(&code)
        .map_err(|error| Error::UnsupportedCapture(format!("geometry modes: {error}")))?;
    if !topology_compatible(output_probe.input, plan.topology) {
        return Err(Error::UnsupportedCapture(format!(
            "geometry shader input primitive does not accept pipeline topology {}",
            plan.topology
        )));
    }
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
    let subs = crate::postvs::expand(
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
            "geometry extraction found no draw to capture".to_owned(),
        ));
    }
    let instance_base = subs.iter().map(|sub| sub.first_instance).min().unwrap_or(0);
    let mut modules = Vec::new();
    let mut instance_location = None;
    if let Some((producer_module, producer_stage)) = plan.producer_module {
        let producer_code = shader_code(capture, producer_module)?;
        if let Some(forwarded) = lampas_shader::gsout::forward_instance(
            &producer_code,
            instance_base,
        )
        .map_err(|error| {
            Error::UnsupportedCapture(format!("instance forwarding instrumentation: {error}"))
        })? {
            instance_location = Some(forwarded.location);
            modules.push(InstrumentedModule {
                pipeline: plan.pipeline,
                destination: plan.pipeline,
                stage: producer_stage,
                module: ObjectId::from_raw(0x7fff_4100 + plan.pipeline.raw()),
                original: producer_module,
                spirv: forwarded.spirv,
                spec_id: 0,
            });
        }
    }
    let mut total_primitives = 0u64;
    let mut primitives_per_instance = 0u64;
    for sub in &subs {
        let stream_len = if sub.indexed {
            sub.stream.len() as u32
        } else {
            sub.vertex_count
        };
        let stream: Vec<u32> = if sub.indexed {
            sub.stream.clone()
        } else {
            vec![0; stream_len as usize]
        };
        let per_instance = input_primitives(
            plan.topology,
            &stream,
            plan.restart.is_some() && sub.indexed,
        );
        primitives_per_instance = primitives_per_instance.max(per_instance);
        total_primitives += per_instance.saturating_mul(u64::from(sub.instance_count.max(1)));
    }
    if subs.len() > 1 {
        return Err(Error::UnsupportedCapture(
            "geometry extraction of multiple draws; primitive numbering restarts per draw"
                .to_owned(),
        ));
    }
    if total_primitives == 0 {
        return Err(Error::UnsupportedCapture(
            "geometry extraction found no complete input primitive in the draw".to_owned(),
        ));
    }
    let instanced = subs
        .iter()
        .any(|sub| sub.instance_count.max(1) > 1 || sub.first_instance != 0);
    if instanced && instance_location.is_none() {
        return Err(Error::UnsupportedCapture(
            "geometry extraction of an instanced draw without vertex shader instance forwarding"
                .to_owned(),
        ));
    }
    let primitives_per_instance32 = u32::try_from(primitives_per_instance).unwrap_or(u32::MAX);
    let output = lampas_shader::gsout::instrument_geometry(
        &code,
        instance_location,
        None,
        primitives_per_instance32,
    )
    .map_err(|error| Error::UnsupportedCapture(format!("geometry instrumentation: {error}")))?;
    let invocations = u64::from(output.mode.invocations.max(1));
    let max_vertices = u64::from(output.mode.max_vertices.max(1));
    let capacity = total_primitives
        .saturating_mul(invocations)
        .saturating_mul(max_vertices.saturating_add(1));
    if capacity > (1u64 << 26) {
        return Err(Error::UnsupportedCapture(
            "geometry extraction record count exceeds memory bounds".to_owned(),
        ));
    }
    let capacity32 = u32::try_from(capacity).map_err(|_| {
        Error::UnsupportedCapture(
            "geometry extraction capacity exceeds addressable records".to_owned(),
        )
    })?;
    let size = RECORD_BASE_OFFSET
        .checked_add(
            capacity
                .checked_mul(u64::from(output.record_bytes))
                .ok_or_else(|| {
                    Error::UnsupportedCapture("geometry extraction size overflow".to_owned())
                })?,
        )
        .ok_or_else(|| Error::UnsupportedCapture("geometry extraction size overflow".to_owned()))?;
    modules.push(InstrumentedModule {
        pipeline: plan.pipeline,
        destination: plan.pipeline,
        stage: plan.stage,
        module: ObjectId::from_raw(0x7fff_4000 + plan.pipeline.raw()),
        original: plan.stage_module,
        spirv: output.spirv.clone(),
        spec_id: output.spec_id,
    });
    let instrumentation = Instrumentation {
        modules,
        size: size.max(1),
        mesh_output: None,
        task_output: None,
        slots: 0,
        prefixes: Vec::new(),
        fill: Some(0),
        prefill: vec![(CAPACITY_OFFSET, capacity32.to_le_bytes().to_vec())],
    };
    let executed =
        crate::replay::execute_instrumented(capture, &options(), &instrumentation, None)?;
    merge_validation(&mut validation, executed.validation);
    Ok(GeometryExtraction {
        invocations: output.mode.invocations,
        output,
        bytes: executed.value,
        validation,
    })
}
