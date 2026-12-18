use std::ffi::c_void;

use lampas_core::ObjectId;
use lampas_model::direct3d11 as md;
use windows::Win32::Graphics::Direct3D::{
    D3D_SRV_DIMENSION, D3D_SRV_DIMENSION_BUFFER, D3D_SRV_DIMENSION_BUFFEREX,
    D3D_SRV_DIMENSION_TEXTURE1D, D3D_SRV_DIMENSION_TEXTURE1DARRAY, D3D_SRV_DIMENSION_TEXTURE2D,
    D3D_SRV_DIMENSION_TEXTURE2DARRAY, D3D_SRV_DIMENSION_TEXTURE2DMS,
    D3D_SRV_DIMENSION_TEXTURE2DMSARRAY, D3D_SRV_DIMENSION_TEXTURE3D, D3D_SRV_DIMENSION_TEXTURECUBE,
    D3D_SRV_DIMENSION_TEXTURECUBEARRAY, D3D_SRV_DIMENSION_UNKNOWN,
};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT;
use windows::core::{BOOL, PCSTR};

pub(super) fn buffer_desc_from_windows(desc: &D3D11_BUFFER_DESC) -> md::BufferDesc {
    md::BufferDesc {
        byte_width: desc.ByteWidth,
        usage: desc.Usage.0 as u32,
        bind_flags: desc.BindFlags,
        cpu_access_flags: desc.CPUAccessFlags,
        misc_flags: desc.MiscFlags,
        structure_byte_stride: desc.StructureByteStride,
    }
}

pub(super) fn buffer_desc_to_windows(desc: &md::BufferDesc) -> D3D11_BUFFER_DESC {
    D3D11_BUFFER_DESC {
        ByteWidth: desc.byte_width,
        Usage: D3D11_USAGE(desc.usage as i32),
        BindFlags: desc.bind_flags,
        CPUAccessFlags: desc.cpu_access_flags,
        MiscFlags: desc.misc_flags,
        StructureByteStride: desc.structure_byte_stride,
    }
}

pub(super) fn texture1d_desc_from_windows(desc: &D3D11_TEXTURE1D_DESC) -> md::Texture1DDesc {
    md::Texture1DDesc {
        width: desc.Width,
        mip_levels: desc.MipLevels,
        array_size: desc.ArraySize,
        format: desc.Format.0 as u32,
        usage: desc.Usage.0 as u32,
        bind_flags: desc.BindFlags,
        cpu_access_flags: desc.CPUAccessFlags,
        misc_flags: desc.MiscFlags,
    }
}

pub(super) fn texture1d_desc_to_windows(desc: &md::Texture1DDesc) -> D3D11_TEXTURE1D_DESC {
    D3D11_TEXTURE1D_DESC {
        Width: desc.width,
        MipLevels: desc.mip_levels,
        ArraySize: desc.array_size,
        Format: DXGI_FORMAT(desc.format as i32),
        Usage: D3D11_USAGE(desc.usage as i32),
        BindFlags: desc.bind_flags,
        CPUAccessFlags: desc.cpu_access_flags,
        MiscFlags: desc.misc_flags,
    }
}

pub(super) fn texture2d_desc_from_windows(desc: &D3D11_TEXTURE2D_DESC) -> md::Texture2DDesc {
    md::Texture2DDesc {
        width: desc.Width,
        height: desc.Height,
        mip_levels: desc.MipLevels,
        array_size: desc.ArraySize,
        format: desc.Format.0 as u32,
        sample_count: desc.SampleDesc.Count,
        sample_quality: desc.SampleDesc.Quality,
        usage: desc.Usage.0 as u32,
        bind_flags: desc.BindFlags,
        cpu_access_flags: desc.CPUAccessFlags,
        misc_flags: desc.MiscFlags,
        layout: md::TEXTURE_LAYOUT_UNDEFINED,
    }
}

pub(super) fn texture2d_desc1_from_windows(desc: &D3D11_TEXTURE2D_DESC1) -> md::Texture2DDesc {
    md::Texture2DDesc {
        width: desc.Width,
        height: desc.Height,
        mip_levels: desc.MipLevels,
        array_size: desc.ArraySize,
        format: desc.Format.0 as u32,
        sample_count: desc.SampleDesc.Count,
        sample_quality: desc.SampleDesc.Quality,
        usage: desc.Usage.0 as u32,
        bind_flags: desc.BindFlags,
        cpu_access_flags: desc.CPUAccessFlags,
        misc_flags: desc.MiscFlags,
        layout: desc.TextureLayout.0 as u32,
    }
}

pub(super) fn texture2d_desc_to_windows(desc: &md::Texture2DDesc) -> D3D11_TEXTURE2D_DESC {
    D3D11_TEXTURE2D_DESC {
        Width: desc.width,
        Height: desc.height,
        MipLevels: desc.mip_levels,
        ArraySize: desc.array_size,
        Format: DXGI_FORMAT(desc.format as i32),
        SampleDesc: windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC {
            Count: desc.sample_count,
            Quality: desc.sample_quality,
        },
        Usage: D3D11_USAGE(desc.usage as i32),
        BindFlags: desc.bind_flags,
        CPUAccessFlags: desc.cpu_access_flags,
        MiscFlags: desc.misc_flags,
    }
}

pub(super) fn texture2d_desc_to_windows1(desc: &md::Texture2DDesc) -> D3D11_TEXTURE2D_DESC1 {
    D3D11_TEXTURE2D_DESC1 {
        Width: desc.width,
        Height: desc.height,
        MipLevels: desc.mip_levels,
        ArraySize: desc.array_size,
        Format: DXGI_FORMAT(desc.format as i32),
        SampleDesc: windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC {
            Count: desc.sample_count,
            Quality: desc.sample_quality,
        },
        Usage: D3D11_USAGE(desc.usage as i32),
        BindFlags: desc.bind_flags,
        CPUAccessFlags: desc.cpu_access_flags,
        MiscFlags: desc.misc_flags,
        TextureLayout: D3D11_TEXTURE_LAYOUT(desc.layout as i32),
    }
}

pub(super) fn texture3d_desc_from_windows(desc: &D3D11_TEXTURE3D_DESC) -> md::Texture3DDesc {
    md::Texture3DDesc {
        width: desc.Width,
        height: desc.Height,
        depth: desc.Depth,
        mip_levels: desc.MipLevels,
        format: desc.Format.0 as u32,
        usage: desc.Usage.0 as u32,
        bind_flags: desc.BindFlags,
        cpu_access_flags: desc.CPUAccessFlags,
        misc_flags: desc.MiscFlags,
        layout: md::TEXTURE_LAYOUT_UNDEFINED,
    }
}

pub(super) fn texture3d_desc1_from_windows(desc: &D3D11_TEXTURE3D_DESC1) -> md::Texture3DDesc {
    md::Texture3DDesc {
        width: desc.Width,
        height: desc.Height,
        depth: desc.Depth,
        mip_levels: desc.MipLevels,
        format: desc.Format.0 as u32,
        usage: desc.Usage.0 as u32,
        bind_flags: desc.BindFlags,
        cpu_access_flags: desc.CPUAccessFlags,
        misc_flags: desc.MiscFlags,
        layout: desc.TextureLayout.0 as u32,
    }
}

pub(super) fn texture3d_desc_to_windows(desc: &md::Texture3DDesc) -> D3D11_TEXTURE3D_DESC {
    D3D11_TEXTURE3D_DESC {
        Width: desc.width,
        Height: desc.height,
        Depth: desc.depth,
        MipLevels: desc.mip_levels,
        Format: DXGI_FORMAT(desc.format as i32),
        Usage: D3D11_USAGE(desc.usage as i32),
        BindFlags: desc.bind_flags,
        CPUAccessFlags: desc.cpu_access_flags,
        MiscFlags: desc.misc_flags,
    }
}

pub(super) fn texture3d_desc_to_windows1(desc: &md::Texture3DDesc) -> D3D11_TEXTURE3D_DESC1 {
    D3D11_TEXTURE3D_DESC1 {
        Width: desc.width,
        Height: desc.height,
        Depth: desc.depth,
        MipLevels: desc.mip_levels,
        Format: DXGI_FORMAT(desc.format as i32),
        Usage: D3D11_USAGE(desc.usage as i32),
        BindFlags: desc.bind_flags,
        CPUAccessFlags: desc.cpu_access_flags,
        MiscFlags: desc.misc_flags,
        TextureLayout: D3D11_TEXTURE_LAYOUT(desc.layout as i32),
    }
}

pub(super) fn render_target_view_from_windows(
    resource: ObjectId,
    desc: &D3D11_RENDER_TARGET_VIEW_DESC,
) -> Result<md::View, String> {
    let mut view = md::ViewDesc {
        format: desc.Format.0 as u32,
        dimension: desc.ViewDimension.0 as u32,
        ..Default::default()
    };
    match desc.ViewDimension {
        D3D11_RTV_DIMENSION_BUFFER => unsafe {
            let buffer = desc.Anonymous.Buffer;
            view.first_element = buffer.Anonymous1.FirstElement;
            view.num_elements = buffer.Anonymous2.NumElements;
        },
        D3D11_RTV_DIMENSION_TEXTURE1D => unsafe {
            view.mip_slice = desc.Anonymous.Texture1D.MipSlice;
        },
        D3D11_RTV_DIMENSION_TEXTURE1DARRAY => unsafe {
            let array = desc.Anonymous.Texture1DArray;
            view.mip_slice = array.MipSlice;
            view.first_array_slice = array.FirstArraySlice;
            view.array_size = array.ArraySize;
        },
        D3D11_RTV_DIMENSION_TEXTURE2D => unsafe {
            view.mip_slice = desc.Anonymous.Texture2D.MipSlice;
        },
        D3D11_RTV_DIMENSION_TEXTURE2DARRAY => unsafe {
            let array = desc.Anonymous.Texture2DArray;
            view.mip_slice = array.MipSlice;
            view.first_array_slice = array.FirstArraySlice;
            view.array_size = array.ArraySize;
        },
        D3D11_RTV_DIMENSION_TEXTURE2DMS => unsafe {
            let _ = desc.Anonymous.Texture2DMS.UnusedField_NothingToDefine;
        },
        D3D11_RTV_DIMENSION_TEXTURE2DMSARRAY => unsafe {
            let array = desc.Anonymous.Texture2DMSArray;
            view.first_array_slice = array.FirstArraySlice;
            view.array_size = array.ArraySize;
        },
        D3D11_RTV_DIMENSION_TEXTURE3D => unsafe {
            let volume = desc.Anonymous.Texture3D;
            view.mip_slice = volume.MipSlice;
            view.first_w_slice = volume.FirstWSlice;
            view.w_size = volume.WSize;
        },
        other => {
            return Err(format!(
                "Direct3D 11 render target view dimension {} is not supported yet",
                other.0
            ));
        }
    };
    Ok(md::View {
        resource,
        kind: md::ViewKind::RenderTarget,
        desc: view,
    })
}

