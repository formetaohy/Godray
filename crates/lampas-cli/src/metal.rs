use std::path::Path;

use lampas_core::{GraphicsApi, ObjectId};
use lampas_format::Verification;
use lampas_image::ImageAspect;
use lampas_metal::file::{self, Capture, Error as FileError};
use lampas_metal::layout;
use lampas_model::ContentStage;
use lampas_model::metal as md;

use crate::content::{AspectChoice, Exported};
use crate::{Command, ContentStageArg, Error};

fn is_metal(path: &Path) -> Result<bool, Error> {
    let file = lampas_format::RawFile::open(path)?;
    Ok(file.api == GraphicsApi::Metal)
}

fn metal_error(message: impl Into<String>) -> Error {
    Error::Metal(FileError::Metal(message.into()))
}

fn texture_type_name(texture_type: u32) -> &'static str {
    match texture_type {
        layout::TEXTURE_TYPE_1D => "texture1d",
        layout::TEXTURE_TYPE_1D_ARRAY => "texture1d-array",
        layout::TEXTURE_TYPE_2D => "texture2d",
        layout::TEXTURE_TYPE_2D_ARRAY => "texture2d-array",
        layout::TEXTURE_TYPE_2D_MULTISAMPLE => "texture2d-multisample",
        layout::TEXTURE_TYPE_CUBE => "texturecube",
        layout::TEXTURE_TYPE_CUBE_ARRAY => "texturecube-array",
        layout::TEXTURE_TYPE_3D => "texture3d",
        layout::TEXTURE_TYPE_2D_MULTISAMPLE_ARRAY => "texture2d-multisample-array",
        _ => "texture",
    }
}

