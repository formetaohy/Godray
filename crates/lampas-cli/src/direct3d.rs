use std::collections::BTreeMap;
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
            if let Some(directory) = dir {
                let resource_desc = &data.resource(resource)?.resource;
                if resource_desc.is_buffer()
                    && (*mip != 0
                        || *layer != 0
                        || *sample != 0
                        || slice.is_some()
                        || aspect.is_some())
                {
                    return Err(Error::Direct3D(FileError::Windows(format!(
                        "Direct3D 12 resource {id} is a buffer and has no subresources"
                    ))));
                }
                let aspect = aspect.map(|value| match value {
                    crate::AspectArg::Color => {
                        crate::content::AspectChoice::Aspect(lampas_image::ImageAspect::Color)
                    }
                    crate::AspectArg::Depth => {
                        crate::content::AspectChoice::Aspect(lampas_image::ImageAspect::Depth)
                    }
                    crate::AspectArg::Stencil => {
                        crate::content::AspectChoice::Aspect(lampas_image::ImageAspect::Stencil)
                    }
                    crate::AspectArg::Plane0 => {
                        crate::content::AspectChoice::Aspect(lampas_image::ImageAspect::Plane0)
                    }
                    crate::AspectArg::Plane1 => {
                        crate::content::AspectChoice::Aspect(lampas_image::ImageAspect::Plane1)
                    }
                    crate::AspectArg::Plane2 => {
                        crate::content::AspectChoice::Aspect(lampas_image::ImageAspect::Plane2)
                    }
                    crate::AspectArg::Planes => crate::content::AspectChoice::Recombined,
                });
                let exported = crate::direct3d_content::export_all(
                    &data, resource, stage, index, aspect, directory, *force,
                )?;
                Ok(Some(format!(
                    "wrote {} files={} size={}\n",
                    directory.display(),
                    exported.files.len(),
                    crate::format::bytes(exported.bytes)
                )))
            } else {
                let out = out.as_ref().ok_or(Error::MissingDestination)?;
                let aspect = aspect.map(|value| match value {
                    crate::AspectArg::Color => {
                        crate::content::AspectChoice::Aspect(lampas_image::ImageAspect::Color)
                    }
                    crate::AspectArg::Depth => {
                        crate::content::AspectChoice::Aspect(lampas_image::ImageAspect::Depth)
                    }
                    crate::AspectArg::Stencil => {
                        crate::content::AspectChoice::Aspect(lampas_image::ImageAspect::Stencil)
                    }
                    crate::AspectArg::Plane0 => {
                        crate::content::AspectChoice::Aspect(lampas_image::ImageAspect::Plane0)
                    }
                    crate::AspectArg::Plane1 => {
                        crate::content::AspectChoice::Aspect(lampas_image::ImageAspect::Plane1)
                    }
                    crate::AspectArg::Plane2 => {
                        crate::content::AspectChoice::Aspect(lampas_image::ImageAspect::Plane2)
                    }
                    crate::AspectArg::Planes => crate::content::AspectChoice::Recombined,
                });
                let selection = crate::content::Selection {
                    mip_level: *mip,
                    array_layer: *layer,
                    sample: *sample,
                    aspect,
                    depth_slice: *slice,
                };
                let exported = crate::direct3d_content::export(
                    &data, resource, stage, index, selection, out, *force,
                )?;
                let format = if exported.format == "image" {
                    kind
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
            if !is_direct3d(capture)? {
                return Ok(None);
            }
            let data = Capture::load(capture, Verification::Complete)?;
            let index = data.select_frame(*frame)?;
            let image = data
                .presented_image(index)
                .ok_or(Error::NoPresentedImage(capture.clone()))?;
            if !data.resource(image)?.resource.is_texture() {
                return Err(Error::Direct3D(FileError::Windows(format!(
                    "presented resource {} is not a texture",
                    image.raw()
                ))));
            }
            let selection = crate::content::Selection {
                mip_level: 0,
                array_layer: 0,
                sample: 0,
                aspect: None,
                depth_slice: None,
            };
            let exported = crate::direct3d_content::export(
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
            if !is_direct3d(capture)? {
                return Ok(None);
            }
            if out.is_some() || event.is_some() || image.is_some() {
                return Err(Error::Direct3D(FileError::Windows(
                    "Direct3D 12 replay supports only --frame, --skip-compare and --validate"
                        .to_owned(),
                )));
            }
            let content_overrides = crate::parse_content_files(content)?;
            let mut data = Capture::load(capture, Verification::Complete)?;
            let index = data.select_frame(*frame)?;
            let mut override_lines = Vec::new();
            for spec in shader {
                let (target, path) = crate::parse_target_file("--shader", spec)
                    .map_err(|message| Error::Direct3D(FileError::InvalidOverride(message)))?;
                let target: lampas_direct3d::file::ShaderTarget =
                    target.parse().map_err(|message: String| {
                        Error::Direct3D(FileError::InvalidOverride(message))
                    })?;
                let bytes = std::fs::read(&path)?;
                let length = bytes.len();
                data.override_shader(target, bytes)?;
                override_lines.push(format!("override shader {target} bytes={length}\n"));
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
            let comparison = lampas_direct3d::windows::replay(&data, index, compare, *validate)?;
            if compare && !comparison.identical {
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
                    return Err(Error::Direct3DValidation {
                        count: validation.errors,
                        messages: validation.messages.join("\n"),
                    });
                }
            }
            for warning in &comparison.warnings {
                text.push_str(&format!("warning {warning}\n"));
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
        Command::Calls { capture, frame } => {
            if !is_direct3d(capture)? {
                return Ok(None);
            }
            let data = Capture::load(capture, Verification::Complete)?;
            let index = data.select_frame(*frame)?;
            Ok(Some(calls_text(&data, index)))
        }
        Command::Submissions { capture, frame } => {
            if !is_direct3d(capture)? {
                return Ok(None);
            }
            let data = Capture::load(capture, Verification::Complete)?;
            let index = data.select_frame(*frame)?;
            Ok(Some(submissions_text(&data, index)))
        }
        Command::Timing { capture, frame } => {
            if !is_direct3d(capture)? {
                return Ok(None);
            }
            let data = Capture::load(capture, Verification::Complete)?;
            let index = data.select_frame(*frame)?;
            Ok(Some(timing_text(&data, index)))
        }
        Command::Pipelines { capture } => {
            if !is_direct3d(capture)? {
                return Ok(None);
            }
            let data = Capture::load(capture, Verification::Complete)?;
            Ok(Some(pipelines_text(&data)))
        }
        Command::Draw {
            capture,
            event,
            frame,
        } => {
            if !is_direct3d(capture)? {
                return Ok(None);
            }
            let data = Capture::load(capture, Verification::Complete)?;
            let index = data.select_frame(*frame)?;
            Ok(Some(crate::direct3d_report::draw_text(
                &data, index, *event,
            )?))
        }
        Command::Usage {
            capture,
            resource,
            frame,
        } => {
            if !is_direct3d(capture)? {
                return Ok(None);
            }
            let data = Capture::load(capture, Verification::Complete)?;
            let index = data.select_frame(*frame)?;
            Ok(Some(crate::direct3d_report::usage_text(
                &data,
                index,
                ObjectId::from_raw(*resource),
            )?))
        }
        Command::Profile {
            capture,
            validate,
            frame,
        } => {
            if !is_direct3d(capture)? {
                return Ok(None);
            }
            let data = Capture::load(capture, Verification::Complete)?;
            let index = data.select_frame(*frame)?;
            let profile = lampas_direct3d::windows::profile(&data, index, *validate)?;
            let text = crate::direct3d_report::profile_text(&profile);
            if let Some(validation) = &profile.validation
                && validation.errors > 0
            {
                return Err(Error::Direct3DValidation {
                    count: validation.errors,
                    messages: validation.messages.join("\n"),
                });
            }
            Ok(Some(text))
        }
        Command::Geometry { capture, .. } => unsupported_if_direct3d(capture, "geometry"),
        Command::ShaderTrace { capture, .. } => unsupported_if_direct3d(capture, "shader-trace"),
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
            if !is_direct3d(capture)? {
                return Ok(None);
            }
            let data = Capture::load(capture, Verification::Complete)?;
            let index = data.select_frame(*frame)?;
            Ok(Some(crate::direct3d_report::history_text(
                &data, index, *x, *y, *id, *aspect, *mip, *layer, *events, *validate,
            )?))
        }
        Command::Shaders {
            capture,
            dump,
            disassemble,
            force,
        } => {
            if !is_direct3d(capture)? {
                return Ok(None);
            }
            let data = Capture::load(capture, Verification::Complete)?;
            Ok(Some(crate::direct3d_report::shaders_text(
                &data,
                dump.as_deref(),
                disassemble.as_deref(),
                *force,
            )?))
        }
        Command::Minimize { capture, .. } => unsupported_if_direct3d(capture, "minimize"),
        Command::Diff { left, .. } => unsupported_if_direct3d(left, "diff"),
        Command::Capture { .. } | Command::Layer { .. } | Command::Session | Command::Update => {
            Ok(None)
        }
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
            | md::Command::DispatchMesh { .. }
            | md::Command::DispatchRays { .. }
            | md::Command::DispatchGraph { .. }
    )
}

pub(crate) fn descriptor_resource(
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
        md::Descriptor::SamplerFeedbackUnorderedAccessView { resource, .. } => *resource,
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

pub(crate) fn command_resources(
    capture: &Capture,
    frame: u32,
    command: &md::Command,
) -> Vec<ObjectId> {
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
        md::Command::EnhancedBarriers { barriers } => {
            for barrier in barriers {
                match barrier {
                    md::EnhancedBarrier::Texture { resource, .. }
                    | md::EnhancedBarrier::Buffer { resource, .. } => out.push(*resource),
                    md::EnhancedBarrier::Global { .. }
                    | md::EnhancedBarrier::DescriptorHeap { .. } => {}
                }
            }
        }
        md::Command::ResolveSubresourceRegion {
            destination,
            source,
            ..
        } => {
            out.push(*destination);
            out.push(*source);
        }
        md::Command::RSSetShadingRateImage {
            resource: Some(resource),
        } => {
            out.push(*resource);
        }
        md::Command::WriteBufferImmediate { values, .. } => {
            out.extend(values.iter().map(|value| value.resource));
        }
        md::Command::BuildRaytracingAccelerationStructure { build } => {
            out.push(build.destination.resource);
            if let Some(source) = build.source {
                out.push(source.resource);
            }
            if let Some(scratch) = build.scratch {
                out.push(scratch.resource);
            }
            for info in &build.postbuild {
                out.push(info.destination.resource);
            }
            match &build.inputs {
                md::AccelerationStructureInputs::TopLevel { instance_descs, .. } => {
                    if let Some(address) = instance_descs {
                        out.push(address.resource);
                    }
                }
                md::AccelerationStructureInputs::BottomLevel { geometries, .. } => {
                    for geometry in geometries {
                        match geometry {
                            md::AccelerationStructureGeometry::Triangles { triangles, .. } => {
                                for address in [triangles.transform, triangles.index_buffer]
                                    .into_iter()
                                    .flatten()
                                {
                                    out.push(address.resource);
                                }
                                if let Some(buffer) = triangles.vertex_buffer {
                                    out.push(buffer.address.resource);
                                }
                            }
                            md::AccelerationStructureGeometry::Aabbs { aabbs, .. } => {
                                if let Some(buffer) = aabbs.aabbs {
                                    out.push(buffer.address.resource);
                                }
                            }
                        }
                    }
                }
            }
        }
        md::Command::EmitRaytracingPostbuildInfo { emit } => {
            out.push(emit.destination.resource);
            out.extend(emit.sources.iter().map(|source| source.resource));
        }
        md::Command::CopyRaytracingAccelerationStructure { copy } => {
            out.push(copy.destination.resource);
            out.push(copy.source.resource);
        }
        md::Command::DispatchRays { desc } => {
            for address in [
                desc.ray_generation.map(|range| range.address),
                desc.miss.map(|range| range.address),
                desc.hit_group.map(|range| range.address),
                desc.callable.map(|range| range.address),
            ]
            .into_iter()
            .flatten()
            {
                out.push(address.resource);
            }
        }
        md::Command::SetProgram {
            program:
                md::SetProgram::WorkGraph {
                    backing_memory,
                    node_local_root_arguments_table,
                    ..
                },
        } => {
            if let Some(range) = backing_memory {
                out.push(range.address.resource);
            }
            if let Some(range) = node_local_root_arguments_table {
                out.push(range.address.resource);
            }
        }
        md::Command::DispatchGraph { input } => match input {
            md::DispatchGraphInput::NodeGpu(address)
            | md::DispatchGraphInput::MultiNodeGpu(address) => {
                out.push(address.resource);
            }
            md::DispatchGraphInput::NodeCpu(_) | md::DispatchGraphInput::MultiNodeCpu(_) => {}
            md::DispatchGraphInput::MlirProgram(bindings) => {
                for binding in bindings {
                    match &binding.value {
                        md::MlirProgramBindingValue::GpuVirtualAddress(range) => {
                            out.push(range.address.resource);
                        }
                        md::MlirProgramBindingValue::GpuDescriptor(reference) => {
                            pushed_descriptor_resources(capture, frame, *reference, &mut out);
                        }
                        md::MlirProgramBindingValue::Cpu(_) => {}
                    }
                }
            }
        },
        md::Command::ExecuteIndirectRtasOperations { operations, .. } => {
            for operation in operations {
                for (address, _) in operation.addresses() {
                    out.push(address.resource);
                }
            }
        }
        md::Command::BeginRenderPass {
            render_targets,
            depth_stencil,
            ..
        } => {
            for target in render_targets {
                pushed_descriptor_resources(capture, frame, target.view, &mut out);
                if let md::RenderPassEndingAccess::Resolve(resolve) = &target.ending {
                    out.push(resolve.source);
                    out.push(resolve.destination);
                }
            }
            if let Some(depth) = depth_stencil {
                pushed_descriptor_resources(capture, frame, depth.view, &mut out);
                for ending in [&depth.depth_ending, &depth.stencil_ending] {
                    if let md::RenderPassEndingAccess::Resolve(resolve) = ending {
                        out.push(resolve.source);
                        out.push(resolve.destination);
                    }
                }
            }
        }
        md::Command::AtomicCopyBuffer {
            destination,
            source,
            dependencies,
            ..
        } => {
            out.push(*destination);
            out.push(*source);
            out.extend(dependencies.iter().map(|dependency| dependency.resource));
        }
        md::Command::DiscardResource { resource, .. } => out.push(*resource),
        md::Command::InitializeMetaCommand { payload, .. }
        | md::Command::ExecuteMetaCommand { payload, .. } => {
            for reference in &payload.references {
                if let md::MetaCommandReference::BufferAddress { address, .. } = reference {
                    out.push(address.resource);
                }
            }
        }
        md::Command::CopyBufferRegions { regions } => {
            for region in regions {
                out.push(region.destination);
                out.push(region.source);
            }
        }
        md::Command::CopyTextureRegions { copies } => {
            for copy in copies {
                match &copy.desc {
                    md::TextureCopyDesc::TextureToTexture {
                        destination,
                        source,
                        ..
                    } => {
                        out.push(*destination);
                        out.push(*source);
                    }
                    md::TextureCopyDesc::BufferToTexture {
                        buffer, texture, ..
                    }
                    | md::TextureCopyDesc::TextureToBuffer {
                        buffer, texture, ..
                    } => {
                        out.push(*buffer);
                        out.push(*texture);
                    }
                }
            }
        }
        md::Command::CopyResources { pairs } => {
            for pair in pairs {
                out.push(pair.destination);
                out.push(pair.source);
            }
        }
        md::Command::CopyTilesAsync {
            resource, buffer, ..
        } => {
            out.push(*resource);
            out.push(*buffer);
        }
        md::Command::ResolveSubresourceRegionAsync {
            destination,
            source,
            ..
        } => {
            out.push(*destination);
            out.push(*source);
        }
        md::Command::ResolveQueryDataAsync { destination, .. } => out.push(*destination),
        md::Command::ClearTextureSubresources { clears } => {
            out.extend(clears.iter().map(|clear| clear.texture));
        }
        md::Command::FillBuffers { fills } => {
            out.extend(fills.iter().map(|fill| fill.buffer));
        }
        md::Command::FenceWaitBarrier { barriers, .. }
        | md::Command::FenceSignalBarrier { barriers, .. } => {
            for barrier in barriers {
                match barrier {
                    md::EnhancedBarrier::Texture { resource, .. }
                    | md::EnhancedBarrier::Buffer { resource, .. } => out.push(*resource),
                    md::EnhancedBarrier::Global { .. }
                    | md::EnhancedBarrier::DescriptorHeap { .. } => {}
                }
            }
        }
        md::Command::LinearAlgebraMatrixConversion { conversions } => {
            for conversion in conversions {
                out.push(conversion.source.resource);
                out.push(conversion.destination.resource);
            }
        }
        md::Command::CopyDescriptors { .. } => {}
        md::Command::ClearBoundDepthStencilView { .. }
        | md::Command::ClearBoundRenderTargetViews { .. } => {}
        _ => {}
    }
    out
}

fn format_f32(value: f32) -> String {
    crate::format::short(f64::from(value))
}

fn describe_barrier(barrier: &md::ResourceBarrier) -> String {
    match barrier {
        md::ResourceBarrier::Transition {
            resource,
            subresource,
            before,
            after,
            ..
        } => {
            if *subresource == 0 || *subresource == u32::MAX {
                format!("barrier {} {before:#x} -> {after:#x}", resource.raw())
            } else {
                format!(
                    "barrier {}#{} {before:#x} -> {after:#x}",
                    resource.raw(),
                    subresource
                )
            }
        }
        md::ResourceBarrier::Uav { resource } => match resource {
            Some(resource) => format!("barrier-uav {}", resource.raw()),
            None => "barrier-uav global".to_owned(),
        },
        md::ResourceBarrier::Aliasing { before, after } => format!(
            "barrier-aliasing {} -> {}",
            before.map_or_else(|| "global".to_owned(), |id| id.raw().to_string()),
            after.map_or_else(|| "global".to_owned(), |id| id.raw().to_string())
        ),
    }
}

fn describe_enhanced_barrier(barrier: &md::EnhancedBarrier) -> String {
    match barrier {
        md::EnhancedBarrier::Global {
            sync_before,
            sync_after,
            access_before,
            access_after,
        } => format!(
            "global sync {sync_before:#x}->{sync_after:#x} access {access_before:#x}->{access_after:#x}"
        ),
        md::EnhancedBarrier::Texture {
            resource,
            range,
            sync_before,
            sync_after,
            access_before,
            access_after,
            layout_before,
            layout_after,
            flags,
        } => format!(
            "texture {} mip {}x{} layer {}x{} plane {}x{} layout {layout_before:#x}->{layout_after:#x} sync {sync_before:#x}->{sync_after:#x} access {access_before:#x}->{access_after:#x} flags {flags:#x}",
            resource.raw(),
            range.index_or_first_mip,
            range.num_mip_levels,
            range.first_array_slice,
            range.num_array_slices,
            range.first_plane,
            range.num_planes
        ),
        md::EnhancedBarrier::Buffer {
            resource,
            offset,
            size,
            sync_before,
            sync_after,
            access_before,
            access_after,
        } => format!(
            "buffer {}@{offset}+{size} sync {sync_before:#x}->{sync_after:#x} access {access_before:#x}->{access_after:#x}",
            resource.raw()
        ),
        md::EnhancedBarrier::DescriptorHeap {
            descriptor,
            num_descriptors,
            sync_before,
            sync_after,
            access_before,
            access_after,
        } => format!(
            "descriptor-heap {}:{} count {num_descriptors} sync {sync_before:#x}->{sync_after:#x} access {access_before:#x}->{access_after:#x}",
            descriptor.heap.raw(),
            descriptor.index
        ),
    }
}

fn describe_copy_location(location: &md::TextureCopyLocation) -> String {
    match location {
        md::TextureCopyLocation::Resource {
            resource,
            subresource,
        } => format!("{}#{}", resource.raw(), subresource),
        md::TextureCopyLocation::PlacedFootprint {
            resource, offset, ..
        } => format!("{}@{}", resource.raw(), offset),
    }
}

pub(crate) fn command_description(command: &md::Command) -> String {
    match command {
        md::Command::CopyBufferRegion {
            destination,
            destination_offset,
            source,
            source_offset,
            size,
        } => format!(
            "copy {}@{} -> {}@{} bytes {size}",
            source.raw(),
            source_offset,
            destination.raw(),
            destination_offset
        ),
        md::Command::Barrier(barrier) => describe_barrier(barrier),
        md::Command::CopyTextureRegion {
            destination,
            source,
            ..
        } => format!(
            "copy-texture {} -> {}",
            describe_copy_location(source),
            describe_copy_location(destination)
        ),
        md::Command::CopyResource {
            destination,
            source,
        } => format!("copy-resource {} -> {}", source.raw(), destination.raw()),
        md::Command::SetPipelineState { pipeline } => format!(
            "pipeline {}",
            pipeline.map_or_else(|| "none".to_owned(), |id| id.raw().to_string())
        ),
        md::Command::SetDescriptorHeaps { heaps } => {
            let list: Vec<String> = heaps.iter().map(|heap| heap.raw().to_string()).collect();
            format!("heaps {}", list.join(","))
        }
        md::Command::SetGraphicsRootSignature { root_signature } => format!(
            "graphics-root-signature {}",
            root_signature.map_or_else(|| "none".to_owned(), |id| id.raw().to_string())
        ),
        md::Command::SetComputeRootSignature { root_signature } => format!(
            "compute-root-signature {}",
            root_signature.map_or_else(|| "none".to_owned(), |id| id.raw().to_string())
        ),
        md::Command::SetGraphicsRootDescriptorTable {
            root_parameter,
            base,
        }
        | md::Command::SetComputeRootDescriptorTable {
            root_parameter,
            base,
        } => {
            let kind = if matches!(command, md::Command::SetGraphicsRootDescriptorTable { .. }) {
                "graphics"
            } else {
                "compute"
            };
            format!(
                "{kind}-table root {root_parameter} {}:{}",
                base.heap.raw(),
                base.index
            )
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
            format!("{kind}-constant root {root_parameter} offset {offset} value {value:#x}")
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
            format!(
                "{kind}-constants root {root_parameter} offset {offset} count {}",
                values.len()
            )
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
            format!(
                "{stage}-{kind} root {root_parameter} {}@{}",
                resource.raw(),
                offset
            )
        }
        md::Command::IASetPrimitiveTopology { topology } => format!("topology {topology}"),
        md::Command::IASetVertexBuffers { start_slot, views } => {
            format!("vertex-buffers slot {start_slot} count {}", views.len())
        }
        md::Command::IASetIndexBuffer { view } => format!(
            "index-buffer {}@{} format {}",
            view.resource.raw(),
            view.offset,
            view.format
        ),
        md::Command::RSSetViewports { viewports } => format!("viewports {}", viewports.len()),
        md::Command::RSSetScissorRects { rects } => format!("scissor-rects {}", rects.len()),
        md::Command::OMSetBlendFactor { factor } => format!(
            "blend-factor {} {} {} {}",
            factor[0], factor[1], factor[2], factor[3]
        ),
        md::Command::OMSetStencilRef { value } => format!("stencil-ref {value}"),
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
            format!("render-targets {} depth {depth}", targets.join(","))
        }
        md::Command::ClearDepthStencilView {
            view,
            flags,
            depth,
            stencil,
            rects,
        } => format!(
            "clear-depth-stencil {}:{} flags {flags:#x} depth {depth} stencil {stencil} rects {}",
            view.heap.raw(),
            view.index,
            rects.len()
        ),
        md::Command::ClearRenderTargetView { view, color, rects } => format!(
            "clear-render-target {}:{} color {} {} {} {} rects {}",
            view.heap.raw(),
            view.index,
            color[0],
            color[1],
            color[2],
            color[3],
            rects.len()
        ),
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
            format!(
                "clear-uav-{kind} {}:{} {}:{} {} rects {}",
                gpu_view.heap.raw(),
                gpu_view.index,
                cpu_view.heap.raw(),
                cpu_view.index,
                resource.raw(),
                rects.len()
            )
        }
        md::Command::DrawInstanced {
            vertex_count_per_instance,
            instance_count,
            start_vertex_location,
            start_instance_location,
        } => format!(
            "draw vertices {vertex_count_per_instance} instances {instance_count} first {start_vertex_location} first-instance {start_instance_location}"
        ),
        md::Command::DrawIndexedInstanced {
            index_count_per_instance,
            instance_count,
            start_index_location,
            base_vertex_location,
            start_instance_location,
        } => format!(
            "draw-indexed indices {index_count_per_instance} instances {instance_count} first-index {start_index_location} base-vertex {base_vertex_location} first-instance {start_instance_location}"
        ),
        md::Command::Dispatch { x, y, z } => format!("dispatch {x} {y} {z}"),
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
            format!(
                "execute-indirect signature {} max {max_command_count} args {}@{} count {count}",
                command_signature.raw(),
                argument_buffer.raw(),
                argument_buffer_offset
            )
        }
        md::Command::SOSetTargets {
            start_slot,
            targets,
        } => format!("so-targets slot {start_slot} count {}", targets.len()),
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
            format!("{kind} heap {} type {query_type} index {index}", heap.raw())
        }
        md::Command::ResolveQueryData {
            heap,
            query_type,
            start_index,
            query_count,
            destination,
            destination_offset,
        } => format!(
            "resolve-query heap {} type {query_type} start {start_index} count {query_count} -> {}@{}",
            heap.raw(),
            destination.raw(),
            destination_offset
        ),
        md::Command::SetPredication {
            buffer,
            offset,
            operation,
        } => {
            let buffer = buffer.map_or_else(
                || "none".to_owned(),
                |buffer| format!("{}@{}", buffer.raw(), offset),
            );
            format!("predication {buffer} op {operation}")
        }
        md::Command::Marker(marker) => {
            let kind = match marker.kind {
                md::MarkerKind::Set => "marker",
                md::MarkerKind::Begin => "marker-begin",
                md::MarkerKind::End => "marker-end",
            };
            format!(
                "{kind} metadata {} bytes {}",
                marker.metadata,
                marker.data.len()
            )
        }
        md::Command::CopyTiles {
            resource,
            buffer,
            buffer_offset,
            ..
        } => format!(
            "copy-tiles {} -> {}@{}",
            resource.raw(),
            buffer.raw(),
            buffer_offset
        ),
        md::Command::ClearState { pipeline } => format!(
            "clear-state pipeline {}",
            pipeline.map_or_else(|| "none".to_owned(), |id| id.raw().to_string())
        ),
        md::Command::EnhancedBarriers { barriers } => {
            let items: Vec<String> = barriers.iter().map(describe_enhanced_barrier).collect();
            format!("barriers {} {}", items.len(), items.join(";"))
        }
        md::Command::OMSetDepthBounds {
            min_depth,
            max_depth,
        } => format!(
            "depth-bounds {} {}",
            format_f32(*min_depth),
            format_f32(*max_depth)
        ),
        md::Command::SetSamplePositions {
            samples_per_pixel,
            pixels,
            positions,
        } => format!(
            "sample-positions samples {samples_per_pixel} pixels {pixels} count {}",
            positions.len()
        ),
        md::Command::ResolveSubresourceRegion {
            destination,
            destination_subresource,
            destination_x,
            destination_y,
            source,
            source_subresource,
            format,
            resolve_mode,
            ..
        } => format!(
            "resolve-region {}:{}@{},{} -> {}:{} format 0x{format:x} mode {resolve_mode}",
            source.raw(),
            source_subresource,
            destination_x,
            destination_y,
            destination.raw(),
            destination_subresource
        ),
        md::Command::SetViewInstanceMask { mask } => format!("view-instance-mask {mask:#x}"),
        md::Command::RSSetShadingRate { base, combiners } => match combiners {
            Some(values) => format!(
                "shading-rate base {base} combiners {} {}",
                values[0], values[1]
            ),
            None => format!("shading-rate base {base} combiners none"),
        },
        md::Command::RSSetShadingRateImage { resource } => format!(
            "shading-rate-image {}",
            resource.map_or_else(|| "none".to_owned(), |id| id.raw().to_string())
        ),
        md::Command::DispatchMesh { x, y, z } => format!("dispatch-mesh {x} {y} {z}"),
        md::Command::WriteBufferImmediate { values, modes } => {
            let items: Vec<String> = values
                .iter()
                .map(|value| {
                    format!(
                        "{}@{}={:#x}",
                        value.resource.raw(),
                        value.offset,
                        value.value
                    )
                })
                .collect();
            format!(
                "write-buffer-immediate count {} modes {} values {}",
                values.len(),
                modes.len(),
                items.join(",")
            )
        }
        md::Command::OMSetFrontAndBackStencilRef { front, back } => {
            format!("stencil-ref-front-back {front} {back}")
        }
        md::Command::RSSetDepthBias {
            depth_bias,
            depth_bias_clamp,
            slope_scaled_depth_bias,
        } => format!(
            "depth-bias {} {} {}",
            format_f32(*depth_bias),
            format_f32(*depth_bias_clamp),
            format_f32(*slope_scaled_depth_bias)
        ),
        md::Command::IASetIndexBufferStripCutValue { value } => {
            format!("index-strip-cut {value}")
        }
        md::Command::SetStateObject { state_object } => format!(
            "set-state-object {}",
            state_object.map_or_else(|| "none".to_owned(), |id| id.raw().to_string())
        ),
        md::Command::BuildRaytracingAccelerationStructure { build } => match &build.inputs {
            md::AccelerationStructureInputs::TopLevel {
                num_descs,
                instance_descs,
                flags,
                ..
            } => format!(
                "build-as top descs {num_descs} flags {flags:#x} instances {} -> {}@{} postbuild {}",
                instance_descs.map_or_else(
                    || "none".to_owned(),
                    |address| format!("{}@{}", address.resource.raw(), address.offset)
                ),
                build.destination.resource.raw(),
                build.destination.offset,
                build.postbuild.len()
            ),
            md::AccelerationStructureInputs::BottomLevel {
                geometries, flags, ..
            } => format!(
                "build-as bottom geometries {} flags {flags:#x} -> {}@{} postbuild {}",
                geometries.len(),
                build.destination.resource.raw(),
                build.destination.offset,
                build.postbuild.len()
            ),
        },
        md::Command::EmitRaytracingPostbuildInfo { emit } => format!(
            "emit-postbuild type {} -> {}@{} sources {}",
            emit.info_type,
            emit.destination.resource.raw(),
            emit.destination.offset,
            emit.sources.len()
        ),
        md::Command::CopyRaytracingAccelerationStructure { copy } => format!(
            "copy-as {}@{} -> {}@{} mode {}",
            copy.source.resource.raw(),
            copy.source.offset,
            copy.destination.resource.raw(),
            copy.destination.offset,
            copy.mode
        ),
        md::Command::DispatchRays { desc } => format!(
            "dispatch-rays {}x{}x{} raygen {} miss {} hit-group {} callable {}",
            desc.width,
            desc.height,
            desc.depth,
            desc.ray_generation.is_some(),
            desc.miss.is_some(),
            desc.hit_group.is_some(),
            desc.callable.is_some()
        ),
        md::Command::SetProgram { program } => match program {
            md::SetProgram::GenericPipeline { .. } => "set-program generic".to_owned(),
            md::SetProgram::RaytracingPipeline { .. } => "set-program raytracing".to_owned(),
            md::SetProgram::WorkGraph {
                flags,
                backing_memory,
                node_local_root_arguments_table,
                ..
            } => format!(
                "set-program work-graph flags {flags:#x} backing {} node-table {}",
                backing_memory.is_some(),
                node_local_root_arguments_table.is_some()
            ),
            md::SetProgram::MlirProgram { flags, .. } => {
                format!("set-program mlir flags {flags:#x}")
            }
        },
        md::Command::DispatchGraph { input } => match input {
            md::DispatchGraphInput::NodeCpu(node) => format!(
                "dispatch-graph node-cpu entrypoint {} records {}",
                node.entrypoint_index, node.num_records
            ),
            md::DispatchGraphInput::NodeGpu(address) => format!(
                "dispatch-graph node-gpu {}@{}",
                address.resource.raw(),
                address.offset
            ),
            md::DispatchGraphInput::MultiNodeCpu(nodes) => {
                format!("dispatch-graph multi-node-cpu nodes {}", nodes.len())
            }
            md::DispatchGraphInput::MultiNodeGpu(address) => format!(
                "dispatch-graph multi-node-gpu {}@{}",
                address.resource.raw(),
                address.offset
            ),
            md::DispatchGraphInput::MlirProgram(bindings) => {
                format!("dispatch-graph mlir bindings {}", bindings.len())
            }
        },
        md::Command::BeginRenderPass {
            render_targets,
            depth_stencil,
            flags,
        } => format!(
            "begin-render-pass targets {} depth {} flags {flags:#x}",
            render_targets.len(),
            depth_stencil.as_ref().map_or_else(
                || "none".to_owned(),
                |depth| format!("{}:{}", depth.view.heap.raw(), depth.view.index)
            )
        ),
        md::Command::EndRenderPass => "end-render-pass".to_owned(),
        md::Command::AtomicCopyBuffer {
            destination,
            destination_offset,
            source,
            source_offset,
            dependencies,
            wide,
        } => format!(
            "atomic-copy{} {}@{} -> {}@{} deps {}",
            if *wide { "-u64" } else { "" },
            source.raw(),
            source_offset,
            destination.raw(),
            destination_offset,
            dependencies.len()
        ),
        md::Command::DiscardResource { resource, region } => match region {
            Some(region) => format!(
                "discard {} subresources {}..{} rects {}",
                resource.raw(),
                region.first_subresource,
                region
                    .first_subresource
                    .saturating_add(region.num_subresources),
                region.rects.len()
            ),
            None => format!("discard {}", resource.raw()),
        },
        md::Command::InitializeMetaCommand {
            meta_command,
            payload,
        } => format!(
            "initialize-meta-command {} bytes {} refs {}",
            meta_command.raw(),
            payload.data.len(),
            payload.references.len()
        ),
        md::Command::ExecuteMetaCommand {
            meta_command,
            payload,
        } => format!(
            "execute-meta-command {} bytes {} refs {}",
            meta_command.raw(),
            payload.data.len(),
            payload.references.len()
        ),
        md::Command::CopyBufferRegions { regions } => {
            format!("copy-buffer-regions count {}", regions.len())
        }
        md::Command::CopyTextureRegions { copies } => {
            format!("copy-texture-regions count {}", copies.len())
        }
        md::Command::CopyResources { pairs } => format!("copy-resources count {}", pairs.len()),
        md::Command::CopyTilesAsync {
            resource, buffer, ..
        } => format!("copy-tiles-async {} -> {}", resource.raw(), buffer.raw()),
        md::Command::ResolveSubresourceRegionAsync {
            destination,
            destination_subresource,
            source,
            source_subresource,
            format,
            resolve_mode,
            ..
        } => format!(
            "resolve-region-async {}:{} -> {}:{} format 0x{format:x} mode {resolve_mode}",
            source.raw(),
            source_subresource,
            destination.raw(),
            destination_subresource
        ),
        md::Command::ResolveQueryDataAsync {
            heap,
            query_type,
            start_index,
            query_count,
            destination,
            destination_offset,
        } => format!(
            "resolve-query-async heap {} type {query_type} start {start_index} count {query_count} -> {}@{}",
            heap.raw(),
            destination.raw(),
            destination_offset
        ),
        md::Command::ClearBoundDepthStencilView {
            flags,
            depth,
            stencil,
            regions,
        } => format!(
            "clear-bound-depth-stencil flags {flags:#x} depth {depth} stencil {stencil} regions {}",
            regions.len()
        ),
        md::Command::ClearBoundRenderTargetViews { targets } => {
            format!("clear-bound-render-targets count {}", targets.len())
        }
        md::Command::ClearTextureSubresources { clears } => {
            format!("clear-texture-subresources count {}", clears.len())
        }
        md::Command::FillBuffers { fills } => format!("fill-buffers count {}", fills.len()),
        md::Command::FenceWaitBarrier { barriers, fences } => format!(
            "fence-wait-barrier barriers {} fences {}",
            barriers.len(),
            fences.len()
        ),
        md::Command::FenceSignalBarrier {
            barriers,
            fence,
            value,
        } => format!(
            "fence-signal-barrier barriers {} fence {} value {value}",
            barriers.len(),
            fence.raw()
        ),
        md::Command::LinearAlgebraMatrixConversion { conversions } => format!(
            "convert-linalg count {} first {} -> {}",
            conversions.len(),
            conversions.first().map_or_else(
                || "none".to_owned(),
                |item| format!("{}@{}", item.source.resource.raw(), item.source.offset)
            ),
            conversions.first().map_or_else(
                || "none".to_owned(),
                |item| format!(
                    "{}@{}",
                    item.destination.resource.raw(),
                    item.destination.offset
                )
            )
        ),
        md::Command::CopyDescriptors { heap_type, ranges } => format!(
            "copy-descriptors type {heap_type} ranges {} descriptors {}",
            ranges.len(),
            ranges
                .iter()
                .map(|range| range.num_descriptors)
                .sum::<u32>()
        ),
        md::Command::ExecuteIndirectRtasOperations { operations, flags } => format!(
            "execute-indirect-rtas count {} flags {flags:#x} first {}",
            operations.len(),
            operations.first().map_or_else(
                || "none".to_owned(),
                |operation| format!("{:#x}", operation.inputs.operation_type())
            )
        ),
    }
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
    let mut count = 0usize;
    let mut sequence = 0u32;
    if let Some(entry) = capture.frames.get(&frame) {
        for submission in &entry.submissions {
            sequence += 1;
            match submission {
                md::Submission::Execute { queue, commands } => {
                    for command in commands {
                        let _ = writeln!(
                            out,
                            "{sequence} q{} 0 {}",
                            queue.raw(),
                            command_description(command)
                        );
                        count += 1;
                    }
                }
                md::Submission::Signal {
                    queue,
                    fence,
                    value,
                } => {
                    let _ = writeln!(
                        out,
                        "{sequence} q{} 0 signal fence {} value {value}",
                        queue.raw(),
                        fence.raw()
                    );
                    count += 1;
                }
                md::Submission::Wait {
                    queue,
                    fence,
                    value,
                } => {
                    let _ = writeln!(
                        out,
                        "{sequence} q{} 0 wait fence {} value {value}",
                        queue.raw(),
                        fence.raw()
                    );
                    count += 1;
                }
                md::Submission::Marker { queue, marker } => {
                    let kind = match marker.kind {
                        md::MarkerKind::Set => "marker",
                        md::MarkerKind::Begin => "marker-begin",
                        md::MarkerKind::End => "marker-end",
                    };
                    let _ = writeln!(
                        out,
                        "{sequence} q{} 0 {kind} metadata {} bytes {}",
                        queue.raw(),
                        marker.metadata,
                        marker.data.len()
                    );
                    count += 1;
                }
                md::Submission::UpdateTileMappings { queue, update } => {
                    let _ = writeln!(
                        out,
                        "{sequence} q{} 0 update-tile-mappings resource {} regions {} ranges {}",
                        queue.raw(),
                        update.resource.raw(),
                        update.regions.len(),
                        update.ranges.len()
                    );
                    count += 1;
                }
                md::Submission::CopyTileMappings { queue, copy } => {
                    let _ = writeln!(
                        out,
                        "{sequence} q{} 0 copy-tile-mappings {} -> {} tiles {}",
                        queue.raw(),
                        copy.source.raw(),
                        copy.destination.raw(),
                        copy.region_size.num_tiles
                    );
                    count += 1;
                }
                md::Submission::HostWrite {
                    resource,
                    offset,
                    data,
                } => {
                    let _ = writeln!(
                        out,
                        "{sequence} host 0 host-write {}@{offset} bytes {}",
                        resource.raw(),
                        data.len()
                    );
                    count += 1;
                }
            }
        }
    }
    if count == 0 {
        out.push_str("calls 0\n");
    }
    out
}

