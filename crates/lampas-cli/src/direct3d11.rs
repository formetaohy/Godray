use std::path::Path;

use lampas_core::{GraphicsApi, ObjectId};
use lampas_direct3d::d3d11;
use lampas_direct3d::file::Error as FileError;
use lampas_format::Verification;
use lampas_image::{ImageAspect, ImageView, PixelFormat, Ycbcr, encode_exr, encode_png, recombine};
use lampas_model::ContentStage;
use lampas_model::direct3d11 as md;

use crate::content::{AspectChoice, Exported, ExportedSet, Selection};
use crate::{Command, ContentStageArg, Error};

fn is_direct3d11(path: &Path) -> Result<bool, Error> {
    let file = lampas_format::RawFile::open(path)?;
    Ok(file.api == GraphicsApi::Direct3D11)
}

fn d3d_error(message: impl Into<String>) -> Error {
    Error::Direct3D(FileError::Windows(message.into()))
}

pub(crate) fn dispatch(command: &Command) -> Result<Option<String>, Error> {
    match command {
        Command::Summary { capture, frame } => {
            if !is_direct3d11(capture)? {
                return Ok(None);
            }
            let data = d3d11::Capture::load(capture, Verification::Complete)?;
            data.select_frame(*frame)?;
            Ok(Some(d3d11::summary(&data)))
        }
        Command::Events {
            capture,
            draws,
            limit,
            frame,
        } => {
            if !is_direct3d11(capture)? {
                return Ok(None);
            }
            let data = d3d11::Capture::load(capture, Verification::Complete)?;
            let index = data.select_frame(*frame)?;
            Ok(Some(events_text(&data, index, *draws, *limit)))
        }
        Command::Resources {
            capture,
            kind,
            used_by,
            frame,
        } => {
            if !is_direct3d11(capture)? {
                return Ok(None);
            }
            let data = d3d11::Capture::load(capture, Verification::Complete)?;
            let index = data.select_frame(*frame)?;
            Ok(Some(resources_text(
                &data,
                index,
                kind.as_deref(),
                *used_by,
            )))
        }
        Command::Calls { capture, frame } => {
            if !is_direct3d11(capture)? {
                return Ok(None);
            }
            let data = d3d11::Capture::load(capture, Verification::Complete)?;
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
            if !is_direct3d11(capture)? {
                return Ok(None);
            }
            let data = d3d11::Capture::load(capture, Verification::Complete)?;
            let index = data.select_frame(*frame)?;
            let Some(id) = id else {
                return Err(Error::NoPresentedImage(capture.clone()));
            };
            let resource = ObjectId::from_raw(*id);
            let entry = data.resource(resource)?;
            let stage = match stage {
                ContentStageArg::Start => ContentStage::Start,
                ContentStageArg::End => ContentStage::End,
            };
            if entry.resource.kind.kind_name() == "buffer"
                && (*mip != 0 || *layer != 0 || *sample != 0 || slice.is_some() || aspect.is_some())
            {
                return Err(d3d_error(format!(
                    "Direct3D 11 resource {id} is a buffer and has no subresources"
                )));
            }
            let aspect = aspect.map(|value| match value {
                crate::AspectArg::Color => AspectChoice::Aspect(ImageAspect::Color),
                crate::AspectArg::Depth => AspectChoice::Aspect(ImageAspect::Depth),
                crate::AspectArg::Stencil => AspectChoice::Aspect(ImageAspect::Stencil),
                crate::AspectArg::Plane0 => AspectChoice::Aspect(ImageAspect::Plane0),
                crate::AspectArg::Plane1 => AspectChoice::Aspect(ImageAspect::Plane1),
                crate::AspectArg::Plane2 => AspectChoice::Aspect(ImageAspect::Plane2),
                crate::AspectArg::Planes => AspectChoice::Recombined,
            });
            if let Some(directory) = dir {
                let exported =
                    export_all(&data, resource, stage, index, aspect, *force, directory)?;
                Ok(Some(format!(
                    "wrote {} files={} size={}\n",
                    directory.display(),
                    exported.files.len(),
                    crate::format::bytes(exported.bytes)
                )))
            } else {
                let out = out.as_ref().ok_or(Error::MissingDestination)?;
                let selection = Selection {
                    mip_level: *mip,
                    array_layer: *layer,
                    sample: *sample,
                    aspect,
                    depth_slice: *slice,
                };
                let exported = export(&data, resource, stage, index, selection, out, *force)?;
                let format = if exported.format == "image" {
                    entry.resource.kind.kind_name()
                } else {
                    exported.format
                };
                Ok(Some(format!(
                    "wrote {} {} {format}\n",
                    out.display(),
                    crate::format::bytes(exported.bytes)
                )))
            }
        }
        Command::Screenshot {
            capture,
            out,
            force,
            frame,
        } => {
            if !is_direct3d11(capture)? {
                return Ok(None);
            }
            let data = d3d11::Capture::load(capture, Verification::Complete)?;
            let index = data.select_frame(*frame)?;
            let image = data
                .presented_image(index)
                .ok_or(Error::NoPresentedImage(capture.clone()))?;
            let selection = Selection {
                mip_level: 0,
                array_layer: 0,
                sample: 0,
                aspect: None,
                depth_slice: None,
            };
            let exported = export(
                &data,
                image,
                ContentStage::End,
                index,
                selection,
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
        Command::Replay {
            capture,
            out,
            validate,
            skip_compare,
            event,
            image,
            shader,
            content,
            edit,
            frame,
            ..
        } => {
            if !is_direct3d11(capture)? {
                return Ok(None);
            }
            if out.is_some() || event.is_some() || image.is_some() {
                return Err(Error::Direct3D(FileError::Windows(
                    "Direct3D 11 replay supports only --frame, --skip-compare and --validate"
                        .to_owned(),
                )));
            }
            let content_overrides = crate::parse_content_files(content)?;
            let mut data = d3d11::Capture::load(capture, Verification::Complete)?;
            let index = data.select_frame(*frame)?;
            let mut override_lines = Vec::new();
            for spec in shader {
                let (id, path) = crate::parse_id_file("--shader", spec)
                    .map_err(|message| Error::Direct3D(FileError::InvalidOverride(message)))?;
                let bytes = std::fs::read(&path)?;
                let length = bytes.len();
                data.override_shader(id, bytes)?;
                override_lines.push(format!("override shader {} bytes={length}\n", id.raw()));
            }
            for (id, bytes) in content_overrides {
                let length = bytes.len();
                data.override_start_content(index, id, bytes)?;
                override_lines.push(format!("override content {} bytes={length}\n", id.raw()));
            }
            for spec in edit {
                let (event, id, path) = crate::parse_edit_file(spec)
                    .map_err(|message| Error::Direct3D(FileError::InvalidOverride(message)))?;
                let bytes = std::fs::read(&path)?;
                let length = bytes.len();
                data.override_event_content(index, event, id, bytes)?;
                override_lines.push(format!(
                    "override edit event {event} resource {} bytes={length}\n",
                    id.raw()
                ));
            }
            let compare = !*skip_compare && override_lines.is_empty();
            let comparison =
                lampas_direct3d::windows::replay_d3d11(&data, index, compare, *validate)?;
            if compare && !comparison.identical {
                return Err(Error::ReplayMismatch {
                    differing: comparison.differing,
                    total: comparison.bytes,
                });
            }
            let mut text = format!(
                "replay {}\napi Direct3D 11\nframe {}\nresources {}\nbytes {}\n",
                capture.display(),
                index,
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
            if let Some(validation) = &comparison.validation {
                text.push_str(&format!("validation errors {}\n", validation.errors));
                for message in &validation.messages {
                    text.push_str(&format!("validation {message}\n"));
                }
                if validation.errors > 0 {
                    return Err(Error::Direct3D11Validation {
                        count: validation.errors,
                        messages: validation.messages.join("\n"),
                    });
                }
            }
            Ok(Some(text))
        }
        Command::Validate { capture } => {
            if !is_direct3d11(capture)? {
                return Ok(None);
            }
            let data = d3d11::Capture::load(capture, Verification::Complete)?;
            Ok(Some(d3d11::validate_text(&data)))
        }
        Command::Profile {
            capture,
            validate,
            frame,
        } => {
            if !is_direct3d11(capture)? {
                return Ok(None);
            }
            let data = d3d11::Capture::load(capture, Verification::Complete)?;
            let index = data.select_frame(*frame)?;
            let profile = lampas_direct3d::windows::profile_d3d11(&data, index, *validate)?;
            let text = crate::direct3d_report::profile_text(&profile);
            if let Some(validation) = &profile.validation
                && validation.errors > 0
            {
                return Err(Error::Direct3D11Validation {
                    count: validation.errors,
                    messages: validation.messages.join("\n"),
                });
            }
            Ok(Some(text))
        }
        Command::Shaders {
            capture,
            dump,
            disassemble,
            force,
        } => {
            if !is_direct3d11(capture)? {
                return Ok(None);
            }
            let data = d3d11::Capture::load(capture, Verification::Complete)?;
            Ok(Some(shaders_text(
                &data,
                dump.as_deref(),
                disassemble.as_deref(),
                *force,
            )?))
        }
        Command::Draw {
            capture,
            event,
            frame,
        } => {
            if !is_direct3d11(capture)? {
                return Ok(None);
            }
            let data = d3d11::Capture::load(capture, Verification::Complete)?;
            let index = data.select_frame(*frame)?;
            Ok(Some(crate::direct3d11_report::draw_text(
                &data, index, *event,
            )?))
        }
        Command::Usage {
            capture,
            resource,
            frame,
        } => {
            if !is_direct3d11(capture)? {
                return Ok(None);
            }
            let data = d3d11::Capture::load(capture, Verification::Complete)?;
            let index = data.select_frame(*frame)?;
            Ok(Some(crate::direct3d11_report::usage_text(
                &data,
                index,
                ObjectId::from_raw(*resource),
            )?))
        }
        Command::History {
            capture,
            x,
            y,
            id,
            aspect,
            mip,
            layer,
            events,
            validate,
            frame,
        } => {
            if !is_direct3d11(capture)? {
                return Ok(None);
            }
            let data = d3d11::Capture::load(capture, Verification::Complete)?;
            let index = data.select_frame(*frame)?;
            Ok(Some(crate::direct3d11_report::history_text(
                &data, index, *x, *y, *id, *aspect, *mip, *layer, *events, *validate,
            )?))
        }
        Command::Geometry {
            capture,
            event,
            instance,
            sub,
            first,
            count,
            frame,
            ..
        } => {
            if !is_direct3d11(capture)? {
                return Ok(None);
            }
            let data = d3d11::Capture::load(capture, Verification::Complete)?;
            let index = data.select_frame(*frame)?;
            Ok(Some(crate::direct3d11_report::geometry_text(
                &data, index, *event, *instance, *sub, *first, *count,
            )?))
        }
        Command::Pipelines { capture } => {
            if !is_direct3d11(capture)? {
                return Ok(None);
            }
            let data = d3d11::Capture::load(capture, Verification::Complete)?;
            Ok(Some(crate::direct3d11_report::pipelines_text(&data)))
        }
        Command::Submissions { capture, frame } => {
            if !is_direct3d11(capture)? {
                return Ok(None);
            }
            let data = d3d11::Capture::load(capture, Verification::Complete)?;
            let index = data.select_frame(*frame)?;
            Ok(Some(crate::direct3d11_report::submissions_text(
                &data, index,
            )))
        }
        Command::Timing { capture, frame } => {
            if !is_direct3d11(capture)? {
                return Ok(None);
            }
            let data = d3d11::Capture::load(capture, Verification::Complete)?;
            let _ = data.select_frame(*frame)?;
            Ok(Some(crate::direct3d11_report::timing_text()))
        }
        Command::Minimize { capture, .. } => unsupported_if_direct3d11(capture, "minimize"),
        Command::ShaderTrace { capture, .. } => unsupported_if_direct3d11(capture, "shader-trace"),
        Command::Diff { .. } => Ok(None),
        Command::Capture { .. } | Command::Layer { .. } | Command::Session | Command::Update => {
            Ok(None)
        }
    }
}

fn shaders_text(
    capture: &d3d11::Capture,
    dump: Option<&Path>,
    disassemble: Option<&Path>,
    force: bool,
) -> Result<String, Error> {
    use std::fmt::Write as _;
    let mut out = String::from("owner stage bytes detail\n");
    for (id, shader) in &capture.shaders {
        let mut detail = Vec::new();
        if shader.stream_output.is_some() {
            detail.push("stream-output".to_owned());
        }
        if let Some(linkage) = shader.class_linkage {
            detail.push(format!("linkage={}", linkage.raw()));
        }
        let detail = if detail.is_empty() {
            "-".to_owned()
        } else {
            detail.join(",")
        };
        let _ = writeln!(
            out,
            "shader:{} {} {} {}",
            id.raw(),
            shader.stage.name(),
            shader.bytecode.len(),
            detail
        );
    }
    let _ = writeln!(out, "shaders {}", capture.shaders.len());
    if let Some(directory) = dump {
        std::fs::create_dir_all(directory)?;
        let mut written = 0usize;
        for (id, shader) in &capture.shaders {
            let path = directory.join(format!("shader-{}-{}.dxbc", id.raw(), shader.stage.name()));
            crate::content::write_file(&path, &shader.bytecode, force)?;
            written += 1;
        }
        eprintln!("dxbc {} files={written}", directory.display());
    }
    if let Some(directory) = disassemble {
        std::fs::create_dir_all(directory)?;
        let mut written = 0usize;
        for (id, shader) in &capture.shaders {
            let text = lampas_direct3d::windows::disassemble_dxil(&shader.bytecode).map_err(
                |message| {
                    Error::Direct3D(FileError::Windows(format!(
                        "shader-{}-{} disassembly failed: {message}",
                        id.raw(),
                        shader.stage.name()
                    )))
                },
            )?;
            let path = directory.join(format!(
                "shader-{}-{}.dxbcasm",
                id.raw(),
                shader.stage.name()
            ));
            crate::content::write_file(&path, text.as_bytes(), force)?;
            written += 1;
        }
        eprintln!("dxbcasm {} files={written}", directory.display());
    }
    Ok(out)
}

fn unsupported_if_direct3d11(path: &Path, command: &'static str) -> Result<Option<String>, Error> {
    if is_direct3d11(path)? {
        Err(Error::Direct3D11Unsupported { command })
    } else {
        Ok(None)
    }
}

fn is_draw(command: &md::Command) -> bool {
    matches!(
        command,
        md::Command::Draw { .. }
            | md::Command::DrawIndexed { .. }
            | md::Command::DrawInstanced { .. }
            | md::Command::DrawIndexedInstanced { .. }
            | md::Command::DrawAuto
            | md::Command::DrawInstancedIndirect { .. }
            | md::Command::DrawIndexedInstancedIndirect { .. }
            | md::Command::Dispatch { .. }
            | md::Command::DispatchIndirect { .. }
    )
}

fn format_f32(value: f32) -> String {
    crate::format::short(f64::from(value))
}

fn describe_box(rect: &lampas_model::direct3d::Box3D) -> String {
    format!(
        "{}..{}x{}..{}x{}..{}",
        rect.left, rect.right, rect.top, rect.bottom, rect.front, rect.back
    )
}

pub(crate) fn command_description(command: &md::Command) -> String {
    match command {
        md::Command::SetInputLayout(layout) => format!(
            "input-layout {}",
            layout.map_or_else(|| "none".to_owned(), |id| id.raw().to_string())
        ),
        md::Command::SetVertexBuffers { start_slot, slots } => {
            format!("vertex-buffers slot {start_slot} count {}", slots.len())
        }
        md::Command::SetIndexBuffer {
            resource,
            format,
            offset,
        } => format!(
            "index-buffer {}@{offset} format 0x{format:x}",
            resource.map_or_else(|| "none".to_owned(), |id| id.raw().to_string())
        ),
        md::Command::SetPrimitiveTopology(topology) => format!("topology {topology}"),
        md::Command::SetShader {
            stage,
            shader,
            class_instances,
        } => format!(
            "{} {}{}",
            stage.name(),
            shader.map_or_else(|| "none".to_owned(), |id| id.raw().to_string()),
            if class_instances.is_empty() {
                String::new()
            } else {
                format!(" classInstances {}", class_instances.len())
            }
        ),
        md::Command::SetConstantBuffers {
            stage,
            start_slot,
            buffers,
        } => format!(
            "{}-constant-buffers slot {start_slot} count {}",
            stage.name(),
            buffers.len()
        ),
        md::Command::SetShaderResources {
            stage,
            start_slot,
            views,
        } => format!(
            "{}-shader-resources slot {start_slot} count {}",
            stage.name(),
            views.len()
        ),
        md::Command::SetSamplers {
            stage,
            start_slot,
            samplers,
        } => format!(
            "{}-samplers slot {start_slot} count {}",
            stage.name(),
            samplers.len()
        ),
        md::Command::SetUnorderedAccessViews {
            start_slot, views, ..
        } => format!(
            "unordered-access-views slot {start_slot} count {}",
            views.len()
        ),
        md::Command::SetRenderTargets {
            render_targets,
            depth_stencil,
        } => format!(
            "render-targets {} depth {}",
            render_targets.len(),
            depth_stencil.map_or_else(|| "none".to_owned(), |id| id.raw().to_string())
        ),
        md::Command::SetRenderTargetsAndUnorderedAccessViews {
            render_targets,
            depth_stencil,
            uav_start_slot,
            uavs,
            ..
        } => format!(
            "render-targets-and-uavs {} depth {} uav-slot {uav_start_slot} uavs {}",
            render_targets.as_ref().map_or(0, Vec::len),
            depth_stencil.map_or_else(|| "none".to_owned(), |id| id.raw().to_string()),
            uavs.as_ref().map_or(0, Vec::len)
        ),
        md::Command::SetBlendState {
            state,
            factor,
            sample_mask,
        } => format!(
            "blend-state {} factor {} {} {} {} mask {sample_mask:#x}",
            state.map_or_else(|| "none".to_owned(), |id| id.raw().to_string()),
            format_f32(factor[0]),
            format_f32(factor[1]),
            format_f32(factor[2]),
            format_f32(factor[3])
        ),
        md::Command::SetDepthStencilState { state, stencil_ref } => format!(
            "depth-stencil-state {} stencil-ref {stencil_ref}",
            state.map_or_else(|| "none".to_owned(), |id| id.raw().to_string())
        ),
        md::Command::SetRasterizerState(state) => format!(
            "rasterizer-state {}",
            state.map_or_else(|| "none".to_owned(), |id| id.raw().to_string())
        ),
        md::Command::SetViewports(viewports) => format!("viewports {}", viewports.len()),
        md::Command::SetScissorRects(rects) => format!("scissor-rects {}", rects.len()),
        md::Command::ClearRenderTargetView { view, color } => format!(
            "clear-render-target {} color {} {} {} {}",
            view.raw(),
            format_f32(color[0]),
            format_f32(color[1]),
            format_f32(color[2]),
            format_f32(color[3])
        ),
        md::Command::ClearDepthStencilView {
            view,
            flags,
            depth,
            stencil,
        } => format!(
            "clear-depth-stencil {} flags {flags:#x} depth {} stencil {stencil}",
            view.raw(),
            format_f32(*depth)
        ),
        md::Command::ClearUnorderedAccessViewUint { view, values } => format!(
            "clear-uav-uint {} {} {} {} {}",
            view.raw(),
            values[0],
            values[1],
            values[2],
            values[3]
        ),
        md::Command::ClearUnorderedAccessViewFloat { view, values } => format!(
            "clear-uav-float {} {} {} {} {}",
            view.raw(),
            format_f32(values[0]),
            format_f32(values[1]),
            format_f32(values[2]),
            format_f32(values[3])
        ),
        md::Command::Draw {
            vertex_count,
            start_vertex,
        } => format!("draw vertices {vertex_count} first {start_vertex}"),
        md::Command::DrawIndexed {
            index_count,
            start_index,
            base_vertex,
        } => format!(
            "draw-indexed indices {index_count} first-index {start_index} base-vertex {base_vertex}"
        ),
        md::Command::DrawInstanced {
            vertex_count_per_instance,
            instance_count,
            start_vertex,
            start_instance,
        } => format!(
            "draw-instanced vertices {vertex_count_per_instance} instances {instance_count} first {start_vertex} first-instance {start_instance}"
        ),
        md::Command::DrawIndexedInstanced {
            index_count_per_instance,
            instance_count,
            start_index,
            base_vertex,
            start_instance,
        } => format!(
            "draw-indexed-instanced indices {index_count_per_instance} instances {instance_count} first-index {start_index} base-vertex {base_vertex} first-instance {start_instance}"
        ),
        md::Command::Dispatch { x, y, z } => format!("dispatch {x} {y} {z}"),
        md::Command::CopyResource {
            destination,
            source,
        } => format!("copy-resource {} -> {}", source.raw(), destination.raw()),
        md::Command::CopySubresourceRegion {
            destination,
            destination_subresource,
            destination_x,
            destination_y,
            destination_z,
            source,
            source_subresource,
            source_box,
        } => format!(
            "copy-subresource {}#{}@{destination_x},{destination_y},{destination_z} -> {}#{} box {}",
            source.raw(),
            source_subresource,
            destination.raw(),
            destination_subresource,
            source_box
                .as_ref()
                .map_or_else(|| "full".to_owned(), describe_box)
        ),
        md::Command::UpdateSubresource {
            destination,
            destination_subresource,
            destination_box,
            data,
        } => format!(
            "update-subresource {}#{} bytes {} box {}",
            destination.raw(),
            destination_subresource,
            data.len(),
            destination_box
                .as_ref()
                .map_or_else(|| "full".to_owned(), describe_box)
        ),
        md::Command::MapWrite {
            resource,
            subresource,
            map_type,
            data,
        } => format!(
            "map-write {}#{} type {map_type} bytes {}",
            resource.raw(),
            subresource,
            data.len()
        ),
        md::Command::ResolveSubresource {
            destination,
            destination_subresource,
            source,
            source_subresource,
            format,
        } => format!(
            "resolve-subresource {}:{} -> {}:{} format 0x{format:x}",
            source.raw(),
            source_subresource,
            destination.raw(),
            destination_subresource
        ),
        md::Command::GenerateMips(view) => format!("generate-mips {}", view.raw()),
        md::Command::SetConstantBufferRanges {
            stage,
            start_slot,
            buffers,
            ..
        } => format!(
            "{}-constant-buffer-ranges slot {start_slot} count {}",
            stage.name(),
            buffers.len()
        ),
        md::Command::DrawAuto => "draw-auto".to_owned(),
        md::Command::DrawInstancedIndirect { buffer, offset } => {
            format!("draw-instanced-indirect {}@{offset}", buffer.raw())
        }
        md::Command::DrawIndexedInstancedIndirect { buffer, offset } => {
            format!("draw-indexed-instanced-indirect {}@{offset}", buffer.raw())
        }
        md::Command::DispatchIndirect { buffer, offset } => {
            format!("dispatch-indirect {}@{offset}", buffer.raw())
        }
        md::Command::SetStreamOutputTargets { targets } => format!(
            "stream-output-targets {} count {}",
            targets
                .iter()
                .filter_map(|target| target.map(|target| target.buffer.raw()))
                .map(|raw| raw.to_string())
                .collect::<Vec<_>>()
                .join(","),
            targets.len()
        ),
        md::Command::BeginQuery(query) => format!("begin-query {}", query.raw()),
        md::Command::EndQuery(query) => format!("end-query {}", query.raw()),
        md::Command::SetPredication { predicate, value } => format!(
            "predication {} value {value}",
            predicate.map_or_else(|| "none".to_owned(), |id| id.raw().to_string())
        ),
        md::Command::CopyStructureCount {
            destination,
            destination_offset,
            source,
        } => format!(
            "copy-structure-count {}@{destination_offset} <- {}",
            destination.raw(),
            source.raw()
        ),
        md::Command::CopySubresourceRegion1 {
            destination,
            destination_subresource,
            destination_x,
            destination_y,
            destination_z,
            source,
            source_subresource,
            source_box,
            copy_flags,
        } => format!(
            "copy-subresource1 {}#{}@{destination_x},{destination_y},{destination_z} -> {}#{} box {} flags {copy_flags:#x}",
            source.raw(),
            source_subresource,
            destination.raw(),
            destination_subresource,
            source_box
                .as_ref()
                .map_or_else(|| "full".to_owned(), describe_box)
        ),
        md::Command::UpdateSubresource1 {
            destination,
            destination_subresource,
            destination_box,
            data,
            copy_flags,
        } => format!(
            "update-subresource1 {}#{} bytes {} box {} flags {copy_flags:#x}",
            destination.raw(),
            destination_subresource,
            data.len(),
            destination_box
                .as_ref()
                .map_or_else(|| "full".to_owned(), describe_box)
        ),
        md::Command::ClearView { view, color, rects } => format!(
            "clear-view {} color {} {} {} {} rects {}",
            view.raw(),
            format_f32(color[0]),
            format_f32(color[1]),
            format_f32(color[2]),
            format_f32(color[3]),
            rects.len()
        ),
        md::Command::DiscardResource(resource) => format!("discard-resource {}", resource.raw()),
        md::Command::DiscardView { view, rects } => {
            format!("discard-view {} rects {}", view.raw(), rects.len())
        }
        md::Command::SetResourceMinLOD { resource, min_lod } => format!(
            "resource-min-lod {} {}",
            resource.raw(),
            format_f32(*min_lod)
        ),
        md::Command::ExecuteCommandList {
            list,
            restore_state,
        } => format!(
            "execute-command-list {} restore {restore_state}",
            list.raw()
        ),
        md::Command::ClearState => "clear-state".to_owned(),
        md::Command::Flush => "flush".to_owned(),
        md::Command::SwapDeviceContextState { state } => {
            format!("swap-context-state {}", state.raw())
        }
        md::Command::SignalFence { fence, value } => {
            format!("signal-fence {} {value}", fence.raw())
        }
        md::Command::WaitFence { fence, value } => format!("wait-fence {} {value}", fence.raw()),
        md::Command::Flush1 { context_type } => format!("flush1 {context_type}"),
        md::Command::SetHardwareProtectionState { enabled } => {
            format!("hardware-protection {enabled}")
        }
        md::Command::UpdateTileMappings { update } => format!(
            "tile-mappings resource {} regions {} ranges {}",
            update.resource.raw(),
            update.regions.len(),
            update.ranges.len()
        ),
        md::Command::CopyTileMappings { copy } => format!(
            "copy-tile-mappings {} -> {}",
            copy.source.raw(),
            copy.destination.raw()
        ),
        md::Command::CopyTiles {
            tiled_resource,
            buffer,
            flags,
            ..
        } => format!(
            "copy-tiles {} <- {} flags {flags:#x}",
            tiled_resource.raw(),
            buffer.raw()
        ),
        md::Command::UpdateTiles {
            destination,
            tile_region_size,
            data,
            flags,
            ..
        } => format!(
            "update-tiles {} tiles {} bytes {} flags {flags:#x}",
            destination.raw(),
            tile_region_size.num_tiles,
            data.len()
        ),
        md::Command::ResizeTilePool {
            tile_pool,
            new_size,
        } => format!("resize-tile-pool {} {new_size}", tile_pool.raw()),
        md::Command::TiledResourceBarrier { before, after } => format!(
            "tiled-resource-barrier {} -> {}",
            before.map_or_else(|| "none".to_owned(), |id| id.raw().to_string()),
            after.map_or_else(|| "none".to_owned(), |id| id.raw().to_string())
        ),
        md::Command::SetMarker { label, data } => format!("marker \"{label}\" {data}"),
        md::Command::BeginEvent { label, data } => format!("begin-event \"{label}\" {data}"),
        md::Command::EndEvent => "end-event".to_owned(),
        md::Command::WriteSubresource {
            resource,
            subresource,
            data,
            ..
        } => format!(
            "write-subresource {}#{} bytes {}",
            resource.raw(),
            subresource,
            data.len()
        ),
        md::Command::AcquireKeyedMutex {
            resource,
            key,
            milliseconds,
        } => format!(
            "acquire-keyed-mutex {} key {key} timeout {milliseconds}",
            resource.raw()
        ),
        md::Command::ReleaseKeyedMutex { resource, key } => {
            format!("release-keyed-mutex {} key {key}", resource.raw())
        }
    }
}

fn events_text(capture: &d3d11::Capture, frame: u32, draws: bool, limit: Option<usize>) -> String {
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

fn calls_text(capture: &d3d11::Capture, frame: u32) -> String {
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
            md::ResourceKind::Texture1D(_) => kind == "texture" || kind == "texture1d",
            md::ResourceKind::Texture2D(_) => kind == "texture" || kind == "texture2d",
            md::ResourceKind::Texture3D(_) => kind == "texture" || kind == "texture3d",
        },
    }
}

fn resources_text(
    capture: &d3d11::Capture,
    frame: u32,
    kind: Option<&str>,
    used_by: Option<u32>,
) -> String {
    use std::fmt::Write as _;
    let selected_resources: Option<std::collections::BTreeSet<ObjectId>> =
        used_by.and_then(|event| {
            if event == 0 {
                return None;
            }
            let query = crate::direct3d11_report::query_frame(capture, frame);
            query
                .events
                .iter()
                .find(|candidate| candidate.id == event)
                .map(|event| {
                    event
                        .accesses
                        .iter()
                        .map(|access| access.resource)
                        .collect()
                })
        });
    let mut out = String::new();
    let mut count = 0usize;
    for resource in capture.resources.values() {
        if !kind_matches(kind, &resource.resource) {
            continue;
        }
        if selected_resources
            .as_ref()
            .is_some_and(|selected| !selected.contains(&resource.id))
        {
            continue;
        }
        match &resource.resource.kind {
            md::ResourceKind::Buffer(buffer) => {
                let _ = writeln!(
                    out,
                    "resource {} kind buffer size {} usage {} bind {:#x}",
                    resource.id.raw(),
                    crate::format::bytes(u64::from(buffer.byte_width)),
                    buffer.usage,
                    buffer.bind_flags
                );
            }
            md::ResourceKind::Texture1D(texture) => {
                let _ = writeln!(
                    out,
                    "resource {} kind texture1d extent {} array {} mips {} format 0x{:x} usage {} bind {:#x}",
                    resource.id.raw(),
                    texture.width,
                    texture.array_size,
                    texture.mip_levels,
                    texture.format,
                    texture.usage,
                    texture.bind_flags
                );
            }
            md::ResourceKind::Texture2D(texture) => {
                let _ = writeln!(
                    out,
                    "resource {} kind texture2d extent {}x{} array {} mips {} format 0x{:x} usage {} bind {:#x}",
                    resource.id.raw(),
                    texture.width,
                    texture.height,
                    texture.array_size,
                    texture.mip_levels,
                    texture.format,
                    texture.usage,
                    texture.bind_flags
                );
            }
            md::ResourceKind::Texture3D(texture) => {
                let _ = writeln!(
                    out,
                    "resource {} kind texture3d extent {}x{}x{} mips {} format 0x{:x} usage {} bind {:#x}",
                    resource.id.raw(),
                    texture.width,
                    texture.height,
                    texture.depth,
                    texture.mip_levels,
                    texture.format,
                    texture.usage,
                    texture.bind_flags
                );
            }
        }
        count += 1;
    }
    out.push_str(&format!("resources {count}\n"));
    out
}

enum Extension {
    Raw,
    Png,
    Exr,
}

impl Extension {
    fn parse(out: &Path) -> Result<Self, Error> {
        let extension = out
            .extension()
            .and_then(|value| value.to_str())
            .ok_or_else(|| Error::MissingExtension {
                path: out.to_path_buf(),
            })?
            .to_lowercase();
        match extension.as_str() {
            "raw" => Ok(Self::Raw),
            "png" => Ok(Self::Png),
            "exr" => Ok(Self::Exr),
            _ => Err(Error::UnsupportedExtension {
                path: out.to_path_buf(),
                extension,
            }),
        }
    }
}

fn default_aspect(format: PixelFormat) -> ImageAspect {
    if format.is_multiplanar() {
        ImageAspect::Plane0
    } else if format.is_depth() {
        ImageAspect::Depth
    } else {
        ImageAspect::Color
    }
}

type SelectedTexture<'a> = (&'a [u8], PixelFormat, ImageAspect, [u32; 3], u32);

fn resource_format(kind: &md::ResourceKind) -> Result<PixelFormat, Error> {
    let code = match kind {
        md::ResourceKind::Buffer(_) => {
            return Err(d3d_error("resource is a buffer and has no pixel format"));
        }
        md::ResourceKind::Texture1D(texture) => texture.format,
        md::ResourceKind::Texture2D(texture) => texture.format,
        md::ResourceKind::Texture3D(texture) => texture.format,
    };
    PixelFormat::from_dxgi_code(code).ok_or_else(|| {
        d3d_error(format!(
            "Direct3D 11 texture format 0x{code:x} has no pixel decoder"
        ))
    })
}

fn texture_view<'a>(
    entry: &d3d11::Resource,
    data: &'a [u8],
    selection: Selection,
    resource: u32,
) -> Result<SelectedTexture<'a>, Error> {
    if matches!(entry.resource.kind, md::ResourceKind::Buffer(_)) {
        return Err(d3d_error("resource is a buffer"));
    }
    if let md::ResourceKind::Texture2D(texture) = &entry.resource.kind
        && texture.sample_count > 1
    {
        let layout = lampas_direct3d::layout::msaa_layout11(texture).map_err(d3d_error)?;
        if data.len() as u64 != layout.total_bytes {
            return Err(d3d_error(format!(
                "Direct3D 11 multisampled texture content has {} bytes, expected {}",
                data.len(),
                layout.total_bytes
            )));
        }
        if selection.mip_level != 0
            || selection.array_layer >= layout.layers
            || selection.sample >= layout.sample_count
        {
            return Err(Error::MissingSubresource {
                id: resource,
                mip: selection.mip_level,
                layer: selection.array_layer,
            });
        }
        if selection.depth_slice.is_some() {
            return Err(Error::NotVolumetric { depth: 1 });
        }
        let format = resource_format(&entry.resource.kind)?;
        let aspect = match selection.aspect {
            Some(AspectChoice::Aspect(aspect)) => aspect,
            Some(AspectChoice::Recombined) => {
                return Err(d3d_error(
                    "Direct3D 11 recombined plane export is not supported yet",
                ));
            }
            None => default_aspect(format),
        };
        let slice = layout
            .slices
            .iter()
            .find(|slice| {
                slice.aspect == aspect
                    && slice.layer == selection.array_layer
                    && slice.sample == selection.sample
            })
            .ok_or_else(|| {
                d3d_error(format!(
                    "Direct3D 11 multisampled texture has no {} plane for sample {}",
                    aspect.name(),
                    selection.sample
                ))
            })?;
        let start = usize::try_from(slice.offset)
            .map_err(|_| d3d_error("Direct3D 11 multisample slice offset overflow"))?;
        let len = usize::try_from(slice.len)
            .map_err(|_| d3d_error("Direct3D 11 multisample slice size overflow"))?;
        let bytes = data
            .get(start..start + len)
            .ok_or_else(|| d3d_error("Direct3D 11 multisampled texture content is truncated"))?;
        return Ok((
            bytes,
            format,
            aspect,
            [layout.width, layout.height, 1],
            slice.row_bytes,
        ));
    }
    if let Some(layout) = d3d11::planar_layout(&entry.resource.kind).map_err(d3d_error)? {
        if selection.mip_level != 0
            || selection.array_layer >= layout.layers
            || selection.sample != 0
        {
            return Err(Error::MissingSubresource {
                id: resource,
                mip: selection.mip_level,
                layer: selection.array_layer,
            });
        }
        if selection.depth_slice.is_some() {
            return Err(Error::NotVolumetric { depth: 1 });
        }
        let format = resource_format(&entry.resource.kind)?;
        let aspect = match selection.aspect {
            Some(AspectChoice::Aspect(aspect)) => aspect,
            Some(AspectChoice::Recombined) => {
                return Err(d3d_error(
                    "Direct3D 11 recombined plane export must select a plane image",
                ));
            }
            None => default_aspect(format),
        };
        let slice = layout
            .slices
            .iter()
            .find(|slice| slice.layer == selection.array_layer && slice.aspect == aspect)
            .ok_or(Error::MissingSubresourceAspect {
                id: resource,
                mip: selection.mip_level,
                layer: selection.array_layer,
                aspect: aspect.name(),
            })?;
        let start = usize::try_from(slice.offset)
            .map_err(|_| d3d_error("Direct3D 11 planar slice offset overflow"))?;
        let len = usize::try_from(slice.len)
            .map_err(|_| d3d_error("Direct3D 11 planar slice size overflow"))?;
        let bytes = data
            .get(start..start + len)
            .ok_or_else(|| d3d_error("Direct3D 11 planar texture content is truncated"))?;
        return Ok((bytes, format, aspect, slice.extent, slice.row_bytes));
    }
    if selection.sample != 0 {
        return Err(Error::MissingSubresource {
            id: resource,
            mip: selection.mip_level,
            layer: selection.array_layer,
        });
    }
    let slices = d3d11::resource_slices(&entry.resource.kind, data).map_err(d3d_error)?;
    let (slice, bytes) = slices
        .iter()
        .find(|(slice, _)| slice.mip == selection.mip_level && slice.layer == selection.array_layer)
        .ok_or(Error::MissingSubresource {
            id: resource,
            mip: selection.mip_level,
            layer: selection.array_layer,
        })?;
    let format = resource_format(&entry.resource.kind)?;
    let aspect = match selection.aspect {
        Some(AspectChoice::Aspect(aspect)) => aspect,
        Some(AspectChoice::Recombined) => {
            return Err(d3d_error(
                "Direct3D 11 recombined plane export is not supported yet",
            ));
        }
        None => default_aspect(format),
    };
    let layout = format.aspect_layout(aspect).ok_or_else(|| {
        d3d_error(format!(
            "Direct3D 11 format {format} has no {} aspect",
            aspect.name()
        ))
    })?;
    if layout.element_bytes != format.block().bytes {
        return Err(d3d_error(format!(
            "Direct3D 11 format {format} cannot export {} independently from its packed storage",
            aspect.name()
        )));
    }
    if let Some(depth_slice) = selection.depth_slice {
        if slice.depth <= 1 {
            return Err(Error::NotVolumetric { depth: 1 });
        }
        if depth_slice >= slice.depth {
            return Err(d3d_error(format!(
                "Direct3D 11 depth slice {depth_slice} is outside 0..{}",
                slice.depth
            )));
        }
        let slice_len = slice.rows as usize * slice.row_bytes as usize;
        let start = depth_slice as usize * slice_len;
        let end = start + slice_len;
        let sub = bytes.get(start..end).ok_or_else(|| {
            d3d_error("Direct3D 11 texture content is truncated for the requested depth slice")
        })?;
        return Ok((
            sub,
            format,
            aspect,
            [slice.width, slice.height, 1],
            slice.row_bytes,
        ));
    }
    Ok((
        bytes,
        format,
        aspect,
        [slice.width, slice.height, slice.depth],
        slice.row_bytes,
    ))
}

