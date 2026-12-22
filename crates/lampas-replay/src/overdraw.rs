use std::collections::{BTreeSet, HashMap};

use lampas_core::ObjectId;
use lampas_frame::{Capture, Frame};
use lampas_model::{OverdrawCoverage, OverdrawRequest, OverdrawSamples, OverdrawSparse};
use lampas_shader::overdraw::{LOG_HEADER_BYTES, LOG_RECORD_BYTES};
use lampas_shader::trace::TraceStage;

use crate::error::Error;
use crate::instrument::{
    Instrumentation, InstrumentedModule, InstrumentedTag, ModulePatch, ShaderObjectBinding,
    ShaderProbe, ShaderProbeBatch, ShaderProbeBinding, ShaderProbeWindow,
};
use crate::replay::{Boundary, Options, ProbeResult};
use crate::shader_probe::{ProbeBinding, StageTarget};

struct CachedInstrumentation {
    spirv: Vec<u32>,
    spec_id: u32,
    tag_spec_id: u32,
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
    tag_spec_id: u32,
    module_id: ObjectId,
    shader_object_delta: Option<u32>,
    shader_object_members: Vec<(ObjectId, u32)>,
}

const SHADER_OBJECT_ALTERNATE_START: u32 = 0x2000_0000;
const OVERDRAW_DENSE_PIXELS: u64 = 4 * 1024 * 1024;
const OVERDRAW_DENSE_DECODE_BUDGET: u64 = 256 * 1024 * 1024;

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

enum LogBucket {
    Dense(Vec<u32>),
    Sparse(HashMap<u32, u32>),
}

fn decode_log(
    bytes: &[u8],
    capacity: u32,
    events: &[(u32, u32)],
) -> Result<Vec<OverdrawSamples>, String> {
    if bytes.len() < LOG_HEADER_BYTES as usize {
        return Err("overdraw log output is shorter than its header".to_owned());
    }
    let count = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
    if count > capacity {
        return Err("overdraw log overflowed its fragment budget".to_owned());
    }
    let count = count as usize;
    let length = (LOG_HEADER_BYTES as usize)
        .checked_add(
            count
                .checked_mul(LOG_RECORD_BYTES as usize)
                .ok_or_else(|| "overdraw log size overflows".to_owned())?,
        )
        .ok_or_else(|| "overdraw log size overflows".to_owned())?;
    let records = bytes
        .get(LOG_HEADER_BYTES as usize..length)
        .ok_or_else(|| "overdraw log output is truncated".to_owned())?;
    let mut buckets: Vec<LogBucket> = events
        .iter()
        .map(|&(width, height)| {
            let pixels = u64::from(width) * u64::from(height);
            if pixels <= OVERDRAW_DENSE_PIXELS {
                LogBucket::Dense(vec![0u32; pixels as usize])
            } else {
                LogBucket::Sparse(HashMap::new())
            }
        })
        .collect();
    for record in records.as_chunks::<{ LOG_RECORD_BYTES as usize }>().0 {
        let pixel = u32::from_le_bytes([record[0], record[1], record[2], record[3]]);
        let tag = u32::from_le_bytes([record[4], record[5], record[6], record[7]]) as usize;
        let Some(&(width, height)) = events.get(tag) else {
            return Err("overdraw log event tag is out of range".to_owned());
        };
        if u64::from(pixel) >= u64::from(width) * u64::from(height) {
            return Err("overdraw log pixel index is out of range".to_owned());
        }
        match &mut buckets[tag] {
            LogBucket::Dense(counts) => {
                counts[pixel as usize] = counts[pixel as usize].saturating_add(1);
            }
            LogBucket::Sparse(counts) => {
                let count = counts.entry(pixel).or_insert(0);
                *count = count.saturating_add(1);
            }
        }
    }
    let mut results = Vec::with_capacity(events.len());
    for (bucket, &(width, height)) in buckets.into_iter().zip(events.iter()) {
        match bucket {
            LogBucket::Dense(counts) => results.push(OverdrawSamples::Dense(
                OverdrawCoverage::new(width, height, counts),
            )),
            LogBucket::Sparse(counts) => results.push(OverdrawSamples::Sparse(
                OverdrawSparse::new(width, height, counts.into_iter().collect()),
            )),
        }
    }
    Ok(results)
}