pub(crate) fn dispatch(command: &Command) -> Result<Option<String>, Error> {
    match command {
        Command::Summary { capture, frame } => {
            if !is_metal(capture)? {
                return Ok(None);
            }
            let data = Capture::load(capture, Verification::Complete)?;
            data.select_frame(*frame)?;
            Ok(Some(file::summary(&data)))
        }
        Command::Events {
            capture,
            draws,
            limit,
            frame,
        } => {
            if !is_metal(capture)? {
                return Ok(None);
            }
            let data = Capture::load(capture, Verification::Complete)?;
            let index = data.select_frame(*frame)?;
            Ok(Some(events_text(&data, index, *draws, *limit)))
        }
        Command::Resources {
            capture,
            kind,
            used_by,
            frame,
        } => {
            if !is_metal(capture)? {
                return Ok(None);
            }
            let data = Capture::load(capture, Verification::Complete)?;
            let index = data.select_frame(*frame)?;
            Ok(Some(resources_text(
                &data,
                index,
                kind.as_deref(),
                *used_by,
            )))
        }
        Command::Calls { capture, frame } => {
            if !is_metal(capture)? {
                return Ok(None);
            }
            let data = Capture::load(capture, Verification::Complete)?;
            let index = data.select_frame(*frame)?;
            Ok(Some(calls_text(&data, index)))
        }
        Command::Content {
            capture,
            id,
            stage,
            dir,
            slice,
            out,
            force,
            frame,
            mip,
            layer,
            sample,
            aspect,
        } => {
            if !is_metal(capture)? {
                return Ok(None);
            }
            let data = Capture::load(capture, Verification::Complete)?;
            let index = data.select_frame(*frame)?;
            let resource = match id {
                Some(id) => ObjectId::from_raw(*id),
                None => data
                    .presented_image(index)
                    .ok_or_else(|| Error::NoPresentedImage(capture.clone()))?,
            };
            let entry = data.resource(resource)?;
            let stage = match stage {
                ContentStageArg::Start => ContentStage::Start,
                ContentStageArg::End => ContentStage::End,
            };
            let content = data
                .content(index, resource, stage)
                .ok_or(Error::MissingContent(resource.raw(), stage))?;
            let aspect_choice = aspect.map(|value| match value {
                crate::AspectArg::Color => AspectChoice::Aspect(ImageAspect::Color),
                crate::AspectArg::Depth => AspectChoice::Aspect(ImageAspect::Depth),
                crate::AspectArg::Stencil => AspectChoice::Aspect(ImageAspect::Stencil),
                crate::AspectArg::Plane0 => AspectChoice::Aspect(ImageAspect::Plane0),
                crate::AspectArg::Plane1 => AspectChoice::Aspect(ImageAspect::Plane1),
                crate::AspectArg::Plane2 => AspectChoice::Aspect(ImageAspect::Plane2),
                crate::AspectArg::Planes => AspectChoice::Recombined,
            });
            match &entry.resource.kind {
                md::ResourceKind::Buffer(_) => {
                    if *mip != 0
                        || *layer != 0
                        || *sample != 0
                        || slice.is_some()
                        || aspect_choice.is_some()
                    {
                        return Err(metal_error(format!(
                            "Metal resource {resource} is a buffer and has no subresources"
                        )));
                    }
                    if let Some(directory) = dir {
                        std::fs::create_dir_all(directory)?;
                        let path = directory.join(format!("{}-buffer.raw", resource.raw()));
                        crate::content::write_file(&path, content, *force)?;
                        Ok(Some(format!(
                            "wrote {} files=1 size={}\n",
                            directory.display(),
                            crate::format::bytes(content.len() as u64)
                        )))
                    } else {
                        let out = out.as_ref().ok_or(Error::MissingDestination)?;
                        crate::content::write_file(out, content, *force)?;
                        Ok(Some(format!(
                            "wrote {} {} buffer\n",
                            out.display(),
                            crate::format::bytes(content.len() as u64)
                        )))
                    }
                }
                md::ResourceKind::Texture(texture) => {
                    let format = layout::pixel_format(texture.pixel_format).ok_or_else(|| {
                        metal_error(format!(
                            "Metal texture format {} has no pixel decoder",
                            texture.pixel_format
                        ))
                    })?;
                    let primary = layout::primary_aspect(format).ok_or_else(|| {
                        metal_error(format!(
                            "Metal texture format {format} has no exportable aspect"
                        ))
                    })?;
                    let export_aspect = match aspect_choice {
                        None => primary,
                        Some(AspectChoice::Aspect(chosen)) if chosen == primary => chosen,
                        Some(AspectChoice::Aspect(chosen)) => {
                            return Err(Error::MissingSubresourceAspect {
                                id: resource.raw(),
                                mip: *mip,
                                layer: *layer,
                                aspect: chosen.name(),
                            });
                        }
                        Some(AspectChoice::Recombined) => {
                            return Err(metal_error(format!(
                                "Metal texture {resource} cannot recombine planes"
                            )));
                        }
                    };
                    let slices = layout::texture_layout(texture).map_err(metal_error)?;
                    let multisample = texture.sample_count > 1;
                    if !multisample && *sample != 0 {
                        return Err(metal_error(format!(
                            "Metal texture {resource} has no sample {sample}"
                        )));
                    }
                    if let Some(directory) = dir {
                        std::fs::create_dir_all(directory)?;
                        let mut files = 0usize;
                        let mut bytes = 0u64;
                        for slice_layout in &slices {
                            let start = slice_layout.offset as usize;
                            let end = start + slice_layout.len as usize;
                            let data = content
                                .get(start..end)
                                .ok_or(Error::IncompleteContent(resource.raw()))?;
                            if let Some(depth_slice) = *slice {
                                if slice_layout.slices <= 1 {
                                    return Err(Error::NotVolumetric {
                                        depth: slice_layout.depth,
                                    });
                                }
                                if format.block().width != 1
                                    || format.block().height != 1
                                    || format.block().depth != 1
                                {
                                    return Err(metal_error(format!(
                                        "Metal compressed texture {resource} cannot select a depth slice"
                                    )));
                                }
                                if depth_slice >= slice_layout.slices {
                                    return Err(metal_error(format!(
                                        "Metal texture {resource} has no depth slice {depth_slice}"
                                    )));
                                }
                                let plane_bytes =
                                    slice_layout.row_bytes as usize * slice_layout.rows as usize;
                                let offset = depth_slice as usize * plane_bytes;
                                if offset + plane_bytes > data.len() {
                                    return Err(Error::IncompleteContent(resource.raw()));
                                }
                                let path = directory.join(format!(
                                    "{}-mip{}-layer{}-slice{depth_slice}.raw",
                                    resource.raw(),
                                    slice_layout.mip,
                                    slice_layout.layer
                                ));
                                crate::content::write_file(
                                    &path,
                                    &data[offset..offset + plane_bytes],
                                    *force,
                                )?;
                                files += 1;
                                bytes += plane_bytes as u64;
                            } else {
                                let path = if multisample {
                                    directory.join(format!(
                                        "{}-sample{}-mip{}-layer{}.raw",
                                        resource.raw(),
                                        slice_layout.sample,
                                        slice_layout.mip,
                                        slice_layout.layer
                                    ))
                                } else {
                                    directory.join(format!(
                                        "{}-mip{}-layer{}.raw",
                                        resource.raw(),
                                        slice_layout.mip,
                                        slice_layout.layer
                                    ))
                                };
                                crate::content::write_file(&path, data, *force)?;
                                files += 1;
                                bytes += data.len() as u64;
                            }
                        }
                        Ok(Some(format!(
                            "wrote {} files={files} size={}\n",
                            directory.display(),
                            crate::format::bytes(bytes)
                        )))
                    } else {
                        let selected = if multisample {
                            slices
                                .iter()
                                .find(|candidate| {
                                    candidate.mip == *mip
                                        && candidate.layer == *layer
                                        && candidate.sample == *sample
                                })
                                .ok_or_else(|| {
                                    if *sample >= texture.sample_count {
                                        metal_error(format!(
                                            "Metal multisampled texture {resource} has no sample {sample}"
                                        ))
                                    } else {
                                        Error::MissingSubresource {
                                            id: resource.raw(),
                                            mip: *mip,
                                            layer: *layer,
                                        }
                                    }
                                })?
                        } else {
                            slices
                                .iter()
                                .find(|candidate| {
                                    candidate.mip == *mip && candidate.layer == *layer
                                })
                                .ok_or(Error::MissingSubresource {
                                    id: resource.raw(),
                                    mip: *mip,
                                    layer: *layer,
                                })?
                        };
                        let start = selected.offset as usize;
                        let end = start + selected.len as usize;
                        let data = content
                            .get(start..end)
                            .ok_or(Error::IncompleteContent(resource.raw()))?;
                        let out = out.as_ref().ok_or(Error::MissingDestination)?;
                        let plane_bytes = selected.row_bytes as usize * selected.rows as usize;
                        if let Some(depth_slice) = slice {
                            if selected.slices <= 1 {
                                return Err(Error::NotVolumetric {
                                    depth: selected.depth,
                                });
                            }
                            if format.block().width != 1
                                || format.block().height != 1
                                || format.block().depth != 1
                            {
                                return Err(metal_error(format!(
                                    "Metal compressed texture {resource} cannot select a depth slice"
                                )));
                            }
                            let offset = (*depth_slice as usize)
                                .checked_mul(plane_bytes)
                                .ok_or_else(|| metal_error("Metal depth slice offset overflow"))?;
                            if offset + plane_bytes > data.len() {
                                return Err(metal_error(format!(
                                    "Metal texture {resource} has no depth slice {depth_slice}"
                                )));
                            }
                            let plane = &data[offset..offset + plane_bytes];
                            let exported = write_texture_image(
                                selected.width,
                                selected.height,
                                format,
                                export_aspect,
                                plane,
                                out,
                                *force,
                            )?;
                            Ok(Some(format!(
                                "wrote {} {} {}\n",
                                out.display(),
                                crate::format::bytes(exported.bytes),
                                exported.format
                            )))
                        } else {
                            let extension = out
                                .extension()
                                .and_then(|value| value.to_str())
                                .map(str::to_lowercase)
                                .unwrap_or_default();
                            if extension == "raw" {
                                crate::content::write_file(out, data, *force)?;
                                Ok(Some(format!(
                                    "wrote {} {} {}\n",
                                    out.display(),
                                    crate::format::bytes(data.len() as u64),
                                    texture_type_name(texture.texture_type)
                                )))
                            } else {
                                if selected.slices > 1 {
                                    return Err(Error::MultiSlice {
                                        id: resource.raw(),
                                        slices: selected.slices,
                                        path: out.clone(),
                                    });
                                }
                                let exported = write_texture_image(
                                    selected.width,
                                    selected.height,
                                    format,
                                    export_aspect,
                                    data,
                                    out,
                                    *force,
                                )?;
                                Ok(Some(format!(
                                    "wrote {} {} {}\n",
                                    out.display(),
                                    crate::format::bytes(exported.bytes),
                                    exported.format
                                )))
                            }
                        }
                    }
                }
                md::ResourceKind::IndirectCommandBuffer(_) => Err(metal_error(format!(
                    "Metal resource {resource} is an indirect command buffer and has no content"
                ))),
            }
        }
        Command::Screenshot {
            capture,
            out,
            force,
            frame,
        } => {
            if !is_metal(capture)? {
                return Ok(None);
            }
            let data = Capture::load(capture, Verification::Complete)?;
            let index = data.select_frame(*frame)?;
            let image = data
                .presented_image(index)
                .ok_or(Error::NoPresentedImage(capture.clone()))?;
            let exported = write_presented(&data, image, index, out, *force)?;
            Ok(Some(format!(
                "wrote {} {} {}\n",
                out.display(),
                crate::format::bytes(exported.bytes),
                exported.format
            )))
        }
        Command::Replay {
            capture,
            out,
            force,
            skip_compare,
            validate,
            event,
            image,
            shader,
            content,
            edit,
            frame,
            ..
        } => {
            if !is_metal(capture)? {
                return Ok(None);
            }
            if event.is_some() {
                return Err(metal_error("Metal replay does not support --event yet"));
            }
            let content_overrides = crate::parse_content_files(content)?;
            let mut data = Capture::load(capture, Verification::Complete)?;
            let index = data.select_frame(*frame)?;
            data.check_replayable(index)?;
            let mut override_lines = Vec::new();
            for spec in shader {
                let (id, path) =
                    crate::parse_id_file("--shader", spec).map_err(FileError::InvalidOverride)?;
                let bytes = std::fs::read(&path)?;
                let length = bytes.len();
                data.override_shader_library(id, bytes)?;
                override_lines.push(format!(
                    "override shader library {} bytes={length}\n",
                    id.raw()
                ));
            }
            for (id, bytes) in content_overrides {
                let length = bytes.len();
                data.override_start_content(index, id, bytes)?;
                override_lines.push(format!("override content {} bytes={length}\n", id.raw()));
            }
            for spec in edit {
                let (event, id, path) =
                    crate::parse_edit_file(spec).map_err(FileError::InvalidOverride)?;
                let bytes = std::fs::read(&path)?;
                let length = bytes.len();
                data.override_event_content(index, event, id, bytes)?;
                override_lines.push(format!(
                    "override edit event {event} resource {} bytes={length}\n",
                    id.raw()
                ));
            }
            let compare = !*skip_compare && override_lines.is_empty();
            let target = image.map(ObjectId::from_raw);
            let output = lampas_metal::replay(&data, index, compare, *validate, target)?;
            if let Some(path) = out.as_ref() {
                let rendered = output.image.as_ref().ok_or_else(|| {
                    metal_error(
                        "replayed target is not a 2D colour texture with a displayable format",
                    )
                })?;
                let exported = crate::content::write_image(
                    rendered.width,
                    rendered.height,
                    rendered.format,
                    rendered.aspect,
                    &rendered.data,
                    path,
                    *force,
                )?;
                if exported.bytes == 0 {
                    return Err(metal_error("replayed image is empty"));
                }
            }
            let comparison = &output.comparison;
            let mut text = format!(
                "replay {}\napi Metal\nframe {index}\nresources {}\nbytes {}\n",
                capture.display(),
                comparison.resources,
                comparison.bytes
            );
            if *skip_compare {
                text.push_str("compare skipped\n");
            } else if !override_lines.is_empty() {
                text.push_str("compare skipped\n");
                text.push_str(
                    "warning content comparison skipped because replay overrides replace captured data\n",
                );
            } else if comparison.identical {
                text.push_str("compare identical\n");
            } else {
                text.push_str(&format!(
                    "compare differs bytes={} resources={}\n",
                    comparison.differing,
                    comparison.differing_resources.len()
                ));
            }
            for line in &override_lines {
                text.push_str(line);
            }
            for warning in &comparison.warnings {
                text.push_str(&format!("warning {warning}\n"));
            }
            if let Some(validation) = &comparison.validation {
                text.push_str(&format!("validation errors {}\n", validation.errors));
                for message in &validation.messages {
                    text.push_str(&format!("validation {message}\n"));
                }
                if validation.errors > 0 {
                    return Err(Error::MetalValidation {
                        count: validation.errors,
                        messages: validation.messages.join("\n"),
                    });
                }
            }
            if compare && !comparison.identical {
                return Err(Error::ReplayMismatch {
                    differing: comparison.differing,
                    total: comparison.bytes,
                });
            }
            Ok(Some(text))
        }
        Command::Validate { capture } => {
            if !is_metal(capture)? {
                return Ok(None);
            }
            let data = Capture::load(capture, Verification::Complete)?;
            Ok(Some(file::validate_text(&data)))
        }
        Command::Shaders {
            capture,
            dump,
            disassemble,
            force,
        } => {
            if !is_metal(capture)? {
                return Ok(None);
            }
            if disassemble.is_some() {
                return Err(metal_error(
                    "Metal shader disassembly is not supported; use --dump",
                ));
            }
            let data = Capture::load(capture, Verification::Complete)?;
            Ok(Some(shaders_text(&data, dump.as_deref(), *force)?))
        }
        Command::Draw { capture, .. }
        | Command::Usage { capture, .. }
        | Command::Geometry { capture, .. }
        | Command::History { capture, .. }
        | Command::Pipelines { capture }
        | Command::Submissions { capture, .. }
        | Command::Timing { capture, .. }
        | Command::Profile { capture, .. }
        | Command::Minimize { capture, .. }
        | Command::ShaderTrace { capture, .. } => {
            unsupported_if_metal(capture, command_name(command))
        }
        Command::Diff { left, .. } => unsupported_if_metal(left, "diff"),
        Command::Capture { .. } | Command::Layer { .. } | Command::Session | Command::Update => {
            Ok(None)
        }
    }
}

