use godray_model::d3d12::{self as md, ResourceDesc};
use windows::Win32::Graphics::Direct3D12::{
    D3D12_PACKED_MIP_INFO, D3D12_PLACED_SUBRESOURCE_FOOTPRINT, D3D12_SUBRESOURCE_TILING,
    D3D12_TILE_SHAPE, D3D12_TILED_RESOURCE_COORDINATE, ID3D12Device, ID3D12Device_Vtbl,
};
use windows::core::Interface;

use crate::engine::agility;
use crate::engine::translate::resource::{resource_to_windows, resource_to_windows2};

#[derive(Clone, Debug)]
pub struct TextureLayout {
    pub offset: u64,
    pub footprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT,
    pub num_rows: u32,
    pub row_size: u64,
}

impl TextureLayout {
    fn depth(&self) -> u64 {
        u64::from(self.footprint.Footprint.Depth)
    }

    fn row_pitch(&self) -> u64 {
        u64::from(self.footprint.Footprint.RowPitch)
    }

    fn subresource_size(&self) -> Result<u64, String> {
        let rows = u64::from(self.num_rows)
            .checked_mul(self.depth())
            .ok_or_else(|| "Direct3D 12 texture row count overflow".to_owned())?;
        if rows == 0 || self.row_size == 0 {
            return Ok(0);
        }
        rows.checked_sub(1)
            .and_then(|count| count.checked_mul(self.row_pitch()))
            .and_then(|padded| padded.checked_add(self.row_size))
            .ok_or_else(|| "Direct3D 12 texture subresource size overflow".to_owned())
    }

    fn canonical_size(&self) -> Result<u64, String> {
        u64::from(self.num_rows)
            .checked_mul(self.depth())
            .and_then(|rows| rows.checked_mul(self.row_size))
            .ok_or_else(|| "Direct3D 12 texture canonical size overflow".to_owned())
    }
}

pub fn texture_layouts(
    device: &ID3D12Device,
    desc: &ResourceDesc,
) -> Result<(Vec<TextureLayout>, u64), String> {
    let count = desc.subresource_count();
    let mut placed = vec![D3D12_PLACED_SUBRESOURCE_FOOTPRINT::default(); count as usize];
    let mut rows = vec![0u32; count as usize];
    let mut row_sizes = vec![0u64; count as usize];
    let mut total = 0u64;
    let guid_layout = match &desc.kind {
        godray_model::d3d12::ResourceKind::Texture(texture) => texture.guid_layout().is_some(),
        godray_model::d3d12::ResourceKind::Buffer { .. } => false,
    };
    if guid_layout {
        let raw = Interface::as_raw(device);
        if !unsafe { agility::supports_interface(raw, &agility::IID_DEVICE16) } {
            return Err(
                "device does not expose ID3D12Device16 for GUID texture layout footprints"
                    .to_owned(),
            );
        }
        let mut windows_desc = resource_to_windows2(desc);
        windows_desc.flags &= !0x4;
        if let godray_model::d3d12::ResourceKind::Texture(texture) = &desc.kind
            && let Some(format) = copy_format(texture.format)
        {
            windows_desc.format = format as i32;
        }
        unsafe {
            agility::get_copyable_footprints2(
                raw,
                &windows_desc,
                0,
                count,
                0,
                placed.as_mut_ptr(),
                rows.as_mut_ptr(),
                row_sizes.as_mut_ptr(),
                &mut total,
            );
        }
    } else {
        let mut windows_desc = resource_to_windows(desc);
        windows_desc.Flags =
            windows::Win32::Graphics::Direct3D12::D3D12_RESOURCE_FLAGS(windows_desc.Flags.0 & !0x4);
        if let godray_model::d3d12::ResourceKind::Texture(texture) = &desc.kind
            && let Some(format) = copy_format(texture.format)
        {
            windows_desc.Format =
                windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT(format as i32);
        }
        unsafe {
            device.GetCopyableFootprints(
                &windows_desc,
                0,
                count,
                0,
                Some(placed.as_mut_ptr()),
                Some(rows.as_mut_ptr()),
                Some(row_sizes.as_mut_ptr()),
                Some(&mut total),
            );
        }
    }
    if total == u64::MAX {
        return Err("GetCopyableFootprints rejected the captured texture description".to_owned());
    }
    let mut layouts = Vec::with_capacity(count as usize);
    for (index, footprint) in placed.into_iter().enumerate() {
        layouts.push(TextureLayout {
            offset: footprint.Offset,
            footprint,
            num_rows: rows[index],
            row_size: row_sizes[index],
        });
    }
    Ok((layouts, total))
}

