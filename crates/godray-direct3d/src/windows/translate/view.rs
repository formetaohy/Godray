use godray_model::direct3d::{
    BufferAddress, DsvDesc, DsvDimension, RtvDesc, RtvDimension, SamplerBorderColor, SamplerDesc,
    SrvDesc, SrvDimension, UavDesc, UavDimension,
};
use windows::Win32::Graphics::Direct3D12::{
    D3D12_BUFFER_RTV, D3D12_BUFFER_SRV, D3D12_BUFFER_SRV_FLAGS, D3D12_BUFFER_UAV,
    D3D12_BUFFER_UAV_FLAGS, D3D12_DEPTH_STENCIL_VIEW_DESC, D3D12_DEPTH_STENCIL_VIEW_DESC_0,
    D3D12_DSV_DIMENSION_TEXTURE1D, D3D12_DSV_DIMENSION_TEXTURE1DARRAY,
    D3D12_DSV_DIMENSION_TEXTURE2D, D3D12_DSV_DIMENSION_TEXTURE2DARRAY,
    D3D12_DSV_DIMENSION_TEXTURE2DMS, D3D12_DSV_DIMENSION_TEXTURE2DMSARRAY, D3D12_DSV_FLAGS,
    D3D12_RENDER_TARGET_VIEW_DESC, D3D12_RENDER_TARGET_VIEW_DESC_0, D3D12_RTV_DIMENSION_BUFFER,
    D3D12_RTV_DIMENSION_TEXTURE1D, D3D12_RTV_DIMENSION_TEXTURE1DARRAY,
    D3D12_RTV_DIMENSION_TEXTURE2D, D3D12_RTV_DIMENSION_TEXTURE2DARRAY,
    D3D12_RTV_DIMENSION_TEXTURE2DMS, D3D12_RTV_DIMENSION_TEXTURE2DMSARRAY,
    D3D12_RTV_DIMENSION_TEXTURE3D, D3D12_SAMPLER_DESC, D3D12_SAMPLER_DESC2, D3D12_SAMPLER_DESC2_0,
    D3D12_SAMPLER_FLAGS, D3D12_SHADER_RESOURCE_VIEW_DESC, D3D12_SHADER_RESOURCE_VIEW_DESC_0,
    D3D12_SRV_DIMENSION_BUFFER, D3D12_SRV_DIMENSION_RAYTRACING_ACCELERATION_STRUCTURE,
    D3D12_SRV_DIMENSION_TEXTURE1D, D3D12_SRV_DIMENSION_TEXTURE1DARRAY,
    D3D12_SRV_DIMENSION_TEXTURE2D, D3D12_SRV_DIMENSION_TEXTURE2DARRAY,
    D3D12_SRV_DIMENSION_TEXTURE2DMS, D3D12_SRV_DIMENSION_TEXTURE2DMSARRAY,
    D3D12_SRV_DIMENSION_TEXTURE3D, D3D12_SRV_DIMENSION_TEXTURECUBE,
    D3D12_SRV_DIMENSION_TEXTURECUBEARRAY, D3D12_TEX1D_ARRAY_DSV, D3D12_TEX1D_ARRAY_RTV,
    D3D12_TEX1D_ARRAY_SRV, D3D12_TEX1D_ARRAY_UAV, D3D12_TEX1D_DSV, D3D12_TEX1D_RTV,
    D3D12_TEX1D_SRV, D3D12_TEX1D_UAV, D3D12_TEX2D_ARRAY_DSV, D3D12_TEX2D_ARRAY_RTV,
    D3D12_TEX2D_ARRAY_SRV, D3D12_TEX2D_ARRAY_UAV, D3D12_TEX2D_DSV, D3D12_TEX2D_RTV,
    D3D12_TEX2D_SRV, D3D12_TEX2D_UAV, D3D12_TEX2DMS_ARRAY_DSV, D3D12_TEX2DMS_ARRAY_RTV,
    D3D12_TEX2DMS_ARRAY_SRV, D3D12_TEX2DMS_ARRAY_UAV, D3D12_TEX2DMS_DSV, D3D12_TEX2DMS_RTV,
    D3D12_TEX2DMS_SRV, D3D12_TEX2DMS_UAV, D3D12_TEX3D_RTV, D3D12_TEX3D_SRV, D3D12_TEX3D_UAV,
    D3D12_TEXCUBE_ARRAY_SRV, D3D12_TEXCUBE_SRV, D3D12_UAV_DIMENSION_BUFFER,
    D3D12_UAV_DIMENSION_TEXTURE1D, D3D12_UAV_DIMENSION_TEXTURE1DARRAY,
    D3D12_UAV_DIMENSION_TEXTURE2D, D3D12_UAV_DIMENSION_TEXTURE2DARRAY,
    D3D12_UAV_DIMENSION_TEXTURE2DMS, D3D12_UAV_DIMENSION_TEXTURE2DMSARRAY,
    D3D12_UAV_DIMENSION_TEXTURE3D, D3D12_UNORDERED_ACCESS_VIEW_DESC,
    D3D12_UNORDERED_ACCESS_VIEW_DESC_0,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT;

pub const SRV_DIMENSION_BUFFER_BYTE_OFFSET: i32 = 12;
pub const UAV_DIMENSION_BUFFER_BYTE_OFFSET: i32 = 9;

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct ByteOffsetSrvDesc {
    pub format: i32,
    pub dimension: i32,
    pub component_mapping: u32,
    pub offset: u64,
    pub size: u64,
    pub structure_byte_stride: u32,
    pub flags: i32,
}

const _: () = assert!(std::mem::size_of::<ByteOffsetSrvDesc>() == 40);

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct ByteOffsetUavDesc {
    pub format: i32,
    pub dimension: i32,
    pub offset: u64,
    pub size: u64,
    pub structure_byte_stride: u32,
    pub counter_offset: u64,
    pub flags: i32,
}

const _: () = assert!(std::mem::size_of::<ByteOffsetUavDesc>() == 48);

pub fn byte_offset_srv_desc(desc: SrvDesc) -> Option<ByteOffsetSrvDesc> {
    let SrvDimension::BufferByteOffset {
        offset,
        size,
        structure_byte_stride,
        flags,
    } = desc.dimension
    else {
        return None;
    };
    Some(ByteOffsetSrvDesc {
        format: desc.format as i32,
        dimension: SRV_DIMENSION_BUFFER_BYTE_OFFSET,
        component_mapping: desc.component_mapping,
        offset,
        size,
        structure_byte_stride,
        flags: flags as i32,
    })
}

pub fn byte_offset_uav_desc(desc: UavDesc) -> Option<ByteOffsetUavDesc> {
    let UavDimension::BufferByteOffset {
        offset,
        size,
        structure_byte_stride,
        counter_offset,
        flags,
    } = desc.dimension
    else {
        return None;
    };
    Some(ByteOffsetUavDesc {
        format: desc.format as i32,
        dimension: UAV_DIMENSION_BUFFER_BYTE_OFFSET,
        offset,
        size,
        structure_byte_stride,
        counter_offset,
        flags: flags as i32,
    })
}

pub fn srv_from_raw(
    desc: *const D3D12_SHADER_RESOURCE_VIEW_DESC,
    acceleration_structure: Option<BufferAddress>,
) -> Result<SrvDesc, String> {
    let raw = unsafe { &*desc };
    if raw.ViewDimension.0 == SRV_DIMENSION_BUFFER_BYTE_OFFSET {
        let raw = unsafe { std::ptr::read_unaligned(desc.cast::<ByteOffsetSrvDesc>()) };
        return Ok(SrvDesc {
            format: raw.format as u32,
            component_mapping: raw.component_mapping,
            dimension: SrvDimension::BufferByteOffset {
                offset: raw.offset,
                size: raw.size,
                structure_byte_stride: raw.structure_byte_stride,
                flags: raw.flags as u32,
            },
        });
    }
    let desc = raw;
    let dimension = if desc.ViewDimension == D3D12_SRV_DIMENSION_BUFFER {
        let value = unsafe { desc.Anonymous.Buffer };
        SrvDimension::Buffer {
            first_element: value.FirstElement,
            num_elements: value.NumElements,
            structure_byte_stride: value.StructureByteStride,
            flags: value.Flags.0 as u32,
        }
    } else if desc.ViewDimension == D3D12_SRV_DIMENSION_TEXTURE1D {
        let value = unsafe { desc.Anonymous.Texture1D };
        SrvDimension::Texture1D {
            most_detailed_mip: value.MostDetailedMip,
            mip_levels: value.MipLevels,
            resource_min_lod_clamp: value.ResourceMinLODClamp,
        }
    } else if desc.ViewDimension == D3D12_SRV_DIMENSION_TEXTURE1DARRAY {
        let value = unsafe { desc.Anonymous.Texture1DArray };
        SrvDimension::Texture1DArray {
            most_detailed_mip: value.MostDetailedMip,
            mip_levels: value.MipLevels,
            first_array_slice: value.FirstArraySlice,
            array_size: value.ArraySize,
            resource_min_lod_clamp: value.ResourceMinLODClamp,
        }
    } else if desc.ViewDimension == D3D12_SRV_DIMENSION_TEXTURE2D {
        let value = unsafe { desc.Anonymous.Texture2D };
        SrvDimension::Texture2D {
            most_detailed_mip: value.MostDetailedMip,
            mip_levels: value.MipLevels,
            plane_slice: value.PlaneSlice,
            resource_min_lod_clamp: value.ResourceMinLODClamp,
        }
    } else if desc.ViewDimension == D3D12_SRV_DIMENSION_TEXTURE2DARRAY {
        let value = unsafe { desc.Anonymous.Texture2DArray };
        SrvDimension::Texture2DArray {
            most_detailed_mip: value.MostDetailedMip,
            mip_levels: value.MipLevels,
            first_array_slice: value.FirstArraySlice,
            array_size: value.ArraySize,
            plane_slice: value.PlaneSlice,
            resource_min_lod_clamp: value.ResourceMinLODClamp,
        }
    } else if desc.ViewDimension == D3D12_SRV_DIMENSION_TEXTURE2DMS {
        SrvDimension::Texture2DMs
    } else if desc.ViewDimension == D3D12_SRV_DIMENSION_TEXTURE2DMSARRAY {
        let value = unsafe { desc.Anonymous.Texture2DMSArray };
        SrvDimension::Texture2DMsArray {
            first_array_slice: value.FirstArraySlice,
            array_size: value.ArraySize,
        }
    } else if desc.ViewDimension == D3D12_SRV_DIMENSION_TEXTURE3D {
        let value = unsafe { desc.Anonymous.Texture3D };
        SrvDimension::Texture3D {
            most_detailed_mip: value.MostDetailedMip,
            mip_levels: value.MipLevels,
            resource_min_lod_clamp: value.ResourceMinLODClamp,
        }
    } else if desc.ViewDimension == D3D12_SRV_DIMENSION_TEXTURECUBE {
        let value = unsafe { desc.Anonymous.TextureCube };
        SrvDimension::TextureCube {
            most_detailed_mip: value.MostDetailedMip,
            mip_levels: value.MipLevels,
            resource_min_lod_clamp: value.ResourceMinLODClamp,
        }
    } else if desc.ViewDimension == D3D12_SRV_DIMENSION_TEXTURECUBEARRAY {
        let value = unsafe { desc.Anonymous.TextureCubeArray };
        SrvDimension::TextureCubeArray {
            most_detailed_mip: value.MostDetailedMip,
            mip_levels: value.MipLevels,
            first_2d_array_face: value.First2DArrayFace,
            num_cubes: value.NumCubes,
            resource_min_lod_clamp: value.ResourceMinLODClamp,
        }
    } else if desc.ViewDimension == D3D12_SRV_DIMENSION_RAYTRACING_ACCELERATION_STRUCTURE {
        SrvDimension::AccelerationStructure {
            location: acceleration_structure,
        }
    } else {
        return Err(format!(
            "the captured program created a Direct3D 12 SRV with unsupported dimension {}",
            desc.ViewDimension.0
        ));
    };
    Ok(SrvDesc {
        format: desc.Format.0 as u32,
        component_mapping: desc.Shader4ComponentMapping,
        dimension,
    })
}

pub fn srv_to_windows(
    desc: SrvDesc,
    acceleration_structure_location: u64,
) -> D3D12_SHADER_RESOURCE_VIEW_DESC {
    let (dimension, anonymous) = match desc.dimension {
        SrvDimension::Buffer {
            first_element,
            num_elements,
            structure_byte_stride,
            flags,
        } => (
            D3D12_SRV_DIMENSION_BUFFER,
            D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
                Buffer: D3D12_BUFFER_SRV {
                    FirstElement: first_element,
                    NumElements: num_elements,
                    StructureByteStride: structure_byte_stride,
                    Flags: D3D12_BUFFER_SRV_FLAGS(flags as i32),
                },
            },
        ),
        SrvDimension::Texture1D {
            most_detailed_mip,
            mip_levels,
            resource_min_lod_clamp,
        } => (
            D3D12_SRV_DIMENSION_TEXTURE1D,
            D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
                Texture1D: D3D12_TEX1D_SRV {
                    MostDetailedMip: most_detailed_mip,
                    MipLevels: mip_levels,
                    ResourceMinLODClamp: resource_min_lod_clamp,
                },
            },
        ),
        SrvDimension::Texture1DArray {
            most_detailed_mip,
            mip_levels,
            first_array_slice,
            array_size,
            resource_min_lod_clamp,
        } => (
            D3D12_SRV_DIMENSION_TEXTURE1DARRAY,
            D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
                Texture1DArray: D3D12_TEX1D_ARRAY_SRV {
                    MostDetailedMip: most_detailed_mip,
                    MipLevels: mip_levels,
                    FirstArraySlice: first_array_slice,
                    ArraySize: array_size,
                    ResourceMinLODClamp: resource_min_lod_clamp,
                },
            },
        ),
        SrvDimension::Texture2D {
            most_detailed_mip,
            mip_levels,
            plane_slice,
            resource_min_lod_clamp,
        } => (
            D3D12_SRV_DIMENSION_TEXTURE2D,
            D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
                Texture2D: D3D12_TEX2D_SRV {
                    MostDetailedMip: most_detailed_mip,
                    MipLevels: mip_levels,
                    PlaneSlice: plane_slice,
                    ResourceMinLODClamp: resource_min_lod_clamp,
                },
            },
        ),
        SrvDimension::Texture2DArray {
            most_detailed_mip,
            mip_levels,
            first_array_slice,
            array_size,
            plane_slice,
            resource_min_lod_clamp,
        } => (
            D3D12_SRV_DIMENSION_TEXTURE2DARRAY,
            D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
                Texture2DArray: D3D12_TEX2D_ARRAY_SRV {
                    MostDetailedMip: most_detailed_mip,
                    MipLevels: mip_levels,
                    FirstArraySlice: first_array_slice,
                    ArraySize: array_size,
                    PlaneSlice: plane_slice,
                    ResourceMinLODClamp: resource_min_lod_clamp,
                },
            },
        ),
        SrvDimension::Texture2DMs => (
            D3D12_SRV_DIMENSION_TEXTURE2DMS,
            D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
                Texture2DMS: D3D12_TEX2DMS_SRV {
                    UnusedField_NothingToDefine: 0,
                },
            },
        ),
        SrvDimension::Texture2DMsArray {
            first_array_slice,
            array_size,
        } => (
            D3D12_SRV_DIMENSION_TEXTURE2DMSARRAY,
            D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
                Texture2DMSArray: D3D12_TEX2DMS_ARRAY_SRV {
                    FirstArraySlice: first_array_slice,
                    ArraySize: array_size,
                },
            },
        ),
        SrvDimension::Texture3D {
            most_detailed_mip,
            mip_levels,
            resource_min_lod_clamp,
        } => (
            D3D12_SRV_DIMENSION_TEXTURE3D,
            D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
                Texture3D: D3D12_TEX3D_SRV {
                    MostDetailedMip: most_detailed_mip,
                    MipLevels: mip_levels,
                    ResourceMinLODClamp: resource_min_lod_clamp,
                },
            },
        ),
        SrvDimension::TextureCube {
            most_detailed_mip,
            mip_levels,
            resource_min_lod_clamp,
        } => (
            D3D12_SRV_DIMENSION_TEXTURECUBE,
            D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
                TextureCube: D3D12_TEXCUBE_SRV {
                    MostDetailedMip: most_detailed_mip,
                    MipLevels: mip_levels,
                    ResourceMinLODClamp: resource_min_lod_clamp,
                },
            },
        ),
        SrvDimension::TextureCubeArray {
            most_detailed_mip,
            mip_levels,
            first_2d_array_face,
            num_cubes,
            resource_min_lod_clamp,
        } => (
            D3D12_SRV_DIMENSION_TEXTURECUBEARRAY,
            D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
                TextureCubeArray: D3D12_TEXCUBE_ARRAY_SRV {
                    MostDetailedMip: most_detailed_mip,
                    MipLevels: mip_levels,
                    First2DArrayFace: first_2d_array_face,
                    NumCubes: num_cubes,
                    ResourceMinLODClamp: resource_min_lod_clamp,
                },
            },
        ),
        SrvDimension::AccelerationStructure { .. } => (
            D3D12_SRV_DIMENSION_RAYTRACING_ACCELERATION_STRUCTURE,
            D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
                RaytracingAccelerationStructure:
                    windows::Win32::Graphics::Direct3D12::D3D12_RAYTRACING_ACCELERATION_STRUCTURE_SRV {
                        Location: acceleration_structure_location,
                    },
            },
        ),
        SrvDimension::BufferByteOffset { .. } => {
            panic!("byte-offset buffer SRVs require TryCreateShaderResourceView")
        }
    };
    D3D12_SHADER_RESOURCE_VIEW_DESC {
        Format: DXGI_FORMAT(desc.format as i32),
        ViewDimension: dimension,
        Shader4ComponentMapping: desc.component_mapping,
        Anonymous: anonymous,
    }
}

