use lampas_image::PixelFormat;
use lampas_model::direct3d::{
    HeapDesc, HeapType, ResourceClear, ResourceDesc, ResourceKind, ResourcePlacement, TextureDesc,
    TextureDimension,
};
use windows::Win32::Graphics::Direct3D12::{
    D3D12_CLEAR_VALUE, D3D12_CLEAR_VALUE_0, D3D12_CPU_PAGE_PROPERTY,
    D3D12_CPU_PAGE_PROPERTY_UNKNOWN, D3D12_HEAP_DESC, D3D12_HEAP_FLAGS, D3D12_HEAP_PROPERTIES,
    D3D12_HEAP_TYPE, D3D12_HEAP_TYPE_CUSTOM, D3D12_HEAP_TYPE_DEFAULT, D3D12_HEAP_TYPE_GPU_UPLOAD,
    D3D12_HEAP_TYPE_READBACK, D3D12_HEAP_TYPE_UPLOAD, D3D12_MEMORY_POOL, D3D12_MEMORY_POOL_UNKNOWN,
    D3D12_MIP_REGION, D3D12_RESOURCE_DESC, D3D12_RESOURCE_DESC1, D3D12_RESOURCE_DIMENSION_BUFFER,
    D3D12_RESOURCE_DIMENSION_TEXTURE1D, D3D12_RESOURCE_DIMENSION_TEXTURE2D,
    D3D12_RESOURCE_DIMENSION_TEXTURE3D, D3D12_RESOURCE_FLAGS, D3D12_RESOURCE_STATE_COMMON,
    D3D12_RESOURCE_STATES, D3D12_TEXTURE_LAYOUT, D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
    D3D12_TEXTURE_LAYOUT_UNKNOWN,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT, DXGI_FORMAT_UNKNOWN, DXGI_SAMPLE_DESC};

pub fn heap_from_properties(properties: &D3D12_HEAP_PROPERTIES) -> Result<HeapType, String> {
    if properties.Type == D3D12_HEAP_TYPE_DEFAULT {
        Ok(HeapType::Default)
    } else if properties.Type == D3D12_HEAP_TYPE_UPLOAD {
        Ok(HeapType::Upload)
    } else if properties.Type == D3D12_HEAP_TYPE_READBACK {
        Ok(HeapType::Readback)
    } else if properties.Type == D3D12_HEAP_TYPE_CUSTOM {
        Ok(HeapType::Custom {
            cpu_page_property: properties.CPUPageProperty.0 as u32,
            memory_pool: properties.MemoryPoolPreference.0 as u32,
        })
    } else if properties.Type == D3D12_HEAP_TYPE_GPU_UPLOAD {
        Ok(HeapType::GpuUpload)
    } else {
        Err(format!(
            "the captured program used Direct3D 12 heap type {}, which this capture cannot record",
            properties.Type.0
        ))
    }
}

pub fn heap_to_windows(heap: HeapType) -> D3D12_HEAP_TYPE {
    match heap {
        HeapType::Default => D3D12_HEAP_TYPE_DEFAULT,
        HeapType::Upload => D3D12_HEAP_TYPE_UPLOAD,
        HeapType::Readback => D3D12_HEAP_TYPE_READBACK,
        HeapType::Custom { .. } => D3D12_HEAP_TYPE_CUSTOM,
        HeapType::GpuUpload => D3D12_HEAP_TYPE_GPU_UPLOAD,
    }
}

pub fn heap_properties(heap: HeapType) -> D3D12_HEAP_PROPERTIES {
    let (heap_type, cpu_page_property, memory_pool) = match heap {
        HeapType::Default => (
            D3D12_HEAP_TYPE_DEFAULT.0 as u32,
            D3D12_CPU_PAGE_PROPERTY_UNKNOWN.0 as u32,
            D3D12_MEMORY_POOL_UNKNOWN.0 as u32,
        ),
        HeapType::Upload => (
            D3D12_HEAP_TYPE_UPLOAD.0 as u32,
            D3D12_CPU_PAGE_PROPERTY_UNKNOWN.0 as u32,
            D3D12_MEMORY_POOL_UNKNOWN.0 as u32,
        ),
        HeapType::Readback => (
            D3D12_HEAP_TYPE_READBACK.0 as u32,
            D3D12_CPU_PAGE_PROPERTY_UNKNOWN.0 as u32,
            D3D12_MEMORY_POOL_UNKNOWN.0 as u32,
        ),
        HeapType::Custom {
            cpu_page_property,
            memory_pool,
        } => (
            D3D12_HEAP_TYPE_CUSTOM.0 as u32,
            cpu_page_property,
            memory_pool,
        ),
        HeapType::GpuUpload => (
            D3D12_HEAP_TYPE_GPU_UPLOAD.0 as u32,
            D3D12_CPU_PAGE_PROPERTY_UNKNOWN.0 as u32,
            D3D12_MEMORY_POOL_UNKNOWN.0 as u32,
        ),
    };
    heap_properties_from_desc(&HeapDesc {
        size: 0,
        heap_type,
        cpu_page_property,
        memory_pool,
        creation_node_mask: 1,
        visible_node_mask: 1,
        alignment: 0,
        flags: 0,
    })
}