fn copy_format(format: u32) -> Option<u32> {
    Some(match format {
        1 => 2,
        5 => 6,
        9 => 10,
        15 => 16,
        19 => 20,
        23 => 24,
        27 => 28,
        33 => 34,
        39 => 41,
        44 => 45,
        48 => 49,
        53 => 54,
        60 => 61,
        70 => 71,
        73 => 74,
        76 => 77,
        79 => 80,
        82 => 83,
        90 => 87,
        92 => 88,
        94 => 95,
        97 => 98,
        _ => return None,
    })
}

pub fn canonical_size(layouts: &[TextureLayout]) -> Result<u64, String> {
    let mut total = 0u64;
    for layout in layouts {
        total = total
            .checked_add(layout.canonical_size()?)
            .ok_or_else(|| "Direct3D 12 texture canonical size overflow".to_owned())?;
    }
    Ok(total)
}

pub fn canonical_subresource_bytes(layout: &TextureLayout) -> Result<u64, String> {
    layout.canonical_size()
}

pub fn compact_layouts(
    layouts: &[TextureLayout],
    selected: &[u32],
) -> Result<(Vec<TextureLayout>, u64), String> {
    let mut compact = Vec::with_capacity(selected.len());
    let mut total = 0u64;
    for &subresource in selected {
        let source = layouts
            .get(subresource as usize)
            .ok_or_else(|| format!("texture subresource {subresource} has no copy layout"))?;
        let rows = u64::from(source.num_rows)
            .checked_mul(u64::from(source.footprint.Footprint.Depth))
            .ok_or_else(|| "Direct3D 12 texture row count overflow".to_owned())?;
        let size = rows
            .checked_mul(source.row_pitch())
            .ok_or_else(|| "Direct3D 12 texture footprint size overflow".to_owned())?;
        let offset = total;
        let mut layout = source.clone();
        layout.offset = offset;
        layout.footprint.Offset = offset;
        total = offset
            .checked_add(size)
            .and_then(|end| end.checked_add(511))
            .map(|end| end & !511)
            .ok_or_else(|| "Direct3D 12 texture compact footprint overflow".to_owned())?;
        compact.push(layout);
    }
    Ok((compact, total))
}

#[derive(Clone, Debug)]
pub struct TextureSubresourceTiles {
    pub start_tile: u32,
    pub width: u32,
    pub height: u32,
    pub depth: u32,
    pub packed: bool,
}

impl TextureSubresourceTiles {
    fn tile_count(&self) -> u32 {
        self.width
            .saturating_mul(self.height)
            .saturating_mul(self.depth)
    }
}

#[derive(Clone, Debug)]
pub struct TextureTileLayout {
    pub total_tiles: u32,
    pub packed_tiles: u32,
    pub packed_start: u32,
    pub mips: u32,
    pub subresources: Vec<TextureSubresourceTiles>,
}

pub fn query_texture_tile_layout_raw(
    device_raw: *mut std::ffi::c_void,
    resource_raw: *mut std::ffi::c_void,
    desc: &ResourceDesc,
) -> Result<TextureTileLayout, String> {
    let md::ResourceKind::Texture(texture) = &desc.kind else {
        return Err("texture tile layout queried for a non-texture resource".to_owned());
    };
    let subresource_count = desc.subresource_count();
    let mut num_tiles = 0u32;
    let mut packed = D3D12_PACKED_MIP_INFO::default();
    let mut shape = D3D12_TILE_SHAPE::default();
    let mut fetched = subresource_count;
    let mut tilings = vec![D3D12_SUBRESOURCE_TILING::default(); subresource_count as usize];
    let vtable = unsafe { &**(device_raw as *const *const ID3D12Device_Vtbl) };
    unsafe {
        (vtable.GetResourceTiling)(
            device_raw,
            resource_raw,
            &mut num_tiles,
            &mut packed,
            &mut shape,
            &mut fetched,
            0,
            tilings.as_mut_ptr(),
        );
    }
    if fetched != subresource_count {
        return Err(format!(
            "Direct3D 12 GetResourceTiling returned {fetched} subresource tilings, expected {subresource_count}"
        ));
    }
    let mips = u32::from(texture.mip_levels.max(1));
    let subresources = tilings
        .into_iter()
        .map(|tiling| TextureSubresourceTiles {
            start_tile: tiling.StartTileIndexInOverallResource,
            width: tiling.WidthInTiles,
            height: u32::from(tiling.HeightInTiles),
            depth: u32::from(tiling.DepthInTiles),
            packed: tiling.WidthInTiles == 0
                || tiling.HeightInTiles == 0
                || tiling.DepthInTiles == 0,
        })
        .collect();
    Ok(TextureTileLayout {
        total_tiles: num_tiles,
        packed_tiles: packed.NumTilesForPackedMips,
        packed_start: packed.StartTileIndexInOverallResource,
        mips,
        subresources,
    })
}