fn write_view(
    format: PixelFormat,
    aspect: ImageAspect,
    extent: [u32; 3],
    row_pitch: u32,
    data: &[u8],
    out: &Path,
    force: bool,
) -> Result<Exported, Error> {
    let extension = Extension::parse(out)?;
    let view = ImageView::new(format, aspect, extent, row_pitch, data)
        .map_err(|error| d3d_error(format!("Direct3D 11 texture view failed: {error}")))?;
    match extension {
        Extension::Raw => {
            let bytes = view.data().to_vec();
            crate::content::write_file(out, &bytes, force)?;
            Ok(Exported {
                bytes: bytes.len() as u64,
                format: "image",
            })
        }
        Extension::Png => {
            let image = view
                .to_rgba8()
                .map_err(|error| d3d_error(format!("Direct3D 11 PNG decode failed: {error}")))?;
            let encoded = encode_png(image.width, image.height, &image.pixels)?;
            crate::content::write_file(out, &encoded, force)?;
            Ok(Exported {
                bytes: encoded.len() as u64,
                format: "png",
            })
        }
        Extension::Exr => {
            let image = view
                .to_rgba32f()
                .map_err(|error| d3d_error(format!("Direct3D 11 EXR decode failed: {error}")))?;
            let encoded = encode_exr(image.width, image.height, &image.pixels)?;
            crate::content::write_file(out, &encoded, force)?;
            Ok(Exported {
                bytes: encoded.len() as u64,
                format: "exr",
            })
        }
    }
}