fn shaders_text(capture: &Capture, dump: Option<&Path>, force: bool) -> Result<String, Error> {
    use std::fmt::Write as _;
    let mut out = String::from("owner stage bytes detail\n");
    for (id, library) in &capture.libraries {
        let functions: Vec<String> = capture
            .functions
            .iter()
            .filter(|(_, function)| function.library == *id)
            .map(|(function_id, function)| format!("{}:{}", function_id.raw(), function.name))
            .collect();
        let detail = if functions.is_empty() {
            "-".to_owned()
        } else {
            functions.join(",")
        };
        let stage = if library.source { "source" } else { "metallib" };
        let _ = writeln!(
            out,
            "library:{} {} {} {}",
            id.raw(),
            stage,
            library.data.len(),
            detail
        );
    }
    let _ = writeln!(out, "shaders {}", capture.libraries.len());
    if let Some(directory) = dump {
        std::fs::create_dir_all(directory)?;
        let mut written = 0usize;
        for (id, library) in &capture.libraries {
            let extension = if library.source { "metal" } else { "metallib" };
            let path = directory.join(format!("library-{}.{extension}", id.raw()));
            crate::content::write_file(&path, &library.data, force)?;
            written += 1;
        }
        eprintln!("metal {} files={written}", directory.display());
    }
    Ok(out)
}