pub fn uav_from_raw(desc: *const D3D12_UNORDERED_ACCESS_VIEW_DESC) -> Result<UavDesc, String> {
    let raw = unsafe { &*desc };
    if raw.ViewDimension.0 == UAV_DIMENSION_BUFFER_BYTE_OFFSET {
        let raw = unsafe { std::ptr::read_unaligned(desc.cast::<ByteOffsetUavDesc>()) };
        return Ok(UavDesc {
            format: raw.format as u32,
            dimension: UavDimension::BufferByteOffset {
                offset: raw.offset,
                size: raw.size,
                structure_byte_stride: raw.structure_byte_stride,
                counter_offset: raw.counter_offset,
                flags: raw.flags as u32,
            },
        });
    }
    let desc = raw;
    let dimension = if desc.ViewDimension == D3D12_UAV_DIMENSION_BUFFER {
        let value = unsafe { desc.Anonymous.Buffer };
        UavDimension::Buffer {
            first_element: value.FirstElement,
            num_elements: value.NumElements,
            structure_byte_stride: value.StructureByteStride,
            counter_offset: value.CounterOffsetInBytes,
            flags: value.Flags.0 as u32,
        }
    } else if desc.ViewDimension == D3D12_UAV_DIMENSION_TEXTURE1D {
        let value = unsafe { desc.Anonymous.Texture1D };
        UavDimension::Texture1D {
            mip_slice: value.MipSlice,
        }
    } else if desc.ViewDimension == D3D12_UAV_DIMENSION_TEXTURE1DARRAY {
        let value = unsafe { desc.Anonymous.Texture1DArray };
        UavDimension::Texture1DArray {
            mip_slice: value.MipSlice,
            first_array_slice: value.FirstArraySlice,
            array_size: value.ArraySize,
        }
    } else if desc.ViewDimension == D3D12_UAV_DIMENSION_TEXTURE2D {
        let value = unsafe { desc.Anonymous.Texture2D };
        UavDimension::Texture2D {
            mip_slice: value.MipSlice,
            plane_slice: value.PlaneSlice,
        }
    } else if desc.ViewDimension == D3D12_UAV_DIMENSION_TEXTURE2DARRAY {
        let value = unsafe { desc.Anonymous.Texture2DArray };
        UavDimension::Texture2DArray {
            mip_slice: value.MipSlice,
            first_array_slice: value.FirstArraySlice,
            array_size: value.ArraySize,
            plane_slice: value.PlaneSlice,
        }
    } else if desc.ViewDimension == D3D12_UAV_DIMENSION_TEXTURE2DMS {
        UavDimension::Texture2DMs
    } else if desc.ViewDimension == D3D12_UAV_DIMENSION_TEXTURE2DMSARRAY {
        let value = unsafe { desc.Anonymous.Texture2DMSArray };
        UavDimension::Texture2DMsArray {
            first_array_slice: value.FirstArraySlice,
            array_size: value.ArraySize,
        }
    } else if desc.ViewDimension == D3D12_UAV_DIMENSION_TEXTURE3D {
        let value = unsafe { desc.Anonymous.Texture3D };
        UavDimension::Texture3D {
            mip_slice: value.MipSlice,
            first_w_slice: value.FirstWSlice,
            w_size: value.WSize,
        }
    } else {
        return Err(format!(
            "the captured program created a Direct3D 12 UAV with unsupported dimension {}",
            desc.ViewDimension.0
        ));
    };
    Ok(UavDesc {
        format: desc.Format.0 as u32,
        dimension,
    })
}