impl TextureTileLayout {
    pub fn from_resource(
        device: &ID3D12Device,
        resource: &windows::Win32::Graphics::Direct3D12::ID3D12Resource,
        desc: &ResourceDesc,
    ) -> Result<Self, String> {
        query_texture_tile_layout_raw(Interface::as_raw(device), Interface::as_raw(resource), desc)
    }

    pub fn subresource_count(&self) -> u32 {
        self.subresources.len() as u32
    }

    pub fn is_packed(&self, subresource: u32) -> bool {
        self.subresources
            .get(subresource as usize)
            .is_some_and(|tiling| tiling.packed)
    }

    pub fn packed_slice_start(&self, subresource: u32) -> Option<u32> {
        if !self.is_packed(subresource) {
            return None;
        }
        let slice = subresource / self.mips.max(1);
        self.packed_start
            .checked_add(slice.saturating_mul(self.packed_tiles))
    }

    pub fn standard_tiles(&self, subresource: u32) -> Option<(u32, u32)> {
        let tiling = self.subresources.get(subresource as usize)?;
        if tiling.packed {
            return None;
        }
        Some((tiling.start_tile, tiling.tile_count()))
    }

    pub fn region_tiles(&self, start: md::TileCoordinate, region: md::TileRegionSize) -> Vec<u32> {
        let Some(tiling) = self.subresources.get(start.subresource as usize) else {
            return Vec::new();
        };
        if tiling.packed {
            let Some(base) = self.packed_slice_start(start.subresource) else {
                return Vec::new();
            };
            let count = region.num_tiles;
            return (0..count)
                .map(|offset| base.saturating_add(start.x).saturating_add(offset))
                .filter(|tile| *tile < self.total_tiles)
                .collect();
        }
        if region.use_box {
            let mut tiles = Vec::new();
            for z in 0..u32::from(region.depth) {
                let tile_z = start.z.saturating_add(z);
                if tile_z >= tiling.depth {
                    break;
                }
                for y in 0..u32::from(region.height) {
                    let tile_y = start.y.saturating_add(y);
                    if tile_y >= tiling.height {
                        break;
                    }
                    for x in 0..region.width {
                        let tile_x = start.x.saturating_add(x);
                        if tile_x >= tiling.width {
                            break;
                        }
                        let tile = tiling
                            .start_tile
                            .saturating_add(tile_x)
                            .saturating_add(tiling.width.saturating_mul(tile_y))
                            .saturating_add(
                                tiling
                                    .width
                                    .saturating_mul(tiling.height)
                                    .saturating_mul(tile_z),
                            );
                        if tile < self.total_tiles {
                            tiles.push(tile);
                        }
                    }
                }
            }
            return tiles;
        }
        let local = if tiling.width == 0 || tiling.height == 0 {
            0
        } else {
            start
                .x
                .saturating_add(tiling.width.saturating_mul(start.y))
                .saturating_add(
                    tiling
                        .width
                        .saturating_mul(tiling.height)
                        .saturating_mul(start.z),
                )
        };
        let base = tiling.start_tile.saturating_add(local);
        (0..region.num_tiles)
            .map(|offset| base.saturating_add(offset))
            .filter(|tile| *tile < self.total_tiles)
            .collect()
    }