fn write_texture_image(
    width: u32,
    height: u32,
    format: lampas_image::PixelFormat,
    aspect: ImageAspect,
    data: &[u8],
    out: &Path,
    force: bool,
) -> Result<Exported, Error> {
    crate::content::write_image(width, height, format, aspect, data, out, force)
}

fn write_presented(
    capture: &Capture,
    image: ObjectId,
    frame: u32,
    out: &Path,
    force: bool,
) -> Result<Exported, Error> {
    let entry = capture.resource(image)?;
    let md::ResourceKind::Texture(texture) = &entry.resource.kind else {
        return Err(metal_error(format!(
            "presented resource {image} is not a texture"
        )));
    };
    let format = layout::pixel_format(texture.pixel_format).ok_or_else(|| {
        metal_error(format!(
            "presented texture format {} has no pixel decoder",
            texture.pixel_format
        ))
    })?;
    let aspect = layout::primary_aspect(format).ok_or_else(|| {
        metal_error(format!(
            "presented texture format {format} has no displayable aspect"
        ))
    })?;
    let slices = layout::texture_layout(texture).map_err(metal_error)?;
    let slice = slices
        .iter()
        .find(|slice| slice.mip == 0 && slice.layer == 0)
        .ok_or_else(|| metal_error("presented texture has no base subresource"))?;
    if slice.slices > 1 {
        return Err(Error::MultiSlice {
            id: image.raw(),
            slices: slice.slices,
            path: out.to_path_buf(),
        });
    }
    let content = capture
        .content(frame, image, ContentStage::End)
        .ok_or(Error::MissingContent(image.raw(), ContentStage::End))?;
    let start = slice.offset as usize;
    let end = start + slice.len as usize;
    let data = content
        .get(start..end)
        .ok_or(Error::IncompleteContent(image.raw()))?;
    write_texture_image(slice.width, slice.height, format, aspect, data, out, force)
}