pub fn uav_to_windows(desc: UavDesc) -> D3D12_UNORDERED_ACCESS_VIEW_DESC {
    let (dimension, anonymous) = match desc.dimension {
        UavDimension::Buffer {
            first_element,
            num_elements,
            structure_byte_stride,
            counter_offset,
            flags,
        } => (
            D3D12_UAV_DIMENSION_BUFFER,
            D3D12_UNORDERED_ACCESS_VIEW_DESC_0 {
                Buffer: D3D12_BUFFER_UAV {
                    FirstElement: first_element,
                    NumElements: num_elements,
                    StructureByteStride: structure_byte_stride,
                    CounterOffsetInBytes: counter_offset,
                    Flags: D3D12_BUFFER_UAV_FLAGS(flags as i32),
                },
            },
        ),
        UavDimension::Texture1D { mip_slice } => (
            D3D12_UAV_DIMENSION_TEXTURE1D,
            D3D12_UNORDERED_ACCESS_VIEW_DESC_0 {
                Texture1D: D3D12_TEX1D_UAV {
                    MipSlice: mip_slice,
                },
            },
        ),
        UavDimension::Texture1DArray {
            mip_slice,
            first_array_slice,
            array_size,
        } => (
            D3D12_UAV_DIMENSION_TEXTURE1DARRAY,
            D3D12_UNORDERED_ACCESS_VIEW_DESC_0 {
                Texture1DArray: D3D12_TEX1D_ARRAY_UAV {
                    MipSlice: mip_slice,
                    FirstArraySlice: first_array_slice,
                    ArraySize: array_size,
                },
            },
        ),
        UavDimension::Texture2D {
            mip_slice,
            plane_slice,
        } => (
            D3D12_UAV_DIMENSION_TEXTURE2D,
            D3D12_UNORDERED_ACCESS_VIEW_DESC_0 {
                Texture2D: D3D12_TEX2D_UAV {
                    MipSlice: mip_slice,
                    PlaneSlice: plane_slice,
                },
            },
        ),
        UavDimension::Texture2DArray {
            mip_slice,
            first_array_slice,
            array_size,
            plane_slice,
        } => (
            D3D12_UAV_DIMENSION_TEXTURE2DARRAY,
            D3D12_UNORDERED_ACCESS_VIEW_DESC_0 {
                Texture2DArray: D3D12_TEX2D_ARRAY_UAV {
                    MipSlice: mip_slice,
                    FirstArraySlice: first_array_slice,
                    ArraySize: array_size,
                    PlaneSlice: plane_slice,
                },
            },
        ),
        UavDimension::Texture2DMs => (
            D3D12_UAV_DIMENSION_TEXTURE2DMS,
            D3D12_UNORDERED_ACCESS_VIEW_DESC_0 {
                Texture2DMS: D3D12_TEX2DMS_UAV {
                    UnusedField_NothingToDefine: 0,
                },
            },
        ),
        UavDimension::Texture2DMsArray {
            first_array_slice,
            array_size,
        } => (
            D3D12_UAV_DIMENSION_TEXTURE2DMSARRAY,
            D3D12_UNORDERED_ACCESS_VIEW_DESC_0 {
                Texture2DMSArray: D3D12_TEX2DMS_ARRAY_UAV {
                    FirstArraySlice: first_array_slice,
                    ArraySize: array_size,
                },
            },
        ),
        UavDimension::Texture3D {
            mip_slice,
            first_w_slice,
            w_size,
        } => (
            D3D12_UAV_DIMENSION_TEXTURE3D,
            D3D12_UNORDERED_ACCESS_VIEW_DESC_0 {
                Texture3D: D3D12_TEX3D_UAV {
                    MipSlice: mip_slice,
                    FirstWSlice: first_w_slice,
                    WSize: w_size,
                },
            },
        ),
        UavDimension::BufferByteOffset { .. } => {
            panic!("byte-offset buffer UAVs require TryCreateUnorderedAccessView")
        }
    };
    D3D12_UNORDERED_ACCESS_VIEW_DESC {
        Format: DXGI_FORMAT(desc.format as i32),
        ViewDimension: dimension,
        Anonymous: anonymous,
    }
}

