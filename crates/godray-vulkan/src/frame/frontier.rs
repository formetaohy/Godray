use crate::frame::access;
use crate::frame::capture::{Capture, FrameOp};
use crate::frame::graph::{DeviceEvent, Event, Frame};
use crate::frame::order::{
    Frontier, FrontierAccess, FrontierEvent, FrontierHistory, FrontierRelease, FrontierSignal,
    space_of,
};
use godray_core::ObjectId;
use godray_model::vulkan::{HostEventKind, Object};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

type ReleaseKey = (ObjectId, u32, u32, u32, Vec<(u64, u64)>);

struct ReleaseHalf {
    resource: ObjectId,
    queue: u32,
    submission: u64,
    spans: Vec<(u64, u64)>,
    source_family: u32,
    destination_family: u32,
}

#[derive(Clone, Default)]
struct FoldCell {
    writer: Option<usize>,
    readers: BTreeMap<u32, usize>,
}

struct FoldResource {
    cells: BTreeMap<u64, (u64, FoldCell)>,
}

pub(crate) struct FrontierState {
    advanced: u32,
    pending: BTreeMap<ObjectId, VecDeque<FrontierSignal>>,
    timeline: BTreeSet<ObjectId>,
    latest_event: BTreeMap<ObjectId, FrontierEvent>,
    latest_release: BTreeMap<ReleaseKey, ReleaseHalf>,
    families: BTreeMap<u32, u32>,
    folds: BTreeMap<ObjectId, FoldResource>,
    accesses: Vec<FrontierAccess>,
    history: FrontierHistory,
    history_signals: BTreeMap<ObjectId, Vec<(u64, u64, Option<u32>)>>,
    history_consumed: BTreeMap<ObjectId, BTreeSet<u64>>,
}

impl FrontierState {
    fn new(capture: &Capture) -> Self {
        Self {
            advanced: 0,
            pending: BTreeMap::new(),
            timeline: capture
                .objects
                .iter()
                .filter_map(|entry| match &entry.object {
                    Object::Semaphore(semaphore) if semaphore.timeline => Some(entry.id),
                    _ => None,
                })
                .collect(),
            latest_event: BTreeMap::new(),
            latest_release: BTreeMap::new(),
            families: capture
                .queues
                .values()
                .map(|info| (info.id, info.family))
                .collect(),
            folds: BTreeMap::new(),
            accesses: Vec::new(),
            history: FrontierHistory::default(),
            history_signals: BTreeMap::new(),
            history_consumed: BTreeMap::new(),
        }
    }

    fn advance(&mut self, capture: &Capture, target: u32) -> Result<(), crate::frame::Error> {
        while self.advanced < target {
            let frame = self.advanced;
            let operations: Vec<&FrameOp> = capture.frame_ops_for(frame).collect();
            if operations.is_empty() {
                self.advanced += 1;
                continue;
            }
            for operation in &operations {
                self.absorb_operation(operation);
            }
            let events = Frame::walk_events(capture, frame)?;
            let boundaries = crate::frame::graph::close_boundaries(&events);
            let mut frame_accesses: Vec<FrontierAccess> = Vec::new();
            for (position, event) in events.iter().enumerate() {
                if let Some(closing) = boundaries.get(&position) {
                    for &closing_index in closing {
                        let mut halves: Vec<ReleaseHalf> = Vec::new();
                        convert_close(
                            capture,
                            &events[closing_index],
                            position * 2 - 1,
                            &mut halves,
                            &mut frame_accesses,
                        );
                        for half in halves {
                            self.absorb_release(half);
                        }
                    }
                }
                let mut halves: Vec<ReleaseHalf> = Vec::new();
                convert_event(
                    capture,
                    event,
                    position * 2,
                    &mut self.latest_event,
                    &mut halves,
                    &mut frame_accesses,
                );
                for half in halves {
                    self.absorb_release(half);
                }
            }
            if let Some(closing) = boundaries.get(&events.len()) {
                for &closing_index in closing {
                    let mut halves: Vec<ReleaseHalf> = Vec::new();
                    convert_close(
                        capture,
                        &events[closing_index],
                        events.len() * 2 - 1,
                        &mut halves,
                        &mut frame_accesses,
                    );
                    for half in halves {
                        self.absorb_release(half);
                    }
                }
            }
            frame_accesses.sort_by_key(|entry| (entry.sequence, entry.index));
            for access in frame_accesses {
                self.insert_access(capture, access);
            }
            self.absorb_history(capture, &operations);
            self.advanced += 1;
        }
        Ok(())
    }