pub fn heap_properties_from_desc(heap: &HeapDesc) -> D3D12_HEAP_PROPERTIES {
    D3D12_HEAP_PROPERTIES {
        Type: D3D12_HEAP_TYPE(heap.heap_type as i32),
        CPUPageProperty: D3D12_CPU_PAGE_PROPERTY(heap.cpu_page_property as i32),
        MemoryPoolPreference: D3D12_MEMORY_POOL(heap.memory_pool as i32),
        CreationNodeMask: heap.creation_node_mask,
        VisibleNodeMask: heap.visible_node_mask,
    }
}

pub fn heap_desc_from_windows(desc: &D3D12_HEAP_DESC) -> HeapDesc {
    HeapDesc {
        size: desc.SizeInBytes,
        heap_type: desc.Properties.Type.0 as u32,
        cpu_page_property: desc.Properties.CPUPageProperty.0 as u32,
        memory_pool: desc.Properties.MemoryPoolPreference.0 as u32,
        creation_node_mask: desc.Properties.CreationNodeMask,
        visible_node_mask: desc.Properties.VisibleNodeMask,
        alignment: desc.Alignment,
        flags: desc.Flags.0 as u32,
    }
}

pub fn heap_desc_to_windows(desc: &HeapDesc) -> D3D12_HEAP_DESC {
    D3D12_HEAP_DESC {
        SizeInBytes: desc.size,
        Properties: heap_properties_from_desc(desc),
        Alignment: desc.alignment,
        Flags: D3D12_HEAP_FLAGS(desc.flags as i32),
    }
}

pub fn resource_from_windows(
    desc: &D3D12_RESOURCE_DESC,
    properties: &D3D12_HEAP_PROPERTIES,
    heap_flags: D3D12_HEAP_FLAGS,
    initial_state: D3D12_RESOURCE_STATES,
    clear: Option<&D3D12_CLEAR_VALUE>,
    placement: ResourcePlacement,
) -> Result<ResourceDesc, String> {
    let desc2 = crate::windows::agility::resource_desc2_from_windows(desc);
    resource_from_windows2(
        &desc2,
        properties,
        heap_flags,
        initial_state,
        clear,
        placement,
    )
}

pub fn resource_from_windows1(
    desc: &D3D12_RESOURCE_DESC1,
    properties: &D3D12_HEAP_PROPERTIES,
    heap_flags: D3D12_HEAP_FLAGS,
    initial_state: D3D12_RESOURCE_STATES,
    clear: Option<&D3D12_CLEAR_VALUE>,
    placement: ResourcePlacement,
) -> Result<ResourceDesc, String> {
    let region = desc.SamplerFeedbackMipRegion;
    let desc2 = crate::windows::agility::ResourceDesc2 {
        dimension: desc.Dimension.0,
        alignment: desc.Alignment,
        width: desc.Width,
        height: desc.Height,
        depth_or_array_size: desc.DepthOrArraySize,
        mip_levels: desc.MipLevels,
        format: desc.Format.0,
        sample_count: desc.SampleDesc.Count,
        sample_quality: desc.SampleDesc.Quality,
        layout: desc.Layout.0,
        flags: desc.Flags.0,
        sampler_feedback_mip_region: crate::windows::agility::MipRegion {
            width: region.Width,
            height: region.Height,
            depth: region.Depth,
        },
        layout_guid: windows::core::GUID::default(),
    };
    resource_from_windows2(
        &desc2,
        properties,
        heap_flags,
        initial_state,
        clear,
        placement,
    )
}

