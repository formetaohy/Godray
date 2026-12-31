use godray_direct3d::opengl::Capture;
use godray_model::capability::CapabilityDiagnostic;

pub fn capability_risks(_capture: &Capture) -> Vec<CapabilityDiagnostic> {
    Vec::new()
}
