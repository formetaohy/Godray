use std::collections::{BTreeSet, HashMap};

use crate::frame::{Capture, Frame};
use godray_core::ObjectId;
use godray_model::{
    OverdrawCoverage, OverdrawLogEvent, OverdrawRequest, OverdrawSamples, decode_overdraw_log,
    plan_overdraw_log_batches,
};
use godray_shader::overdraw::LOG_HEADER_BYTES;
use godray_shader::trace::TraceStage;

use crate::error::Error;
use crate::instrument::{
    Instrumentation, InstrumentedModule, InstrumentedTag, ModulePatch, ShaderObjectBinding,
    ShaderProbe, ShaderProbeBatch, ShaderProbeBinding, ShaderProbePushConstant, ShaderProbeWindow,
};
use crate::replay::{Boundary, Options, ProbeResult};
use crate::shader_probe::{ProbeBinding, StageTarget};

type PushLayout = (ObjectId, u32);
type InstrumentationKey = (ObjectId, u32, u32, Option<PushLayout>);

struct CachedInstrumentation {
    spirv: Vec<u32>,
    spec_id: u32,
    tag_spec_id: Option<u32>,
    module_id: ObjectId,
}

struct PlannedOverdraw {
    request_index: usize,
    event: u32,
    width: u32,
    height: u32,
    target: StageTarget,
    spirv: Vec<u32>,
    spec_id: u32,
    tag_spec_id: Option<u32>,
    module_id: ObjectId,
    push_layout: Option<PushLayout>,
    destination: ObjectId,
    shader_object_delta: Option<u32>,
    shader_object_members: Vec<(ObjectId, u32)>,
}

fn pipeline_push_layout(capture: &Capture, target: &StageTarget) -> Option<PushLayout> {
    if !matches!(target.binding, ProbeBinding::Pipeline { bind_point: 0 })
        || !matches!(target.patch, ModulePatch::Stage | ModulePatch::InsertStage)
    {
        return None;
    }
    let entry = capture.objects.get(target.pipeline)?;
    let godray_model::vulkan::Object::GraphicsPipeline(pipeline) = &entry.object else {
        return None;
    };
    let layout_entry = capture.objects.get(pipeline.layout)?;
    let godray_model::vulkan::Object::PipelineLayout(layout) = &layout_entry.object else {
        return None;
    };
    Some((pipeline.layout, layout.overdraw_push_offset()?))
}

fn allocate_alternate(used: &mut BTreeSet<ObjectId>, next: &mut u32) -> ObjectId {
    loop {
        let raw = *next;
        *next = next.wrapping_add(1);
        let id = ObjectId::from_raw(raw);
        if raw != 0 && !used.contains(&id) {
            used.insert(id);
            return id;
        }
    }
}

const SHADER_OBJECT_ALTERNATE_START: u32 = 0x2000_0000;

fn allocate_shader_object_delta(
    members: &[(ObjectId, u32)],
    used: &mut BTreeSet<ObjectId>,
) -> Result<u32, String> {
    let mut delta = SHADER_OBJECT_ALTERNATE_START;
    loop {
        let mut destinations = Vec::with_capacity(members.len());
        let mut fits = true;
        for (member, _) in members {
            let destination = ObjectId::from_raw(delta.wrapping_add(member.raw()));
            if destination.raw() == 0
                || used.contains(&destination)
                || destinations.contains(&destination)
            {
                fits = false;
                break;
            }
            destinations.push(destination);
        }
        if fits {
            used.extend(destinations);
            return Ok(delta);
        }
        delta = delta.wrapping_add(1);
        if delta == 0 {
            return Err("shader object overdraw alternate ids are exhausted".to_owned());
        }
    }
}