pub fn resource_from_windows2(
    desc: &crate::windows::agility::ResourceDesc2,
    properties: &D3D12_HEAP_PROPERTIES,
    heap_flags: D3D12_HEAP_FLAGS,
    initial_state: D3D12_RESOURCE_STATES,
    clear: Option<&D3D12_CLEAR_VALUE>,
    placement: ResourcePlacement,
) -> Result<ResourceDesc, String> {
    let windows = crate::windows::agility::resource_desc2_to_windows(desc);
    let heap = heap_from_properties(properties)?;
    let kind = if windows.Dimension == D3D12_RESOURCE_DIMENSION_BUFFER {
        ResourceKind::Buffer {
            size: windows.Width,
        }
    } else {
        let dimension = if windows.Dimension == D3D12_RESOURCE_DIMENSION_TEXTURE1D {
            TextureDimension::Texture1D
        } else if windows.Dimension == D3D12_RESOURCE_DIMENSION_TEXTURE2D {
            TextureDimension::Texture2D
        } else if windows.Dimension == D3D12_RESOURCE_DIMENSION_TEXTURE3D {
            TextureDimension::Texture3D
        } else {
            return Err(format!(
                "the captured program created a Direct3D 12 resource dimension {} that this capture cannot record",
                windows.Dimension.0
            ));
        };
        let layout = windows.Layout.0 as u32;
        if !heap.is_device_local()
            && !(layout == lampas_model::direct3d::TEXTURE_LAYOUT_64KB_STANDARD_SWIZZLE
                && heap.is_cpu_accessible())
        {
            return Err(
                "the captured program created a Direct3D 12 texture in a non-default heap, which this capture cannot record"
                    .to_owned(),
            );
        }
        let layout_guid = if layout == lampas_model::direct3d::TEXTURE_LAYOUT_GUID {
            let guid = crate::windows::agility::guid_to_model(desc.layout_guid);
            if guid == [0u8; 16] {
                return Err("the captured program created a Direct3D 12 texture with a null GUID texture layout".to_owned());
            }
            Some(guid)
        } else if windows.Layout != D3D12_TEXTURE_LAYOUT_UNKNOWN
            && windows.Layout != D3D12_TEXTURE_LAYOUT_ROW_MAJOR
            && layout != lampas_model::direct3d::TEXTURE_LAYOUT_64KB_UNDEFINED_SWIZZLE
            && layout != lampas_model::direct3d::TEXTURE_LAYOUT_64KB_STANDARD_SWIZZLE
        {
            return Err(format!(
                "the captured program created a Direct3D 12 texture with layout {}, which this capture cannot copy",
                windows.Layout.0
            ));
        } else {
            if crate::windows::agility::guid_to_model(desc.layout_guid) != [0u8; 16] {
                return Err(
                    "the captured program created a Direct3D 12 texture with a layout GUID but without the GUID texture layout"
                        .to_owned(),
                );
            }
            None
        };
        let format = windows.Format.0 as u32;
        PixelFormat::from_dxgi_code(format).ok_or_else(|| {
            format!(
                "the captured program created a Direct3D 12 texture with unknown DXGI format {format}"
            )
        })?;
        ResourceKind::Texture(TextureDesc {
            dimension,
            width: windows.Width,
            height: windows.Height,
            depth_or_array_size: windows.DepthOrArraySize,
            mip_levels: windows.MipLevels,
            format,
            sample_count: windows.SampleDesc.Count,
            sample_quality: windows.SampleDesc.Quality,
            layout,
            layout_guid,
            sampler_feedback_mip_region: [
                desc.sampler_feedback_mip_region.width,
                desc.sampler_feedback_mip_region.height,
                desc.sampler_feedback_mip_region.depth,
            ],
        })
    };
    let clear = clear.map(clear_from_windows);
    let initial_state = if windows.Dimension == D3D12_RESOURCE_DIMENSION_BUFFER
        && windows.Flags.0 as u32
            & lampas_model::direct3d::RESOURCE_FLAG_RAYTRACING_ACCELERATION_STRUCTURE
            == 0
    {
        D3D12_RESOURCE_STATE_COMMON.0 as u32
    } else {
        initial_state.0 as u32
    };
    Ok(ResourceDesc {
        name: String::new(),
        heap,
        heap_flags: heap_flags.0 as u32,
        alignment: windows.Alignment,
        flags: windows.Flags.0 as u32,
        initial_state,
        initial_layout: None,
        castable_formats: Vec::new(),
        clear,
        kind,
        placement,
    })
}

