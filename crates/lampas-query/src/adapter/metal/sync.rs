use lampas_metal::file::Capture;
use lampas_model::metal as md;

use crate::sync::{SyncOperation, SyncReport};

fn barrier_kind(kind: u8) -> &'static str {
    match kind {
        md::BARRIER_CONSUMER => "metal-consumer-barrier",
        md::BARRIER_PRODUCER => "metal-producer-barrier",
        md::BARRIER_ENCODER => "metal-encoder-barrier",
        _ => "metal-barrier",
    }
}

pub fn sync_report(capture: &Capture, frame: u32) -> SyncReport {
    let mut report = SyncReport {
        frame,
        operations: Vec::new(),
    };
    let Some(entry) = capture.frames.get(&frame) else {
        return report;
    };
    for (index, command) in entry.commands.iter().enumerate() {
        if let md::Command::Barrier(barrier) = command {
            let event = index as u32 + 1;
            let mut row = SyncOperation::new(
                event,
                barrier_kind(barrier.kind),
                super::command_description(command),
            );
            row.source_stage = Some(format!("{:#x}", barrier.before_stages));
            row.destination_stage = Some(format!("{:#x}", barrier.after_stages));
            row.flags = Some(format!("visibility={:#x}", barrier.visibility));
            report.operations.push(row);
        }
    }
    report
}
