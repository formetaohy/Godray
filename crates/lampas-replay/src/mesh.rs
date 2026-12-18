use std::collections::BTreeMap;

use lampas_core::ObjectId;
use lampas_model::vulkan::Object;

use crate::error::Error;
use crate::instrument::{Instrumentation, InstrumentedModule};
use crate::replay::{Boundary, Options, ProbeResult, ValidationReport, merge_validation};

const STAGE_MESH_EXT: u32 = lampas_shader::ShaderStage::Mesh.vulkan_flag();
const STAGE_TASK_EXT: u32 = lampas_shader::ShaderStage::Task.vulkan_flag();

#[derive(Clone, Debug)]
pub struct MeshDraw {
    pub groups: [u32; 3],
}

impl MeshDraw {
    pub fn meshlets(&self) -> u64 {
        u64::from(self.groups[0])
            .saturating_mul(u64::from(self.groups[1]))
            .saturating_mul(u64::from(self.groups[2]))
    }
}

#[derive(Clone, Debug)]
pub struct MeshExtraction {
    pub mesh_output: Option<lampas_shader::meshout::MeshOutput>,
    pub task_output: Option<lampas_shader::meshout::TaskOutput>,
    pub bytes: Vec<u8>,
    pub meshlets: u64,
    pub validation: Option<ValidationReport>,
}

pub type MeshInstrumentation = Instrumentation;

pub(crate) fn instrument_pipeline(
    capture: &lampas_frame::Capture,
    pipeline_id: ObjectId,
    slots: u64,
    task_only: bool,
) -> Result<Option<MeshInstrumentation>, Error> {
    let Some(entry) = capture.objects.get(pipeline_id) else {
        return Err(Error::MissingObject(pipeline_id.raw()));
    };
    let Object::GraphicsPipeline(pipeline) = &entry.object else {
        return Err(Error::MissingObject(pipeline_id.raw()));
    };
    let task = pipeline
        .stages
        .iter()
        .find(|stage| stage.stage == STAGE_TASK_EXT);
    let mesh = pipeline
        .stages
        .iter()
        .find(|stage| stage.stage == STAGE_MESH_EXT);
    let target = match task_only {
        true => task,
        false => mesh.or(task),
    };
    let Some(stage) = target else {
        return Ok(None);
    };
    let Some(shader_entry) = capture.objects.get(stage.module) else {
        return Err(Error::MissingObject(stage.module.raw()));
    };
    let Object::Shader(shader) = &shader_entry.object else {
        return Err(Error::MissingObject(stage.module.raw()));
    };
    let mut spec_value = Vec::new();
    for constant in &stage.specialization.constants {
        if constant.size == 4
            && let Some(bytes) = stage
                .specialization
                .data
                .get(constant.offset as usize..constant.offset as usize + 4)
        {
            spec_value.push((
                constant.id,
                u32::from_le_bytes(bytes.try_into().expect("four bytes")),
            ));
        }
    }
    let relay_words = match (task, mesh) {
        (Some(task_stage), Some(_)) if !task_only => {
            let task_entry = capture
                .objects
                .get(task_stage.module)
                .ok_or(Error::MissingObject(task_stage.module.raw()))?;
            let Object::Shader(task_shader) = &task_entry.object else {
                return Err(Error::MissingObject(task_stage.module.raw()));
            };
            Some(task_shader.code.clone())
        }
        _ => None,
    };
    let relay_stage = match task_only {
        true => None,
        false => task,
    };
    let has_relay = relay_words.is_some();
    let instrumented = lampas_shader::meshout::instrument(
        &shader.code,
        &lampas_shader::meshout::InstrumentConfig {
            spec_id: None,
            spec_value,
            relay: relay_words,
            slots,
        },
    )
    .map_err(|error| Error::UnsupportedCapture(format!("mesh instrumentation: {error}")))?;
    let relay_module = match (has_relay, relay_stage) {
        (true, Some(task_stage)) => {
            let task_entry = capture
                .objects
                .get(task_stage.module)
                .ok_or(Error::MissingObject(task_stage.module.raw()))?;
            let Object::Shader(task_shader) = &task_entry.object else {
                return Err(Error::MissingObject(task_stage.module.raw()));
            };
            let relayed = lampas_shader::meshout::instrument(
                &task_shader.code,
                &lampas_shader::meshout::InstrumentConfig {
                    spec_id: None,
                    spec_value: Vec::new(),
                    relay: Some(shader.code.clone()),
                    slots,
                },
            )
            .map_err(|error| Error::UnsupportedCapture(format!("mesh instrumentation: {error}")))?;
            Some(InstrumentedModule {
                pipeline: pipeline_id,
                destination: pipeline_id,
                stage: task_stage.stage,
                module: ObjectId::from_raw(0x7fff_1000 + pipeline_id.raw()),
                original: task_stage.module,
                spirv: relayed.spirv,
                spec_id: relayed
                    .task_output
                    .as_ref()
                    .map(|output| output.spec_id)
                    .unwrap_or(lampas_shader::meshout::DEFAULT_SPEC_ID),
            })
        }
        _ => None,
    };
    let module = ObjectId::from_raw(0x7fff_0000 + pipeline_id.raw());
    let (mesh_output, task_output) = (
        instrumented.mesh_output.clone(),
        instrumented.task_output.clone(),
    );
    let prefix_bytes = (slots.saturating_add(1)).saturating_mul(4);
    let mesh_size = mesh_output
        .as_ref()
        .map(|output| slots.saturating_mul(u64::from(output.meshlet_stride)))
        .unwrap_or(0);
    let task_size = task_output
        .as_ref()
        .map(|output| slots.saturating_mul(u64::from(output.slot_stride)))
        .unwrap_or(0);
    let size = if relay_module.is_some() {
        mesh_size.saturating_add(prefix_bytes)
    } else {
        mesh_size.max(task_size).max(prefix_bytes)
    };
    let mut modules = vec![InstrumentedModule {
        pipeline: pipeline_id,
        destination: pipeline_id,
        stage: stage.stage,
        module,
        original: stage.module,
        spirv: instrumented.spirv,
        spec_id: mesh_output
            .as_ref()
            .map(|output| output.spec_id)
            .or_else(|| task_output.as_ref().map(|output| output.spec_id))
            .unwrap_or(lampas_shader::meshout::DEFAULT_SPEC_ID),
    }];
    if let Some(relay_module) = relay_module {
        modules.push(relay_module);
    }
    Ok(Some(MeshInstrumentation {
        modules,
        size: size.max(1),
        mesh_output,
        task_output,
        slots,
        prefixes: Vec::new(),
        fill: None,
        prefill: Vec::new(),
    }))
}