pub fn resource_from_heap_placement(
    desc: &D3D12_RESOURCE_DESC,
    heap: &HeapDesc,
    heap_flags: D3D12_HEAP_FLAGS,
    initial_state: D3D12_RESOURCE_STATES,
    clear: Option<&D3D12_CLEAR_VALUE>,
    placement: ResourcePlacement,
) -> Result<ResourceDesc, String> {
    let properties = heap_properties_from_desc(heap);
    resource_from_windows(
        desc,
        &properties,
        heap_flags,
        initial_state,
        clear,
        placement,
    )
}

pub fn resource_from_heap_placement1(
    desc: &D3D12_RESOURCE_DESC1,
    heap: &HeapDesc,
    heap_flags: D3D12_HEAP_FLAGS,
    initial_state: D3D12_RESOURCE_STATES,
    clear: Option<&D3D12_CLEAR_VALUE>,
    placement: ResourcePlacement,
) -> Result<ResourceDesc, String> {
    let properties = heap_properties_from_desc(heap);
    resource_from_windows1(
        desc,
        &properties,
        heap_flags,
        initial_state,
        clear,
        placement,
    )
}

pub fn resource_from_heap_placement2(
    desc: &crate::windows::agility::ResourceDesc2,
    heap: &HeapDesc,
    heap_flags: D3D12_HEAP_FLAGS,
    initial_state: D3D12_RESOURCE_STATES,
    clear: Option<&D3D12_CLEAR_VALUE>,
    placement: ResourcePlacement,
) -> Result<ResourceDesc, String> {
    let properties = heap_properties_from_desc(heap);
    resource_from_windows2(
        desc,
        &properties,
        heap_flags,
        initial_state,
        clear,
        placement,
    )
}

pub fn resource_to_windows(desc: &ResourceDesc) -> D3D12_RESOURCE_DESC {
    match &desc.kind {
        ResourceKind::Buffer { size } => D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
            Alignment: desc.alignment,
            Width: *size,
            Height: 1,
            DepthOrArraySize: 1,
            MipLevels: 1,
            Format: DXGI_FORMAT_UNKNOWN,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
            Flags: D3D12_RESOURCE_FLAGS(desc.flags as i32),
        },
        ResourceKind::Texture(texture) => D3D12_RESOURCE_DESC {
            Dimension: match texture.dimension {
                TextureDimension::Texture1D => D3D12_RESOURCE_DIMENSION_TEXTURE1D,
                TextureDimension::Texture2D => D3D12_RESOURCE_DIMENSION_TEXTURE2D,
                TextureDimension::Texture3D => D3D12_RESOURCE_DIMENSION_TEXTURE3D,
            },
            Alignment: desc.alignment,
            Width: texture.width,
            Height: texture.height,
            DepthOrArraySize: texture.depth_or_array_size,
            MipLevels: texture.mip_levels,
            Format: DXGI_FORMAT(texture.format as i32),
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: texture.sample_count,
                Quality: texture.sample_quality,
            },
            Layout: D3D12_TEXTURE_LAYOUT(texture.layout as i32),
            Flags: D3D12_RESOURCE_FLAGS(desc.flags as i32),
        },
    }
}

pub fn resource_to_windows1(desc: &ResourceDesc) -> D3D12_RESOURCE_DESC1 {
    let base = resource_to_windows(desc);
    let region = match &desc.kind {
        ResourceKind::Texture(texture) => texture.sampler_feedback_mip_region,
        ResourceKind::Buffer { .. } => [0, 0, 0],
    };
    D3D12_RESOURCE_DESC1 {
        Dimension: base.Dimension,
        Alignment: base.Alignment,
        Width: base.Width,
        Height: base.Height,
        DepthOrArraySize: base.DepthOrArraySize,
        MipLevels: base.MipLevels,
        Format: base.Format,
        SampleDesc: base.SampleDesc,
        Layout: base.Layout,
        Flags: base.Flags,
        SamplerFeedbackMipRegion: D3D12_MIP_REGION {
            Width: region[0],
            Height: region[1],
            Depth: region[2],
        },
    }
}