fn submissions_text(capture: &Capture, frame: u32) -> String {
    use std::fmt::Write as _;
    let mut out = String::from("seq kind queue detail\n");
    let mut rows = 0usize;
    if let Some(entry) = capture.frames.get(&frame) {
        for (index, submission) in entry.submissions.iter().enumerate() {
            let sequence = index + 1;
            match submission {
                md::Submission::Execute { queue, commands } => {
                    let _ = writeln!(
                        out,
                        "{sequence} execute {} commands {}",
                        queue.raw(),
                        commands.len()
                    );
                }
                md::Submission::Signal {
                    queue,
                    fence,
                    value,
                } => {
                    let _ = writeln!(
                        out,
                        "{sequence} signal {} fence {} value {value}",
                        queue.raw(),
                        fence.raw()
                    );
                }
                md::Submission::Wait {
                    queue,
                    fence,
                    value,
                } => {
                    let _ = writeln!(
                        out,
                        "{sequence} wait {} fence {} value {value}",
                        queue.raw(),
                        fence.raw()
                    );
                }
                md::Submission::Marker { queue, marker } => {
                    let kind = match marker.kind {
                        md::MarkerKind::Set => "marker",
                        md::MarkerKind::Begin => "marker-begin",
                        md::MarkerKind::End => "marker-end",
                    };
                    let _ = writeln!(
                        out,
                        "{sequence} {kind} {} metadata {} bytes {}",
                        queue.raw(),
                        marker.metadata,
                        marker.data.len()
                    );
                }
                md::Submission::UpdateTileMappings { queue, update } => {
                    let _ = writeln!(
                        out,
                        "{sequence} update-tile-mappings {} resource {} regions {} ranges {}",
                        queue.raw(),
                        update.resource.raw(),
                        update.regions.len(),
                        update.ranges.len()
                    );
                }
                md::Submission::CopyTileMappings { queue, copy } => {
                    let _ = writeln!(
                        out,
                        "{sequence} copy-tile-mappings {} {} -> {} tiles {}",
                        queue.raw(),
                        copy.source.raw(),
                        copy.destination.raw(),
                        copy.region_size.num_tiles
                    );
                }
                md::Submission::HostWrite {
                    resource,
                    offset,
                    data,
                } => {
                    let _ = writeln!(
                        out,
                        "{sequence} host-write host {}@{offset} bytes {}",
                        resource.raw(),
                        data.len()
                    );
                }
            }
            rows += 1;
        }
        if let Some(present) = entry.present {
            let _ = writeln!(
                out,
                "{} present - swapchain {} image {} image-index {} sync {} flags {:#x}",
                entry.submissions.len() + 1,
                present.swapchain.raw(),
                present.image.raw(),
                present.image_index,
                present.sync_interval,
                present.flags
            );
            rows += 1;
        }
    }
    if rows == 0 {
        out.push_str("submissions 0\n");
    }
    out
}

