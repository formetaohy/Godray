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

#[cfg(test)]
mod tests {
    use super::*;
    use lampas_core::{GraphicsApi, ObjectId};
    use lampas_frame::capture::FrameOp;
    use lampas_model::vulkan::{Acquire, Object, Semaphore, SubmissionKind};

    fn semaphore_object(capture: &mut Capture, id: ObjectId, timeline: bool) {
        capture.objects.insert(
            id,
            Some(0),
            "semaphore".to_owned(),
            Object::Semaphore(Semaphore {
                timeline,
                initial_value: 0,
            }),
        );
    }

    fn signal(semaphore: ObjectId, value: u64) -> SemaphoreSignal {
        SemaphoreSignal {
            semaphore,
            value,
            stage_mask: 0,
            device_index: 0,
        }
    }

    fn submission(
        sequence: u64,
        queue: u32,
        waits: Vec<SemaphoreSignal>,
        signals: Vec<SemaphoreSignal>,
    ) -> Submission {
        Submission {
            sequence,
            queue,
            frame_index: 0,
            descriptor_sequence: 0,
            kind: SubmissionKind::Submit,
            command_buffer_device_masks: Vec::new(),
            command_buffers: Vec::new(),
            waits,
            signals,
            fence: ObjectId::NONE,
            counter_pass_index: None,
        }
    }

    fn wait(semaphore: ObjectId) -> SemaphoreSignal {
        SemaphoreSignal {
            semaphore,
            value: 0,
            stage_mask: 0,
            device_index: 0,
        }
    }

    fn make_plan(external: Vec<(SemaphoreSignal, ExternalSource, u64)>) -> Plan {
        Plan {
            order: vec![0],
            waits: vec![Vec::new()],
            external: vec![external],
            timelines: BTreeSet::new(),
        }
    }

    #[test]
    fn schedule_plan_orders_producers_and_classifies_unresolved_waits() {
        let mut capture = Capture::blank(GraphicsApi::Vulkan);
        let semaphore = ObjectId::from_raw(31);
        semaphore_object(&mut capture, semaphore, false);
        let producer = submission(1, 0, Vec::new(), vec![signal(semaphore, 0)]);
        let consumer = submission(2, 1, vec![signal(semaphore, 0)], Vec::new());
        let operations = [Operation::Submit(&producer), Operation::Submit(&consumer)];
        let plan = crate::schedule::plan(&capture, 0, &operations).unwrap();
        assert_eq!(plan.order, vec![0, 1]);
        assert_eq!(plan.waits[1].len(), 1);

        let mut capture = Capture::blank(GraphicsApi::Vulkan);
        let semaphore = ObjectId::from_raw(32);
        semaphore_object(&mut capture, semaphore, false);
        let producer = submission(1, 0, Vec::new(), vec![signal(semaphore, 0)]);
        let first = submission(2, 1, vec![signal(semaphore, 0)], Vec::new());
        let second = submission(3, 2, vec![signal(semaphore, 0)], Vec::new());
        let operations = [
            Operation::Submit(&producer),
            Operation::Submit(&first),
            Operation::Submit(&second),
        ];
        let plan = crate::schedule::plan(&capture, 0, &operations).unwrap();
        assert_eq!(plan.waits[1].len(), 1);
        assert!(plan.waits[2].is_empty());
        assert_eq!(plan.external[2].len(), 1);
        assert_eq!(plan.external[2][0].1, ExternalSource::SignaledBeforeFrame);

        let mut capture = Capture::blank(GraphicsApi::Vulkan);
        let semaphore = ObjectId::from_raw(41);
        semaphore_object(&mut capture, semaphore, true);
        let consumer = submission(1, 0, vec![signal(semaphore, 3)], Vec::new());
        let producer = submission(2, 1, Vec::new(), vec![signal(semaphore, 5)]);
        let operations = [Operation::Submit(&consumer), Operation::Submit(&producer)];
        let plan = crate::schedule::plan(&capture, 0, &operations).unwrap();
        assert_eq!(plan.order, vec![1, 0]);
        assert_eq!(plan.waits[0].len(), 1);
        assert!(plan.external[0].is_empty());

        let mut capture = Capture::blank(GraphicsApi::Vulkan);
        let semaphore = ObjectId::from_raw(42);
        semaphore_object(&mut capture, semaphore, false);
        capture.frame_ops.push(FrameOp::Acquire(Acquire {
            sequence: 0,
            queue: 0,
            swapchain: ObjectId::NONE,
            image: ObjectId::NONE,
            image_index: 0,
            semaphore: Some(semaphore),
            device_mask: 1,
            frame_index: 0,
        }));
        let consumer = submission(1, 0, vec![signal(semaphore, 0)], Vec::new());
        let operations = [Operation::Submit(&consumer)];
        let plan = crate::schedule::plan(&capture, 0, &operations).unwrap();
        assert_eq!(plan.external[0].len(), 1);
        assert_eq!(plan.external[0][0].1, ExternalSource::Acquired);

        let mut capture = Capture::blank(GraphicsApi::Vulkan);
        let first = ObjectId::from_raw(43);
        let second = ObjectId::from_raw(44);
        semaphore_object(&mut capture, first, false);
        semaphore_object(&mut capture, second, false);
        let a = submission(1, 0, vec![signal(second, 0)], vec![signal(first, 0)]);
        let b = submission(2, 1, vec![signal(first, 0)], vec![signal(second, 0)]);
        let operations = [Operation::Submit(&a), Operation::Submit(&b)];
        let plan = crate::schedule::plan(&capture, 0, &operations).unwrap();
        assert!(plan.waits[0].is_empty());
        assert_eq!(plan.waits[1].len(), 1);
        assert_eq!(plan.external[0].len(), 1);
        assert!(plan.external[1].is_empty());

        let mut capture = Capture::blank(GraphicsApi::Vulkan);
        let first = ObjectId::from_raw(45);
        let second = ObjectId::from_raw(46);
        semaphore_object(&mut capture, first, true);
        semaphore_object(&mut capture, second, true);
        let a = submission(1, 0, vec![signal(first, 1)], vec![signal(second, 1)]);
        let b = submission(2, 1, vec![signal(second, 1)], vec![signal(first, 1)]);
        let operations = [Operation::Submit(&a), Operation::Submit(&b)];
        assert!(matches!(
            crate::schedule::plan(&capture, 0, &operations),
            Err(Error::SubmissionCycle)
        ));
    }