    fn absorb_history(&mut self, capture: &Capture, operations: &[&FrameOp]) {
        let mut frame_submissions: Vec<(u64, u32)> = Vec::new();
        let mut frame_signals: Vec<(u64, ObjectId, u64, Option<u32>)> = Vec::new();
        let mut frame_waits: Vec<(u64, ObjectId, u64)> = Vec::new();
        let mut signaled: Vec<(u64, u32)> = Vec::new();
        for operation in operations {
            match operation {
                FrameOp::Submit(submission) => {
                    frame_submissions.push((submission.sequence, submission.queue));
                    for signal in &submission.signals {
                        frame_signals.push((
                            submission.sequence,
                            signal.semaphore,
                            signal.value,
                            Some(submission.queue),
                        ));
                    }
                    for wait in &submission.waits {
                        frame_waits.push((submission.sequence, wait.semaphore, wait.value));
                    }
                    if !submission.signals.is_empty() || !submission.fence.is_none() {
                        signaled.push((submission.sequence, submission.queue));
                    }
                }
                FrameOp::SparseBind(bind) => {
                    frame_submissions.push((bind.sequence, bind.queue));
                    for signal in &bind.signals {
                        frame_signals.push((
                            bind.sequence,
                            signal.semaphore,
                            signal.value,
                            Some(bind.queue),
                        ));
                    }
                    for wait in &bind.waits {
                        frame_waits.push((bind.sequence, wait.semaphore, wait.value));
                    }
                    if !bind.signals.is_empty() {
                        signaled.push((bind.sequence, bind.queue));
                    }
                }
                FrameOp::Acquire(acquire) => {
                    if let Some(semaphore) = acquire.semaphore {
                        frame_signals.push((acquire.sequence, semaphore, 0, Some(acquire.queue)));
                    }
                }
                FrameOp::Present(present) => {
                    for wait in &present.waits {
                        frame_waits.push((present.sequence, wait.semaphore, wait.value));
                    }
                }
                FrameOp::HostEvent(event) => match &event.kind {
                    HostEventKind::SemaphoreSignal { semaphore, value } => {
                        frame_signals.push((event.sequence, *semaphore, *value, None));
                    }
                    HostEventKind::SemaphoreWait { semaphores } => {
                        for (semaphore, value) in semaphores {
                            frame_waits.push((event.sequence, *semaphore, *value));
                        }
                    }
                    _ => {}
                },
                FrameOp::EventStates(_)
                | FrameOp::HostImage(_)
                | FrameOp::HostWrite(_)
                | FrameOp::QueryPoolReset(_) => {}
            }
        }
        for &(sequence, queue) in &frame_submissions {
            if !self.history.submissions.contains(&(sequence, queue)) {
                self.history.submissions.push((sequence, queue));
            }
        }
        for (sequence, semaphore, value, queue) in frame_signals {
            self.history_signals
                .entry(semaphore)
                .or_default()
                .push((sequence, value, queue));
        }
        frame_waits.sort_unstable();
        let queues: BTreeMap<u64, u32> = self.history.submissions.iter().copied().collect();
        for (consumer, semaphore, value) in frame_waits {
            let Some(candidates) = self.history_signals.get(&semaphore).cloned() else {
                continue;
            };
            let timeline = self.timeline.contains(&semaphore);
            let consumer_queue = queues.get(&consumer).copied();
            if timeline {
                let mut eligible: Vec<(u64, u64, Option<u32>)> = candidates
                    .into_iter()
                    .filter(|(sequence, signal_value, _)| {
                        *sequence < consumer && *signal_value >= value
                    })
                    .collect();
                eligible.sort_unstable_by_key(|(sequence, _, _)| *sequence);
                if eligible.is_empty() {
                    continue;
                }
                let mut producers: Vec<u64> = Vec::new();
                for &(sequence, _, queue) in &eligible {
                    let same_queue = consumer_queue.is_some() && queue == consumer_queue;
                    let host_prior = queue.is_none();
                    if same_queue || host_prior {
                        producers.push(sequence);
                    }
                }
                let min_value = eligible
                    .iter()
                    .map(|(_, signal_value, _)| *signal_value)
                    .min()
                    .expect("eligible signals are not empty");
                let mut satisfiers = eligible
                    .iter()
                    .filter(|(_, signal_value, _)| *signal_value == min_value);
                if let Some(first) = satisfiers.next()
                    && satisfiers.next().is_none()
                {
                    producers.push(first.0);
                }
                for producer in producers {
                    self.history.execution_edges.push((producer, consumer));
                    self.history.memory_edges.push((producer, consumer));
                }
                continue;
            }
            let mut eligible: Vec<(u64, Option<u32>)> = candidates
                .into_iter()
                .filter(|(sequence, _, _)| {
                    *sequence < consumer
                        && !self
                            .history_consumed
                            .get(&semaphore)
                            .is_some_and(|used| used.contains(sequence))
                })
                .map(|(sequence, _, queue)| (sequence, queue))
                .collect();
            eligible.sort_unstable_by_key(|(sequence, _)| *sequence);
            if eligible.is_empty() {
                continue;
            }
            let first = eligible[0];
            let same_queue = consumer_queue.is_some() && first.1 == consumer_queue;
            if eligible.len() == 1 || same_queue {
                self.history_consumed
                    .entry(semaphore)
                    .or_default()
                    .insert(first.0);
                self.history.execution_edges.push((first.0, consumer));
                self.history.memory_edges.push((first.0, consumer));
            }
        }
        for &(sequence, queue) in &signaled {
            for &(candidate, candidate_queue) in &self.history.submissions {
                if candidate_queue == queue && candidate < sequence {
                    self.history.memory_edges.push((candidate, sequence));
                }
            }
        }
        let mut fence_signals: BTreeMap<ObjectId, Vec<u64>> = BTreeMap::new();
        for operation in &capture.frame_ops {
            let FrameOp::Submit(submission) = operation else {
                continue;
            };
            fence_signals
                .entry(submission.fence)
                .or_default()
                .push(submission.sequence);
        }
        for sequences in fence_signals.values_mut() {
            sequences.sort_unstable();
            sequences.dedup();
        }
        let fence_armed = |fence: ObjectId, before: u64| -> Option<u64> {
            let sequences = fence_signals.get(&fence)?;
            let count = sequences.partition_point(|sequence| *sequence < before);
            sequences.get(count.checked_sub(1)?).copied()
        };
        for operation in operations {
            let FrameOp::HostEvent(event) = operation else {
                continue;
            };
            match &event.kind {
                HostEventKind::QueueIdle { queue } => {
                    for &(sequence, submission_queue) in &self.history.submissions {
                        if submission_queue == *queue && sequence < event.sequence {
                            self.history.covered.insert(sequence);
                        }
                    }
                }
                HostEventKind::FenceWait { fences, .. } | HostEventKind::FenceReset { fences } => {
                    for fence in fences {
                        if let Some(armed) = fence_armed(*fence, event.sequence) {
                            self.history.covered.insert(armed);
                            if let Some(queue) = queues.get(&armed).copied() {
                                for &(sequence, submission_queue) in &self.history.submissions {
                                    if submission_queue == queue && sequence <= armed {
                                        self.history.covered.insert(sequence);
                                    }
                                }
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        self.history.execution_edges.sort_unstable();
        self.history.execution_edges.dedup();
        self.history.memory_edges.sort_unstable();
        self.history.memory_edges.dedup();
    }

    fn absorb_operation(&mut self, operation: &FrameOp) {
        match operation {
            FrameOp::Submit(submission) => {
                for wait in &submission.waits {
                    consume(&mut self.pending, wait.semaphore, &self.timeline);
                }
                for signal in &submission.signals {
                    self.pending
                        .entry(signal.semaphore)
                        .or_default()
                        .push_back(FrontierSignal {
                            semaphore: signal.semaphore,
                            sequence: submission.sequence,
                            value: signal.value,
                            queue: Some(submission.queue),
                        });
                }
            }
            FrameOp::Acquire(acquire) => {
                if let Some(semaphore) = acquire.semaphore {
                    self.pending
                        .entry(semaphore)
                        .or_default()
                        .push_back(FrontierSignal {
                            semaphore,
                            sequence: acquire.sequence,
                            value: 0,
                            queue: Some(acquire.queue),
                        });
                }
            }
            FrameOp::Present(present) => {
                for wait in &present.waits {
                    consume(&mut self.pending, wait.semaphore, &self.timeline);
                }
            }
            FrameOp::HostEvent(event) => match &event.kind {
                HostEventKind::SemaphoreSignal { semaphore, value } => {
                    self.pending
                        .entry(*semaphore)
                        .or_default()
                        .push_back(FrontierSignal {
                            semaphore: *semaphore,
                            sequence: event.sequence,
                            value: *value,
                            queue: None,
                        });
                }
                HostEventKind::SemaphoreWait { semaphores } => {
                    for (semaphore, _) in semaphores {
                        consume(&mut self.pending, *semaphore, &self.timeline);
                    }
                }
                _ => {}
            },
            FrameOp::SparseBind(bind) => {
                for wait in &bind.waits {
                    consume(&mut self.pending, wait.semaphore, &self.timeline);
                }
                for signal in &bind.signals {
                    self.pending
                        .entry(signal.semaphore)
                        .or_default()
                        .push_back(FrontierSignal {
                            semaphore: signal.semaphore,
                            sequence: bind.sequence,
                            value: signal.value,
                            queue: Some(bind.queue),
                        });
                }
            }
            FrameOp::HostWrite(_)
            | FrameOp::EventStates(_)
            | FrameOp::HostImage(_)
            | FrameOp::QueryPoolReset(_) => {}
        }
    }

    fn absorb_release(&mut self, half: ReleaseHalf) {
        if self.families.get(&half.queue).copied() != Some(half.source_family) {
            return;
        }
        let key = (
            half.resource,
            half.source_family,
            half.destination_family,
            half.queue,
            half.spans.clone(),
        );
        match self.latest_release.get(&key) {
            Some(existing) if existing.submission > half.submission => {}
            _ => {
                self.latest_release.insert(key, half);
            }
        }
    }

    fn insert_access(&mut self, capture: &Capture, access: FrontierAccess) {
        let position = self.accesses.len();
        let resource = access.resource;
        let length = space_of(capture, resource).len();
        let fold = self.folds.entry(resource).or_insert_with(|| {
            let mut cells: BTreeMap<u64, (u64, FoldCell)> = BTreeMap::new();
            cells.insert(0, (length, FoldCell::default()));
            FoldResource { cells }
        });
        let cells = &mut fold.cells;
        for &(start, end) in &access.spans {
            if start >= end || start >= length {
                continue;
            }
            let end = end.min(length);
            for boundary in [start, end] {
                if cells.contains_key(&boundary) {
                    continue;
                }
                let Some((key, (stop, owner))) = cells
                    .range(..boundary)
                    .next_back()
                    .map(|(key, value)| (*key, value.clone()))
                else {
                    continue;
                };
                if boundary >= stop {
                    continue;
                }
                cells.insert(key, (boundary, owner.clone()));
                cells.insert(boundary, (stop, owner));
            }
            for (_, cell) in cells.range_mut(start..end) {
                if access.write {
                    cell.1.writer = Some(position);
                    cell.1.readers.clear();
                } else {
                    cell.1.readers.insert(access.queue, position);
                }
            }
        }
        let mut stored = access;
        stored.spans = Vec::new();
        self.accesses.push(stored);
    }

    fn snapshot(&self, capture: &Capture, frame: u32) -> Frontier {
        let mut frontier = Frontier::default();
        let mut waits: BTreeMap<ObjectId, Vec<u64>> = BTreeMap::new();
        for operation in capture.ops_of_frame(frame) {
            match operation {
                FrameOp::Submit(submission) => {
                    for wait in &submission.waits {
                        waits.entry(wait.semaphore).or_default().push(wait.value);
                    }
                }
                FrameOp::SparseBind(bind) => {
                    for wait in &bind.waits {
                        waits.entry(wait.semaphore).or_default().push(wait.value);
                    }
                }
                FrameOp::Present(present) => {
                    for wait in &present.waits {
                        waits.entry(wait.semaphore).or_default().push(wait.value);
                    }
                }
                FrameOp::HostEvent(event) => {
                    if let HostEventKind::SemaphoreWait { semaphores } = &event.kind {
                        for (semaphore, value) in semaphores {
                            waits.entry(*semaphore).or_default().push(*value);
                        }
                    }
                }
                FrameOp::Acquire(_)
                | FrameOp::EventStates(_)
                | FrameOp::HostImage(_)
                | FrameOp::HostWrite(_)
                | FrameOp::QueryPoolReset(_) => {}
            }
        }
        let mut signals: Vec<FrontierSignal> = Vec::new();
        for (semaphore, queue) in &self.pending {
            if self.timeline.contains(semaphore) {
                let Some(thresholds) = waits.get(semaphore) else {
                    continue;
                };
                let distinct: BTreeSet<u64> = thresholds.iter().copied().collect();
                let mut kept: Vec<usize> = Vec::new();
                for threshold in distinct {
                    let min_value = queue
                        .iter()
                        .filter(|signal| signal.value >= threshold)
                        .map(|signal| signal.value)
                        .min();
                    let Some(min_value) = min_value else {
                        continue;
                    };
                    kept.extend(
                        queue
                            .iter()
                            .enumerate()
                            .filter(|(_, signal)| signal.value == min_value)
                            .map(|(position, _)| position),
                    );
                }
                kept.sort_unstable();
                kept.dedup();
                signals.extend(kept.into_iter().map(|position| queue[position].clone()));
            } else if waits.contains_key(semaphore) {
                signals.extend(queue.iter().cloned());
            }
        }
        signals.sort_by_key(|signal| signal.sequence);
        frontier.signals = signals;
        frontier.events = self.latest_event.values().cloned().collect();
        frontier.history = self.history.clone();
        frontier.releases = self
            .latest_release
            .values()
            .map(|half| FrontierRelease {
                resource: half.resource,
                queue: half.queue,
                submission: half.submission,
                spans: half.spans.clone(),
                source_family: half.source_family,
                destination_family: half.destination_family,
            })
            .collect();
        let mut spans: BTreeMap<usize, Vec<(u64, u64)>> = BTreeMap::new();
        for fold in self.folds.values() {
            for (&start, &(stop, ref cell)) in &fold.cells {
                if let Some(position) = cell.writer {
                    push_span(&mut spans, position, start, stop);
                }
                for &position in cell.readers.values() {
                    push_span(&mut spans, position, start, stop);
                }
            }
        }
        let mut accesses: Vec<FrontierAccess> = spans
            .into_iter()
            .map(|(position, spans)| {
                let mut entry = self.accesses[position].clone();
                entry.spans = spans;
                entry
            })
            .collect();
        accesses.sort_by_key(|entry| (entry.sequence, entry.index));
        frontier.accesses = accesses;
        frontier
    }
}

fn push_span(spans: &mut BTreeMap<usize, Vec<(u64, u64)>>, position: usize, start: u64, stop: u64) {
    let covered = spans.entry(position).or_default();
    match covered.last_mut() {
        Some(last) if last.1 == start => last.1 = stop,
        _ => covered.push((start, stop)),
    }
}

pub(crate) fn collect(capture: &Capture, frame: u32) -> Result<Frontier, crate::frame::Error> {
    if frame == 0 {
        return Ok(Frontier::default());
    }
    let stamp = (
        capture.frame_ops.len(),
        capture.objects.len(),
        capture.recordings.len(),
        capture.queues.len(),
    );
    let mut cache = capture.frontier_cache_lock();
    let reset = match cache.as_ref() {
        Some((cached, state)) => *cached != stamp || frame < state.advanced,
        None => true,
    };
    if reset {
        *cache = Some((stamp, FrontierState::new(capture)));
    }
    let (_, state) = cache.as_mut().expect("frontier cache was just populated");
    state.advance(capture, frame)?;
    Ok(state.snapshot(capture, frame))
}

fn convert_close(
    capture: &Capture,
    event: &Event,
    position: usize,
    halves: &mut Vec<ReleaseHalf>,
    accesses: &mut Vec<FrontierAccess>,
) {
    for edge in &event.close_edges {
        if edge.resource.is_none() {
            continue;
        }
        let mut spans = space_of(capture, edge.resource).intervals(edge.span);
        spans.sort_unstable();
        spans.dedup();
        if spans.is_empty() {
            continue;
        }
        accesses.push(FrontierAccess {
            resource: edge.resource,
            queue: event.queue,
            sequence: event.submission,
            index: position as i64,
            spans,
            stage: access::expand_stage_mask(edge.detail.stage),
            reads: access::expand_access_mask(edge.detail.reads),
            writes: access::expand_access_mask(edge.detail.writes),
            write: edge.access.writes(),
        });
    }
    for point in &event.close_syncs {
        let Some(transfer) = point.ownership else {
            continue;
        };
        if point.resource.is_none() {
            continue;
        }
        let mut spans = space_of(capture, point.resource).intervals(point.span);
        spans.sort_unstable();
        spans.dedup();
        if spans.is_empty() {
            continue;
        }
        halves.push(ReleaseHalf {
            resource: point.resource,
            queue: event.queue,
            submission: event.submission,
            spans,
            source_family: transfer.source_family,
            destination_family: transfer.destination_family,
        });
    }
}

fn convert_event(
    capture: &Capture,
    event: &Event,
    position: usize,
    latest_event: &mut BTreeMap<ObjectId, FrontierEvent>,
    halves: &mut Vec<ReleaseHalf>,
    accesses: &mut Vec<FrontierAccess>,
) {
    let presentation = matches!(
        event.kind,
        crate::frame::graph::EventKind::Acquire | crate::frame::graph::EventKind::Present
    );
    for edge in &event.edges {
        if presentation || edge.resource.is_none() {
            continue;
        }
        let mut spans = space_of(capture, edge.resource).intervals(edge.span);
        spans.sort_unstable();
        spans.dedup();
        if spans.is_empty() {
            continue;
        }
        accesses.push(FrontierAccess {
            resource: edge.resource,
            queue: event.queue,
            sequence: event.submission,
            index: position as i64,
            spans,
            stage: access::expand_stage_mask(edge.detail.stage),
            reads: access::expand_access_mask(edge.detail.reads),
            writes: access::expand_access_mask(edge.detail.writes),
            write: edge.access.writes(),
        });
    }
    for point in &event.syncs {
        let Some(transfer) = point.ownership else {
            continue;
        };
        if point.resource.is_none() {
            continue;
        }
        let mut spans = space_of(capture, point.resource).intervals(point.span);
        spans.sort_unstable();
        spans.dedup();
        if spans.is_empty() {
            continue;
        }
        halves.push(ReleaseHalf {
            resource: point.resource,
            queue: event.queue,
            submission: event.submission,
            spans,
            source_family: transfer.source_family,
            destination_family: transfer.destination_family,
        });
    }
    if let Some(device_event) = &event.device_event {
        match device_event {
            DeviceEvent::Set {
                event: target,
                stage,
            } => {
                latest_event.insert(
                    *target,
                    FrontierEvent::DeviceSet {
                        event: *target,
                        queue: event.queue,
                        submission: event.submission,
                        stage: *stage,
                    },
                );
            }
            DeviceEvent::Reset { event: target, .. } => {
                latest_event.insert(
                    *target,
                    FrontierEvent::DeviceReset {
                        event: *target,
                        queue: event.queue,
                        submission: event.submission,
                    },
                );
            }
            DeviceEvent::HostSet { event: target } => {
                latest_event.insert(
                    *target,
                    FrontierEvent::HostSet {
                        event: *target,
                        submission: event.submission,
                    },
                );
            }
            DeviceEvent::HostReset { event: target } => {
                latest_event.insert(
                    *target,
                    FrontierEvent::HostReset {
                        event: *target,
                        submission: event.submission,
                    },
                );
            }
            DeviceEvent::Wait { .. } | DeviceEvent::HostWait { .. } => {}
        }
    }
}

fn consume(
    pending: &mut BTreeMap<ObjectId, VecDeque<FrontierSignal>>,
    semaphore: ObjectId,
    timeline: &BTreeSet<ObjectId>,
) {
    if timeline.contains(&semaphore) {
        return;
    }
    let Some(queue) = pending.get_mut(&semaphore) else {
        return;
    };
    queue.pop_front();
    if queue.is_empty() {
        pending.remove(&semaphore);
    }
}
