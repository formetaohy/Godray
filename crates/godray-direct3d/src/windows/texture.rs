use godray_model::direct3d::ResourceDesc;
use windows::Win32::Graphics::Direct3D12::{D3D12_PLACED_SUBRESOURCE_FOOTPRINT, ID3D12Device};
use windows::core::Interface;

use crate::windows::agility;
use crate::windows::translate::resource::{resource_to_windows, resource_to_windows2};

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
        godray_model::direct3d::ResourceKind::Texture(texture) => texture.guid_layout().is_some(),
        godray_model::direct3d::ResourceKind::Buffer { .. } => false,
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
        if let godray_model::direct3d::ResourceKind::Texture(texture) = &desc.kind
            && let Some(format) = copy_format(desc, texture.format)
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

fn copy_format(desc: &ResourceDesc, format: u32) -> Option<u32> {
    if !matches!(
        format,
        1 | 5
            | 9
            | 15
            | 19
            | 23
            | 27
            | 33
            | 39
            | 44
            | 48
            | 53
            | 60
            | 70
            | 73
            | 76
            | 79
            | 82
            | 90
            | 92
            | 94
            | 97
    ) {
        return None;
    }
    if let Some(format) = desc.castable_formats.first().copied() {
        return Some(format);
    }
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
        _ => format,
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
