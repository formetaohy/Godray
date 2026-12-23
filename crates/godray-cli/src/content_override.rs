use std::path::{Path, PathBuf};

use godray_core::ObjectId;
use godray_image::{ContentFileKind, ImageAspect, PixelFormat, TargetSurface, apply_image_import};
use godray_model::ContentStage;
use godray_model::vulkan::{Content, Object};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ContentPatch {
    From(u64),
    Range { start: u64, end: u64 },
}

impl ContentPatch {
    pub fn suffix(self) -> String {
        match self {
            Self::From(offset) => format!("@{offset}"),
            Self::Range { start, end } => format!("@{start}..{end}"),
        }
    }
}

#[derive(Clone, Debug)]
pub struct ContentInput {
    pub id: ObjectId,
    pub bytes: Vec<u8>,
    pub kind: Option<ContentFileKind>,
    pub patch: Option<ContentPatch>,
}

impl ContentInput {
    pub fn needs_shape(&self) -> bool {
        self.kind.is_some() || self.patch.is_some()
    }
}

#[derive(Clone, Debug)]
pub struct EditInput {
    pub event: u32,
    pub id: ObjectId,
    pub bytes: Vec<u8>,
    pub kind: Option<ContentFileKind>,
    pub patch: Option<ContentPatch>,
}

impl EditInput {
    pub fn needs_shape(&self) -> bool {
        self.kind.is_some() || self.patch.is_some()
    }
}

#[derive(Clone, Debug)]
pub enum ContentShape {
    Buffer {
        size: u64,
    },
    Image {
        format: PixelFormat,
        extent: [u32; 3],
        mip_levels: u32,
        array_layers: u32,
        samples: u32,
        size: u64,
        targets: Vec<TargetSurface>,
    },
}

impl ContentShape {
    pub fn size(&self) -> u64 {
        match self {
            Self::Buffer { size } => *size,
            Self::Image { size, .. } => *size,
        }
    }
}

fn split_patch(path_text: &str) -> Result<(&str, Option<ContentPatch>), String> {
    let Some(at) = path_text.rfind('@') else {
        return Ok((path_text, None));
    };
    let suffix = &path_text[at + 1..];
    if let Some((start, end)) = suffix.split_once("..") {
        if start.is_empty() || end.is_empty() {
            return Ok((path_text, None));
        }
        if !start.bytes().all(|byte| byte.is_ascii_digit())
            || !end.bytes().all(|byte| byte.is_ascii_digit())
        {
            return Ok((path_text, None));
        }
        let start = start
            .parse::<u64>()
            .map_err(|_| format!("content patch start {start:?} is out of range"))?;
        let end = end
            .parse::<u64>()
            .map_err(|_| format!("content patch end {end:?} is out of range"))?;
        if end < start {
            return Err(format!(
                "content patch range {start}..{end} ends before it starts"
            ));
        }
        return Ok((&path_text[..at], Some(ContentPatch::Range { start, end })));
    }
    if suffix.is_empty() || !suffix.bytes().all(|byte| byte.is_ascii_digit()) {
        return Ok((path_text, None));
    }
    let offset = suffix
        .parse::<u64>()
        .map_err(|_| format!("content patch offset {suffix:?} is out of range"))?;
    Ok((&path_text[..at], Some(ContentPatch::From(offset))))
}

pub fn parse_content_spec(spec: &str) -> Result<(ObjectId, PathBuf, Option<ContentPatch>), String> {
    let (prefix, path_text) = spec
        .split_once('=')
        .ok_or_else(|| format!("--content expects ID=FILE, got {spec:?}"))?;
    let id = prefix
        .parse::<u32>()
        .map_err(|_| format!("--content object id {prefix:?} is not a number"))?;
    let (path_text, patch) = split_patch(path_text)?;
    if path_text.is_empty() {
        return Err("--content override has no file path".to_owned());
    }
    Ok((ObjectId::from_raw(id), PathBuf::from(path_text), patch))
}

