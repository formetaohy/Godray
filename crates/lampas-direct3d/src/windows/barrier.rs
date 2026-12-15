use lampas_model::direct3d as md;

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

pub(super) fn texture_range_indices(
    desc: &md::ResourceDesc,
    range: &md::BarrierSubresourceRange,
) -> Vec<usize> {
    let count = desc.subresource_count() as usize;
    if range.num_mip_levels == 0 {
        if range.index_or_first_mip == u32::MAX {
            return (0..count).collect();
        }
        return if (range.index_or_first_mip as usize) < count {
            vec![range.index_or_first_mip as usize]
        } else {
            Vec::new()
        };
    }
    let md::ResourceKind::Texture(texture) = &desc.kind else {
        return Vec::new();
    };
    let mips = u32::from(texture.mip_levels.max(1));
    let layers = match texture.dimension {
        md::TextureDimension::Texture3D => 1,
        md::TextureDimension::Texture1D | md::TextureDimension::Texture2D => {
            u32::from(texture.depth_or_array_size.max(1))
        }
    };
    let planes = desc.plane_count();
    let mut indices = Vec::new();
    let first_mip = range.index_or_first_mip;
    let mip_end = first_mip.saturating_add(range.num_mip_levels).min(mips);
    let first_layer = range.first_array_slice;
    let layer_end = first_layer
        .saturating_add(range.num_array_slices)
        .min(layers);
    let first_plane = range.first_plane;
    let plane_end = first_plane.saturating_add(range.num_planes).min(planes);
    for plane in first_plane..plane_end {
        for layer in first_layer..layer_end {
            for mip in first_mip..mip_end {
                let index = mip + layer * mips + plane * mips * layers;
                if (index as usize) < count {
                    indices.push(index as usize);
                }
            }
        }
    }
    indices
}

pub(super) fn apply_enhanced_texture_states(
    desc: &md::ResourceDesc,
    range: &md::BarrierSubresourceRange,
    layout_after: u32,
    states: &mut [u32],
    layouts: &mut [Option<u32>],
) {
    let state = layout_to_legacy_state(layout_after);
    for index in texture_range_indices(desc, range) {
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