pub(super) fn depth_stencil_view_from_windows(
    resource: ObjectId,
    desc: &D3D11_DEPTH_STENCIL_VIEW_DESC,
) -> Result<md::View, String> {
    let mut view = md::ViewDesc {
        format: desc.Format.0 as u32,
        dimension: desc.ViewDimension.0 as u32,
        flags: desc.Flags,
        ..Default::default()
    };
    match desc.ViewDimension {
        D3D11_DSV_DIMENSION_TEXTURE1D => unsafe {
            view.mip_slice = desc.Anonymous.Texture1D.MipSlice;
        },
        D3D11_DSV_DIMENSION_TEXTURE1DARRAY => unsafe {
            let array = desc.Anonymous.Texture1DArray;
            view.mip_slice = array.MipSlice;
            view.first_array_slice = array.FirstArraySlice;
            view.array_size = array.ArraySize;
        },
        D3D11_DSV_DIMENSION_TEXTURE2D => unsafe {
            view.mip_slice = desc.Anonymous.Texture2D.MipSlice;
        },
        D3D11_DSV_DIMENSION_TEXTURE2DARRAY => unsafe {
            let array = desc.Anonymous.Texture2DArray;
            view.mip_slice = array.MipSlice;
            view.first_array_slice = array.FirstArraySlice;
            view.array_size = array.ArraySize;
        },
        D3D11_DSV_DIMENSION_TEXTURE2DMS => unsafe {
            let _ = desc.Anonymous.Texture2DMS.UnusedField_NothingToDefine;
        },
        D3D11_DSV_DIMENSION_TEXTURE2DMSARRAY => unsafe {
            let array = desc.Anonymous.Texture2DMSArray;
            view.first_array_slice = array.FirstArraySlice;
            view.array_size = array.ArraySize;
        },
        other => {
            return Err(format!(
                "Direct3D 11 depth stencil view dimension {} is not supported yet",
                other.0
            ));
        }
    };
    Ok(md::View {
        resource,
        kind: md::ViewKind::DepthStencil,
        desc: view,
    })
}

pub(super) fn shader_resource_view_from_windows(
    resource: ObjectId,
    desc: &D3D11_SHADER_RESOURCE_VIEW_DESC,
) -> Result<md::View, String> {
    let mut view = md::ViewDesc {
        format: desc.Format.0 as u32,
        dimension: desc.ViewDimension.0 as u32,
        ..Default::default()
    };
    if desc.ViewDimension == D3D_SRV_DIMENSION_TEXTURE1D {
        unsafe {
            let texture = desc.Anonymous.Texture1D;
            view.most_detailed_mip = texture.MostDetailedMip;
            view.mip_levels = texture.MipLevels;
        }
    } else if desc.ViewDimension == D3D_SRV_DIMENSION_TEXTURE1DARRAY {
        unsafe {
            let array = desc.Anonymous.Texture1DArray;
            view.most_detailed_mip = array.MostDetailedMip;
            view.mip_levels = array.MipLevels;
            view.first_array_slice = array.FirstArraySlice;
            view.array_size = array.ArraySize;
        }
    } else if desc.ViewDimension == D3D_SRV_DIMENSION_TEXTURE2D {
        unsafe {
            let texture = desc.Anonymous.Texture2D;
            view.most_detailed_mip = texture.MostDetailedMip;
            view.mip_levels = texture.MipLevels;
        }
    } else if desc.ViewDimension == D3D_SRV_DIMENSION_TEXTURE2DARRAY {
        unsafe {
            let array = desc.Anonymous.Texture2DArray;
            view.most_detailed_mip = array.MostDetailedMip;
            view.mip_levels = array.MipLevels;
            view.first_array_slice = array.FirstArraySlice;
            view.array_size = array.ArraySize;
        }
    } else if desc.ViewDimension == D3D_SRV_DIMENSION_TEXTURE2DMS {
        unsafe {
            let _ = desc.Anonymous.Texture2DMS.UnusedField_NothingToDefine;
        }
    } else if desc.ViewDimension == D3D_SRV_DIMENSION_TEXTURE2DMSARRAY {
        unsafe {
            let array = desc.Anonymous.Texture2DMSArray;
            view.first_array_slice = array.FirstArraySlice;
            view.array_size = array.ArraySize;
        }
    } else if desc.ViewDimension == D3D_SRV_DIMENSION_TEXTURE3D {
        unsafe {
            let volume = desc.Anonymous.Texture3D;
            view.most_detailed_mip = volume.MostDetailedMip;
            view.mip_levels = volume.MipLevels;
        }
    } else if desc.ViewDimension == D3D_SRV_DIMENSION_TEXTURECUBE {
        unsafe {
            let cube = desc.Anonymous.TextureCube;
            view.most_detailed_mip = cube.MostDetailedMip;
            view.mip_levels = cube.MipLevels;
        }
    } else if desc.ViewDimension == D3D_SRV_DIMENSION_TEXTURECUBEARRAY {
        unsafe {
            let cube = desc.Anonymous.TextureCubeArray;
            view.most_detailed_mip = cube.MostDetailedMip;
            view.mip_levels = cube.MipLevels;
            view.first_array_slice = cube.First2DArrayFace;
            view.array_size = cube.NumCubes;
        }
    } else if desc.ViewDimension == D3D_SRV_DIMENSION_BUFFER
        || desc.ViewDimension == D3D_SRV_DIMENSION_BUFFEREX
    {
        unsafe {
            let buffer = desc.Anonymous.Buffer;
            view.first_element = buffer.Anonymous1.FirstElement;
            view.num_elements = buffer.Anonymous2.NumElements;
            if desc.ViewDimension == D3D_SRV_DIMENSION_BUFFEREX {
                view.flags = desc.Anonymous.BufferEx.Flags;
            }
        }
    } else if desc.ViewDimension == D3D_SRV_DIMENSION_UNKNOWN {
    } else {
        return Err(format!(
            "Direct3D 11 shader resource view dimension {} is not supported yet",
            desc.ViewDimension.0
        ));
    }
    Ok(md::View {
        resource,
        kind: md::ViewKind::ShaderResource,
        desc: view,
    })
}

pub(super) fn unordered_access_view_from_windows(
    resource: ObjectId,
    desc: &D3D11_UNORDERED_ACCESS_VIEW_DESC,
) -> Result<md::View, String> {
    let mut view = md::ViewDesc {
        format: desc.Format.0 as u32,
        dimension: desc.ViewDimension.0 as u32,
        ..Default::default()
    };
    match desc.ViewDimension {
        D3D11_UAV_DIMENSION_BUFFER => unsafe {
            let buffer = desc.Anonymous.Buffer;
            view.first_element = buffer.FirstElement;
            view.num_elements = buffer.NumElements;
            view.flags = buffer.Flags;
        },
        D3D11_UAV_DIMENSION_TEXTURE1D => unsafe {
            view.mip_slice = desc.Anonymous.Texture1D.MipSlice;
        },
        D3D11_UAV_DIMENSION_TEXTURE1DARRAY => unsafe {
            let array = desc.Anonymous.Texture1DArray;
            view.mip_slice = array.MipSlice;
            view.first_array_slice = array.FirstArraySlice;
            view.array_size = array.ArraySize;
        },
        D3D11_UAV_DIMENSION_TEXTURE2D => unsafe {
            view.mip_slice = desc.Anonymous.Texture2D.MipSlice;
        },
        D3D11_UAV_DIMENSION_TEXTURE2DARRAY => unsafe {
            let array = desc.Anonymous.Texture2DArray;
            view.mip_slice = array.MipSlice;
            view.first_array_slice = array.FirstArraySlice;
            view.array_size = array.ArraySize;
        },
        D3D11_UAV_DIMENSION_TEXTURE3D => unsafe {
            let volume = desc.Anonymous.Texture3D;
            view.mip_slice = volume.MipSlice;
            view.first_w_slice = volume.FirstWSlice;
            view.w_size = volume.WSize;
        },
        other => {
            return Err(format!(
                "Direct3D 11 unordered access view dimension {} is not supported yet",
                other.0
            ));
        }
    }
    Ok(md::View {
        resource,
        kind: md::ViewKind::UnorderedAccess,
        desc: view,
    })
}