pub fn resource_to_windows2(desc: &ResourceDesc) -> crate::windows::agility::ResourceDesc2 {
    let base = resource_to_windows(desc);
    let layout_guid = match &desc.kind {
        ResourceKind::Texture(texture) => texture
            .guid_layout()
            .map(crate::windows::agility::guid_from_model)
            .unwrap_or_default(),
        ResourceKind::Buffer { .. } => windows::core::GUID::default(),
    };
    let region = match &desc.kind {
        ResourceKind::Texture(texture) => texture.sampler_feedback_mip_region,
        ResourceKind::Buffer { .. } => [0, 0, 0],
    };
    crate::windows::agility::ResourceDesc2 {
        dimension: base.Dimension.0,
        alignment: base.Alignment,
        width: base.Width,
        height: base.Height,
        depth_or_array_size: base.DepthOrArraySize,
        mip_levels: base.MipLevels,
        format: base.Format.0,
        sample_count: base.SampleDesc.Count,
        sample_quality: base.SampleDesc.Quality,
        layout: base.Layout.0,
        flags: base.Flags.0,
        sampler_feedback_mip_region: crate::windows::agility::MipRegion {
            width: region[0],
            height: region[1],
            depth: region[2],
        },
        layout_guid,
    }
}

pub fn is_depth_format(format: u32) -> bool {
    matches!(format, 19 | 20 | 40 | 44 | 45 | 53 | 55)
}

pub fn clear_from_windows(clear: &D3D12_CLEAR_VALUE) -> ResourceClear {
    let format = clear.Format.0 as u32;
    if is_depth_format(format) {
        let value = unsafe { clear.Anonymous.DepthStencil };
        ResourceClear::DepthStencil {
            format,
            depth: value.Depth,
            stencil: value.Stencil,
        }
    } else {
        let value = unsafe { clear.Anonymous.Color };
        ResourceClear::Color { format, value }
    }
}

