use std::borrow::Cow;

use godray_image::{ImageAspect, ImageSlice, ImageView, PixelFormat, SliceData};
use godray_model::direct3d as md12;
use godray_model::direct3d11 as md11;

use crate::adapter::Error;
use crate::adapter::io::d3d_error;
use crate::adapter::selection::{AspectChoice, Selection};

pub struct TextureSlice<'a> {
    pub mip: u32,
    pub layer: u32,
    pub sample: u32,
    pub plane: u32,
    pub format: PixelFormat,
    pub aspect: ImageAspect,
    pub extent: [u32; 3],
    pub row_pitch: u32,
    pub data: Cow<'a, [u8]>,
    api: &'static str,
}

impl TextureSlice<'_> {
    pub fn view(&self) -> Result<ImageView<'_>, Error> {
        ImageView::new(
            self.format,
            self.aspect,
            self.extent,
            self.row_pitch,
            self.data.as_ref(),
        )
        .map_err(|error| d3d_error(format!("{} texture view failed: {error}", self.api)))
    }
}

fn convert<'a>(api: &'static str, slices: Vec<ImageSlice<'a>>) -> Vec<TextureSlice<'a>> {
    slices
        .into_iter()
        .map(|slice| {
            let data = match slice.data {
                SliceData::Borrowed(bytes) => Cow::Borrowed(bytes),
                SliceData::Owned(bytes) => Cow::Owned(bytes),
            };
            TextureSlice {
                mip: slice.mip_level,
                layer: slice.array_layer,
                sample: slice.sample,
                plane: plane_index(slice.format, slice.aspect),
                format: slice.format,
                aspect: slice.aspect,
                extent: slice.extent,
                row_pitch: slice.row_pitch,
                data,
                api,
            }
        })
        .collect()
}

pub fn direct3d12<'a>(
    desc: &md12::ResourceDesc,
    data: &'a [u8],
) -> Result<Vec<TextureSlice<'a>>, Error> {
    let slices = godray_direct3d::slices::direct3d12(desc, data).map_err(d3d_error)?;
    Ok(convert("Direct3D 12", slices))
}

pub fn direct3d11<'a>(
    desc: &md11::ResourceDesc,
    data: &'a [u8],
) -> Result<Vec<TextureSlice<'a>>, Error> {
    let slices = godray_direct3d::slices::direct3d11(desc, data).map_err(d3d_error)?;
    Ok(convert("Direct3D 11", slices))
}

pub fn opengl<'a>(
    desc: &godray_model::opengl::ResourceDesc,
    data: &'a [u8],
) -> Result<Vec<TextureSlice<'a>>, Error> {
    let slices = godray_direct3d::opengl::resource_slices(desc, data)
        .map_err(|message| Error::UnsupportedQuery(format!("OpenGL texture slices: {message}")))?;
    Ok(convert("OpenGL", slices))
}

pub fn plane_index(format: PixelFormat, aspect: ImageAspect) -> u32 {
    match aspect {
        ImageAspect::Plane0 => 0,
        ImageAspect::Plane1 => 1,
        ImageAspect::Plane2 => 2,
        ImageAspect::Stencil if format.combines_depth_stencil() => 1,
        _ => 0,
    }
}

pub fn select_slice<'a, 'b>(
    slices: &'b [TextureSlice<'a>],
    id: u32,
    selection: Selection,
    api: &'static str,
) -> Result<&'b TextureSlice<'a>, Error> {
    let matching: Vec<&TextureSlice<'a>> = slices
        .iter()
        .filter(|slice| {
            slice.mip == selection.mip_level
                && slice.layer == selection.array_layer
                && slice.sample == selection.sample
                && match selection.aspect {
                    Some(AspectChoice::Aspect(aspect)) => slice.aspect == aspect,
                    Some(AspectChoice::Recombined) => false,
                    None => true,
                }
        })
        .collect();
    if let Some(slice) = matching.first() {
        return Ok(slice);
    }
    if selection.sample != 0 {
        return Err(d3d_error(format!(
            "{api} resource {id} has no captured sample {}",
            selection.sample
        )));
    }
    if let Some(AspectChoice::Recombined) = selection.aspect {
        return Err(d3d_error(format!(
            "{api} recombined plane export is not supported yet"
        )));
    }
    let any_subresource = slices
        .iter()
        .any(|slice| slice.mip == selection.mip_level && slice.layer == selection.array_layer);
    if let Some(AspectChoice::Aspect(aspect)) = selection.aspect
        && any_subresource
    {
        return Err(Error::MissingSubresourceAspect {
            id,
            mip: selection.mip_level,
            layer: selection.array_layer,
            aspect: aspect.name(),
        });
    }
    Err(Error::MissingSubresource {
        id,
        mip: selection.mip_level,
        layer: selection.array_layer,
    })
}