pub fn rtv_from_windows(desc: &D3D12_RENDER_TARGET_VIEW_DESC) -> Result<RtvDesc, String> {
    let dimension = if desc.ViewDimension == D3D12_RTV_DIMENSION_BUFFER {
        let value = unsafe { desc.Anonymous.Buffer };
        RtvDimension::Buffer {
            first_element: value.FirstElement,
            num_elements: value.NumElements,
        }
    } else if desc.ViewDimension == D3D12_RTV_DIMENSION_TEXTURE1D {
        let value = unsafe { desc.Anonymous.Texture1D };
        RtvDimension::Texture1D {
            mip_slice: value.MipSlice,
        }
    } else if desc.ViewDimension == D3D12_RTV_DIMENSION_TEXTURE1DARRAY {
        let value = unsafe { desc.Anonymous.Texture1DArray };
        RtvDimension::Texture1DArray {
            mip_slice: value.MipSlice,
            first_array_slice: value.FirstArraySlice,
            array_size: value.ArraySize,
        }
    } else if desc.ViewDimension == D3D12_RTV_DIMENSION_TEXTURE2D {
        let value = unsafe { desc.Anonymous.Texture2D };
        RtvDimension::Texture2D {
            mip_slice: value.MipSlice,
            plane_slice: value.PlaneSlice,
        }
    } else if desc.ViewDimension == D3D12_RTV_DIMENSION_TEXTURE2DARRAY {
        let value = unsafe { desc.Anonymous.Texture2DArray };
        RtvDimension::Texture2DArray {
            mip_slice: value.MipSlice,
            first_array_slice: value.FirstArraySlice,
            array_size: value.ArraySize,
            plane_slice: value.PlaneSlice,
        }
    } else if desc.ViewDimension == D3D12_RTV_DIMENSION_TEXTURE2DMS {
        RtvDimension::Texture2DMs
    } else if desc.ViewDimension == D3D12_RTV_DIMENSION_TEXTURE2DMSARRAY {
        let value = unsafe { desc.Anonymous.Texture2DMSArray };
        RtvDimension::Texture2DMsArray {
            first_array_slice: value.FirstArraySlice,
            array_size: value.ArraySize,
        }
    } else if desc.ViewDimension == D3D12_RTV_DIMENSION_TEXTURE3D {
        let value = unsafe { desc.Anonymous.Texture3D };
        RtvDimension::Texture3D {
            mip_slice: value.MipSlice,
            first_w_slice: value.FirstWSlice,
            w_size: value.WSize,
        }
    } else {
        return Err(format!(
            "the captured program created a Direct3D 12 RTV with unsupported dimension {}",
            desc.ViewDimension.0
        ));
    };
    Ok(RtvDesc {
        format: desc.Format.0 as u32,
        dimension,
    })
}

