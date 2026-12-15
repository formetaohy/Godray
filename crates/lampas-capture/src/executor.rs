use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::Duration;

use lampas_core::ObjectId;
use lampas_format::ContentStream;
use lampas_model::vulkan::ContentStage;

pub use crate::readback::Resolved;
use crate::readback::{Pending, PreparedRead, SlotId};

pub struct Flight {
    pub device_resources: BTreeSet<ObjectId>,
    pub memories: BTreeSet<ObjectId>,
}

pub struct ReadControl {
    pub queue: usize,
    signaled: AtomicBool,
    state: Mutex<()>,
    ready: Condvar,
}

impl ReadControl {
    pub fn new(queue: usize) -> Self {
        Self {
            queue,
            signaled: AtomicBool::new(false),
            state: Mutex::new(()),
            ready: Condvar::new(),
        }
    }

    pub fn is_signaled(&self) -> bool {
        self.signaled.load(Ordering::Acquire)
    }

    pub fn signal(&self) {
        self.signaled.store(true, Ordering::Release);
        let _guard = lock(&self.state);
        self.ready.notify_all();
    }

    pub fn wait_signaled(&self) {
        if self.is_signaled() {
            return;
        }
        let mut guard = lock(&self.state);
        while !self.is_signaled() {
            let (next, _) = self
                .ready
                .wait_timeout(guard, Duration::from_millis(50))
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            guard = next;
        }
    }
}

struct InFlight {
    flight: Flight,
    reads: Vec<Arc<ReadControl>>,
}

struct TaskQueue<T> {
    tasks: Mutex<VecDeque<T>>,
    ready: Condvar,
    closed: AtomicBool,
}

impl<T> Default for TaskQueue<T> {
    fn default() -> Self {
        Self {
            tasks: Mutex::new(VecDeque::new()),
            ready: Condvar::new(),
            closed: AtomicBool::new(false),
        }
    }
}

impl<T> TaskQueue<T> {
    fn push(&self, task: T) {
        lock(&self.tasks).push_back(task);
        self.ready.notify_one();
    }

    fn pop(&self) -> Option<T> {
        let mut guard = lock(&self.tasks);
        loop {
            if let Some(task) = guard.pop_front() {
                return Some(task);
            }
            if self.closed.load(Ordering::Acquire) {
                return None;
            }
            let (next, _) = self
                .ready
                .wait_timeout(guard, Duration::from_millis(50))
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            guard = next;
        }
    }

    fn try_pop(&self) -> Option<T> {
        lock(&self.tasks).pop_front()
    }

    fn close(&self) {
        self.closed.store(true, Ordering::Release);
        self.ready.notify_all();
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn worker_count() -> usize {
    let cores = std::thread::available_parallelism()
        .map(std::num::NonZero::get)
        .unwrap_or(2);
    (cores / 2).clamp(2, 16)
}

pub struct EncodeTask {
    sequence: u64,
    index: usize,
    prepared: Option<Arc<PreparedRead>>,
}

enum PrepareTask {
    Read {
        sequence: u64,
        read: crate::readback::DeviceRead,
    },
}

pub(crate) struct JobState {
    stage: ContentStage,
    frame_index: u32,
    content: Option<ContentStream>,
    warnings: Mutex<Vec<String>>,
    slots: Mutex<Vec<SlotId>>,
    poisoned: Mutex<Vec<SlotId>>,
    items: Mutex<Vec<Option<crate::readback::Item>>>,
    remaining: AtomicUsize,
    reads: AtomicUsize,
    assembled: AtomicBool,
    bytes: AtomicU64,
}

impl JobState {
    fn warn(&self, message: String) {
        lock(&self.warnings).push(message);
    }

    fn finish_item(&self, sequence: u64, lanes: &Lanes) {
        if self
            .remaining
            .try_update(Ordering::AcqRel, Ordering::Acquire, |value| {
                value.checked_sub(1)
            })
            .is_err()
        {
            return;
        }
        self.finish(sequence, lanes);
    }

    fn finish_read(&self, sequence: u64, lanes: &Lanes) {
        if self
            .reads
            .try_update(Ordering::AcqRel, Ordering::Acquire, |value| {
                value.checked_sub(1)
            })
            .is_err()
        {
            return;
        }
        self.finish(sequence, lanes);
    }

    fn finish(&self, sequence: u64, lanes: &Lanes) {
        if self.remaining.load(Ordering::Acquire) != 0 || self.reads.load(Ordering::Acquire) != 0 {
            return;
        }
        if self.assembled.swap(true, Ordering::AcqRel) {
            return;
        }
        if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            self.assemble(sequence, lanes)
        }))
        .is_err()
        {
            crate::state::capture_fault(format!(
                "content snapshot {sequence} assembly panicked and its content was dropped"
            ));
            lanes.jobs.remove(sequence);
            lanes.shared.deposit(self.failure_resolved(sequence));
            complete_sequence(lanes, sequence);
        }
    }

    fn failure_resolved(&self, sequence: u64) -> Resolved {
        Resolved {
            sequence,
            warnings: std::mem::take(&mut *lock(&self.warnings)),
            slots: std::mem::take(&mut *lock(&self.slots)),
            poisoned: std::mem::take(&mut *lock(&self.poisoned)),
            bytes: 0,
        }
    }

    fn assemble(&self, sequence: u64, lanes: &Lanes) {
        lanes.jobs.remove(sequence);
        let resolved = Resolved {
            sequence,
            warnings: std::mem::take(&mut *lock(&self.warnings)),
            slots: std::mem::take(&mut *lock(&self.slots)),
            poisoned: std::mem::take(&mut *lock(&self.poisoned)),
            bytes: self.bytes.load(Ordering::Acquire),
        };
        lanes.shared.deposit(resolved);
        complete_sequence(lanes, sequence);
    }
}

