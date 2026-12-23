use godray_core::ObjectId;
use godray_frame::diff::{ContentData, ContentSlot, ImageShape};
use godray_image::{ImageSlice, SliceData};
use godray_model::ContentStage;

pub struct ContentSlice<'a> {
    pub slot: ContentSlot,
    pub shape: Option<ImageShape>,
    pub data: ContentData<'a>,
}

pub struct ContentSlices<'a> {
    pub slices: Vec<ContentSlice<'a>>,
    pub error: Option<String>,
}

impl<'a> ContentSlices<'a> {
    fn sliced(slices: Vec<ContentSlice<'a>>) -> Self {
        Self {
            slices,
            error: None,
        }
    }

    fn fallback(data: &'a [u8], error: String) -> Self {
        Self {
            slices: vec![data_slice(data)],
            error: Some(error),
        }
    }

    fn empty() -> Self {
        Self {
            slices: Vec::new(),
            error: None,
        }
    }
}

pub enum CaptureRef<'a> {
    Direct3D12(&'a godray_direct3d::file::Capture),
    Direct3D11(&'a godray_direct3d::d3d11::Capture),
    Metal(&'a godray_metal::file::Capture),
    Vulkan(&'a godray_frame::Capture),
}

pub fn slices<'a>(
    capture: CaptureRef<'a>,
    resource: ObjectId,
    frame: u32,
    stage: ContentStage,
) -> ContentSlices<'a> {
    match capture {
        CaptureRef::Direct3D12(capture) => direct3d12(capture, resource, frame, stage),
        CaptureRef::Direct3D11(capture) => direct3d11(capture, resource, frame, stage),
        CaptureRef::Metal(capture) => metal(capture, resource, frame, stage),
        CaptureRef::Vulkan(capture) => vulkan(capture, resource, frame, stage),
    }
}

fn data_slice<'a>(data: &'a [u8]) -> ContentSlice<'a> {
    ContentSlice {
        slot: ContentSlot::Resource,
        shape: None,
        data: ContentData::Borrowed(data),
    }
}

fn buffer_slice<'a>(data: &'a [u8]) -> ContentSlice<'a> {
    ContentSlice {
        slot: ContentSlot::Buffer,
        shape: None,
        data: ContentData::Borrowed(data),
    }
}

fn into_content<'a>(
    resource: ObjectId,
    slices: Vec<godray_image::ImageSlice<'a>>,
) -> Vec<ContentSlice<'a>> {
    slices
        .into_iter()
        .map(|slice| content_slice(slice, resource))
        .collect()
}

fn content_slice<'a>(slice: ImageSlice<'a>, _resource: ObjectId) -> ContentSlice<'a> {
    ContentSlice {
        slot: ContentSlot::Image {
            aspect: slice.aspect,
            mip_level: slice.mip_level,
            array_layer: slice.array_layer,
            sample: slice.sample,
        },
        shape: Some(ImageShape {
            format: slice.format,
            aspect: slice.aspect,
            extent: slice.extent,
            row_pitch: slice.row_pitch,
        }),
        data: match slice.data {
            SliceData::Borrowed(bytes) => ContentData::Borrowed(bytes),
            SliceData::Owned(bytes) => ContentData::Owned(bytes),
        },
    }
}

fn direct3d12<'a>(
    capture: &'a godray_direct3d::file::Capture,
    resource: ObjectId,
    frame: u32,
    stage: ContentStage,
) -> ContentSlices<'a> {
    let Some(data) = capture.content(frame, resource, stage) else {
        return ContentSlices::empty();
    };
    let Some(entry) = capture.resources.get(&resource) else {
        return ContentSlices::empty();
    };
    if entry.resource.is_buffer() {
        return ContentSlices::sliced(vec![buffer_slice(data)]);
    }
    match godray_direct3d::slices::direct3d12(&entry.resource, data) {
        Ok(slices) => ContentSlices::sliced(into_content(resource, slices)),
        Err(error) => ContentSlices::fallback(data, error),
    }
}

fn direct3d11<'a>(
    capture: &'a godray_direct3d::d3d11::Capture,
    resource: ObjectId,
    frame: u32,
    stage: ContentStage,
) -> ContentSlices<'a> {
    use godray_model::direct3d11 as md11;
    let Some(data) = capture.content(frame, resource, stage) else {
        return ContentSlices::empty();
    };
    let Some(entry) = capture.resources.get(&resource) else {
        return ContentSlices::empty();
    };
    if matches!(entry.resource.kind, md11::ResourceKind::Buffer(_)) {
        return ContentSlices::sliced(vec![buffer_slice(data)]);
    }
    match godray_direct3d::slices::direct3d11(&entry.resource, data) {
        Ok(slices) => ContentSlices::sliced(into_content(resource, slices)),
        Err(error) => ContentSlices::fallback(data, error),
    }
}

fn metal<'a>(
    capture: &'a godray_metal::file::Capture,
    resource: ObjectId,
    frame: u32,
    stage: ContentStage,
) -> ContentSlices<'a> {
    use godray_model::metal as mdmetal;
    let Some(data) = capture.content(frame, resource, stage) else {
        return ContentSlices::empty();
    };
    let Some(entry) = capture.resources.get(&resource) else {
        return ContentSlices::empty();
    };
    match &entry.resource.kind {
        mdmetal::ResourceKind::Buffer(_) => ContentSlices::sliced(vec![buffer_slice(data)]),
        mdmetal::ResourceKind::Texture(_) => {
            match godray_metal::slices::image_slices(&entry.resource, data) {
                Ok(slices) => ContentSlices::sliced(into_content(resource, slices)),
                Err(error) => ContentSlices::fallback(data, error),
            }
        }
        kind => ContentSlices::fallback(
            data,
            format!(
                "Metal {} content has no image subresources",
                kind.kind_name()
            ),
        ),
    }
}

fn vulkan<'a>(
    capture: &'a godray_frame::Capture,
    resource: ObjectId,
    frame: u32,
    stage: ContentStage,
) -> ContentSlices<'a> {
    use godray_model::vulkan::Content;
    let Some(snapshot) = capture
        .resource_content(frame, resource)
        .and_then(|content| content.at(stage))
    else {
        return ContentSlices::empty();
    };
    let slices = match &snapshot.content {
        Content::Buffer { data, .. } => vec![buffer_slice(data)],
        Content::Image {
            format,
            extent,
            layers,
            ..
        } => layers
            .iter()
            .map(|layer| ContentSlice {
                slot: ContentSlot::Image {
                    aspect: layer.aspect,
                    mip_level: layer.mip_level,
                    array_layer: layer.array_layer,
                    sample: layer.sample,
                },
                shape: Some(ImageShape {
                    format: *format,
                    aspect: layer.aspect,
                    extent: format.level_extent(*extent, layer.mip_level),
                    row_pitch: layer.row_pitch,
                }),
                data: ContentData::Borrowed(&layer.data),
            })
            .collect(),
        Content::Memory { ranges, .. } => ranges
            .iter()
            .map(|range| ContentSlice {
                slot: ContentSlot::Memory {
                    offset: range.offset,
                },
                shape: None,
                data: ContentData::Borrowed(&range.data),
            })
            .collect(),
        Content::Alias { .. } | Content::Sparse { .. } => Vec::new(),
    };
    ContentSlices::sliced(slices)
}
