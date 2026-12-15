use std::path::Path;

use lampas_core::{GraphicsApi, ObjectId};
use lampas_direct3d::file::{self, Capture, Error as FileError};
use lampas_format::Verification;
use lampas_model::ContentStage;
use lampas_model::direct3d as md;

use crate::{Command, ContentStageArg, Error};

fn is_direct3d(path: &Path) -> Result<bool, Error> {
    let file = lampas_format::RawFile::open(path)?;
    Ok(file.api == GraphicsApi::Direct3D12)
}

pub(crate) fn dispatch(command: &Command) -> Result<Option<String>, Error> {
    match command {
        Command::Summary { capture, frame } => {
            if !is_direct3d(capture)? {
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
            if !is_direct3d(capture)? {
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
            if !is_direct3d(capture)? {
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
            if !is_direct3d(capture)? {
                return Ok(None);
            }
            if *mip != 0 || *layer != 0 || *sample != 0 || slice.is_some() || aspect.is_some() {
                return Err(Error::Direct3D(FileError::Windows(
                    "Direct3D 12 captures only hold whole resource contents".to_owned(),
                )));
            }
            let data = Capture::load(capture, Verification::Complete)?;
            let index = data.select_frame(*frame)?;
            let Some(id) = id else {
                return Err(Error::NoPresentedImage(capture.clone()));
            };
            let resource = ObjectId::from_raw(*id);
            let kind = data.resource(resource)?.resource.kind.kind_name();
            let stage = match stage {
                ContentStageArg::Start => ContentStage::Start,
                ContentStageArg::End => ContentStage::End,
            };
            let bytes =
                data.content(index, resource, stage)
                    .ok_or(Error::Direct3D(FileError::Windows(format!(
                        "resource {id} has no {stage} content"
                    ))))?;
            if let Some(directory) = dir {
                std::fs::create_dir_all(directory)?;
                let path = directory.join(format!("{id}-{kind}.raw"));
                crate::content::write_file(&path, bytes, *force)?;
                Ok(Some(format!(
                    "wrote {} files=1 size={}\n",
                    directory.display(),
                    crate::format::bytes(bytes.len() as u64)
                )))
            } else {
                let out = out.as_ref().ok_or(Error::MissingDestination)?;
                crate::content::write_file(out, bytes, *force)?;
                Ok(Some(format!(
                    "wrote {} {} {kind}\n",
                    out.display(),
                    crate::format::bytes(bytes.len() as u64)
                )))
            }
        }
        Command::Screenshot { capture, .. } => {
            if !is_direct3d(capture)? {
                return Ok(None);
            }
            Err(Error::NoPresentedImage(capture.clone()))
        }
        Command::Replay {
            capture,
            out,
            validate,
            skip_compare,
            event,
            image,
            frame,
            ..
        } => {
            if !is_direct3d(capture)? {
                return Ok(None);
            }
            if out.is_some() || event.is_some() || image.is_some() {
                return Err(Error::Direct3D(FileError::Windows(
                    "Direct3D 12 replay supports only --frame, --skip-compare and --validate"
                        .to_owned(),
                )));
            }
            let data = Capture::load(capture, Verification::Complete)?;
            let index = data.select_frame(*frame)?;
            let comparison =
                lampas_direct3d::windows::replay(&data, index, !*skip_compare, *validate)?;
            if !*skip_compare && !comparison.identical {
                return Err(Error::ReplayMismatch {
                    differing: comparison.differing,
                    total: comparison.bytes,
                });
            }
            let mut text = format!(
                "replay {}\napi Direct3D 12\nframe {}\nresources {}\nbytes {}\n",
                capture.display(),
                index,
                comparison.resources,
                comparison.bytes
            );
            if *skip_compare {
                text.push_str("compare skipped\n");
            } else if comparison.identical {
                text.push_str("compare identical\n");
            } else {
                text.push_str(&format!(
                    "compare differs bytes={} resources={}\n",
                    comparison.differing,
                    comparison.differing_resources.len()
                ));
            }
            if let Some(validation) = &comparison.validation {
                text.push_str(&format!("validation errors {}\n", validation.errors));
                for message in &validation.messages {
                    text.push_str(&format!("validation {message}\n"));
                }
                if validation.errors > 0 {
                    return Err(Error::Direct3DValidation {
                        count: validation.errors,
                        messages: validation.messages.join("\n"),
                    });
                }
            }
            Ok(Some(text))
        }
        Command::Validate { capture } => {
            if !is_direct3d(capture)? {
                return Ok(None);
            }
            let data = Capture::load(capture, Verification::Complete)?;
            Ok(Some(file::validate_text(&data)))
        }
        Command::Calls { capture, .. } => unsupported_if_direct3d(capture, "calls"),
        Command::Draw { capture, .. } => unsupported_if_direct3d(capture, "draw"),
        Command::Usage { capture, .. } => unsupported_if_direct3d(capture, "usage"),
        Command::Profile { capture, .. } => unsupported_if_direct3d(capture, "profile"),
        Command::Geometry { capture, .. } => unsupported_if_direct3d(capture, "geometry"),
        Command::History { capture, .. } => unsupported_if_direct3d(capture, "history"),
        Command::Shaders { capture, .. } => unsupported_if_direct3d(capture, "shaders"),
        Command::Pipelines { capture } => unsupported_if_direct3d(capture, "pipelines"),
        Command::Submissions { capture, .. } => unsupported_if_direct3d(capture, "submissions"),
        Command::Timing { capture, .. } => unsupported_if_direct3d(capture, "timing"),
        Command::Minimize { capture, .. } => unsupported_if_direct3d(capture, "minimize"),
        Command::Diff { left, .. } => unsupported_if_direct3d(left, "diff"),
        Command::Capture { .. } | Command::Layer { .. } | Command::Session => Ok(None),
    }
}

fn unsupported_if_direct3d(path: &Path, command: &'static str) -> Result<Option<String>, Error> {
    if is_direct3d(path)? {
        Err(Error::Direct3DUnsupported { command })
    } else {
        Ok(None)
    }
}

fn is_draw(command: &md::Command) -> bool {
    matches!(
        command,
        md::Command::DrawInstanced { .. }
            | md::Command::DrawIndexedInstanced { .. }
            | md::Command::Dispatch { .. }
    )
}

fn descriptor_resource(
    capture: &Capture,
    frame: u32,
    reference: md::DescriptorRef,
) -> Option<ObjectId> {
    capture
        .descriptors
        .get(&(frame, reference))
        .and_then(descriptor_resource_id)
}

fn descriptor_resource_id(descriptor: &md::Descriptor) -> Option<ObjectId> {
    match descriptor {
        md::Descriptor::ConstantBufferView { buffer, .. } => *buffer,
        md::Descriptor::ShaderResourceView { resource, .. }
        | md::Descriptor::UnorderedAccessView { resource, .. }
        | md::Descriptor::RenderTargetView { resource, .. }
        | md::Descriptor::DepthStencilView { resource, .. } => *resource,
        md::Descriptor::Sampler(_) => None,
    }
}

fn pushed_descriptor_resources(
    capture: &Capture,
    frame: u32,
    reference: md::DescriptorRef,
    out: &mut Vec<ObjectId>,
) {
    if let Some(resource) = descriptor_resource(capture, frame, reference) {
        out.push(resource);
    }
}

fn command_resources(capture: &Capture, frame: u32, command: &md::Command) -> Vec<ObjectId> {
    let mut out = Vec::new();
    match command {
        md::Command::CopyBufferRegion {
            destination,
            source,
            ..
        }
        | md::Command::CopyResource {
            destination,
            source,
        } => {
            out.push(*destination);
            out.push(*source);
        }
        md::Command::CopyTextureRegion {
            destination,
            source,
            ..
        } => {
            for location in [destination, source] {
                match location {
                    md::TextureCopyLocation::Resource { resource, .. }
                    | md::TextureCopyLocation::PlacedFootprint { resource, .. } => {
                        out.push(*resource);
                    }
                }
            }
        }
        md::Command::Barrier(barrier) => match barrier {
            md::ResourceBarrier::Transition { resource, .. } => out.push(*resource),
            md::ResourceBarrier::Uav { resource } => {
                if let Some(resource) = resource {
                    out.push(*resource);
                }
            }
            md::ResourceBarrier::Aliasing { before, after } => {
                out.extend(before);
                out.extend(after);
            }
        },
        md::Command::SetGraphicsRootBufferView { resource, .. }
        | md::Command::SetComputeRootBufferView { resource, .. } => out.push(*resource),
        md::Command::IASetVertexBuffers { views, .. } => {
            out.extend(views.iter().map(|view| view.resource));
        }
        md::Command::IASetIndexBuffer { view } => out.push(view.resource),
        md::Command::SetGraphicsRootDescriptorTable { base, .. }
        | md::Command::SetComputeRootDescriptorTable { base, .. } => {
            pushed_descriptor_resources(capture, frame, *base, &mut out);
        }
        md::Command::OMSetRenderTargets {
            render_targets,
            depth_stencil,
        } => {
            for target in render_targets {
                pushed_descriptor_resources(capture, frame, *target, &mut out);
            }
            if let Some(target) = depth_stencil {
                pushed_descriptor_resources(capture, frame, *target, &mut out);
            }
        }
        md::Command::ClearDepthStencilView { view, .. }
        | md::Command::ClearRenderTargetView { view, .. } => {
            pushed_descriptor_resources(capture, frame, *view, &mut out);
        }
        md::Command::ClearUnorderedAccessViewUint {
            gpu_view,
            cpu_view,
            resource,
            ..
        }
        | md::Command::ClearUnorderedAccessViewFloat {
            gpu_view,
            cpu_view,
            resource,
            ..
        } => {
            pushed_descriptor_resources(capture, frame, *gpu_view, &mut out);
            pushed_descriptor_resources(capture, frame, *cpu_view, &mut out);
            out.push(*resource);
        }
        md::Command::ResolveSubresource {
            destination,
            source,
            ..
        } => {
            out.push(*destination);
            out.push(*source);
        }
        md::Command::ExecuteIndirect {
            argument_buffer,
            count_buffer,
            ..
        } => {
            out.push(*argument_buffer);
            if let Some(buffer) = count_buffer {
                out.push(*buffer);
            }
        }
        md::Command::SOSetTargets { targets, .. } => {
            for target in targets {
                out.push(target.buffer);
                out.push(target.filled_size_buffer);
            }
        }
        md::Command::ResolveQueryData { destination, .. } => out.push(*destination),
        md::Command::SetPredication {
            buffer: Some(buffer),
            ..
        } => out.push(*buffer),
        md::Command::CopyTiles {
            resource, buffer, ..
        } => {
            out.push(*resource);
            out.push(*buffer);
        }
        _ => {}
    }
    out
}

fn events_text(capture: &Capture, frame: u32, draws: bool, limit: Option<usize>) -> String {
    use std::fmt::Write as _;
    let mut out = String::new();
    let commands: Vec<&md::Command> = capture
        .frames
        .get(&frame)
        .map(|entry| entry.commands().collect())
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
        match command {
            md::Command::CopyBufferRegion {
                destination,
                destination_offset,
                source,
                source_offset,
                size,
            } => {
                let _ = writeln!(
                    out,
                    "event {event} copy {}@{} -> {}@{} bytes {size}",
                    source.raw(),
                    source_offset,
                    destination.raw(),
                    destination_offset
                );
            }
            md::Command::Barrier(md::ResourceBarrier::Transition {
                resource,
                subresource,
                before,
                after,
                ..
            }) => {
                if *subresource == 0 || *subresource == u32::MAX {
                    let _ = writeln!(
                        out,
                        "event {event} barrier {} {before:#x} -> {after:#x}",
                        resource.raw()
                    );
                } else {
                    let _ = writeln!(
                        out,
                        "event {event} barrier {}#{} {before:#x} -> {after:#x}",
                        resource.raw(),
                        subresource
                    );
                }
            }
            md::Command::Barrier(md::ResourceBarrier::Uav { resource }) => match resource {
                Some(resource) => {
                    let _ = writeln!(out, "event {event} barrier-uav {}", resource.raw());
                }
                None => {
                    let _ = writeln!(out, "event {event} barrier-uav global");
                }
            },
            md::Command::Barrier(md::ResourceBarrier::Aliasing { before, after }) => {
                let _ = writeln!(
                    out,
                    "event {event} barrier-aliasing {} -> {}",
                    before.map_or_else(|| "global".to_owned(), |id| id.raw().to_string()),
                    after.map_or_else(|| "global".to_owned(), |id| id.raw().to_string())
                );
            }
            md::Command::CopyTextureRegion {
                destination,
                source,
                ..
            } => {
                let describe = |location: &md::TextureCopyLocation| match location {
                    md::TextureCopyLocation::Resource {
                        resource,
                        subresource,
                    } => format!("{}#{}", resource.raw(), subresource),
                    md::TextureCopyLocation::PlacedFootprint {
                        resource, offset, ..
                    } => format!("{}@{}", resource.raw(), offset),
                };
                let _ = writeln!(
                    out,
                    "event {event} copy-texture {} -> {}",
                    describe(source),
                    describe(destination)
                );
            }
            md::Command::CopyResource {
                destination,
                source,
            } => {
                let _ = writeln!(
                    out,
                    "event {event} copy-resource {} -> {}",
                    source.raw(),
                    destination.raw()
                );
            }
            md::Command::SetPipelineState { pipeline } => {
                let _ = writeln!(
                    out,
                    "event {event} pipeline {}",
                    pipeline.map_or_else(|| "none".to_owned(), |id| id.raw().to_string())
                );
            }
            md::Command::SetDescriptorHeaps { heaps } => {
                let list: Vec<String> = heaps.iter().map(|heap| heap.raw().to_string()).collect();
                let _ = writeln!(out, "event {event} heaps {}", list.join(","));
            }
            md::Command::SetGraphicsRootSignature { root_signature } => {
                let _ = writeln!(
                    out,
                    "event {event} graphics-root-signature {}",
                    root_signature.map_or_else(|| "none".to_owned(), |id| id.raw().to_string())
                );
            }
            md::Command::SetComputeRootSignature { root_signature } => {
                let _ = writeln!(
                    out,
                    "event {event} compute-root-signature {}",
                    root_signature.map_or_else(|| "none".to_owned(), |id| id.raw().to_string())
                );
            }
            md::Command::SetGraphicsRootDescriptorTable {
                root_parameter,
                base,
            }
            | md::Command::SetComputeRootDescriptorTable {
                root_parameter,
                base,
            } => {
                let kind = if matches!(command, md::Command::SetGraphicsRootDescriptorTable { .. })
                {
                    "graphics"
                } else {
                    "compute"
                };
                let _ = writeln!(
                    out,
                    "event {event} {kind}-table root {root_parameter} {}:{}",
                    base.heap.raw(),
                    base.index
                );
            }
            md::Command::SetGraphicsRoot32BitConstant {
                root_parameter,
                value,
                offset,
            }
            | md::Command::SetComputeRoot32BitConstant {
                root_parameter,
                value,
                offset,
            } => {
                let kind = if matches!(command, md::Command::SetGraphicsRoot32BitConstant { .. }) {
                    "graphics"
                } else {
                    "compute"
                };
                let _ = writeln!(
                    out,
                    "event {event} {kind}-constant root {root_parameter} offset {offset} value {value:#x}"
                );
            }
            md::Command::SetGraphicsRoot32BitConstants {
                root_parameter,
                values,
                offset,
            }
            | md::Command::SetComputeRoot32BitConstants {
                root_parameter,
                values,
                offset,
            } => {
                let kind = if matches!(command, md::Command::SetGraphicsRoot32BitConstants { .. }) {
                    "graphics"
                } else {
                    "compute"
                };
                let _ = writeln!(
                    out,
                    "event {event} {kind}-constants root {root_parameter} offset {offset} count {}",
                    values.len()
                );
            }
            md::Command::SetGraphicsRootBufferView {
                root_parameter,
                kind,
                resource,
                offset,
            }
            | md::Command::SetComputeRootBufferView {
                root_parameter,
                kind,
                resource,
                offset,
            } => {
                let stage = if matches!(command, md::Command::SetGraphicsRootBufferView { .. }) {
                    "graphics"
                } else {
                    "compute"
                };
                let kind = match kind {
                    md::RootBufferViewKind::ConstantBuffer => "cbv",
                    md::RootBufferViewKind::ShaderResource => "srv",
                    md::RootBufferViewKind::UnorderedAccess => "uav",
                };
                let _ = writeln!(
                    out,
                    "event {event} {stage}-{kind} root {root_parameter} {}@{}",
                    resource.raw(),
                    offset
                );
            }
            md::Command::IASetPrimitiveTopology { topology } => {
                let _ = writeln!(out, "event {event} topology {topology}");
            }
            md::Command::IASetVertexBuffers { start_slot, views } => {
                let _ = writeln!(
                    out,
                    "event {event} vertex-buffers slot {start_slot} count {}",
                    views.len()
                );
            }
            md::Command::IASetIndexBuffer { view } => {
                let _ = writeln!(
                    out,
                    "event {event} index-buffer {}@{} format {}",
                    view.resource.raw(),
                    view.offset,
                    view.format
                );
            }
            md::Command::RSSetViewports { viewports } => {
                let _ = writeln!(out, "event {event} viewports {}", viewports.len());
            }
            md::Command::RSSetScissorRects { rects } => {
                let _ = writeln!(out, "event {event} scissor-rects {}", rects.len());
            }
            md::Command::OMSetBlendFactor { factor } => {
                let _ = writeln!(
                    out,
                    "event {event} blend-factor {} {} {} {}",
                    factor[0], factor[1], factor[2], factor[3]
                );
            }
            md::Command::OMSetStencilRef { value } => {
                let _ = writeln!(out, "event {event} stencil-ref {value}");
            }
            md::Command::OMSetRenderTargets {
                render_targets,
                depth_stencil,
            } => {
                let targets: Vec<String> = render_targets
                    .iter()
                    .map(|target| format!("{}:{}", target.heap.raw(), target.index))
                    .collect();
                let depth = depth_stencil
                    .map(|target| format!("{}:{}", target.heap.raw(), target.index))
                    .unwrap_or_else(|| "none".to_owned());
                let _ = writeln!(
                    out,
                    "event {event} render-targets {} depth {depth}",
                    targets.join(",")
                );
            }
            md::Command::ClearDepthStencilView {
                view,
                flags,
                depth,
                stencil,
                rects,
            } => {
                let _ = writeln!(
                    out,
                    "event {event} clear-depth-stencil {}:{} flags {flags:#x} depth {depth} stencil {stencil} rects {}",
                    view.heap.raw(),
                    view.index,
                    rects.len()
                );
            }
            md::Command::ClearRenderTargetView { view, color, rects } => {
                let _ = writeln!(
                    out,
                    "event {event} clear-render-target {}:{} color {} {} {} {} rects {}",
                    view.heap.raw(),
                    view.index,
                    color[0],
                    color[1],
                    color[2],
                    color[3],
                    rects.len()
                );
            }
            md::Command::ClearUnorderedAccessViewUint {
                gpu_view,
                cpu_view,
                resource,
                rects,
                ..
            }
            | md::Command::ClearUnorderedAccessViewFloat {
                gpu_view,
                cpu_view,
                resource,
                rects,
                ..
            } => {
                let kind = if matches!(command, md::Command::ClearUnorderedAccessViewUint { .. }) {
                    "uint"
                } else {
                    "float"
                };
                let _ = writeln!(
                    out,
                    "event {event} clear-uav-{kind} {}:{} {}:{} {} rects {}",
                    gpu_view.heap.raw(),
                    gpu_view.index,
                    cpu_view.heap.raw(),
                    cpu_view.index,
                    resource.raw(),
                    rects.len()
                );
            }
            md::Command::DrawInstanced {
                vertex_count_per_instance,
                instance_count,
                start_vertex_location,
                start_instance_location,
            } => {
                let _ = writeln!(
                    out,
                    "event {event} draw vertices {vertex_count_per_instance} instances {instance_count} first {start_vertex_location} first-instance {start_instance_location}"
                );
            }
            md::Command::DrawIndexedInstanced {
                index_count_per_instance,
                instance_count,
                start_index_location,
                base_vertex_location,
                start_instance_location,
            } => {
                let _ = writeln!(
                    out,
                    "event {event} draw-indexed indices {index_count_per_instance} instances {instance_count} first-index {start_index_location} base-vertex {base_vertex_location} first-instance {start_instance_location}"
                );
            }
            md::Command::Dispatch { x, y, z } => {
                let _ = writeln!(out, "event {event} dispatch {x} {y} {z}");
            }
            md::Command::ResolveSubresource {
                destination,
                destination_subresource,
                source,
                source_subresource,
                format,
            } => {
                let _ = writeln!(
                    out,
                    "event {event} resolve-subresource {}:{} -> {}:{} format 0x{format:x}",
                    source.raw(),
                    source_subresource,
                    destination.raw(),
                    destination_subresource
                );
            }
            md::Command::ExecuteIndirect {
                command_signature,
                max_command_count,
                argument_buffer,
                argument_buffer_offset,
                count_buffer,
                count_buffer_offset,
            } => {
                let count = count_buffer.map_or_else(
                    || "cpu".to_owned(),
                    |buffer| format!("{}@{}", buffer.raw(), count_buffer_offset),
                );
                let _ = writeln!(
                    out,
                    "event {event} execute-indirect signature {} max {max_command_count} args {}@{} count {count}",
                    command_signature.raw(),
                    argument_buffer.raw(),
                    argument_buffer_offset
                );
            }
            md::Command::SOSetTargets {
                start_slot,
                targets,
            } => {
                let _ = writeln!(
                    out,
                    "event {event} so-targets slot {start_slot} count {}",
                    targets.len()
                );
            }
            md::Command::BeginQuery {
                heap,
                query_type,
                index,
            }
            | md::Command::EndQuery {
                heap,
                query_type,
                index,
            } => {
                let kind = if matches!(command, md::Command::BeginQuery { .. }) {
                    "begin-query"
                } else {
                    "end-query"
                };
                let _ = writeln!(
                    out,
                    "event {event} {kind} heap {} type {query_type} index {index}",
                    heap.raw()
                );
            }
            md::Command::ResolveQueryData {
                heap,
                query_type,
                start_index,
                query_count,
                destination,
                destination_offset,
            } => {
                let _ = writeln!(
                    out,
                    "event {event} resolve-query heap {} type {query_type} start {start_index} count {query_count} -> {}@{}",
                    heap.raw(),
                    destination.raw(),
                    destination_offset
                );
            }
            md::Command::SetPredication {
                buffer,
                offset,
                operation,
            } => {
                let buffer = buffer.map_or_else(
                    || "none".to_owned(),
                    |buffer| format!("{}@{}", buffer.raw(), offset),
                );
                let _ = writeln!(out, "event {event} predication {buffer} op {operation}");
            }
            md::Command::Marker(marker) => {
                let kind = match marker.kind {
                    md::MarkerKind::Set => "marker",
                    md::MarkerKind::Begin => "marker-begin",
                    md::MarkerKind::End => "marker-end",
                };
                let _ = writeln!(
                    out,
                    "event {event} {kind} metadata {} bytes {}",
                    marker.metadata,
                    marker.data.len()
                );
            }
            md::Command::CopyTiles {
                resource,
                buffer,
                buffer_offset,
                ..
            } => {
                let _ = writeln!(
                    out,
                    "event {event} copy-tiles {} -> {}@{}",
                    resource.raw(),
                    buffer.raw(),
                    buffer_offset
                );
            }
            md::Command::ClearState { pipeline } => {
                let _ = writeln!(
                    out,
                    "event {event} clear-state pipeline {}",
                    pipeline.map_or_else(|| "none".to_owned(), |id| id.raw().to_string())
                );
            }
        }
    }
    if limit.is_none() || written < limit.unwrap_or(usize::MAX) {
        out.push_str(&format!("events {written}\n"));
    }
    out
}

fn kind_matches(kind: Option<&str>, resource: &md::ResourceDesc) -> bool {
    let Some(kind) = kind else {
        return true;
    };
    match kind {
        "buffer" => resource.is_buffer(),
        "image" | "texture" => resource.is_texture(),
        other => resource.kind.kind_name() == other,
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
        .map(|entry| entry.commands().collect())
        .unwrap_or_default();
    let selected = used_by.and_then(|event| {
        (event as usize > 0)
            .then(|| commands.get(event as usize - 1).copied())
            .flatten()
    });
    let selected_resources: Vec<ObjectId> = selected
        .map(|command| command_resources(capture, frame, command))
        .unwrap_or_default();
    let mut out = String::new();
    let mut count = 0usize;
    for resource in capture.resources.values() {
        if !kind_matches(kind, &resource.resource) {
            continue;
        }
        if selected.is_some() && !selected_resources.contains(&resource.id) {
            continue;
        }
        match &resource.resource.kind {
            md::ResourceKind::Buffer { size } => {
                let _ = writeln!(
                    out,
                    "resource {} kind buffer size {} heap {} state {:#x}",
                    resource.id.raw(),
                    crate::format::bytes(*size),
                    resource.resource.heap.name(),
                    resource.resource.initial_state
                );
            }
            md::ResourceKind::Texture(texture) => {
                let _ = writeln!(
                    out,
                    "resource {} kind {} extent {}x{}x{} mips {} format 0x{:x} heap {} state {:#x}",
                    resource.id.raw(),
                    texture.dimension.name(),
                    texture.width,
                    texture.height,
                    texture.depth_or_array_size,
                    texture.mip_levels,
                    texture.format,
                    resource.resource.heap.name(),
                    resource.resource.initial_state
                );
            }
        }
        count += 1;
    }
    out.push_str(&format!("resources {count}\n"));
    out
}