pub fn rtv_to_windows(desc: RtvDesc) -> D3D12_RENDER_TARGET_VIEW_DESC {
    let (dimension, anonymous) = match desc.dimension {
        RtvDimension::Buffer {
            first_element,
            num_elements,
        } => (
            D3D12_RTV_DIMENSION_BUFFER,
            D3D12_RENDER_TARGET_VIEW_DESC_0 {
                Buffer: D3D12_BUFFER_RTV {
                    FirstElement: first_element,
                    NumElements: num_elements,
                },
            },
        ),
        RtvDimension::Texture1D { mip_slice } => (
            D3D12_RTV_DIMENSION_TEXTURE1D,
            D3D12_RENDER_TARGET_VIEW_DESC_0 {
                Texture1D: D3D12_TEX1D_RTV {
                    MipSlice: mip_slice,
                },
            },
        ),
        RtvDimension::Texture1DArray {
            mip_slice,
            first_array_slice,
            array_size,
        } => (
            D3D12_RTV_DIMENSION_TEXTURE1DARRAY,
            D3D12_RENDER_TARGET_VIEW_DESC_0 {
                Texture1DArray: D3D12_TEX1D_ARRAY_RTV {
                    MipSlice: mip_slice,
                    FirstArraySlice: first_array_slice,
                    ArraySize: array_size,
                },
            },
        ),
        RtvDimension::Texture2D {
            mip_slice,
            plane_slice,
        } => (
            D3D12_RTV_DIMENSION_TEXTURE2D,
            D3D12_RENDER_TARGET_VIEW_DESC_0 {
                Texture2D: D3D12_TEX2D_RTV {
                    MipSlice: mip_slice,
                    PlaneSlice: plane_slice,
                },
            },
        ),
        RtvDimension::Texture2DArray {
            mip_slice,
            first_array_slice,
            array_size,
            plane_slice,
        } => (
            D3D12_RTV_DIMENSION_TEXTURE2DARRAY,
            D3D12_RENDER_TARGET_VIEW_DESC_0 {
                Texture2DArray: D3D12_TEX2D_ARRAY_RTV {
                    MipSlice: mip_slice,
                    FirstArraySlice: first_array_slice,
                    ArraySize: array_size,
                    PlaneSlice: plane_slice,
                },
            },
        ),
        RtvDimension::Texture2DMs => (
            D3D12_RTV_DIMENSION_TEXTURE2DMS,
            D3D12_RENDER_TARGET_VIEW_DESC_0 {
                Texture2DMS: D3D12_TEX2DMS_RTV {
                    UnusedField_NothingToDefine: 0,
                },
            },
        ),
        RtvDimension::Texture2DMsArray {
            first_array_slice,
            array_size,
        } => (
            D3D12_RTV_DIMENSION_TEXTURE2DMSARRAY,
            D3D12_RENDER_TARGET_VIEW_DESC_0 {
                Texture2DMSArray: D3D12_TEX2DMS_ARRAY_RTV {
                    FirstArraySlice: first_array_slice,
                    ArraySize: array_size,
                },
            },
        ),
        RtvDimension::Texture3D {
            mip_slice,
            first_w_slice,
            w_size,
        } => (
            D3D12_RTV_DIMENSION_TEXTURE3D,
            D3D12_RENDER_TARGET_VIEW_DESC_0 {
                Texture3D: D3D12_TEX3D_RTV {
                    MipSlice: mip_slice,
                    FirstWSlice: first_w_slice,
                    WSize: w_size,
                },
            },
        ),
    };
    D3D12_RENDER_TARGET_VIEW_DESC {
        Format: DXGI_FORMAT(desc.format as i32),
        ViewDimension: dimension,
        Anonymous: anonymous,
    }
}

