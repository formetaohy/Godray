use lampas_core::ObjectId;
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

fn attach_resource(capture: &Capture, row: &mut SyncOperation, resource: ObjectId) {
    row.resource = Some(resource);
    if let Some(entry) = capture.resources.get(&resource) {
        row.resource_kind = Some(entry.resource.kind.kind_name().replace(' ', "-"));
        if !entry.resource.name.is_empty() {
            row.resource_name = Some(entry.resource.name.clone());
        }
    }
}

pub fn sync_report(capture: &Capture, frame: u32) -> SyncReport {
    let mut report = SyncReport::new(frame);
    let Some(entry) = capture.frames.get(&frame) else {
        return report;
    };
    for (index, command) in entry.commands.iter().enumerate() {
        let event = index as u32 + 1;
        match command {
            md::Command::Barrier(barrier) => {
                let mut row = SyncOperation::new(
                    event,
                    barrier_kind(barrier.kind),
                    super::command_description(command),
                );
                row.source_stage = Some(format!("{:#x}", barrier.after_stages));
                row.destination_stage = Some(format!("{:#x}", barrier.before_stages));
                row.flags = Some(format!("visibility={:#x}", barrier.visibility));
                report.operations.push(row);
            }
            md::Command::MemoryBarrier(barrier) => {
                if barrier.resources.is_empty() {
                    let mut row = SyncOperation::new(
                        event,
                        "metal-memory-barrier",
                        super::command_description(command),
                    );
                    row.source_stage = Some(format!("{:#x}", barrier.after_stages));
                    row.destination_stage = Some(format!("{:#x}", barrier.before_stages));
                    row.flags = Some(format!("scope={:#x}", barrier.scope));
                    report.operations.push(row);
                } else {
                    for resource in &barrier.resources {
                        let mut row = SyncOperation::new(
                            event,
                            "metal-memory-barrier",
                            super::command_description(command),
                        );
                        attach_resource(capture, &mut row, *resource);
                        row.source_stage = Some(format!("{:#x}", barrier.after_stages));
                        row.destination_stage = Some(format!("{:#x}", barrier.before_stages));
                        row.flags = Some("scope=resource".to_owned());
                        report.operations.push(row);
                    }
                }
            }
            md::Command::UpdateFence { fence, stages } => {
                let mut row = SyncOperation::new(
                    event,
                    "metal-fence-update",
                    super::command_description(command),
                );
                attach_resource(capture, &mut row, *fence);
                row.source_stage = stages.map(|stages| format!("{stages:#x}"));
                row.flags = stages.map(|stages| format!("stages={stages:#x}"));
                report.operations.push(row);
            }
            md::Command::WaitForFence { fence, stages } => {
                let mut row = SyncOperation::new(
                    event,
                    "metal-fence-wait",
                    super::command_description(command),
                );
                attach_resource(capture, &mut row, *fence);
                row.destination_stage = stages.map(|stages| format!("{stages:#x}"));
                row.flags = stages.map(|stages| format!("stages={stages:#x}"));
                report.operations.push(row);
            }
            md::Command::SignalEvent { event: id, value } => {
                let mut row = SyncOperation::new(
                    event,
                    "metal-event-signal",
                    super::command_description(command),
                );
                attach_resource(capture, &mut row, *id);
                row.flags = Some(format!("value={value}"));
                report.operations.push(row);
            }
            md::Command::WaitEvent { event: id, value } => {
                let mut row = SyncOperation::new(
                    event,
                    "metal-event-wait",
                    super::command_description(command),
                );
                attach_resource(capture, &mut row, *id);
                row.flags = Some(format!("value={value}"));
                report.operations.push(row);
            }
            _ => {}
        }
    }
    report
}