pub(super) fn render_target_view1_from_windows(
    resource: ObjectId,
    desc: &D3D11_RENDER_TARGET_VIEW_DESC1,
) -> Result<md::View, String> {
    let mut view = md::ViewDesc {
        format: desc.Format.0 as u32,
        dimension: desc.ViewDimension.0 as u32,
        ..Default::default()
    };
    match desc.ViewDimension {
        D3D11_RTV_DIMENSION_BUFFER => unsafe {
            let buffer = desc.Anonymous.Buffer;
            view.first_element = buffer.Anonymous1.FirstElement;
            view.num_elements = buffer.Anonymous2.NumElements;
        },
        D3D11_RTV_DIMENSION_TEXTURE1D => unsafe {
            view.mip_slice = desc.Anonymous.Texture1D.MipSlice;
        },
        D3D11_RTV_DIMENSION_TEXTURE1DARRAY => unsafe {
            let array = desc.Anonymous.Texture1DArray;
            view.mip_slice = array.MipSlice;
            view.first_array_slice = array.FirstArraySlice;
            view.array_size = array.ArraySize;
        },
        D3D11_RTV_DIMENSION_TEXTURE2D => unsafe {
            let texture = desc.Anonymous.Texture2D;
            view.mip_slice = texture.MipSlice;
            view.plane_slice = texture.PlaneSlice;
        },
        D3D11_RTV_DIMENSION_TEXTURE2DARRAY => unsafe {
            let array = desc.Anonymous.Texture2DArray;
            view.mip_slice = array.MipSlice;
            view.first_array_slice = array.FirstArraySlice;
            view.array_size = array.ArraySize;
            view.plane_slice = array.PlaneSlice;
        },
        D3D11_RTV_DIMENSION_TEXTURE2DMS => unsafe {
            let _ = desc.Anonymous.Texture2DMS.UnusedField_NothingToDefine;
        },
        D3D11_RTV_DIMENSION_TEXTURE2DMSARRAY => unsafe {
            let array = desc.Anonymous.Texture2DMSArray;
            view.first_array_slice = array.FirstArraySlice;
            view.array_size = array.ArraySize;
        },
        D3D11_RTV_DIMENSION_TEXTURE3D => unsafe {
            let volume = desc.Anonymous.Texture3D;
            view.mip_slice = volume.MipSlice;
            view.first_w_slice = volume.FirstWSlice;
            view.w_size = volume.WSize;
        },
        other => {
            return Err(format!(
                "Direct3D 11 render target view dimension {} is not supported yet",
                other.0
            ));
        }
    }
    Ok(md::View {
        resource,
        kind: md::ViewKind::RenderTarget,
        desc: view,
    })
}

pub(super) fn shader_resource_view1_from_windows(
    resource: ObjectId,
    desc: &D3D11_SHADER_RESOURCE_VIEW_DESC1,
) -> Result<md::View, String> {
    let mut view = md::ViewDesc {
        format: desc.Format.0 as u32,
        dimension: desc.ViewDimension.0 as u32,
        ..Default::default()
    };
    match desc.ViewDimension {
        D3D_SRV_DIMENSION_BUFFER | D3D_SRV_DIMENSION_BUFFEREX => unsafe {
            let buffer = desc.Anonymous.Buffer;
            view.first_element = buffer.Anonymous1.FirstElement;
            view.num_elements = buffer.Anonymous2.NumElements;
            if desc.ViewDimension == D3D_SRV_DIMENSION_BUFFEREX {
                view.flags = desc.Anonymous.BufferEx.Flags;
            }
        },
        D3D_SRV_DIMENSION_TEXTURE1D => unsafe {
            let texture = desc.Anonymous.Texture1D;
            view.most_detailed_mip = texture.MostDetailedMip;
            view.mip_levels = texture.MipLevels;
        },
        D3D_SRV_DIMENSION_TEXTURE1DARRAY => unsafe {
            let array = desc.Anonymous.Texture1DArray;
            view.most_detailed_mip = array.MostDetailedMip;
            view.mip_levels = array.MipLevels;
            view.first_array_slice = array.FirstArraySlice;
            view.array_size = array.ArraySize;
        },
        D3D_SRV_DIMENSION_TEXTURE2D => unsafe {
            let texture = desc.Anonymous.Texture2D;
            view.most_detailed_mip = texture.MostDetailedMip;
            view.mip_levels = texture.MipLevels;
            view.plane_slice = texture.PlaneSlice;
        },
        D3D_SRV_DIMENSION_TEXTURE2DARRAY => unsafe {
            let array = desc.Anonymous.Texture2DArray;
            view.most_detailed_mip = array.MostDetailedMip;
            view.mip_levels = array.MipLevels;
            view.first_array_slice = array.FirstArraySlice;
            view.array_size = array.ArraySize;
            view.plane_slice = array.PlaneSlice;
        },
        D3D_SRV_DIMENSION_TEXTURE2DMS => unsafe {
            let _ = desc.Anonymous.Texture2DMS.UnusedField_NothingToDefine;
        },
        D3D_SRV_DIMENSION_TEXTURE2DMSARRAY => unsafe {
            let array = desc.Anonymous.Texture2DMSArray;
            view.first_array_slice = array.FirstArraySlice;
            view.array_size = array.ArraySize;
        },
        D3D_SRV_DIMENSION_TEXTURE3D => unsafe {
            let volume = desc.Anonymous.Texture3D;
            view.most_detailed_mip = volume.MostDetailedMip;
            view.mip_levels = volume.MipLevels;
        },
        D3D_SRV_DIMENSION_TEXTURECUBE => unsafe {
            let cube = desc.Anonymous.TextureCube;
            view.most_detailed_mip = cube.MostDetailedMip;
            view.mip_levels = cube.MipLevels;
        },
        D3D_SRV_DIMENSION_TEXTURECUBEARRAY => unsafe {
            let cube = desc.Anonymous.TextureCubeArray;
            view.most_detailed_mip = cube.MostDetailedMip;
            view.mip_levels = cube.MipLevels;
            view.first_array_slice = cube.First2DArrayFace;
            view.array_size = cube.NumCubes;
        },
        D3D_SRV_DIMENSION_UNKNOWN => {}
        other => {
            return Err(format!(
                "Direct3D 11 shader resource view dimension {} is not supported yet",
                other.0
            ));
        }
    }
    Ok(md::View {
        resource,
        kind: md::ViewKind::ShaderResource,
        desc: view,
    })
}

pub(super) fn unordered_access_view1_from_windows(
    resource: ObjectId,
    desc: &D3D11_UNORDERED_ACCESS_VIEW_DESC1,
) -> Result<md::View, String> {
    let mut view = md::ViewDesc {
        format: desc.Format.0 as u32,
        dimension: desc.ViewDimension.0 as u32,
        ..Default::default()
    };
    match desc.ViewDimension {
        D3D11_UAV_DIMENSION_BUFFER => unsafe {
            let buffer = desc.Anonymous.Buffer;
            view.first_element = buffer.FirstElement;
            view.num_elements = buffer.NumElements;
            view.flags = buffer.Flags;
        },
        D3D11_UAV_DIMENSION_TEXTURE1D => unsafe {
            view.mip_slice = desc.Anonymous.Texture1D.MipSlice;
        },
        D3D11_UAV_DIMENSION_TEXTURE1DARRAY => unsafe {
            let array = desc.Anonymous.Texture1DArray;
            view.mip_slice = array.MipSlice;
            view.first_array_slice = array.FirstArraySlice;
            view.array_size = array.ArraySize;
        },
        D3D11_UAV_DIMENSION_TEXTURE2D => unsafe {
            let texture = desc.Anonymous.Texture2D;
            view.mip_slice = texture.MipSlice;
            view.plane_slice = texture.PlaneSlice;
        },
        D3D11_UAV_DIMENSION_TEXTURE2DARRAY => unsafe {
            let array = desc.Anonymous.Texture2DArray;
            view.mip_slice = array.MipSlice;
            view.first_array_slice = array.FirstArraySlice;
            view.array_size = array.ArraySize;
            view.plane_slice = array.PlaneSlice;
        },
        D3D11_UAV_DIMENSION_TEXTURE3D => unsafe {
            let volume = desc.Anonymous.Texture3D;
            view.mip_slice = volume.MipSlice;
            view.first_w_slice = volume.FirstWSlice;
            view.w_size = volume.WSize;
        },
        other => {
            return Err(format!(
                "Direct3D 11 unordered access view dimension {} is not supported yet",
                other.0
            ));
        }
    }
    Ok(md::View {
        resource,
        kind: md::ViewKind::UnorderedAccess,
        desc: view,
    })
}

pub(super) fn render_target_view1_to_windows(
    desc: &md::ViewDesc,
) -> Result<D3D11_RENDER_TARGET_VIEW_DESC1, String> {
    let mut result = D3D11_RENDER_TARGET_VIEW_DESC1 {
        Format: DXGI_FORMAT(desc.format as i32),
        ViewDimension: D3D11_RTV_DIMENSION(desc.dimension as i32),
        ..Default::default()
    };
    match desc.dimension {
        value if value == D3D11_RTV_DIMENSION_BUFFER.0 as u32 => {
            result.Anonymous.Buffer.Anonymous1.FirstElement = desc.first_element;
            result.Anonymous.Buffer.Anonymous2.NumElements = desc.num_elements;
        }
        value if value == D3D11_RTV_DIMENSION_TEXTURE1D.0 as u32 => {
            result.Anonymous.Texture1D.MipSlice = desc.mip_slice;
        }
        value if value == D3D11_RTV_DIMENSION_TEXTURE1DARRAY.0 as u32 => {
            result.Anonymous.Texture1DArray.MipSlice = desc.mip_slice;
            result.Anonymous.Texture1DArray.FirstArraySlice = desc.first_array_slice;
            result.Anonymous.Texture1DArray.ArraySize = desc.array_size;
        }
        value if value == D3D11_RTV_DIMENSION_TEXTURE2D.0 as u32 => {
            result.Anonymous.Texture2D.MipSlice = desc.mip_slice;
            result.Anonymous.Texture2D.PlaneSlice = desc.plane_slice;
        }
        value if value == D3D11_RTV_DIMENSION_TEXTURE2DARRAY.0 as u32 => {
            result.Anonymous.Texture2DArray.MipSlice = desc.mip_slice;
            result.Anonymous.Texture2DArray.FirstArraySlice = desc.first_array_slice;
            result.Anonymous.Texture2DArray.ArraySize = desc.array_size;
            result.Anonymous.Texture2DArray.PlaneSlice = desc.plane_slice;
        }
        value if value == D3D11_RTV_DIMENSION_TEXTURE2DMS.0 as u32 => {}
        value if value == D3D11_RTV_DIMENSION_TEXTURE2DMSARRAY.0 as u32 => {
            result.Anonymous.Texture2DMSArray.FirstArraySlice = desc.first_array_slice;
            result.Anonymous.Texture2DMSArray.ArraySize = desc.array_size;
        }
        value if value == D3D11_RTV_DIMENSION_TEXTURE3D.0 as u32 => {
            result.Anonymous.Texture3D.MipSlice = desc.mip_slice;
            result.Anonymous.Texture3D.FirstWSlice = desc.first_w_slice;
            result.Anonymous.Texture3D.WSize = desc.w_size;
        }
        value => {
            return Err(format!(
                "Direct3D 11 render target view dimension {value} is not supported yet"
            ));
        }
    }
    Ok(result)
}

