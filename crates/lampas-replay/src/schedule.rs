use std::collections::{BTreeMap, BTreeSet};

use lampas_core::ObjectId;
use lampas_frame::Capture;
use lampas_model::vulkan::{Object, SemaphoreSignal, SparseBind, Submission};

use crate::error::Error;

pub enum Operation<'a> {
    Submit(&'a Submission),
    SparseBind(&'a SparseBind),
}

impl Operation<'_> {
    pub fn sequence(&self) -> u64 {
        match self {
            Self::Submit(submission) => submission.sequence,
            Self::SparseBind(bind) => bind.sequence,
        }
    }

    fn waits(&self) -> &[SemaphoreSignal] {
        match self {
            Self::Submit(submission) => &submission.waits,
            Self::SparseBind(bind) => &bind.waits,
        }
    }

    fn signals(&self) -> &[SemaphoreSignal] {
        match self {
            Self::Submit(submission) => &submission.signals,
            Self::SparseBind(bind) => &bind.signals,
        }
    }
}

pub struct Plan {
    pub order: Vec<usize>,
    pub waits: Vec<Vec<SemaphoreSignal>>,
    pub external: Vec<Vec<(SemaphoreSignal, ExternalSource, u64)>>,
    pub timelines: BTreeSet<ObjectId>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExternalSource {
    Acquired,
    Timeline,
    SignaledBeforeFrame,
}

struct Producer {
    operation: usize,
    value: u64,
}

pub fn plan(capture: &Capture, frame: u32, operations: &[Operation<'_>]) -> Result<Plan, Error> {
    let mut timeline: BTreeSet<ObjectId> = BTreeSet::new();
    for entry in capture.objects.iter() {
        if let Object::Semaphore(semaphore) = &entry.object
            && semaphore.timeline
        {
            timeline.insert(entry.id);
        }
    }
    let acquired: BTreeSet<ObjectId> = capture
        .frame_ops_for(frame)
        .filter_map(|operation| match operation {
            lampas_frame::FrameOp::Acquire(acquire) => acquire.semaphore,
            _ => None,
        })
        .collect();

    let frame_timelines = capture.timeline_values.get(&frame);
    let mut producers: BTreeMap<ObjectId, Vec<Producer>> = BTreeMap::new();
    for (index, operation) in operations.iter().enumerate() {
        for signal in operation.signals() {
            producers
                .entry(signal.semaphore)
                .or_default()
                .push(Producer {
                    operation: index,
                    value: signal.value,
                });
        }
    }

    let mut dependencies: Vec<Vec<usize>> = vec![Vec::new(); operations.len()];
    let mut waits: Vec<Vec<SemaphoreSignal>> = vec![Vec::new(); operations.len()];
    let mut external: Vec<Vec<SemaphoreSignal>> = vec![Vec::new(); operations.len()];
    let mut consumed: BTreeMap<ObjectId, BTreeSet<usize>> = BTreeMap::new();
    for (index, operation) in operations.iter().enumerate() {
        for wait in operation.waits() {
            let is_timeline = timeline.contains(&wait.semaphore);
            if is_timeline && wait.value == 0 {
                continue;
            }
            let starting_value = frame_timelines
                .and_then(|values| values.get(&wait.semaphore))
                .copied()
                .unwrap_or(0);
            let producer = producers.get(&wait.semaphore).and_then(|candidates| {
                if is_timeline {
                    if wait.value <= starting_value {
                        return None;
                    }
                    candidates
                        .iter()
                        .filter(|candidate| {
                            candidate.operation != index && candidate.value >= wait.value
                        })
                        .min_by_key(|candidate| (candidate.value, candidate.operation))
                } else {
                    let available = candidates.iter().filter(|candidate| {
                        candidate.operation != index
                            && !consumed
                                .get(&wait.semaphore)
                                .is_some_and(|used| used.contains(&candidate.operation))
                    });
                    available
                        .filter(|candidate| candidate.operation < index)
                        .min_by_key(|candidate| candidate.operation)
                }
            });
            match producer {
                Some(producer) => {
                    if !timeline.contains(&wait.semaphore) {
                        consumed
                            .entry(wait.semaphore)
                            .or_default()
                            .insert(producer.operation);
                    }
                    waits[index].push(*wait);
                    if !dependencies[index].contains(&producer.operation) {
                        dependencies[index].push(producer.operation);
                    }
                }
                None => external[index].push(*wait),
            }
        }
    }

    Ok(Plan {
        order: topological(&dependencies)?,
        waits,
        external: external
            .into_iter()
            .zip(operations.iter())
            .map(|(entries, operation)| {
                entries
                    .into_iter()
                    .map(|wait| {
                        let source = if acquired.contains(&wait.semaphore) {
                            ExternalSource::Acquired
                        } else if timeline.contains(&wait.semaphore) {
                            ExternalSource::Timeline
                        } else {
                            ExternalSource::SignaledBeforeFrame
                        };
                        (wait, source, operation.sequence())
                    })
                    .collect()
            })
            .collect(),
        timelines: timeline,
    })
}

pub struct Leading {
    pub signals: Vec<Vec<SemaphoreSignal>>,
    pub timeline: BTreeMap<ObjectId, u64>,
    pub unsatisfied: BTreeSet<ObjectId>,
    pub unsatisfied_waits: usize,
}

pub fn lead_frame_waits(
    plan: &mut Plan,
    signaled: &BTreeSet<ObjectId>,
    timelines: &BTreeMap<ObjectId, u64>,
    external_lineage: &BTreeMap<ObjectId, Vec<lampas_model::vulkan::SemaphoreExternal>>,
    local: impl Fn(usize, &SemaphoreSignal) -> bool,
) -> Leading {
    let mut signals: Vec<Vec<SemaphoreSignal>> = vec![Vec::new(); plan.waits.len()];
    let mut timeline_lead = BTreeMap::new();
    let mut unsatisfied = BTreeSet::new();
    let mut unsatisfied_waits = 0usize;
    let mut led = BTreeSet::new();
    for index in 0..plan.waits.len() {
        let external = std::mem::take(&mut plan.external[index]);
        for (wait, source, sequence) in external {
            if source == ExternalSource::Timeline {
                let proven = timelines
                    .get(&wait.semaphore)
                    .copied()
                    .is_some_and(|start| wait.value <= start);
                if proven && local(index, &wait) {
                    let start = timelines[&wait.semaphore];
                    timeline_lead
                        .entry(wait.semaphore)
                        .and_modify(|value: &mut u64| *value = (*value).max(start))
                        .or_insert(start);
                    plan.waits[index].push(wait);
                    continue;
                }
                unsatisfied_waits = unsatisfied_waits.saturating_add(1);
                unsatisfied.insert(wait.semaphore);
                plan.external[index].push((wait, source, sequence));
                continue;
            }
            if source == ExternalSource::SignaledBeforeFrame {
                let proven = signaled.contains(&wait.semaphore)
                    || external_lineage.contains_key(&wait.semaphore);
                if proven && local(index, &wait) && led.insert(wait.semaphore) {
                    signals[index].push(wait);
                    plan.waits[index].push(wait);
                    continue;
                }
                unsatisfied_waits = unsatisfied_waits.saturating_add(1);
                unsatisfied.insert(wait.semaphore);
            }
            plan.external[index].push((wait, source, sequence));
        }
    }
    Leading {
        signals,
        timeline: timeline_lead,
        unsatisfied,
        unsatisfied_waits,
    }
}

fn topological(dependencies: &[Vec<usize>]) -> Result<Vec<usize>, Error> {
    let count = dependencies.len();
    let mut remaining: Vec<usize> = dependencies.iter().map(Vec::len).collect();
    let mut consumers: Vec<Vec<usize>> = vec![Vec::new(); count];
    for (index, items) in dependencies.iter().enumerate() {
        for dependency in items {
            consumers[*dependency].push(index);
        }
    }
    let mut ready: BTreeSet<usize> = (0..count).filter(|index| remaining[*index] == 0).collect();
    let mut order = Vec::with_capacity(count);
    while let Some(index) = ready.pop_first() {
        order.push(index);
        for consumer in &consumers[index] {
            remaining[*consumer] -= 1;
            if remaining[*consumer] == 0 {
                ready.insert(*consumer);
            }
        }
    }
    if order.len() != count {
        return Err(Error::SubmissionCycle);
    }
    Ok(order)
}