pub struct MeshPatch {
    pub writes: Vec<MeshPatchWrite>,
}

pub struct MeshPatchWrite {
    pub buffer: ObjectId,
    pub offset: u64,
    pub bytes: Vec<u8>,
}

pub fn extract(
    capture: &lampas_frame::Capture,
    event: u32,
    depth: u32,
    frame: u32,
    validate: bool,
    slots: u64,
    patch: Option<&MeshPatch>,
) -> Result<MeshExtraction, Error> {
    let (pipeline, has_task) = mesh_pipeline(capture, frame, event)?;
    let mut validation = None;
    if !has_task {
        let mut instrumentation = match instrument_pipeline(capture, pipeline, slots, false)? {
            Some(instrumentation) => instrumentation,
            None => {
                return Err(Error::UnsupportedCapture(
                    "mesh extraction found no mesh shader stage to instrument".to_owned(),
                ));
            }
        };
        let output = run_pass(
            capture,
            event,
            depth,
            frame,
            validate,
            &instrumentation,
            patch,
        )?;
        merge_validation(&mut validation, output.validation);
        return Ok(MeshExtraction {
            mesh_output: instrumentation.mesh_output.take(),
            task_output: None,
            bytes: output.value,
            meshlets: slots,
            validation,
        });
    }
    let task_instrumentation = instrument_pipeline(capture, pipeline, slots, true)?
        .expect("a task mesh pipeline carries a task stage");
    let task_output = run_pass(
        capture,
        event,
        depth,
        frame,
        validate,
        &task_instrumentation,
        patch,
    )?;
    merge_validation(&mut validation, task_output.validation);
    let task_bytes = task_output.value;
    let emitted = meshlets_of(&task_instrumentation, &task_bytes).unwrap_or(slots);
    let mut instrumentation = match instrument_pipeline(capture, pipeline, emitted, false)? {
        Some(instrumentation) => instrumentation,
        None => {
            return Err(Error::UnsupportedCapture(
                "mesh extraction found no mesh shader stage to instrument".to_owned(),
            ));
        }
    };
    instrumentation.prefixes = task_prefixes(&task_instrumentation, &task_bytes);
    let output = run_pass(
        capture,
        event,
        depth,
        frame,
        validate,
        &instrumentation,
        patch,
    )?;
    merge_validation(&mut validation, output.validation);
    let bytes = output.value;
    let table_bytes = emitted.saturating_add(1).saturating_mul(4) as usize;
    let bytes = if bytes.len() >= table_bytes {
        bytes[table_bytes..].to_vec()
    } else {
        bytes
    };
    Ok(MeshExtraction {
        mesh_output: instrumentation.mesh_output.take(),
        task_output: task_instrumentation.task_output.clone(),
        bytes,
        meshlets: emitted,
        validation,
    })
}

fn task_prefixes(instrumentation: &MeshInstrumentation, bytes: &[u8]) -> Vec<u64> {
    let Some(output) = instrumentation.task_output.as_ref() else {
        return Vec::new();
    };
    let stride = u64::from(output.slot_stride);
    let mut prefixes = Vec::new();
    let mut total = 0u64;
    for slot in 0..instrumentation.slots {
        prefixes.push(total);
        let base = slot.saturating_mul(stride) as usize + output.counts_offset as usize;
        let Some(counts) = bytes.get(base..base + 12) else {
            continue;
        };
        let read = |index: usize| {
            u32::from_le_bytes(
                counts[index * 4..index * 4 + 4]
                    .try_into()
                    .expect("four bytes"),
            )
        };
        total = total.saturating_add(
            u64::from(read(0))
                .saturating_mul(u64::from(read(1)))
                .saturating_mul(u64::from(read(2))),
        );
    }
    prefixes.push(total);
    prefixes
}

