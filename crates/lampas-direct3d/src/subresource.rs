use lampas_image::{ImageAspect, PixelFormat};
use lampas_model::ContentRange;
use lampas_model::direct3d::{Box3D, ResourceDesc, ResourceKind, TextureDimension};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SubresourceWriteLayout {
    pub aspect: ImageAspect,
    pub extent: [u32; 3],
    pub block: [u32; 3],
    pub element_bytes: u32,
    pub row_bytes: u32,
    pub rows: u32,
    pub depth: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WriteRegion {
    pub bounds: Option<Box3D>,
    pub block_origin: [u32; 3],
    pub row_bytes: u32,
    pub rows: u32,
    pub depth: u32,
}

pub struct CapturedWrite {
    pub bounds: Option<Box3D>,
    pub row_pitch: u32,
    pub depth_pitch: u32,
    pub data: Vec<u8>,
    pub region: WriteRegion,
}

fn align_up(value: u32, alignment: u32) -> Result<u32, String> {
    value
        .div_ceil(alignment)
        .checked_mul(alignment)
        .ok_or_else(|| "Direct3D 12 subresource box alignment overflow".to_owned())
}

fn texture_aspect(format: PixelFormat, plane: u32) -> Result<ImageAspect, String> {
    if let Some(count) = format.plane_count() {
        if plane >= count {
            return Err(format!(
                "Direct3D 12 format {format} has {count} planes, not plane {plane}"
            ));
        }
        return match plane {
            0 => Ok(ImageAspect::Plane0),
            1 => Ok(ImageAspect::Plane1),
            2 => Ok(ImageAspect::Plane2),
            _ => Err("Direct3D 12 plane index is out of range".to_owned()),
        };
    }
    if format.combines_depth_stencil() {
        return match plane {
            0 => Ok(ImageAspect::Depth),
            1 => Ok(ImageAspect::Stencil),
            _ => Err(format!(
                "Direct3D 12 depth-stencil format {format} has no plane {plane}"
            )),
        };
    }
    if plane != 0 {
        return Err(format!(
            "Direct3D 12 format {format} has one plane, not plane {plane}"
        ));
    }
    if format.aspect_layout(ImageAspect::Color).is_some() && !format.is_depth() {
        Ok(ImageAspect::Color)
    } else if format.aspect_layout(ImageAspect::Depth).is_some() {
        Ok(ImageAspect::Depth)
    } else if format.aspect_layout(ImageAspect::Stencil).is_some() {
        Ok(ImageAspect::Stencil)
    } else {
        Err(format!(
            "Direct3D 12 format {format} has no writable aspect"
        ))
    }
}

pub fn layout(desc: &ResourceDesc, subresource: u32) -> Result<SubresourceWriteLayout, String> {
    let ResourceKind::Texture(texture) = &desc.kind else {
        return Err("Direct3D 12 subresource write targets a buffer".to_owned());
    };
    if texture.sample_count > 1 {
        return Err(
            "Direct3D 12 WriteToSubresource does not support multisampled textures".to_owned(),
        );
    }
    let format = desc
        .pixel_format()
        .ok_or_else(|| "Direct3D 12 WriteToSubresource texture has no pixel format".to_owned())?;
    let mips = u32::from(texture.mip_levels.max(1));
    let planes = desc.plane_count();
    if !(1..=3).contains(&planes) {
        return Err(format!(
            "Direct3D 12 texture has unsupported plane count {planes}"
        ));
    }
    let width = u32::try_from(texture.width)
        .map_err(|_| "Direct3D 12 texture width exceeds u32".to_owned())?;
    let (mip, plane, base_depth) = match texture.dimension {
        TextureDimension::Texture3D => {
            if subresource >= mips {
                return Err(format!(
                    "Direct3D 12 subresource {subresource} is outside {mips} mips"
                ));
            }
            (
                subresource,
                0,
                u32::from(texture.depth_or_array_size.max(1)),
            )
        }
        TextureDimension::Texture1D | TextureDimension::Texture2D => {
            let layers = u32::from(texture.depth_or_array_size.max(1));
            let count = mips
                .checked_mul(layers)
                .and_then(|value| value.checked_mul(planes))
                .ok_or_else(|| "Direct3D 12 subresource count overflow".to_owned())?;
            if subresource >= count {
                return Err(format!(
                    "Direct3D 12 subresource {subresource} exceeds {count} subresources"
                ));
            }
            let mip = subresource % mips;
            let plane = subresource / (mips * layers);
            (mip, plane, 1)
        }
    };
    let aspect = texture_aspect(format, plane)?;
    let aspect_layout = format.aspect_layout(aspect).ok_or_else(|| {
        format!(
            "Direct3D 12 format {format} has no {} aspect",
            aspect.name()
        )
    })?;
    let base_extent = match texture.dimension {
        TextureDimension::Texture3D => [width, texture.height, base_depth],
        TextureDimension::Texture1D | TextureDimension::Texture2D => [width, texture.height, 1],
    };
    let geometry = aspect_layout.geometry(base_extent, mip);
    let compressed = format.is_compressed() && aspect == ImageAspect::Color;
    let (block, element_bytes) = if compressed {
        let block = format.block();
        (
            [block.width.max(1), block.height.max(1), block.depth.max(1)],
            block.bytes,
        )
    } else {
        ([1, 1, 1], aspect_layout.element_bytes)
    };
    if geometry.row_bytes == 0 || geometry.rows == 0 || geometry.slices == 0 {
        return Err(format!(
            "Direct3D 12 subresource {subresource} has an empty extent"
        ));
    }
    Ok(SubresourceWriteLayout {
        aspect,
        extent: geometry.copy_extent,
        block,
        element_bytes,
        row_bytes: geometry.row_bytes,
        rows: geometry.rows,
        depth: geometry.slices,
    })
}

pub fn content_size(desc: &ResourceDesc) -> Result<u64, String> {
    if desc.sample_count() > 1 {
        return Ok(crate::layout::msaa_layout(desc)?.total_bytes);
    }
    let count = desc.subresource_count();
    let mut total = 0u64;
    for subresource in 0..count {
        let layout = layout(desc, subresource)?;
        let len = u64::from(layout.row_bytes)
            .checked_mul(u64::from(layout.rows))
            .and_then(|value| value.checked_mul(u64::from(layout.depth)))
            .ok_or_else(|| "Direct3D 12 subresource size overflow".to_owned())?;
        total = total
            .checked_add(len)
            .ok_or_else(|| "Direct3D 12 texture size overflow".to_owned())?;
    }
    Ok(total)
}

pub fn content_ranges(desc: &ResourceDesc) -> Option<Vec<ContentRange>> {
    if !matches!(desc.kind, ResourceKind::Texture(_)) {
        return None;
    }
    if desc.sample_count() > 1 {
        let layout = crate::layout::msaa_layout(desc).ok()?;
        let ranges: Vec<ContentRange> = layout
            .slices
            .iter()
            .map(|slice| ContentRange::new(slice.offset, slice.padded_len))
            .collect();
        return (ranges.len() > 1).then_some(ranges);
    }
    let count = desc.subresource_count();
    if count <= 1 {
        return None;
    }
    let mut offset = 0u64;
    let mut ranges = Vec::with_capacity(count as usize);
    for subresource in 0..count {
        let layout = layout(desc, subresource).ok()?;
        let len = u64::from(layout.row_bytes)
            .checked_mul(u64::from(layout.rows))?
            .checked_mul(u64::from(layout.depth))?;
        if len == 0 {
            return None;
        }
        ranges.push(ContentRange::new(offset, len));
        offset = offset.checked_add(len)?;
    }
    Some(ranges)
}

impl SubresourceWriteLayout {
    pub fn region(&self, bounds: Option<&Box3D>) -> Result<Option<WriteRegion>, String> {
        let Some(bounds) = bounds else {
            return Ok(Some(WriteRegion {
                bounds: None,
                block_origin: [0, 0, 0],
                row_bytes: self.row_bytes,
                rows: self.rows,
                depth: self.depth,
            }));
        };
        if bounds.left >= bounds.right || bounds.top >= bounds.bottom || bounds.front >= bounds.back
        {
            return Ok(None);
        }
        let mut limits = [0u32; 3];
        for (index, value) in [
            (bounds.left, bounds.right),
            (bounds.top, bounds.bottom),
            (bounds.front, bounds.back),
        ]
        .into_iter()
        .enumerate()
        {
            let (low, high) = value;
            let block = self.block[index];
            if !low.is_multiple_of(block) || !high.is_multiple_of(block) {
                return Err(format!(
                    "Direct3D 12 WriteToSubresource box {low}..{high} is not aligned to {} block size {block}",
                    ["x", "y", "z"][index]
                ));
            }
            limits[index] = align_up(self.extent[index], block)?;
            if high > limits[index] {
                return Err(format!(
                    "Direct3D 12 WriteToSubresource received an invalid box {}..{} {}..{} {}..{} for extent {}x{}x{}",
                    bounds.left,
                    bounds.right,
                    bounds.top,
                    bounds.bottom,
                    bounds.front,
                    bounds.back,
                    self.extent[0],
                    self.extent[1],
                    self.extent[2]
                ));
            }
        }
        let blocks_x = (bounds.right - bounds.left) / self.block[0];
        let rows = (bounds.bottom - bounds.top) / self.block[1];
        let depth = (bounds.back - bounds.front) / self.block[2];
        if blocks_x == 0 || rows == 0 || depth == 0 {
            return Err("Direct3D 12 WriteToSubresource box is empty".to_owned());
        }
        let row_bytes = blocks_x
            .checked_mul(self.element_bytes)
            .ok_or_else(|| "Direct3D 12 WriteToSubresource row size overflow".to_owned())?;
        Ok(Some(WriteRegion {
            bounds: Some(*bounds),
            block_origin: [
                bounds.left / self.block[0],
                bounds.top / self.block[1],
                bounds.front / self.block[2],
            ],
            row_bytes,
            rows,
            depth,
        }))
    }

    pub fn apply_canonical(
        &self,
        region: &WriteRegion,
        data: &[u8],
        canonical: &mut [u8],
    ) -> Result<(), String> {
        let expected = u64::from(self.row_bytes)
            .checked_mul(u64::from(self.rows))
            .and_then(|bytes| bytes.checked_mul(u64::from(self.depth)))
            .ok_or_else(|| "Direct3D 12 subresource size overflow".to_owned())?;
        if canonical.len() as u64 != expected {
            return Err(format!(
                "Direct3D 12 subresource canonical content has {} bytes, expected {expected}",
                canonical.len()
            ));
        }
        let data_expected = u64::from(region.row_bytes)
            .checked_mul(u64::from(region.rows))
            .and_then(|bytes| bytes.checked_mul(u64::from(region.depth)))
            .ok_or_else(|| "Direct3D 12 WriteToSubresource data size overflow".to_owned())?;
        if data.len() as u64 != data_expected {
            return Err(format!(
                "Direct3D 12 WriteToSubresource has {} bytes, expected {data_expected}",
                data.len()
            ));
        }
        for slice in 0..region.depth {
            let target_slice = region.block_origin[2] + slice;
            if target_slice >= self.depth {
                return Err(
                    "Direct3D 12 WriteToSubresource slice escapes its subresource".to_owned(),
                );
            }
            for row in 0..region.rows {
                let target_row = region.block_origin[1] + row;
                if target_row >= self.rows {
                    return Err(
                        "Direct3D 12 WriteToSubresource row escapes its subresource".to_owned()
                    );
                }
                let column_bytes = region.block_origin[0]
                    .checked_mul(self.element_bytes)
                    .ok_or_else(|| "Direct3D 12 WriteToSubresource column overflow".to_owned())?;
                let column_end = column_bytes
                    .checked_add(region.row_bytes)
                    .ok_or_else(|| "Direct3D 12 WriteToSubresource column overflow".to_owned())?;
                if column_end > self.row_bytes {
                    return Err(
                        "Direct3D 12 WriteToSubresource column escapes its subresource".to_owned(),
                    );
                }
                let destination = ((u64::from(target_slice) * u64::from(self.rows)
                    + u64::from(target_row))
                    * u64::from(self.row_bytes)
                    + u64::from(column_bytes)) as usize;
                let source = ((u64::from(slice) * u64::from(region.rows) + u64::from(row))
                    * u64::from(region.row_bytes)) as usize;
                canonical[destination..destination + region.row_bytes as usize]
                    .copy_from_slice(&data[source..source + region.row_bytes as usize]);
            }
        }
        Ok(())
    }
}

impl WriteRegion {
    pub fn tight_row_pitch(&self) -> u32 {
        self.row_bytes
    }

    pub fn tight_depth_pitch(&self) -> Result<u32, String> {
        self.row_bytes
            .checked_mul(self.rows)
            .ok_or_else(|| "Direct3D 12 WriteToSubresource depth pitch overflow".to_owned())
    }

    pub fn data_bytes(&self) -> Result<u64, String> {
        let depth_pitch = self.tight_depth_pitch()?;
        u64::from(depth_pitch)
            .checked_mul(u64::from(self.depth))
            .ok_or_else(|| "Direct3D 12 WriteToSubresource data size overflow".to_owned())
    }

    pub fn source_pitches(&self, row_pitch: u32, depth_pitch: u32) -> Result<(u32, u32), String> {
        let row_pitch = if row_pitch == 0 {
            self.row_bytes
        } else if row_pitch < self.row_bytes {
            return Err(format!(
                "Direct3D 12 WriteToSubresource row pitch {row_pitch} is smaller than {}",
                self.row_bytes
            ));
        } else {
            row_pitch
        };
        let depth_pitch = if self.depth <= 1 {
            row_pitch
        } else {
            let minimum = row_pitch
                .checked_mul(self.rows)
                .ok_or_else(|| "Direct3D 12 WriteToSubresource depth pitch overflow".to_owned())?;
            if depth_pitch == 0 {
                minimum
            } else if depth_pitch < minimum {
                return Err(format!(
                    "Direct3D 12 WriteToSubresource depth pitch {depth_pitch} is smaller than {minimum}"
                ));
            } else {
                depth_pitch
            }
        };
        Ok((row_pitch, depth_pitch))
    }
}

pub fn capture_write(
    desc: &ResourceDesc,
    subresource: u32,
    bounds: Option<&Box3D>,
    source: *const std::ffi::c_void,
    row_pitch: u32,
    depth_pitch: u32,
) -> Result<Option<CapturedWrite>, String> {
    let layout = layout(desc, subresource)?;
    let Some(region) = layout.region(bounds)? else {
        return Ok(None);
    };
    if source.is_null() {
        return Err("Direct3D 12 WriteToSubresource received null source data".to_owned());
    }
    let (source_row_pitch, source_depth_pitch) = region.source_pitches(row_pitch, depth_pitch)?;
    let tight_row = region.tight_row_pitch();
    let tight_depth = region.tight_depth_pitch()?;
    let total = region.data_bytes()?;
    let total = usize::try_from(total).map_err(|_| {
        "Direct3D 12 WriteToSubresource data size does not fit this host".to_owned()
    })?;
    let source = source.cast::<u8>();
    let mut data = vec![0u8; total];
    for slice in 0..region.depth as usize {
        for row in 0..region.rows as usize {
            let source_offset =
                slice * source_depth_pitch as usize + row * source_row_pitch as usize;
            let destination = (slice * region.rows as usize + row) * region.row_bytes as usize;
            unsafe {
                std::ptr::copy_nonoverlapping(
                    source.add(source_offset),
                    data.as_mut_ptr().add(destination),
                    region.row_bytes as usize,
                );
            }
        }
    }
    Ok(Some(CapturedWrite {
        bounds: region.bounds,
        row_pitch: tight_row,
        depth_pitch: tight_depth,
        data,
        region,
    }))
}

pub fn validate_write(
    desc: &ResourceDesc,
    subresource: u32,
    destination_box: Option<&Box3D>,
    row_pitch: u32,
    depth_pitch: u32,
    data: &[u8],
) -> Result<(), String> {
    let layout = layout(desc, subresource)?;
    let region = layout
        .region(destination_box)?
        .ok_or_else(|| "Direct3D 12 WriteToSubresource box is empty".to_owned())?;
    let expected_row = region.tight_row_pitch();
    if row_pitch != expected_row {
        return Err(format!(
            "Direct3D 12 WriteToSubresource row pitch {row_pitch} does not match tight pitch {expected_row}"
        ));
    }
    let expected_depth = region.tight_depth_pitch()?;
    if depth_pitch != expected_depth {
        return Err(format!(
            "Direct3D 12 WriteToSubresource depth pitch {depth_pitch} does not match tight pitch {expected_depth}"
        ));
    }
    let expected_bytes = region.data_bytes()?;
    if data.len() as u64 != expected_bytes {
        return Err(format!(
            "Direct3D 12 WriteToSubresource carries {} bytes, expected {expected_bytes}",
            data.len()
        ));
    }
    Ok(())
}

pub fn mapped_swizzle_region(
    desc: &ResourceDesc,
    subresource: u32,
    destination_box: Option<&Box3D>,
    data: &[u8],
    shadow: &mut [u8],
) -> Result<(), String> {
    let layout = layout(desc, subresource)?;
    let region = layout
        .region(destination_box)?
        .ok_or_else(|| "Direct3D 12 WriteToSubresource box is empty".to_owned())?;
    layout.apply_canonical(&region, data, shadow)
}

#[cfg(test)]
mod tests {
    use super::*;
    use lampas_model::direct3d::{ResourcePlacement, TextureDesc};

    fn desc(format: u32, width: u64, height: u32, depth_or_array: u16, mips: u16) -> ResourceDesc {
        ResourceDesc {
            name: String::new(),
            heap: lampas_model::direct3d::HeapType::Default,
            heap_flags: 0,
            alignment: 0,
            flags: 0,
            initial_state: 0,
            initial_layout: None,
            castable_formats: Vec::new(),
            clear: None,
            kind: ResourceKind::Texture(TextureDesc {
                dimension: TextureDimension::Texture2D,
                width,
                height,
                depth_or_array_size: depth_or_array,
                mip_levels: mips,
                format,
                sample_count: 1,
                sample_quality: 0,
                layout: 0,
                layout_guid: None,
                sampler_feedback_mip_region: [0, 0, 0],
            }),
            placement: ResourcePlacement::Committed,
        }
    }

    #[test]
    fn content_ranges_cover_texture_subresources() {
        let ranges = content_ranges(&desc(28, 16, 16, 1, 3)).unwrap();
        assert_eq!(ranges.len(), 3);
        assert_eq!(
            ranges.iter().map(|range| range.len).collect::<Vec<_>>(),
            vec![1024, 256, 64]
        );
        assert_eq!(
            ranges.iter().map(|range| range.offset).collect::<Vec<_>>(),
            vec![0, 1024, 1280]
        );
        assert!(content_ranges(&desc(28, 16, 16, 1, 1)).is_none());
    }

    #[test]
    fn layouts_cover_block_planar_and_depth_stencil_planes() {
        let block = layout(&desc(71, 9, 7, 1, 2), 0).unwrap();
        assert_eq!(block.block, [4, 4, 1]);
        assert_eq!(block.extent, [9, 7, 1]);
        assert_eq!(block.row_bytes, 3 * 8);
        assert_eq!(block.rows, 2);
        let region = block
            .region(Some(&Box3D {
                left: 4,
                top: 0,
                front: 0,
                right: 8,
                bottom: 4,
                back: 1,
            }))
            .unwrap()
            .unwrap();
        assert_eq!(region.row_bytes, 8);
        assert_eq!(region.rows, 1);
        let error = block.region(Some(&Box3D {
            left: 0,
            top: 0,
            front: 0,
            right: 5,
            bottom: 4,
            back: 1,
        }));
        assert!(error.unwrap_err().contains("not aligned"));

        let nv12 = desc(103, 8, 8, 1, 1);
        assert_eq!(layout(&nv12, 0).unwrap().aspect, ImageAspect::Plane0);
        let chroma = layout(&nv12, 1).unwrap();
        assert_eq!(chroma.aspect, ImageAspect::Plane1);
        assert_eq!(chroma.extent, [4, 4, 1]);
        assert_eq!(chroma.row_bytes, 8);
        assert_eq!(chroma.rows, 4);
        assert!(layout(&nv12, 2).is_err());

        let depth = desc(45, 8, 4, 2, 2);
        let plane = layout(&depth, 4).unwrap();
        assert_eq!(plane.aspect, ImageAspect::Stencil);
        assert_eq!(plane.element_bytes, 1);
        let depth_plane = layout(&depth, 3).unwrap();
        assert_eq!(depth_plane.aspect, ImageAspect::Depth);
        assert_eq!(depth_plane.element_bytes, 4);
        assert!(layout(&depth, 8).is_err());
    }

    #[test]
    fn regions_apply_to_canonical_content_and_reject_bad_pitches() {
        let desc = desc(71, 9, 7, 1, 1);
        let layout = layout(&desc, 0).unwrap();
        let region = layout
            .region(Some(&Box3D {
                left: 4,
                top: 0,
                front: 0,
                right: 8,
                bottom: 4,
                back: 1,
            }))
            .unwrap()
            .unwrap();
        let mut canonical = vec![0u8; layout.row_bytes as usize * layout.rows as usize];
        let data = vec![7u8; region.row_bytes as usize];
        layout
            .apply_canonical(&region, &data, &mut canonical)
            .unwrap();
        assert!(canonical[..8].iter().all(|byte| *byte == 0));
        assert!(canonical[8..16].iter().all(|byte| *byte == 7));
        assert!(validate_write(&desc, 0, region.bounds.as_ref(), 8, 8, &data).is_ok());
        assert!(validate_write(&desc, 0, region.bounds.as_ref(), 16, 16, &data).is_err());
        assert!(validate_write(&desc, 0, region.bounds.as_ref(), 8, 8, &data[..4]).is_err());
    }
}