enum Progress {
    Tracking(InFlight),
    Finished(Box<Resolved>),
}

pub struct Shared {
    progress: Mutex<BTreeMap<u64, Progress>>,
    ready: Condvar,
}

impl Shared {
    fn deposit(&self, resolved: Resolved) {
        lock(&self.progress).insert(resolved.sequence, Progress::Finished(Box::new(resolved)));
        self.ready.notify_all();
    }

    pub fn blocking_reads(&self, queue: usize) -> Vec<Arc<ReadControl>> {
        lock(&self.progress)
            .values()
            .filter_map(|progress| match progress {
                Progress::Tracking(in_flight) => Some(in_flight),
                Progress::Finished(_) => None,
            })
            .flat_map(|in_flight| in_flight.reads.iter().cloned())
            .filter(|control| control.queue != queue)
            .filter(|control| !control.is_signaled())
            .collect()
    }

    pub fn referencing(&self, hazard: impl Fn(&Flight) -> bool) -> Vec<Arc<ReadControl>> {
        lock(&self.progress)
            .values()
            .filter_map(|progress| match progress {
                Progress::Tracking(in_flight) => Some(in_flight),
                Progress::Finished(_) => None,
            })
            .filter(|in_flight| hazard(&in_flight.flight))
            .flat_map(|in_flight| in_flight.reads.iter().cloned())
            .filter(|control| !control.is_signaled())
            .collect()
    }
}

fn prepare(task: PrepareTask, lanes: &Lanes) {
    let PrepareTask::Read { sequence, read } = task;
    let control = Arc::clone(&read.control);
    let indices = read.items.clone();
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let mut warnings = Vec::new();
        let result = read.prepare(&mut warnings);
        (result, warnings)
    }));
    control.signal();
    let Some(job) = lanes.jobs.get(&sequence) else {
        return;
    };
    match outcome {
        Err(_) => {
            job.warn(format!(
                "content snapshot {sequence} readback preparation panicked"
            ));
            countdown(&job, sequence, lanes, indices);
        }
        Ok((Ok(prepared), warnings)) => {
            for warning in warnings {
                job.warn(warning);
            }
            let prepared = Arc::new(prepared);
            for index in indices {
                schedule_encode(
                    lanes,
                    EncodeTask {
                        sequence,
                        index,
                        prepared: Some(Arc::clone(&prepared)),
                    },
                );
            }
        }
        Ok((Err(failure), warnings)) => {
            for warning in warnings {
                job.warn(warning);
            }
            job.warn(failure.message);
            if failure.abandoned {
                job.warn(format!(
                    "content snapshot on vk device 0x{:x} was abandoned, so its staging memory stays allocated instead of racing the driver",
                    failure.slot.device
                ));
                lock(&job.poisoned).push(failure.slot);
            }
            countdown(&job, sequence, lanes, failure.items);
        }
    }
    job.finish_read(sequence, lanes);
}