fn meshlets_of(instrumentation: &MeshInstrumentation, bytes: &[u8]) -> Option<u64> {
    let output = instrumentation.task_output.as_ref()?;
    let stride = u64::from(output.slot_stride);
    let mut total = 0u64;
    for slot in 0..instrumentation.slots {
        let base = slot.saturating_mul(stride) as usize + output.counts_offset as usize;
        let bytes = bytes.get(base..base + 12)?;
        let read = |index: usize| {
            u32::from_le_bytes(
                bytes[index * 4..index * 4 + 4]
                    .try_into()
                    .expect("four bytes"),
            )
        };
        total = total.saturating_add(
            u64::from(read(0))
                .saturating_mul(u64::from(read(1)))
                .saturating_mul(u64::from(read(2))),
        );
    }
    Some(total)
}

fn mesh_pipeline(
    capture: &lampas_frame::Capture,
    frame: u32,
    event: u32,
) -> Result<(ObjectId, bool), Error> {
    let model = lampas_frame::Frame::build(capture, frame)?;
    let entry = model
        .events
        .iter()
        .find(|candidate| candidate.id.raw() == event)
        .ok_or(Error::MissingEvent(event))?;
    let pipeline = entry.pipeline.ok_or(Error::MissingEvent(event))?;
    let Some(object) = capture.objects.get(pipeline) else {
        return Err(Error::MissingObject(pipeline.raw()));
    };
    let Object::GraphicsPipeline(graphics) = &object.object else {
        return Err(Error::MissingObject(pipeline.raw()));
    };
    let has_task = graphics
        .stages
        .iter()
        .any(|stage| stage.stage == STAGE_TASK_EXT);
    Ok((pipeline, has_task))
}

fn run_pass(
    capture: &lampas_frame::Capture,
    event: u32,
    depth: u32,
    frame: u32,
    validate: bool,
    instrumentation: &MeshInstrumentation,
    patch: Option<&MeshPatch>,
) -> Result<ProbeResult<Vec<u8>>, Error> {
    let options = Options {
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
    crate::replay::execute_instrumented(capture, &options, instrumentation, patch)
}

pub fn mesh_draws(
    capture: &lampas_frame::Capture,
    frame: u32,
    event: u32,
    contents: &BTreeMap<ObjectId, Vec<u8>>,
) -> Result<Vec<MeshDraw>, Error> {
    let model = lampas_frame::Frame::build(capture, frame)?;
    let entry = model
        .events
        .iter()
        .find(|candidate| candidate.id.raw() == event)
        .ok_or(Error::MissingEvent(event))?;
    let call = entry.draw.clone().ok_or(Error::MissingEvent(event))?;
    use lampas_frame::DrawCall;
    let draws = match &call {
        DrawCall::MeshTasks { group_count } => vec![MeshDraw {
            groups: *group_count,
        }],
        DrawCall::MeshTasksIndirect {
            buffer,
            offset,
            draw_count,
            stride,
        } => expand_indirect(
            contents,
            *buffer,
            *offset,
            *draw_count,
            *draw_count,
            *stride,
        )?,
        DrawCall::MeshTasksIndirectCount {
            buffer,
            offset,
            count_buffer,
            count_offset,
            max_draw_count,
            stride,
        } => {
            let data = contents
                .get(count_buffer)
                .ok_or(Error::MissingObject(count_buffer.raw()))?;
            let Some(start) = usize::try_from(*count_offset)
                .ok()
                .filter(|start| start.checked_add(4).is_some_and(|end| end <= data.len()))
            else {
                return Err(Error::MissingObject(count_buffer.raw()));
            };
            let count = u32::from_le_bytes(data[start..start + 4].try_into().expect("four bytes"))
                .min(*max_draw_count);
            expand_indirect(contents, *buffer, *offset, count, *max_draw_count, *stride)?
        }
        _ => {
            return Err(Error::UnsupportedCommand(
                "geometry extraction of a non mesh draw",
            ));
        }
    };
    Ok(draws)
}

fn expand_indirect(
    contents: &BTreeMap<ObjectId, Vec<u8>>,
    buffer: ObjectId,
    offset: u64,
    count: u32,
    _limit: u32,
    stride: u32,
) -> Result<Vec<MeshDraw>, Error> {
    let data = contents
        .get(&buffer)
        .ok_or(Error::MissingObject(buffer.raw()))?;
    let mut draws = Vec::new();
    for sub in 0..count {
        let Some(base) = offset
            .checked_add(u64::from(sub) * u64::from(stride.max(12)))
            .and_then(|base| {
                base.checked_add(12)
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
        draws.push(MeshDraw {
            groups: [read(0), read(1), read(2)],
        });
    }
    Ok(draws)
}
