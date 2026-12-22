use std::collections::{BTreeSet, HashMap};

use lampas_core::ObjectId;
use lampas_frame::{Capture, Frame};
use lampas_model::{OverdrawCoverage, OverdrawRequest};
use lampas_shader::trace::TraceStage;

use crate::error::Error;
use crate::instrument::{
    Instrumentation, InstrumentedModule, ModulePatch, ShaderObjectBinding, ShaderProbe,
    ShaderProbeBatch, ShaderProbeBinding, ShaderProbeWindow,
};
use crate::replay::{Boundary, Options, ProbeResult};
use crate::shader_probe::{ProbeBinding, StageTarget};

struct CachedInstrumentation {
    spirv: Vec<u32>,
    spec_id: u32,
}

struct PlannedOverdraw {
    request_index: usize,
    event: u32,
    width: u32,
    height: u32,
    size: u64,
    target: StageTarget,
    spirv: Vec<u32>,
    spec_id: u32,
    shader_object_delta: Option<u32>,
    shader_object_members: Vec<(ObjectId, u32)>,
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
    let buffer_bytes = lampas_shader::overdraw::buffer_bytes(width, height)
        .map_err(|error| Error::UnsupportedCapture(format!("overdraw buffer: {error}")))?;
    let target =
        crate::shader_probe::resolve(capture, frame, event_id, TraceStage::Fragment, None)?;
    let instrumented = lampas_shader::spirv_overdraw::instrument(&target.code, width, height, None)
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
    let counts = lampas_shader::overdraw::decode(width, height, &output.value)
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
    requests: &[OverdrawRequest],
    validate: bool,
) -> Vec<Result<OverdrawCoverage, String>> {
    let mut results: Vec<Option<Result<OverdrawCoverage, String>>> =
        requests.iter().map(|_| None).collect();
    let model = match Frame::build(capture, frame) {
        Ok(model) => model,
        Err(error) => {
            let message = error.to_string();
            return requests.iter().map(|_| Err(message.clone())).collect();
        }
    };
    let mut event_indices: HashMap<u32, usize> = HashMap::with_capacity(model.events.len());
    let mut starts = Vec::with_capacity(model.events.len());
    let mut running_start = 0u32;
    for (index, event) in model.events.iter().enumerate() {
        event_indices.insert(event.id.raw(), index);
        starts.push(running_start);
        running_start = running_start.max(event.command_end);
    }
    let mut cache: HashMap<(ObjectId, u32, u32), CachedInstrumentation> = HashMap::new();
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
    let mut fallback = Vec::new();
    for (request_index, request) in requests.iter().enumerate() {
        let buffer_bytes =
            match lampas_shader::overdraw::buffer_bytes(request.width, request.height) {
                Ok(bytes) => bytes,
                Err(error) => {
                    results[request_index] = Some(Err(format!("overdraw buffer: {error}")));
                    continue;
                }
            };
        let Some(&index) = event_indices.get(&request.event) else {
            results[request_index] = Some(Err(format!(
                "event {} does not exist in frame {frame}",
                request.event
            )));
            continue;
        };
        let target = match crate::shader_probe::resolve_event(
            capture,
            &model,
            index,
            starts[index],
            request.event,
            TraceStage::Fragment,
            None,
        ) {
            Ok(target) => target,
            Err(error) => {
                results[request_index] = Some(Err(error.to_string()));
                continue;
            }
        };
        let shader_object_members = match target.binding {
            ProbeBinding::Pipeline { bind_point: 0 } if target.patch == ModulePatch::Stage => {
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
                fallback.push((request_index, *request));
                continue;
            }
        };
        let key = (target.module, request.width, request.height);
        let (spirv, spec_id) = if let Some(cached) = cache.get(&key) {
            (cached.spirv.clone(), cached.spec_id)
        } else {
            let instrumented = match lampas_shader::spirv_overdraw::instrument(
                &target.code,
                request.width,
                request.height,
                None,
            ) {
                Ok(instrumented) => instrumented,
                Err(error) => {
                    results[request_index] =
                        Some(Err(format!("overdraw instrumentation: {error}")));
                    continue;
                }
            };
            cache.insert(
                key,
                CachedInstrumentation {
                    spirv: instrumented.spirv.clone(),
                    spec_id: instrumented.spec_id,
                },
            );
            (instrumented.spirv, instrumented.spec_id)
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
            size: buffer_bytes,
            target,
            spirv,
            spec_id,
            shader_object_delta,
            shader_object_members,
        });
    }
    planned.sort_by_key(|entry| entry.event);
    let sizes: Vec<u64> = planned.iter().map(|entry| entry.size).collect();
    match lampas_model::plan_overdraw_batches(&sizes) {
        Ok(batches) => {
            for batch in batches {
                let mut windows = Vec::with_capacity(batch.slots.len());
                let mut modules = Vec::with_capacity(batch.slots.len());
                let mut entries = Vec::with_capacity(batch.slots.len());
                for (position, placement) in batch.slots.iter().enumerate() {
                    let entry = &planned[placement.index];
                    let alternate = ObjectId::from_raw(0x7ffd_0000 + position as u32);
                    let module_id = ObjectId::from_raw(0x7ffe_0000 + position as u32);
                    let (binding, destination) = match entry.target.binding {
                        ProbeBinding::Pipeline { bind_point } => (
                            ShaderProbeBinding::Pipeline {
                                original: entry.target.pipeline,
                                alternate,
                                bind_point,
                            },
                            alternate,
                        ),
                        ProbeBinding::ShaderObject => {
                            let delta = entry
                                .shader_object_delta
                                .expect("shader object overdraw plan carries an alternate delta");
                            let bindings = entry
                                .shader_object_members
                                .iter()
                                .map(|(original, stage)| ShaderObjectBinding {
                                    original: *original,
                                    alternate: ObjectId::from_raw(
                                        delta.wrapping_add(original.raw()),
                                    ),
                                    stage: *stage,
                                })
                                .collect();
                            (
                                ShaderProbeBinding::ShaderObjects(bindings),
                                ObjectId::from_raw(delta.wrapping_add(entry.target.module.raw())),
                            )
                        }
                    };
                    windows.push(ShaderProbeWindow {
                        binding,
                        start: entry.target.start,
                        end: entry.target.end,
                    });
                    modules.push(InstrumentedModule {
                        pipeline: entry.target.pipeline,
                        destination,
                        stage: entry.target.stage_flag,
                        module: module_id,
                        original: entry.target.module,
                        spirv: entry.spirv.clone(),
                        spec_id: entry.spec_id,
                        patch: entry.target.patch,
                        offset: placement.offset,
                    });
                    entries.push((
                        entry.request_index,
                        entry.event,
                        entry.width,
                        entry.height,
                        placement.offset,
                        placement.size,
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
                        size: batch.total_bytes,
                        mesh_output: None,
                        task_output: None,
                        slots: 0,
                        prefixes: Vec::new(),
                        fill: Some(0),
                        prefill: Vec::new(),
                    },
                };
                let options = probe_options(last.1, last.6, frame, validate);
                let outcome = match crate::replay::execute_probed_batch(capture, &options, &probe) {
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
                match outcome {
                    Ok(bytes) => {
                        for (request_index, _, width, height, offset, size, _) in entries {
                            let start = match usize::try_from(offset) {
                                Ok(start) => start,
                                Err(_) => {
                                    results[request_index] = Some(Err(
                                        "overdraw batch offset exceeds this host".to_owned(),
                                    ));
                                    continue;
                                }
                            };
                            let length = match usize::try_from(size) {
                                Ok(length) => length,
                                Err(_) => {
                                    results[request_index] = Some(Err(
                                        "overdraw batch size exceeds this host".to_owned(),
                                    ));
                                    continue;
                                }
                            };
                            let Some(end) = start.checked_add(length) else {
                                results[request_index] =
                                    Some(Err("overdraw batch range overflows".to_owned()));
                                continue;
                            };
                            let Some(slice) = bytes.get(start..end) else {
                                results[request_index] =
                                    Some(Err("overdraw batch slot is out of bounds".to_owned()));
                                continue;
                            };
                            results[request_index] = Some(
                                lampas_shader::overdraw::decode(width, height, slice)
                                    .map(|counts| OverdrawCoverage::new(width, height, counts))
                                    .map_err(|error| format!("overdraw decoding: {error}")),
                            );
                        }
                    }
                    Err(message) => {
                        for (request_index, ..) in entries {
                            results[request_index] = Some(Err(message.clone()));
                        }
                    }
                }
            }
        }
        Err(message) => {
            for entry in &planned {
                results[entry.request_index] = Some(Err(message.clone()));
            }
        }
    }
    for (request_index, request) in fallback {
        results[request_index] = Some(single_overdraw(
            capture,
            frame,
            request.event,
            request.width,
            request.height,
            validate,
        ));
    }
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
}
