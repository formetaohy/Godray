use std::collections::BTreeMap;

use godray_vulkan::frame::{Capture, Frame};

use crate::diagnostics::{DiagnosticFilter, DiagnosticsView, FaultSource, diagnostics_view};

pub fn diagnostics_report(
    capture: &Capture,
    frame: &Frame,
    filter: &DiagnosticFilter,
) -> DiagnosticsView {
    let mut command_events: BTreeMap<(u32, u32), u32> = BTreeMap::new();
    for event in &frame.events {
        if let Some(key) = event.command {
            command_events.entry(key).or_insert(event.id.raw());
        }
    }
    let messages = capture.diagnostics.iter().cloned().map(|mut message| {
        if message.event.is_none()
            && let (Some(recording), Some(command)) = (message.recording, message.command)
            && let Some(event) = command_events.get(&(recording, command))
        {
            message.event = Some(*event);
            if message.frame.is_none() {
                message.frame = Some(frame.frame);
            }
        }
        message
    });
    let faults: Vec<FaultSource> = capture
        .device_faults
        .iter()
        .enumerate()
        .map(|(index, fault)| FaultSource {
            index,
            frame: None,
            event: None,
            operation: format!("device-fault-query-{}", fault.query),
            description: fault.description.clone(),
        })
        .collect();
    diagnostics_view(frame.frame, messages, &faults, filter)
}