fn command_name(command: &Command) -> &'static str {
    match command {
        Command::Draw { .. } => "draw",
        Command::Usage { .. } => "usage",
        Command::Geometry { .. } => "geometry",
        Command::History { .. } => "history",
        Command::Shaders { .. } => "shaders",
        Command::Pipelines { .. } => "pipelines",
        Command::Submissions { .. } => "submissions",
        Command::Timing { .. } => "timing",
        Command::Profile { .. } => "profile",
        Command::Minimize { .. } => "minimize",
        Command::ShaderTrace { .. } => "shader-trace",
        _ => "command",
    }
}

fn unsupported_if_metal(path: &Path, command: &'static str) -> Result<Option<String>, Error> {
    if is_metal(path)? {
        Err(Error::MetalUnsupported { command })
    } else {
        Ok(None)
    }
}

fn is_draw(command: &md::Command) -> bool {
    matches!(
        command,
        md::Command::DrawPrimitives(_)
            | md::Command::DrawIndexedPrimitives(_)
            | md::Command::DrawPrimitivesIndirect { .. }
            | md::Command::DrawIndexedPrimitivesIndirect { .. }
            | md::Command::ExecuteIndirect { .. }
            | md::Command::DispatchThreadgroups { .. }
            | md::Command::DispatchThreadgroupsIndirect { .. }
            | md::Command::DispatchThreads { .. }
    )
}

fn option_id(value: Option<ObjectId>) -> String {
    value.map_or_else(|| "none".to_owned(), |id| id.raw().to_string())
}