pub(super) fn shader_resource_view1_to_windows(
    desc: &md::ViewDesc,
) -> Result<D3D11_SHADER_RESOURCE_VIEW_DESC1, String> {
    let dimension = D3D_SRV_DIMENSION(desc.dimension as i32);
    let mut result = D3D11_SHADER_RESOURCE_VIEW_DESC1 {
        Format: DXGI_FORMAT(desc.format as i32),
        ViewDimension: dimension,
        ..Default::default()
    };
    match dimension {
        D3D_SRV_DIMENSION_TEXTURE1D => {
            result.Anonymous.Texture1D.MostDetailedMip = desc.most_detailed_mip;
            result.Anonymous.Texture1D.MipLevels = desc.mip_levels;
        }
        D3D_SRV_DIMENSION_TEXTURE1DARRAY => {
            result.Anonymous.Texture1DArray.MostDetailedMip = desc.most_detailed_mip;
            result.Anonymous.Texture1DArray.MipLevels = desc.mip_levels;
            result.Anonymous.Texture1DArray.FirstArraySlice = desc.first_array_slice;
            result.Anonymous.Texture1DArray.ArraySize = desc.array_size;
        }
        D3D_SRV_DIMENSION_TEXTURE2D => {
            result.Anonymous.Texture2D.MostDetailedMip = desc.most_detailed_mip;
            result.Anonymous.Texture2D.MipLevels = desc.mip_levels;
            result.Anonymous.Texture2D.PlaneSlice = desc.plane_slice;
        }
        D3D_SRV_DIMENSION_TEXTURE2DARRAY => {
            result.Anonymous.Texture2DArray.MostDetailedMip = desc.most_detailed_mip;
            result.Anonymous.Texture2DArray.MipLevels = desc.mip_levels;
            result.Anonymous.Texture2DArray.FirstArraySlice = desc.first_array_slice;
            result.Anonymous.Texture2DArray.ArraySize = desc.array_size;
            result.Anonymous.Texture2DArray.PlaneSlice = desc.plane_slice;
        }
        D3D_SRV_DIMENSION_TEXTURE2DMS => {}
        D3D_SRV_DIMENSION_TEXTURE2DMSARRAY => {
            result.Anonymous.Texture2DMSArray.FirstArraySlice = desc.first_array_slice;
            result.Anonymous.Texture2DMSArray.ArraySize = desc.array_size;
        }
        D3D_SRV_DIMENSION_TEXTURE3D => {
            result.Anonymous.Texture3D.MostDetailedMip = desc.most_detailed_mip;
            result.Anonymous.Texture3D.MipLevels = desc.mip_levels;
        }
        D3D_SRV_DIMENSION_TEXTURECUBE => {
            result.Anonymous.TextureCube.MostDetailedMip = desc.most_detailed_mip;
            result.Anonymous.TextureCube.MipLevels = desc.mip_levels;
        }
        D3D_SRV_DIMENSION_TEXTURECUBEARRAY => {
            result.Anonymous.TextureCubeArray.MostDetailedMip = desc.most_detailed_mip;
            result.Anonymous.TextureCubeArray.MipLevels = desc.mip_levels;
            result.Anonymous.TextureCubeArray.First2DArrayFace = desc.first_array_slice;
            result.Anonymous.TextureCubeArray.NumCubes = desc.array_size;
        }
        D3D_SRV_DIMENSION_BUFFER => {
            result.Anonymous.Buffer.Anonymous1.FirstElement = desc.first_element;
            result.Anonymous.Buffer.Anonymous2.NumElements = desc.num_elements;
        }
        D3D_SRV_DIMENSION_BUFFEREX => {
            result.Anonymous.BufferEx.FirstElement = desc.first_element;
            result.Anonymous.BufferEx.NumElements = desc.num_elements;
            result.Anonymous.BufferEx.Flags = desc.flags;
        }
        D3D_SRV_DIMENSION_UNKNOWN => {}
        other => {
            return Err(format!(
                "Direct3D 11 shader resource view dimension {} is not supported yet",
                other.0
            ));
        }
    }
    Ok(result)
}

pub(super) fn unordered_access_view1_to_windows(
    desc: &md::ViewDesc,
) -> Result<D3D11_UNORDERED_ACCESS_VIEW_DESC1, String> {
    let mut result = D3D11_UNORDERED_ACCESS_VIEW_DESC1 {
        Format: DXGI_FORMAT(desc.format as i32),
        ViewDimension: D3D11_UAV_DIMENSION(desc.dimension as i32),
        ..Default::default()
    };
    match desc.dimension {
        value if value == D3D11_UAV_DIMENSION_BUFFER.0 as u32 => {
            result.Anonymous.Buffer.FirstElement = desc.first_element;
            result.Anonymous.Buffer.NumElements = desc.num_elements;
            result.Anonymous.Buffer.Flags = desc.flags;
        }
        value if value == D3D11_UAV_DIMENSION_TEXTURE1D.0 as u32 => {
            result.Anonymous.Texture1D.MipSlice = desc.mip_slice;
        }
        value if value == D3D11_UAV_DIMENSION_TEXTURE1DARRAY.0 as u32 => {
            result.Anonymous.Texture1DArray.MipSlice = desc.mip_slice;
            result.Anonymous.Texture1DArray.FirstArraySlice = desc.first_array_slice;
            result.Anonymous.Texture1DArray.ArraySize = desc.array_size;
        }
        value if value == D3D11_UAV_DIMENSION_TEXTURE2D.0 as u32 => {
            result.Anonymous.Texture2D.MipSlice = desc.mip_slice;
            result.Anonymous.Texture2D.PlaneSlice = desc.plane_slice;
        }
        value if value == D3D11_UAV_DIMENSION_TEXTURE2DARRAY.0 as u32 => {
            result.Anonymous.Texture2DArray.MipSlice = desc.mip_slice;
            result.Anonymous.Texture2DArray.FirstArraySlice = desc.first_array_slice;
            result.Anonymous.Texture2DArray.ArraySize = desc.array_size;
            result.Anonymous.Texture2DArray.PlaneSlice = desc.plane_slice;
        }
        value if value == D3D11_UAV_DIMENSION_TEXTURE3D.0 as u32 => {
            result.Anonymous.Texture3D.MipSlice = desc.mip_slice;
            result.Anonymous.Texture3D.FirstWSlice = desc.first_w_slice;
            result.Anonymous.Texture3D.WSize = desc.w_size;
        }
        value => {
            return Err(format!(
                "Direct3D 11 unordered access view dimension {value} is not supported yet"
            ));
        }
    }
    Ok(result)
}

pub(super) enum WindowsViewDesc {
    RenderTarget(D3D11_RENDER_TARGET_VIEW_DESC),
    RenderTarget1(D3D11_RENDER_TARGET_VIEW_DESC1),
    DepthStencil(D3D11_DEPTH_STENCIL_VIEW_DESC),
    ShaderResource(D3D11_SHADER_RESOURCE_VIEW_DESC),
    ShaderResource1(D3D11_SHADER_RESOURCE_VIEW_DESC1),
    UnorderedAccess(D3D11_UNORDERED_ACCESS_VIEW_DESC),
    UnorderedAccess1(D3D11_UNORDERED_ACCESS_VIEW_DESC1),
}

pub(super) fn render_target_view_to_windows(
    desc: &md::ViewDesc,
) -> Result<D3D11_RENDER_TARGET_VIEW_DESC, String> {
    let mut result = D3D11_RENDER_TARGET_VIEW_DESC {
        Format: DXGI_FORMAT(desc.format as i32),
        ViewDimension: D3D11_RTV_DIMENSION(desc.dimension as i32),
        ..Default::default()
    };
    match desc.dimension {
        value if value == D3D11_RTV_DIMENSION_BUFFER.0 as u32 => {
            result.Anonymous.Buffer.Anonymous1.FirstElement = desc.first_element;
            result.Anonymous.Buffer.Anonymous2.NumElements = desc.num_elements;
        }
        value if value == D3D11_RTV_DIMENSION_TEXTURE1D.0 as u32 => {
            result.Anonymous.Texture1D.MipSlice = desc.mip_slice;
        }
        value if value == D3D11_RTV_DIMENSION_TEXTURE1DARRAY.0 as u32 => {
            result.Anonymous.Texture1DArray.MipSlice = desc.mip_slice;
            result.Anonymous.Texture1DArray.FirstArraySlice = desc.first_array_slice;
            result.Anonymous.Texture1DArray.ArraySize = desc.array_size;
        }
        value if value == D3D11_RTV_DIMENSION_TEXTURE2D.0 as u32 => {
            result.Anonymous.Texture2D.MipSlice = desc.mip_slice;
        }
        value if value == D3D11_RTV_DIMENSION_TEXTURE2DARRAY.0 as u32 => {
            result.Anonymous.Texture2DArray.MipSlice = desc.mip_slice;
            result.Anonymous.Texture2DArray.FirstArraySlice = desc.first_array_slice;
            result.Anonymous.Texture2DArray.ArraySize = desc.array_size;
        }
        value if value == D3D11_RTV_DIMENSION_TEXTURE2DMS.0 as u32 => {}
        value if value == D3D11_RTV_DIMENSION_TEXTURE2DMSARRAY.0 as u32 => {
            result.Anonymous.Texture2DMSArray.FirstArraySlice = desc.first_array_slice;
            result.Anonymous.Texture2DMSArray.ArraySize = desc.array_size;
        }
        value if value == D3D11_RTV_DIMENSION_TEXTURE3D.0 as u32 => {
            result.Anonymous.Texture3D.MipSlice = desc.mip_slice;
            result.Anonymous.Texture3D.FirstWSlice = desc.first_w_slice;
            result.Anonymous.Texture3D.WSize = desc.w_size;
        }
        value => {
            return Err(format!(
                "Direct3D 11 render target view dimension {value} is not supported yet"
            ));
        }
    }
    Ok(result)
}

