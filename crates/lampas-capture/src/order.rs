use std::sync::{Condvar, Mutex, MutexGuard, OnceLock};

pub fn submission_order() -> MutexGuard<'static, ()> {
    static ORDER: OnceLock<Mutex<()>> = OnceLock::new();
    let started = std::time::Instant::now();
    let guard = ORDER
        .get_or_init(|| Mutex::new(()))
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    crate::state::account_gate(started.elapsed());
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
        crate::state::account_gate(started.elapsed());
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
    crate::state::tables()
        .capturing()
        .then(|| stage_gate_state().enter())
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn stage_gate_serializes_guards() {
        let gate = super::stage_gate_state();
        let active = AtomicUsize::new(0);
        let peak = AtomicUsize::new(0);
        std::thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(|| {
                    for _ in 0..200 {
                        let _guard = gate.enter();
                        let current = active.fetch_add(1, Ordering::AcqRel) + 1;
                        peak.fetch_max(current, Ordering::AcqRel);
                        std::thread::yield_now();
                        active.fetch_sub(1, Ordering::AcqRel);
                    }
                });
            }
        });
        assert_eq!(peak.load(Ordering::Acquire), 1);
    }
}
