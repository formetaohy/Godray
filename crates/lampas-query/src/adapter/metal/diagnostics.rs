use lampas_metal::file::Capture;

use crate::diagnostics::{DiagnosticFilter, DiagnosticsView, diagnostics_view};

pub fn diagnostics_report(
    capture: &Capture,
    frame: u32,
    filter: &DiagnosticFilter,
) -> DiagnosticsView {
    diagnostics_view(frame, capture.diagnostics.clone(), &[], filter)
}