pub(super) fn depth_stencil_view_to_windows(
    desc: &md::ViewDesc,
) -> Result<D3D11_DEPTH_STENCIL_VIEW_DESC, String> {
    let mut result = D3D11_DEPTH_STENCIL_VIEW_DESC {
        Format: DXGI_FORMAT(desc.format as i32),
        ViewDimension: D3D11_DSV_DIMENSION(desc.dimension as i32),
        Flags: desc.flags,
        ..Default::default()
    };
    match desc.dimension {
        value if value == D3D11_DSV_DIMENSION_TEXTURE1D.0 as u32 => {
            result.Anonymous.Texture1D.MipSlice = desc.mip_slice;
        }
        value if value == D3D11_DSV_DIMENSION_TEXTURE1DARRAY.0 as u32 => {
            result.Anonymous.Texture1DArray.MipSlice = desc.mip_slice;
            result.Anonymous.Texture1DArray.FirstArraySlice = desc.first_array_slice;
            result.Anonymous.Texture1DArray.ArraySize = desc.array_size;
        }
        value if value == D3D11_DSV_DIMENSION_TEXTURE2D.0 as u32 => {
            result.Anonymous.Texture2D.MipSlice = desc.mip_slice;
        }
        value if value == D3D11_DSV_DIMENSION_TEXTURE2DARRAY.0 as u32 => {
            result.Anonymous.Texture2DArray.MipSlice = desc.mip_slice;
            result.Anonymous.Texture2DArray.FirstArraySlice = desc.first_array_slice;
            result.Anonymous.Texture2DArray.ArraySize = desc.array_size;
        }
        value if value == D3D11_DSV_DIMENSION_TEXTURE2DMS.0 as u32 => {}
        value if value == D3D11_DSV_DIMENSION_TEXTURE2DMSARRAY.0 as u32 => {
            result.Anonymous.Texture2DMSArray.FirstArraySlice = desc.first_array_slice;
            result.Anonymous.Texture2DMSArray.ArraySize = desc.array_size;
        }
        value => {
            return Err(format!(
                "Direct3D 11 depth stencil view dimension {value} is not supported yet"
            ));
        }
    }
    Ok(result)
}

pub(super) fn shader_resource_view_to_windows(
    desc: &md::ViewDesc,
) -> Result<D3D11_SHADER_RESOURCE_VIEW_DESC, String> {
    let dimension = D3D_SRV_DIMENSION(desc.dimension as i32);
    let mut result = D3D11_SHADER_RESOURCE_VIEW_DESC {
        Format: DXGI_FORMAT(desc.format as i32),
        ViewDimension: dimension,
        ..Default::default()
    };
    match dimension {
        D3D_SRV_DIMENSION_TEXTURE1D => {
            result.Anonymous.Texture1D.MostDetailedMip = desc.most_detailed_mip;
            result.Anonymous.Texture1D.MipLevels = desc.mip_levels;
        }
        D3D_SRV_DIMENSION_TEXTURE1DARRAY => {
            result.Anonymous.Texture1DArray.MostDetailedMip = desc.most_detailed_mip;
            result.Anonymous.Texture1DArray.MipLevels = desc.mip_levels;
            result.Anonymous.Texture1DArray.FirstArraySlice = desc.first_array_slice;
            result.Anonymous.Texture1DArray.ArraySize = desc.array_size;
        }
        D3D_SRV_DIMENSION_TEXTURE2D => {
            result.Anonymous.Texture2D.MostDetailedMip = desc.most_detailed_mip;
            result.Anonymous.Texture2D.MipLevels = desc.mip_levels;
        }
        D3D_SRV_DIMENSION_TEXTURE2DARRAY => {
            result.Anonymous.Texture2DArray.MostDetailedMip = desc.most_detailed_mip;
            result.Anonymous.Texture2DArray.MipLevels = desc.mip_levels;
            result.Anonymous.Texture2DArray.FirstArraySlice = desc.first_array_slice;
            result.Anonymous.Texture2DArray.ArraySize = desc.array_size;
        }
        D3D_SRV_DIMENSION_TEXTURE2DMS => {}
        D3D_SRV_DIMENSION_TEXTURE2DMSARRAY => {
            result.Anonymous.Texture2DMSArray.FirstArraySlice = desc.first_array_slice;
            result.Anonymous.Texture2DMSArray.ArraySize = desc.array_size;
        }
        D3D_SRV_DIMENSION_TEXTURE3D => {
            result.Anonymous.Texture3D.MostDetailedMip = desc.most_detailed_mip;
            result.Anonymous.Texture3D.MipLevels = desc.mip_levels;
        }
        D3D_SRV_DIMENSION_TEXTURECUBE => {
            result.Anonymous.TextureCube.MostDetailedMip = desc.most_detailed_mip;
            result.Anonymous.TextureCube.MipLevels = desc.mip_levels;
        }
        D3D_SRV_DIMENSION_TEXTURECUBEARRAY => {
            result.Anonymous.TextureCubeArray.MostDetailedMip = desc.most_detailed_mip;
            result.Anonymous.TextureCubeArray.MipLevels = desc.mip_levels;
            result.Anonymous.TextureCubeArray.First2DArrayFace = desc.first_array_slice;
            result.Anonymous.TextureCubeArray.NumCubes = desc.array_size;
        }
        D3D_SRV_DIMENSION_BUFFER => {
            result.Anonymous.Buffer.Anonymous1.FirstElement = desc.first_element;
            result.Anonymous.Buffer.Anonymous2.NumElements = desc.num_elements;
        }
        D3D_SRV_DIMENSION_BUFFEREX => {
            result.Anonymous.BufferEx.FirstElement = desc.first_element;
            result.Anonymous.BufferEx.NumElements = desc.num_elements;
            result.Anonymous.BufferEx.Flags = desc.flags;
        }
        D3D_SRV_DIMENSION_UNKNOWN => {}
        other => {
            return Err(format!(
                "Direct3D 11 shader resource view dimension {} is not supported yet",
                other.0
            ));
        }
    }
    Ok(result)
}

pub(super) fn unordered_access_view_to_windows(
    desc: &md::ViewDesc,
) -> Result<D3D11_UNORDERED_ACCESS_VIEW_DESC, String> {
    let mut result = D3D11_UNORDERED_ACCESS_VIEW_DESC {
        Format: DXGI_FORMAT(desc.format as i32),
        ViewDimension: D3D11_UAV_DIMENSION(desc.dimension as i32),
        ..Default::default()
    };
    match desc.dimension {
        value if value == D3D11_UAV_DIMENSION_BUFFER.0 as u32 => {
            result.Anonymous.Buffer.FirstElement = desc.first_element;
            result.Anonymous.Buffer.NumElements = desc.num_elements;
            result.Anonymous.Buffer.Flags = desc.flags;
        }
        value if value == D3D11_UAV_DIMENSION_TEXTURE1D.0 as u32 => {
            result.Anonymous.Texture1D.MipSlice = desc.mip_slice;
        }
        value if value == D3D11_UAV_DIMENSION_TEXTURE1DARRAY.0 as u32 => {
            result.Anonymous.Texture1DArray.MipSlice = desc.mip_slice;
            result.Anonymous.Texture1DArray.FirstArraySlice = desc.first_array_slice;
            result.Anonymous.Texture1DArray.ArraySize = desc.array_size;
        }
        value if value == D3D11_UAV_DIMENSION_TEXTURE2D.0 as u32 => {
            result.Anonymous.Texture2D.MipSlice = desc.mip_slice;
        }
        value if value == D3D11_UAV_DIMENSION_TEXTURE2DARRAY.0 as u32 => {
            result.Anonymous.Texture2DArray.MipSlice = desc.mip_slice;
            result.Anonymous.Texture2DArray.FirstArraySlice = desc.first_array_slice;
            result.Anonymous.Texture2DArray.ArraySize = desc.array_size;
        }
        value if value == D3D11_UAV_DIMENSION_TEXTURE3D.0 as u32 => {
            result.Anonymous.Texture3D.MipSlice = desc.mip_slice;
            result.Anonymous.Texture3D.FirstWSlice = desc.first_w_slice;
            result.Anonymous.Texture3D.WSize = desc.w_size;
        }
        value => {
            return Err(format!(
                "Direct3D 11 unordered access view dimension {value} is not supported yet"
            ));
        }
    }
    Ok(result)
}

pub(super) fn view_to_windows(view: &md::View) -> Result<WindowsViewDesc, String> {
    let version1 = view.desc.plane_slice != 0;
    match view.kind {
        md::ViewKind::RenderTarget if version1 => Ok(WindowsViewDesc::RenderTarget1(
            render_target_view1_to_windows(&view.desc)?,
        )),
        md::ViewKind::RenderTarget => Ok(WindowsViewDesc::RenderTarget(
            render_target_view_to_windows(&view.desc)?,
        )),
        md::ViewKind::DepthStencil => Ok(WindowsViewDesc::DepthStencil(
            depth_stencil_view_to_windows(&view.desc)?,
        )),
        md::ViewKind::ShaderResource if version1 => Ok(WindowsViewDesc::ShaderResource1(
            shader_resource_view1_to_windows(&view.desc)?,
        )),
        md::ViewKind::ShaderResource => Ok(WindowsViewDesc::ShaderResource(
            shader_resource_view_to_windows(&view.desc)?,
        )),
        md::ViewKind::UnorderedAccess if version1 => Ok(WindowsViewDesc::UnorderedAccess1(
            unordered_access_view1_to_windows(&view.desc)?,
        )),
        md::ViewKind::UnorderedAccess => Ok(WindowsViewDesc::UnorderedAccess(
            unordered_access_view_to_windows(&view.desc)?,
        )),
    }
}

pub(super) fn read_cstr(pointer: PCSTR) -> String {
    if pointer.0.is_null() {
        return String::new();
    }
    let mut length = 0usize;
    unsafe {
        while *pointer.0.add(length) != 0 {
            length += 1;
        }
        String::from_utf8_lossy(std::slice::from_raw_parts(pointer.0, length)).into_owned()
    }
}