pub(crate) fn command_description(command: &md::Command) -> String {
    match command {
        md::Command::BeginRenderPass(desc) => {
            let colors = desc.color_attachments.len();
            let depth = option_id(desc.depth_attachment.as_ref().map(|a| a.texture));
            let stencil = option_id(desc.stencil_attachment.as_ref().map(|a| a.texture));
            format!("begin-render-pass colors {colors} depth {depth} stencil {stencil}")
        }
        md::Command::BeginCompute => "begin-compute".to_owned(),
        md::Command::BeginBlit => "begin-blit".to_owned(),
        md::Command::EndEncoding => "end-encoding".to_owned(),
        md::Command::SetRenderPipelineState(pipeline) => {
            format!("render-pipeline {}", option_id(*pipeline))
        }
        md::Command::SetComputePipelineState(pipeline) => {
            format!("compute-pipeline {}", option_id(*pipeline))
        }
        md::Command::SetVertexBuffer {
            index,
            resource,
            offset,
        } => format!("vertex-buffer {index} {}@{offset}", option_id(*resource)),
        md::Command::SetFragmentBuffer {
            index,
            resource,
            offset,
        } => format!("fragment-buffer {index} {}@{offset}", option_id(*resource)),
        md::Command::SetVertexBytes { index, data } => {
            format!("vertex-bytes {index} bytes {}", data.len())
        }
        md::Command::SetFragmentBytes { index, data } => {
            format!("fragment-bytes {index} bytes {}", data.len())
        }
        md::Command::SetVertexTexture { index, texture } => {
            format!("vertex-texture {index} {}", option_id(*texture))
        }
        md::Command::SetFragmentTexture { index, texture } => {
            format!("fragment-texture {index} {}", option_id(*texture))
        }
        md::Command::SetVertexSampler { index, sampler } => {
            format!("vertex-sampler {index} {}", option_id(*sampler))
        }
        md::Command::SetFragmentSampler { index, sampler } => {
            format!("fragment-sampler {index} {}", option_id(*sampler))
        }
        md::Command::SetComputeBuffer {
            index,
            resource,
            offset,
        } => format!("compute-buffer {index} {}@{offset}", option_id(*resource)),
        md::Command::SetComputeBytes { index, data } => {
            format!("compute-bytes {index} bytes {}", data.len())
        }
        md::Command::SetComputeTexture { index, texture } => {
            format!("compute-texture {index} {}", option_id(*texture))
        }
        md::Command::SetComputeSampler { index, sampler } => {
            format!("compute-sampler {index} {}", option_id(*sampler))
        }
        md::Command::SetViewport(viewport) => format!(
            "viewport {}x{}+{}+{}",
            crate::format::short(viewport.width),
            crate::format::short(viewport.height),
            crate::format::short(viewport.origin_x),
            crate::format::short(viewport.origin_y)
        ),
        md::Command::SetScissorRect(rect) => {
            format!(
                "scissor-rect {}x{}+{}+{}",
                rect.width, rect.height, rect.x, rect.y
            )
        }
        md::Command::SetDepthStencilState(state) => {
            format!("depth-stencil-state {}", option_id(*state))
        }
        md::Command::SetBlendColor(color) => format!(
            "blend-color {} {} {} {}",
            crate::format::short(f64::from(color[0])),
            crate::format::short(f64::from(color[1])),
            crate::format::short(f64::from(color[2])),
            crate::format::short(f64::from(color[3]))
        ),
        md::Command::SetCullMode(mode) => format!("cull-mode {mode}"),
        md::Command::SetFrontFacingWinding(winding) => format!("front-facing-winding {winding}"),
        md::Command::SetTriangleFillMode(mode) => format!("triangle-fill-mode {mode}"),
        md::Command::DrawPrimitives(draw) => format!(
            "draw primitives {} vertex {}..{} instances {} base {}",
            draw.primitive_type,
            draw.vertex_start,
            draw.vertex_start.saturating_add(draw.vertex_count),
            draw.instance_count,
            draw.base_instance
        ),
        md::Command::DrawIndexedPrimitives(draw) => format!(
            "draw-indexed primitives {} count {} type {} buffer {}@{offset} instances {} baseVertex {} base {}",
            draw.primitive_type,
            draw.index_count,
            draw.index_type,
            option_id(draw.index_buffer),
            draw.instance_count,
            draw.base_vertex,
            draw.base_instance,
            offset = draw.index_buffer_offset
        ),
        md::Command::DispatchThreadgroups {
            groups,
            threads_per_threadgroup,
        } => format!(
            "dispatch-threadgroups {}x{}x{} threadgroup {}x{}x{}",
            groups[0],
            groups[1],
            groups[2],
            threads_per_threadgroup[0],
            threads_per_threadgroup[1],
            threads_per_threadgroup[2]
        ),
        md::Command::DispatchThreads {
            threads,
            threads_per_threadgroup,
        } => format!(
            "dispatch-threads {}x{}x{} threadgroup {}x{}x{}",
            threads[0],
            threads[1],
            threads[2],
            threads_per_threadgroup[0],
            threads_per_threadgroup[1],
            threads_per_threadgroup[2]
        ),
        md::Command::CopyBufferToBuffer {
            source,
            source_offset,
            destination,
            destination_offset,
            size,
        } => format!(
            "copy-buffer {}@{source_offset} -> {}@{destination_offset} size {size}",
            source.raw(),
            destination.raw()
        ),
        md::Command::FillBuffer {
            buffer,
            location,
            length,
            value,
        } => format!(
            "fill-buffer {}@{location} size {length} value {value}",
            buffer.raw()
        ),
        md::Command::DrawPrimitivesIndirect {
            primitive_type,
            indirect_buffer,
            indirect_buffer_offset,
        } => format!(
            "draw primitives-indirect {primitive_type} indirect {}@{indirect_buffer_offset}",
            indirect_buffer.raw()
        ),
        md::Command::DrawIndexedPrimitivesIndirect {
            primitive_type,
            index_type,
            index_buffer,
            index_buffer_offset,
            indirect_buffer,
            indirect_buffer_offset,
        } => format!(
            "draw-indexed primitives-indirect {primitive_type} type {index_type} buffer {}@{index_buffer_offset} indirect {}@{indirect_buffer_offset}",
            option_id(*index_buffer),
            indirect_buffer.raw()
        ),
        md::Command::DispatchThreadgroupsIndirect {
            indirect_buffer,
            indirect_buffer_offset,
            threads_per_threadgroup,
        } => format!(
            "dispatch-threadgroups-indirect {}@{indirect_buffer_offset} threadgroup {}x{}x{}",
            indirect_buffer.raw(),
            threads_per_threadgroup[0],
            threads_per_threadgroup[1],
            threads_per_threadgroup[2]
        ),
        md::Command::ExecuteIndirect { buffer, range } => match range {
            md::IndirectRange::Range { location, length } => format!(
                "execute-indirect {} commands {location}..{}",
                buffer.raw(),
                location.saturating_add(*length)
            ),
            md::IndirectRange::Buffer {
                buffer: range_buffer,
                offset,
            } => format!(
                "execute-indirect {} range-buffer {}@{offset}",
                buffer.raw(),
                range_buffer.raw()
            ),
        },
    }
}

