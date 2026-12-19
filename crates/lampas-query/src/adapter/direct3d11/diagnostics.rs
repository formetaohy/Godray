use lampas_direct3d::d3d11::Capture;

use crate::diagnostics::{DiagnosticFilter, DiagnosticsView, FaultSource, diagnostics_view};

pub fn diagnostics_report(
    capture: &Capture,
    frame: u32,
    filter: &DiagnosticFilter,
) -> DiagnosticsView {
    let faults: Vec<FaultSource> = capture
        .faults
        .iter()
        .enumerate()
        .map(|(index, fault)| FaultSource {
            index,
            frame: fault.frame,
            event: fault.event,
            operation: fault.operation.clone(),
            description: format!(
                "{} 0x{:08x}",
                crate::adapter::direct3d::fault::reason_name(fault.reason),
                fault.reason as u32
            ),
        })
        .collect();
    diagnostics_view(frame, capture.diagnostics.clone(), &faults, filter)
}