pub(super) fn input_layout_from_windows(
    elements: *const D3D11_INPUT_ELEMENT_DESC,
    count: u32,
    bytecode: *const c_void,
    bytecode_length: usize,
) -> md::InputLayout {
    let mut converted = Vec::with_capacity(count as usize);
    if !elements.is_null() {
        for index in 0..count as usize {
            let element = unsafe { &*elements.add(index) };
            converted.push(md::InputElement {
                semantic_name: read_cstr(element.SemanticName),
                semantic_index: element.SemanticIndex,
                format: element.Format.0 as u32,
                input_slot: element.InputSlot,
                aligned_byte_offset: element.AlignedByteOffset,
                input_slot_class: element.InputSlotClass.0 as u32,
                instance_data_step_rate: element.InstanceDataStepRate,
            });
        }
    }
    let shader_bytecode = if bytecode.is_null() || bytecode_length == 0 {
        Vec::new()
    } else {
        unsafe { std::slice::from_raw_parts(bytecode.cast::<u8>(), bytecode_length) }.to_vec()
    };
    md::InputLayout {
        elements: converted,
        shader_bytecode,
    }
}

pub(super) fn rasterizer_from_windows(desc: &D3D11_RASTERIZER_DESC) -> md::RasterizerDesc {
    md::RasterizerDesc {
        fill_mode: desc.FillMode.0 as u32,
        cull_mode: desc.CullMode.0 as u32,
        front_counter_clockwise: desc.FrontCounterClockwise.as_bool(),
        depth_bias: desc.DepthBias,
        depth_bias_clamp: desc.DepthBiasClamp,
        slope_scaled_depth_bias: desc.SlopeScaledDepthBias,
        depth_clip_enable: desc.DepthClipEnable.as_bool(),
        scissor_enable: desc.ScissorEnable.as_bool(),
        multisample_enable: desc.MultisampleEnable.as_bool(),
        antialiased_line_enable: desc.AntialiasedLineEnable.as_bool(),
        forced_sample_count: 0,
        conservative_raster: 0,
    }
}

pub(super) fn rasterizer1_from_windows(desc: &D3D11_RASTERIZER_DESC1) -> md::RasterizerDesc {
    md::RasterizerDesc {
        fill_mode: desc.FillMode.0 as u32,
        cull_mode: desc.CullMode.0 as u32,
        front_counter_clockwise: desc.FrontCounterClockwise.as_bool(),
        depth_bias: desc.DepthBias,
        depth_bias_clamp: desc.DepthBiasClamp,
        slope_scaled_depth_bias: desc.SlopeScaledDepthBias,
        depth_clip_enable: desc.DepthClipEnable.as_bool(),
        scissor_enable: desc.ScissorEnable.as_bool(),
        multisample_enable: desc.MultisampleEnable.as_bool(),
        antialiased_line_enable: desc.AntialiasedLineEnable.as_bool(),
        forced_sample_count: desc.ForcedSampleCount,
        conservative_raster: 0,
    }
}

pub(super) fn rasterizer2_from_windows(desc: &D3D11_RASTERIZER_DESC2) -> md::RasterizerDesc {
    md::RasterizerDesc {
        fill_mode: desc.FillMode.0 as u32,
        cull_mode: desc.CullMode.0 as u32,
        front_counter_clockwise: desc.FrontCounterClockwise.as_bool(),
        depth_bias: desc.DepthBias,
        depth_bias_clamp: desc.DepthBiasClamp,
        slope_scaled_depth_bias: desc.SlopeScaledDepthBias,
        depth_clip_enable: desc.DepthClipEnable.as_bool(),
        scissor_enable: desc.ScissorEnable.as_bool(),
        multisample_enable: desc.MultisampleEnable.as_bool(),
        antialiased_line_enable: desc.AntialiasedLineEnable.as_bool(),
        forced_sample_count: desc.ForcedSampleCount,
        conservative_raster: desc.ConservativeRaster.0 as u32,
    }
}

pub(super) fn rasterizer_to_windows(desc: &md::RasterizerDesc) -> D3D11_RASTERIZER_DESC {
    D3D11_RASTERIZER_DESC {
        FillMode: D3D11_FILL_MODE(desc.fill_mode as i32),
        CullMode: D3D11_CULL_MODE(desc.cull_mode as i32),
        FrontCounterClockwise: BOOL::from(desc.front_counter_clockwise),
        DepthBias: desc.depth_bias,
        DepthBiasClamp: desc.depth_bias_clamp,
        SlopeScaledDepthBias: desc.slope_scaled_depth_bias,
        DepthClipEnable: BOOL::from(desc.depth_clip_enable),
        ScissorEnable: BOOL::from(desc.scissor_enable),
        MultisampleEnable: BOOL::from(desc.multisample_enable),
        AntialiasedLineEnable: BOOL::from(desc.antialiased_line_enable),
    }
}

pub(super) fn rasterizer1_to_windows(desc: &md::RasterizerDesc) -> D3D11_RASTERIZER_DESC1 {
    D3D11_RASTERIZER_DESC1 {
        FillMode: D3D11_FILL_MODE(desc.fill_mode as i32),
        CullMode: D3D11_CULL_MODE(desc.cull_mode as i32),
        FrontCounterClockwise: BOOL::from(desc.front_counter_clockwise),
        DepthBias: desc.depth_bias,
        DepthBiasClamp: desc.depth_bias_clamp,
        SlopeScaledDepthBias: desc.slope_scaled_depth_bias,
        DepthClipEnable: BOOL::from(desc.depth_clip_enable),
        ScissorEnable: BOOL::from(desc.scissor_enable),
        MultisampleEnable: BOOL::from(desc.multisample_enable),
        AntialiasedLineEnable: BOOL::from(desc.antialiased_line_enable),
        ForcedSampleCount: desc.forced_sample_count,
    }
}

pub(super) fn rasterizer2_to_windows(desc: &md::RasterizerDesc) -> D3D11_RASTERIZER_DESC2 {
    D3D11_RASTERIZER_DESC2 {
        FillMode: D3D11_FILL_MODE(desc.fill_mode as i32),
        CullMode: D3D11_CULL_MODE(desc.cull_mode as i32),
        FrontCounterClockwise: BOOL::from(desc.front_counter_clockwise),
        DepthBias: desc.depth_bias,
        DepthBiasClamp: desc.depth_bias_clamp,
        SlopeScaledDepthBias: desc.slope_scaled_depth_bias,
        DepthClipEnable: BOOL::from(desc.depth_clip_enable),
        ScissorEnable: BOOL::from(desc.scissor_enable),
        MultisampleEnable: BOOL::from(desc.multisample_enable),
        AntialiasedLineEnable: BOOL::from(desc.antialiased_line_enable),
        ForcedSampleCount: desc.forced_sample_count,
        ConservativeRaster: D3D11_CONSERVATIVE_RASTERIZATION_MODE(desc.conservative_raster as i32),
    }
}

pub(super) fn depth_stencil_state_from_windows(
    desc: &D3D11_DEPTH_STENCIL_DESC,
) -> md::DepthStencilDesc {
    md::DepthStencilDesc {
        depth_enable: desc.DepthEnable.as_bool(),
        depth_write_mask: desc.DepthWriteMask.0 as u32,
        depth_func: desc.DepthFunc.0 as u32,
        stencil_enable: desc.StencilEnable.as_bool(),
        stencil_read_mask: desc.StencilReadMask,
        stencil_write_mask: desc.StencilWriteMask,
        front_face: stencil_op_from_windows(&desc.FrontFace),
        back_face: stencil_op_from_windows(&desc.BackFace),
    }
}

fn stencil_op_from_windows(desc: &D3D11_DEPTH_STENCILOP_DESC) -> md::StencilOpDesc {
    md::StencilOpDesc {
        stencil_fail_op: desc.StencilFailOp.0 as u32,
        stencil_depth_fail_op: desc.StencilDepthFailOp.0 as u32,
        stencil_pass_op: desc.StencilPassOp.0 as u32,
        stencil_func: desc.StencilFunc.0 as u32,
    }
}

fn stencil_op_to_windows(desc: &md::StencilOpDesc) -> D3D11_DEPTH_STENCILOP_DESC {
    D3D11_DEPTH_STENCILOP_DESC {
        StencilFailOp: D3D11_STENCIL_OP(desc.stencil_fail_op as i32),
        StencilDepthFailOp: D3D11_STENCIL_OP(desc.stencil_depth_fail_op as i32),
        StencilPassOp: D3D11_STENCIL_OP(desc.stencil_pass_op as i32),
        StencilFunc: D3D11_COMPARISON_FUNC(desc.stencil_func as i32),
    }
}

pub(super) fn depth_stencil_state_to_windows(
    desc: &md::DepthStencilDesc,
) -> D3D11_DEPTH_STENCIL_DESC {
    D3D11_DEPTH_STENCIL_DESC {
        DepthEnable: BOOL::from(desc.depth_enable),
        DepthWriteMask: D3D11_DEPTH_WRITE_MASK(desc.depth_write_mask as i32),
        DepthFunc: D3D11_COMPARISON_FUNC(desc.depth_func as i32),
        StencilEnable: BOOL::from(desc.stencil_enable),
        StencilReadMask: desc.stencil_read_mask,
        StencilWriteMask: desc.stencil_write_mask,
        FrontFace: stencil_op_to_windows(&desc.front_face),
        BackFace: stencil_op_to_windows(&desc.back_face),
    }
}

pub(super) fn blend_from_windows(desc: &D3D11_BLEND_DESC) -> md::BlendDesc {
    let mut render_targets = [md::RenderTargetBlendDesc {
        blend_enable: false,
        src_blend: 0,
        dest_blend: 0,
        blend_op: 0,
        src_blend_alpha: 0,
        dest_blend_alpha: 0,
        blend_op_alpha: 0,
        render_target_write_mask: 0,
        logic_op_enable: false,
        logic_op: 0,
    }; 8];
    for (target, source) in render_targets.iter_mut().zip(desc.RenderTarget.iter()) {
        *target = md::RenderTargetBlendDesc {
            blend_enable: source.BlendEnable.as_bool(),
            src_blend: source.SrcBlend.0 as u32,
            dest_blend: source.DestBlend.0 as u32,
            blend_op: source.BlendOp.0 as u32,
            src_blend_alpha: source.SrcBlendAlpha.0 as u32,
            dest_blend_alpha: source.DestBlendAlpha.0 as u32,
            blend_op_alpha: source.BlendOpAlpha.0 as u32,
            render_target_write_mask: source.RenderTargetWriteMask,
            logic_op_enable: false,
            logic_op: 0,
        };
    }
    md::BlendDesc {
        alpha_to_coverage_enable: desc.AlphaToCoverageEnable.as_bool(),
        independent_blend_enable: desc.IndependentBlendEnable.as_bool(),
        render_targets,
    }
}