pub(crate) fn command_resources(command: &md::Command) -> Vec<ObjectId> {
    let mut out = Vec::new();
    fn push_option(out: &mut Vec<ObjectId>, value: Option<ObjectId>) {
        if let Some(id) = value {
            out.push(id);
        }
    }
    match command {
        md::Command::BeginRenderPass(desc) => {
            for attachment in desc.color_attachments.iter().flatten() {
                out.push(attachment.texture);
                push_option(&mut out, attachment.resolve_texture);
            }
            if let Some(attachment) = &desc.depth_attachment {
                out.push(attachment.texture);
                push_option(&mut out, attachment.resolve_texture);
            }
            if let Some(attachment) = &desc.stencil_attachment {
                out.push(attachment.texture);
                push_option(&mut out, attachment.resolve_texture);
            }
        }
        md::Command::SetVertexBuffer { resource, .. }
        | md::Command::SetFragmentBuffer { resource, .. }
        | md::Command::SetComputeBuffer { resource, .. } => push_option(&mut out, *resource),
        md::Command::SetVertexTexture { texture, .. }
        | md::Command::SetFragmentTexture { texture, .. }
        | md::Command::SetComputeTexture { texture, .. } => push_option(&mut out, *texture),
        md::Command::SetVertexSampler { sampler, .. }
        | md::Command::SetFragmentSampler { sampler, .. }
        | md::Command::SetComputeSampler { sampler, .. } => push_option(&mut out, *sampler),
        md::Command::SetDepthStencilState(state) => push_option(&mut out, *state),
        md::Command::DrawIndexedPrimitives(draw) => push_option(&mut out, draw.index_buffer),
        md::Command::DrawPrimitivesIndirect {
            indirect_buffer, ..
        } => out.push(*indirect_buffer),
        md::Command::DrawIndexedPrimitivesIndirect {
            index_buffer,
            indirect_buffer,
            ..
        } => {
            push_option(&mut out, *index_buffer);
            out.push(*indirect_buffer);
        }
        md::Command::DispatchThreadgroupsIndirect {
            indirect_buffer, ..
        } => out.push(*indirect_buffer),
        md::Command::CopyBufferToBuffer {
            source,
            destination,
            ..
        } => {
            out.push(*source);
            out.push(*destination);
        }
        md::Command::FillBuffer { buffer, .. } => out.push(*buffer),
        md::Command::ExecuteIndirect { buffer, range } => {
            out.push(*buffer);
            if let md::IndirectRange::Buffer {
                buffer: range_buffer,
                ..
            } = range
            {
                out.push(*range_buffer);
            }
        }
        _ => {}
    }
    out
}

fn collect_indirect_resources(command: &md::IndirectCommand, out: &mut Vec<ObjectId>) {
    match command {
        md::IndirectCommand::Render(command) => match command {
            md::IndirectRenderCommand::SetRenderPipelineState(Some(pipeline)) => {
                out.push(*pipeline);
            }
            md::IndirectRenderCommand::SetVertexBuffer {
                resource: Some(resource),
                ..
            }
            | md::IndirectRenderCommand::SetFragmentBuffer {
                resource: Some(resource),
                ..
            }
            | md::IndirectRenderCommand::SetObjectBuffer {
                resource: Some(resource),
                ..
            }
            | md::IndirectRenderCommand::SetMeshBuffer {
                resource: Some(resource),
                ..
            } => out.push(*resource),
            md::IndirectRenderCommand::DrawIndexedPrimitives(draw) => {
                if let Some(buffer) = draw.index_buffer {
                    out.push(buffer);
                }
            }
            md::IndirectRenderCommand::SetDepthStencilState(Some(state)) => out.push(*state),
            _ => {}
        },
        md::IndirectCommand::Compute(command) => match command {
            md::IndirectComputeCommand::SetComputePipelineState(Some(pipeline)) => {
                out.push(*pipeline);
            }
            md::IndirectComputeCommand::SetKernelBuffer {
                resource: Some(resource),
                ..
            } => out.push(*resource),
            _ => {}
        },
    }
}

