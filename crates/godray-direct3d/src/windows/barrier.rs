use godray_model::direct3d as md;

pub(super) fn layout_to_legacy_state(layout: u32) -> Option<u32> {
    use windows::Win32::Graphics::Direct3D12::*;
    let state = match layout {
        0 => D3D12_RESOURCE_STATE_COMMON,
        1 => D3D12_RESOURCE_STATE_GENERIC_READ,
        2 => D3D12_RESOURCE_STATE_RENDER_TARGET,
        3 => D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
        4 => D3D12_RESOURCE_STATE_DEPTH_WRITE,
        5 => D3D12_RESOURCE_STATE_DEPTH_READ,
        6 => D3D12_RESOURCE_STATE_ALL_SHADER_RESOURCE,
        7 => D3D12_RESOURCE_STATE_COPY_SOURCE,
        8 => D3D12_RESOURCE_STATE_COPY_DEST,
        9 => D3D12_RESOURCE_STATE_RESOLVE_SOURCE,
        10 => D3D12_RESOURCE_STATE_RESOLVE_DEST,
        11 => D3D12_RESOURCE_STATE_SHADING_RATE_SOURCE,
        18 | 24 => D3D12_RESOURCE_STATE_COMMON,
        19 | 25 => D3D12_RESOURCE_STATE_GENERIC_READ,
        20 | 26 => D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
        21 | 27 => D3D12_RESOURCE_STATE_ALL_SHADER_RESOURCE,
        22 | 28 => D3D12_RESOURCE_STATE_COPY_SOURCE,
        23 | 29 => D3D12_RESOURCE_STATE_COPY_DEST,
        _ => return None,
    };
    Some(state.0 as u32)
}

pub(super) fn apply_enhanced_texture_states(
    desc: &md::ResourceDesc,
    range: &md::BarrierSubresourceRange,
    layout_after: u32,
    states: &mut [u32],
    layouts: &mut [Option<u32>],
) {
    let state = layout_to_legacy_state(layout_after);
    for index in range.texture_indices(desc) {
        if let Some(slot) = layouts.get_mut(index) {
            *slot = Some(layout_after);
        }
        if let Some(slot) = states.get_mut(index)
            && let Some(state) = state
        {
            *slot = state;
        }
    }
}