fn countdown(job: &JobState, sequence: u64, lanes: &Lanes, indices: Vec<usize>) {
    {
        let mut items = lock(&job.items);
        for index in &indices {
            if let Some(Some(item)) = items.get_mut(*index) {
                item.strip_device_pieces();
            }
        }
    }
    for index in indices {
        schedule_encode(
            lanes,
            EncodeTask {
                sequence,
                index,
                prepared: None,
            },
        );
    }
}

fn encode(task: EncodeTask, lanes: &Lanes) {
    let EncodeTask {
        sequence,
        index,
        prepared,
    } = task;
    let Some(job) = lanes.jobs.get(&sequence) else {
        return;
    };
    let taken = {
        let mut items = lock(&job.items);
        items.get_mut(index).and_then(Option::take)
    };
    let Some(mut content_item) = taken else {
        job.finish_item(sequence, lanes);
        return;
    };
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        content_item.encode(
            prepared.as_ref(),
            job.content.as_ref(),
            job.stage,
            job.frame_index,
        )
    }));
    match outcome {
        Ok(Ok(bytes)) => {
            job.bytes.fetch_add(bytes, Ordering::AcqRel);
            content_item.commit_claims();
        }
        Ok(Err(error)) => {
            crate::state::capture_fault(format!(
                "content item {index} of snapshot {sequence} could not be stored: {error}, so the captured content would be incomplete"
            ));
        }
        Err(_) => {
            crate::state::capture_fault(format!(
                "content item {index} of snapshot {sequence} could not be encoded because the compression worker panicked"
            ));
        }
    }
    job.finish_item(sequence, lanes);
}

#[derive(Default)]
struct EncodeGate {
    next: u64,
    completed: BTreeSet<u64>,
    pending: BTreeMap<u64, VecDeque<EncodeTask>>,
}

pub(crate) struct Lanes {
    shared: Arc<Shared>,
    prepare: Arc<TaskQueue<PrepareTask>>,
    encode: Arc<TaskQueue<EncodeTask>>,
    gate: Mutex<EncodeGate>,
    jobs: Jobs,
}

fn schedule_encode(lanes: &Lanes, task: EncodeTask) {
    let sequence = task.sequence;
    let mut gate = lock(&lanes.gate);
    if sequence == gate.next {
        drop(gate);
        lanes.encode.push(task);
    } else if sequence > gate.next {
        gate.pending.entry(sequence).or_default().push_back(task);
    } else {
        drop(gate);
        panic!("lampas content snapshot {sequence} scheduled encoding after its turn");
    }
}

fn complete_sequence(lanes: &Lanes, sequence: u64) {
    let mut released = Vec::new();
    {
        let mut gate = lock(&lanes.gate);
        gate.completed.insert(sequence);
        loop {
            let current = gate.next;
            if !gate.completed.remove(&current) {
                break;
            }
            gate.next = current.saturating_add(1);
            let next = gate.next;
            if let Some(tasks) = gate.pending.remove(&next) {
                released.extend(tasks);
            }
        }
    }
    for task in released {
        lanes.encode.push(task);
    }
}

pub(crate) struct Jobs {
    map: Mutex<BTreeMap<u64, Arc<JobState>>>,
}

impl Jobs {
    fn get(&self, sequence: &u64) -> Option<Arc<JobState>> {
        lock(&self.map).get(sequence).cloned()
    }

    fn insert(&self, sequence: u64, job: Arc<JobState>) {
        lock(&self.map).insert(sequence, job);
    }

    fn remove(&self, sequence: u64) {
        lock(&self.map).remove(&sequence);
    }
}

fn prepare_once(task: PrepareTask, lanes: &Lanes) {
    let PrepareTask::Read { sequence, read } = &task;
    let (sequence, indices) = (*sequence, read.items.clone());
    if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| prepare(task, lanes))).is_err()
        && let Some(job) = lanes.jobs.get(&sequence)
    {
        job.warn(format!(
            "content snapshot {sequence} preparation panicked and the worker survived it"
        ));
        countdown(&job, sequence, lanes, indices);
        job.finish_read(sequence, lanes);
    }
}