fn selected_resources(capture: &Capture, frame: u32, command: &md::Command) -> Vec<ObjectId> {
    let mut out = command_resources(command);
    if let md::Command::ExecuteIndirect { buffer, .. } = command
        && let Some(entry) = capture.frames.get(&frame)
        && let Some(slots) = entry.indirect_commands.get(buffer)
    {
        for slot in slots {
            for command in slot {
                collect_indirect_resources(command, &mut out);
            }
        }
    }
    out
}

fn events_text(capture: &Capture, frame: u32, draws: bool, limit: Option<usize>) -> String {
    use std::fmt::Write as _;
    let mut out = String::new();
    let commands: Vec<&md::Command> = capture
        .frames
        .get(&frame)
        .map(|entry| entry.commands.iter().collect())
        .unwrap_or_default();
    let mut written = 0usize;
    for (index, command) in commands.iter().enumerate() {
        if draws && !is_draw(command) {
            continue;
        }
        if limit.is_some_and(|limit| written >= limit) {
            break;
        }
        written += 1;
        let event = index + 1;
        let _ = writeln!(out, "event {event} {}", command_description(command));
    }
    if limit.is_none() || written < limit.unwrap_or(usize::MAX) {
        out.push_str(&format!("events {written}\n"));
    }
    out
}

fn calls_text(capture: &Capture, frame: u32) -> String {
    use std::fmt::Write as _;
    let mut out = String::from("seq queue depth call\n");
    if let Some(entry) = capture.frames.get(&frame) {
        for (index, command) in entry.commands.iter().enumerate() {
            let _ = writeln!(out, "{} q0 0 {}", index + 1, command_description(command));
        }
    }
    out
}

fn kind_matches(kind: Option<&str>, resource: &md::ResourceDesc) -> bool {
    match kind {
        None => true,
        Some(kind) => match &resource.kind {
            md::ResourceKind::Buffer(_) => kind == "buffer",
            md::ResourceKind::Texture(texture) => {
                kind == "texture" || kind == texture_type_name(texture.texture_type)
            }
            md::ResourceKind::IndirectCommandBuffer(_) => {
                kind == "indirect-command-buffer" || kind == "icb"
            }
        },
    }
}

fn resources_text(
    capture: &Capture,
    frame: u32,
    kind: Option<&str>,
    used_by: Option<u32>,
) -> String {
    use std::fmt::Write as _;
    let commands: Vec<&md::Command> = capture
        .frames
        .get(&frame)
        .map(|entry| entry.commands.iter().collect())
        .unwrap_or_default();
    let selected = used_by.and_then(|event| {
        (event as usize > 0)
            .then(|| commands.get(event as usize - 1).copied())
            .flatten()
    });
    let selected_resources: Vec<ObjectId> = selected
        .map(|command| selected_resources(capture, frame, command))
        .unwrap_or_default();
    let mut out = String::new();
    for resource in capture.resources.values() {
        if !kind_matches(kind, &resource.resource) {
            continue;
        }
        if selected.is_some() && !selected_resources.contains(&resource.id) {
            continue;
        }
        match &resource.resource.kind {
            md::ResourceKind::Buffer(buffer) => {
                let _ = writeln!(
                    out,
                    "resource {} kind buffer size {} options {:#x}",
                    resource.id.raw(),
                    crate::format::bytes(buffer.length),
                    buffer.options
                );
            }
            md::ResourceKind::Texture(texture) => {
                let extent = if texture.texture_type == layout::TEXTURE_TYPE_3D {
                    format!("{}x{}x{}", texture.width, texture.height, texture.depth)
                } else {
                    format!("{}x{}", texture.width, texture.height)
                };
                let _ = writeln!(
                    out,
                    "resource {} kind {} extent {extent} array {} mips {} samples {} format {} ({:#x}) usage {:#x} options {:#x}",
                    resource.id.raw(),
                    texture_type_name(texture.texture_type),
                    texture.array_length,
                    texture.mipmap_level_count,
                    texture.sample_count,
                    layout::pixel_format_name(texture.pixel_format),
                    texture.pixel_format,
                    texture.usage,
                    texture.options
                );
            }
            md::ResourceKind::IndirectCommandBuffer(buffer) => {
                let _ = writeln!(
                    out,
                    "resource {} kind indirect-command-buffer commands {} types {:#x} vertexBinds {} fragmentBinds {} kernelBinds {} threadgroupBinds {} options {:#x}",
                    resource.id.raw(),
                    buffer.max_command_count,
                    buffer.command_types,
                    buffer.max_vertex_buffer_bind_count,
                    buffer.max_fragment_buffer_bind_count,
                    buffer.max_kernel_buffer_bind_count,
                    buffer.max_kernel_threadgroup_memory_bind_count,
                    buffer.options
                );
            }
        }
    }
    out
}