fn export(
    capture: &d3d11::Capture,
    resource: ObjectId,
    stage: ContentStage,
    frame: u32,
    selection: Selection,
    out: &Path,
    force: bool,
) -> Result<Exported, Error> {
    let entry = capture.resource(resource)?;
    let data = capture.content(frame, resource, stage).ok_or_else(|| {
        d3d_error(format!(
            "resource {} has no {} content",
            resource.raw(),
            match stage {
                ContentStage::Start => "start",
                ContentStage::End => "end",
            }
        ))
    })?;
    if let md::ResourceKind::Buffer(_) = &entry.resource.kind {
        if selection.mip_level != 0
            || selection.array_layer != 0
            || selection.sample != 0
            || selection.depth_slice.is_some()
            || selection.aspect.is_some()
        {
            return Err(d3d_error(format!(
                "Direct3D 11 resource {} is a buffer and has no subresources",
                resource.raw()
            )));
        }
        let extension = Extension::parse(out)?;
        if !matches!(extension, Extension::Raw) {
            return Err(Error::UnsupportedExtension {
                path: out.to_path_buf(),
                extension: out
                    .extension()
                    .and_then(|value| value.to_str())
                    .unwrap_or_default()
                    .to_owned(),
            });
        }
        crate::content::write_file(out, data, force)?;
        return Ok(Exported {
            bytes: data.len() as u64,
            format: "buffer",
        });
    }
    if selection.aspect == Some(AspectChoice::Recombined) {
        return export_recombined(entry, data, selection, out, force, resource.raw());
    }
    let (slice, format, aspect, extent, row_pitch) =
        texture_view(entry, data, selection, resource.raw())?;
    write_view(format, aspect, extent, row_pitch, slice, out, force)
}

