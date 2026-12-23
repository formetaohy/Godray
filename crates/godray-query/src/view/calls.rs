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
    pub total: usize,
    pub calls: Vec<CallView>,
}

impl CallsView {
    pub fn new(frame: u32) -> Self {
        Self {
            frame,
            total: 0,
            calls: Vec::new(),
        }
    }

    pub fn push(&mut self, sequence: u64, queue: impl Into<String>, depth: u32, call: String) {
        self.total += 1;
        self.calls.push(CallView {
            sequence,
            queue: queue.into(),
            depth,
            call,
        });
    }

    pub fn limited(mut self, limit: Option<usize>) -> Self {
        if let Some(limit) = limit {
            self.calls.truncate(limit);
        }
        self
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
    if view.calls.len() < view.total {
        let _ = writeln!(out, "more {}", view.total - view.calls.len());
    }
    if view.total == 0 {
        out.push_str("calls 0\n");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn built(total: usize) -> CallsView {
        let mut view = CallsView::new(1);
        for index in 0..total {
            view.push(index as u64, "q0", 0, format!("Call{index}"));
        }
        view
    }

    #[test]
    fn limit_truncates_calls_and_reports_the_remainder() {
        let limited = built(5).limited(Some(2));
        assert_eq!(limited.total, 5);
        assert_eq!(limited.calls.len(), 2);
        let rendered = text(&limited);
        assert!(rendered.contains("more 3\n"), "{rendered}");
        assert_eq!(
            rendered
                .lines()
                .filter(|line| line.contains("Call"))
                .count(),
            2
        );
    }

    #[test]
    fn unlimited_calls_report_every_entry_once() {
        let rendered = text(&built(3));
        assert!(!rendered.contains("more "), "{rendered}");
        assert_eq!(
            rendered
                .lines()
                .filter(|line| line.contains("Call"))
                .count(),
            3
        );
    }

    #[test]
    fn empty_calls_still_report_a_zero_count() {
        assert!(text(&CallsView::new(1)).contains("calls 0\n"));
    }
}