fn pipelines_text(capture: &Capture) -> String {
    use std::fmt::Write as _;
    let mut out = String::from("id kind stages detail\n");
    let mut rows = 0usize;
    for (id, pipeline) in &capture.pipelines {
        match pipeline {
            md::PipelineDesc::Graphics(graphics) => {
                let root = graphics
                    .root_signature
                    .map_or_else(|| "none".to_owned(), |root| root.raw().to_string());
                let mut channels = 0usize;
                for target in &graphics.blend_state.render_targets {
                    if target.blend_enable {
                        channels += 1;
                    }
                }
                let _ = writeln!(
                    out,
                    "{} graphics vs={} ps={} ds={} hs={} gs={} root={root} topology={} fill={} cull={} depth={}/{}/{} blendTargets={channels} samples={}x{} rtvs={} dsv=0x{:x} inputs={} so={}/{} flags={:#x} nodeMask={}",
                    id.raw(),
                    graphics.vs.len(),
                    graphics.ps.len(),
                    graphics.ds.len(),
                    graphics.hs.len(),
                    graphics.gs.len(),
                    graphics.primitive_topology_type,
                    graphics.rasterizer_state.fill_mode,
                    graphics.rasterizer_state.cull_mode,
                    u8::from(graphics.depth_stencil_state.depth_enable),
                    graphics.depth_stencil_state.depth_write_mask,
                    graphics.depth_stencil_state.depth_func,
                    graphics.sample_count,
                    graphics.sample_quality,
                    graphics.num_render_targets,
                    graphics.dsv_format,
                    graphics.input_layout.len(),
                    graphics.stream_output.entries.len(),
                    graphics.stream_output.buffer_strides.len(),
                    graphics.flags,
                    graphics.node_mask
                );
            }
            md::PipelineDesc::Compute(compute) => {
                let root = compute
                    .root_signature
                    .map_or_else(|| "none".to_owned(), |root| root.raw().to_string());
                let _ = writeln!(
                    out,
                    "{} compute cs={} root={root} flags={:#x} nodeMask={}",
                    id.raw(),
                    compute.cs.len(),
                    compute.flags,
                    compute.node_mask
                );
            }
            md::PipelineDesc::Stream(stream) => {
                let mut stages = Vec::new();
                let mut root = "none".to_owned();
                let mut flags = 0u32;
                let mut node_mask = 0u32;
                for subobject in &stream.subobjects {
                    match subobject {
                        md::PipelineSubobject::RootSignature { root_signature } => {
                            root = root_signature
                                .map_or_else(|| "none".to_owned(), |root| root.raw().to_string());
                        }
                        md::PipelineSubobject::VertexShader(bytes) => {
                            stages.push(format!("vs={}", bytes.len()));
                        }
                        md::PipelineSubobject::PixelShader(bytes) => {
                            stages.push(format!("ps={}", bytes.len()));
                        }
                        md::PipelineSubobject::DomainShader(bytes) => {
                            stages.push(format!("ds={}", bytes.len()));
                        }
                        md::PipelineSubobject::HullShader(bytes) => {
                            stages.push(format!("hs={}", bytes.len()));
                        }
                        md::PipelineSubobject::GeometryShader(bytes) => {
                            stages.push(format!("gs={}", bytes.len()));
                        }
                        md::PipelineSubobject::ComputeShader(bytes) => {
                            stages.push(format!("cs={}", bytes.len()));
                        }
                        md::PipelineSubobject::AmplificationShader(bytes) => {
                            stages.push(format!("as={}", bytes.len()));
                        }
                        md::PipelineSubobject::MeshShader(bytes) => {
                            stages.push(format!("ms={}", bytes.len()));
                        }
                        md::PipelineSubobject::Flags(value) => flags = *value,
                        md::PipelineSubobject::NodeMask(value) => node_mask = *value,
                        _ => {}
                    }
                }
                let _ = writeln!(
                    out,
                    "{} stream {} root={root} flags={flags:#x} nodeMask={node_mask}",
                    id.raw(),
                    stages.join(" ")
                );
            }
        }
        rows += 1;
    }
    if rows == 0 {
        out.push_str("pipelines 0\n");
    }
    out
}

