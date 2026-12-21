use lampas_core::GraphicsApi;
use lampas_model::capability::{CapabilityAction, CapabilityDiagnostic};
use lampas_model::direct3d11 as md;

pub fn capability_risks(capture: &lampas_direct3d::d3d11::Capture) -> Vec<CapabilityDiagnostic> {
    let uses_standard_swizzle =
        capture
            .resources
            .values()
            .any(|entry| match &entry.resource.kind {
                md::ResourceKind::Texture2D(texture) => {
                    texture.layout == md::TEXTURE_LAYOUT_64KB_STANDARD_SWIZZLE
                }
                md::ResourceKind::Texture3D(texture) => {
                    texture.layout == md::TEXTURE_LAYOUT_64KB_STANDARD_SWIZZLE
                }
                _ => false,
            });
    if !uses_standard_swizzle {
        return Vec::new();
    }
    vec![CapabilityDiagnostic::risk(
        GraphicsApi::Direct3D11,
        "standard-swizzle",
        "64KB standard swizzle texture layout",
        CapabilityAction::ClearFeature,
        "replay devices that do not support the Direct3D 11 64KB standard swizzle texture layout recreate such textures with layout UNDEFINED and upload their captured content linearly",
    )]
}