fn serve_prepare(lanes: Arc<Lanes>) {
    while let Some(task) = lanes.prepare.pop() {
        prepare_once(task, &lanes);
    }
}

fn encode_once(task: EncodeTask, lanes: &Lanes) {
    let sequence = task.sequence;
    if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| encode(task, lanes))).is_err()
        && let Some(job) = lanes.jobs.get(&sequence)
    {
        job.warn(format!(
            "content snapshot {sequence} encoding panicked and the worker survived it"
        ));
        job.finish_item(sequence, lanes);
    }
}

fn serve_encode(lanes: Arc<Lanes>) {
    while let Some(task) = lanes.encode.pop() {
        encode_once(task, &lanes);
    }
}

pub struct Executor {
    lanes: Arc<Lanes>,
    prepare_workers: Vec<JoinHandle<()>>,
    encode_workers: Vec<JoinHandle<()>>,
    sequence: u64,
}

impl Executor {
    pub fn new() -> Self {
        let lanes = Arc::new(Lanes {
            shared: Arc::new(Shared {
                progress: Mutex::new(BTreeMap::new()),
                ready: Condvar::new(),
            }),
            prepare: Arc::new(TaskQueue::default()),
            encode: Arc::new(TaskQueue::default()),
            gate: Mutex::new(EncodeGate::default()),
            jobs: Jobs {
                map: Mutex::new(BTreeMap::new()),
            },
        });
        let count = worker_count();
        let mut prepare_workers = Vec::new();
        for index in 0..count {
            let lanes = Arc::clone(&lanes);
            if let Ok(worker) = std::thread::Builder::new()
                .name(format!("lampas-readback-prepare-{index}"))
                .spawn(move || serve_prepare(lanes))
            {
                prepare_workers.push(worker);
            }
        }
        let mut encode_workers = Vec::new();
        for index in 0..count {
            let lanes = Arc::clone(&lanes);
            if let Ok(worker) = std::thread::Builder::new()
                .name(format!("lampas-readback-encode-{index}"))
                .spawn(move || serve_encode(lanes))
            {
                encode_workers.push(worker);
            }
        }
        if prepare_workers.is_empty() || encode_workers.is_empty() {
            crate::state::warning_now(
                "a lampas readback worker could not start, so the missing readback lanes run synchronously on the submitting thread instead"
                    .to_owned(),
            );
        }
        Self {
            lanes,
            prepare_workers,
            encode_workers,
            sequence: 0,
        }
    }

    pub fn detach(&mut self) {
        self.lanes.prepare.close();
        self.lanes.encode.close();
        self.prepare_workers.clear();
        self.encode_workers.clear();
    }

    pub fn shutdown(&mut self) {
        self.lanes.prepare.close();
        self.lanes.encode.close();
        for worker in std::mem::take(&mut self.prepare_workers) {
            let _ = worker.join();
        }
        for worker in std::mem::take(&mut self.encode_workers) {
            let _ = worker.join();
        }
    }

    pub fn submit(&mut self, mut pending: Pending) -> u64 {
        let sequence = pending.sequence;
        assert_eq!(
            sequence, self.sequence,
            "lampas content snapshots enter the executor in sequence order"
        );
        self.sequence = self.sequence.saturating_add(1);
        let total = pending.item_count();
        let reads = std::mem::take(&mut pending.reads);
        let read_count = reads.len();
        let hosts = std::mem::take(&mut pending.hosts);
        let mut controls = Vec::new();
        for read in &reads {
            controls.push(Arc::clone(&read.control));
        }
        lock(&self.lanes.shared.progress).insert(
            sequence,
            Progress::Tracking(InFlight {
                flight: Flight {
                    device_resources: std::mem::take(&mut pending.device_resources),
                    memories: std::mem::take(&mut pending.memories),
                },
                reads: controls,
            }),
        );
        let job = Arc::new(JobState {
            stage: pending.stage,
            frame_index: pending.frame_index,
            content: pending.content.clone(),
            warnings: Mutex::new(std::mem::take(&mut pending.warnings)),
            slots: Mutex::new(reads.iter().map(|read| read.slot).collect()),
            poisoned: Mutex::new(Vec::new()),
            items: Mutex::new(std::mem::take(&mut pending.items)),
            remaining: AtomicUsize::new(total),
            reads: AtomicUsize::new(read_count),
            assembled: AtomicBool::new(false),
            bytes: AtomicU64::new(0),
        });
        self.lanes.jobs.insert(sequence, Arc::clone(&job));
        for read in reads {
            self.lanes
                .prepare
                .push(PrepareTask::Read { sequence, read });
        }
        for index in hosts {
            schedule_encode(
                &self.lanes,
                EncodeTask {
                    sequence,
                    index,
                    prepared: None,
                },
            );
        }
        if total == 0 && read_count == 0 {
            job.finish(sequence, &self.lanes);
        } else if self.prepare_workers.is_empty() || self.encode_workers.is_empty() {
            self.drain_inline(sequence);
        }
        sequence
    }

