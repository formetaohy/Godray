use godray_core::GraphicsApi;
use godray_model::capability::{CapabilityAction, CapabilityDiagnostic};
use godray_model::direct3d as md;

fn push_risk(
    risks: &mut Vec<CapabilityDiagnostic>,
    capability: &'static str,
    subject: &'static str,
    message: &'static str,
) {
    risks.push(CapabilityDiagnostic::risk(
        GraphicsApi::Direct3D12,
        capability,
        subject,
        CapabilityAction::ClearFeature,
        message,
    ));
}

pub fn capability_risks(capture: &godray_direct3d::file::Capture) -> Vec<CapabilityDiagnostic> {
    let mut risks = Vec::new();
    if capture.resources.values().any(|entry| {
        matches!(
            &entry.resource.kind,
            md::ResourceKind::Texture(texture)
                if texture.layout == md::TEXTURE_LAYOUT_64KB_STANDARD_SWIZZLE
        )
    }) {
        push_risk(
            &mut risks,
            "standard-swizzle",
            "64KB standard swizzle texture layout",
            "replay devices that do not support the Direct3D 12 64KB standard swizzle texture layout recreate such textures with layout UNKNOWN",
        );
    }
    if capture.resources.values().any(|entry| {
        matches!(
            &entry.resource.kind,
            md::ResourceKind::Texture(texture) if texture.guid_layout().is_some()
        )
    }) {
        push_risk(
            &mut risks,
            "guid-texture-layout",
            "ID3D12Device16",
            "replay devices that do not expose ID3D12Device16 recreate GUID texture layout resources with layout UNKNOWN",
        );
    }
    if capture.resources.values().any(|entry| {
        (entry.resource.flags & D3D12_RESOURCE_FLAG_ALLOW_CROSS_ADAPTER != 0)
            || (entry.resource.heap_flags & D3D12_SHARED_HEAP_FLAGS != 0)
    }) {
        push_risk(
            &mut risks,
            "cross-adapter-sharing",
            "cross-adapter resource flags",
            "replay recreates shared or cross-adapter Direct3D 12 resources locally without cross-adapter sharing flags",
        );
    }
    if capture.debug_break.is_some() {
        push_risk(
            &mut risks,
            "debug-break",
            "Direct3D 12 DebugBreak pipeline flags",
            "replay devices that do not support the captured Direct3D 12 DebugBreak pipeline flags cannot replay those pipelines",
        );
    }
    if capture
        .depth_uav
        .is_some_and(|capability| capability.supported)
    {
        push_risk(
            &mut risks,
            "depth-uav",
            "UAV of depth-stencil textures",
            "replay devices that do not support Direct3D 12 UAVs of depth-stencil textures cannot recreate the captured descriptors",
        );
    }
    if capture
        .byte_offset_views
        .is_some_and(|capability| capability.supported)
    {
        push_risk(
            &mut risks,
            "byte-offset-views",
            "byte-offset buffer views",
            "replay devices that do not support Direct3D 12 byte-offset buffer views or ID3D12Device15 cannot recreate the captured descriptors",
        );
    }
    if capture
        .raytracing2
        .is_some_and(|capability| capability.clusters_and_ptlas_supported)
    {
        push_risk(
            &mut risks,
            "raytracing2-clusters",
            "clustered geometry raytracing pipeline flags",
            "replay devices that do not support Direct3D 12 clustered geometry raytracing pipeline flags cannot replay those pipelines",
        );
    }
    if capture.variable_group_shared.is_some() {
        push_risk(
            &mut risks,
            "variable-group-shared",
            "group shared memory limits",
            "replay devices with smaller group shared memory limits than a captured shader requires cannot replay that shader",
        );
    }
    risks.sort();
    risks.dedup();
    risks
}

const D3D12_RESOURCE_FLAG_ALLOW_CROSS_ADAPTER: u32 = 0x10;
const D3D12_SHARED_HEAP_FLAGS: u32 = 0x1 | 0x20;