pub fn dsv_from_windows(desc: &D3D12_DEPTH_STENCIL_VIEW_DESC) -> Result<DsvDesc, String> {
    let dimension = if desc.ViewDimension == D3D12_DSV_DIMENSION_TEXTURE1D {
        let value = unsafe { desc.Anonymous.Texture1D };
        DsvDimension::Texture1D {
            mip_slice: value.MipSlice,
        }
    } else if desc.ViewDimension == D3D12_DSV_DIMENSION_TEXTURE1DARRAY {
        let value = unsafe { desc.Anonymous.Texture1DArray };
        DsvDimension::Texture1DArray {
            mip_slice: value.MipSlice,
            first_array_slice: value.FirstArraySlice,
            array_size: value.ArraySize,
        }
    } else if desc.ViewDimension == D3D12_DSV_DIMENSION_TEXTURE2D {
        let value = unsafe { desc.Anonymous.Texture2D };
        DsvDimension::Texture2D {
            mip_slice: value.MipSlice,
        }
    } else if desc.ViewDimension == D3D12_DSV_DIMENSION_TEXTURE2DARRAY {
        let value = unsafe { desc.Anonymous.Texture2DArray };
        DsvDimension::Texture2DArray {
            mip_slice: value.MipSlice,
            first_array_slice: value.FirstArraySlice,
            array_size: value.ArraySize,
        }
    } else if desc.ViewDimension == D3D12_DSV_DIMENSION_TEXTURE2DMS {
        DsvDimension::Texture2DMs
    } else if desc.ViewDimension == D3D12_DSV_DIMENSION_TEXTURE2DMSARRAY {
        let value = unsafe { desc.Anonymous.Texture2DMSArray };
        DsvDimension::Texture2DMsArray {
            first_array_slice: value.FirstArraySlice,
            array_size: value.ArraySize,
        }
    } else {
        return Err(format!(
            "the captured program created a Direct3D 12 DSV with unsupported dimension {}",
            desc.ViewDimension.0
        ));
    };
    Ok(DsvDesc {
        format: desc.Format.0 as u32,
        flags: desc.Flags.0 as u32,
        dimension,
    })
}