pub(super) fn blend_to_windows(desc: &md::BlendDesc) -> D3D11_BLEND_DESC {
    let mut result = D3D11_BLEND_DESC {
        AlphaToCoverageEnable: BOOL::from(desc.alpha_to_coverage_enable),
        IndependentBlendEnable: BOOL::from(desc.independent_blend_enable),
        ..Default::default()
    };
    for (target, source) in result
        .RenderTarget
        .iter_mut()
        .zip(desc.render_targets.iter())
    {
        *target = D3D11_RENDER_TARGET_BLEND_DESC {
            BlendEnable: BOOL::from(source.blend_enable),
            SrcBlend: D3D11_BLEND(source.src_blend as i32),
            DestBlend: D3D11_BLEND(source.dest_blend as i32),
            BlendOp: D3D11_BLEND_OP(source.blend_op as i32),
            SrcBlendAlpha: D3D11_BLEND(source.src_blend_alpha as i32),
            DestBlendAlpha: D3D11_BLEND(source.dest_blend_alpha as i32),
            BlendOpAlpha: D3D11_BLEND_OP(source.blend_op_alpha as i32),
            RenderTargetWriteMask: source.render_target_write_mask,
        };
    }
    result
}

pub(super) fn blend1_from_windows(desc: &D3D11_BLEND_DESC1) -> md::BlendDesc {
    let mut render_targets = [md::RenderTargetBlendDesc {
        blend_enable: false,
        src_blend: 0,
        dest_blend: 0,
        blend_op: 0,
        src_blend_alpha: 0,
        dest_blend_alpha: 0,
        blend_op_alpha: 0,
        render_target_write_mask: 0,
        logic_op_enable: false,
        logic_op: 0,
    }; 8];
    for (target, source) in render_targets.iter_mut().zip(desc.RenderTarget.iter()) {
        *target = md::RenderTargetBlendDesc {
            blend_enable: source.BlendEnable.as_bool(),
            src_blend: source.SrcBlend.0 as u32,
            dest_blend: source.DestBlend.0 as u32,
            blend_op: source.BlendOp.0 as u32,
            src_blend_alpha: source.SrcBlendAlpha.0 as u32,
            dest_blend_alpha: source.DestBlendAlpha.0 as u32,
            blend_op_alpha: source.BlendOpAlpha.0 as u32,
            render_target_write_mask: source.RenderTargetWriteMask,
            logic_op_enable: source.LogicOpEnable.as_bool(),
            logic_op: source.LogicOp.0 as u32,
        };
    }
    md::BlendDesc {
        alpha_to_coverage_enable: desc.AlphaToCoverageEnable.as_bool(),
        independent_blend_enable: desc.IndependentBlendEnable.as_bool(),
        render_targets,
    }
}

pub(super) fn blend1_to_windows(desc: &md::BlendDesc) -> D3D11_BLEND_DESC1 {
    let mut result = D3D11_BLEND_DESC1 {
        AlphaToCoverageEnable: BOOL::from(desc.alpha_to_coverage_enable),
        IndependentBlendEnable: BOOL::from(desc.independent_blend_enable),
        ..Default::default()
    };
    for (target, source) in result
        .RenderTarget
        .iter_mut()
        .zip(desc.render_targets.iter())
    {
        *target = D3D11_RENDER_TARGET_BLEND_DESC1 {
            BlendEnable: BOOL::from(source.blend_enable),
            LogicOpEnable: BOOL::from(source.logic_op_enable),
            SrcBlend: D3D11_BLEND(source.src_blend as i32),
            DestBlend: D3D11_BLEND(source.dest_blend as i32),
            BlendOp: D3D11_BLEND_OP(source.blend_op as i32),
            SrcBlendAlpha: D3D11_BLEND(source.src_blend_alpha as i32),
            DestBlendAlpha: D3D11_BLEND(source.dest_blend_alpha as i32),
            BlendOpAlpha: D3D11_BLEND_OP(source.blend_op_alpha as i32),
            LogicOp: D3D11_LOGIC_OP(source.logic_op as i32),
            RenderTargetWriteMask: source.render_target_write_mask,
        };
    }
    result
}

pub(super) fn sampler_from_windows(desc: &D3D11_SAMPLER_DESC) -> md::SamplerDesc {
    md::SamplerDesc {
        filter: desc.Filter.0 as u32,
        address_u: desc.AddressU.0 as u32,
        address_v: desc.AddressV.0 as u32,
        address_w: desc.AddressW.0 as u32,
        mip_lod_bias: desc.MipLODBias,
        max_anisotropy: desc.MaxAnisotropy,
        comparison_func: desc.ComparisonFunc.0 as u32,
        border_color: desc.BorderColor,
        min_lod: desc.MinLOD,
        max_lod: desc.MaxLOD,
    }
}

pub(super) fn sampler_to_windows(desc: &md::SamplerDesc) -> D3D11_SAMPLER_DESC {
    D3D11_SAMPLER_DESC {
        Filter: D3D11_FILTER(desc.filter as i32),
        AddressU: D3D11_TEXTURE_ADDRESS_MODE(desc.address_u as i32),
        AddressV: D3D11_TEXTURE_ADDRESS_MODE(desc.address_v as i32),
        AddressW: D3D11_TEXTURE_ADDRESS_MODE(desc.address_w as i32),
        MipLODBias: desc.mip_lod_bias,
        MaxAnisotropy: desc.max_anisotropy,
        ComparisonFunc: D3D11_COMPARISON_FUNC(desc.comparison_func as i32),
        BorderColor: desc.border_color,
        MinLOD: desc.min_lod,
        MaxLOD: desc.max_lod,
    }
}

pub(super) fn stream_output_from_windows(
    elements: *const D3D11_SO_DECLARATION_ENTRY,
    count: u32,
    strides: *const u32,
    stride_count: u32,
    rasterized_stream: u32,
) -> md::StreamOutputDeclaration {
    let mut converted = Vec::with_capacity(count as usize);
    if !elements.is_null() {
        for index in 0..count as usize {
            let element = unsafe { &*elements.add(index) };
            converted.push(md::StreamOutputElement {
                stream: element.Stream,
                semantic_name: read_cstr(element.SemanticName),
                semantic_index: element.SemanticIndex,
                start_component: element.StartComponent,
                component_count: element.ComponentCount,
                output_slot: element.OutputSlot,
            });
        }
    }
    let mut converted_strides = Vec::with_capacity(stride_count as usize);
    if !strides.is_null() {
        for index in 0..stride_count as usize {
            converted_strides.push(unsafe { *strides.add(index) });
        }
    }
    md::StreamOutputDeclaration {
        elements: converted,
        strides: converted_strides,
        rasterized_stream,
    }
}

pub(super) fn guid_to_model(guid: windows::core::GUID) -> [u8; 16] {
    crate::windows::agility::guid_to_model(guid)
}

pub(super) fn guid_from_model(bytes: [u8; 16]) -> windows::core::GUID {
    crate::windows::agility::guid_from_model(bytes)
}

fn rational_from_windows(
    value: windows::Win32::Graphics::Dxgi::Common::DXGI_RATIONAL,
) -> md::Rational {
    md::Rational {
        numerator: value.Numerator,
        denominator: value.Denominator,
    }
}

fn rational_to_windows(
    value: md::Rational,
) -> windows::Win32::Graphics::Dxgi::Common::DXGI_RATIONAL {
    windows::Win32::Graphics::Dxgi::Common::DXGI_RATIONAL {
        Numerator: value.numerator,
        Denominator: value.denominator,
    }
}

pub(super) fn rect_from_windows(
    rect: windows::Win32::Foundation::RECT,
) -> lampas_model::direct3d::Rect {
    lampas_model::direct3d::Rect {
        left: rect.left,
        top: rect.top,
        right: rect.right,
        bottom: rect.bottom,
    }
}

pub(super) fn rect_to_windows(
    rect: lampas_model::direct3d::Rect,
) -> windows::Win32::Foundation::RECT {
    windows::Win32::Foundation::RECT {
        left: rect.left,
        top: rect.top,
        right: rect.right,
        bottom: rect.bottom,
    }
}

pub(super) fn video_decoder_desc_from_windows(
    desc: &D3D11_VIDEO_DECODER_DESC,
) -> md::VideoDecoderDesc {
    md::VideoDecoderDesc {
        guid: guid_to_model(desc.Guid),
        sample_width: desc.SampleWidth,
        sample_height: desc.SampleHeight,
        output_format: desc.OutputFormat.0 as u32,
    }
}

pub(super) fn video_decoder_desc_to_windows(
    desc: &md::VideoDecoderDesc,
) -> D3D11_VIDEO_DECODER_DESC {
    D3D11_VIDEO_DECODER_DESC {
        Guid: guid_from_model(desc.guid),
        SampleWidth: desc.sample_width,
        SampleHeight: desc.sample_height,
        OutputFormat: DXGI_FORMAT(desc.output_format as i32),
    }
}

