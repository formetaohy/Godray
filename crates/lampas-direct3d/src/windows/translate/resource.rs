use lampas_image::PixelFormat;
use lampas_model::direct3d::{
    HeapType, ResourceClear, ResourceDesc, ResourceKind, TextureDesc, TextureDimension,
};
use windows::Win32::Graphics::Direct3D12::{
    D3D12_CLEAR_VALUE, D3D12_CLEAR_VALUE_0, D3D12_CPU_PAGE_PROPERTY_UNKNOWN, D3D12_HEAP_FLAGS,
    D3D12_HEAP_PROPERTIES, D3D12_HEAP_TYPE, D3D12_HEAP_TYPE_DEFAULT, D3D12_HEAP_TYPE_READBACK,
    D3D12_HEAP_TYPE_UPLOAD, D3D12_MEMORY_POOL_UNKNOWN, D3D12_RESOURCE_DESC,
    D3D12_RESOURCE_DIMENSION_BUFFER, D3D12_RESOURCE_DIMENSION_TEXTURE1D,
    D3D12_RESOURCE_DIMENSION_TEXTURE2D, D3D12_RESOURCE_DIMENSION_TEXTURE3D, D3D12_RESOURCE_FLAGS,
    D3D12_RESOURCE_STATES, D3D12_TEXTURE_LAYOUT, D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
    D3D12_TEXTURE_LAYOUT_UNKNOWN,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT, DXGI_FORMAT_UNKNOWN, DXGI_SAMPLE_DESC};

pub fn heap_from_windows(value: D3D12_HEAP_TYPE) -> Result<HeapType, String> {
    if value == D3D12_HEAP_TYPE_DEFAULT {
        Ok(HeapType::Default)
    } else if value == D3D12_HEAP_TYPE_UPLOAD {
        Ok(HeapType::Upload)
    } else if value == D3D12_HEAP_TYPE_READBACK {
        Ok(HeapType::Readback)
    } else {
        Err(format!(
            "the captured program used Direct3D 12 heap type {}, which this capture cannot record",
            value.0
        ))
    }
}

pub fn heap_to_windows(heap: HeapType) -> D3D12_HEAP_TYPE {
    match heap {
        HeapType::Default => D3D12_HEAP_TYPE_DEFAULT,
        HeapType::Upload => D3D12_HEAP_TYPE_UPLOAD,
        HeapType::Readback => D3D12_HEAP_TYPE_READBACK,
    }
}

pub fn heap_properties(heap: HeapType) -> D3D12_HEAP_PROPERTIES {
    D3D12_HEAP_PROPERTIES {
        Type: heap_to_windows(heap),
        CPUPageProperty: D3D12_CPU_PAGE_PROPERTY_UNKNOWN,
        MemoryPoolPreference: D3D12_MEMORY_POOL_UNKNOWN,
        CreationNodeMask: 1,
        VisibleNodeMask: 1,
    }
}

pub fn resource_from_windows(
    desc: &D3D12_RESOURCE_DESC,
    properties: &D3D12_HEAP_PROPERTIES,
    heap_flags: D3D12_HEAP_FLAGS,
    initial_state: D3D12_RESOURCE_STATES,
    clear: Option<&D3D12_CLEAR_VALUE>,
) -> Result<ResourceDesc, String> {
    let heap = heap_from_windows(properties.Type)?;
    let kind = if desc.Dimension == D3D12_RESOURCE_DIMENSION_BUFFER {
        ResourceKind::Buffer { size: desc.Width }
    } else {
        let dimension = if desc.Dimension == D3D12_RESOURCE_DIMENSION_TEXTURE1D {
            TextureDimension::Texture1D
        } else if desc.Dimension == D3D12_RESOURCE_DIMENSION_TEXTURE2D {
            TextureDimension::Texture2D
        } else if desc.Dimension == D3D12_RESOURCE_DIMENSION_TEXTURE3D {
            TextureDimension::Texture3D
        } else {
            return Err(format!(
                "the captured program created a Direct3D 12 resource dimension {} that this capture cannot record",
                desc.Dimension.0
            ));
        };
        if heap != HeapType::Default {
            return Err(
                "the captured program created a Direct3D 12 texture in a non-default heap, which this capture cannot record"
                    .to_owned(),
            );
        }
        if desc.SampleDesc.Count > 1 {
            return Err(
                "the captured program created a multisampled Direct3D 12 texture, which this capture cannot record yet"
                    .to_owned(),
            );
        }
        if desc.Layout != D3D12_TEXTURE_LAYOUT_UNKNOWN
            && desc.Layout != D3D12_TEXTURE_LAYOUT_ROW_MAJOR
        {
            return Err(format!(
                "the captured program created a Direct3D 12 texture with layout {}, which this capture cannot copy",
                desc.Layout.0
            ));
        }
        let format = desc.Format.0 as u32;
        let pixel = PixelFormat::from_dxgi_code(format).ok_or_else(|| {
            format!(
                "the captured program created a Direct3D 12 texture with unknown DXGI format {format}"
            )
        })?;
        if pixel.is_multiplanar() {
            return Err(format!(
                "the captured program created a planar Direct3D 12 texture with DXGI format {format}, whose planes this capture cannot record yet"
            ));
        }
        ResourceKind::Texture(TextureDesc {
            dimension,
            width: desc.Width,
            height: desc.Height,
            depth_or_array_size: desc.DepthOrArraySize,
            mip_levels: desc.MipLevels,
            format,
            sample_count: desc.SampleDesc.Count,
            sample_quality: desc.SampleDesc.Quality,
            layout: desc.Layout.0 as u32,
        })
    };
    let clear = clear.map(clear_from_windows);
    Ok(ResourceDesc {
        name: String::new(),
        heap,
        heap_flags: heap_flags.0 as u32,
        alignment: desc.Alignment,
        flags: desc.Flags.0 as u32,
        initial_state: initial_state.0 as u32,
        clear,
        kind,
    })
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