pub fn parse_edit_spec_text(
    spec: &str,
) -> Result<(u32, ObjectId, PathBuf, Option<ContentPatch>), String> {
    let (prefix, path_text) = spec
        .split_once('=')
        .ok_or_else(|| format!("--edit expects EVENT:ID=FILE, got {spec:?}"))?;
    let (event, id) = prefix
        .split_once(':')
        .ok_or_else(|| format!("--edit expects EVENT:ID=FILE, got {spec:?}"))?;
    let event = event
        .parse::<u32>()
        .map_err(|_| format!("--edit event {event:?} is not a number"))?;
    let id = id
        .parse::<u32>()
        .map_err(|_| format!("--edit object id {id:?} is not a number"))?;
    let (path_text, patch) = split_patch(path_text)?;
    if path_text.is_empty() {
        return Err(format!(
            "--edit override for event {event} resource {id} has no file path"
        ));
    }
    Ok((
        event,
        ObjectId::from_raw(id),
        PathBuf::from(path_text),
        patch,
    ))
}

fn read_input(path: PathBuf) -> Result<(Vec<u8>, Option<ContentFileKind>), String> {
    let bytes = std::fs::read(&path)
        .map_err(|error| format!("cannot read override file {}: {error}", path.display()))?;
    let kind = ContentFileKind::from_path(Path::new(&path));
    Ok((bytes, kind))
}

pub fn parse_content_inputs(specs: &[String]) -> Result<Vec<ContentInput>, String> {
    let mut parsed = Vec::with_capacity(specs.len());
    for spec in specs {
        let (id, path, patch) = parse_content_spec(spec)?;
        let (bytes, kind) = read_input(path.clone())?;
        if parsed
            .iter()
            .any(|existing: &ContentInput| existing.id == id)
        {
            return Err(format!(
                "resource {} content is replaced more than once",
                id.raw()
            ));
        }
        parsed.push(ContentInput {
            id,
            bytes,
            kind,
            patch,
        });
    }
    Ok(parsed)
}

pub fn parse_edit_inputs(specs: &[String]) -> Result<Vec<EditInput>, String> {
    let mut parsed = Vec::with_capacity(specs.len());
    for spec in specs {
        let (event, id, path, patch) = parse_edit_spec_text(spec)?;
        let (bytes, kind) = read_input(path.clone())?;
        if parsed
            .iter()
            .any(|existing: &EditInput| existing.event == event && existing.id == id)
        {
            return Err(format!(
                "resource {} content is replaced more than once at event {event}",
                id.raw()
            ));
        }
        parsed.push(EditInput {
            event,
            id,
            bytes,
            kind,
            patch,
        });
    }
    Ok(parsed)
}

fn apply_patch(
    data: &mut [u8],
    bytes: &[u8],
    patch: ContentPatch,
    label: &str,
) -> Result<(), String> {
    let (start, end) = match patch {
        ContentPatch::From(offset) => {
            let end = offset
                .checked_add(bytes.len() as u64)
                .ok_or_else(|| format!("{label} patch range overflow"))?;
            (offset, end)
        }
        ContentPatch::Range { start, end } => {
            if bytes.len() as u64 != end - start {
                return Err(format!(
                    "{label} patch range {start}..{end} needs {} bytes, got {}",
                    end - start,
                    bytes.len()
                ));
            }
            (start, end)
        }
    };
    if end > data.len() as u64 {
        return Err(format!(
            "{label} patch range {start}..{end} exceeds the {} byte content",
            data.len()
        ));
    }
    let start = usize::try_from(start).map_err(|_| format!("{label} patch offset is too large"))?;
    let end = usize::try_from(end).map_err(|_| format!("{label} patch offset is too large"))?;
    data[start..end].copy_from_slice(bytes);
    Ok(())
}