    fn finished(&self, sequence: u64) -> bool {
        matches!(
            lock(&self.lanes.shared.progress).get(&sequence),
            Some(Progress::Finished(_))
        )
    }

    fn drain_inline(&self, sequence: u64) {
        loop {
            if self.finished(sequence) {
                return;
            }
            let mut progressed = false;
            if self.prepare_workers.is_empty() {
                while let Some(task) = self.lanes.prepare.try_pop() {
                    prepare_once(task, &self.lanes);
                    progressed = true;
                }
            }
            if self.encode_workers.is_empty() {
                while let Some(task) = self.lanes.encode.try_pop() {
                    encode_once(task, &self.lanes);
                    progressed = true;
                }
            }
            if self.finished(sequence) {
                return;
            }
            if !progressed {
                std::thread::yield_now();
            }
        }
    }

    pub fn shared(&self) -> Arc<Shared> {
        Arc::clone(&self.lanes.shared)
    }

    pub fn take(&self, sequence: u64) -> Option<Resolved> {
        let mut progress = lock(&self.lanes.shared.progress);
        if !matches!(progress.get(&sequence), Some(Progress::Finished(_))) {
            return None;
        }
        match progress.remove(&sequence) {
            Some(Progress::Finished(resolved)) => Some(*resolved),
            _ => None,
        }
    }

    pub fn wait(&self, sequence: u64) -> Option<Resolved> {
        let mut progress = lock(&self.lanes.shared.progress);
        loop {
            match progress.get(&sequence) {
                Some(Progress::Finished(_)) => {
                    if let Some(Progress::Finished(resolved)) = progress.remove(&sequence) {
                        return Some(*resolved);
                    }
                }
                Some(Progress::Tracking(_)) => {
                    let (guard, _) = self
                        .lanes
                        .shared
                        .ready
                        .wait_timeout(progress, Duration::from_millis(50))
                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                    progress = guard;
                }
                None => {
                    return None;
                }
            }
        }
    }

    pub fn next_sequence(&self) -> u64 {
        self.sequence
    }
}