    #[test]
    fn timeline_wait_zero_does_not_create_dependency_or_cycle() {
        let mut capture = Capture::blank(GraphicsApi::Vulkan);
        let semaphore = ObjectId::from_raw(47);
        semaphore_object(&mut capture, semaphore, true);
        let first = submission(1, 0, vec![signal(semaphore, 0)], vec![signal(semaphore, 2)]);
        let second = submission(2, 1, vec![signal(semaphore, 2)], vec![signal(semaphore, 0)]);
        let operations = [Operation::Submit(&first), Operation::Submit(&second)];
        let plan = crate::schedule::plan(&capture, 0, &operations).unwrap();
        assert_eq!(plan.order, vec![0, 1]);
        assert!(plan.waits[0].is_empty());
        assert!(plan.external[0].is_empty());
        assert_eq!(plan.waits[1].len(), 1);
        assert!(plan.external[1].is_empty());
    }

    #[test]
    fn timeline_wait_satisfied_before_frame_does_not_depend_on_later_signal() {
        let mut capture = Capture::blank(GraphicsApi::Vulkan);
        let semaphore = ObjectId::from_raw(48);
        semaphore_object(&mut capture, semaphore, true);
        capture
            .timeline_values
            .insert(0, BTreeMap::from([(semaphore, 3)]));
        let first = submission(1, 0, vec![signal(semaphore, 2)], vec![signal(semaphore, 4)]);
        let second = submission(2, 1, vec![signal(semaphore, 4)], vec![signal(semaphore, 5)]);
        let operations = [Operation::Submit(&first), Operation::Submit(&second)];
        let mut plan = crate::schedule::plan(&capture, 0, &operations).unwrap();
        assert_eq!(plan.order, vec![0, 1]);
        assert_eq!(plan.external[0].len(), 1);
        assert_eq!(plan.external[0][0].1, ExternalSource::Timeline);
        assert_eq!(plan.waits[1].len(), 1);
        let timelines = BTreeMap::from([(semaphore, 3)]);
        let leading = crate::schedule::lead_frame_waits(
            &mut plan,
            &BTreeSet::new(),
            &timelines,
            &BTreeMap::new(),
            |_, _| true,
        );
        assert_eq!(leading.unsatisfied_waits, 0);
        assert_eq!(leading.timeline.get(&semaphore), Some(&3));
        assert_eq!(plan.waits[0].len(), 1);
    }