pub fn dsv_to_windows(desc: DsvDesc) -> D3D12_DEPTH_STENCIL_VIEW_DESC {
    let (dimension, anonymous) = match desc.dimension {
        DsvDimension::Texture1D { mip_slice } => (
            D3D12_DSV_DIMENSION_TEXTURE1D,
            D3D12_DEPTH_STENCIL_VIEW_DESC_0 {
                Texture1D: D3D12_TEX1D_DSV {
                    MipSlice: mip_slice,
                },
            },
        ),
        DsvDimension::Texture1DArray {
            mip_slice,
            first_array_slice,
            array_size,
        } => (
            D3D12_DSV_DIMENSION_TEXTURE1DARRAY,
            D3D12_DEPTH_STENCIL_VIEW_DESC_0 {
                Texture1DArray: D3D12_TEX1D_ARRAY_DSV {
                    MipSlice: mip_slice,
                    FirstArraySlice: first_array_slice,
                    ArraySize: array_size,
                },
            },
        ),
        DsvDimension::Texture2D { mip_slice } => (
            D3D12_DSV_DIMENSION_TEXTURE2D,
            D3D12_DEPTH_STENCIL_VIEW_DESC_0 {
                Texture2D: D3D12_TEX2D_DSV {
                    MipSlice: mip_slice,
                },
            },
        ),
        DsvDimension::Texture2DArray {
            mip_slice,
            first_array_slice,
            array_size,
        } => (
            D3D12_DSV_DIMENSION_TEXTURE2DARRAY,
            D3D12_DEPTH_STENCIL_VIEW_DESC_0 {
                Texture2DArray: D3D12_TEX2D_ARRAY_DSV {
                    MipSlice: mip_slice,
                    FirstArraySlice: first_array_slice,
                    ArraySize: array_size,
                },
            },
        ),
        DsvDimension::Texture2DMs => (
            D3D12_DSV_DIMENSION_TEXTURE2DMS,
            D3D12_DEPTH_STENCIL_VIEW_DESC_0 {
                Texture2DMS: D3D12_TEX2DMS_DSV {
                    UnusedField_NothingToDefine: 0,
                },
            },
        ),
        DsvDimension::Texture2DMsArray {
            first_array_slice,
            array_size,
        } => (
            D3D12_DSV_DIMENSION_TEXTURE2DMSARRAY,
            D3D12_DEPTH_STENCIL_VIEW_DESC_0 {
                Texture2DMSArray: D3D12_TEX2DMS_ARRAY_DSV {
                    FirstArraySlice: first_array_slice,
                    ArraySize: array_size,
                },
            },
        ),
    };
    D3D12_DEPTH_STENCIL_VIEW_DESC {
        Format: DXGI_FORMAT(desc.format as i32),
        ViewDimension: dimension,
        Flags: D3D12_DSV_FLAGS(desc.flags as i32),
        Anonymous: anonymous,
    }
}