impl Drop for Executor {
    fn drop(&mut self) {
        self.shutdown();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lanes() -> Arc<Lanes> {
        Arc::new(Lanes {
            shared: Arc::new(Shared {
                progress: Mutex::new(BTreeMap::new()),
                ready: Condvar::new(),
            }),
            prepare: Arc::new(TaskQueue::default()),
            encode: Arc::new(TaskQueue::default()),
            gate: Mutex::new(EncodeGate::default()),
            jobs: Jobs {
                map: Mutex::new(BTreeMap::new()),
            },
        })
    }

    fn job(items: Vec<Option<crate::readback::Item>>, remaining: usize) -> Arc<JobState> {
        Arc::new(JobState {
            stage: ContentStage::Start,
            frame_index: 0,
            content: None,
            warnings: Mutex::new(vec!["earlier".to_owned()]),
            slots: Mutex::new(vec![SlotId {
                device: 0,
                family: 0,
                index: 0,
            }]),
            poisoned: Mutex::new(Vec::new()),
            items: Mutex::new(items),
            remaining: AtomicUsize::new(remaining),
            reads: AtomicUsize::new(0),
            assembled: AtomicBool::new(false),
            bytes: AtomicU64::new(5),
        })
    }

    fn finished(lanes: &Lanes, sequence: u64) -> Option<Resolved> {
        let mut progress = lanes.shared.progress.lock().unwrap();
        match progress.remove(&sequence) {
            Some(Progress::Finished(resolved)) => Some(*resolved),
            _ => None,
        }
    }

    #[test]
    fn executor_detach_releases_worker_handles_without_joining() {
        let mut executor = Executor::new();
        executor.detach();
        assert!(executor.prepare_workers.is_empty());
        assert!(executor.encode_workers.is_empty());
    }

    #[test]
    fn executor_shutdown_joins_workers_and_is_idempotent() {
        let mut executor = Executor::new();
        let started = std::time::Instant::now();
        executor.shutdown();
        executor.shutdown();
        assert!(started.elapsed() < Duration::from_secs(10));
        assert!(executor.prepare_workers.is_empty());
        assert!(executor.encode_workers.is_empty());
    }

    #[test]
    fn assemble_deposits_bytes_and_metadata() {
        let state = job(Vec::new(), 0);
        let lanes = lanes();
        lanes.jobs.insert(3, Arc::clone(&state));
        state.assemble(3, &lanes);
        let resolved = finished(&lanes, 3).expect("assembly deposits a finished result");
        assert_eq!(resolved.bytes, 5);
        assert_eq!(resolved.slots.len(), 1);
        assert_eq!(resolved.warnings, vec!["earlier".to_owned()]);
    }

    #[test]
    fn failure_resolved_zeroes_bytes_but_keeps_slots() {
        let state = job(Vec::new(), 0);
        let resolved = state.failure_resolved(9);
        assert_eq!(resolved.bytes, 0);
        assert_eq!(resolved.slots.len(), 1);
        assert_eq!(resolved.warnings, vec!["earlier".to_owned()]);
    }

    #[test]
    fn encode_missing_item_still_assembles() {
        let state = job(vec![None], 1);
        let lanes = lanes();
        lanes.jobs.insert(4, Arc::clone(&state));
        encode(
            EncodeTask {
                sequence: 4,
                index: 0,
                prepared: None,
            },
            &lanes,
        );
        let resolved = finished(&lanes, 4).expect("missing item still deposits a finished result");
        assert_eq!(resolved.bytes, 5);
    }

    #[test]
    fn assembly_waits_for_every_device_read_to_finish() {
        let state = job(Vec::new(), 0);
        state.reads.store(1, Ordering::Release);
        let lanes = lanes();
        lanes.jobs.insert(5, Arc::clone(&state));
        state.finish(5, &lanes);
        assert!(finished(&lanes, 5).is_none());
        state.finish_read(5, &lanes);
        let resolved = finished(&lanes, 5).expect("the read completion finishes the job");
        assert_eq!(resolved.sequence, 5);
    }

    #[test]
    fn encode_tasks_wait_for_the_previous_sequence() {
        let lanes = lanes();
        schedule_encode(
            &lanes,
            EncodeTask {
                sequence: 1,
                index: 0,
                prepared: None,
            },
        );
        assert!(lanes.encode.try_pop().is_none());
        schedule_encode(
            &lanes,
            EncodeTask {
                sequence: 0,
                index: 0,
                prepared: None,
            },
        );
        assert!(lanes.encode.try_pop().is_some());
        complete_sequence(&lanes, 0);
        assert!(lanes.encode.try_pop().is_some());
    }

    #[test]
    fn later_completed_empty_sequence_does_not_stall_the_gate() {
        let lanes = lanes();
        complete_sequence(&lanes, 1);
        complete_sequence(&lanes, 0);
        schedule_encode(
            &lanes,
            EncodeTask {
                sequence: 2,
                index: 0,
                prepared: None,
            },
        );
        assert!(lanes.encode.try_pop().is_some());
    }

    #[test]
    fn executor_without_workers_finishes_inline() {
        let mut executor = Executor {
            lanes: lanes(),
            prepare_workers: Vec::new(),
            encode_workers: Vec::new(),
            sequence: 0,
        };
        let sequence = executor.submit(Pending {
            sequence: 0,
            stage: ContentStage::Start,
            frame_index: 0,
            content: None,
            warnings: Vec::new(),
            device_resources: BTreeSet::new(),
            memories: BTreeSet::new(),
            items: vec![None],
            hosts: vec![0],
            reads: Vec::new(),
        });
        let resolved = executor
            .take(sequence)
            .expect("synchronous submission deposits a finished result");
        assert_eq!(resolved.sequence, sequence);
    }
}