    pub fn tile_coordinate(&self, tile: u32) -> Result<D3D12_TILED_RESOURCE_COORDINATE, String> {
        if tile >= self.total_tiles {
            return Err(format!(
                "Direct3D 12 tile {tile} exceeds resource tile count {}",
                self.total_tiles
            ));
        }
        for (subresource, tiling) in self.subresources.iter().enumerate() {
            if tiling.packed {
                continue;
            }
            let count = tiling.tile_count();
            if tile < tiling.start_tile || tile >= tiling.start_tile.saturating_add(count) {
                continue;
            }
            let local = tile - tiling.start_tile;
            let x = local % tiling.width;
            let plane = local / tiling.width;
            let y = plane % tiling.height;
            let z = plane / tiling.height;
            return Ok(D3D12_TILED_RESOURCE_COORDINATE {
                X: x,
                Y: y,
                Z: z,
                Subresource: subresource as u32,
            });
        }
        Err(format!(
            "Direct3D 12 tile {tile} does not belong to a standard texture subresource"
        ))
    }
}

fn validate_mapped(layouts: &[TextureLayout], mapped: &[u8]) -> Result<(), String> {
    let mapped_len = mapped.len() as u64;
    for layout in layouts {
        let end = layout
            .offset
            .checked_add(layout.subresource_size()?)
            .ok_or_else(|| "Direct3D 12 texture mapped range overflow".to_owned())?;
        if end > mapped_len {
            return Err(format!(
                "Direct3D 12 texture mapped range {}..{} exceeds readback buffer {mapped_len}",
                layout.offset, end
            ));
        }
    }
    Ok(())
}

pub fn pack_canonical(mapped: &[u8], layouts: &[TextureLayout]) -> Result<Vec<u8>, String> {
    validate_mapped(layouts, mapped)?;
    let size = canonical_size(layouts)?;
    let mut output = Vec::with_capacity(usize::try_from(size).map_err(|_| {
        format!("Direct3D 12 texture canonical size {size} does not fit this host")
    })?);
    for layout in layouts {
        let row_size = usize::try_from(layout.row_size)
            .map_err(|_| "Direct3D 12 texture row size does not fit this host".to_owned())?;
        let row_pitch = usize::try_from(layout.row_pitch())
            .map_err(|_| "Direct3D 12 texture row pitch does not fit this host".to_owned())?;
        let depth = usize::try_from(layout.depth())
            .map_err(|_| "Direct3D 12 texture depth does not fit this host".to_owned())?;
        let num_rows = layout.num_rows as usize;
        let base = usize::try_from(layout.offset)
            .map_err(|_| "Direct3D 12 texture offset does not fit this host".to_owned())?;
        for slice in 0..depth {
            let slice_base = base + slice * num_rows * row_pitch;
            for row in 0..num_rows {
                let start = slice_base + row * row_pitch;
                output.extend_from_slice(&mapped[start..start + row_size]);
            }
        }
    }
    Ok(output)
}

pub fn unpack_canonical(
    data: &[u8],
    layouts: &[TextureLayout],
    total: u64,
) -> Result<Vec<u8>, String> {
    let canonical = canonical_size(layouts)?;
    if data.len() as u64 != canonical {
        return Err(format!(
            "texture content has {} bytes, expected {canonical}",
            data.len()
        ));
    }
    let total_usize = usize::try_from(total)
        .map_err(|_| format!("Direct3D 12 texture size {total} does not fit this host"))?;
    let mut output = vec![0u8; total_usize];
    let mut cursor = 0usize;
    for layout in layouts {
        let row_size = usize::try_from(layout.row_size)
            .map_err(|_| "Direct3D 12 texture row size does not fit this host".to_owned())?;
        let row_pitch = usize::try_from(layout.row_pitch())
            .map_err(|_| "Direct3D 12 texture row pitch does not fit this host".to_owned())?;
        let depth = usize::try_from(layout.depth())
            .map_err(|_| "Direct3D 12 texture depth does not fit this host".to_owned())?;
        let num_rows = layout.num_rows as usize;
        let base = usize::try_from(layout.offset)
            .map_err(|_| "Direct3D 12 texture offset does not fit this host".to_owned())?;
        for slice in 0..depth {
            let slice_base = base + slice * num_rows * row_pitch;
            for row in 0..num_rows {
                let start = slice_base + row * row_pitch;
                output[start..start + row_size].copy_from_slice(&data[cursor..cursor + row_size]);
                cursor += row_size;
            }
        }
    }
    Ok(output)
}
