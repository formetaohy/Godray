use godray_opengl::Capture;

use crate::diagnostics::{DiagnosticFilter, DiagnosticsView};

pub fn diagnostics_report(
    capture: &Capture,
    frame: u32,
    filter: &DiagnosticFilter,
) -> DiagnosticsView {
    crate::diagnostics::diagnostics_view(frame, capture.diagnostics.clone(), &[], filter)
}
