use std::sync::{Condvar, Mutex, MutexGuard, OnceLock};

pub fn submission_order() -> MutexGuard<'static, ()> {
    static ORDER: OnceLock<Mutex<()>> = OnceLock::new();
    let started = std::time::Instant::now();
    let guard = ORDER
        .get_or_init(|| Mutex::new(()))
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    crate::layer::state::account_gate(started.elapsed());
    guard
}

struct StageGate {
    held: Mutex<bool>,
    ready: Condvar,
}

impl StageGate {
    fn enter(&'static self) -> StageGuard {
        let started = std::time::Instant::now();
        let mut held = self
            .held
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        while *held {
            held = self
                .ready
                .wait(held)
                .unwrap_or_else(|poisoned| poisoned.into_inner());
        }
        *held = true;
        crate::layer::state::account_gate(started.elapsed());
        StageGuard { gate: self }
    }
}

pub struct StageGuard {
    gate: &'static StageGate,
}

impl Drop for StageGuard {
    fn drop(&mut self) {
        let mut held = self
            .gate
            .held
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *held = false;
        self.gate.ready.notify_one();
    }
}

fn stage_gate_state() -> &'static StageGate {
    static GATE: OnceLock<StageGate> = OnceLock::new();
    GATE.get_or_init(|| StageGate {
        held: Mutex::new(false),
        ready: Condvar::new(),
    })
}

pub fn stage_gate() -> Option<StageGuard> {
    crate::layer::state::tables()
        .capturing()
        .then(|| stage_gate_state().enter())
}