pub fn sampler_from_windows(desc: &D3D12_SAMPLER_DESC) -> SamplerDesc {
    SamplerDesc {
        filter: desc.Filter.0 as u32,
        address_u: desc.AddressU.0 as u32,
        address_v: desc.AddressV.0 as u32,
        address_w: desc.AddressW.0 as u32,
        mip_lod_bias: desc.MipLODBias,
        max_anisotropy: desc.MaxAnisotropy,
        comparison_func: desc.ComparisonFunc.0 as u32,
        border_color: SamplerBorderColor::Float(desc.BorderColor),
        min_lod: desc.MinLOD,
        max_lod: desc.MaxLOD,
        flags: 0,
    }
}

pub fn sampler_from_windows2(desc: &D3D12_SAMPLER_DESC2) -> SamplerDesc {
    let border_color = if desc.Flags.0
        & windows::Win32::Graphics::Direct3D12::D3D12_SAMPLER_FLAG_UINT_BORDER_COLOR.0
        != 0
    {
        SamplerBorderColor::Uint(unsafe { desc.Anonymous.UintBorderColor })
    } else {
        SamplerBorderColor::Float(unsafe { desc.Anonymous.FloatBorderColor })
    };
    SamplerDesc {
        filter: desc.Filter.0 as u32,
        address_u: desc.AddressU.0 as u32,
        address_v: desc.AddressV.0 as u32,
        address_w: desc.AddressW.0 as u32,
        mip_lod_bias: desc.MipLODBias,
        max_anisotropy: desc.MaxAnisotropy,
        comparison_func: desc.ComparisonFunc.0 as u32,
        border_color,
        min_lod: desc.MinLOD,
        max_lod: desc.MaxLOD,
        flags: desc.Flags.0 as u32,
    }
}

pub fn sampler_to_windows(desc: SamplerDesc) -> D3D12_SAMPLER_DESC {
    let SamplerBorderColor::Float(border_color) = desc.border_color else {
        panic!("integer border color samplers require CreateSampler2");
    };
    D3D12_SAMPLER_DESC {
        Filter: windows::Win32::Graphics::Direct3D12::D3D12_FILTER(desc.filter as i32),
        AddressU: windows::Win32::Graphics::Direct3D12::D3D12_TEXTURE_ADDRESS_MODE(
            desc.address_u as i32,
        ),
        AddressV: windows::Win32::Graphics::Direct3D12::D3D12_TEXTURE_ADDRESS_MODE(
            desc.address_v as i32,
        ),
        AddressW: windows::Win32::Graphics::Direct3D12::D3D12_TEXTURE_ADDRESS_MODE(
            desc.address_w as i32,
        ),
        MipLODBias: desc.mip_lod_bias,
        MaxAnisotropy: desc.max_anisotropy,
        ComparisonFunc: windows::Win32::Graphics::Direct3D12::D3D12_COMPARISON_FUNC(
            desc.comparison_func as i32,
        ),
        BorderColor: border_color,
        MinLOD: desc.min_lod,
        MaxLOD: desc.max_lod,
    }
}

pub fn sampler_to_windows2(desc: SamplerDesc) -> D3D12_SAMPLER_DESC2 {
    let anonymous = match desc.border_color {
        SamplerBorderColor::Float(color) => D3D12_SAMPLER_DESC2_0 {
            FloatBorderColor: color,
        },
        SamplerBorderColor::Uint(color) => D3D12_SAMPLER_DESC2_0 {
            UintBorderColor: color,
        },
    };
    D3D12_SAMPLER_DESC2 {
        Filter: windows::Win32::Graphics::Direct3D12::D3D12_FILTER(desc.filter as i32),
        AddressU: windows::Win32::Graphics::Direct3D12::D3D12_TEXTURE_ADDRESS_MODE(
            desc.address_u as i32,
        ),
        AddressV: windows::Win32::Graphics::Direct3D12::D3D12_TEXTURE_ADDRESS_MODE(
            desc.address_v as i32,
        ),
        AddressW: windows::Win32::Graphics::Direct3D12::D3D12_TEXTURE_ADDRESS_MODE(
            desc.address_w as i32,
        ),
        MipLODBias: desc.mip_lod_bias,
        MaxAnisotropy: desc.max_anisotropy,
        ComparisonFunc: windows::Win32::Graphics::Direct3D12::D3D12_COMPARISON_FUNC(
            desc.comparison_func as i32,
        ),
        Anonymous: anonymous,
        MinLOD: desc.min_lod,
        MaxLOD: desc.max_lod,
        Flags: D3D12_SAMPLER_FLAGS(desc.flags as i32),
    }
}

pub fn sampler_requires_windows2(desc: &SamplerDesc) -> bool {
    desc.flags != 0 || matches!(desc.border_color, SamplerBorderColor::Uint(_))
}
