use godray_core::ObjectId;
use godray_direct3d::opengl::Capture;
use godray_model::opengl as md;

use crate::sync::{SyncOperation, SyncReport};

fn resource_fields(capture: &Capture, row: &mut SyncOperation, resource: ObjectId) {
    row.resource = Some(resource);
    if let Some(info) = capture.resources.get(&resource) {
        row.resource_kind = Some(info.resource.kind_name().replace(' ', "-"));
    }
    if let Some(name) = capture.names.get(&resource).filter(|name| !name.is_empty()) {
        row.resource_name = Some(name.clone());
    }
}

pub fn sync_report(capture: &Capture, frame: u32) -> SyncReport {
    let mut report = SyncReport::new(frame);
    let Some(entry) = capture.frames.get(&frame) else {
        return report;
    };
    for (index, command) in entry.commands.iter().enumerate() {
        let event = index as u32 + 1;
        super::visit_expanded(capture, command, 0, &mut |_, current| {
            let (kind, detail) = match current {
                md::Command::MemoryBarrier { barriers } => (
                    "memory-barrier",
                    Some(
                        md::names::barrier_bits_names(*barriers)
                            .join(",")
                            .to_owned(),
                    ),
                ),
                md::Command::TextureBarrier => ("texture-barrier", None),
                md::Command::FenceSync {
                    sync,
                    condition,
                    flags,
                } => {
                    let mut row = SyncOperation::new(
                        event,
                        "fence-sync",
                        super::command_description(current),
                    );
                    resource_fields(capture, &mut row, *sync);
                    row.flags = Some(format!("{condition:#x}/{flags:#x}"));
                    report.operations.push(row);
                    return;
                }
                md::Command::Finish => ("finish", None),
                md::Command::BeginQuery { target, query } => {
                    let mut row = SyncOperation::new(
                        event,
                        "begin-query",
                        super::command_description(current),
                    );
                    resource_fields(capture, &mut row, *query);
                    row.flags = Some(format!("{target:#x}"));
                    report.operations.push(row);
                    return;
                }
                md::Command::EndQuery { target } => ("end-query", Some(format!("{target:#x}"))),
                _ => return,
            };
            let mut row = SyncOperation::new(event, kind, super::command_description(current));
            row.detail = detail;
            report.operations.push(row);
        });
    }
    report
}
