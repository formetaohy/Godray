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
            let producer = producers.get(&wait.semaphore).and_then(|candidates| {
                if timeline.contains(&wait.semaphore) {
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
                        .clone()
                        .filter(|candidate| candidate.operation < index)
                        .min_by_key(|candidate| candidate.operation)
                        .or_else(|| {
                            available
                                .filter(|candidate| candidate.operation > index)
                                .min_by_key(|candidate| candidate.operation)
                        })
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
    })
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
    use lampas_core::GraphicsApi;
    use lampas_model::vulkan::{Object, Semaphore, SubmissionKind};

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
            command_buffers: Vec::new(),
            waits,
            signals,
            fence: ObjectId::NONE,
        }
    }

    #[test]
    fn cross_queue_wait_orders_the_earlier_sequence() {
        let mut capture = Capture::blank(GraphicsApi::Vulkan);
        let semaphore = ObjectId::from_raw(31);
        semaphore_object(&mut capture, semaphore, false);
        let consumer = submission(1, 1, vec![signal(semaphore, 0)], Vec::new());
        let producer = submission(2, 0, Vec::new(), vec![signal(semaphore, 0)]);
        let operations = [Operation::Submit(&consumer), Operation::Submit(&producer)];
        let plan = plan(&capture, 0, &operations).unwrap();
        assert_eq!(plan.order, vec![1, 0]);
        assert_eq!(plan.waits[0].len(), 1);
    }

    #[test]
    fn binary_semaphore_is_consumed_once_and_the_rest_is_external() {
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
        let plan = plan(&capture, 0, &operations).unwrap();
        assert_eq!(plan.waits[1].len(), 1);
        assert!(plan.waits[2].is_empty());
        assert_eq!(plan.external[2].len(), 1);
        assert_eq!(plan.external[2][0].1, ExternalSource::SignaledBeforeFrame);
    }
}

#[cfg(test)]
mod extended_tests {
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
            command_buffers: Vec::new(),
            waits,
            signals,
            fence: ObjectId::NONE,
        }
    }

    #[test]
    fn timeline_wait_accepts_a_later_producer() {
        let mut capture = Capture::blank(GraphicsApi::Vulkan);
        let semaphore = ObjectId::from_raw(41);
        semaphore_object(&mut capture, semaphore, true);
        let consumer = submission(1, 0, vec![signal(semaphore, 3)], Vec::new());
        let producer = submission(2, 1, Vec::new(), vec![signal(semaphore, 5)]);
        let operations = [Operation::Submit(&consumer), Operation::Submit(&producer)];
        let plan = plan(&capture, 0, &operations).unwrap();
        assert_eq!(plan.order, vec![1, 0]);
        assert_eq!(plan.waits[0].len(), 1);
        assert!(plan.external[0].is_empty());
    }

    #[test]
    fn acquired_semaphore_wait_is_classified_as_acquired() {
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
            device_group: false,
            frame_index: 0,
        }));
        let consumer = submission(1, 0, vec![signal(semaphore, 0)], Vec::new());
        let operations = [Operation::Submit(&consumer)];
        let plan = plan(&capture, 0, &operations).unwrap();
        assert_eq!(plan.external[0].len(), 1);
        assert_eq!(plan.external[0][0].1, ExternalSource::Acquired);
    }

    #[test]
    fn mutual_waits_form_a_submission_cycle() {
        let mut capture = Capture::blank(GraphicsApi::Vulkan);
        let first = ObjectId::from_raw(43);
        let second = ObjectId::from_raw(44);
        semaphore_object(&mut capture, first, false);
        semaphore_object(&mut capture, second, false);
        let a = submission(1, 0, vec![signal(second, 0)], vec![signal(first, 0)]);
        let b = submission(2, 1, vec![signal(first, 0)], vec![signal(second, 0)]);
        let operations = [Operation::Submit(&a), Operation::Submit(&b)];
        assert!(matches!(
            plan(&capture, 0, &operations),
            Err(Error::SubmissionCycle)
        ));
    }
}
