use lampas_direct3d::d3d11::Capture;

use crate::diagnostics::{DiagnosticFilter, DiagnosticsView};

pub fn diagnostics_report(
    capture: &Capture,
    frame: u32,
    filter: &DiagnosticFilter,
) -> DiagnosticsView {
    crate::adapter::d3d_diagnostics_report(&capture.faults, &capture.diagnostics, frame, filter)
}