pub fn resolve_content(
    input: &ContentInput,
    base: Option<&[u8]>,
    shape: &ContentShape,
    label: &str,
) -> Result<Vec<u8>, String> {
    match input.kind {
        None => match input.patch {
            None => Ok(input.bytes.clone()),
            Some(patch) => {
                let Some(base) = base else {
                    return Err(format!(
                        "{label} partial patch requires captured content for resource {}",
                        input.id.raw()
                    ));
                };
                if base.len() as u64 != shape.size() {
                    return Err(format!(
                        "{label} captured content for resource {} holds {} bytes, expected {}",
                        input.id.raw(),
                        base.len(),
                        shape.size()
                    ));
                }
                let mut data = base.to_vec();
                apply_patch(&mut data, &input.bytes, patch, label)?;
                Ok(data)
            }
        },
        Some(kind) => {
            if input.patch.is_some() {
                return Err(format!(
                    "{label} offset or range patch cannot be combined with a format-aware image file"
                ));
            }
            let ContentShape::Image {
                format,
                extent,
                mip_levels,
                array_layers,
                samples,
                size,
                targets,
            } = shape
            else {
                return Err(format!(
                    "{label} resource {} is not an image and cannot import {} data",
                    input.id.raw(),
                    match kind {
                        ContentFileKind::Png => "PNG",
                        ContentFileKind::Exr => "EXR",
                        ContentFileKind::Dds => "DDS",
                    }
                ));
            };
            let mut data = match base {
                Some(base) => {
                    if base.len() as u64 != *size {
                        return Err(format!(
                            "{label} captured content for resource {} holds {} bytes, expected {size}",
                            input.id.raw(),
                            base.len()
                        ));
                    }
                    base.to_vec()
                }
                None => {
                    let length = usize::try_from(*size).map_err(|_| {
                        format!("{label} resource {} content is too large", input.id.raw())
                    })?;
                    vec![0u8; length]
                }
            };
            let imported = godray_image::decode_content_image(kind, &input.bytes)
                .map_err(|error| format!("{label} {}", error))?;
            apply_image_import(
                *format,
                *extent,
                *mip_levels,
                *array_layers,
                *samples,
                targets,
                &imported,
                &mut data,
            )
            .map_err(|error| format!("{label} {}", error))?;
            Ok(data)
        }
    }
}

pub fn resolve_edit(
    input: &EditInput,
    base: Option<&[u8]>,
    shape: &ContentShape,
    label: &str,
) -> Result<Vec<u8>, String> {
    let content = ContentInput {
        id: input.id,
        bytes: input.bytes.clone(),
        kind: input.kind,
        patch: input.patch,
    };
    resolve_content(&content, base, shape, label)
}

fn snapshot_bytes_from_start(
    capture: &godray_frame::Capture,
    frame: u32,
    id: ObjectId,
    allow_end: bool,
) -> Result<
    (
        Option<Vec<u8>>,
        Option<&godray_model::vulkan::ContentSnapshot>,
    ),
    String,
> {
    let snapshot = capture
        .content_at(frame, id, ContentStage::Start)
        .or_else(|| {
            allow_end
                .then(|| capture.content_at(frame, id, ContentStage::End))
                .flatten()
        });
    let Some(snapshot) = snapshot else {
        return Ok((None, None));
    };
    let bytes = match &snapshot.content {
        Content::Buffer { data, .. } => Some(data.clone()),
        Content::Image { layers, .. } => {
            let total: usize = layers.iter().map(|layer| layer.data.len()).sum();
            let mut data = Vec::with_capacity(total);
            for layer in layers {
                data.extend_from_slice(&layer.data);
            }
            Some(data)
        }
        Content::Alias { .. } | Content::Memory { .. } | Content::Sparse { .. } => None,
    };
    Ok((bytes, Some(snapshot)))
}

pub fn vulkan_shape(
    capture: &godray_frame::Capture,
    frame: u32,
    id: ObjectId,
    allow_end: bool,
) -> Result<(ContentShape, Option<Vec<u8>>), String> {
    let entry = capture
        .objects
        .get(id)
        .ok_or_else(|| format!("resource {} is missing", id.raw()))?;
    let (base, snapshot) = snapshot_bytes_from_start(capture, frame, id, allow_end)?;
    match &entry.object {
        Object::Buffer(buffer) => Ok((ContentShape::Buffer { size: buffer.size }, base)),
        Object::Image(image) => {
            let Some(snapshot) = snapshot else {
                return Err(format!(
                    "image {} has no captured content shape to replace",
                    id.raw()
                ));
            };
            let Content::Image {
                format,
                extent,
                source_samples,
                layers,
                ..
            } = &snapshot.content
            else {
                return Err(format!(
                    "image {} captured content is not image data",
                    id.raw()
                ));
            };
            let mut offset = 0u64;
            let mut targets = Vec::with_capacity(layers.len());
            for layer in layers {
                targets.push(TargetSurface::new(
                    layer.aspect,
                    layer.mip_level,
                    layer.array_layer,
                    layer.sample,
                    offset,
                    layer.row_pitch,
                ));
                offset = offset.saturating_add(layer.data.len() as u64);
            }
            Ok((
                ContentShape::Image {
                    format: *format,
                    extent: *extent,
                    mip_levels: image.mip_levels.max(1),
                    array_layers: image.layout_layers().max(1),
                    samples: (*source_samples).max(1),
                    size: offset,
                    targets,
                },
                base,
            ))
        }
        _ => Err(format!("resource {} is not a buffer or image", id.raw())),
    }
}

