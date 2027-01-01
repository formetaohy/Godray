use std::collections::{BTreeMap, BTreeSet};

use godray_core::ObjectId;
use godray_model::profile::CounterValue;
use godray_model::vulkan::command::Command;
use godray_model::vulkan::gpa::{
    GPA_SAMPLE_TYPE_CUMULATIVE_AMD, GPA_SAMPLE_TYPE_TIMING_AMD, GPA_SAMPLE_TYPE_TRACE_AMD,
    GpaPerfCounter, GpaSampleBeginInfo, sample_type_name,
};
use godray_model::vulkan::{HostEventKind, Object, QueryKind, QueryResult};

use crate::frame::capture::{Capture, FrameOp};
use crate::frame::graph::Frame;
use crate::frame::timing::QueryPhase;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CapturedCounterSample {
    pub begin_event: Option<u32>,
    pub end_event: Option<u32>,
    pub pass: Option<u32>,
    pub label: String,
    pub counters: Vec<CounterValue>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CapturedCounters {
    pub samples: Vec<CapturedCounterSample>,
    pub diagnostics: Vec<String>,
}

#[derive(Clone)]
struct GpaSample {
    begin_event: u32,
    end_event: Option<u32>,
    pass: Option<u32>,
    label: String,
    info: GpaSampleBeginInfo,
}

impl CapturedCounters {
    fn diagnostic(&mut self, message: String) {
        if !self.diagnostics.contains(&message) {
            self.diagnostics.push(message);
        }
    }
}

fn nearest_pass(frame: &Frame, index: usize) -> Option<u32> {
    frame.events[index]
        .pass
        .map(|(pass, _)| frame.events[pass].id.raw())
}

fn gpa_counter_name(counter: &GpaPerfCounter) -> String {
    format!(
        "gpa {}:{}:{}",
        counter.block_type, counter.block_instance, counter.event_id
    )
}

fn decode_gpa_counters(
    info: &GpaSampleBeginInfo,
    data: &[u8],
) -> Result<Vec<CounterValue>, String> {
    let count = info.perf_counters.len();
    let width = if count != 0 && data.len() == count * 8 {
        8
    } else if count != 0 && data.len() == count * 4 {
        4
    } else {
        return Err(format!(
            "captured {} byte(s) of results for {count} requested 64-bit counter(s)",
            data.len()
        ));
    };
    let mut counters = Vec::with_capacity(count);
    for (index, counter) in info.perf_counters.iter().enumerate() {
        let offset = index * width;
        let value = match width {
            8 => u64::from_le_bytes(
                data[offset..offset + 8]
                    .try_into()
                    .expect("eight byte counter word"),
            ),
            _ => u64::from(u32::from_le_bytes(
                data[offset..offset + 4]
                    .try_into()
                    .expect("four byte counter word"),
            )),
        };
        counters.push(CounterValue::named(gpa_counter_name(counter), value));
    }
    Ok(counters)
}

fn gpa_counters(capture: &Capture, frame: &Frame, out: &mut CapturedCounters) {
    let mut recording_ids: BTreeSet<u32> = frame
        .events
        .iter()
        .filter_map(|event| event.command.map(|(recording, _)| recording))
        .collect();
    let mut command_lists: BTreeMap<u32, Vec<Command>> = BTreeMap::new();
    for recording in std::mem::take(&mut recording_ids) {
        let Ok(mut stream) = capture.command_stream(recording) else {
            continue;
        };
        let mut commands = Vec::with_capacity(stream.len() as usize);
        let mut failed = false;
        while let Some(command) = stream.next_command() {
            match command {
                Ok(command) => commands.push(command.into_owned()),
                Err(error) => {
                    out.diagnostic(format!(
                        "GPA commands of recording {recording} could not be decoded: {error}"
                    ));
                    failed = true;
                    break;
                }
            }
        }
        if !failed {
            command_lists.insert(recording, commands);
        }
    }
    let mut samples: BTreeMap<(u32, u32), GpaSample> = BTreeMap::new();
    for (index, event) in frame.events.iter().enumerate() {
        let Some((recording, command_index)) = event.command else {
            continue;
        };
        let Some(command) = command_lists
            .get(&recording)
            .and_then(|commands| commands.get(command_index as usize))
        else {
            continue;
        };
        match command {
            Command::BeginGpaSample {
                session,
                info,
                sample_id,
            } => {
                samples.insert(
                    (session.raw(), *sample_id),
                    GpaSample {
                        begin_event: event.id.raw(),
                        end_event: None,
                        pass: nearest_pass(frame, index),
                        label: event.label.clone(),
                        info: info.clone(),
                    },
                );
            }
            Command::EndGpaSample { session, sample_id } => {
                if let Some(sample) = samples.get_mut(&(session.raw(), *sample_id)) {
                    sample.end_event = Some(event.id.raw());
                }
            }
            _ => {}
        }
    }
    let mut decoded: BTreeSet<(u32, u32)> = BTreeSet::new();
    for operation in capture.frame_ops_for(frame.frame) {
        let FrameOp::HostEvent(host) = operation else {
            continue;
        };
        let HostEventKind::GpaSessionResults {
            session,
            sample_id,
            size,
            data,
        } = &host.kind
        else {
            continue;
        };
        if data.is_empty() {
            if *size != 0 {
                out.diagnostic(format!(
                    "GPA sample {sample_id} of {} reports {size} result byte(s), but the capture holds none of them",
                    session.raw()
                ));
            }
            continue;
        }
        if !decoded.insert((session.raw(), *sample_id)) {
            continue;
        }
        let Some(sample) = samples.get(&(session.raw(), *sample_id)).cloned() else {
            out.diagnostic(format!(
                "GPA sample {sample_id} of {} was read on the host without a BeginGpaSample event in frame {}",
                session.raw(),
                frame.frame
            ));
            continue;
        };
        if sample.info.sample_type == GPA_SAMPLE_TYPE_TRACE_AMD {
            out.diagnostic(format!(
                "GPA sample {sample_id} of {} is a trace sample whose {size} opaque byte(s) cannot be expressed as counters",
                session.raw()
            ));
            continue;
        }
        if sample.info.perf_counters.is_empty() {
            out.diagnostic(format!(
                "GPA sample {sample_id} of {} requested no performance counters",
                session.raw()
            ));
            continue;
        }
        if !matches!(
            sample.info.sample_type,
            GPA_SAMPLE_TYPE_CUMULATIVE_AMD | GPA_SAMPLE_TYPE_TIMING_AMD
        ) {
            out.diagnostic(format!(
                "GPA sample {sample_id} of {} uses unknown sample type {} ({})",
                session.raw(),
                sample.info.sample_type,
                sample_type_name(sample.info.sample_type)
            ));
            continue;
        }
        match decode_gpa_counters(&sample.info, data) {
            Ok(counters) => out.samples.push(CapturedCounterSample {
                begin_event: Some(sample.begin_event),
                end_event: sample.end_event,
                pass: sample.pass,
                label: sample.label,
                counters,
            }),
            Err(reason) => out.diagnostic(format!(
                "GPA sample {sample_id} of {} cannot be decoded: {reason}",
                session.raw()
            )),
        }
    }
}

fn query_result_for(
    capture: &Capture,
    frame: u32,
    pool: ObjectId,
    query: u32,
) -> Option<&QueryResult> {
    let same_frame = capture
        .query_results
        .iter()
        .filter(|result| result.pool == pool && result.contains(query))
        .filter(|result| result.frame_index == frame)
        .max_by_key(|result| result.sequence);
    if same_frame.is_some() {
        return same_frame;
    }
    capture
        .query_results
        .iter()
        .filter(|result| result.pool == pool && result.contains(query))
        .filter(|result| result.frame_index > frame)
        .min_by_key(|result| (result.frame_index, result.sequence))
}

struct PerformanceQueryEntry {
    begin_event: Option<u32>,
    end_event: Option<u32>,
    pass: Option<u32>,
    label: String,
}

fn performance_query_counters(capture: &Capture, frame: &Frame, out: &mut CapturedCounters) {
    let mut queries: BTreeMap<(ObjectId, u32), PerformanceQueryEntry> = BTreeMap::new();
    for (index, event) in frame.events.iter().enumerate() {
        let Some(annotation) = &event.query else {
            continue;
        };
        if annotation.kind != QueryKind::Performance {
            continue;
        }
        let entry = queries
            .entry((annotation.pool, annotation.query))
            .or_insert_with(|| PerformanceQueryEntry {
                begin_event: None,
                end_event: None,
                pass: None,
                label: format!(
                    "performance query #{} query {}",
                    annotation.pool.raw(),
                    annotation.query
                ),
            });
        match annotation.phase {
            QueryPhase::Begin | QueryPhase::Point => {
                if entry.begin_event.is_none() {
                    entry.begin_event = Some(event.id.raw());
                    entry.pass = nearest_pass(frame, index);
                }
            }
            QueryPhase::End => entry.end_event = Some(event.id.raw()),
        }
    }
    for (
        (pool_id, query),
        PerformanceQueryEntry {
            begin_event,
            end_event,
            pass,
            label,
        },
    ) in queries
    {
        let Some(result) = query_result_for(capture, frame.frame, pool_id, query) else {
            out.diagnostic(format!("captured {label} has no result in the capture"));
            continue;
        };
        if !result.available(query) {
            out.diagnostic(format!("captured {label} result is not available"));
            continue;
        }
        let Some(pool) = capture
            .objects
            .get(pool_id)
            .and_then(|entry| match &entry.object {
                Object::QueryPool(pool) => Some(pool),
                _ => None,
            })
        else {
            out.diagnostic(format!(
                "{label} pool #{pool_id} is missing from the capture",
                pool_id = pool_id.raw()
            ));
            continue;
        };
        let Some(row) = result.row(query) else {
            out.diagnostic(format!("{label} result row is missing from the capture"));
            continue;
        };
        let names = pool.counter_names();
        if names.len() != row.len() {
            out.diagnostic(format!(
                "{label} result holds {} value(s) for {} captured counter(s)",
                row.len(),
                names.len()
            ));
            continue;
        }
        let counters: Vec<CounterValue> = names
            .into_iter()
            .zip(row.iter().copied())
            .enumerate()
            .map(|(index, (name, raw))| {
                let value = pool
                    .performance_counters
                    .get(index)
                    .map_or(raw, |counter| counter.value(raw));
                CounterValue::named(name, value)
            })
            .collect();
        out.samples.push(CapturedCounterSample {
            begin_event,
            end_event,
            pass,
            label,
            counters,
        });
    }
}

pub fn captured_counters(capture: &Capture, frame: &Frame) -> CapturedCounters {
    let mut out = CapturedCounters::default();
    gpa_counters(capture, frame, &mut out);
    performance_query_counters(capture, frame, &mut out);
    out
}

pub fn merge_span_counters(target: &mut Vec<CounterValue>, counters: &[CounterValue]) {
    for counter in counters {
        if let Some(existing) = target
            .iter_mut()
            .find(|candidate| candidate.counter == counter.counter)
        {
            existing.value = existing.value.saturating_add(counter.value);
        } else {
            target.push(counter.clone());
        }
    }
}