pub fn clear_to_windows(clear: ResourceClear) -> D3D12_CLEAR_VALUE {
    match clear {
        ResourceClear::Color { format, value } => D3D12_CLEAR_VALUE {
            Format: DXGI_FORMAT(format as i32),
            Anonymous: D3D12_CLEAR_VALUE_0 { Color: value },
        },
        ResourceClear::DepthStencil {
            format,
            depth,
            stencil,
        } => D3D12_CLEAR_VALUE {
            Format: DXGI_FORMAT(format as i32),
            Anonymous: D3D12_CLEAR_VALUE_0 {
                DepthStencil: windows::Win32::Graphics::Direct3D12::D3D12_DEPTH_STENCIL_VALUE {
                    Depth: depth,
                    Stencil: stencil,
                },
            },
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texture_desc(region: [u32; 3]) -> ResourceDesc {
        ResourceDesc {
            name: String::new(),
            heap: HeapType::Default,
            heap_flags: 0,
            alignment: 0,
            flags: 0,
            initial_state: 0,
            initial_layout: None,
            castable_formats: Vec::new(),
            clear: None,
            kind: ResourceKind::Texture(TextureDesc {
                dimension: TextureDimension::Texture2D,
                width: 64,
                height: 32,
                depth_or_array_size: 1,
                mip_levels: 1,
                format: 28,
                sample_count: 1,
                sample_quality: 0,
                layout: 0,
                layout_guid: None,
                sampler_feedback_mip_region: region,
            }),
            placement: ResourcePlacement::Committed,
        }
    }

    #[test]
    fn custom_heap_properties_round_trip() {
        let custom = HeapType::Custom {
            cpu_page_property: 2,
            memory_pool: 1,
        };
        let properties = heap_properties(custom);
        assert_eq!(properties.Type, D3D12_HEAP_TYPE_CUSTOM);
        assert_eq!(properties.CPUPageProperty.0, 2);
        assert_eq!(properties.MemoryPoolPreference.0, 1);
        assert_eq!(heap_from_properties(&properties).unwrap(), custom);
        assert!(custom.is_cpu_accessible());
        assert!(custom.is_cpu_write_combine());
        let device_local = HeapType::Custom {
            cpu_page_property: 1,
            memory_pool: 2,
        };
        assert!(device_local.is_device_local());
        assert!(!device_local.is_cpu_accessible());
        let desc = resource_to_windows(&texture_desc([0, 0, 0]));
        let parsed = resource_from_windows(
            &desc,
            &heap_properties(device_local),
            D3D12_HEAP_FLAGS(0),
            D3D12_RESOURCE_STATE_COMMON,
            None,
            ResourcePlacement::Committed,
        )
        .unwrap();
        assert_eq!(parsed.heap, device_local);
    }

    #[test]
    fn opaque_64kb_texture_layout_survives_windows_descriptor_conversions() {
        let mut desc = texture_desc([0, 0, 0]);
        if let ResourceKind::Texture(texture) = &mut desc.kind {
            texture.layout = 2;
        }
        let windows = resource_to_windows(&desc);
        assert_eq!(windows.Layout.0, 2);
        let parsed = resource_from_windows(
            &windows,
            &heap_properties(HeapType::Default),
            D3D12_HEAP_FLAGS(0),
            D3D12_RESOURCE_STATE_COMMON,
            None,
            ResourcePlacement::Committed,
        )
        .unwrap();
        assert_eq!(parsed, desc);
    }

    #[test]
    fn standard_swizzle_layout_survives_windows_descriptors_and_accepts_cpu_heaps() {
        let mut desc = texture_desc([0, 0, 0]);
        if let ResourceKind::Texture(texture) = &mut desc.kind {
            texture.layout = lampas_model::direct3d::TEXTURE_LAYOUT_64KB_STANDARD_SWIZZLE;
        }
        let windows = resource_to_windows(&desc);
        assert_eq!(
            windows.Layout.0,
            lampas_model::direct3d::TEXTURE_LAYOUT_64KB_STANDARD_SWIZZLE as i32
        );
        let parsed = resource_from_windows(
            &windows,
            &heap_properties(HeapType::Default),
            D3D12_HEAP_FLAGS(0),
            D3D12_RESOURCE_STATE_COMMON,
            None,
            ResourcePlacement::Committed,
        )
        .unwrap();
        assert_eq!(parsed, desc);
        let cpu_heap = HeapType::Custom {
            cpu_page_property: 2,
            memory_pool: 1,
        };
        let parsed = resource_from_windows(
            &windows,
            &heap_properties(cpu_heap),
            D3D12_HEAP_FLAGS(0),
            D3D12_RESOURCE_STATE_COMMON,
            None,
            ResourcePlacement::Committed,
        )
        .unwrap();
        assert_eq!(parsed.heap, cpu_heap);
        if let ResourceKind::Texture(texture) = &mut desc.kind {
            texture.layout = 0;
        }
        let windows = resource_to_windows(&desc);
        assert!(
            resource_from_windows(
                &windows,
                &heap_properties(cpu_heap),
                D3D12_HEAP_FLAGS(0),
                D3D12_RESOURCE_STATE_COMMON,
                None,
                ResourcePlacement::Committed,
            )
            .is_err()
        );
    }

    #[test]
    fn sampler_feedback_mip_region_survives_windows_descriptor_conversions() {
        let desc = texture_desc([2, 4, 1]);
        let desc1 = resource_to_windows1(&desc);
        assert_eq!(desc1.SamplerFeedbackMipRegion.Width, 2);
        assert_eq!(desc1.SamplerFeedbackMipRegion.Height, 4);
        assert_eq!(desc1.SamplerFeedbackMipRegion.Depth, 1);
        let properties = heap_properties(HeapType::Default);
        let parsed = resource_from_windows1(
            &desc1,
            &properties,
            D3D12_HEAP_FLAGS(0),
            D3D12_RESOURCE_STATE_COMMON,
            None,
            ResourcePlacement::Committed,
        )
        .unwrap();
        assert_eq!(parsed, desc);
        let desc2 = resource_to_windows2(&desc);
        assert_eq!(desc2.sampler_feedback_mip_region.width, 2);
        assert_eq!(desc2.sampler_feedback_mip_region.height, 4);
        assert_eq!(desc2.sampler_feedback_mip_region.depth, 1);
        let parsed2 = resource_from_windows2(
            &desc2,
            &properties,
            D3D12_HEAP_FLAGS(0),
            D3D12_RESOURCE_STATE_COMMON,
            None,
            ResourcePlacement::Committed,
        )
        .unwrap();
        assert_eq!(parsed2, desc);
        let legacy = texture_desc([0, 0, 0]);
        let legacy_windows = resource_to_windows(&legacy);
        let legacy_parsed = resource_from_windows(
            &legacy_windows,
            &properties,
            D3D12_HEAP_FLAGS(0),
            D3D12_RESOURCE_STATE_COMMON,
            None,
            ResourcePlacement::Committed,
        )
        .unwrap();
        assert_eq!(legacy_parsed, legacy);
    }
}