pub fn d3d12_shape(entry: &godray_direct3d::file::Resource) -> Result<ContentShape, String> {
    let desc = &entry.resource;
    if let Some(size) = desc.buffer_size() {
        return Ok(ContentShape::Buffer { size });
    }
    let godray_model::direct3d::ResourceKind::Texture(texture) = &desc.kind else {
        return Err("resource is not a buffer or texture".to_owned());
    };
    let format = desc.pixel_format().ok_or_else(|| {
        format!(
            "Direct3D 12 texture format 0x{:x} has no pixel layout",
            texture.format
        )
    })?;
    let width = u32::try_from(texture.width)
        .map_err(|_| "Direct3D 12 texture width exceeds u32".to_owned())?;
    let extent = match texture.dimension {
        godray_model::direct3d::TextureDimension::Texture3D => [
            width,
            texture.height,
            u32::from(texture.depth_or_array_size.max(1)),
        ],
        _ => [width, texture.height, 1],
    };
    let mip_levels = u32::from(texture.mip_levels.max(1));
    let array_layers = match texture.dimension {
        godray_model::direct3d::TextureDimension::Texture3D => 1,
        _ => u32::from(texture.depth_or_array_size.max(1)),
    };
    let samples = texture.sample_count.max(1);
    let size = godray_direct3d::subresource::content_size(desc).map_err(|message| {
        format!(
            "resource {} has no editable content shape: {message}",
            entry.id.raw()
        )
    })?;
    let mut targets = Vec::new();
    if samples == 1 && format.aspect_layout(ImageAspect::Color).is_some() {
        let count = desc.subresource_count();
        let mut offset = 0u64;
        for subresource in 0..count {
            let layout =
                godray_direct3d::subresource::layout(desc, subresource).map_err(|message| {
                    format!(
                        "resource {} has no editable content shape: {message}",
                        entry.id.raw()
                    )
                })?;
            let len = u64::from(layout.row_bytes)
                .checked_mul(u64::from(layout.rows))
                .and_then(|value| value.checked_mul(u64::from(layout.depth)))
                .ok_or_else(|| "Direct3D 12 subresource size overflow".to_owned())?;
            let (mip, layer) = match texture.dimension {
                godray_model::direct3d::TextureDimension::Texture3D => (subresource, 0),
                _ => (
                    subresource % mip_levels,
                    (subresource / mip_levels) % array_layers,
                ),
            };
            if layout.aspect == ImageAspect::Color {
                targets.push(TargetSurface::new(
                    ImageAspect::Color,
                    mip,
                    layer,
                    0,
                    offset,
                    layout.row_bytes,
                ));
            }
            offset = offset
                .checked_add(len)
                .ok_or_else(|| "Direct3D 12 texture size overflow".to_owned())?;
        }
    }
    Ok(ContentShape::Image {
        format,
        extent,
        mip_levels,
        array_layers,
        samples,
        size,
        targets,
    })
}

fn mip_count(width: u32, height: u32, depth: u32) -> u32 {
    let extent = width.max(height).max(depth).max(1);
    u32::BITS - extent.leading_zeros()
}