fn export_recombined(
    entry: &d3d11::Resource,
    data: &[u8],
    selection: Selection,
    out: &Path,
    force: bool,
    resource: u32,
) -> Result<Exported, Error> {
    let format = resource_format(&entry.resource.kind)?;
    let layout = d3d11::planar_layout(&entry.resource.kind)
        .map_err(d3d_error)?
        .ok_or(Error::MissingAspect {
            id: resource,
            aspect: "plane",
        })?;
    if selection.depth_slice.is_some() {
        return Err(Error::NotImage);
    }
    if selection.mip_level != 0 || selection.array_layer >= layout.layers || selection.sample != 0 {
        return Err(Error::MissingSubresource {
            id: resource,
            mip: selection.mip_level,
            layer: selection.array_layer,
        });
    }
    let plane = |aspect: ImageAspect, name: &'static str| -> Result<ImageView<'_>, Error> {
        let slice = layout
            .slices
            .iter()
            .find(|slice| slice.layer == selection.array_layer && slice.aspect == aspect)
            .ok_or(Error::MissingSubresourceAspect {
                id: resource,
                mip: selection.mip_level,
                layer: selection.array_layer,
                aspect: name,
            })?;
        let start = usize::try_from(slice.offset)
            .map_err(|_| d3d_error("Direct3D 11 planar slice offset overflow"))?;
        let len = usize::try_from(slice.len)
            .map_err(|_| d3d_error("Direct3D 11 planar slice size overflow"))?;
        let bytes = data
            .get(start..start + len)
            .ok_or_else(|| d3d_error("Direct3D 11 planar texture content is truncated"))?;
        ImageView::new(format, aspect, slice.extent, slice.row_bytes, bytes)
            .map_err(|error| d3d_error(format!("Direct3D 11 texture view failed: {error}")))
    };
    let luma = plane(ImageAspect::Plane0, "plane 0")?;
    let blue = plane(ImageAspect::Plane1, "plane 1")?;
    let red =
        match layout.slices.iter().find(|slice| {
            slice.layer == selection.array_layer && slice.aspect == ImageAspect::Plane2
        }) {
            Some(_) => plane(ImageAspect::Plane2, "plane 2")?,
            None => plane(ImageAspect::Plane1, "plane 1")?,
        };
    let converted = recombine(&luma, &blue, &red, Ycbcr::default())
        .map_err(|error| d3d_error(format!("Direct3D 11 YCbCr recombine failed: {error}")))?;
    let extension = Extension::parse(out)?;
    match extension {
        Extension::Raw => {
            let bytes: Vec<u8> = converted
                .pixels
                .iter()
                .map(|value| (value.clamp(0.0, 1.0) * 255.0).round() as u8)
                .collect();
            crate::content::write_file(out, &bytes, force)?;
            Ok(Exported {
                bytes: bytes.len() as u64,
                format: "image",
            })
        }
        Extension::Png => {
            let pixels: Vec<u8> = converted
                .pixels
                .iter()
                .map(|value| (value.clamp(0.0, 1.0) * 255.0).round() as u8)
                .collect();
            let encoded = encode_png(converted.width, converted.height, &pixels)?;
            crate::content::write_file(out, &encoded, force)?;
            Ok(Exported {
                bytes: encoded.len() as u64,
                format: "png",
            })
        }
        Extension::Exr => {
            let encoded = encode_exr(converted.width, converted.height, &converted.pixels)?;
            crate::content::write_file(out, &encoded, force)?;
            Ok(Exported {
                bytes: encoded.len() as u64,
                format: "exr",
            })
        }
    }
}