pub fn probe_batch(
    capture: &Capture,
    frame: u32,
    model: &Frame,
    requests: &[OverdrawRequest],
    validate: bool,
) -> Vec<Result<OverdrawSamples, String>> {
    let capacity = lampas_shader::overdraw::log_capacity();
    let buffer_bytes = match lampas_shader::overdraw::log_buffer_bytes(capacity) {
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
    for (request_index, request) in requests.iter().enumerate() {
        if let Err(error) = lampas_shader::overdraw::buffer_bytes(request.width, request.height) {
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
        let key = (target.module, request.width, request.height);
        let cached = if let Some(cached) = cache.get(&key) {
            (
                cached.spirv.clone(),
                cached.spec_id,
                cached.tag_spec_id,
                cached.module_id,
            )
        } else {
            let instrumented = match lampas_shader::spirv_overdraw::instrument_log(
                &target.code,
                request.width,
                request.height,
                capacity,
                None,
            ) {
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
            let entry = (
                instrumented.spirv.clone(),
                instrumented.spec_id,
                instrumented.tag_spec_id,
                module_id,
            );
            cache.insert(
                key,
                CachedInstrumentation {
                    spirv: instrumented.spirv,
                    spec_id: instrumented.spec_id,
                    tag_spec_id: instrumented.tag_spec_id,
                    module_id,
                },
            );
            entry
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
            shader_object_delta,
            shader_object_members,
        });
    }
    planned.sort_by_key(|entry| entry.event);
    let mut chunks = Vec::new();
    let mut start = 0usize;
    let mut dense_bytes = 0u64;
    for (index, entry) in planned.iter().enumerate() {
        let pixels = u64::from(entry.width) * u64::from(entry.height);
        let cost = if pixels <= OVERDRAW_DENSE_PIXELS {
            pixels * 4
        } else {
            0
        };
        let count = index - start;
        if count > 0
            && (count >= lampas_model::OVERDRAW_BATCH_MAX_EVENTS
                || dense_bytes.saturating_add(cost) > OVERDRAW_DENSE_DECODE_BUDGET)
        {
            chunks.push((start, index));
            start = index;
            dense_bytes = 0;
        }
        dense_bytes = dense_bytes.saturating_add(cost);
    }
    if start < planned.len() {
        chunks.push((start, planned.len()));
    }
    crate::replay::trace("overdraw plan");
    for (start, end) in chunks {
        let chunk = &planned[start..end];
        let mut windows = Vec::with_capacity(chunk.len());
        let mut modules = Vec::with_capacity(chunk.len());
        let mut entries = Vec::with_capacity(chunk.len());
        for (tag, entry) in chunk.iter().enumerate() {
            let tag = tag as u32;
            let alternate = ObjectId::from_raw(0x7ffd_0000 + tag);
            let module_id = entry.module_id;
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
                            alternate: ObjectId::from_raw(delta.wrapping_add(original.raw())),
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
                offset: 0,
                tag: Some(InstrumentedTag {
                    spec_id: entry.tag_spec_id,
                    value: tag,
                }),
            });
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
        let dimensions: Vec<(u32, u32)> = entries.iter().map(|entry| (entry.2, entry.3)).collect();
        crate::replay::trace("overdraw decode");
        let decoded = outcome.and_then(|bytes| decode_log(&bytes, capacity, &dimensions));
        crate::replay::trace("overdraw decoded");
        match decoded {
            Ok(decoded) => {
                for ((request_index, ..), result) in entries.iter().zip(decoded) {
                    results[*request_index] = Some(Ok(result));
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
        let decoded = decode_log(&bytes, 8, &[(2, 2), (2, 2)]).expect("decode log");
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