pub fn d3d11_shape(entry: &godray_direct3d::d3d11::Resource) -> Result<ContentShape, String> {
    use godray_model::direct3d11::ResourceKind;
    let resource = &entry.resource;
    let (width, height, depth, declared_mips, array_layers, samples, format) = match &resource.kind
    {
        ResourceKind::Buffer(desc) => {
            return Ok(ContentShape::Buffer {
                size: u64::from(desc.byte_width),
            });
        }
        ResourceKind::Texture1D(desc) => (
            desc.width,
            1,
            1,
            desc.mip_levels,
            desc.array_size.max(1),
            1,
            resource.kind.pixel_format(),
        ),
        ResourceKind::Texture2D(desc) => (
            desc.width,
            desc.height,
            1,
            desc.mip_levels,
            desc.array_size.max(1),
            desc.sample_count.max(1),
            resource.kind.pixel_format(),
        ),
        ResourceKind::Texture3D(desc) => (
            desc.width,
            desc.height,
            desc.depth,
            desc.mip_levels,
            1,
            1,
            resource.kind.pixel_format(),
        ),
    };
    let format = format.ok_or_else(|| {
        format!(
            "Direct3D 11 resource {} has no pixel layout",
            entry.id.raw()
        )
    })?;
    let size = godray_direct3d::d3d11::canonical_size(resource).map_err(|message| {
        format!(
            "resource {} has no editable content shape: {message}",
            entry.id.raw()
        )
    })?;
    let mut targets = Vec::new();
    let mip_levels = if samples == 1 && !format.is_multiplanar() {
        let layout =
            godray_direct3d::d3d11::resource_layout(&resource.kind).map_err(|message| {
                format!(
                    "resource {} has no editable content shape: {message}",
                    entry.id.raw()
                )
            })?;
        if format.aspect_layout(ImageAspect::Color).is_some() {
            for slice in &layout {
                targets.push(TargetSurface::new(
                    ImageAspect::Color,
                    slice.mip,
                    slice.layer,
                    0,
                    slice.offset,
                    slice.row_bytes,
                ));
            }
        }
        layout.iter().map(|slice| slice.mip + 1).max().unwrap_or(1)
    } else {
        if declared_mips != 0 {
            declared_mips
        } else {
            mip_count(width, height, depth)
        }
    };
    Ok(ContentShape::Image {
        format,
        extent: [width, height, depth],
        mip_levels,
        array_layers,
        samples,
        size,
        targets,
    })
}

pub fn metal_shape(entry: &godray_metal::file::Resource) -> Result<ContentShape, String> {
    use godray_model::metal::ResourceKind;
    let size = godray_metal::layout::content_size(&entry.resource).map_err(|message| {
        format!(
            "resource {} has no editable content shape: {message}",
            entry.id.raw()
        )
    })?;
    match &entry.resource.kind {
        ResourceKind::Buffer(desc) => Ok(ContentShape::Buffer { size: desc.length }),
        ResourceKind::Texture(desc) => {
            let format =
                godray_metal::layout::pixel_format(desc.pixel_format).ok_or_else(|| {
                    format!(
                        "Metal texture pixel format {} has no pixel layout",
                        desc.pixel_format
                    )
                })?;
            let layout = godray_metal::layout::texture_layout(desc).map_err(|message| {
                format!(
                    "resource {} has no editable content shape: {message}",
                    entry.id.raw()
                )
            })?;
            let extent = godray_metal::layout::expected_dimensions(desc);
            let mip_levels = desc.mipmap_level_count.max(1);
            let samples = desc.sample_count.max(1);
            let array_layers = layout
                .iter()
                .map(|slice| slice.layer + 1)
                .max()
                .unwrap_or(1);
            let mut targets = Vec::new();
            if samples == 1
                && godray_metal::layout::primary_aspect(format) == Some(ImageAspect::Color)
            {
                for slice in &layout {
                    targets.push(TargetSurface::new(
                        ImageAspect::Color,
                        slice.mip,
                        slice.layer,
                        0,
                        slice.offset,
                        slice.row_bytes,
                    ));
                }
            }
            Ok(ContentShape::Image {
                format,
                extent,
                mip_levels,
                array_layers,
                samples,
                size,
                targets,
            })
        }
        _ => Err(format!(
            "resource {} is not a buffer or texture",
            entry.id.raw()
        )),
    }
}

pub fn base_slice(content: Option<&[u8]>, fallback: Option<&[u8]>) -> Option<Vec<u8>> {
    content.or(fallback).map(|bytes| bytes.to_vec())
}