fn export_all(
    capture: &d3d11::Capture,
    resource: ObjectId,
    stage: ContentStage,
    frame: u32,
    aspect: Option<AspectChoice>,
    force: bool,
    directory: &Path,
) -> Result<ExportedSet, Error> {
    let entry = capture.resource(resource)?;
    let data = capture.content(frame, resource, stage).ok_or_else(|| {
        d3d_error(format!(
            "resource {} has no {} content",
            resource.raw(),
            match stage {
                ContentStage::Start => "start",
                ContentStage::End => "end",
            }
        ))
    })?;
    std::fs::create_dir_all(directory)?;
    if let md::ResourceKind::Buffer(_) = &entry.resource.kind {
        let path = directory.join(format!("{}-buffer.raw", resource.raw()));
        crate::content::write_file(&path, data, force)?;
        return Ok(ExportedSet {
            files: vec![path],
            bytes: data.len() as u64,
        });
    }
    if let md::ResourceKind::Texture2D(texture) = &entry.resource.kind
        && texture.sample_count > 1
    {
        let layout = lampas_direct3d::layout::msaa_layout11(texture).map_err(d3d_error)?;
        if data.len() as u64 != layout.total_bytes {
            return Err(d3d_error(format!(
                "Direct3D 11 multisampled texture content has {} bytes, expected {}",
                data.len(),
                layout.total_bytes
            )));
        }
        let chosen_aspect = match aspect {
            Some(AspectChoice::Recombined) => {
                return Err(d3d_error(
                    "Direct3D 11 recombined plane export is not supported yet",
                ));
            }
            Some(AspectChoice::Aspect(value)) => Some(value),
            None => None,
        };
        let mut files = Vec::new();
        let mut bytes = 0u64;
        for slice in &layout.slices {
            if chosen_aspect.is_some_and(|value| value != slice.aspect) {
                continue;
            }
            let start = usize::try_from(slice.offset)
                .map_err(|_| d3d_error("Direct3D 11 multisample slice offset overflow"))?;
            let len = usize::try_from(slice.len)
                .map_err(|_| d3d_error("Direct3D 11 multisample slice size overflow"))?;
            let slice_data = data.get(start..start + len).ok_or_else(|| {
                d3d_error("Direct3D 11 multisampled texture content is truncated")
            })?;
            let path = directory.join(format!(
                "{}-mip0-layer{}-sample{}-plane{}-{}.raw",
                resource.raw(),
                slice.layer,
                slice.sample,
                slice.plane,
                slice.aspect.name()
            ));
            crate::content::write_file(&path, slice_data, force)?;
            bytes += slice_data.len() as u64;
            files.push(path);
        }
        return Ok(ExportedSet { files, bytes });
    }
    if let Some(layout) = d3d11::planar_layout(&entry.resource.kind).map_err(d3d_error)? {
        let chosen_aspect = match aspect {
            Some(AspectChoice::Recombined) => {
                return Err(d3d_error(
                    "Direct3D 11 recombined plane export requires a single output file",
                ));
            }
            Some(AspectChoice::Aspect(value)) => Some(value),
            None => None,
        };
        let mut files = Vec::new();
        let mut bytes = 0u64;
        for slice in &layout.slices {
            if chosen_aspect.is_some_and(|value| value != slice.aspect) {
                continue;
            }
            let start = usize::try_from(slice.offset)
                .map_err(|_| d3d_error("Direct3D 11 planar slice offset overflow"))?;
            let len = usize::try_from(slice.len)
                .map_err(|_| d3d_error("Direct3D 11 planar slice size overflow"))?;
            let slice_data = data
                .get(start..start + len)
                .ok_or_else(|| d3d_error("Direct3D 11 planar texture content is truncated"))?;
            let path = directory.join(format!(
                "{}-mip0-layer{}-plane{}-{}.raw",
                resource.raw(),
                slice.layer,
                slice.plane,
                slice.aspect.name()
            ));
            crate::content::write_file(&path, slice_data, force)?;
            bytes += slice_data.len() as u64;
            files.push(path);
        }
        return Ok(ExportedSet { files, bytes });
    }
    let slices = d3d11::resource_slices(&entry.resource.kind, data).map_err(d3d_error)?;
    let format = resource_format(&entry.resource.kind)?;
    let chosen_aspect = match aspect {
        Some(AspectChoice::Recombined) => {
            return Err(d3d_error(
                "Direct3D 11 recombined plane export requires a single output file",
            ));
        }
        Some(AspectChoice::Aspect(value)) => Some(value),
        None => None,
    };
    let aspect_value = chosen_aspect.unwrap_or_else(|| default_aspect(format));
    let layout = format.aspect_layout(aspect_value).ok_or_else(|| {
        d3d_error(format!(
            "Direct3D 11 format {format} has no {} aspect",
            aspect_value.name()
        ))
    })?;
    if layout.element_bytes != format.block().bytes {
        return Err(d3d_error(format!(
            "Direct3D 11 format {format} cannot export {} independently from its packed storage",
            aspect_value.name()
        )));
    }
    let mut files = Vec::new();
    let mut bytes = 0u64;
    for (slice, data) in &slices {
        let path = directory.join(format!(
            "{}-mip{}-layer{}.raw",
            resource.raw(),
            slice.mip,
            slice.layer
        ));
        let view = ImageView::new(
            format,
            aspect_value,
            [slice.width, slice.height, slice.depth],
            slice.row_bytes,
            data,
        )
        .map_err(|error| d3d_error(format!("Direct3D 11 texture view failed: {error}")))?;
        let tight = view.data().to_vec();
        crate::content::write_file(&path, &tight, force)?;
        bytes += tight.len() as u64;
        files.push(path);
    }
    Ok(ExportedSet { files, bytes })
}