pub(super) fn video_decoder_config_from_windows(
    config: &D3D11_VIDEO_DECODER_CONFIG,
) -> md::VideoDecoderConfig {
    md::VideoDecoderConfig {
        bitstream_encryption: guid_to_model(config.guidConfigBitstreamEncryption),
        mb_control_encryption: guid_to_model(config.guidConfigMBcontrolEncryption),
        residual_difference_encryption: guid_to_model(config.guidConfigResidDiffEncryption),
        bitstream_raw: config.ConfigBitstreamRaw,
        mb_control_raster_order: config.ConfigMBcontrolRasterOrder,
        residual_difference_host: config.ConfigResidDiffHost,
        spatial_residual8: config.ConfigSpatialResid8,
        residual8_subtraction: config.ConfigResid8Subtraction,
        spatial_host8_or9_clipping: config.ConfigSpatialHost8or9Clipping,
        spatial_residual_interleaved: config.ConfigSpatialResidInterleaved,
        intra_residual_unsigned: config.ConfigIntraResidUnsigned,
        residual_difference_accelerator: config.ConfigResidDiffAccelerator,
        host_inverse_scan: config.ConfigHostInverseScan,
        specific_idct: config.ConfigSpecificIDCT,
        grouped_coefficients: config.Config4GroupedCoefs,
        min_render_target_buff_count: config.ConfigMinRenderTargetBuffCount,
        decoder_specific: config.ConfigDecoderSpecific,
    }
}

pub(super) fn video_decoder_config_to_windows(
    config: &md::VideoDecoderConfig,
) -> D3D11_VIDEO_DECODER_CONFIG {
    D3D11_VIDEO_DECODER_CONFIG {
        guidConfigBitstreamEncryption: guid_from_model(config.bitstream_encryption),
        guidConfigMBcontrolEncryption: guid_from_model(config.mb_control_encryption),
        guidConfigResidDiffEncryption: guid_from_model(config.residual_difference_encryption),
        ConfigBitstreamRaw: config.bitstream_raw,
        ConfigMBcontrolRasterOrder: config.mb_control_raster_order,
        ConfigResidDiffHost: config.residual_difference_host,
        ConfigSpatialResid8: config.spatial_residual8,
        ConfigResid8Subtraction: config.residual8_subtraction,
        ConfigSpatialHost8or9Clipping: config.spatial_host8_or9_clipping,
        ConfigSpatialResidInterleaved: config.spatial_residual_interleaved,
        ConfigIntraResidUnsigned: config.intra_residual_unsigned,
        ConfigResidDiffAccelerator: config.residual_difference_accelerator,
        ConfigHostInverseScan: config.host_inverse_scan,
        ConfigSpecificIDCT: config.specific_idct,
        Config4GroupedCoefs: config.grouped_coefficients,
        ConfigMinRenderTargetBuffCount: config.min_render_target_buff_count,
        ConfigDecoderSpecific: config.decoder_specific,
    }
}

pub(super) fn video_processor_content_desc_from_windows(
    desc: &D3D11_VIDEO_PROCESSOR_CONTENT_DESC,
) -> md::VideoProcessorContentDesc {
    md::VideoProcessorContentDesc {
        input_frame_format: desc.InputFrameFormat.0,
        input_frame_rate: rational_from_windows(desc.InputFrameRate),
        input_width: desc.InputWidth,
        input_height: desc.InputHeight,
        output_frame_rate: rational_from_windows(desc.OutputFrameRate),
        output_width: desc.OutputWidth,
        output_height: desc.OutputHeight,
        usage: desc.Usage.0,
    }
}

pub(super) fn video_processor_content_desc_to_windows(
    desc: &md::VideoProcessorContentDesc,
) -> D3D11_VIDEO_PROCESSOR_CONTENT_DESC {
    D3D11_VIDEO_PROCESSOR_CONTENT_DESC {
        InputFrameFormat: D3D11_VIDEO_FRAME_FORMAT(desc.input_frame_format),
        InputFrameRate: rational_to_windows(desc.input_frame_rate),
        InputWidth: desc.input_width,
        InputHeight: desc.input_height,
        OutputFrameRate: rational_to_windows(desc.output_frame_rate),
        OutputWidth: desc.output_width,
        OutputHeight: desc.output_height,
        Usage: D3D11_VIDEO_USAGE(desc.usage),
    }
}

pub(super) fn video_decoder_output_view_from_windows(
    desc: &D3D11_VIDEO_DECODER_OUTPUT_VIEW_DESC,
) -> md::VideoDecoderOutputViewDesc {
    let array_slice = unsafe { desc.Anonymous.Texture2D.ArraySlice };
    md::VideoDecoderOutputViewDesc {
        decode_profile: guid_to_model(desc.DecodeProfile),
        view_dimension: desc.ViewDimension.0,
        array_slice,
    }
}

pub(super) fn video_decoder_output_view_to_windows(
    desc: &md::VideoDecoderOutputViewDesc,
) -> D3D11_VIDEO_DECODER_OUTPUT_VIEW_DESC {
    let mut result = D3D11_VIDEO_DECODER_OUTPUT_VIEW_DESC {
        DecodeProfile: guid_from_model(desc.decode_profile),
        ViewDimension: D3D11_VDOV_DIMENSION(desc.view_dimension),
        ..Default::default()
    };
    result.Anonymous.Texture2D = D3D11_TEX2D_VDOV {
        ArraySlice: desc.array_slice,
    };
    result
}

pub(super) fn video_processor_input_view_from_windows(
    desc: &D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC,
) -> md::VideoProcessorInputViewDesc {
    let texture = unsafe { desc.Anonymous.Texture2D };
    md::VideoProcessorInputViewDesc {
        fourcc: desc.FourCC,
        view_dimension: desc.ViewDimension.0,
        mip_slice: texture.MipSlice,
        array_slice: texture.ArraySlice,
    }
}

pub(super) fn video_processor_input_view_to_windows(
    desc: &md::VideoProcessorInputViewDesc,
) -> D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC {
    let mut result = D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC {
        FourCC: desc.fourcc,
        ViewDimension: D3D11_VPIV_DIMENSION(desc.view_dimension),
        ..Default::default()
    };
    result.Anonymous.Texture2D = D3D11_TEX2D_VPIV {
        MipSlice: desc.mip_slice,
        ArraySlice: desc.array_slice,
    };
    result
}

pub(super) fn video_processor_output_view_from_windows(
    desc: &D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC,
) -> md::VideoProcessorOutputViewDesc {
    match desc.ViewDimension {
        D3D11_VPOV_DIMENSION_TEXTURE2DARRAY => {
            let texture = unsafe { desc.Anonymous.Texture2DArray };
            md::VideoProcessorOutputViewDesc {
                view_dimension: desc.ViewDimension.0,
                mip_slice: texture.MipSlice,
                first_array_slice: texture.FirstArraySlice,
                array_size: texture.ArraySize,
            }
        }
        _ => {
            let texture = unsafe { desc.Anonymous.Texture2D };
            md::VideoProcessorOutputViewDesc {
                view_dimension: desc.ViewDimension.0,
                mip_slice: texture.MipSlice,
                first_array_slice: 0,
                array_size: 0,
            }
        }
    }
}

pub(super) fn video_processor_output_view_to_windows(
    desc: &md::VideoProcessorOutputViewDesc,
) -> D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC {
    let mut result = D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC {
        ViewDimension: D3D11_VPOV_DIMENSION(desc.view_dimension),
        ..Default::default()
    };
    if desc.view_dimension == D3D11_VPOV_DIMENSION_TEXTURE2DARRAY.0 {
        result.Anonymous.Texture2DArray = D3D11_TEX2D_ARRAY_VPOV {
            MipSlice: desc.mip_slice,
            FirstArraySlice: desc.first_array_slice,
            ArraySize: desc.array_size,
        };
    } else {
        result.Anonymous.Texture2D = D3D11_TEX2D_VPOV {
            MipSlice: desc.mip_slice,
        };
    }
    result
}

pub(super) fn video_sample_desc_from_windows(
    desc: &D3D11_VIDEO_SAMPLE_DESC,
) -> md::VideoSampleDesc {
    md::VideoSampleDesc {
        width: desc.Width,
        height: desc.Height,
        format: desc.Format.0 as u32,
        color_space: desc.ColorSpace.0,
    }
}

pub(super) fn video_sample_desc_to_windows(desc: &md::VideoSampleDesc) -> D3D11_VIDEO_SAMPLE_DESC {
    D3D11_VIDEO_SAMPLE_DESC {
        Width: desc.width,
        Height: desc.height,
        Format: DXGI_FORMAT(desc.format as i32),
        ColorSpace: windows::Win32::Graphics::Dxgi::Common::DXGI_COLOR_SPACE_TYPE(desc.color_space),
    }
}

pub(super) fn encrypted_block_info_from_windows(
    info: &D3D11_ENCRYPTED_BLOCK_INFO,
) -> md::EncryptedBlockInfo {
    md::EncryptedBlockInfo {
        encrypted_bytes_at_beginning: info.NumEncryptedBytesAtBeginning,
        bytes_in_skip_pattern: info.NumBytesInSkipPattern,
        bytes_in_encrypt_pattern: info.NumBytesInEncryptPattern,
    }
}

pub(super) fn encrypted_block_info_to_windows(
    info: md::EncryptedBlockInfo,
) -> D3D11_ENCRYPTED_BLOCK_INFO {
    D3D11_ENCRYPTED_BLOCK_INFO {
        NumEncryptedBytesAtBeginning: info.encrypted_bytes_at_beginning,
        NumBytesInSkipPattern: info.bytes_in_skip_pattern,
        NumBytesInEncryptPattern: info.bytes_in_encrypt_pattern,
    }
}

pub(super) fn video_color_from_windows(color: &D3D11_VIDEO_COLOR, ycbcr: bool) -> md::VideoColor {
    let components = if ycbcr {
        let value = unsafe { color.Anonymous.YCbCr };
        [value.Y, value.Cb, value.Cr, value.A]
    } else {
        let value = unsafe { color.Anonymous.RGBA };
        [value.R, value.G, value.B, value.A]
    };
    md::VideoColor { components }
}

pub(super) fn video_color_to_windows(color: md::VideoColor, ycbcr: bool) -> D3D11_VIDEO_COLOR {
    let mut result = D3D11_VIDEO_COLOR::default();
    if ycbcr {
        result.Anonymous.YCbCr = D3D11_VIDEO_COLOR_YCbCrA {
            Y: color.components[0],
            Cb: color.components[1],
            Cr: color.components[2],
            A: color.components[3],
        };
    } else {
        result.Anonymous.RGBA = D3D11_VIDEO_COLOR_RGBA {
            R: color.components[0],
            G: color.components[1],
            B: color.components[2],
            A: color.components[3],
        };
    }
    result
}