fn probe_options(event_id: u32, depth: u32, frame: u32, validate: bool) -> Options {
    Options {
        compare: false,
        validate,
        profile: false,
        profile_counters: false,
        boundary: Some(Boundary {
            event: event_id,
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
    }
}

pub fn probe(
    capture: &Capture,
    frame: u32,
    event_id: u32,
    width: u32,
    height: u32,
    validate: bool,
) -> Result<ProbeResult<OverdrawCoverage>, Error> {
    let buffer_bytes = godray_shader::overdraw::buffer_bytes(width, height)
        .map_err(|error| Error::UnsupportedCapture(format!("overdraw buffer: {error}")))?;
    let target =
        crate::shader_probe::resolve(capture, frame, event_id, TraceStage::Fragment, None, true)?;
    let instrumented = godray_shader::spirv_overdraw::instrument(&target.code, width, height, None)
        .map_err(|error| Error::UnsupportedCapture(format!("overdraw instrumentation: {error}")))?;
    let alternate = ObjectId::from_raw(0x7fff_5000 + target.pipeline.raw());
    let module_id = ObjectId::from_raw(0x7fff_7000 + target.pipeline.raw());
    let binding = match target.binding {
        ProbeBinding::Pipeline { bind_point } => ShaderProbeBinding::Pipeline {
            original: target.pipeline,
            alternate,
            bind_point,
        },
        ProbeBinding::ShaderObject => ShaderProbeBinding::ShaderObjects(
            crate::shader_probe::shader_object_alternates(capture, target.pipeline, 0x7fff_5000)?
                .into_iter()
                .map(|(original, alternate, stage)| ShaderObjectBinding {
                    original,
                    alternate,
                    stage,
                })
                .collect(),
        ),
    };
    let probe = ShaderProbe {
        binding,
        start: target.start,
        end: target.end,
        command: target.command,
        instrumentation: Instrumentation {
            modules: vec![InstrumentedModule {
                pipeline: target.pipeline,
                destination: alternate,
                stage: target.stage_flag,
                module: module_id,
                original: target.module,
                spirv: instrumented.spirv,
                spec_id: instrumented.spec_id,
                patch: target.patch,
                offset: 0,
                tag: None,
            }],
            size: buffer_bytes,
            mesh_output: None,
            task_output: None,
            slots: 0,
            prefixes: Vec::new(),
            fill: Some(0),
            prefill: Vec::new(),
        },
    };
    let options = probe_options(event_id, target.depth, frame, validate);
    let output = crate::replay::execute_probed(capture, &options, &probe)?;
    let counts = godray_shader::overdraw::decode(width, height, &output.value)
        .map_err(|error| Error::UnsupportedCapture(format!("overdraw decoding: {error}")))?;
    Ok(ProbeResult {
        value: OverdrawCoverage::new(width, height, counts),
        validation: output.validation,
    })
}

fn single_overdraw(
    capture: &Capture,
    frame: u32,
    event: u32,
    width: u32,
    height: u32,
    validate: bool,
) -> Result<OverdrawCoverage, String> {
    let result =
        probe(capture, frame, event, width, height, validate).map_err(|error| error.to_string())?;
    if let Some(validation) = &result.validation
        && validation.errors() > 0
    {
        return Err(format!(
            "replay raised {} validation error(s)",
            validation.errors()
        ));
    }
    Ok(result.value)
}

pub fn probe_batch(
    capture: &Capture,
    frame: u32,
    model: &Frame,
    requests: &[OverdrawRequest],
    validate: bool,
) -> Vec<Result<OverdrawSamples, String>> {
    let capacity = godray_shader::overdraw::log_capacity();
    let buffer_bytes = match godray_shader::overdraw::log_buffer_bytes(capacity) {
        Ok(bytes) => bytes,
        Err(error) => {
            let message = format!("overdraw log buffer: {error}");
            return requests.iter().map(|_| Err(message.clone())).collect();
        }
    };
    let mut results: Vec<Option<Result<OverdrawSamples, String>>> =
        requests.iter().map(|_| None).collect();
    let mut event_indices: HashMap<u32, usize> = HashMap::with_capacity(model.events.len());
    let mut starts = Vec::with_capacity(model.events.len());
    let mut running_start = 0u32;
    for (index, event) in model.events.iter().enumerate() {
        event_indices.insert(event.id.raw(), index);
        starts.push(running_start);
        running_start = running_start.max(event.command_end);
    }
    let mut cache: HashMap<InstrumentationKey, CachedInstrumentation> = HashMap::new();
    let mut alternates: HashMap<(ObjectId, u32, u32, u32), ObjectId> = HashMap::new();
    let mut alternate_next = 0x7ffa_0000u32;
    let mut used: BTreeSet<ObjectId> = capture.objects.iter().map(|entry| entry.id).collect();
    for position in 0..requests.len() {
        used.insert(ObjectId::from_raw(
            0x7ffd_0000u32.wrapping_add(position as u32),
        ));
        used.insert(ObjectId::from_raw(
            0x7ffe_0000u32.wrapping_add(position as u32),
        ));
    }
    let mut planned: Vec<PlannedOverdraw> = Vec::new();
    for (request_index, request) in requests.iter().enumerate() {
        if let Err(error) = godray_shader::overdraw::buffer_bytes(request.width, request.height) {
            results[request_index] = Some(Err(format!("overdraw buffer: {error}")));
            continue;
        }
        let Some(&index) = event_indices.get(&request.event) else {
            results[request_index] = Some(Err(format!(
                "event {} does not exist in frame {frame}",
                request.event
            )));
            continue;
        };
        let target = match crate::shader_probe::resolve_event(
            capture,
            model,
            index,
            starts[index],
            request.event,
            TraceStage::Fragment,
            None,
            true,
        ) {
            Ok(target) => target,
            Err(error) => {
                results[request_index] = Some(Err(error.to_string()));
                continue;
            }
        };
        let shader_object_members = match target.binding {
            ProbeBinding::Pipeline { bind_point: 0 }
                if matches!(target.patch, ModulePatch::Stage | ModulePatch::InsertStage) =>
            {
                Vec::new()
            }
            ProbeBinding::ShaderObject if target.patch == ModulePatch::Stage => {
                match crate::shader_probe::shader_object_alternates(capture, target.pipeline, 0) {
                    Ok(entries) => entries
                        .into_iter()
                        .map(|(original, _, stage)| (original, stage))
                        .collect(),
                    Err(error) => {
                        results[request_index] = Some(Err(error.to_string()));
                        continue;
                    }
                }
            }
            _ => {
                results[request_index] = Some(
                    single_overdraw(
                        capture,
                        frame,
                        request.event,
                        request.width,
                        request.height,
                        validate,
                    )
                    .map(OverdrawSamples::Dense),
                );
                continue;
            }
        };
        let push_candidate = pipeline_push_layout(capture, &target);
        let key = (target.module, request.width, request.height, push_candidate);
        let cached = if let Some(cached) = cache.get(&key) {
            (
                cached.spirv.clone(),
                cached.spec_id,
                cached.tag_spec_id,
                cached.module_id,
            )
        } else {
            let instrumented: Result<(Vec<u32>, u32, Option<u32>), String> = match push_candidate {
                Some((_, offset)) => match godray_shader::spirv_overdraw::instrument_log_push(
                    &target.code,
                    request.width,
                    request.height,
                    capacity,
                    None,
                    offset,
                ) {
                    Ok(instrumented) => Ok((instrumented.spirv, instrumented.spec_id, None)),
                    Err(_) => godray_shader::spirv_overdraw::instrument_log(
                        &target.code,
                        request.width,
                        request.height,
                        capacity,
                        None,
                    )
                    .map(|instrumented| {
                        (
                            instrumented.spirv,
                            instrumented.spec_id,
                            Some(instrumented.tag_spec_id),
                        )
                    })
                    .map_err(|error| error.to_string()),
                },
                None => godray_shader::spirv_overdraw::instrument_log(
                    &target.code,
                    request.width,
                    request.height,
                    capacity,
                    None,
                )
                .map(|instrumented| {
                    (
                        instrumented.spirv,
                        instrumented.spec_id,
                        Some(instrumented.tag_spec_id),
                    )
                })
                .map_err(|error| error.to_string()),
            };
            let (spirv, spec_id, tag_spec_id) = match instrumented {
                Ok(instrumented) => instrumented,
                Err(error) => {
                    results[request_index] =
                        Some(Err(format!("overdraw instrumentation: {error}")));
                    continue;
                }
            };
            let mut raw = 0x7fc0_0000u32;
            while used.contains(&ObjectId::from_raw(raw)) {
                raw = raw.wrapping_add(1);
            }
            let module_id = ObjectId::from_raw(raw);
            used.insert(module_id);
            let entry = (spirv.clone(), spec_id, tag_spec_id, module_id);
            cache.insert(
                key,
                CachedInstrumentation {
                    spirv,
                    spec_id,
                    tag_spec_id,
                    module_id,
                },
            );
            entry
        };
        let push_layout = if cached.2.is_none() {
            push_candidate
        } else {
            None
        };
        let destination = if let Some((_, offset)) = push_layout {
            let alternate_key = (target.pipeline, request.width, request.height, offset);
            match alternates.get(&alternate_key) {
                Some(destination) => *destination,
                None => {
                    let destination = allocate_alternate(&mut used, &mut alternate_next);
                    alternates.insert(alternate_key, destination);
                    destination
                }
            }
        } else {
            ObjectId::NONE
        };
        let shader_object_delta = if matches!(target.binding, ProbeBinding::ShaderObject) {
            match allocate_shader_object_delta(&shader_object_members, &mut used) {
                Ok(delta) => Some(delta),
                Err(message) => {
                    results[request_index] = Some(Err(message));
                    continue;
                }
            }
        } else {
            None
        };
        planned.push(PlannedOverdraw {
            request_index,
            event: request.event,
            width: request.width,
            height: request.height,
            target,
            spirv: cached.0,
            spec_id: cached.1,
            tag_spec_id: cached.2,
            module_id: cached.3,
            push_layout,
            destination,
            shader_object_delta,
            shader_object_members,
        });
    }
    planned.sort_by_key(|entry| entry.event);
    let dimensions: Vec<(u32, u32)> = planned
        .iter()
        .map(|entry| (entry.width, entry.height))
        .collect();
    let mut pending: Vec<Vec<usize>> = plan_overdraw_log_batches(&dimensions);
    pending.reverse();
    crate::replay::trace("overdraw plan");
    while let Some(chunk_indices) = pending.pop() {
        let chunk: Vec<&PlannedOverdraw> =
            chunk_indices.iter().map(|&index| &planned[index]).collect();
        let mut windows = Vec::with_capacity(chunk.len());
        let mut modules = Vec::with_capacity(chunk.len());
        let mut shared_modules = BTreeSet::new();
        let mut entries = Vec::with_capacity(chunk.len());
        for (tag, entry) in chunk.iter().enumerate() {
            let tag = tag as u32;
            let module_id = entry.module_id;
            let (binding, destination, push_constant, shared_module) = match entry.target.binding {
                ProbeBinding::Pipeline { bind_point } => {
                    if let (Some((layout, offset)), None) = (entry.push_layout, entry.tag_spec_id) {
                        let alternate = entry.destination;
                        (
                            ShaderProbeBinding::Pipeline {
                                original: entry.target.pipeline,
                                alternate,
                                bind_point,
                            },
                            alternate,
                            Some(ShaderProbePushConstant {
                                layout,
                                offset,
                                value: tag,
                            }),
                            true,
                        )
                    } else {
                        let alternate = ObjectId::from_raw(0x7ffd_0000 + tag);
                        (
                            ShaderProbeBinding::Pipeline {
                                original: entry.target.pipeline,
                                alternate,
                                bind_point,
                            },
                            alternate,
                            None,
                            false,
                        )
                    }
                }
                ProbeBinding::ShaderObject => {
                    let delta = entry
                        .shader_object_delta
                        .expect("shader object overdraw plan carries an alternate delta");
                    let bindings = entry
                        .shader_object_members
                        .iter()
                        .map(|(original, stage)| ShaderObjectBinding {
                            original: *original,
                            alternate: ObjectId::from_raw(delta.wrapping_add(original.raw())),
                            stage: *stage,
                        })
                        .collect();
                    (
                        ShaderProbeBinding::ShaderObjects(bindings),
                        ObjectId::from_raw(delta.wrapping_add(entry.target.module.raw())),
                        None,
                        false,
                    )
                }
            };
            windows.push(ShaderProbeWindow {
                binding,
                start: entry.target.start,
                end: entry.target.end,
                push_constant,
            });
            if !shared_module || shared_modules.insert(destination) {
                modules.push(InstrumentedModule {
                    pipeline: entry.target.pipeline,
                    destination,
                    stage: entry.target.stage_flag,
                    module: module_id,
                    original: entry.target.module,
                    spirv: entry.spirv.clone(),
                    spec_id: entry.spec_id,
                    patch: entry.target.patch,
                    offset: 0,
                    tag: (!shared_module).then(|| InstrumentedTag {
                        spec_id: entry
                            .tag_spec_id
                            .expect("non-push overdraw instrumentation carries a tag constant"),
                        value: tag,
                    }),
                });
            }
            entries.push((
                entry.request_index,
                entry.event,
                entry.width,
                entry.height,
                entry.target.depth,
            ));
        }
        let Some(last) = entries.last() else {
            continue;
        };
        let probe = ShaderProbeBatch {
            windows,
            instrumentation: Instrumentation {
                modules,
                size: buffer_bytes,
                mesh_output: None,
                task_output: None,
                slots: 0,
                prefixes: Vec::new(),
                fill: None,
                prefill: vec![(0, vec![0u8; LOG_HEADER_BYTES as usize])],
            },
            log_capacity: Some(capacity),
        };
        let options = probe_options(last.1, last.4, frame, validate);
        let outcome = match crate::replay::execute_probed_batch(capture, &options, &probe, model) {
            Ok(output) => {
                if let Some(validation) = &output.validation
                    && validation.errors() > 0
                {
                    Err(format!(
                        "replay raised {} validation error(s)",
                        validation.errors()
                    ))
                } else {
                    Ok(output.value)
                }
            }
            Err(error) => Err(error.to_string()),
        };
        let log_events: Vec<OverdrawLogEvent> = entries
            .iter()
            .enumerate()
            .map(|(tag, &(_, _, width, height, _))| OverdrawLogEvent {
                tag: tag as u32,
                width,
                height,
            })
            .collect();
        crate::replay::trace("overdraw decode");
        let decoded = outcome.and_then(|bytes| decode_overdraw_log(&bytes, capacity, &log_events));
        crate::replay::trace("overdraw decoded");
        match decoded {
            Ok(decoded) => {
                for ((request_index, ..), result) in entries.iter().zip(decoded) {
                    results[*request_index] = Some(Ok(result));
                }
            }
            Err(message) if message == godray_model::OVERDRAW_LOG_OVERFLOW_MESSAGE => {
                if chunk_indices.len() == 1 {
                    let entry = &planned[chunk_indices[0]];
                    results[entry.request_index] = Some(
                        single_overdraw(
                            capture,
                            frame,
                            entry.event,
                            entry.width,
                            entry.height,
                            validate,
                        )
                        .map(OverdrawSamples::Dense),
                    );
                } else {
                    let middle = chunk_indices.len() / 2;
                    pending.push(chunk_indices[middle..].to_vec());
                    pending.push(chunk_indices[..middle].to_vec());
                }
            }
            Err(_message) => {
                for (request_index, event, width, height, _) in &entries {
                    results[*request_index] = Some(
                        single_overdraw(capture, frame, *event, *width, *height, validate)
                            .map(OverdrawSamples::Dense),
                    );
                }
            }
        }
    }
    crate::replay::trace("overdraw chunks complete");
    results
        .into_iter()
        .map(|result| result.unwrap_or_else(|| Err("overdraw produced no result".to_owned())))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shader_object_alternate_deltas_avoid_captured_and_sibling_ids() {
        let members = [(ObjectId::from_raw(1), 0x10), (ObjectId::from_raw(2), 0x20)];
        let mut used = BTreeSet::from([ObjectId::from_raw(0x2000_0001)]);
        let first =
            allocate_shader_object_delta(&members, &mut used).expect("first alternate delta");
        assert_eq!(first, 0x2000_0001);
        let second =
            allocate_shader_object_delta(&members, &mut used).expect("second alternate delta");
        assert_eq!(second, 0x2000_0003);
        let mut destinations: Vec<u32> = [first, second]
            .into_iter()
            .flat_map(|delta| {
                members
                    .iter()
                    .map(move |(member, _)| delta.wrapping_add(member.raw()))
            })
            .collect();
        destinations.sort_unstable();
        destinations.dedup();
        assert_eq!(destinations.len(), 4);
        assert!(!destinations.contains(&0x2000_0001));
    }

    #[test]
    fn log_decoder_groups_records_by_tag_and_pixel() {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&4u32.to_le_bytes());
        bytes.extend_from_slice(&0u32.to_le_bytes());
        for (pixel, tag) in [(1u32, 0u32), (1, 0), (3, 1), (0, 1)] {
            bytes.extend_from_slice(&pixel.to_le_bytes());
            bytes.extend_from_slice(&tag.to_le_bytes());
        }
        let decoded = decode_overdraw_log(
            &bytes,
            8,
            &[
                OverdrawLogEvent {
                    tag: 0,
                    width: 2,
                    height: 2,
                },
                OverdrawLogEvent {
                    tag: 1,
                    width: 2,
                    height: 2,
                },
            ],
        )
        .expect("decode log");
        let OverdrawSamples::Dense(first) = &decoded[0] else {
            panic!("small target decodes to a dense grid");
        };
        assert_eq!(first.counts, vec![0, 2, 0, 0]);
        let OverdrawSamples::Dense(second) = &decoded[1] else {
            panic!("small target decodes to a dense grid");
        };
        assert_eq!(second.counts, vec![1, 0, 0, 1]);
    }
}
