use serde::Serialize;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CallView {
    pub sequence: u64,
    pub queue: String,
    pub depth: u32,
    pub call: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct CallsView {
    pub frame: u32,
    pub calls: Vec<CallView>,
}

impl CallsView {
    pub fn new(frame: u32) -> Self {
        Self {
            frame,
            calls: Vec::new(),
        }
    }

    pub fn push(&mut self, sequence: u64, queue: impl Into<String>, depth: u32, call: String) {
        self.calls.push(CallView {
            sequence,
            queue: queue.into(),
            depth,
            call,
        });
    }
}

pub fn text(view: &CallsView) -> String {
    use std::fmt::Write as _;
    let mut out = String::from("seq queue depth call\n");
    for call in &view.calls {
        let _ = writeln!(
            out,
            "{} {} {} {}",
            call.sequence, call.queue, call.depth, call.call
        );
    }
    if view.calls.is_empty() {
        out.push_str("calls 0\n");
    }
    out
}