fn timing_text(capture: &Capture, frame: u32) -> String {
    use std::fmt::Write as _;
    let Some(entry) = capture.frames.get(&frame) else {
        return "timing 0\n".to_owned();
    };
    let mut query_queues: BTreeMap<ObjectId, ObjectId> = BTreeMap::new();
    let mut events = Vec::new();
    let mut event = 0usize;
    for submission in &entry.submissions {
        let md::Submission::Execute { queue, commands } = submission else {
            continue;
        };
        for command in commands {
            event += 1;
            match command {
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
                    query_queues.insert(*heap, *queue);
                    if *query_type == 2 {
                        events.push((event, *heap, *query_type, *index));
                    }
                }
                _ => {}
            }
        }
    }
    if entry.query_results.is_empty() {
        return "timing 0\n".to_owned();
    }
    let fallback_frequency = capture
        .queues
        .values()
        .map(|queue| queue.timestamp_frequency)
        .find(|frequency| *frequency != 0)
        .unwrap_or(1);
    let mut out = String::new();
    let mut timestamps = Vec::new();
    for (event, heap, _, index) in &events {
        let Some(result) = entry.query_results.get(heap) else {
            continue;
        };
        let counters = result.counters.max(1) as usize;
        let Some(ticks) = result.values.get(*index as usize * counters).copied() else {
            continue;
        };
        let frequency = query_queues
            .get(heap)
            .and_then(|queue| capture.queues.get(queue))
            .map(|queue| queue.timestamp_frequency)
            .filter(|frequency| *frequency != 0)
            .unwrap_or(fallback_frequency);
        let ns = if frequency == 0 {
            0.0
        } else {
            ticks as f64 * 1_000_000_000.0 / frequency as f64
        };
        timestamps.push((*event, *heap, *index, ticks, frequency, ns));
    }
    let frequency = timestamps
        .first()
        .map_or(fallback_frequency, |entry| entry.4);
    let _ = writeln!(out, "timestamp-frequency {frequency}");
    if !timestamps.is_empty() {
        let _ = writeln!(out, "event heap query ticks ns");
        for (event, heap, index, ticks, _, ns) in &timestamps {
            let _ = writeln!(
                out,
                "{event} {} {index} {ticks} {}",
                heap.raw(),
                crate::format::decimal(*ns, 3)
            );
        }
    }
    let _ = writeln!(out, "timestamps {}", timestamps.len());
    let _ = writeln!(out, "queries {}", entry.query_results.len());
    for (heap, result) in &entry.query_results {
        let _ = writeln!(
            out,
            "query {} type {} counters {} values {}",
            heap.raw(),
            result.query_type,
            result.counters,
            result
                .values
                .iter()
                .map(u64::to_string)
                .collect::<Vec<_>>()
                .join(",")
        );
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

fn guid_text(bytes: [u8; 16]) -> String {
    format!(
        "{:08x}-{:04x}-{:04x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]),
        u16::from_le_bytes([bytes[4], bytes[5]]),
        u16::from_le_bytes([bytes[6], bytes[7]]),
        bytes[8],
        bytes[9],
        bytes[10],
        bytes[11],
        bytes[12],
        bytes[13],
        bytes[14],
        bytes[15]
    )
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
                if let Some(guid) = texture.guid_layout() {
                    let _ = writeln!(
                        out,
                        "resource {} layout guid {}",
                        resource.id.raw(),
                        guid_text(guid)
                    );
                }
            }
        }
        count += 1;
    }
    out.push_str(&format!("resources {count}\n"));
    out
}
