use lampas_direct3d::d3d11::Capture;
use lampas_model::direct3d11 as md;

use crate::sync::{SyncOperation, SyncReport};

fn resource_fields(capture: &Capture, row: &mut SyncOperation, resource: lampas_core::ObjectId) {
    row.resource = Some(resource);
    if let Some(info) = capture.resources.get(&resource) {
        row.resource_kind = Some(info.resource.kind.kind_name().replace(' ', "-"));
    }
    if let Some(name) = capture.names.get(&resource).filter(|name| !name.is_empty()) {
        row.resource_name = Some(name.clone());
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
        let event = index as u32 + 1;
        super::visit_expanded(capture, command, 0, &mut |_, current| {
            if let md::Command::TiledResourceBarrier { before, after } = current {
                let mut row = SyncOperation::new(
                    event,
                    "tiled-resource-barrier",
                    super::command_description(current),
                );
                if let Some(resource) = before.or(*after) {
                    resource_fields(capture, &mut row, resource);
                }
                row.detail = Some(format!(
                    "before={} after={}",
                    before.map_or_else(|| "none".to_owned(), |id| id.raw().to_string()),
                    after.map_or_else(|| "none".to_owned(), |id| id.raw().to_string())
                ));
                report.operations.push(row);
            }
        });
    }
    report
}