    #[test]
    fn lead_frame_waits_proves_only_local_known_signals_and_counters() {
        let semaphore = ObjectId::from_raw(51);
        let mut value = make_plan(vec![(
            wait(semaphore),
            ExternalSource::SignaledBeforeFrame,
            4,
        )]);
        let signaled = BTreeSet::from([semaphore]);
        let leading = lead_frame_waits(
            &mut value,
            &signaled,
            &BTreeMap::new(),
            &BTreeMap::new(),
            |_, _| true,
        );
        assert_eq!(value.waits[0].len(), 1);
        assert_eq!(leading.signals[0].len(), 1);
        assert_eq!(leading.unsatisfied_waits, 0);

        let semaphore = ObjectId::from_raw(52);
        let mut value = make_plan(vec![(
            wait(semaphore),
            ExternalSource::SignaledBeforeFrame,
            4,
        )]);
        let leading = lead_frame_waits(
            &mut value,
            &BTreeSet::from([semaphore]),
            &BTreeMap::new(),
            &BTreeMap::new(),
            |_, _| false,
        );
        assert!(value.waits[0].is_empty());
        assert_eq!(leading.unsatisfied_waits, 1);
        assert!(leading.unsatisfied.contains(&semaphore));
        let mut value = make_plan(vec![(
            wait(semaphore),
            ExternalSource::SignaledBeforeFrame,
            4,
        )]);
        let leading = lead_frame_waits(
            &mut value,
            &BTreeSet::new(),
            &BTreeMap::new(),
            &BTreeMap::new(),
            |_, _| true,
        );
        assert_eq!(leading.unsatisfied_waits, 1);

        let semaphore = ObjectId::from_raw(53);
        let mut value = Plan {
            order: vec![0, 1],
            waits: vec![Vec::new(), Vec::new()],
            external: vec![
                vec![(wait(semaphore), ExternalSource::SignaledBeforeFrame, 1)],
                vec![(wait(semaphore), ExternalSource::SignaledBeforeFrame, 2)],
            ],
            timelines: BTreeSet::new(),
        };
        let leading = lead_frame_waits(
            &mut value,
            &BTreeSet::from([semaphore]),
            &BTreeMap::new(),
            &BTreeMap::new(),
            |_, _| true,
        );
        assert_eq!(leading.signals[0].len(), 1);
        assert!(leading.signals[1].is_empty());
        assert_eq!(leading.unsatisfied_waits, 1);

        let semaphore = ObjectId::from_raw(54);
        let mut value = make_plan(vec![
            (signal(semaphore, 5), ExternalSource::Timeline, 1),
            (signal(semaphore, 5), ExternalSource::Timeline, 2),
        ]);
        value.timelines.insert(semaphore);
        let timelines = BTreeMap::from([(semaphore, 5)]);
        let leading = lead_frame_waits(
            &mut value,
            &BTreeSet::new(),
            &timelines,
            &BTreeMap::new(),
            |_, _| true,
        );
        assert_eq!(value.waits[0].len(), 2);
        assert!(value.waits[0].iter().all(|wait| wait.value == 5));
        assert_eq!(leading.timeline.get(&semaphore), Some(&5));
        assert_eq!(leading.unsatisfied_waits, 0);

        let semaphore = ObjectId::from_raw(55);
        let mut value = make_plan(vec![(signal(semaphore, 6), ExternalSource::Timeline, 1)]);
        value.timelines.insert(semaphore);
        let leading = lead_frame_waits(
            &mut value,
            &BTreeSet::new(),
            &BTreeMap::from([(semaphore, 5)]),
            &BTreeMap::new(),
            |_, _| true,
        );
        assert!(value.waits[0].is_empty());
        assert!(leading.timeline.is_empty());
        assert_eq!(leading.unsatisfied_waits, 1);
        assert!(leading.unsatisfied.contains(&semaphore));

        let semaphore = ObjectId::from_raw(56);
        let mut value = make_plan(vec![(
            wait(semaphore),
            ExternalSource::SignaledBeforeFrame,
            1,
        )]);
        let lineage = BTreeMap::from([(
            semaphore,
            vec![lampas_model::vulkan::SemaphoreExternal {
                exported: semaphore,
                imported: None,
                handle_kind: 0,
                handle: 1,
            }],
        )]);
        let leading = lead_frame_waits(
            &mut value,
            &BTreeSet::new(),
            &BTreeMap::new(),
            &lineage,
            |_, _| true,
        );
        assert_eq!(value.waits[0].len(), 1);
        assert_eq!(leading.signals[0].len(), 1);
        assert_eq!(leading.unsatisfied_waits, 0);
    }
}
