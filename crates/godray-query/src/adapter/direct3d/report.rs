use crate::adapter::io::d3d_error;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::rc::Rc;

use crate::{
    Access, AccessRange, AttachmentReport, BindingReport, BlendStateReport, BlendTargetReport,
    DepthStencilStateReport, DrawParameters, Event, EventKind, Frame as QueryFrame, IndexStream,
    PipelineInfo, PixelInfo, QueryValues, RasterizerStateReport, ResourceAccess, ResourceInfo,
    RootParameterReport, ScissorStateReport, StencilFaceReport, SubmissionInfo, TimestampSample,
    TimingInfo, VertexStream, ViewportStateReport,
};
use godray_core::ObjectId;
use godray_direct3d::file::{Capture, Error as FileError};
use godray_direct3d::windows::{INSTRUMENTATION_METRICS, InstrumentationReport};
use godray_image::PixelFormat;
use godray_model::ContentStage;
use godray_model::direct3d as md;
use godray_model::profile::{GpuProfile, ProfileCommand, ProfileKind, ProfileSample, ProfileSpan};

use super::scope::{
    BindingScope, RootArgumentValue, local_record_argument, local_record_offsets,
    root_argument_slot,
};
use super::state::{D3d12State, RootArgument};
use super::stateobject::{generic_program, program_identifier_state, program_name};
use crate::adapter::Error;
use crate::adapter::direct3d::descriptor_resource_id;
use crate::adapter::geometry_contents::{BufferWriteSpans, EventBuffers};
use crate::adapter::names;
use crate::geometry::{GeometryIssue, analysis_issues, empty_draw};
use godray_direct3d::windows::root_signature::{
    RootDescriptorKind, RootParameterBody, RootSignatureDesc,
};
use godray_shader::ShaderStage;
use godray_shader::dxbc::reflect::Reflection;

pub fn query_frame(capture: &Capture, frame: u32) -> QueryFrame {
    query_frame_with_access(capture, frame, &BTreeMap::new())
}

pub fn query_frame_with_access(
    capture: &Capture,
    frame: u32,
    traces: &BTreeMap<u32, godray_shader::access_trace::DynamicAccess>,
) -> QueryFrame {
    let mut cache = super::cache::Cache::new(capture);
    query_frame_cached(capture, frame, traces, &mut cache)
}

pub fn query_frame_cached(
    capture: &Capture,
    frame: u32,
    traces: &BTreeMap<u32, godray_shader::access_trace::DynamicAccess>,
    cache: &mut super::cache::Cache,
) -> QueryFrame {
    let mut result = QueryFrame {
        frame,
        events: Vec::new(),
        resources: std::collections::BTreeMap::new(),
        presented: capture
            .frames
            .get(&frame)
            .and_then(|entry| entry.present)
            .map(|p| p.image),
    };
    for resource in capture.resources.values() {
        let desc = &resource.resource;
        let pixel = match &desc.kind {
            md::ResourceKind::Buffer { .. } => None,
            md::ResourceKind::Texture(texture) => desc.pixel_format().map(|format| {
                let extent = match texture.dimension {
                    md::TextureDimension::Texture3D => [
                        texture.width as u32,
                        texture.height,
                        u32::from(texture.depth_or_array_size),
                    ],
                    md::TextureDimension::Texture1D | md::TextureDimension::Texture2D => {
                        [texture.width as u32, texture.height, 1]
                    }
                };
                let layers = match texture.dimension {
                    md::TextureDimension::Texture3D => 1,
                    md::TextureDimension::Texture1D | md::TextureDimension::Texture2D => {
                        u32::from(texture.depth_or_array_size.max(1))
                    }
                };
                PixelInfo {
                    format,
                    format_name: format.bare_name().to_owned(),
                    extent,
                    mip_levels: u32::from(texture.mip_levels.max(1)),
                    layers,
                    samples: texture.sample_count.max(1),
                }
            }),
        };
        let unreadable_format = match &desc.kind {
            md::ResourceKind::Buffer { .. } => None,
            md::ResourceKind::Texture(texture) if pixel.is_none() => {
                Some(format!("0x{:x}", texture.format))
            }
            md::ResourceKind::Texture(_) => None,
        };
        result.resources.insert(
            resource.id,
            ResourceInfo {
                id: resource.id,
                kind: desc.kind.kind_name().to_owned(),
                name: resource.name.clone(),
                pixel,
                unreadable_format,
            },
        );
    }
    let Some(entry) = capture.frames.get(&frame) else {
        return result;
    };
    let mut state = D3d12State::new(capture, frame);
    let owners: Vec<(u32, u64)> = entry.command_owners().collect();
    let mut depth = 0u32;
    let mut owner: Option<(u32, u64)> = None;
    for (index, command) in entry.commands().enumerate() {
        let event_id = index as u32 + 1;
        let current_owner = owners.get(index).copied();
        if current_owner != owner {
            owner = current_owner;
            depth = 0;
            state.reset_command_list();
        }
        let closes_scope = matches!(command, md::Command::EndRenderPass)
            || matches!(
                command,
                md::Command::Marker(marker) if marker.kind == md::MarkerKind::End
            );
        if closes_scope {
            depth = depth.saturating_sub(1);
        }
        let (raw_accesses, dynamic) = event_accesses(
            capture,
            frame,
            command,
            &state,
            traces.get(&event_id),
            cache,
        );
        let accesses = raw_accesses
            .into_iter()
            .map(|(resource, access)| ResourceAccess { resource, access })
            .collect();
        let pipeline = match command {
            md::Command::SetPipelineState { pipeline } => *pipeline,
            md::Command::SetStateObject { state_object } => *state_object,
            md::Command::ClearState { pipeline } => *pipeline,
            _ => state.pipeline.or(state.state_object),
        };
        let mut event = Event::new(
            event_id,
            event_kind(command),
            crate::adapter::direct3d::command_description(command),
        )
        .with_accesses(accesses)
        .with_pipeline(pipeline);
        event.depth = Some(depth);
        if let Some((queue, sequence)) = owners.get(index) {
            event.queue = Some(*queue);
            event.submission = Some(*sequence);
        }
        event.dynamic = dynamic;
        if let Some(draw) = direct_draw_parameters(command) {
            event.draw = Some(draw);
        }
        let opens_scope = matches!(command, md::Command::BeginRenderPass { .. })
            || matches!(
                command,
                md::Command::Marker(marker) if marker.kind == md::MarkerKind::Begin
            );
        if opens_scope {
            depth = depth.saturating_add(1);
        }
        result.events.push(event);
        state.apply(command);
    }
    let derived: Vec<u32> = super::view::passes_view(capture, frame)
        .passes
        .into_iter()
        .filter(|pass| pass.kind == "derived")
        .map(|pass| pass.event)
        .collect();
    for event in &mut result.events {
        event.derived_pass = derived.contains(&event.id);
    }
    result
}

fn event_accesses(
    capture: &Capture,
    frame: u32,
    command: &md::Command,
    state: &D3d12State,
    dynamic_access: Option<&godray_shader::access_trace::DynamicAccess>,
    cache: &mut super::cache::Cache,
) -> (Vec<(ObjectId, Access)>, Vec<crate::ResourceDynamicAccess>) {
    let mut accesses = command_accesses(capture, frame, command, state);
    let mut dynamic = Vec::new();
    if matches!(
        command,
        md::Command::DrawInstanced { .. }
            | md::Command::DrawIndexedInstanced { .. }
            | md::Command::DispatchMesh { .. }
            | md::Command::Dispatch { .. }
            | md::Command::DispatchRays { .. }
            | md::Command::DispatchGraph { .. }
            | md::Command::ExecuteIndirect { .. }
    ) || (state.state_object.is_some() && state.pipeline.is_none())
    {
        push_program_accesses(
            capture,
            frame,
            command,
            state,
            dynamic_access,
            cache,
            &mut accesses,
            &mut dynamic,
        );
    }
    (accesses, dynamic)
}

pub fn atomic_derived_resources(
    capture: &Capture,
    frame: u32,
) -> std::collections::BTreeSet<ObjectId> {
    let query = query_frame(capture, frame);
    let mut cache = super::cache::Cache::new(capture);
    let mut pipeline_atomics = std::collections::BTreeMap::new();
    let mut tainted = std::collections::BTreeSet::new();
    for event in &query.events {
        let mut atomic = event.pipeline.is_some_and(|pipeline| {
            *pipeline_atomics
                .entry(pipeline)
                .or_insert_with(|| pipeline_uses_atomics(capture, &mut cache, pipeline))
        });
        if !atomic {
            atomic = event.accesses.iter().any(|access| {
                matches!(access.access, Access::Read | Access::ReadWrite)
                    && tainted.contains(&access.resource)
            });
        }
        if !atomic {
            continue;
        }
        for access in &event.accesses {
            if access.access.is_write() {
                tainted.insert(access.resource);
            }
        }
    }
    tainted
}

pub fn atomic_written_resources(
    capture: &Capture,
    frame: u32,
    candidates: &std::collections::BTreeSet<ObjectId>,
) -> std::collections::BTreeSet<ObjectId> {
    let mut result = std::collections::BTreeSet::new();
    if candidates.is_empty() {
        return result;
    }
    let query = query_frame(capture, frame);
    let mut cache = super::cache::Cache::new(capture);
    let mut pipeline_atomics = std::collections::BTreeMap::new();
    for event in &query.events {
        let Some(pipeline) = event.pipeline else {
            continue;
        };
        if !event
            .accesses
            .iter()
            .any(|access| access.access.is_write() && candidates.contains(&access.resource))
        {
            continue;
        }
        let atomics = *pipeline_atomics
            .entry(pipeline)
            .or_insert_with(|| pipeline_uses_atomics(capture, &mut cache, pipeline));
        if !atomics {
            continue;
        }
        for access in &event.accesses {
            if access.access.is_write() {
                result.insert(access.resource);
            }
        }
    }
    result
}

fn pipeline_uses_atomics(
    capture: &Capture,
    cache: &mut super::cache::Cache,
    pipeline: ObjectId,
) -> bool {
    let Some(desc) = capture.pipelines.get(&pipeline) else {
        return false;
    };
    let shader = |cache: &mut super::cache::Cache, bytecode: &[u8]| {
        !bytecode.is_empty() && cache.access(bytecode).is_some_and(|access| access.atomics)
    };
    match desc {
        md::PipelineDesc::Compute(compute) => shader(cache, &compute.cs),
        md::PipelineDesc::Graphics(graphics) => [
            &graphics.vs[..],
            &graphics.ps[..],
            &graphics.ds[..],
            &graphics.hs[..],
            &graphics.gs[..],
        ]
        .into_iter()
        .any(|bytecode| shader(cache, bytecode)),
        md::PipelineDesc::Stream(stream) => {
            stream.subobjects.iter().any(|subobject| match subobject {
                md::PipelineSubobject::VertexShader(code)
                | md::PipelineSubobject::PixelShader(code)
                | md::PipelineSubobject::DomainShader(code)
                | md::PipelineSubobject::HullShader(code)
                | md::PipelineSubobject::GeometryShader(code)
                | md::PipelineSubobject::ComputeShader(code)
                | md::PipelineSubobject::AmplificationShader(code)
                | md::PipelineSubobject::MeshShader(code) => shader(cache, code),
                _ => false,
            })
        }
    }
}

fn direct_draw_parameters(command: &md::Command) -> Option<DrawParameters> {
    match command {
        md::Command::DrawInstanced {
            vertex_count_per_instance,
            instance_count,
            start_vertex_location,
            start_instance_location,
        } => Some(DrawParameters::direct(
            *vertex_count_per_instance,
            0,
            *instance_count,
            *start_vertex_location,
            0,
            0,
            *start_instance_location,
        )),
        md::Command::DrawIndexedInstanced {
            index_count_per_instance,
            instance_count,
            start_index_location,
            base_vertex_location,
            start_instance_location,
        } => Some(DrawParameters::direct(
            0,
            *index_count_per_instance,
            *instance_count,
            0,
            *start_index_location,
            *base_vertex_location,
            *start_instance_location,
        )),
        _ => None,
    }
}

pub(crate) fn event_kind(command: &md::Command) -> EventKind {
    match command {
        md::Command::DrawInstanced { .. } | md::Command::DrawIndexedInstanced { .. } => {
            EventKind::Draw
        }
        md::Command::Dispatch { .. } => EventKind::Dispatch,
        md::Command::DispatchMesh { .. } => EventKind::DispatchMesh,
        md::Command::DispatchRays { .. } => EventKind::DispatchRays,
        md::Command::DispatchGraph { .. } => EventKind::DispatchGraph,
        md::Command::ClearDepthStencilView { .. }
        | md::Command::ClearRenderTargetView { .. }
        | md::Command::ClearUnorderedAccessViewUint { .. }
        | md::Command::ClearUnorderedAccessViewFloat { .. }
        | md::Command::ClearBoundDepthStencilView { .. }
        | md::Command::ClearBoundRenderTargetViews { .. }
        | md::Command::ClearTextureSubresources { .. } => EventKind::Clear,
        md::Command::CopyBufferRegion { .. }
        | md::Command::CopyResource { .. }
        | md::Command::CopyBufferRegions { .. }
        | md::Command::CopyResources { .. }
        | md::Command::FillBuffers { .. } => EventKind::Copy,
        md::Command::CopyTextureRegion { .. } | md::Command::CopyTextureRegions { .. } => {
            EventKind::CopyTexture
        }
        md::Command::CopyTiles { .. } | md::Command::CopyTilesAsync { .. } => EventKind::CopyTiles,
        md::Command::ResolveSubresource { .. } => EventKind::Resolve,
        md::Command::ResolveSubresourceRegion { .. }
        | md::Command::ResolveSubresourceRegionAsync { .. } => EventKind::ResolveRegion,
        md::Command::ResolveQueryData { .. } | md::Command::ResolveQueryDataAsync { .. } => {
            EventKind::ResolveQuery
        }
        md::Command::WriteBufferImmediate { .. } => EventKind::WriteImmediate,
        md::Command::ExecuteIndirect { .. } => EventKind::ExecuteIndirect,
        md::Command::SOSetTargets { .. } => EventKind::StreamOutput,
        md::Command::BeginRenderPass { .. } | md::Command::EndRenderPass => EventKind::RenderPass,
        md::Command::AtomicCopyBuffer { .. } => EventKind::AtomicCopy,
        md::Command::DiscardResource { .. } => EventKind::Discard,
        md::Command::BuildRaytracingAccelerationStructure { .. } => {
            EventKind::BuildAccelerationStructure
        }
        md::Command::EmitRaytracingPostbuildInfo { .. } => EventKind::EmitPostbuild,
        md::Command::CopyRaytracingAccelerationStructure { .. } => {
            EventKind::CopyAccelerationStructure
        }
        md::Command::SetProgram { .. } | md::Command::SetStateObject { .. } => EventKind::State,
        md::Command::FenceWaitBarrier { .. }
        | md::Command::FenceSignalBarrier { .. }
        | md::Command::Barrier(_)
        | md::Command::EnhancedBarriers { .. } => EventKind::Barrier,
        md::Command::LinearAlgebraMatrixConversion { .. } => EventKind::Convert,
        md::Command::CopyDescriptors { .. } => EventKind::CopyDescriptors,
        md::Command::ExecuteIndirectRtasOperations { .. } => {
            EventKind::AccelerationStructureOperation
        }
        md::Command::VideoSetProtectedSession { .. } => EventKind::State,
        md::Command::Marker(_) => EventKind::Marker,
        _ => EventKind::Other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn direct3d12_barriers_are_classified_as_barrier_events() {
        let legacy = md::Command::Barrier(md::ResourceBarrier::Transition {
            resource: ObjectId::from_raw(1),
            subresource: u32::MAX,
            before: 0,
            after: 4,
            flags: 0,
        });
        let enhanced = md::Command::EnhancedBarriers {
            barriers: vec![md::EnhancedBarrier::Global {
                sync_before: 0,
                sync_after: 0,
                access_before: 0,
                access_after: 0,
            }],
        };
        assert_eq!(event_kind(&legacy), EventKind::Barrier);
        assert_eq!(event_kind(&enhanced), EventKind::Barrier);
    }
}

fn descriptor_resource_access(
    state: &D3d12State,
    reference: md::DescriptorRef,
    access: Access,
    out: &mut Vec<(ObjectId, Access)>,
) {
    if let Some(resource) = state.descriptor(reference).and_then(descriptor_resource_id) {
        out.push((resource, access));
    }
}

fn push_access(out: &mut Vec<(ObjectId, Access)>, resource: ObjectId, access: Access) {
    if let Some(existing) = out.iter_mut().find(|(candidate, _)| *candidate == resource) {
        existing.1 = existing.1.merge(access);
    } else {
        out.push((resource, access));
    }
}

fn d3d_buffer_content(capture: &Capture, frame: u32, resource: ObjectId) -> Option<&[u8]> {
    capture
        .content(frame, resource, ContentStage::End)
        .or_else(|| capture.content(frame, resource, ContentStage::Start))
}

fn d3d_buffer_at_address(capture: &Capture, address: u64) -> Option<(ObjectId, u64)> {
    if address == 0 {
        return None;
    }
    let mut best: Option<(u64, ObjectId)> = None;
    for (&resource, &base) in &capture.buffer_addresses {
        let Some(entry) = capture.resources.get(&resource) else {
            continue;
        };
        let md::ResourceKind::Buffer { size } = &entry.resource.kind else {
            continue;
        };
        if address >= base
            && address - base < (*size).max(1)
            && best.is_none_or(|(best_base, _)| base >= best_base)
        {
            best = Some((base, resource));
        }
    }
    best.map(|(base, resource)| (resource, address - base))
}

fn read_u64_le(bytes: &[u8], offset: u64) -> Option<u64> {
    let start = usize::try_from(offset).ok()?;
    let end = start.checked_add(8)?;
    Some(u64::from_le_bytes(
        bytes.get(start..end)?.try_into().expect("eight bytes"),
    ))
}

fn push_rtas_instance_references(
    capture: &Capture,
    frame: u32,
    build: &md::AccelerationStructureBuild,
    out: &mut Vec<(ObjectId, Access)>,
) {
    let md::AccelerationStructureInputs::TopLevel {
        descs_layout,
        num_descs,
        instance_descs: Some(address),
        ..
    } = &build.inputs
    else {
        return;
    };
    let Some(content) = d3d_buffer_content(capture, frame, address.resource) else {
        return;
    };
    let array_of_pointers = *descs_layout == 1;
    for index in 0..u64::from(*num_descs) {
        let reference = if array_of_pointers {
            let Some(pointer_offset) = address.offset.checked_add(index.saturating_mul(8)) else {
                return;
            };
            let Some(pointer) = read_u64_le(content, pointer_offset) else {
                return;
            };
            let Some((buffer, offset)) = d3d_buffer_at_address(capture, pointer) else {
                continue;
            };
            let Some(target) = d3d_buffer_content(capture, frame, buffer) else {
                continue;
            };
            let Some(reference) = read_u64_le(target, offset.saturating_add(56)) else {
                continue;
            };
            reference
        } else {
            let Some(offset) = address
                .offset
                .checked_add(index.saturating_mul(64))
                .and_then(|offset| offset.checked_add(56))
            else {
                return;
            };
            let Some(reference) = read_u64_le(content, offset) else {
                return;
            };
            reference
        };
        if reference == 0 {
            continue;
        }
        if let Some((resource, _)) = d3d_buffer_at_address(capture, reference) {
            push_access(out, resource, Access::Read);
        }
    }
}

pub(crate) fn command_graphics_state(
    capture: &Capture,
    state: &D3d12State,
    command: &md::Command,
) -> bool {
    match command {
        md::Command::DrawInstanced { .. }
        | md::Command::DrawIndexedInstanced { .. }
        | md::Command::DispatchMesh { .. } => true,
        md::Command::DispatchRays { .. } | md::Command::Dispatch { .. } => false,
        md::Command::DispatchGraph { .. } => state
            .state_object
            .is_some_and(|state_object| state_object_graphics_state(capture, state_object)),
        md::Command::ExecuteIndirect {
            command_signature, ..
        } => capture
            .command_signatures
            .get(command_signature)
            .and_then(|signature| {
                if signature.arguments.iter().any(|argument| {
                    matches!(
                        argument,
                        md::IndirectArgument::Draw
                            | md::IndirectArgument::DrawIndexed
                            | md::IndirectArgument::DispatchMesh
                    )
                }) {
                    Some(true)
                } else if signature.arguments.iter().any(|argument| {
                    matches!(
                        argument,
                        md::IndirectArgument::Dispatch | md::IndirectArgument::DispatchRays
                    )
                }) {
                    Some(false)
                } else {
                    None
                }
            })
            .unwrap_or_else(|| {
                state
                    .pipeline
                    .and_then(|id| capture.pipelines.get(&id))
                    .map_or(state.state_object.is_some(), |pipeline| {
                        !pipeline.compute_only()
                    })
            }),
        _ => state
            .pipeline
            .and_then(|id| capture.pipelines.get(&id))
            .map_or(state.state_object.is_some(), |pipeline| {
                !pipeline.compute_only()
            }),
    }
}

fn binding_access(binding: &BindingReport) -> Option<Access> {
    Some(match binding.access {
        Some(crate::BindingAccess::Unused) => return None,
        Some(crate::BindingAccess::Read) => Access::Read,
        Some(crate::BindingAccess::Write) => Access::Write,
        Some(crate::BindingAccess::ReadWrite) => Access::ReadWrite,
        Some(crate::BindingAccess::Unknown) | None => match binding.kind {
            "uav" => Access::ReadWrite,
            "cbuffer" | "srv" | "acceleration-structure" => Access::Read,
            _ => return None,
        },
    })
}

fn merge_access_range(ranges: &mut Vec<AccessRange>, mut incoming: AccessRange) {
    let mut merged = Vec::new();
    for existing in ranges.drain(..) {
        let existing_end = if existing.size == 0 {
            u64::MAX
        } else {
            existing.offset.saturating_add(existing.size)
        };
        let incoming_end = if incoming.size == 0 {
            u64::MAX
        } else {
            incoming.offset.saturating_add(incoming.size)
        };
        if existing.offset < incoming_end && incoming.offset < existing_end {
            let start = existing.offset.min(incoming.offset);
            let end = existing_end.max(incoming_end);
            incoming = AccessRange {
                offset: start,
                size: if end == u64::MAX {
                    0
                } else {
                    end.saturating_sub(start)
                },
                access: existing.access.merge(incoming.access),
            };
        } else {
            merged.push(existing);
        }
    }
    merged.push(incoming);
    merged.sort_by_key(|range| (range.offset, range.size));
    *ranges = merged;
}

fn binding_ranges(
    capture: &Capture,
    report: &crate::DrawReport,
) -> BTreeMap<ObjectId, Vec<AccessRange>> {
    let mut ranges: BTreeMap<ObjectId, Vec<AccessRange>> = BTreeMap::new();
    for binding in report
        .bindings
        .iter()
        .chain(report.internal_bindings.iter())
    {
        let Some(resource) = binding.resource else {
            continue;
        };
        let Some(access) = binding_access(binding) else {
            continue;
        };
        if binding.offset == 0 && binding.size.is_none() {
            continue;
        }
        let capacity = super::constants::buffer_size(capture, resource);
        let offset = binding.offset;
        let size = match binding.size {
            Some(size) => size,
            None => capacity.map_or(0, |capacity| capacity.saturating_sub(offset)),
        };
        let size = match capacity {
            Some(capacity) => {
                if offset > capacity {
                    continue;
                }
                size.min(capacity - offset)
            }
            None => size,
        };
        if size == 0 && capacity.is_some() {
            continue;
        }
        merge_access_range(
            ranges.entry(resource).or_default(),
            AccessRange {
                offset,
                size,
                access,
            },
        );
    }
    ranges
}

fn push_binding_accesses(report: &crate::DrawReport, out: &mut Vec<(ObjectId, Access)>) {
    for binding in report
        .bindings
        .iter()
        .chain(report.internal_bindings.iter())
    {
        let Some(resource) = binding.resource else {
            continue;
        };
        let Some(access) = binding_access(binding) else {
            continue;
        };
        push_access(out, resource, access);
    }
}

fn push_ranges(
    dynamic_out: &mut Vec<crate::ResourceDynamicAccess>,
    ranges: BTreeMap<ObjectId, Vec<AccessRange>>,
) {
    for (resource, ranges) in ranges {
        if ranges.is_empty() {
            continue;
        }
        let access = ranges
            .iter()
            .map(|range| range.access)
            .reduce(Access::merge)
            .unwrap_or(Access::Read);
        dynamic_out.push(crate::ResourceDynamicAccess {
            resource,
            access,
            elements: Vec::new(),
            ranges,
        });
    }
}

fn push_program_accesses(
    capture: &Capture,
    frame: u32,
    command: &md::Command,
    state: &D3d12State,
    dynamic: Option<&godray_shader::access_trace::DynamicAccess>,
    cache: &mut super::cache::Cache,
    out: &mut Vec<(ObjectId, Access)>,
    dynamic_out: &mut Vec<crate::ResourceDynamicAccess>,
) {
    if matches!(state.program, Some(md::SetProgram::MlirProgram { .. })) {
        return;
    }
    let state_object = state.state_object.or_else(|| match &state.program {
        Some(
            md::SetProgram::GenericPipeline { program_identifier }
            | md::SetProgram::RaytracingPipeline { program_identifier }
            | md::SetProgram::WorkGraph {
                program_identifier, ..
            },
        ) => program_identifier_state(capture, program_identifier, None)
            .ok()
            .map(|(object, _)| object),
        _ => None,
    });
    let graphics = command_graphics_state(capture, state, command);
    let global_signature = state
        .root_signature_blob(capture, graphics)
        .and_then(|blob| cache.root_signature(blob));
    let mut report = crate::DrawReport::new(frame, 0, String::new());
    let Some(state_object) = state_object else {
        let Some(pipeline_id) = state.pipeline else {
            return;
        };
        let Some(pipeline) = capture.pipelines.get(&pipeline_id) else {
            return;
        };
        let arguments = command_root_arguments(capture, frame, command, state, graphics);
        let argument = root_argument_slot(&arguments);
        let scopes: Vec<BindingScope<'_>> = global_signature
            .as_ref()
            .map(|signature| BindingScope {
                signature,
                argument: &argument,
                label: "root",
            })
            .into_iter()
            .collect();
        for (shader_stage, stage, _visibility, bytecode) in
            super::constants::stage_for_pipeline(pipeline)
        {
            let Ok(Some(reflection)) = cache.reflection(bytecode, shader_stage) else {
                continue;
            };
            let access = cache.access(bytecode);
            d3d12_add_reflection_bindings_scoped(
                state,
                &scopes,
                stage,
                shader_stage,
                &reflection,
                None,
                access.as_deref(),
                &mut report,
            );
            d3d12_add_heap_bindings(
                capture,
                state,
                stage,
                bytecode,
                access.as_deref(),
                &mut report,
                cache,
            );
        }
        if let Some(dynamic) = dynamic {
            let mapped = super::access::map_event_access(capture, command, state, dynamic);
            if !mapped.stages.is_empty() {
                let ranges = binding_ranges(capture, &report);
                let keep = |binding: &&BindingReport| {
                    stage_from_report_name(binding.stage)
                        .is_none_or(|stage| !mapped.stages.contains(&stage))
                };
                report.bindings.retain(|binding| keep(&binding));
                report.internal_bindings.retain(|binding| keep(&binding));
                push_binding_accesses(&report, out);
                for (resource, mut detail) in mapped.resources {
                    if let Some(binding) = ranges.get(&resource) {
                        for range in binding {
                            merge_access_range(&mut detail.ranges, *range);
                        }
                    }
                    push_access(out, resource, detail.access);
                    dynamic_out.push(detail);
                }
                return;
            }
        }
        push_binding_accesses(&report, out);
        push_ranges(dynamic_out, binding_ranges(capture, &report));
        return;
    };
    if state_object_program_bindings(
        capture,
        frame,
        command,
        state,
        state_object,
        global_signature.clone(),
        cache,
        &mut report,
    )
    .is_err()
    {
        return;
    }
    if let Some(dynamic) = dynamic {
        let all_bindings: Vec<BindingReport> = report
            .bindings
            .iter()
            .chain(report.internal_bindings.iter())
            .cloned()
            .collect();
        let mapped = super::access::map_state_object_access(capture, state, dynamic, &all_bindings);
        if !mapped.stages.is_empty() {
            let ranges = binding_ranges(capture, &report);
            let keep = |binding: &&BindingReport| {
                stage_from_report_name(binding.stage)
                    .is_none_or(|stage| !mapped.stages.contains(&stage))
            };
            report.bindings.retain(|binding| keep(&binding));
            report.internal_bindings.retain(|binding| keep(&binding));
            push_binding_accesses(&report, out);
            for (resource, mut detail) in mapped.resources {
                if let Some(binding) = ranges.get(&resource) {
                    for range in binding {
                        merge_access_range(&mut detail.ranges, *range);
                    }
                }
                push_access(out, resource, detail.access);
                dynamic_out.push(detail);
            }
            return;
        }
    }
    push_binding_accesses(&report, out);
    push_ranges(dynamic_out, binding_ranges(capture, &report));
}

fn push_tile_copy_access(
    resource: ObjectId,
    buffer: ObjectId,
    flags: u32,
    out: &mut Vec<(ObjectId, Access)>,
) {
    const LINEAR_BUFFER_TO_TILED: u32 = 2;
    const TILED_TO_LINEAR_BUFFER: u32 = 4;
    match (
        flags & LINEAR_BUFFER_TO_TILED != 0,
        flags & TILED_TO_LINEAR_BUFFER != 0,
    ) {
        (true, false) => {
            out.push((buffer, Access::Read));
            out.push((resource, Access::Write));
        }
        (false, true) => {
            out.push((resource, Access::Read));
            out.push((buffer, Access::Write));
        }
        _ => {
            out.push((resource, Access::ReadWrite));
            out.push((buffer, Access::ReadWrite));
        }
    }
}

fn command_accesses(
    capture: &Capture,
    frame: u32,
    command: &md::Command,
    state: &D3d12State,
) -> Vec<(ObjectId, Access)> {
    let mut out = Vec::new();
    match command {
        md::Command::DrawInstanced { .. }
        | md::Command::DrawIndexedInstanced { .. }
        | md::Command::DispatchMesh { .. } => {
            push_bound_target_writes(state, &mut out);
        }
        md::Command::Barrier(barrier) => match barrier {
            md::ResourceBarrier::Transition { resource, .. } => {
                out.push((*resource, Access::State))
            }
            md::ResourceBarrier::Uav {
                resource: Some(resource),
            } => out.push((*resource, Access::State)),
            md::ResourceBarrier::Aliasing { before, after } => {
                out.extend(before.map(|resource| (resource, Access::State)));
                out.extend(after.map(|resource| (resource, Access::State)));
            }
            md::ResourceBarrier::Uav { resource: None } => {}
        },
        md::Command::CopyBufferRegion {
            destination,
            source,
            ..
        }
        | md::Command::CopyResource {
            destination,
            source,
        } => {
            out.push((*source, Access::Read));
            out.push((*destination, Access::Write));
        }
        md::Command::CopyTextureRegion {
            destination,
            source,
            ..
        } => {
            out.push((
                godray_model::direct3d::reference::copy_location_resource(source),
                Access::Read,
            ));
            out.push((
                godray_model::direct3d::reference::copy_location_resource(destination),
                Access::Write,
            ));
        }
        md::Command::SetDescriptorHeaps { heaps } => {
            for heap in heaps {
                out.push((*heap, Access::State));
            }
        }
        md::Command::SetGraphicsRootDescriptorTable { base, .. }
        | md::Command::SetComputeRootDescriptorTable { base, .. } => {
            descriptor_resource_access(state, *base, Access::State, &mut out);
        }
        md::Command::SetGraphicsRootBufferView { resource, .. }
        | md::Command::SetComputeRootBufferView { resource, .. } => {
            if !resource.is_none() {
                out.push((*resource, Access::State));
            }
        }
        md::Command::IASetVertexBuffers { views, .. } => {
            out.extend(views.iter().map(|view| (view.resource, Access::Read)));
        }
        md::Command::IASetIndexBuffer { view } => {
            if let Some(view) = view.as_ref() {
                out.push((view.resource, Access::Read));
            }
        }
        md::Command::OMSetRenderTargets {
            render_targets,
            depth_stencil,
        } => {
            for target in render_targets {
                descriptor_resource_access(state, *target, Access::State, &mut out);
            }
            if let Some(target) = depth_stencil {
                descriptor_resource_access(state, *target, Access::State, &mut out);
            }
        }
        md::Command::ClearDepthStencilView { view, .. }
        | md::Command::ClearRenderTargetView { view, .. } => {
            descriptor_resource_access(state, *view, Access::Write, &mut out);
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
            descriptor_resource_access(state, *gpu_view, Access::Write, &mut out);
            descriptor_resource_access(state, *cpu_view, Access::Read, &mut out);
            out.push((*resource, Access::Write));
        }
        md::Command::ResolveSubresource {
            destination,
            source,
            ..
        }
        | md::Command::ResolveSubresourceRegion {
            destination,
            source,
            ..
        } => {
            out.push((*source, Access::Read));
            out.push((*destination, Access::Write));
        }
        md::Command::ExecuteIndirect {
            command_signature,
            argument_buffer,
            count_buffer,
            ..
        } => {
            push_access(&mut out, *argument_buffer, Access::Read);
            if let Some(buffer) = count_buffer {
                push_access(&mut out, *buffer, Access::Read);
            }
            if signature_issues_graphics_draw(capture, *command_signature) {
                push_bound_target_writes(state, &mut out);
            }
            indirect_argument_accesses(capture, frame, command, &mut out);
        }
        md::Command::SOSetTargets { targets, .. } => {
            for target in targets {
                out.push((target.buffer, Access::Write));
                out.push((target.filled_size_buffer, Access::Write));
            }
        }
        md::Command::ResolveQueryData { destination, .. } => {
            out.push((*destination, Access::Write));
        }
        md::Command::SetPredication {
            buffer: Some(buffer),
            ..
        } => out.push((*buffer, Access::Read)),
        md::Command::CopyTiles {
            resource,
            buffer,
            flags,
            ..
        } => push_tile_copy_access(*resource, *buffer, *flags, &mut out),
        md::Command::EnhancedBarriers { barriers } => {
            for barrier in barriers {
                match barrier {
                    md::EnhancedBarrier::Texture { resource, .. }
                    | md::EnhancedBarrier::Buffer { resource, .. } => {
                        out.push((*resource, Access::State));
                    }
                    md::EnhancedBarrier::Global { .. }
                    | md::EnhancedBarrier::DescriptorHeap { .. } => {}
                }
            }
        }
        md::Command::RSSetShadingRateImage {
            resource: Some(resource),
        } => out.push((*resource, Access::Read)),
        md::Command::WriteBufferImmediate { values, .. } => {
            out.extend(values.iter().map(|value| (value.resource, Access::Write)));
        }
        md::Command::BuildRaytracingAccelerationStructure { build } => {
            out.push((build.destination.resource, Access::Write));
            if let Some(source) = build.source {
                out.push((source.resource, Access::Read));
            }
            if let Some(scratch) = build.scratch {
                out.push((scratch.resource, Access::ReadWrite));
            }
            for info in &build.postbuild {
                out.push((info.destination.resource, Access::Write));
            }
            match &build.inputs {
                md::AccelerationStructureInputs::TopLevel { instance_descs, .. } => {
                    if let Some(address) = instance_descs {
                        out.push((address.resource, Access::Read));
                    }
                    push_rtas_instance_references(capture, frame, build, &mut out);
                }
                md::AccelerationStructureInputs::BottomLevel { geometries, .. } => {
                    for geometry in geometries {
                        match geometry {
                            md::AccelerationStructureGeometry::Triangles { triangles, .. } => {
                                for address in [triangles.transform, triangles.index_buffer]
                                    .into_iter()
                                    .flatten()
                                {
                                    out.push((address.resource, Access::Read));
                                }
                                if let Some(buffer) = triangles.vertex_buffer {
                                    out.push((buffer.address.resource, Access::Read));
                                }
                            }
                            md::AccelerationStructureGeometry::Aabbs { aabbs, .. } => {
                                if let Some(buffer) = aabbs.aabbs {
                                    out.push((buffer.address.resource, Access::Read));
                                }
                            }
                            md::AccelerationStructureGeometry::OmmTriangles {
                                triangles,
                                linkage,
                                ..
                            } => {
                                for address in [triangles.transform, triangles.index_buffer]
                                    .into_iter()
                                    .flatten()
                                {
                                    out.push((address.resource, Access::Read));
                                }
                                if let Some(buffer) = triangles.vertex_buffer {
                                    out.push((buffer.address.resource, Access::Read));
                                }
                                if let Some(buffer) = linkage.index_buffer {
                                    out.push((buffer.address.resource, Access::Read));
                                }
                                if let Some(address) = linkage.array {
                                    out.push((address.resource, Access::Read));
                                }
                            }
                        }
                    }
                }
                md::AccelerationStructureInputs::OpacityMicromapArray {
                    input_buffer,
                    per_omm_descs,
                    ..
                } => {
                    if let Some(address) = input_buffer {
                        out.push((address.resource, Access::Read));
                    }
                    if let Some(buffer) = per_omm_descs {
                        out.push((buffer.address.resource, Access::Read));
                    }
                }
            }
        }
        md::Command::EmitRaytracingPostbuildInfo { emit } => {
            out.push((emit.destination.resource, Access::Write));
            out.extend(
                emit.sources
                    .iter()
                    .map(|source| (source.resource, Access::Read)),
            );
        }
        md::Command::CopyRaytracingAccelerationStructure { copy } => {
            out.push((copy.source.resource, Access::Read));
            out.push((copy.destination.resource, Access::Write));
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
                out.push((address.resource, Access::Read));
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
                out.push((range.address.resource, Access::ReadWrite));
            }
            if let Some(range) = node_local_root_arguments_table {
                out.push((range.address.resource, Access::Read));
            }
        }
        md::Command::DispatchGraph { input } => match input {
            md::DispatchGraphInput::NodeGpu(address)
            | md::DispatchGraphInput::MultiNodeGpu(address) => {
                out.push((address.resource, Access::Read));
            }
            md::DispatchGraphInput::NodeCpu(_) | md::DispatchGraphInput::MultiNodeCpu(_) => {}
            md::DispatchGraphInput::MlirProgram(bindings) => {
                for binding in bindings {
                    match &binding.value {
                        md::MlirProgramBindingValue::GpuVirtualAddress(range) => {
                            out.push((range.address.resource, Access::ReadWrite));
                        }
                        md::MlirProgramBindingValue::GpuDescriptor(reference) => {
                            descriptor_resource_access(
                                state,
                                *reference,
                                Access::ReadWrite,
                                &mut out,
                            );
                        }
                        md::MlirProgramBindingValue::Cpu(_) => {}
                    }
                }
            }
        },
        md::Command::BeginRenderPass {
            render_targets,
            depth_stencil,
            ..
        } => {
            for target in render_targets {
                descriptor_resource_access(state, target.view, Access::State, &mut out);
            }
            if let Some(depth) = depth_stencil {
                descriptor_resource_access(state, depth.view, Access::State, &mut out);
            }
        }
        md::Command::EndRenderPass => {
            out.extend(
                state
                    .render_pass_resolves
                    .iter()
                    .map(|resource| (*resource, Access::Write)),
            );
        }
        md::Command::AtomicCopyBuffer {
            destination,
            source,
            dependencies,
            ..
        } => {
            out.push((*source, Access::Read));
            out.push((*destination, Access::Write));
            out.extend(
                dependencies
                    .iter()
                    .map(|dependency| (dependency.resource, Access::Read)),
            );
        }
        md::Command::DiscardResource { resource, .. } => out.push((*resource, Access::Write)),
        md::Command::InitializeMetaCommand { payload, .. }
        | md::Command::ExecuteMetaCommand { payload, .. } => {
            for reference in &payload.references {
                if let md::MetaCommandReference::BufferAddress { address, .. } = reference {
                    out.push((address.resource, Access::ReadWrite));
                }
            }
        }
        md::Command::CopyBufferRegions { regions } => {
            for region in regions {
                out.push((region.source, Access::Read));
                out.push((region.destination, Access::Write));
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
                        out.push((*source, Access::Read));
                        out.push((*destination, Access::Write));
                    }
                    md::TextureCopyDesc::BufferToTexture {
                        buffer, texture, ..
                    } => {
                        out.push((*buffer, Access::Read));
                        out.push((*texture, Access::Write));
                    }
                    md::TextureCopyDesc::TextureToBuffer {
                        buffer, texture, ..
                    } => {
                        out.push((*texture, Access::Read));
                        out.push((*buffer, Access::Write));
                    }
                }
            }
        }
        md::Command::CopyResources { pairs } => {
            for pair in pairs {
                out.push((pair.source, Access::Read));
                out.push((pair.destination, Access::Write));
            }
        }
        md::Command::CopyTilesAsync {
            resource,
            buffer,
            flags,
            ..
        } => push_tile_copy_access(*resource, *buffer, *flags, &mut out),
        md::Command::ResolveSubresourceRegionAsync {
            destination,
            source,
            ..
        } => {
            out.push((*source, Access::Read));
            out.push((*destination, Access::Write));
        }
        md::Command::ResolveQueryDataAsync { destination, .. } => {
            out.push((*destination, Access::Write));
        }
        md::Command::ClearTextureSubresources { clears } => {
            out.extend(clears.iter().map(|clear| (clear.texture, Access::Write)));
        }
        md::Command::FillBuffers { fills } => {
            out.extend(fills.iter().map(|fill| (fill.buffer, Access::Write)));
        }
        md::Command::FenceWaitBarrier { barriers, .. }
        | md::Command::FenceSignalBarrier { barriers, .. } => {
            for barrier in barriers {
                match barrier {
                    md::EnhancedBarrier::Texture { resource, .. }
                    | md::EnhancedBarrier::Buffer { resource, .. } => {
                        out.push((*resource, Access::State));
                    }
                    md::EnhancedBarrier::Global { .. }
                    | md::EnhancedBarrier::DescriptorHeap { .. } => {}
                }
            }
        }
        md::Command::LinearAlgebraMatrixConversion { conversions } => {
            for conversion in conversions {
                out.push((conversion.source.resource, Access::Read));
                out.push((conversion.destination.resource, Access::Write));
            }
        }
        md::Command::VideoDecodeFrame { output, input, .. } => {
            for frame in &input.reference_frames {
                if let Some(texture) = frame.texture {
                    out.push((texture, Access::Read));
                }
            }
            if let Some(buffer) = input.compressed_bitstream.buffer {
                out.push((buffer, Access::Read));
            }
            if let Some(texture) = output.conversion.reference_texture {
                out.push((texture, Access::Read));
            }
            if let Some(histograms) = &output.histograms {
                for histogram in histograms {
                    if let Some(buffer) = histogram.buffer {
                        out.push((buffer, Access::Write));
                    }
                }
            }
            if let Some(texture) = output.texture {
                out.push((texture, Access::Write));
            }
        }
        md::Command::VideoProcessFrames { output, inputs, .. } => {
            for input in inputs {
                for stream in &input.streams {
                    if let Some(texture) = stream.texture {
                        out.push((texture, Access::Read));
                    }
                    for frame in stream.past_frames.iter().chain(stream.future_frames.iter()) {
                        if let Some(texture) = frame.texture {
                            out.push((texture, Access::Read));
                        }
                    }
                }
                if let Some(lut) = &input.lut {
                    for texture in [
                        lut.transform_1dlut,
                        lut.input_spacing_1dlut,
                        lut.transform_3dlut,
                    ]
                    .into_iter()
                    .flatten()
                    {
                        out.push((texture, Access::Read));
                    }
                }
            }
            for stream in &output.streams {
                if let Some(texture) = stream.texture {
                    out.push((texture, Access::Write));
                }
            }
        }
        md::Command::VideoEstimateMotion { input, .. } => {
            if let Some(texture) = input.input_texture {
                out.push((texture, Access::Read));
            }
            if let Some(texture) = input.reference_texture {
                out.push((texture, Access::Read));
            }
        }
        md::Command::VideoResolveMotionVectorHeap { output, .. } => {
            if let Some(texture) = output.motion_vector_texture {
                out.push((texture, Access::Write));
            }
        }
        md::Command::VideoEncodeFrame { input, output, .. } => {
            for frame in &input.picture.reference_frames {
                if let Some(texture) = frame.texture {
                    out.push((texture, Access::Read));
                }
            }
            if let Some(frame) = input.input_frame {
                out.push((frame, Access::Read));
            }
            if let Some(buffer) = output.bitstream.buffer {
                out.push((buffer, Access::Write));
            }
            if let Some(texture) = output.reconstructed_picture.texture {
                out.push((texture, Access::Write));
            }
            if let Some(buffer) = output.output_metadata.buffer {
                out.push((buffer, Access::Write));
            }
        }
        md::Command::VideoEncodeFrame1 { input, output, .. } => {
            for frame in &input.picture.reference_frames {
                if let Some(texture) = frame.texture {
                    out.push((texture, Access::Read));
                }
            }
            if let Some(md::VideoEncoderFrameMotionVectors::Gpu(resource)) =
                &input.picture.motion_vectors
            {
                out.push((*resource, Access::Read));
            }
            if let Some(md::VideoEncoderDirtyRegions::Gpu(resource)) = &input.picture.dirty_regions
            {
                out.push((*resource, Access::Read));
            }
            if let Some(resource) = input.picture.quantization_texture_map {
                out.push((resource, Access::Read));
            }
            if let Some(analysis) = &input.picture.frame_analysis {
                if let Some(resource) = analysis.downscaled_frame {
                    out.push((resource, Access::Read));
                }
                for frame in &analysis.downscaled_references {
                    if let Some(texture) = frame.texture {
                        out.push((texture, Access::Read));
                    }
                }
            }
            if let Some(frame) = input.input_frame {
                out.push((frame, Access::Read));
            }
            match &output.bitstream {
                md::VideoEncoderBitstreamOutput::FullFrame { buffer, .. } => {
                    if let Some(buffer) = buffer {
                        out.push((*buffer, Access::Write));
                    }
                }
                md::VideoEncoderBitstreamOutput::Subregions { subregions, .. } => {
                    for subregion in subregions {
                        for resource in
                            [subregion.bitstream, subregion.size, subregion.offset_buffer]
                                .into_iter()
                                .flatten()
                        {
                            out.push((resource, Access::Write));
                        }
                    }
                }
            }
            if let Some(texture) = output.reconstructed_picture.texture {
                out.push((texture, Access::Write));
            }
            if let Some(picture) = output.frame_analysis_reconstructed_picture
                && let Some(texture) = picture.texture
            {
                out.push((texture, Access::Write));
            }
            if let Some(buffer) = output.output_metadata.buffer {
                out.push((buffer, Access::Write));
            }
        }
        md::Command::VideoResolveEncoderOutputMetadata { input, output } => {
            if let Some(buffer) = input.hw_metadata.buffer {
                out.push((buffer, Access::Read));
            }
            if let Some(buffer) = output.resolved_layout.buffer {
                out.push((buffer, Access::Write));
            }
        }
        md::Command::VideoResolveEncoderOutputMetadata1 { input, output } => {
            if let Some(buffer) = input.hw_metadata.buffer {
                out.push((buffer, Access::Read));
            }
            for resource in [
                output.resolved_layout.buffer,
                output.output_qp_map,
                output.output_satd_map,
                output.output_bit_allocation_map,
                output.resolved_frame_psnr.and_then(|buffer| buffer.buffer),
                output
                    .resolved_subregions_psnr
                    .and_then(|buffer| buffer.buffer),
            ]
            .into_iter()
            .flatten()
            {
                out.push((resource, Access::Write));
            }
        }
        md::Command::VideoResolveEncoderInputParamLayout { output, input } => {
            match &input.data {
                md::VideoEncoderInputMapData::QuantizationMatrix { quantization_map } => {
                    if let Some(resource) = quantization_map {
                        out.push((*resource, Access::Read));
                    }
                }
                md::VideoEncoderInputMapData::DirtyRegions {
                    dirty_regions_map, ..
                } => {
                    if let Some(resource) = dirty_regions_map {
                        out.push((*resource, Access::Read));
                    }
                }
                md::VideoEncoderInputMapData::MotionVectors(map) => {
                    for resource in map
                        .motion_vector_maps
                        .iter()
                        .chain(map.motion_vector_maps_metadata.iter())
                        .flatten()
                    {
                        out.push((*resource, Access::Read));
                    }
                }
            }
            if let Some(resource) = output.layout_buffer {
                out.push((resource, Access::Write));
            }
        }
        md::Command::VideoInitializeExtensionCommand { parameters, .. }
        | md::Command::VideoExecuteExtensionCommand { parameters, .. } => {
            for reference in &parameters.references {
                out.push((reference.resource, Access::ReadWrite));
            }
        }
        md::Command::CopyDescriptors { .. } => {}
        md::Command::VideoSetProtectedSession { .. } => {}
        md::Command::ExecuteIndirectRtasOperations { operations, .. } => {
            for operation in operations {
                for (address, access) in operation.addresses() {
                    let access = match access {
                        md::RtAsAccess::Read => Access::Read,
                        md::RtAsAccess::Write => Access::Write,
                        md::RtAsAccess::ReadWrite => Access::ReadWrite,
                    };
                    out.push((address.resource, access));
                }
            }
        }
        md::Command::ClearBoundDepthStencilView { .. } => {
            if let Some(target) = state.depth_stencil {
                descriptor_resource_access(state, target, Access::Write, &mut out);
            }
        }
        md::Command::ClearBoundRenderTargetViews { targets } => {
            for target in targets {
                if let Some(reference) = state.render_targets.get(target.slot as usize) {
                    descriptor_resource_access(state, *reference, Access::Write, &mut out);
                }
            }
        }
        _ => {}
    }
    out
}

fn command_root_arguments(
    capture: &Capture,
    frame: u32,
    command: &md::Command,
    state: &D3d12State,
    graphics: bool,
) -> BTreeMap<u32, RootArgument> {
    let mut arguments = state.arguments(graphics).clone();
    let md::Command::ExecuteIndirect {
        command_signature,
        max_command_count,
        argument_buffer,
        argument_buffer_offset,
        count_buffer,
        count_buffer_offset,
    } = command
    else {
        return arguments;
    };
    let Some(signature) = capture.command_signatures.get(command_signature) else {
        return arguments;
    };
    let count = match count_buffer {
        Some(buffer) => {
            let Some(data) = capture
                .content(frame, *buffer, ContentStage::End)
                .or_else(|| capture.content(frame, *buffer, ContentStage::Start))
            else {
                return arguments;
            };
            let Some(bytes) = usize::try_from(*count_buffer_offset)
                .ok()
                .and_then(|offset| data.get(offset..offset.checked_add(4)?))
            else {
                return arguments;
            };
            u32::from_le_bytes(bytes.try_into().expect("four bytes")).min(*max_command_count)
        }
        None => *max_command_count,
    };
    if count == 0 {
        return arguments;
    }
    let Some(data) = capture
        .content(frame, *argument_buffer, ContentStage::End)
        .or_else(|| capture.content(frame, *argument_buffer, ContentStage::Start))
    else {
        return arguments;
    };
    let Ok(base) = usize::try_from(*argument_buffer_offset) else {
        return arguments;
    };
    let Ok(stride) = usize::try_from(signature.byte_stride) else {
        return arguments;
    };
    let Some(record) = data.get(base..base.saturating_add(stride)) else {
        return arguments;
    };
    let mut offset = 0usize;
    for argument in &signature.arguments {
        let Some(size) = indirect_argument_size(argument) else {
            break;
        };
        let Some(end) = offset.checked_add(size) else {
            break;
        };
        let Some(bytes) = record.get(offset..end) else {
            break;
        };
        offset = end;
        match argument {
            md::IndirectArgument::Constant {
                root_parameter,
                destination_offset,
                count,
            } => {
                let words: Vec<u32> = bytes
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|chunk| u32::from_le_bytes(*chunk))
                    .collect();
                if words.len() != *count as usize {
                    continue;
                }
                let start = *destination_offset as usize;
                let entry = arguments
                    .entry(*root_parameter)
                    .or_insert_with(|| RootArgument::Constants { values: Vec::new() });
                if !matches!(entry, RootArgument::Constants { .. }) {
                    *entry = RootArgument::Constants { values: Vec::new() };
                }
                if let RootArgument::Constants { values } = entry {
                    let total = start.saturating_add(words.len());
                    values.resize(total.max(values.len()), 0);
                    values[start..total].copy_from_slice(&words);
                }
            }
            md::IndirectArgument::ConstantBufferView { root_parameter }
            | md::IndirectArgument::ShaderResourceView { root_parameter }
            | md::IndirectArgument::UnorderedAccessView { root_parameter } => {
                let kind = match argument {
                    md::IndirectArgument::ConstantBufferView { .. } => {
                        md::RootBufferViewKind::ConstantBuffer
                    }
                    md::IndirectArgument::ShaderResourceView { .. } => {
                        md::RootBufferViewKind::ShaderResource
                    }
                    _ => md::RootBufferViewKind::UnorderedAccess,
                };
                let address = le_qword(bytes, 0);
                if address != 0
                    && let Ok((resource, offset)) = resolve_d3d12_buffer_address(capture, address)
                {
                    arguments.insert(
                        *root_parameter,
                        RootArgument::Buffer {
                            kind,
                            resource,
                            offset,
                        },
                    );
                }
            }
            _ => {}
        }
    }
    arguments
}

fn stage_from_report_name(name: &str) -> Option<ShaderStage> {
    Some(match name {
        "vs" | "vertex" => ShaderStage::Vertex,
        "hs" | "tessellation-control" => ShaderStage::TessellationControl,
        "ds" | "tessellation-evaluation" => ShaderStage::TessellationEvaluation,
        "gs" | "geometry" => ShaderStage::Geometry,
        "ps" | "fragment" => ShaderStage::Fragment,
        "cs" | "compute" => ShaderStage::Compute,
        "as" | "task" => ShaderStage::Task,
        "ms" | "mesh" => ShaderStage::Mesh,
        "ray-generation" => ShaderStage::RayGeneration,
        "intersection" => ShaderStage::Intersection,
        "any-hit" => ShaderStage::AnyHit,
        "closest-hit" => ShaderStage::ClosestHit,
        "miss" => ShaderStage::Miss,
        "callable" => ShaderStage::Callable,
        "node" => ShaderStage::Node,
        _ => return None,
    })
}

fn indirect_argument_size(argument: &md::IndirectArgument) -> Option<usize> {
    match argument {
        md::IndirectArgument::Draw => Some(16),
        md::IndirectArgument::DrawIndexed => Some(20),
        md::IndirectArgument::Dispatch | md::IndirectArgument::DispatchMesh => Some(12),
        md::IndirectArgument::VertexBuffer { .. } | md::IndirectArgument::IndexBuffer => Some(16),
        md::IndirectArgument::Constant { count, .. } => usize::try_from(count.checked_mul(4)?).ok(),
        md::IndirectArgument::ConstantBufferView { .. }
        | md::IndirectArgument::ShaderResourceView { .. }
        | md::IndirectArgument::UnorderedAccessView { .. } => Some(8),
        md::IndirectArgument::DispatchRays => Some(104),
        md::IndirectArgument::IncrementingConstant { .. } => Some(4),
    }
}

fn push_indirect_address_access(
    capture: &Capture,
    out: &mut Vec<(ObjectId, Access)>,
    address: u64,
    access: Access,
) {
    if address == 0 {
        return;
    }
    if let Ok((resource, _)) = resolve_d3d12_buffer_address(capture, address) {
        push_access(out, resource, access);
    }
}

fn indirect_argument_accesses(
    capture: &Capture,
    frame: u32,
    command: &md::Command,
    out: &mut Vec<(ObjectId, Access)>,
) {
    let md::Command::ExecuteIndirect {
        command_signature,
        max_command_count,
        argument_buffer,
        argument_buffer_offset,
        count_buffer,
        count_buffer_offset,
    } = command
    else {
        return;
    };
    let Some(signature) = capture.command_signatures.get(command_signature) else {
        return;
    };
    let stride = usize::try_from(signature.byte_stride).unwrap_or(0);
    if stride == 0 {
        return;
    }
    let count = match count_buffer {
        Some(buffer) => {
            let Some(data) = capture
                .content(frame, *buffer, ContentStage::End)
                .or_else(|| capture.content(frame, *buffer, ContentStage::Start))
            else {
                return;
            };
            let Some(bytes) = usize::try_from(*count_buffer_offset)
                .ok()
                .and_then(|offset| data.get(offset..offset.checked_add(4)?))
            else {
                return;
            };
            u32::from_le_bytes(bytes.try_into().expect("four bytes")).min(*max_command_count)
        }
        None => *max_command_count,
    };
    if count == 0 {
        return;
    }
    let Some(arguments) = capture
        .content(frame, *argument_buffer, ContentStage::End)
        .or_else(|| capture.content(frame, *argument_buffer, ContentStage::Start))
    else {
        return;
    };
    let Ok(base) = usize::try_from(*argument_buffer_offset) else {
        return;
    };
    let Some(available) = arguments.len().saturating_sub(base).checked_div(stride) else {
        return;
    };
    let count = count.min(u32::try_from(available).unwrap_or(u32::MAX));
    if count == 0 {
        return;
    }
    let mut offset = 0usize;
    for argument in &signature.arguments {
        let Some(size) = indirect_argument_size(argument) else {
            return;
        };
        let Some(end_offset) = offset.checked_add(size) else {
            return;
        };
        if end_offset > stride {
            return;
        }
        for sub in 0..count {
            let Some(record) = usize::try_from(sub)
                .ok()
                .and_then(|sub| sub.checked_mul(stride))
                .and_then(|relative| base.checked_add(relative))
            else {
                return;
            };
            let Some(start) = record.checked_add(offset) else {
                return;
            };
            let Some(end) = start.checked_add(size) else {
                return;
            };
            let Some(bytes) = arguments.get(start..end) else {
                return;
            };
            match argument {
                md::IndirectArgument::VertexBuffer { .. }
                | md::IndirectArgument::IndexBuffer
                | md::IndirectArgument::ConstantBufferView { .. }
                | md::IndirectArgument::ShaderResourceView { .. } => {
                    let address = le_qword(bytes, 0);
                    push_indirect_address_access(capture, out, address, Access::Read);
                }
                md::IndirectArgument::UnorderedAccessView { .. } => {
                    let address = le_qword(bytes, 0);
                    push_indirect_address_access(capture, out, address, Access::ReadWrite);
                }
                md::IndirectArgument::DispatchRays => {
                    for range in [0usize, 16, 40, 64] {
                        let address = le_qword(bytes, range);
                        push_indirect_address_access(capture, out, address, Access::Read);
                    }
                }
                md::IndirectArgument::Draw
                | md::IndirectArgument::DrawIndexed
                | md::IndirectArgument::Dispatch
                | md::IndirectArgument::Constant { .. }
                | md::IndirectArgument::DispatchMesh
                | md::IndirectArgument::IncrementingConstant { .. } => {}
            }
        }
        offset = end_offset;
    }
}

pub(crate) fn signature_issues_graphics_draw(capture: &Capture, signature: ObjectId) -> bool {
    let Some(signature) = capture.command_signatures.get(&signature) else {
        return false;
    };
    signature.arguments.iter().any(|argument| {
        matches!(
            argument,
            md::IndirectArgument::Draw
                | md::IndirectArgument::DrawIndexed
                | md::IndirectArgument::DispatchMesh
        )
    })
}

pub(crate) fn d3d12_indirect_draw_buffers(
    capture: &Capture,
    frame: u32,
    command: &md::Command,
    state: &D3d12State,
) -> Option<Vec<BTreeMap<u32, u64>>> {
    let md::Command::ExecuteIndirect {
        command_signature,
        max_command_count,
        argument_buffer,
        argument_buffer_offset,
        count_buffer,
        count_buffer_offset,
    } = command
    else {
        return None;
    };
    let signature = capture.command_signatures.get(command_signature)?;
    let fields = indirect_fields(signature).ok()?;
    let stride = usize::try_from(signature.byte_stride).ok()?;
    if stride == 0 {
        return None;
    }
    let count = match count_buffer {
        Some(buffer) => {
            let data = capture
                .content(frame, *buffer, ContentStage::End)
                .or_else(|| capture.content(frame, *buffer, ContentStage::Start))?;
            let start = usize::try_from(*count_buffer_offset).ok()?;
            let bytes = data.get(start..start.checked_add(4)?)?;
            u32::from_le_bytes(bytes.try_into().expect("four bytes")).min(*max_command_count)
        }
        None => *max_command_count,
    };
    if count == 0 {
        return Some(Vec::new());
    }
    let data = capture
        .content(frame, *argument_buffer, ContentStage::End)
        .or_else(|| capture.content(frame, *argument_buffer, ContentStage::Start))?;
    let base = *argument_buffer_offset;
    let mut current: BTreeMap<u32, u64> = state
        .vertex_buffers
        .iter()
        .filter(|(_, view)| !view.resource.is_none())
        .map(|(slot, view)| (*slot, u64::from(view.stride)))
        .collect();
    let mut draws = Vec::new();
    for sub in 0..count {
        let record =
            base.checked_add(u64::from(sub).checked_mul(u64::from(signature.byte_stride))?)?;
        for layout in &fields {
            let bytes = indirect_field_bytes(data, record, layout, *argument_buffer, sub).ok()?;
            match layout.field {
                IndirectField::Draw | IndirectField::DrawIndexed => {
                    draws.push(current.clone());
                }
                IndirectField::VertexBuffer { slot } => {
                    let location = le_qword(bytes, 0);
                    if location == 0 {
                        current.remove(&slot);
                    } else {
                        let stride = le_word(bytes, 3);
                        current.insert(slot, u64::from(stride));
                    }
                }
                IndirectField::IndexBuffer | IndirectField::Skip => {}
            }
        }
    }
    Some(draws)
}

fn push_bound_target_writes(state: &D3d12State, out: &mut Vec<(ObjectId, Access)>) {
    for target in &state.render_targets {
        descriptor_resource_access(state, *target, Access::Write, out);
    }
    if let Some(target) = state.depth_stencil {
        descriptor_resource_access(state, target, Access::Write, out);
    }
}

fn frame_commands(capture: &Capture, frame: u32) -> Vec<&md::Command> {
    capture
        .frames
        .get(&frame)
        .map(|entry| entry.commands().collect())
        .unwrap_or_default()
}

pub fn usage_text(capture: &Capture, frame: u32, resource: ObjectId) -> Result<String, Error> {
    let query = query_frame(capture, frame);
    let usage = crate::usage(&query, resource).map_err(|_| Error::MissingResource {
        path: capture.path.clone(),
        resource: resource.raw(),
    })?;
    Ok(crate::adapter::query_report::usage_text(&usage))
}

fn geometry_stage_rank(stage: &str) -> Option<u8> {
    Some(match stage {
        "vertex" => 0,
        "tessellation-control" => 1,
        "tessellation-evaluation" => 2,
        "geometry" => 3,
        "task" => 4,
        "mesh" => 5,
        "fragment" => 6,
        _ => return None,
    })
}

pub(crate) fn stage_views_for_state(
    capture: &Capture,
    state: &D3d12State,
    cache: &mut super::cache::Cache,
) -> std::rc::Rc<Vec<crate::view::GeometryStageView>> {
    use super::cache::StageSource;
    if let Some(pipeline) = state.pipeline {
        let source = StageSource::Pipeline(pipeline);
        if let Some(views) = cache.stage_views(&source) {
            return views;
        }
        let mut stages: Vec<(u8, crate::view::GeometryStageView)> = Vec::new();
        if let Some(description) = capture.pipelines.get(&pipeline) {
            for (stage, _, _, code) in super::constants::stage_for_pipeline(description) {
                let Some(rank) = geometry_stage_rank(&stage.name().replace(' ', "-")) else {
                    continue;
                };
                if code.is_empty() || stages.iter().any(|(existing, _)| *existing == rank) {
                    continue;
                }
                let io =
                    godray_shader::stageio::shader_io_entry(code, stage, None).unwrap_or_default();
                stages.push((rank, crate::view::GeometryStageView::of(stage, None, io)));
            }
        }
        stages.sort_by_key(|(rank, _)| *rank);
        let views = std::rc::Rc::new(stages.into_iter().map(|(_, view)| view).collect::<Vec<_>>());
        cache.insert_stage_views(source, std::rc::Rc::clone(&views));
        return views;
    }
    let Ok(Some(program)) =
        super::stateobject::resolve_generic_program_cached(capture, state, cache)
    else {
        return std::rc::Rc::new(Vec::new());
    };
    let source = StageSource::GenericProgram {
        state_object: program.state_object,
        program_name: program.program_name.clone(),
    };
    if let Some(views) = cache.stage_views(&source) {
        return views;
    }
    let mut stages: Vec<(u8, crate::view::GeometryStageView)> = Vec::new();
    for (stage, _, code) in &program.stages {
        let Some(rank) = geometry_stage_rank(&stage.name().replace(' ', "-")) else {
            continue;
        };
        if code.is_empty() || stages.iter().any(|(existing, _)| *existing == rank) {
            continue;
        }
        let io = godray_shader::stageio::shader_io_entry(code, *stage, None).unwrap_or_default();
        stages.push((rank, crate::view::GeometryStageView::of(*stage, None, io)));
    }
    for (stage, entry, code) in &program.export_stages {
        let Some(rank) = geometry_stage_rank(&stage.name().replace(' ', "-")) else {
            continue;
        };
        if code.is_empty() || stages.iter().any(|(existing, _)| *existing == rank) {
            continue;
        }
        let io = godray_shader::stageio::shader_io_entry(
            code,
            *stage,
            (!entry.is_empty()).then_some(entry.as_str()),
        )
        .unwrap_or_default();
        stages.push((
            rank,
            crate::view::GeometryStageView::of(
                *stage,
                (!entry.is_empty()).then(|| entry.clone()),
                io,
            ),
        ));
    }
    stages.sort_by_key(|(rank, _)| *rank);
    let views = std::rc::Rc::new(stages.into_iter().map(|(_, view)| view).collect::<Vec<_>>());
    cache.insert_stage_views(source, std::rc::Rc::clone(&views));
    views
}

fn geometry_stages(
    capture: &Capture,
    frame: u32,
    event: u32,
) -> Vec<crate::view::GeometryStageView> {
    let Ok(state) = d3d12_state(capture, frame, event) else {
        return Vec::new();
    };
    let mut cache = super::cache::Cache::new(capture);
    let views = stage_views_for_state(capture, &state, &mut cache);
    views
        .iter()
        .filter(|view| geometry_stage_rank(&view.stage).is_some_and(|rank| rank <= 5))
        .cloned()
        .collect()
}

pub fn interface_stages(
    capture: &Capture,
    frame: u32,
    event: u32,
) -> Vec<crate::view::GeometryStageView> {
    let Ok(state) = d3d12_state(capture, frame, event) else {
        return Vec::new();
    };
    let mut cache = super::cache::Cache::new(capture);
    let views = stage_views_for_state(capture, &state, &mut cache);
    (*views).clone()
}

pub fn interface_findings(
    capture: &Capture,
    frame: u32,
) -> Vec<crate::shader_interface::InterfaceFinding> {
    let mut cache = super::cache::Cache::new(capture);
    interface_findings_cached(capture, frame, &mut cache)
}

pub fn interface_findings_cached(
    capture: &Capture,
    frame: u32,
    cache: &mut super::cache::Cache,
) -> Vec<crate::shader_interface::InterfaceFinding> {
    let Some(entry) = capture.frames.get(&frame) else {
        return Vec::new();
    };
    let mut state = D3d12State::new(capture, frame);
    let mut findings = Vec::new();
    let owners: Vec<u64> = entry
        .command_owners()
        .map(|(_, sequence)| sequence)
        .collect();
    for (index, command) in entry.commands().enumerate() {
        if index == 0 || owners.get(index) != owners.get(index - 1) {
            state.reset_command_list();
        }
        let event_id = index as u32 + 1;
        if event_kind(command) == crate::EventKind::Draw {
            let views = stage_views_for_state(capture, &state, cache);
            findings.extend(crate::shader_interface::interface_findings(
                event_id, &views,
            ));
        }
        state.apply(command);
    }
    crate::shader_interface::dedupe_interface_findings(findings)
}

#[cfg(windows)]
fn mesh_shader_geometry(
    capture: &Capture,
    frame: u32,
    event: u32,
    validate: bool,
) -> Result<godray_frame::meshgeom::MeshGeometry, Error> {
    let extraction = godray_direct3d::windows::mesh_shader_capture(capture, frame, event, validate)
        .map_err(|error| d3d_error(format!("mesh shader capture: {error}")))?;
    let plan = &extraction.plan;
    let mut geometry = godray_frame::dxmesh::decode_mesh_mirror(
        &plan.mesh_instrumented.layout,
        &extraction.bytes,
        extraction.meshlets,
    )
    .map_err(|error| d3d_error(format!("mesh shader geometry decode: {error}")))?;
    geometry.event = event;
    Ok(geometry)
}

#[cfg(not(windows))]
fn mesh_shader_geometry(
    _capture: &Capture,
    _frame: u32,
    _event: u32,
    _validate: bool,
) -> Result<godray_frame::meshgeom::MeshGeometry, Error> {
    Err(d3d_error(
        "Direct3D 12 mesh shader geometry requires a Windows device",
    ))
}

fn is_mesh_dispatch(capture: &Capture, frame: u32, event: u32) -> bool {
    let command = capture.frames.get(&frame).and_then(|entry| {
        entry
            .commands()
            .nth(usize::try_from(event.saturating_sub(1)).unwrap_or(usize::MAX))
    });
    match command {
        Some(md::Command::DispatchMesh { .. }) => true,
        Some(md::Command::ExecuteIndirect {
            command_signature, ..
        }) => capture
            .command_signatures
            .get(command_signature)
            .and_then(|signature| signature.arguments.last())
            .is_some_and(|argument| matches!(argument, md::IndirectArgument::DispatchMesh)),
        _ => false,
    }
}

#[cfg(windows)]
fn export_mesh_pipeline_obj(
    capture: &Capture,
    frame: u32,
    event: u32,
    out: &Path,
    force: bool,
) -> Result<(String, crate::view::GeometryExportView), Error> {
    use std::fmt::Write as _;
    let extraction = godray_direct3d::windows::mesh_shader_capture(capture, frame, event, false)
        .map_err(|error| d3d_error(format!("mesh shader capture: {error}")))?;
    let plan = &extraction.plan;
    let export = godray_frame::dxmesh::decode_mesh_mirror_obj(
        &plan.mesh_instrumented.layout,
        &extraction.bytes,
        extraction.meshlets,
    )
    .map_err(|error| d3d_error(format!("mesh shader export: {error}")))?
    .ok_or_else(|| d3d_error("mesh shader export found no position output to build a mesh"))?;
    let text_obj = export.write_obj();
    crate::adapter::io::write_file(out, text_obj.as_bytes(), force)?;
    let bytes = text_obj.len() as u64;
    let mut text = String::new();
    let _ = writeln!(
        text,
        "wrote {} {} obj vertices={} primitives={} meshlets={}",
        out.display(),
        crate::adapter::format::bytes(bytes),
        export.position.len(),
        export.primitive.len(),
        extraction.meshlets
    );
    Ok((
        text,
        crate::view::GeometryExportView {
            path: out.display().to_string(),
            bytes,
            vertices: export.position.len(),
            primitives: export.primitive.len(),
            stage: Some("mesh".to_owned()),
            meshlets: Some(extraction.meshlets as usize),
            ..Default::default()
        },
    ))
}

#[cfg(not(windows))]
fn export_obj_text(
    _capture: &Capture,
    _frame: u32,
    _event: u32,
    _validate: bool,
    _instance: u32,
    _out: &Path,
    _stage: crate::geometry::ExportStage,
    _force: bool,
) -> Result<(String, crate::view::GeometryExportView), Error> {
    Err(d3d_error(
        "Direct3D 12 post-transform mesh export requires a Windows device",
    ))
}

#[cfg(windows)]
fn tess_mode(
    plan: &godray_direct3d::windows::TessellationPlan,
) -> Result<godray_shader::tesout::TessMode, Error> {
    use godray_shader::tesout::{DomainMode, SpacingMode, TessMode};
    let domain = match plan.domain {
        1 => DomainMode::Isoline,
        2 => DomainMode::Triangle,
        3 => DomainMode::Quad,
        other => {
            return Err(d3d_error(format!(
                "tessellation domain {other} is not supported"
            )));
        }
    };
    let spacing = match plan.partitioning {
        1 => SpacingMode::Equal,
        3 => SpacingMode::FractionalOdd,
        4 => SpacingMode::FractionalEven,
        other => {
            return Err(d3d_error(format!(
                "tessellation partitioning {other} is not supported"
            )));
        }
    };
    Ok(TessMode {
        domain,
        spacing,
        clockwise: plan.output_primitive == 4,
        point: plan.output_primitive == 1,
    })
}

#[cfg(windows)]
fn instance_segment<'a>(
    plan: &godray_direct3d::windows::MeshPlan,
    bytes: &'a [u8],
    instance: u32,
) -> Result<&'a [u8], Error> {
    if instance >= plan.instance_count {
        return Err(d3d_error(format!(
            "event has {} instance(s); pass --instance with a value below {}",
            plan.instance_count, plan.instance_count
        )));
    }
    let start = u64::from(instance)
        .checked_mul(plan.pass_bytes)
        .and_then(|start| usize::try_from(start).ok())
        .ok_or_else(|| d3d_error("mesh export instance offset overflows"))?;
    let length = usize::try_from(plan.pass_bytes)
        .map_err(|_| d3d_error("mesh export instance size overflows"))?;
    bytes.get(start..start + length).ok_or_else(|| {
        d3d_error(format!(
            "mesh export instance segment {instance} is missing from the capture buffer"
        ))
    })
}

#[cfg(windows)]
fn export_obj_text(
    capture: &Capture,
    frame: u32,
    event: u32,
    validate: bool,
    instance: u32,
    out: &Path,
    stage: crate::geometry::ExportStage,
    force: bool,
) -> Result<(String, crate::view::GeometryExportView), Error> {
    use std::fmt::Write as _;
    let command = capture.frames.get(&frame).and_then(|entry| {
        entry
            .commands()
            .nth(usize::try_from(event.saturating_sub(1)).unwrap_or(usize::MAX))
    });
    let is_mesh_dispatch = match command {
        Some(md::Command::DispatchMesh { .. }) => true,
        Some(md::Command::ExecuteIndirect {
            command_signature, ..
        }) => capture
            .command_signatures
            .get(command_signature)
            .and_then(|signature| signature.arguments.last())
            .is_some_and(|argument| matches!(argument, md::IndirectArgument::DispatchMesh)),
        _ => false,
    };
    let requested = stage.shader_stage();
    if is_mesh_dispatch {
        if let Some(requested) = requested
            && requested != godray_shader::reflect::ShaderStage::Mesh
        {
            return Err(d3d_error(format!(
                "event {event} has no {} shader stage",
                requested.name()
            )));
        }
        return export_mesh_pipeline_obj(capture, frame, event, out, force);
    }
    let extraction =
        godray_direct3d::windows::mesh_capture(capture, frame, event, validate, requested)
            .map_err(|error| d3d_error(format!("mesh capture: {error}")))?;
    let plan = &extraction.plan;
    let output = godray_frame::dxmesh::vertex_output(plan.stage.output());
    let (export, stage) = match &plan.stage {
        godray_direct3d::windows::MirrorStage::Vertex {
            span, vertex_base, ..
        } => {
            if instance >= plan.instance_count {
                return Err(d3d_error(format!(
                    "event has {} instance(s); pass --instance with a value below {}",
                    plan.instance_count, plan.instance_count
                )));
            }
            let mapping =
                godray_frame::dxmesh::mapping(*span, *vertex_base, 0, plan.instance_count.max(1));
            let (topology, patch_points) = godray_frame::dxmesh::export_topology(plan.topology)
                .map_err(|error| d3d_error(format!("mesh export topology: {error}")))?;
            let mut stream = Vec::new();
            if plan.indexed {
                let width = if plan.index_format16 { 2usize } else { 4usize };
                for ordinal in 0..plan.vertex_count {
                    let start = (plan.first_index as usize + ordinal as usize) * width;
                    let bytes = plan
                        .index_bytes
                        .get(start..start + width)
                        .ok_or_else(|| d3d_error("mesh export index stream is truncated"))?;
                    let raw = if width == 2 {
                        u32::from(u16::from_le_bytes(bytes.try_into().expect("two bytes")))
                    } else {
                        u32::from_le_bytes(bytes.try_into().expect("four bytes"))
                    };
                    let cut = plan.strip_cut != 0
                        && ((width == 2 && raw == 0xffff) || (width == 4 && raw == u32::MAX));
                    stream.push(if cut { u32::MAX } else { raw });
                }
            }
            let draw = godray_frame::vsgeom::VsDraw {
                sub: 0,
                indexed: plan.indexed,
                vertex_count: plan.vertex_count,
                index_count: plan.vertex_count,
                instance_count: plan.instance_count,
                first_vertex: 0,
                first_index: plan.first_index,
                vertex_offset: 0,
                first_instance: 0,
                index: stream,
            };
            let export = godray_frame::vsgeom::decode_export_mesh(
                &output,
                &extraction.bytes,
                &mapping,
                topology,
                plan.strip_cut != 0 && plan.indexed,
                &[draw],
                instance,
                patch_points,
            )
            .map_err(|error| d3d_error(format!("mesh export: {error}")))?;
            (export, "vertex")
        }
        godray_direct3d::windows::MirrorStage::Geometry {
            max_vertices,
            output_topology,
            ticketed,
            capacity,
            data_offset,
            metadata_offset,
            ..
        } => {
            let segment = instance_segment(plan, &extraction.bytes, instance)?;
            let export = godray_frame::dxmesh::decode_geometry_mirror(
                plan.stage.output(),
                segment,
                *max_vertices,
                *ticketed,
                *capacity,
                *data_offset,
                *metadata_offset,
                *output_topology,
            )
            .map_err(|error| d3d_error(format!("geometry shader export: {error}")))?;
            (export, "geometry")
        }
        godray_direct3d::windows::MirrorStage::Domain {
            tessellation,
            data_offset,
            meta_offset,
            meta_stride,
            ..
        } => {
            let segment = instance_segment(plan, &extraction.bytes, instance)?;
            let mode = tess_mode(tessellation)?;
            let geometry = godray_frame::tessgeom::decode_domain_mirror(
                plan.stage.output(),
                segment,
                mode,
                tessellation.patches,
                *data_offset,
                *meta_offset,
                *meta_stride,
                tessellation.capacity,
            )
            .map_err(|error| d3d_error(format!("tessellation export: {error}")))?;
            let export = godray_frame::tessgeom::export_mesh_geometry(
                &geometry,
                output.stride,
                &output.slot,
            )
            .map_err(|error| d3d_error(format!("tessellation export: {error}")))?;
            (export, "tessellation-evaluation")
        }
        godray_direct3d::windows::MirrorStage::Hull {
            patches,
            output_control_points,
            ..
        } => {
            let segment = instance_segment(plan, &extraction.bytes, instance)?;
            let export = godray_frame::vsgeom::decode_export_cage(
                output.stride,
                &output.slot,
                segment,
                *patches,
                *output_control_points,
            )
            .map_err(|error| d3d_error(format!("control cage export: {error}")))?;
            (export, "tessellation-control")
        }
    };
    let text_obj = export.write_obj();
    crate::adapter::io::write_file(out, text_obj.as_bytes(), force)?;
    let bytes = text_obj.len() as u64;
    let mut text = String::new();
    let _ = writeln!(
        text,
        "wrote {} {} obj vertices={} primitives={} instances={} instance={instance} {stage}",
        out.display(),
        crate::adapter::format::bytes(bytes),
        export.position.len(),
        export.primitive.len(),
        plan.instance_count,
    );
    Ok((
        text,
        crate::view::GeometryExportView {
            path: out.display().to_string(),
            bytes,
            vertices: export.position.len(),
            primitives: export.primitive.len(),
            stage: Some(stage.to_owned()),
            instance: Some(instance),
            instances: Some(plan.instance_count),
            ..Default::default()
        },
    ))
}

fn geometry_output(
    capture: &Capture,
    frame: u32,
    event: u32,
    validate: bool,
    instance: u32,
    sub: Option<u32>,
    first: u32,
    count: Option<u32>,
    out: Option<&Path>,
    stage: crate::geometry::ExportStage,
    cage: bool,
    force: bool,
    json: bool,
) -> Result<String, Error> {
    if cage && out.is_none() {
        return Err(Error::UnsupportedQuery(
            "control cage inspection requires --out; pass an OBJ export destination".to_owned(),
        ));
    }
    let effective_stage = if cage {
        crate::geometry::ExportStage::TessellationControl
    } else {
        stage
    };
    let stages = geometry_stages(capture, frame, event);
    if let Some(out) = out {
        let (text, export) = export_obj_text(
            capture,
            frame,
            event,
            validate,
            instance,
            out,
            effective_stage,
            force,
        )?;
        if json {
            let view = crate::view::GeometryView::export(event, export).with_stages(stages);
            return Ok(crate::serde_support::json(&view)?);
        }
        return Ok(format!(
            "{text}{}",
            crate::adapter::query_report::geometry_stages_text(&stages)
        ));
    }
    if is_mesh_dispatch(capture, frame, event) {
        let geometry = mesh_shader_geometry(capture, frame, event, validate)?;
        let mut text = crate::adapter::query_report::mesh_geometry_text(&geometry);
        text.push_str(&crate::adapter::query_report::geometry_stages_text(&stages));
        let view = crate::view::GeometryView::mesh(event, &geometry).with_stages(stages);
        return if json {
            Ok(crate::serde_support::json(&view)?)
        } else {
            Ok(text)
        };
    }
    let mut cache = super::cache::Cache::new(capture);
    let query = query_frame_cached(capture, frame, &BTreeMap::new(), &mut cache);
    let writes = BufferWriteSpans::from_query(&query);
    let position =
        BufferWriteSpans::position(&query, event).ok_or_else(|| Error::MissingEvent {
            path: capture.path.clone(),
            event,
        })?;
    let mut buffers = EventBuffers::new(capture, frame, event, position, &writes);
    let state = d3d12_state(capture, frame, event)?;
    let command = frame_commands(capture, frame)[event as usize - 1];
    let input = geometry_input(capture, event, command, &state, &mut buffers, &mut cache)?;
    buffers.ensure(&input.ranges())?;
    let selection = crate::geometry::Selection {
        instance,
        sub: sub.unwrap_or(0),
        first,
        count,
    };
    let (mut text, mut view) = match sub {
        Some(_) => {
            let geometry = input.decode_with(|id| buffers.data(id).ok(), selection)?;
            (
                crate::adapter::query_report::geometry_text(&geometry),
                crate::view::GeometryView::draw(&geometry),
            )
        }
        None if input.draws.len() == 1 => {
            let geometry = input.decode_with(|id| buffers.data(id).ok(), selection)?;
            (
                crate::adapter::query_report::geometry_text(&geometry),
                crate::view::GeometryView::draw(&geometry),
            )
        }
        None => {
            let list = input.draw_list();
            let mut text = crate::adapter::query_report::geometry_draws_text(&list);
            let mut geometries = Vec::new();
            if let Some(count) = count {
                for sub in 0..input.draws.len() as u32 {
                    let geometry = input.decode_with(
                        |id| buffers.data(id).ok(),
                        crate::geometry::Selection {
                            instance,
                            sub,
                            first,
                            count: Some(count),
                        },
                    )?;
                    text.push_str(&crate::adapter::query_report::geometry_text(&geometry));
                    geometries.push((&geometry).into());
                }
            }
            (
                text,
                crate::view::GeometryView::draw_list(&list, geometries),
            )
        }
    };
    text.push_str(&crate::adapter::query_report::geometry_stages_text(&stages));
    view = view.with_stages(stages);
    if json {
        Ok(crate::serde_support::json(&view)?)
    } else {
        Ok(text)
    }
}

pub fn geometry_json(
    capture: &Capture,
    frame: u32,
    event: u32,
    validate: bool,
    instance: u32,
    sub: Option<u32>,
    first: u32,
    count: Option<u32>,
    out: Option<&Path>,
    stage: crate::geometry::ExportStage,
    cage: bool,
    force: bool,
) -> Result<String, Error> {
    geometry_output(
        capture, frame, event, validate, instance, sub, first, count, out, stage, cage, force, true,
    )
}

pub fn geometry_text(
    capture: &Capture,
    frame: u32,
    event: u32,
    validate: bool,
    instance: u32,
    sub: Option<u32>,
    first: u32,
    count: Option<u32>,
    out: Option<&Path>,
    stage: crate::geometry::ExportStage,
    cage: bool,
    force: bool,
) -> Result<String, Error> {
    geometry_output(
        capture, frame, event, validate, instance, sub, first, count, out, stage, cage, force,
        false,
    )
}

pub fn geometry_issues(capture: &Capture, frame: u32) -> Result<Vec<GeometryIssue>, Error> {
    let mut cache = super::cache::Cache::new(capture);
    let query = query_frame_cached(capture, frame, &BTreeMap::new(), &mut cache);
    geometry_issues_with_query(capture, frame, &query, &mut cache)
}

pub fn geometry_issues_with_query(
    capture: &Capture,
    frame: u32,
    query: &QueryFrame,
    cache: &mut super::cache::Cache,
) -> Result<Vec<GeometryIssue>, Error> {
    let writes = BufferWriteSpans::from_query(query);
    let Some(entry) = capture.frames.get(&frame) else {
        return Ok(Vec::new());
    };
    let commands: Vec<&md::Command> = entry.commands().collect();
    let owners: Vec<u64> = entry
        .command_owners()
        .map(|(_, sequence)| sequence)
        .collect();
    let mut state = D3d12State::new(capture, frame);
    let mut issues = Vec::new();
    for (position, event) in query.events.iter().enumerate() {
        if position == 0 || owners.get(position) != owners.get(position - 1) {
            state.reset_command_list();
        }
        let Some(command) = commands.get(position).copied() else {
            break;
        };
        let kind = event_kind(command);
        if !matches!(
            kind,
            crate::EventKind::Draw
                | crate::EventKind::ExecuteIndirect
                | crate::EventKind::DispatchMesh
        ) {
            state.apply(command);
            continue;
        }
        if is_mesh_dispatch(capture, frame, event.id) {
            if let Some(md::Command::DispatchMesh { x, y, z }) = Some(command)
                && (*x == 0 || *y == 0 || *z == 0)
            {
                issues.push(GeometryIssue {
                    event: event.id,
                    code: "empty-draw",
                    message: format!(
                        "event {} mesh dispatch {} issues no work: {}x{}x{} groups",
                        event.id,
                        crate::adapter::format::quote(&event.label),
                        x,
                        y,
                        z
                    ),
                });
            }
            state.apply(command);
            continue;
        }
        if !matches!(
            kind,
            crate::EventKind::Draw | crate::EventKind::ExecuteIndirect
        ) {
            state.apply(command);
            continue;
        }
        let mut buffers = EventBuffers::static_only(capture, frame, event.id, position, &writes);
        let Ok(input) = geometry_input(capture, event.id, command, &state, &mut buffers, cache)
        else {
            state.apply(command);
            continue;
        };
        if let Some(issue) = empty_draw(event.id, &event.label, &input.draws) {
            issues.push(issue);
        }
        if buffers.ensure(&input.ranges()).is_err() {
            state.apply(command);
            continue;
        }
        for sub in 0..input.draws.len() as u32 {
            let Ok(geometry) = input.decode_with(
                |id| buffers.data(id).ok(),
                crate::geometry::Selection {
                    instance: 0,
                    sub,
                    first: 0,
                    count: None,
                },
            ) else {
                continue;
            };
            let label = if input.draws.len() > 1 {
                format!("{} sub {sub}", event.label)
            } else {
                event.label.clone()
            };
            issues.extend(analysis_issues(event.id, &label, &geometry.analysis));
        }
        state.apply(command);
    }
    Ok(issues)
}

fn d3d12_index_format(code: u32, event: u32) -> Result<crate::geometry::IndexFormat, Error> {
    match code {
        57 | 18 => Ok(crate::geometry::IndexFormat::U16),
        42 | 19 => Ok(crate::geometry::IndexFormat::U32),
        62 | 17 => Ok(crate::geometry::IndexFormat::U8),
        _ => Err(Error::GeometryQuery(
            crate::geometry::Error::UnsupportedIndexType { event, bytes: code },
        )),
    }
}

fn resolve_d3d12_buffer_address(capture: &Capture, address: u64) -> Result<(ObjectId, u64), Error> {
    if address != 0 {
        let mut best: Option<((bool, std::cmp::Reverse<u64>), ObjectId, u64)> = None;
        for (&resource, &base) in &capture.buffer_addresses {
            if base == 0 || address < base {
                continue;
            }
            let Some(entry) = capture.resources.get(&resource) else {
                continue;
            };
            let Some(size) = entry.resource.buffer_size() else {
                continue;
            };
            let offset = address - base;
            let in_range = if size == 0 {
                offset == 0
            } else {
                offset < size
            };
            if !in_range {
                continue;
            }
            let score = (offset == 0, std::cmp::Reverse(offset));
            if best.is_none_or(|(best_score, _, _)| score > best_score) {
                best = Some((score, resource, offset));
            }
        }
        if let Some((_, resource, offset)) = best {
            return Ok((resource, offset));
        }
    }
    Err(d3d_error(format!(
        "Direct3D 12 indirect vertex or index buffer address {address:#x} does not belong to a captured buffer"
    )))
}

#[derive(Clone, Copy)]
enum IndirectField {
    Draw,
    DrawIndexed,
    VertexBuffer { slot: u32 },
    IndexBuffer,
    Skip,
}

struct IndirectFieldLayout {
    field: IndirectField,
    offset: u64,
    size: u64,
}

fn indirect_fields(signature: &md::CommandSignature) -> Result<Vec<IndirectFieldLayout>, Error> {
    let mut offset = 0u64;
    let mut fields = Vec::with_capacity(signature.arguments.len());
    let mut has_draw = false;
    for argument in &signature.arguments {
        let (field, size) = match argument {
            md::IndirectArgument::Draw => {
                has_draw = true;
                (IndirectField::Draw, 16u64)
            }
            md::IndirectArgument::DrawIndexed => {
                has_draw = true;
                (IndirectField::DrawIndexed, 20u64)
            }
            md::IndirectArgument::VertexBuffer { slot } => {
                (IndirectField::VertexBuffer { slot: *slot }, 16u64)
            }
            md::IndirectArgument::IndexBuffer => (IndirectField::IndexBuffer, 16u64),
            md::IndirectArgument::Dispatch => (IndirectField::Skip, 12u64),
            md::IndirectArgument::Constant { count, .. } => (
                IndirectField::Skip,
                u64::from(*count)
                    .checked_mul(4)
                    .ok_or_else(|| d3d_error("Direct3D 12 command signature size overflow"))?,
            ),
            md::IndirectArgument::ConstantBufferView { .. }
            | md::IndirectArgument::ShaderResourceView { .. }
            | md::IndirectArgument::UnorderedAccessView { .. } => (IndirectField::Skip, 8u64),
            md::IndirectArgument::DispatchMesh => (IndirectField::Skip, 12u64),
            md::IndirectArgument::IncrementingConstant { .. } => (IndirectField::Skip, 4u64),
            md::IndirectArgument::DispatchRays => {
                return Err(d3d_error(
                    "Direct3D 12 geometry does not support dispatch-rays command signatures",
                ));
            }
        };
        fields.push(IndirectFieldLayout {
            field,
            offset,
            size,
        });
        offset = offset
            .checked_add(size)
            .ok_or_else(|| d3d_error("Direct3D 12 command signature size overflow"))?;
    }
    if !has_draw {
        return Err(d3d_error("Direct3D 12 command signature issues no draw"));
    }
    Ok(fields)
}

fn indirect_field_bytes<'a>(
    data: &'a [u8],
    record: u64,
    layout: &IndirectFieldLayout,
    buffer: ObjectId,
    sub: u32,
) -> Result<&'a [u8], Error> {
    let start = record
        .checked_add(layout.offset)
        .and_then(|value| usize::try_from(value).ok())
        .ok_or_else(|| d3d_error("Direct3D 12 indirect draw offset overflow"))?;
    let size = usize::try_from(layout.size)
        .map_err(|_| d3d_error("Direct3D 12 indirect draw size overflow"))?;
    let end = start
        .checked_add(size)
        .ok_or_else(|| d3d_error("Direct3D 12 indirect draw offset overflow"))?;
    data.get(start..end).ok_or_else(|| {
        d3d_error(format!(
            "Direct3D 12 indirect draw {sub} reads outside argument buffer {}",
            buffer.raw()
        ))
    })
}

fn le_word(bytes: &[u8], index: usize) -> u32 {
    u32::from_le_bytes(
        bytes[index * 4..index * 4 + 4]
            .try_into()
            .expect("four bytes"),
    )
}

fn le_qword(bytes: &[u8], offset: usize) -> u64 {
    u64::from_le_bytes(bytes[offset..offset + 8].try_into().expect("eight bytes"))
}

fn d3d12_rasterizer_state(desc: &md::RasterizerDesc) -> RasterizerStateReport {
    RasterizerStateReport {
        fill: names::d3d_fill_mode(desc.fill_mode),
        cull: names::d3d_cull_mode(desc.cull_mode),
        front_ccw: desc.front_counter_clockwise,
        depth_bias: f64::from(desc.depth_bias),
        depth_bias_clamp: Some(f64::from(desc.depth_bias_clamp)),
        slope_scaled_depth_bias: Some(f64::from(desc.slope_scaled_depth_bias)),
        depth_clip: Some(desc.depth_clip_enable),
        scissor: None,
        multisample: Some(desc.multisample_enable),
        antialiased_line: Some(desc.antialiased_line_enable),
        forced_samples: desc.forced_sample_count,
        conservative: desc.conservative_raster,
    }
}

fn d3d12_blend_state(desc: &md::BlendDesc, sample_mask: u32) -> BlendStateReport {
    BlendStateReport {
        alpha_to_coverage: desc.alpha_to_coverage_enable,
        independent: Some(desc.independent_blend_enable),
        sample_mask: Some(sample_mask),
        targets: desc
            .render_targets
            .iter()
            .enumerate()
            .map(|(index, target)| BlendTargetReport {
                index: index as u32,
                enabled: target.blend_enable,
                logic_op_enabled: target.logic_op_enable,
                src_color: names::d3d_blend_factor(target.src_blend),
                dst_color: names::d3d_blend_factor(target.dest_blend),
                color_op: names::d3d_blend_op(target.blend_op),
                src_alpha: names::d3d_blend_factor(target.src_blend_alpha),
                dst_alpha: names::d3d_blend_factor(target.dest_blend_alpha),
                alpha_op: names::d3d_blend_op(target.blend_op_alpha),
                write_mask: u64::from(target.render_target_write_mask),
                logic_op: names::d3d_logic_op(target.logic_op),
            })
            .collect(),
    }
}

fn d3d12_depth_stencil_state(desc: &md::DepthStencilDesc) -> DepthStencilStateReport {
    let face = |face: &md::DepthStencilOp| StencilFaceReport {
        fail: names::d3d_stencil_op(face.stencil_fail_op),
        pass: names::d3d_stencil_op(face.stencil_pass_op),
        zfail: names::d3d_stencil_op(face.stencil_depth_fail_op),
        compare: names::d3d_compare_op(face.stencil_func),
    };
    DepthStencilStateReport {
        depth_test: desc.depth_enable,
        depth_write: desc.depth_write_mask != 0,
        depth_compare: names::d3d_compare_op(desc.depth_func),
        depth_bounds_test: None,
        stencil_test: desc.stencil_enable,
        stencil_read_mask: desc.stencil_read_mask,
        stencil_write_mask: desc.stencil_write_mask,
        front: face(&desc.front_face),
        back: face(&desc.back_face),
    }
}

fn d3d12_root_parameter_reports(
    signature: &RootSignatureDesc,
    argument: &dyn Fn(usize) -> Option<RootArgumentValue>,
) -> Vec<RootParameterReport> {
    let mut parameters = Vec::with_capacity(signature.parameters.len());
    for (index, parameter) in signature.parameters.iter().enumerate() {
        let visibility = names::d3d_root_visibility(parameter.visibility);
        let argument = argument(index);
        let (kind, detail) = match &parameter.body {
            RootParameterBody::DescriptorTable { ranges } => {
                let ranges_text = ranges
                    .iter()
                    .map(|range| {
                        format!(
                            "{}:b{}[{}]@{}",
                            names::d3d_range_type(range.range_type),
                            range.base_register,
                            range.count,
                            range.space
                        )
                    })
                    .collect::<Vec<_>>()
                    .join(",");
                let detail = match argument {
                    Some(RootArgumentValue::Table(base)) => format!(
                        "base={}:{} ranges={ranges_text}",
                        crate::adapter::format::reference(base.heap),
                        base.index
                    ),
                    _ => format!("unbound ranges={ranges_text}"),
                };
                ("table", detail)
            }
            RootParameterBody::Constants {
                register,
                space,
                count,
            } => {
                let detail = match argument {
                    Some(RootArgumentValue::Constants(mut words)) => {
                        words.resize(*count as usize, 0);
                        let bytes: Vec<u8> =
                            words.iter().flat_map(|word| word.to_le_bytes()).collect();
                        let hex = bytes
                            .iter()
                            .map(|byte| format!("{byte:02x}"))
                            .collect::<String>();
                        format!(
                            "register=b{} space={} count={count} data={hex}",
                            register, space
                        )
                    }
                    _ => format!(
                        "register=b{} space={} count={count} unbound",
                        register, space
                    ),
                };
                ("constants", detail)
            }
            RootParameterBody::Descriptor {
                kind,
                register,
                space,
            } => {
                let kind_name = match kind {
                    RootDescriptorKind::Cbv => "cbv",
                    RootDescriptorKind::Srv => "srv",
                    RootDescriptorKind::Uav => "uav",
                };
                let detail = match argument {
                    Some(RootArgumentValue::Buffer {
                        kind: argument_kind,
                        resource,
                        offset,
                    }) => format!(
                        "register=b{} space={} kind={} resource={} offset={offset}",
                        register,
                        space,
                        match argument_kind {
                            md::RootBufferViewKind::ConstantBuffer => "cbv",
                            md::RootBufferViewKind::ShaderResource => "srv",
                            md::RootBufferViewKind::UnorderedAccess => "uav",
                        },
                        crate::adapter::format::reference(resource)
                    ),
                    _ => format!("register=b{} space={} unbound", register, space),
                };
                (kind_name, detail)
            }
        };
        parameters.push(RootParameterReport {
            index: index as u32,
            visibility,
            kind: kind.to_owned(),
            detail,
        });
    }
    parameters
}

fn d3d12_push_local_root_parameters(
    report: &mut crate::DrawReport,
    target: &str,
    signature: &RootSignatureDesc,
    argument: &dyn Fn(usize) -> Option<RootArgumentValue>,
) {
    for parameter in d3d12_root_parameter_reports(signature, argument) {
        report.extra.push(format!(
            "local-root-parameter {target} index={} visibility={} kind={} {}",
            parameter.index, parameter.visibility, parameter.kind, parameter.detail
        ));
    }
}

fn d3d12_descriptor_binding(
    stage: &'static str,
    kind: &'static str,
    space: u32,
    register: u32,
    name: &str,
    reference: md::DescriptorRef,
    descriptor: &md::Descriptor,
    label: &str,
    parameter: u32,
) -> BindingReport {
    let base = BindingReport {
        stage,
        kind,
        set: space,
        binding: register,
        name: name.to_owned(),
        resource: None,
        offset: 0,
        size: None,
        detail: Some(format!(
            "{label}={parameter} descriptor={}:{}",
            crate::adapter::format::reference(reference.heap),
            reference.index
        )),
        access: None,
    };
    match descriptor {
        md::Descriptor::ConstantBufferView {
            buffer,
            offset,
            size,
        } => BindingReport {
            resource: *buffer,
            offset: *offset,
            size: Some(u64::from(*size)),
            ..base
        },
        md::Descriptor::ShaderResourceView { resource, desc } => {
            let byte_offset = desc.as_ref().and_then(|desc| match desc.dimension {
                md::SrvDimension::BufferByteOffset {
                    offset,
                    size,
                    structure_byte_stride,
                    flags,
                } => Some((offset, size, structure_byte_stride, flags)),
                _ => None,
            });
            let acceleration = desc.as_ref().and_then(|desc| match &desc.dimension {
                md::SrvDimension::AccelerationStructure {
                    location: Some(location),
                } => Some(*location),
                _ => None,
            });
            let resource = (*resource).or_else(|| acceleration.map(|location| location.resource));
            let offset = byte_offset
                .map_or(0, |(offset, _, _, _)| offset)
                .max(acceleration.map_or(0, |location| location.offset));
            let acceleration_detail = acceleration.map_or_else(String::new, |location| {
                format!(
                    " acceleration={}@{}",
                    crate::adapter::format::reference(location.resource),
                    location.offset
                )
            });
            BindingReport {
                resource,
                offset,
                size: byte_offset.and_then(|(_, size, _, _)| (size != 0).then_some(size)),
                detail: Some(format!(
                    "{} format={}{}{}",
                    base.detail.unwrap_or_default(),
                    desc.as_ref()
                        .map_or_else(|| "-".to_owned(), |desc| names::dxgi_format(desc.format)),
                    byte_offset.map_or_else(String::new, |(_, size, stride, flags)| format!(
                        " byteOffset size={size} stride={stride} flags={flags:#x}"
                    )),
                    acceleration_detail
                )),
                ..base
            }
        }
        md::Descriptor::UnorderedAccessView {
            resource,
            counter_resource,
            desc,
        } => {
            let byte_offset = desc.as_ref().and_then(|desc| match desc.dimension {
                md::UavDimension::BufferByteOffset {
                    offset,
                    size,
                    structure_byte_stride,
                    counter_offset,
                    flags,
                } => Some((offset, size, structure_byte_stride, counter_offset, flags)),
                _ => None,
            });
            BindingReport {
                resource: *resource,
                offset: byte_offset.map_or(0, |(offset, _, _, _, _)| offset),
                size: byte_offset.and_then(|(_, size, _, _, _)| (size != 0).then_some(size)),
                detail: Some(format!(
                    "{} format={} counter={}{}",
                    base.detail.unwrap_or_default(),
                    desc.as_ref()
                        .map_or_else(|| "-".to_owned(), |desc| names::dxgi_format(desc.format)),
                    counter_resource.map_or_else(
                        || "-".to_owned(),
                        crate::adapter::format::reference
                    ),
                    byte_offset.map_or_else(String::new, |(_, size, stride, counter, flags)| {
                        format!(
                            " byteOffset size={size} stride={stride} counterOffset={counter} flags={flags:#x}"
                        )
                    })
                )),
                ..base
            }
        }
        md::Descriptor::Sampler(desc) => BindingReport {
            detail: Some(format!(
                "{} filter={:#x} address={}/{}/{}",
                base.detail.unwrap_or_default(),
                desc.filter,
                desc.address_u,
                desc.address_v,
                desc.address_w
            )),
            ..base
        },
        md::Descriptor::RenderTargetView { resource, .. }
        | md::Descriptor::DepthStencilView { resource, .. }
        | md::Descriptor::SamplerFeedbackUnorderedAccessView { resource, .. } => BindingReport {
            resource: *resource,
            ..base
        },
    }
}

fn d3d12_root_kind_matches(kind: RootDescriptorKind, binding: &str) -> bool {
    matches!(
        (kind, binding),
        (RootDescriptorKind::Cbv, "cbuffer")
            | (RootDescriptorKind::Srv, "srv")
            | (RootDescriptorKind::Uav, "uav")
    )
}

fn d3d12_table_array_targets<'a>(
    state: &'a D3d12State,
    scopes: &[BindingScope<'_>],
    visibility: u32,
    kind: &str,
    range_type: u32,
    space: u32,
    register: u32,
    slots: u32,
) -> Vec<(u32, md::DescriptorRef, &'a md::Descriptor)> {
    for scope in scopes {
        for (index, parameter) in scope.signature.parameters.iter().enumerate() {
            if !parameter.visible_to(visibility) {
                continue;
            }
            let RootParameterBody::DescriptorTable { ranges } = &parameter.body else {
                continue;
            };
            let Some(range) = ranges.iter().find(|range| {
                range.range_type == range_type
                    && range.space == space
                    && register >= range.base_register
                    && register < range.base_register.saturating_add(range.count)
            }) else {
                continue;
            };
            let Some(RootArgumentValue::Table(base)) = (scope.argument)(index) else {
                return Vec::new();
            };
            let Some(offset) = range.offset.checked_add(register - range.base_register) else {
                return Vec::new();
            };
            let Some(base_index) = base.index.checked_add(offset) else {
                return Vec::new();
            };
            let remaining = range.count.saturating_sub(register - range.base_register);
            let requested = if slots == u32::MAX {
                remaining
            } else {
                slots.min(remaining)
            };
            if requested == 0 {
                return Vec::new();
            }
            let end_index = if requested == u32::MAX {
                u32::MAX
            } else {
                base_index.saturating_add(requested - 1)
            };
            let start = md::DescriptorRef {
                heap: base.heap,
                index: base_index,
            };
            let end = md::DescriptorRef {
                heap: base.heap,
                index: end_index,
            };
            let mut targets = Vec::new();
            for (reference, descriptor) in state.descriptors.range(start..=end) {
                let matches = match kind {
                    "srv" | "acceleration-structure" => {
                        matches!(descriptor, md::Descriptor::ShaderResourceView { .. })
                    }
                    "uav" => matches!(descriptor, md::Descriptor::UnorderedAccessView { .. }),
                    "cbuffer" => matches!(descriptor, md::Descriptor::ConstantBufferView { .. }),
                    "sampler" => matches!(descriptor, md::Descriptor::Sampler(_)),
                    _ => false,
                };
                if !matches {
                    continue;
                }
                let element = reference.index - base_index;
                targets.push((register.saturating_add(element), *reference, descriptor));
            }
            return targets;
        }
    }
    Vec::new()
}

pub(crate) fn d3d12_binding_slot(
    state: &D3d12State,
    scopes: &[BindingScope<'_>],
    visibility: u32,
    stage: &'static str,
    kind: &'static str,
    range_type: u32,
    space: u32,
    register: u32,
    name: &str,
) -> Option<BindingReport> {
    for scope in scopes {
        if kind == "sampler"
            && let Some(sampler) = scope.signature.static_samplers.iter().find(|sampler| {
                sampler.register_space == space
                    && sampler.shader_register == register
                    && sampler.visible_to(visibility)
            })
        {
            return Some(BindingReport {
                stage,
                kind,
                set: space,
                binding: register,
                name: name.to_owned(),
                resource: None,
                offset: 0,
                size: None,
                detail: Some(format!(
                    "{} static filter={:#x} address={}/{}/{}",
                    scope.label,
                    sampler.filter,
                    sampler.address_u,
                    sampler.address_v,
                    sampler.address_w
                )),
                access: None,
            });
        }
        for (index, parameter) in scope.signature.parameters.iter().enumerate() {
            if !parameter.visible_to(visibility) {
                continue;
            }
            let parameter_index = index as u32;
            match &parameter.body {
                RootParameterBody::Descriptor {
                    kind: root_kind,
                    register: root_register,
                    space: root_space,
                } if *root_register == register
                    && *root_space == space
                    && d3d12_root_kind_matches(*root_kind, kind) =>
                {
                    return Some(match (scope.argument)(index) {
                        Some(RootArgumentValue::Buffer {
                            kind: argument_kind,
                            resource,
                            offset,
                        }) if matches!(
                            (argument_kind, root_kind),
                            (
                                md::RootBufferViewKind::ConstantBuffer,
                                RootDescriptorKind::Cbv
                            ) | (
                                md::RootBufferViewKind::ShaderResource,
                                RootDescriptorKind::Srv
                            ) | (
                                md::RootBufferViewKind::UnorderedAccess,
                                RootDescriptorKind::Uav
                            )
                        ) =>
                        {
                            BindingReport {
                                stage,
                                kind,
                                set: space,
                                binding: register,
                                name: name.to_owned(),
                                resource: Some(resource),
                                offset,
                                size: None,
                                detail: Some(format!("{}={parameter_index}", scope.label)),
                                access: None,
                            }
                        }
                        _ => BindingReport {
                            stage,
                            kind,
                            set: space,
                            binding: register,
                            name: name.to_owned(),
                            resource: None,
                            offset: 0,
                            size: None,
                            detail: Some(format!("{}={parameter_index} unbound", scope.label)),
                            access: None,
                        },
                    });
                }
                RootParameterBody::Constants {
                    register: root_register,
                    space: root_space,
                    count,
                } if kind == "cbuffer" && *root_register == register && *root_space == space => {
                    let detail = match (scope.argument)(index) {
                        Some(RootArgumentValue::Constants(mut words)) => {
                            words.resize(*count as usize, 0);
                            let bytes: Vec<u8> =
                                words.iter().flat_map(|word| word.to_le_bytes()).collect();
                            let hex = bytes
                                .iter()
                                .map(|byte| format!("{byte:02x}"))
                                .collect::<String>();
                            format!("{}={parameter_index} constants={hex}", scope.label)
                        }
                        _ => format!("{}={parameter_index} unbound", scope.label),
                    };
                    return Some(BindingReport {
                        stage,
                        kind,
                        set: space,
                        binding: register,
                        name: name.to_owned(),
                        resource: None,
                        offset: 0,
                        size: Some(u64::from(*count) * 4),
                        detail: Some(detail),
                        access: None,
                    });
                }
                RootParameterBody::DescriptorTable { ranges } => {
                    let Some(range) = ranges.iter().find(|range| {
                        range.range_type == range_type
                            && range.space == space
                            && register >= range.base_register
                            && register < range.base_register.saturating_add(range.count)
                    }) else {
                        continue;
                    };
                    let Some(offset) = range.offset.checked_add(register - range.base_register)
                    else {
                        continue;
                    };
                    let Some(RootArgumentValue::Table(base)) = (scope.argument)(index) else {
                        return Some(BindingReport {
                            stage,
                            kind,
                            set: space,
                            binding: register,
                            name: name.to_owned(),
                            resource: None,
                            offset: 0,
                            size: None,
                            detail: Some(format!("{}={parameter_index} unbound", scope.label)),
                            access: None,
                        });
                    };
                    let Some(index) = base.index.checked_add(offset) else {
                        continue;
                    };
                    let reference = md::DescriptorRef {
                        heap: base.heap,
                        index,
                    };
                    return Some(match state.descriptor(reference) {
                        Some(descriptor) => d3d12_descriptor_binding(
                            stage,
                            kind,
                            space,
                            register,
                            name,
                            reference,
                            descriptor,
                            scope.label,
                            parameter_index,
                        ),
                        None => BindingReport {
                            stage,
                            kind,
                            set: space,
                            binding: register,
                            name: name.to_owned(),
                            resource: None,
                            offset: 0,
                            size: None,
                            detail: Some(format!(
                                "{}={parameter_index} descriptor={}:{} empty",
                                scope.label,
                                crate::adapter::format::reference(base.heap),
                                index
                            )),
                            access: None,
                        },
                    });
                }
                _ => {}
            }
        }
    }
    None
}

pub(crate) fn d3d12_stage_visibility(stage: ShaderStage) -> u32 {
    match stage {
        ShaderStage::Vertex => 1,
        ShaderStage::TessellationControl => 2,
        ShaderStage::TessellationEvaluation => 3,
        ShaderStage::Geometry => 4,
        ShaderStage::Fragment => 5,
        ShaderStage::Task => 6,
        ShaderStage::Mesh => 7,
        ShaderStage::Compute => 0,
        _ => 0,
    }
}

fn d3d12_add_reflection_bindings_scoped(
    state: &D3d12State,
    scopes: &[BindingScope<'_>],
    stage: &'static str,
    shader_stage: ShaderStage,
    reflection: &Reflection,
    node: Option<&str>,
    access: Option<&godray_shader::access::AccessSet>,
    report: &mut crate::DrawReport,
) {
    let visibility = d3d12_stage_visibility(shader_stage);
    for binding in &reflection.bindings {
        let (kind, range_type) = names::binding_kind(binding.kind);
        let role = |register: u32| {
            access.and_then(|access| {
                super::super::shader_access::binding_access(
                    access,
                    binding.kind,
                    binding.space,
                    register,
                )
            })
        };
        let cbuffer_size = if kind == "cbuffer" {
            reflection
                .constant_buffers
                .iter()
                .find(|buffer| buffer.space == binding.space && buffer.register == binding.register)
                .map(|buffer| u64::from(buffer.layout.size()))
        } else {
            None
        };
        let slots = binding.count.max(1);
        if slots > 64 {
            let count = if binding.count == u32::MAX {
                "unbounded".to_owned()
            } else {
                slots.to_string()
            };
            let mut bound = 0usize;
            let mut internal = Vec::new();
            for (element_register, reference, descriptor) in d3d12_table_array_targets(
                state,
                scopes,
                visibility,
                kind,
                range_type,
                binding.space,
                binding.register,
                slots,
            ) {
                let (resource, offset, size) = heap_descriptor_fields(descriptor);
                let Some(resource) = resource else {
                    continue;
                };
                let access = role(element_register);
                if access == Some(crate::BindingAccess::Unused) {
                    continue;
                }
                bound += 1;
                let element = element_register.saturating_sub(binding.register);
                internal.push(BindingReport {
                    stage,
                    kind,
                    set: binding.space,
                    binding: element_register,
                    name: format!("{}[{element}]", binding.name),
                    resource: Some(resource),
                    offset,
                    size,
                    detail: Some(format!(
                        "descriptor={}:{}",
                        crate::adapter::format::reference(reference.heap),
                        reference.index
                    )),
                    access,
                });
            }
            let mut entry = d3d12_binding_slot(
                state,
                scopes,
                visibility,
                stage,
                kind,
                range_type,
                binding.space,
                binding.register,
                &binding.name,
            )
            .map(|mut entry| {
                let detail = entry.detail.take().unwrap_or_default();
                entry.detail = Some(format!("array={count} {detail} bound={bound}"));
                entry
            })
            .unwrap_or_else(|| BindingReport {
                stage,
                kind,
                set: binding.space,
                binding: binding.register,
                name: binding.name.clone(),
                resource: None,
                offset: 0,
                size: cbuffer_size,
                detail: Some(format!("array={count} bound={bound} unbound")),
                access: None,
            });
            entry.access = role(binding.register);
            if entry.size.is_none() {
                entry.size = cbuffer_size;
            }
            if let Some(node) = node {
                let node = format!("node={}", crate::adapter::format::quote(node));
                entry.detail = Some(match entry.detail.take() {
                    Some(detail) => format!("{detail} {node}"),
                    None => node,
                });
            }
            report.bindings.push(entry);
            report.internal_bindings.extend(internal);
            continue;
        }
        for slot in 0..slots {
            let register = binding.register.saturating_add(slot);
            let name = if slots > 1 {
                format!("{}[{slot}]", binding.name)
            } else {
                binding.name.clone()
            };
            let mut entry = d3d12_binding_slot(
                state,
                scopes,
                visibility,
                stage,
                kind,
                range_type,
                binding.space,
                register,
                &name,
            )
            .unwrap_or_else(|| BindingReport {
                stage,
                kind,
                set: binding.space,
                binding: register,
                name,
                resource: None,
                offset: 0,
                size: None,
                detail: Some("unbound".to_owned()),
                access: None,
            });
            entry.access = role(register);
            if entry.size.is_none() {
                entry.size = cbuffer_size;
            }
            if let Some(node) = node {
                let node = format!("node={}", crate::adapter::format::quote(node));
                entry.detail = Some(match entry.detail.take() {
                    Some(detail) => format!("{detail} {node}"),
                    None => node,
                });
            }
            report.bindings.push(entry);
        }
    }
}

fn bound_heap(
    capture: &Capture,
    state: &D3d12State,
    heap: godray_shader::HeapKind,
) -> Option<ObjectId> {
    let heap_type = match heap {
        godray_shader::HeapKind::Resource => 0,
        godray_shader::HeapKind::Sampler => 1,
    };
    state.heaps.iter().copied().find(|heap| {
        capture
            .descriptor_heaps
            .get(heap)
            .is_some_and(|desc| desc.heap_type == heap_type)
    })
}

fn heap_descriptor_fields(descriptor: &md::Descriptor) -> (Option<ObjectId>, u64, Option<u64>) {
    match descriptor {
        md::Descriptor::ConstantBufferView {
            buffer,
            offset,
            size,
        } => (*buffer, *offset, Some(u64::from(*size))),
        md::Descriptor::ShaderResourceView { resource, desc } => {
            let byte_offset = desc.as_ref().and_then(|desc| match desc.dimension {
                md::SrvDimension::BufferByteOffset { offset, size, .. } => Some((offset, size)),
                _ => None,
            });
            let acceleration = desc.as_ref().and_then(|desc| match &desc.dimension {
                md::SrvDimension::AccelerationStructure {
                    location: Some(location),
                } => Some(*location),
                _ => None,
            });
            (
                (*resource).or_else(|| acceleration.map(|location| location.resource)),
                byte_offset
                    .map_or(0, |(offset, _)| offset)
                    .max(acceleration.map_or(0, |location| location.offset)),
                byte_offset.and_then(|(_, size)| (size != 0).then_some(size)),
            )
        }
        md::Descriptor::UnorderedAccessView { resource, desc, .. } => {
            let byte_offset = desc.as_ref().and_then(|desc| match desc.dimension {
                md::UavDimension::BufferByteOffset { offset, size, .. } => Some((offset, size)),
                _ => None,
            });
            (
                *resource,
                byte_offset.map_or(0, |(offset, _)| offset),
                byte_offset.and_then(|(_, size)| (size != 0).then_some(size)),
            )
        }
        md::Descriptor::SamplerFeedbackUnorderedAccessView { resource, .. } => (*resource, 0, None),
        md::Descriptor::RenderTargetView { resource, .. }
        | md::Descriptor::DepthStencilView { resource, .. } => (*resource, 0, None),
        md::Descriptor::Sampler(_) => (None, 0, None),
    }
}

fn d3d12_add_heap_bindings(
    capture: &Capture,
    state: &D3d12State,
    stage: &'static str,
    bytecode: &[u8],
    access: Option<&godray_shader::access::AccessSet>,
    report: &mut crate::DrawReport,
    cache: &mut super::cache::Cache,
) {
    let bindings = cache.heap_bindings(bytecode);
    for binding in bindings.iter() {
        let (kind, _) = names::binding_kind(binding.kind);
        let role = access
            .and_then(|access| access.heap_access(binding.heap, binding.index))
            .map(crate::BindingAccess::from_shader);
        let (heap_name, bound) = match binding.heap {
            godray_shader::HeapKind::Resource => (
                "ResourceDescriptorHeap",
                bound_heap(capture, state, godray_shader::HeapKind::Resource),
            ),
            godray_shader::HeapKind::Sampler => (
                "SamplerDescriptorHeap",
                bound_heap(capture, state, godray_shader::HeapKind::Sampler),
            ),
        };
        let index_text = binding
            .index
            .map_or_else(|| "dynamic".to_owned(), |index| index.to_string());
        let mut targets: Vec<(Option<u32>, md::DescriptorRef, Option<&md::Descriptor>)> =
            Vec::new();
        let descriptor = bound.zip(binding.index).map(|(heap, index)| {
            let reference = md::DescriptorRef { heap, index };
            (reference, state.descriptor(reference))
        });
        if let Some((reference, descriptor)) = descriptor {
            let matches = descriptor.is_none_or(|descriptor| {
                matches!(
                    (binding.heap, descriptor),
                    (godray_shader::HeapKind::Resource, descriptor)
                        if !matches!(descriptor, md::Descriptor::Sampler(_))
                ) || matches!(
                    (binding.heap, descriptor),
                    (godray_shader::HeapKind::Sampler, md::Descriptor::Sampler(_))
                )
            });
            if matches {
                targets.push((binding.index, reference, descriptor));
            }
        } else if binding.index.is_none()
            && let Some(heap) = bound
        {
            let range = md::DescriptorRef { heap, index: 0 }..=md::DescriptorRef {
                heap,
                index: u32::MAX,
            };
            let mut entries: Vec<(u32, md::DescriptorRef, Option<&md::Descriptor>)> = state
                .descriptors
                .range(range)
                .filter(|(_, descriptor)| match binding.heap {
                    godray_shader::HeapKind::Resource => {
                        !matches!(descriptor, md::Descriptor::Sampler(_))
                    }
                    godray_shader::HeapKind::Sampler => {
                        matches!(descriptor, md::Descriptor::Sampler(_))
                    }
                })
                .map(|(reference, descriptor)| (reference.index, *reference, Some(descriptor)))
                .collect();
            entries.sort_by_key(|(index, _, _)| *index);
            targets.extend(
                entries
                    .into_iter()
                    .map(|(index, reference, descriptor)| (Some(index), reference, descriptor)),
            );
        }
        let use_targets = !targets.is_empty();
        if !use_targets {
            report.bindings.push(BindingReport {
                stage,
                kind,
                set: 0,
                binding: binding.index.unwrap_or(0),
                name: format!("{heap_name}[{index_text}]"),
                resource: None,
                offset: 0,
                size: binding.size.map(u64::from),
                detail: Some(format!("heap={} index={index_text}", binding.heap.name())),
                access: role,
            });
            continue;
        }
        for (index, reference, descriptor) in targets {
            let index_text = index.map_or_else(|| "dynamic".to_owned(), |value| value.to_string());
            let mut detail = format!(
                "heap={} index={index_text} descriptor={}:{}",
                binding.heap.name(),
                crate::adapter::format::reference(reference.heap),
                reference.index
            );
            if let Some(md::Descriptor::Sampler(desc)) = descriptor {
                detail.push_str(&format!(
                    " filter={:#x} address={}/{}/{}",
                    desc.filter, desc.address_u, desc.address_v, desc.address_w
                ));
            }
            let mut entry = BindingReport {
                stage,
                kind,
                set: 0,
                binding: index.unwrap_or(0),
                name: format!("{heap_name}[{index_text}]"),
                resource: None,
                offset: 0,
                size: binding.size.map(u64::from),
                detail: Some(detail),
                access: role,
            };
            if let Some(descriptor) = descriptor {
                let (resource, offset, size) = heap_descriptor_fields(descriptor);
                entry.resource = resource;
                entry.offset = offset;
                if size.is_some() {
                    entry.size = size;
                }
            }
            report.bindings.push(entry);
        }
    }
}

fn d3d12_add_reflection_bindings(
    state: &D3d12State,
    signature: Option<&RootSignatureDesc>,
    arguments: &BTreeMap<u32, RootArgument>,
    stage: &'static str,
    shader_stage: ShaderStage,
    reflection: &Reflection,
    access: Option<&godray_shader::access::AccessSet>,
    report: &mut crate::DrawReport,
) {
    let argument = root_argument_slot(arguments);
    let scopes: Vec<BindingScope<'_>> = signature
        .map(|signature| BindingScope {
            signature,
            argument: &argument,
            label: "root",
        })
        .into_iter()
        .collect();
    d3d12_add_reflection_bindings_scoped(
        state,
        &scopes,
        stage,
        shader_stage,
        reflection,
        None,
        access,
        report,
    );
}

fn state_object_graphics_state(capture: &Capture, state_object: ObjectId) -> bool {
    let mut current = Some(state_object);
    let mut flags = 0u32;
    for _ in 0..16 {
        let Some(id) = current else {
            break;
        };
        let Some(object) = capture.state_objects.get(&id) else {
            break;
        };
        for subobject in &object.desc.subobjects {
            if let md::StateSubobject::StateObjectConfig { flags: value } = subobject {
                flags |= *value;
            }
        }
        current = object.base;
    }
    flags & super::scope::STATE_OBJECT_FLAG_WORK_GRAPHS_USE_GRAPHICS_STATE != 0
}

fn mlir_program_bindings(
    capture: &Capture,
    program_identifier: &md::ProgramIdentifier,
    flags: u32,
    bindings: &[md::MlirProgramBinding],
    state: &D3d12State,
    report: &mut crate::DrawReport,
) {
    let resolved = program_identifier_state(capture, program_identifier, state.state_object).ok();
    if report.state_object.is_none() {
        report.state_object = resolved.as_ref().map(|(object, _)| *object);
    }
    if report.pipeline_kind.is_none() {
        report.pipeline_kind = Some("mlir-program".to_owned());
        report.pipeline_detail = Some(format!(
            "program={} flags={flags:#x} bindings={}",
            resolved
                .as_ref()
                .filter(|(_, name)| !name.is_empty())
                .map_or("-", |(_, name)| name.as_str()),
            bindings.len()
        ));
    }
    for binding in bindings {
        let mut detail = String::new();
        let (kind, resource, offset, size) = match &binding.value {
            md::MlirProgramBindingValue::GpuVirtualAddress(range) => {
                detail.push_str("mlir=gpuVirtualAddress");
                (
                    "uav",
                    Some(range.address.resource),
                    range.address.offset,
                    Some(range.size),
                )
            }
            md::MlirProgramBindingValue::GpuDescriptor(reference) => {
                detail.push_str(&format!(
                    "mlir=gpuDescriptor descriptor={}:{}",
                    crate::adapter::format::reference(reference.heap),
                    reference.index
                ));
                match state.descriptor(*reference) {
                    Some(md::Descriptor::ConstantBufferView {
                        buffer,
                        offset,
                        size,
                    }) => ("cbuffer", *buffer, *offset, Some(u64::from(*size))),
                    Some(md::Descriptor::ShaderResourceView { resource, desc }) => {
                        detail.push_str(&format!(
                            " format={}",
                            desc.as_ref().map_or_else(
                                || "-".to_owned(),
                                |desc| names::dxgi_format(desc.format)
                            )
                        ));
                        let byte_offset = desc.as_ref().and_then(|desc| match desc.dimension {
                            md::SrvDimension::BufferByteOffset {
                                offset,
                                size,
                                structure_byte_stride,
                                flags,
                            } => Some((offset, size, structure_byte_stride, flags)),
                            _ => None,
                        });
                        if let Some((_, size, stride, flags)) = byte_offset {
                            detail.push_str(&format!(
                                " byteOffset size={size} stride={stride} flags={flags:#x}"
                            ));
                        }
                        (
                            "srv",
                            *resource,
                            byte_offset.map_or(0, |(offset, _, _, _)| offset),
                            byte_offset.and_then(|(_, size, _, _)| (size != 0).then_some(size)),
                        )
                    }
                    Some(md::Descriptor::UnorderedAccessView {
                        resource,
                        counter_resource,
                        desc,
                    }) => {
                        detail.push_str(&format!(
                            " format={} counter={}",
                            desc.as_ref().map_or_else(
                                || "-".to_owned(),
                                |desc| names::dxgi_format(desc.format)
                            ),
                            counter_resource
                                .map_or_else(|| "-".to_owned(), crate::adapter::format::reference)
                        ));
                        let byte_offset = desc.as_ref().and_then(|desc| match desc.dimension {
                            md::UavDimension::BufferByteOffset {
                                offset,
                                size,
                                structure_byte_stride,
                                counter_offset,
                                flags,
                            } => Some((offset, size, structure_byte_stride, counter_offset, flags)),
                            _ => None,
                        });
                        if let Some((_, size, stride, counter, flags)) = byte_offset {
                            detail.push_str(&format!(
                                " byteOffset size={size} stride={stride} counterOffset={counter} flags={flags:#x}"
                            ));
                        }
                        (
                            "uav",
                            *resource,
                            byte_offset.map_or(0, |(offset, _, _, _, _)| offset),
                            byte_offset.and_then(|(_, size, _, _, _)| (size != 0).then_some(size)),
                        )
                    }
                    Some(md::Descriptor::Sampler(desc)) => {
                        detail.push_str(&format!(
                            " filter={:#x} address={}/{}/{}",
                            desc.filter, desc.address_u, desc.address_v, desc.address_w
                        ));
                        ("sampler", None, 0, None)
                    }
                    Some(md::Descriptor::RenderTargetView { resource, .. }) => {
                        ("rtv", *resource, 0, None)
                    }
                    Some(md::Descriptor::DepthStencilView { resource, .. }) => {
                        ("dsv", *resource, 0, None)
                    }
                    Some(md::Descriptor::SamplerFeedbackUnorderedAccessView {
                        resource, ..
                    }) => ("uav", *resource, 0, None),
                    None => ("descriptor", None, 0, None),
                }
            }
            md::MlirProgramBindingValue::Cpu(data) => {
                detail.push_str(&format!("mlir=cpu bytes={}", data.len()));
                ("cpu", None, 0, Some(data.len() as u64))
            }
        };
        if binding.flags != 0 {
            detail.push_str(&format!(" flags={:#x}", binding.flags));
        }
        report.bindings.push(BindingReport {
            stage: "compute",
            kind,
            set: 0,
            binding: binding.bind_point_index,
            name: format!("bindPoint{}", binding.bind_point_index),
            resource,
            offset,
            size,
            detail: Some(detail),
            access: None,
        });
    }
}

fn state_object_program_bindings(
    capture: &Capture,
    frame: u32,
    command: &md::Command,
    state: &D3d12State,
    state_object: ObjectId,
    global_signature: Option<Rc<RootSignatureDesc>>,
    cache: &mut super::cache::Cache,
    report: &mut crate::DrawReport,
) -> Result<(), Error> {
    if matches!(state.program, Some(md::SetProgram::MlirProgram { .. })) {
        return Ok(());
    }
    let graph = cache.state_graph(state_object)?;
    if let Some(md::SetProgram::GenericPipeline { program_identifier }) = &state.program {
        let Ok(name) = program_name(capture, state_object, program_identifier) else {
            return Ok(());
        };
        let (declared, _) = generic_program(capture, state_object, &name)?;
        let exports: Vec<_> = if declared.is_empty() {
            graph.exports.values().collect()
        } else {
            declared
                .iter()
                .filter_map(|name| graph.exports.get(name))
                .collect()
        };
        let global_desc = match graph.global_blob.as_deref() {
            Some(blob) => Some(cache.signature_desc(blob)?),
            None => global_signature,
        };
        let graphics = exports.iter().any(|export| {
            matches!(
                export.stage,
                ShaderStage::Vertex
                    | ShaderStage::Fragment
                    | ShaderStage::Geometry
                    | ShaderStage::TessellationControl
                    | ShaderStage::TessellationEvaluation
                    | ShaderStage::Task
                    | ShaderStage::Mesh
            )
        });
        let argument = root_argument_slot(state.arguments(graphics));
        let scopes: Vec<BindingScope<'_>> = global_desc
            .as_deref()
            .map(|signature| BindingScope {
                signature,
                argument: &argument,
                label: "root",
            })
            .into_iter()
            .collect();
        for export in exports {
            if export.reflection.bindings.is_empty() {
                continue;
            }
            d3d12_add_reflection_bindings_scoped(
                state,
                &scopes,
                export.stage.name(),
                export.stage,
                &export.reflection,
                None,
                None,
                report,
            );
        }
        return Ok(());
    }
    if matches!(state.program, Some(md::SetProgram::WorkGraph { .. }))
        && matches!(command, md::Command::DispatchGraph { .. })
    {
        let Some(md::SetProgram::WorkGraph {
            program_identifier,
            node_local_root_arguments_table,
            ..
        }) = &state.program
        else {
            unreachable!("work graph program was checked");
        };
        let program = super::stateobject::work_graph_program_cached(
            capture,
            Some(state_object),
            program_identifier,
            *node_local_root_arguments_table,
            cache,
            &|resources| {
                let mut contents = BTreeMap::new();
                for resource in resources {
                    if let Some(data) = super::constants::table_content(capture, frame, *resource) {
                        contents.insert(*resource, data.to_vec());
                    }
                }
                Ok(contents)
            },
        )?;
        if report.pipeline_kind.is_none() {
            report.pipeline_kind = Some("state-object-workgraph".to_owned());
            report.pipeline_detail = Some(format!(
                "program={} nodes={}",
                program.program_name,
                program.instances.len()
            ));
        }
        let argument = root_argument_slot(if program.uses_graphics_state {
            state.arguments(true)
        } else {
            state.arguments(false)
        });
        let mut base_scopes = Vec::with_capacity(2);
        if let Some(signature) = &program.global_desc {
            base_scopes.push(BindingScope {
                signature,
                argument: &argument,
                label: "root",
            });
        }
        for instance in &program.instances {
            let local_offsets = instance.local_signature.as_ref().map(local_record_offsets);
            let record = instance.local_record.as_deref().unwrap_or(&[]);
            let local_closure = |index: usize| {
                let signature = instance.local_signature.as_ref()?;
                let offsets = local_offsets.as_ref()?;
                local_record_argument(capture, signature, offsets, record, index)
            };
            let mut scopes: Vec<BindingScope<'_>> = base_scopes
                .iter()
                .map(|scope| BindingScope {
                    signature: scope.signature,
                    argument: scope.argument,
                    label: scope.label,
                })
                .collect();
            if let Some(signature) = &instance.local_signature {
                scopes.push(BindingScope {
                    signature,
                    argument: &local_closure,
                    label: "local-root",
                });
                d3d12_push_local_root_parameters(
                    report,
                    &format!("node={}", crate::adapter::format::quote(&instance.label)),
                    signature,
                    &local_closure,
                );
            }
            if !instance.export.reflection.bindings.is_empty() {
                d3d12_add_reflection_bindings_scoped(
                    state,
                    &scopes,
                    instance.export.stage.name(),
                    instance.export.stage,
                    &instance.export.reflection,
                    Some(&instance.label),
                    None,
                    report,
                );
            }
        }
        return Ok(());
    }
    if matches!(
        state.program,
        Some(md::SetProgram::RaytracingPipeline { .. })
    ) || matches!(command, md::Command::DispatchRays { .. })
        || capture
            .state_objects
            .get(&state_object)
            .is_some_and(|object| object.desc.object_type == 3)
    {
        if report.pipeline_kind.is_none() {
            report.pipeline_kind = Some("state-object-raytracing".to_owned());
            report.pipeline_detail = Some(format!("exports={}", graph.exports.len()));
        }
        let global_desc = match graph.global_blob.as_deref() {
            Some(blob) => Some(cache.signature_desc(blob)?),
            None => global_signature,
        };
        let argument = root_argument_slot(state.arguments(false));
        let global_scope = global_desc.as_deref().map(|signature| BindingScope {
            signature,
            argument: &argument,
            label: "root",
        });
        let mut identifiers = BTreeMap::new();
        for ((owner, kind, name), data) in &capture.state_object_identifiers {
            if *owner == state_object && *kind == md::IdentifierKind::Shader {
                identifiers.insert(data.clone(), name.clone());
            }
        }
        let (ray_record, hit_records, miss_records, callable_records) = match command {
            md::Command::DispatchRays { desc } => (
                super::constants::decode_ray_record(
                    capture,
                    frame,
                    desc.ray_generation.as_ref(),
                    &identifiers,
                ),
                super::constants::decode_ray_table(
                    capture,
                    frame,
                    desc.hit_group.as_ref(),
                    &identifiers,
                ),
                super::constants::decode_ray_table(
                    capture,
                    frame,
                    desc.miss.as_ref(),
                    &identifiers,
                ),
                super::constants::decode_ray_table(
                    capture,
                    frame,
                    desc.callable.as_ref(),
                    &identifiers,
                ),
            ),
            _ => (None, Vec::new(), Vec::new(), Vec::new()),
        };
        let mut local_records: Vec<&super::constants::RayRecord> = Vec::new();
        if let Some(record) = &ray_record {
            local_records.push(record);
        }
        local_records.extend(hit_records.iter());
        local_records.extend(miss_records.iter());
        local_records.extend(callable_records.iter());
        let mut emitted = BTreeSet::new();
        let mut record_shaders = Vec::new();
        for record in local_records {
            for shader in graph.record_shaders(&record.export) {
                if emitted.insert(shader.clone()) {
                    record_shaders.push((record, shader));
                }
            }
        }
        if record_shaders.is_empty() {
            let scopes: Vec<BindingScope<'_>> = global_scope.into_iter().collect();
            for export in graph.exports.values() {
                if export.reflection.bindings.is_empty() {
                    continue;
                }
                d3d12_add_reflection_bindings_scoped(
                    state,
                    &scopes,
                    export.stage.name(),
                    export.stage,
                    &export.reflection,
                    None,
                    None,
                    report,
                );
            }
            return Ok(());
        }
        for (record, shader) in record_shaders {
            let Some(export) = graph
                .exports
                .get(&shader)
                .or_else(|| graph.exports.get(&record.export))
            else {
                continue;
            };
            let local_blob = graph
                .export_signature
                .get(&shader)
                .or_else(|| graph.export_signature.get(&record.export))
                .or_else(|| graph.export_default_signature.first().map(|(_, blob)| blob));
            let local_desc = local_blob
                .map(|blob| cache.signature_desc(blob))
                .transpose()?;
            let mut scopes: Vec<BindingScope<'_>> = Vec::with_capacity(2);
            if let Some(scope) = &global_scope {
                scopes.push(BindingScope {
                    signature: scope.signature,
                    argument: scope.argument,
                    label: scope.label,
                });
            }
            let local_offsets = local_desc.as_deref().map(local_record_offsets);
            let local_closure = |index: usize| {
                let signature = local_desc.as_deref()?;
                let offsets = local_offsets.as_ref()?;
                local_record_argument(capture, signature, offsets, &record.arguments, index)
            };
            if let Some(signature) = local_desc.as_deref() {
                scopes.push(BindingScope {
                    signature,
                    argument: &local_closure,
                    label: "local-root",
                });
                d3d12_push_local_root_parameters(
                    report,
                    &format!("export={}", crate::adapter::format::quote(&shader)),
                    signature,
                    &local_closure,
                );
            }
            if !export.reflection.bindings.is_empty() {
                d3d12_add_reflection_bindings_scoped(
                    state,
                    &scopes,
                    export.stage.name(),
                    export.stage,
                    &export.reflection,
                    None,
                    None,
                    report,
                );
            }
        }
    }
    Ok(())
}

fn geometry_input(
    capture: &Capture,
    event: u32,
    command: &md::Command,
    state: &D3d12State,
    buffers: &mut EventBuffers<'_>,
    cache: &mut super::cache::Cache,
) -> Result<crate::geometry::Input, Error> {
    let program_graphics = if state.pipeline.is_none() {
        super::stateobject::resolve_generic_program_cached(capture, state, cache)?
    } else {
        None
    };
    let topology = state
        .topology
        .and_then(crate::geometry::Topology::from_direct3d)
        .or_else(|| {
            let graphics = capture.pipelines.get(&state.pipeline?)?.graphics()?;
            crate::geometry::Topology::from_direct3d_type(graphics.primitive_topology_type)
        })
        .or_else(|| {
            program_graphics
                .as_ref()
                .and_then(|graphics| graphics.primitive_topology)
                .and_then(crate::geometry::Topology::from_direct3d_type)
        });
    let (input_layout, strip_cut_value) = if let Some(pipeline_id) = state.pipeline {
        let Some(graphics) = capture
            .pipelines
            .get(&pipeline_id)
            .and_then(md::PipelineDesc::graphics)
        else {
            return Err(d3d_error(format!("event {event} has no graphics pipeline")));
        };
        (graphics.input_layout, graphics.ib_strip_cut_value)
    } else if let Some(graphics) = program_graphics.as_ref() {
        (
            graphics.input_layout.as_slice(),
            graphics.ib_strip_cut_value,
        )
    } else if state.state_object.is_some() {
        return Err(d3d_error(format!(
            "geometry cannot resolve Direct3D 12 state object event {event} without a bound generic program"
        )));
    } else {
        return Err(d3d_error(format!("event {event} has no graphics pipeline")));
    };
    let mut next_offset: BTreeMap<u32, u32> = BTreeMap::new();
    let mut attributes = Vec::with_capacity(input_layout.len());
    for (location, element) in input_layout.iter().enumerate() {
        let format = PixelFormat::from_dxgi_code(element.format).ok_or_else(|| {
            d3d_error(format!(
                "vertex attribute {location} uses Direct3D 12 format 0x{:x}, which geometry cannot decode",
                element.format
            ))
        })?;
        let offset = if element.aligned_byte_offset == u32::MAX {
            *next_offset.entry(element.input_slot).or_insert(0)
        } else {
            element.aligned_byte_offset
        };
        let end = offset
            .checked_add(format.block().bytes)
            .ok_or_else(|| d3d_error("Direct3D 12 input layout offset overflow"))?;
        next_offset.insert(element.input_slot, end);
        attributes.push(crate::geometry::Attribute {
            location: location as u32,
            binding: element.input_slot,
            offset: u64::from(offset),
            format,
        });
    }
    let binding_for =
        |slot: u32, resource: ObjectId, offset: u64, stride: u32| crate::geometry::Binding {
            binding: slot,
            buffer: resource,
            offset,
            stride: u64::from(stride),
            per_instance: input_layout
                .iter()
                .any(|element| element.input_slot == slot && element.input_slot_class == 1),
            divisor: input_layout
                .iter()
                .filter(|element| element.input_slot == slot)
                .map(|element| element.instance_data_step_rate.max(1))
                .max()
                .unwrap_or(1),
        };
    let bindings: Vec<crate::geometry::Binding> = state
        .vertex_buffers
        .iter()
        .map(|(slot, view)| binding_for(*slot, view.resource, view.offset, view.stride))
        .collect();
    let restart = if strip_cut_value != 0 {
        Some(if strip_cut_value == 1 {
            0xffff
        } else {
            0xffff_ffff
        })
    } else {
        None
    };
    let mut draw_states: BTreeMap<u32, crate::geometry::DrawState> = BTreeMap::new();
    let (indexed, draws, indirect, index) = match command {
        md::Command::DrawInstanced { .. } => (
            false,
            vec![direct_draw_parameters(command).expect("draw parameters")],
            false,
            None,
        ),
        md::Command::DrawIndexedInstanced { .. } => {
            let view = state.index_buffer.ok_or(Error::GeometryQuery(
                crate::geometry::Error::MissingIndexBuffer { event },
            ))?;
            let format = d3d12_index_format(view.format, event)?;
            (
                true,
                vec![direct_draw_parameters(command).expect("draw parameters")],
                false,
                Some(crate::geometry::IndexBinding {
                    buffer: view.resource,
                    offset: view.offset,
                    format,
                }),
            )
        }
        md::Command::ExecuteIndirect {
            command_signature,
            max_command_count,
            argument_buffer,
            argument_buffer_offset,
            count_buffer,
            count_buffer_offset,
        } => {
            let signature = capture
                .command_signatures
                .get(command_signature)
                .ok_or_else(|| {
                    d3d_error(format!(
                        "Direct3D 12 command signature {} is missing",
                        command_signature.raw()
                    ))
                })?;
            let fields = indirect_fields(signature)?;
            let stride = u64::from(signature.byte_stride);
            if stride == 0 {
                return Err(d3d_error(
                    "Direct3D 12 command signature has zero byte stride",
                ));
            }
            let effective_count = if let Some(count_id) = count_buffer {
                buffers.ensure(&[*count_id])?;
                let data = buffers.data(*count_id)?;
                let start = usize::try_from(*count_buffer_offset)
                    .map_err(|_| d3d_error("Direct3D 12 indirect count offset overflow"))?;
                let end = start
                    .checked_add(4)
                    .ok_or_else(|| d3d_error("Direct3D 12 indirect count offset overflow"))?;
                let bytes = data.get(start..end).ok_or_else(|| {
                    d3d_error(format!(
                        "Direct3D 12 count buffer {} at offset {} is too small",
                        count_id.raw(),
                        count_buffer_offset
                    ))
                })?;
                let count = u32::from_le_bytes(bytes.try_into().expect("four bytes"));
                count.min(*max_command_count)
            } else {
                *max_command_count
            };
            buffers.ensure(&[*argument_buffer])?;
            let data = buffers.data(*argument_buffer)?;
            let mut current_bindings: BTreeMap<u32, crate::geometry::Binding> = bindings
                .iter()
                .map(|binding| (binding.binding, *binding))
                .collect();
            let mut current_index = state
                .index_buffer
                .map(|view| (view.resource, view.offset, view.format));
            let mut draws = Vec::new();
            for sub in 0..effective_count {
                let record = argument_buffer_offset
                    .checked_add(u64::from(sub) * stride)
                    .ok_or_else(|| d3d_error("Direct3D 12 indirect draw offset overflow"))?;
                for layout in &fields {
                    let bytes = indirect_field_bytes(data, record, layout, *argument_buffer, sub)?;
                    match layout.field {
                        IndirectField::Draw => {
                            let mut parameters = DrawParameters::direct(
                                le_word(bytes, 0),
                                0,
                                le_word(bytes, 1),
                                le_word(bytes, 2),
                                0,
                                0,
                                le_word(bytes, 3),
                            );
                            let draw_sub = draws.len() as u32;
                            parameters.sub = draw_sub;
                            draws.push(parameters);
                            draw_states.insert(
                                draw_sub,
                                crate::geometry::DrawState {
                                    indexed: false,
                                    attributes: None,
                                    bindings: current_bindings.values().copied().collect(),
                                    index: None,
                                    restart: None,
                                    topology,
                                },
                            );
                        }
                        IndirectField::DrawIndexed => {
                            let mut parameters = DrawParameters::direct(
                                0,
                                le_word(bytes, 0),
                                le_word(bytes, 1),
                                0,
                                le_word(bytes, 2),
                                le_word(bytes, 3) as i32,
                                le_word(bytes, 4),
                            );
                            let draw_sub = draws.len() as u32;
                            parameters.sub = draw_sub;
                            draws.push(parameters);
                            let index = match &current_index {
                                Some((resource, offset, format)) => {
                                    Some(crate::geometry::IndexBinding {
                                        buffer: *resource,
                                        offset: *offset,
                                        format: d3d12_index_format(*format, event)?,
                                    })
                                }
                                None => None,
                            };
                            draw_states.insert(
                                draw_sub,
                                crate::geometry::DrawState {
                                    indexed: true,
                                    attributes: None,
                                    bindings: current_bindings.values().copied().collect(),
                                    index,
                                    restart,
                                    topology,
                                },
                            );
                        }
                        IndirectField::VertexBuffer { slot } => {
                            let location = le_qword(bytes, 0);
                            let stride = le_word(bytes, 3);
                            let (resource, offset) =
                                resolve_d3d12_buffer_address(capture, location)?;
                            current_bindings
                                .insert(slot, binding_for(slot, resource, offset, stride));
                        }
                        IndirectField::IndexBuffer => {
                            let location = le_qword(bytes, 0);
                            let format = le_word(bytes, 3);
                            let (resource, offset) =
                                resolve_d3d12_buffer_address(capture, location)?;
                            current_index = Some((resource, offset, format));
                        }
                        IndirectField::Skip => {}
                    }
                }
            }
            (
                draw_states.values().any(|state| state.indexed),
                draws,
                true,
                None,
            )
        }
        _ => {
            return Err(d3d_error(format!("event {event} is not a draw")));
        }
    };
    Ok(crate::geometry::Input {
        event,
        label: crate::adapter::direct3d::command_description(command),
        indexed,
        indirect,
        draws,
        attributes,
        bindings,
        index,
        restart,
        topology,
        draw_states,
    })
}

fn d3d12_state(capture: &Capture, frame: u32, event: u32) -> Result<D3d12State, Error> {
    D3d12State::state_at(capture, frame, event)
}

pub fn overdraw_target_candidates(
    capture: &Capture,
    frame: u32,
    events: &[u32],
) -> Vec<Vec<ObjectId>> {
    let mut result = vec![Vec::new(); events.len()];
    let mut by_event: BTreeMap<u32, Vec<usize>> = BTreeMap::new();
    for (index, event) in events.iter().copied().enumerate() {
        by_event.entry(event).or_default().push(index);
    }
    let Some(entry) = capture.frames.get(&frame) else {
        return result;
    };
    let mut state = D3d12State::new(capture, frame);
    let owners: Vec<u64> = entry
        .command_owners()
        .map(|(_, sequence)| sequence)
        .collect();
    for (index, command) in entry.commands().enumerate() {
        if index == 0 || owners.get(index) != owners.get(index - 1) {
            state.reset_command_list();
        }
        let event = index as u32 + 1;
        if let Some(indices) = by_event.get(&event) {
            let mut candidates = Vec::new();
            for target in &state.render_targets {
                if let Some(resource) = state
                    .descriptor(*target)
                    .and_then(super::model::descriptor_resource_id)
                {
                    candidates.push(resource);
                }
            }
            if let Some(depth) = state.depth_stencil
                && let Some(resource) = state
                    .descriptor(depth)
                    .and_then(super::model::descriptor_resource_id)
            {
                candidates.push(resource);
            }
            for &index in indices {
                result[index] = candidates.clone();
            }
        }
        state.apply(command);
    }
    result
}

pub fn draw_report(capture: &Capture, frame: u32, event: u32) -> Result<crate::DrawReport, Error> {
    let state = d3d12_state(capture, frame, event)?;
    let command = frame_commands(capture, frame)[event as usize - 1];
    let mut cache = super::cache::Cache::new(capture);
    draw_report_with_state(capture, frame, event, command, &state, &mut cache)
}

pub(crate) fn draw_report_with_state(
    capture: &Capture,
    frame: u32,
    event: u32,
    command: &md::Command,
    state: &D3d12State,
    cache: &mut super::cache::Cache,
) -> Result<crate::DrawReport, Error> {
    let mut report = crate::DrawReport::new(
        frame,
        event,
        crate::adapter::direct3d::command_description(command),
    );
    report.pipeline = state.pipeline;
    if let Some(id) = state.pipeline
        && let Some(desc) = capture.pipelines.get(&id)
    {
        match desc {
            md::PipelineDesc::Graphics(graphics) => {
                let root = graphics
                    .root_signature
                    .map_or_else(|| "none".to_owned(), crate::adapter::format::reference);
                report.pipeline_kind = Some("pipeline-graphics".to_owned());
                report.pipeline_detail = Some(format!(
                    "vs={} ps={} ds={} hs={} gs={} root={root} topology={} fill={} cull={} depth={}/{}/{} blend={} samples={}x{} rtvs={} dsv={:#x} inputs={} flags={:#x} nodeMask={}{}",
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
                    graphics
                        .blend_state
                        .render_targets
                        .iter()
                        .filter(|target| target.blend_enable)
                        .count(),
                    graphics.sample_count,
                    graphics.sample_quality,
                    graphics.num_render_targets,
                    graphics.dsv_format,
                    graphics.input_layout.len(),
                    graphics.flags,
                    graphics.node_mask,
                    if graphics.flags == 0 {
                        String::new()
                    } else {
                        format!(
                            " flagNames={}",
                            md::names::pipeline_state_flags(graphics.flags)
                        )
                    }
                ));
                report.rasterizer = Some(d3d12_rasterizer_state(&graphics.rasterizer_state));
                report.blend = Some(d3d12_blend_state(
                    &graphics.blend_state,
                    graphics.sample_mask,
                ));
                report.depth_stencil =
                    Some(d3d12_depth_stencil_state(&graphics.depth_stencil_state));
                super::vertex_input_lines(&graphics.input_layout, &mut report.extra);
            }
            md::PipelineDesc::Compute(compute) => {
                let root = compute
                    .root_signature
                    .map_or_else(|| "none".to_owned(), crate::adapter::format::reference);
                report.pipeline_kind = Some("pipeline-compute".to_owned());
                report.pipeline_detail = Some(format!(
                    "cs={} root={root} flags={:#x} nodeMask={}{}",
                    compute.cs.len(),
                    compute.flags,
                    compute.node_mask,
                    if compute.flags == 0 {
                        String::new()
                    } else {
                        format!(
                            " flagNames={}",
                            md::names::pipeline_state_flags(compute.flags)
                        )
                    }
                ));
            }
            md::PipelineDesc::Stream(stream) => {
                let mut stages = Vec::new();
                let mut flags = 0u32;
                for subobject in &stream.subobjects {
                    match subobject {
                        md::PipelineSubobject::Flags(value) => flags |= *value,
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
                        _ => {}
                    }
                }
                report.pipeline_kind = Some("pipeline-stream".to_owned());
                report.pipeline_detail = Some(format!(
                    "{}{}",
                    stages.join(" "),
                    if flags == 0 {
                        String::new()
                    } else {
                        format!(
                            " flags={flags:#x} flagNames={}",
                            md::names::pipeline_state_flags(flags)
                        )
                    }
                ));
                if let Some(graphics) = desc.graphics() {
                    report.rasterizer = Some(d3d12_rasterizer_state(&graphics.rasterizer_state));
                    report.blend = Some(d3d12_blend_state(
                        &graphics.blend_state,
                        graphics.sample_mask,
                    ));
                    report.depth_stencil =
                        Some(d3d12_depth_stencil_state(&graphics.depth_stencil_state));
                    super::vertex_input_lines(graphics.input_layout, &mut report.extra);
                }
            }
        }
    }
    report.state_object = state.state_object;
    if let Some(md::SetProgram::MlirProgram {
        program_identifier,
        flags,
    }) = &state.program
        && let md::Command::DispatchGraph {
            input: md::DispatchGraphInput::MlirProgram(bindings),
        } = command
    {
        mlir_program_bindings(
            capture,
            program_identifier,
            *flags,
            bindings,
            state,
            &mut report,
        );
    }
    let program = if state.pipeline.is_none() {
        super::stateobject::resolve_generic_program_cached(capture, state, cache)?
    } else {
        None
    };
    if let Some(graphics) = program.as_deref() {
        let render_targets = graphics
            .render_targets
            .map_or(0, |(num_render_targets, _)| num_render_targets);
        let blend_count = graphics.blend.as_ref().map_or(0, |blend| {
            blend
                .render_targets
                .iter()
                .filter(|target| target.blend_enable)
                .count()
        });
        let (depth_enable, depth_write_mask, depth_func) = graphics
            .depth_stencil
            .as_ref()
            .map_or((false, 0, 0), |state| {
                (state.depth_enable, state.depth_write_mask, state.depth_func)
            });
        let (fill, cull) = graphics.rasterizer.as_ref().map_or((0, 0), |rasterizer| {
            (rasterizer.fill_mode, rasterizer.cull_mode)
        });
        let (sample_count, sample_quality) = graphics.sample_desc.unwrap_or((1, 0));
        report.pipeline_kind = Some("state-object-program".to_owned());
        report.pipeline_detail = Some(format!(
            "program={} topology={} fill={fill} cull={cull} depth={}/{depth_write_mask}/{depth_func} blend={blend_count} samples={sample_count}x{sample_quality} rtvs={render_targets} dsv={:#x} inputs={} sampleMask={:#x}",
            graphics.program_name,
            graphics.primitive_topology.unwrap_or(0),
            u8::from(depth_enable),
            graphics.depth_stencil_format.unwrap_or(0),
            graphics.input_layout.len(),
            graphics.sample_mask.unwrap_or(0)
        ));
        if let Some(rasterizer) = &graphics.rasterizer {
            report.rasterizer = Some(d3d12_rasterizer_state(rasterizer));
        }
        if let Some(blend) = &graphics.blend {
            report.blend = Some(d3d12_blend_state(
                blend,
                graphics.sample_mask.unwrap_or(u32::MAX),
            ));
        }
        if let Some(depth) = &graphics.depth_stencil {
            report.depth_stencil = Some(d3d12_depth_stencil_state(depth));
        }
        super::vertex_input_lines(&graphics.input_layout, &mut report.extra);
    }
    report.facts.push(format!(
        "graphics-root {} compute-root {}",
        state
            .graphics_root
            .map_or_else(|| "none".to_owned(), crate::adapter::format::reference),
        state
            .compute_root
            .map_or_else(|| "none".to_owned(), crate::adapter::format::reference)
    ));
    let heap_list: Vec<String> = state
        .heaps
        .iter()
        .map(|heap| crate::adapter::format::reference(*heap))
        .collect();
    report
        .facts
        .push(format!("descriptor-heaps {}", heap_list.join(",")));
    let state_descriptor_text = |reference: md::DescriptorRef| match state
        .descriptor(reference)
        .and_then(descriptor_resource_id)
    {
        Some(resource) => format!(
            "{}:{}(resource {})",
            crate::adapter::format::reference(reference.heap),
            reference.index,
            crate::adapter::format::reference(resource)
        ),
        None => format!(
            "{}:{}",
            crate::adapter::format::reference(reference.heap),
            reference.index
        ),
    };
    report.render_targets = state
        .render_targets
        .iter()
        .map(|target| AttachmentReport {
            label: state_descriptor_text(*target),
            resource: state.descriptor(*target).and_then(descriptor_resource_id),
        })
        .collect();
    report.depth = state.depth_stencil.map(|target| AttachmentReport {
        label: state_descriptor_text(target),
        resource: state.descriptor(target).and_then(descriptor_resource_id),
    });
    report.topology = state.topology;
    report.viewports = state.viewports.len();
    report.scissors = state.scissors.len();
    report.stencil_ref = state.stencil_ref;
    report.blend_factor = state.blend_factor;
    report.viewport_rects = state
        .viewports
        .iter()
        .map(|viewport| ViewportStateReport {
            x: f64::from(viewport.top_left_x),
            y: f64::from(viewport.top_left_y),
            width: f64::from(viewport.width),
            height: f64::from(viewport.height),
            min_depth: f64::from(viewport.min_depth),
            max_depth: f64::from(viewport.max_depth),
        })
        .collect();
    report.scissor_rects = state
        .scissors
        .iter()
        .map(|rect| ScissorStateReport {
            left: rect.left,
            top: rect.top,
            right: rect.right,
            bottom: rect.bottom,
        })
        .collect();
    let graphics = command_graphics_state(capture, state, command);
    let root_signature = state
        .root_signature_blob(capture, graphics)
        .and_then(|blob| cache.root_signature(blob));
    let arguments = command_root_arguments(capture, frame, command, state, graphics);
    let root_argument = root_argument_slot(&arguments);
    if let Some(signature) = &root_signature {
        report
            .root_parameters
            .extend(d3d12_root_parameter_reports(signature, &root_argument));
    }
    if let Some(pipeline_id) = state.pipeline
        && let Some(pipeline) = capture.pipelines.get(&pipeline_id)
    {
        for (shader_stage, stage, _visibility, bytecode) in
            super::constants::stage_for_pipeline(pipeline)
        {
            let Ok(Some(reflection)) = cache.reflection(bytecode, shader_stage) else {
                continue;
            };
            let access = cache.access(bytecode);
            d3d12_add_reflection_bindings(
                state,
                root_signature.as_deref(),
                &arguments,
                stage,
                shader_stage,
                &reflection,
                access.as_deref(),
                &mut report,
            );
            d3d12_add_heap_bindings(
                capture,
                state,
                stage,
                bytecode,
                access.as_deref(),
                &mut report,
                cache,
            );
        }
    }
    if let Some(graphics) = program.as_deref() {
        for (shader_stage, stage, bytecode) in &graphics.stages {
            let Ok(Some(reflection)) = cache.reflection(bytecode, *shader_stage) else {
                continue;
            };
            let access = cache.access(bytecode);
            d3d12_add_reflection_bindings(
                state,
                root_signature.as_deref(),
                &arguments,
                stage,
                *shader_stage,
                &reflection,
                access.as_deref(),
                &mut report,
            );
            d3d12_add_heap_bindings(
                capture,
                state,
                stage,
                bytecode,
                access.as_deref(),
                &mut report,
                cache,
            );
        }
    }
    if state.pipeline.is_none() {
        let state_object = state.state_object.or_else(|| match &state.program {
            Some(
                md::SetProgram::GenericPipeline { program_identifier }
                | md::SetProgram::RaytracingPipeline { program_identifier }
                | md::SetProgram::WorkGraph {
                    program_identifier, ..
                }
                | md::SetProgram::MlirProgram {
                    program_identifier, ..
                },
            ) => program_identifier_state(capture, program_identifier, None)
                .ok()
                .map(|(object, _)| object),
            _ => None,
        });
        if let Some(state_object) = state_object {
            state_object_program_bindings(
                capture,
                frame,
                command,
                state,
                state_object,
                root_signature.clone(),
                cache,
                &mut report,
            )?;
        }
    }
    report.index_buffer = state.index_buffer.map(|buffer| IndexStream {
        resource: buffer.resource,
        offset: buffer.offset,
        format: buffer.format,
    });
    for (slot, view) in &state.vertex_buffers {
        report.vertex_buffers.push(VertexStream {
            binding: *slot,
            resource: view.resource,
            offset: view.offset,
            size: Some(u64::from(view.size)),
            stride: u64::from(view.stride),
        });
    }
    let (accesses, _) = event_accesses(capture, frame, command, state, None, cache);
    let mut unique: BTreeSet<u32> = accesses
        .iter()
        .map(|(resource, _)| resource.raw())
        .collect();
    unique.extend(
        crate::adapter::direct3d::command_resources(capture, frame, command)
            .into_iter()
            .map(|resource| resource.raw()),
    );
    report.resources = unique.into_iter().map(ObjectId::from_raw).collect();
    Ok(report)
}

pub fn draw_text(capture: &Capture, frame: u32, event: u32) -> Result<String, Error> {
    let report = draw_report(capture, frame, event)?;
    Ok(crate::adapter::query_report::draw_text(&report))
}

struct ShaderEntry<'a> {
    file_stem: String,
    owner: String,
    stage: &'static str,
    bytes: &'a [u8],
    detail: String,
}

fn push_shader<'a>(
    entries: &mut Vec<ShaderEntry<'a>>,
    id: ObjectId,
    stage: &'static str,
    bytes: &'a [u8],
) {
    if !bytes.is_empty() {
        entries.push(ShaderEntry {
            file_stem: format!("pipeline-{}-{stage}", id.raw()),
            owner: format!("pipeline:{}", id.raw()),
            stage,
            bytes,
            detail: "-".to_owned(),
        });
    }
}

fn shader_entries(capture: &Capture) -> Vec<ShaderEntry<'_>> {
    let mut entries = Vec::new();
    for (id, pipeline) in &capture.pipelines {
        match pipeline {
            md::PipelineDesc::Graphics(graphics) => {
                push_shader(&mut entries, *id, "vs", &graphics.vs);
                push_shader(&mut entries, *id, "ps", &graphics.ps);
                push_shader(&mut entries, *id, "ds", &graphics.ds);
                push_shader(&mut entries, *id, "hs", &graphics.hs);
                push_shader(&mut entries, *id, "gs", &graphics.gs);
            }
            md::PipelineDesc::Compute(compute) => {
                push_shader(&mut entries, *id, "cs", &compute.cs);
            }
            md::PipelineDesc::Stream(stream) => {
                for subobject in &stream.subobjects {
                    match subobject {
                        md::PipelineSubobject::VertexShader(bytes) => {
                            push_shader(&mut entries, *id, "vs", bytes);
                        }
                        md::PipelineSubobject::PixelShader(bytes) => {
                            push_shader(&mut entries, *id, "ps", bytes);
                        }
                        md::PipelineSubobject::DomainShader(bytes) => {
                            push_shader(&mut entries, *id, "ds", bytes);
                        }
                        md::PipelineSubobject::HullShader(bytes) => {
                            push_shader(&mut entries, *id, "hs", bytes);
                        }
                        md::PipelineSubobject::GeometryShader(bytes) => {
                            push_shader(&mut entries, *id, "gs", bytes);
                        }
                        md::PipelineSubobject::ComputeShader(bytes) => {
                            push_shader(&mut entries, *id, "cs", bytes);
                        }
                        md::PipelineSubobject::AmplificationShader(bytes) => {
                            push_shader(&mut entries, *id, "as", bytes);
                        }
                        md::PipelineSubobject::MeshShader(bytes) => {
                            push_shader(&mut entries, *id, "ms", bytes);
                        }
                        _ => {}
                    }
                }
            }
        }
    }
    for (id, state_object) in &capture.state_objects {
        let mut library_index = 0usize;
        for subobject in &state_object.desc.subobjects {
            if let md::StateSubobject::DxilLibrary { library, exports } = subobject
                && !library.is_empty()
            {
                let detail = if exports.is_empty() {
                    "-".to_owned()
                } else {
                    exports
                        .iter()
                        .map(|export| export.name.as_str())
                        .collect::<Vec<_>>()
                        .join(",")
                };
                entries.push(ShaderEntry {
                    file_stem: format!("state-{}-library-{library_index}", id.raw()),
                    owner: format!("state:{}", id.raw()),
                    stage: "library",
                    bytes: library,
                    detail,
                });
                library_index += 1;
            }
        }
    }
    entries
}

pub fn shader_disassembly(capture: &Capture) -> Result<Vec<crate::adapter::ShaderText>, Error> {
    let entries = shader_entries(capture);
    let mut shaders = Vec::with_capacity(entries.len());
    for entry in &entries {
        let stages: Vec<godray_shader::ShaderStage> = match entry.stage {
            "vs" => vec![godray_shader::ShaderStage::Vertex],
            "hs" => vec![godray_shader::ShaderStage::TessellationControl],
            "ds" => vec![godray_shader::ShaderStage::TessellationEvaluation],
            "gs" => vec![godray_shader::ShaderStage::Geometry],
            "ps" => vec![godray_shader::ShaderStage::Fragment],
            "cs" => vec![godray_shader::ShaderStage::Compute],
            "as" => vec![godray_shader::ShaderStage::Task],
            "ms" => vec![godray_shader::ShaderStage::Mesh],
            _ => Vec::new(),
        };
        let text = godray_direct3d::windows::disassemble_dxil(entry.bytes).map_err(|message| {
            Error::Direct3D(FileError::Windows(format!(
                "{} shader disassembly failed: {message}",
                entry.file_stem
            )))
        })?;
        let label = if entry.stage == "library" {
            entry.file_stem.replace('-', ":")
        } else {
            format!("{}:{}", entry.owner, entry.stage)
        };
        shaders.push(crate::adapter::ShaderText {
            label,
            stage: entry.stage.to_owned(),
            stages,
            text,
        });
    }
    Ok(shaders)
}

pub fn shader_debug_info(
    capture: &Capture,
    bytecode: &[u8],
) -> Option<godray_shader::debug::ShaderDebugInfo> {
    if !godray_shader::dxil::is_dxil_container(bytecode) {
        return godray_direct3d::debug::shader_debug_info(
            &capture.path,
            &capture.debug_files,
            bytecode,
        );
    }
    let ir = godray_direct3d::windows::disassemble_dxil(bytecode).ok()?;
    let info = godray_shader::dxil::debug_info(&ir);
    (info.language.is_some() || !info.line_table.is_empty()).then_some(info)
}

pub fn shaders_view(capture: &Capture) -> crate::view::ShadersView {
    let shaders = shader_entries(capture)
        .into_iter()
        .map(|entry| {
            let view = crate::view::ShaderView {
                id: None,
                owner: entry.owner.clone(),
                stage: Some(entry.stage.to_owned()),
                bytes: entry.bytes.len() as u64,
                detail: Some(entry.detail.clone()),
                words: None,
                label: None,
                entries: Vec::new(),
                bindings: Vec::new(),
                heap_bindings: Vec::new(),
                push_constant_bytes: None,
                used_by: Vec::new(),
                functions: Vec::new(),
                exports: if entry.stage == "library" && entry.detail != "-" {
                    entry.detail.split(',').map(str::to_owned).collect()
                } else {
                    Vec::new()
                },
                stream_output: None,
                class_linkage: None,
                issue: None,
                language: None,
                source: None,
                line_table: Vec::new(),
            };
            let debug_info = crate::adapter::direct3d::shader_debug_info(capture, entry.bytes);
            view.with_debug_info(debug_info.as_ref())
        })
        .collect();
    crate::view::ShadersView { shaders }
}

pub fn shaders_text(
    capture: &Capture,
    dump: Option<&Path>,
    disassemble: Option<&Path>,
    force: bool,
    limit: Option<usize>,
) -> Result<String, Error> {
    let entries = shader_entries(capture);
    let mut listing =
        crate::listing::Listing::new("shaders", "owner stage bytes detail language source lines")
            .limit(limit);
    for entry in &entries {
        let debug_info = shader_debug_info(capture, entry.bytes);
        let owner = format!("{}:{}", entry.owner, entry.stage);
        listing.row_with(
            || {
                format!(
                    "{} {} {} {} {}",
                    entry.owner,
                    entry.stage,
                    entry.bytes.len(),
                    entry.detail,
                    crate::view::debug_columns(debug_info.as_ref())
                )
            },
            || crate::view::debug_line_rows(&owner, debug_info.as_ref()),
        );
    }
    let text = listing.text();
    if let Some(directory) = dump {
        std::fs::create_dir_all(directory)?;
        let mut written = 0usize;
        let mut dxbc_count = 0usize;
        for entry in &entries {
            let extension = if godray_shader::dxbc::is_container(entry.bytes)
                && !godray_shader::dxil::is_dxil_container(entry.bytes)
            {
                dxbc_count += 1;
                "dxbc"
            } else {
                "dxil"
            };
            let path = directory.join(format!("{}.{extension}", entry.file_stem));
            crate::adapter::io::write_file(&path, entry.bytes, force)?;
            written += 1;
        }
        let label = if dxbc_count == written {
            "dxbc"
        } else if dxbc_count == 0 {
            "dxil"
        } else {
            "shader"
        };
        eprintln!("{label} {} files={written}", directory.display());
    }
    if let Some(directory) = disassemble {
        std::fs::create_dir_all(directory)?;
        let mut written = 0usize;
        let mut dxbc_count = 0usize;
        for entry in &entries {
            let text =
                godray_direct3d::windows::disassemble_dxil(entry.bytes).map_err(|message| {
                    Error::Direct3D(FileError::Windows(format!(
                        "{} shader disassembly failed: {message}",
                        entry.file_stem
                    )))
                })?;
            let extension = if godray_shader::dxbc::is_container(entry.bytes)
                && !godray_shader::dxil::is_dxil_container(entry.bytes)
            {
                dxbc_count += 1;
                "dxbcasm"
            } else {
                "dxilasm"
            };
            let path = directory.join(format!("{}.{extension}", entry.file_stem));
            crate::adapter::io::write_file(&path, text.as_bytes(), force)?;
            written += 1;
        }
        let label = if dxbc_count == written {
            "dxbcasm"
        } else if dxbc_count == 0 {
            "dxilasm"
        } else {
            "asm"
        };
        eprintln!("{label} {} files={written}", directory.display());
    }
    Ok(text)
}

pub fn pipelines(capture: &Capture) -> Vec<PipelineInfo> {
    let mut pipelines = Vec::new();
    for (id, pipeline) in &capture.pipelines {
        match pipeline {
            md::PipelineDesc::Graphics(graphics) => {
                let root = graphics
                    .root_signature
                    .map_or_else(|| "none".to_owned(), |root| root.raw().to_string());
                let channels = graphics
                    .blend_state
                    .render_targets
                    .iter()
                    .filter(|target| target.blend_enable)
                    .count();
                let mut fields = vec![
                    ("vs".to_owned(), graphics.vs.len().to_string()),
                    ("ps".to_owned(), graphics.ps.len().to_string()),
                    ("ds".to_owned(), graphics.ds.len().to_string()),
                    ("hs".to_owned(), graphics.hs.len().to_string()),
                    ("gs".to_owned(), graphics.gs.len().to_string()),
                    ("root".to_owned(), root),
                    (
                        "topology".to_owned(),
                        graphics.primitive_topology_type.to_string(),
                    ),
                    (
                        "fill".to_owned(),
                        graphics.rasterizer_state.fill_mode.to_string(),
                    ),
                    (
                        "cull".to_owned(),
                        graphics.rasterizer_state.cull_mode.to_string(),
                    ),
                    (
                        "depth".to_owned(),
                        format!(
                            "{}/{}/{}",
                            u8::from(graphics.depth_stencil_state.depth_enable),
                            graphics.depth_stencil_state.depth_write_mask,
                            graphics.depth_stencil_state.depth_func
                        ),
                    ),
                    ("blendTargets".to_owned(), channels.to_string()),
                    (
                        "samples".to_owned(),
                        format!("{}x{}", graphics.sample_count, graphics.sample_quality),
                    ),
                    ("rtvs".to_owned(), graphics.num_render_targets.to_string()),
                    ("dsv".to_owned(), format!("0x{:x}", graphics.dsv_format)),
                    ("inputs".to_owned(), graphics.input_layout.len().to_string()),
                    (
                        "so".to_owned(),
                        format!(
                            "{}/{}",
                            graphics.stream_output.entries.len(),
                            graphics.stream_output.buffer_strides.len()
                        ),
                    ),
                    ("flags".to_owned(), format!("{:#x}", graphics.flags)),
                    ("nodeMask".to_owned(), graphics.node_mask.to_string()),
                ];
                if graphics.flags != 0 {
                    fields.push((
                        "flagNames".to_owned(),
                        md::names::pipeline_state_flags(graphics.flags),
                    ));
                }
                pipelines.push(PipelineInfo {
                    id: *id,
                    kind: "graphics".to_owned(),
                    fields,
                });
            }
            md::PipelineDesc::Compute(compute) => {
                let root = compute
                    .root_signature
                    .map_or_else(|| "none".to_owned(), |root| root.raw().to_string());
                let mut fields = vec![
                    ("cs".to_owned(), compute.cs.len().to_string()),
                    ("root".to_owned(), root),
                    ("flags".to_owned(), format!("{:#x}", compute.flags)),
                    ("nodeMask".to_owned(), compute.node_mask.to_string()),
                ];
                if compute.flags != 0 {
                    fields.push((
                        "flagNames".to_owned(),
                        md::names::pipeline_state_flags(compute.flags),
                    ));
                }
                pipelines.push(PipelineInfo {
                    id: *id,
                    kind: "compute".to_owned(),
                    fields,
                });
            }
            md::PipelineDesc::Stream(stream) => {
                let mut fields = Vec::new();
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
                            fields.push(("vs".to_owned(), bytes.len().to_string()));
                        }
                        md::PipelineSubobject::PixelShader(bytes) => {
                            fields.push(("ps".to_owned(), bytes.len().to_string()));
                        }
                        md::PipelineSubobject::DomainShader(bytes) => {
                            fields.push(("ds".to_owned(), bytes.len().to_string()));
                        }
                        md::PipelineSubobject::HullShader(bytes) => {
                            fields.push(("hs".to_owned(), bytes.len().to_string()));
                        }
                        md::PipelineSubobject::GeometryShader(bytes) => {
                            fields.push(("gs".to_owned(), bytes.len().to_string()));
                        }
                        md::PipelineSubobject::ComputeShader(bytes) => {
                            fields.push(("cs".to_owned(), bytes.len().to_string()));
                        }
                        md::PipelineSubobject::AmplificationShader(bytes) => {
                            fields.push(("as".to_owned(), bytes.len().to_string()));
                        }
                        md::PipelineSubobject::MeshShader(bytes) => {
                            fields.push(("ms".to_owned(), bytes.len().to_string()));
                        }
                        md::PipelineSubobject::Flags(value) => flags = *value,
                        md::PipelineSubobject::NodeMask(value) => node_mask = *value,
                        _ => {}
                    }
                }
                fields.push(("root".to_owned(), root));
                fields.push(("flags".to_owned(), format!("{flags:#x}")));
                fields.push(("nodeMask".to_owned(), node_mask.to_string()));
                if flags != 0 {
                    fields.push((
                        "flagNames".to_owned(),
                        md::names::pipeline_state_flags(flags),
                    ));
                }
                pipelines.push(PipelineInfo {
                    id: *id,
                    kind: "stream".to_owned(),
                    fields,
                });
            }
        }
    }
    for (id, state_object) in &capture.state_objects {
        let mut libraries = 0usize;
        let mut exports = 0usize;
        let mut hit_groups = 0usize;
        let mut work_graphs = 0usize;
        let mut generic_programs = 0usize;
        let mut object_flags = 0u32;
        let mut program_flags = 0u32;
        let mut raytracing_flags = 0u32;
        for subobject in &state_object.desc.subobjects {
            match subobject {
                md::StateSubobject::DxilLibrary { exports: names, .. } => {
                    libraries += 1;
                    exports += names.len();
                }
                md::StateSubobject::HitGroup { .. } => hit_groups += 1,
                md::StateSubobject::WorkGraph { .. } => work_graphs += 1,
                md::StateSubobject::GenericProgram { .. }
                | md::StateSubobject::PartialGraphicsProgram { .. } => generic_programs += 1,
                md::StateSubobject::StateObjectConfig { flags } => object_flags |= *flags,
                md::StateSubobject::Flags { flags } => program_flags |= *flags,
                md::StateSubobject::RaytracingPipelineConfig1 { flags, .. } => {
                    raytracing_flags |= *flags;
                }
                md::StateSubobject::Graphics(subobject) => {
                    if let md::PipelineSubobject::Flags(flags) = subobject.as_ref() {
                        program_flags |= *flags;
                    }
                }
                _ => {}
            }
        }
        let roots = if state_object.desc.roots.is_empty() {
            "none".to_owned()
        } else {
            state_object
                .desc
                .roots
                .iter()
                .map(u32::to_string)
                .collect::<Vec<_>>()
                .join(",")
        };
        let mut flags = vec![
            (
                "type".to_owned(),
                match state_object.desc.object_type {
                    0 => "collection",
                    3 => "raytracing",
                    4 => "executable",
                    _ => "other",
                }
                .to_owned(),
            ),
            (
                "objectType".to_owned(),
                state_object.desc.object_type.to_string(),
            ),
            (
                "base".to_owned(),
                state_object
                    .base
                    .map_or_else(|| "none".to_owned(), |base| base.raw().to_string()),
            ),
            ("roots".to_owned(), roots),
            (
                "subobjects".to_owned(),
                state_object.desc.subobjects.len().to_string(),
            ),
            ("libraries".to_owned(), libraries.to_string()),
            ("exports".to_owned(), exports.to_string()),
            ("hitGroups".to_owned(), hit_groups.to_string()),
            ("workGraphs".to_owned(), work_graphs.to_string()),
            ("programs".to_owned(), generic_programs.to_string()),
        ];
        if object_flags != 0 {
            flags.push(("flags".to_owned(), format!("{object_flags:#x}")));
            flags.push((
                "flagNames".to_owned(),
                md::names::state_object_flags(object_flags),
            ));
        }
        if program_flags != 0 {
            flags.push(("programFlags".to_owned(), format!("{program_flags:#x}")));
            flags.push((
                "programFlagNames".to_owned(),
                md::names::pipeline_state_flags(program_flags),
            ));
        }
        if raytracing_flags != 0 {
            flags.push((
                "raytracingFlags".to_owned(),
                format!("{raytracing_flags:#x}"),
            ));
            flags.push((
                "raytracingFlagNames".to_owned(),
                md::names::raytracing_pipeline_flags(raytracing_flags),
            ));
        }
        pipelines.push(PipelineInfo {
            id: *id,
            kind: "state-object".to_owned(),
            fields: flags,
        });
    }
    pipelines
}

pub fn submissions(capture: &Capture, frame: u32) -> Vec<SubmissionInfo> {
    let mut rows = Vec::new();
    let Some(entry) = capture.frames.get(&frame) else {
        return rows;
    };
    for (index, submission) in entry.submissions.iter().enumerate() {
        let sequence = index as u64 + 1;
        let row = match submission {
            md::Submission::Execute {
                queue, commands, ..
            } => SubmissionInfo {
                family: None,
                sequence,
                kind: "execute".to_owned(),
                queue: super::queue_text(capture, queue.raw()),
                detail: format!("commands {}", commands.len()),
            },
            md::Submission::Signal {
                queue,
                fence,
                value,
            } => SubmissionInfo {
                family: None,
                sequence,
                kind: "signal".to_owned(),
                queue: super::queue_text(capture, queue.raw()),
                detail: format!("fence {} value {value}", fence.raw()),
            },
            md::Submission::Wait {
                queue,
                fence,
                value,
            } => SubmissionInfo {
                family: None,
                sequence,
                kind: "wait".to_owned(),
                queue: super::queue_text(capture, queue.raw()),
                detail: format!("fence {} value {value}", fence.raw()),
            },
            md::Submission::Marker { queue, marker } => SubmissionInfo {
                family: None,
                sequence,
                kind: match marker.kind {
                    md::MarkerKind::Set => "marker",
                    md::MarkerKind::Begin => "marker-begin",
                    md::MarkerKind::End => "marker-end",
                }
                .to_owned(),
                queue: super::queue_text(capture, queue.raw()),
                detail: crate::adapter::direct3d::marker_detail(marker),
            },
            md::Submission::UpdateTileMappings { queue, update } => SubmissionInfo {
                family: None,
                sequence,
                kind: "update-tile-mappings".to_owned(),
                queue: super::queue_text(capture, queue.raw()),
                detail: format!(
                    "resource {} regions {} ranges {}",
                    update.resource.raw(),
                    update.regions.len(),
                    update.ranges.len()
                ),
            },
            md::Submission::CopyTileMappings { queue, copy } => SubmissionInfo {
                family: None,
                sequence,
                kind: "copy-tile-mappings".to_owned(),
                queue: super::queue_text(capture, queue.raw()),
                detail: format!(
                    "{} -> {} tiles {}",
                    copy.source.raw(),
                    copy.destination.raw(),
                    copy.region_size.num_tiles
                ),
            },
            md::Submission::HostWrite {
                resource,
                offset,
                data,
            } => SubmissionInfo {
                family: None,
                sequence,
                kind: "host-write".to_owned(),
                queue: "host".to_owned(),
                detail: format!("{}@{offset} bytes {}", resource.raw(), data.len()),
            },
            md::Submission::HostTextureWrite {
                resource,
                subresource,
                destination_box,
                data,
                ..
            } => SubmissionInfo {
                family: None,
                sequence,
                kind: "host-texture-write".to_owned(),
                queue: "host".to_owned(),
                detail: match destination_box {
                    Some(bounds) => format!(
                        "{} subresource {subresource} box {}x{}x{} bytes {}",
                        resource.raw(),
                        bounds.right.saturating_sub(bounds.left),
                        bounds.bottom.saturating_sub(bounds.top),
                        bounds.back.saturating_sub(bounds.front),
                        data.len()
                    ),
                    None => format!(
                        "{} subresource {subresource} bytes {}",
                        resource.raw(),
                        data.len()
                    ),
                },
            },
            md::Submission::VideoEncoderCpuResolve {
                encoder,
                input,
                output,
            } => SubmissionInfo {
                family: None,
                sequence,
                kind: "video-encoder-cpu-resolve".to_owned(),
                queue: "host".to_owned(),
                detail: format!(
                    "encoder {} {}x{} metadata {}@{} -> layout {} qp {} satd {} allocation {} psnr {}",
                    encoder.raw(),
                    input.resolution.width,
                    input.resolution.height,
                    input
                        .hw_metadata
                        .buffer
                        .map_or_else(|| "none".to_owned(), |id| id.raw().to_string()),
                    input.hw_metadata.offset,
                    output.resolved_layout_metadata.data.len(),
                    output.output_qp_map.data.len(),
                    output.output_satd_map.data.len(),
                    output.output_bit_allocation_map.data.len(),
                    output.resolved_frame_psnr_data.data.len()
                ),
            },
            md::Submission::VideoDeviceExecuteExtensionCommand {
                extension_command,
                parameters,
                output,
            } => SubmissionInfo {
                family: None,
                sequence,
                kind: "video-device-extension".to_owned(),
                queue: "host".to_owned(),
                detail: format!(
                    "command {} bytes {} refs {} output {} refs {}",
                    extension_command.raw(),
                    parameters.data.len(),
                    parameters.references.len(),
                    output.data.len(),
                    output.references.len()
                ),
            },
        };
        rows.push(row);
    }
    if let Some(present) = entry.present {
        rows.push(SubmissionInfo {
            family: None,
            sequence: entry.submissions.len() as u64 + 1,
            kind: "present".to_owned(),
            queue: "-".to_owned(),
            detail: format!(
                "swapchain {} image {} image-index {} sync {} flags {:#x}",
                present.swapchain.raw(),
                present.image.raw(),
                present.image_index,
                present.sync_interval,
                present.flags
            ),
        });
    }
    rows
}

pub fn timing(capture: &Capture, frame: u32) -> Option<TimingInfo> {
    let entry = capture.frames.get(&frame)?;
    if entry.query_results.is_empty() {
        return None;
    }
    let mut query_queues: BTreeMap<ObjectId, ObjectId> = BTreeMap::new();
    for submission in &entry.submissions {
        let md::Submission::Execute {
            queue, commands, ..
        } = submission
        else {
            continue;
        };
        for command in commands {
            match command {
                md::Command::BeginQuery { heap, .. }
                | md::Command::EndQuery { heap, .. }
                | md::Command::ResolveQueryData { heap, .. }
                | md::Command::ResolveQueryDataAsync { heap, .. } => {
                    query_queues.insert(*heap, *queue);
                }
                _ => {}
            }
        }
    }
    let fallback_frequency = capture
        .queues
        .values()
        .map(|queue| queue.timestamp_frequency)
        .find(|frequency| *frequency != 0)
        .unwrap_or(1);
    let mut results: Vec<&md::QueryResult> = entry.query_results.iter().collect();
    results.sort_by_key(|result| {
        (
            result.heap.raw(),
            result.event,
            result.query_type,
            result.index,
        )
    });
    let mut samples = Vec::new();
    for result in &results {
        if result.query_type != 2 {
            continue;
        }
        let Some(&ticks) = result.values.first() else {
            continue;
        };
        let frequency = query_queues
            .get(&result.heap)
            .and_then(|queue| capture.queues.get(queue))
            .map(|queue| queue.timestamp_frequency)
            .filter(|frequency| *frequency != 0)
            .unwrap_or(fallback_frequency);
        let nanoseconds = if frequency == 0 {
            0.0
        } else {
            ticks as f64 * 1_000_000_000.0 / frequency as f64
        };
        samples.push(TimestampSample {
            event: result.event,
            heap: result.heap,
            query: result.index,
            ticks,
            nanoseconds,
        });
    }
    samples.sort_by_key(|sample| (sample.event, sample.heap.raw(), sample.query));
    let timestamp_frequency = query_queues
        .iter()
        .filter_map(|(heap, queue)| {
            query_queues.get(heap)?;
            capture
                .queues
                .get(queue)
                .map(|queue| queue.timestamp_frequency)
        })
        .find(|frequency| *frequency != 0)
        .unwrap_or(fallback_frequency);
    let queries = results
        .into_iter()
        .map(|result| QueryValues {
            heap: result.heap,
            query_type: result.query_type,
            counters: result.counters,
            values: result.values.clone(),
        })
        .collect();
    Some(TimingInfo {
        timestamp_frequency,
        samples,
        queries,
        ..TimingInfo::default()
    })
}

pub fn pipelines_text(capture: &Capture, limit: Option<usize>) -> String {
    crate::adapter::query_report::pipelines_text(&pipelines(capture), limit)
}

pub fn submissions_text(capture: &Capture, frame: u32, limit: Option<usize>) -> String {
    crate::adapter::query_report::submissions_text(&submissions(capture, frame), limit)
}

pub fn timing_text(capture: &Capture, frame: u32) -> String {
    crate::adapter::query_report::timing_text(timing(capture, frame).as_ref())
}

fn profile_gpu(capture: &Capture, frame: u32, samples: &[ProfileSample]) -> GpuProfile {
    let samples: BTreeMap<u32, &ProfileSample> = samples
        .iter()
        .map(|sample| (sample.event, sample))
        .collect();
    let mut spans = Vec::new();
    let mut passes = Vec::new();
    if let Some(entry) = capture.frames.get(&frame) {
        let owners: Vec<u64> = entry
            .command_owners()
            .map(|(_, sequence)| sequence)
            .collect();
        for (index, command) in entry.commands().enumerate() {
            if index == 0 || owners.get(index) != owners.get(index - 1) {
                passes.clear();
            }
            let event = index as u32 + 1;
            let sample = samples.get(&event).copied();
            match godray_model::profile::direct3d_command(command) {
                Some(ProfileCommand::Action(kind)) => spans.push(ProfileSpan {
                    event,
                    kind,
                    depth: passes.len() as u32,
                    pass: passes.last().copied(),
                    label: crate::adapter::direct3d::command_description(command),
                    nanos: sample.and_then(|sample| sample.nanos),
                    counters: sample
                        .map(|sample| sample.counters.clone())
                        .unwrap_or_default(),
                }),
                Some(ProfileCommand::PassBegin) => {
                    spans.push(ProfileSpan {
                        event,
                        kind: ProfileKind::Pass,
                        depth: passes.len() as u32,
                        pass: passes.last().copied(),
                        label: crate::adapter::direct3d::command_description(command),
                        nanos: sample.and_then(|sample| sample.nanos),
                        counters: sample
                            .map(|sample| sample.counters.clone())
                            .unwrap_or_default(),
                    });
                    passes.push(event);
                }
                Some(ProfileCommand::PassEnd) => {
                    passes.pop();
                }
                None => {}
            }
        }
    }
    GpuProfile::new(spans)
}

pub fn shader_counters_text(
    out: &mut String,
    layout: &godray_shader::counts::Plan,
    counters: &godray_shader::counts::Counters,
) {
    crate::adapter::query_report::shader_counters_text(out, layout, counters);
}

pub fn shader_instrumentation_text(
    frame: u32,
    event: u32,
    report: &godray_direct3d::windows::ShaderInstrumentationReport,
) -> String {
    use std::fmt::Write as _;
    let mut out = String::new();
    let _ = writeln!(
        out,
        "instrumentation frame {frame} event {event} stage {} pipeline {} blocks {} instructions {}",
        report.stage.name(),
        report.pipeline.raw(),
        report.layout.blocks.len(),
        report.layout.instructions.len()
    );
    shader_counters_text(&mut out, &report.layout, &report.counters);
    out
}

pub fn instrumentation_text(frame: u32, report: &InstrumentationReport) -> String {
    use std::fmt::Write as _;
    let mut out = String::new();
    let _ = writeln!(
        out,
        "instrumentation frame {frame} metrics={} events={}",
        INSTRUMENTATION_METRICS.len(),
        report.events.len()
    );
    for (index, (name, description)) in INSTRUMENTATION_METRICS.iter().enumerate() {
        let _ = writeln!(
            out,
            "metric index={index} name={name} description={}",
            crate::adapter::format::quote(description)
        );
    }
    for event in &report.events {
        let _ = write!(out, "value event={} kind={}", event.event, event.kind);
        for (index, value) in event.metrics.iter().enumerate() {
            let _ = write!(out, " {}={value}", INSTRUMENTATION_METRICS[index].0);
        }
        out.push('\n');
    }
    if let Some(validation) = &report.validation {
        let _ = writeln!(out, "validation errors {}", validation.errors);
        for message in &validation.messages {
            let _ = writeln!(out, "validation {message}");
        }
    }
    out
}

pub fn instrumentation_view(
    frame: u32,
    report: &InstrumentationReport,
) -> crate::view::InstrumentationView {
    use crate::view::{
        InstrumentationEventView, InstrumentationMetricView, InstrumentationView, ValidationView,
    };
    use std::collections::BTreeMap;
    let metrics = INSTRUMENTATION_METRICS
        .iter()
        .enumerate()
        .map(|(index, (name, description))| InstrumentationMetricView {
            index,
            name: (*name).to_owned(),
            description: (*description).to_owned(),
        })
        .collect();
    let events = report
        .events
        .iter()
        .map(|event| {
            let values: BTreeMap<String, u64> = INSTRUMENTATION_METRICS
                .iter()
                .enumerate()
                .map(|(index, (name, _))| {
                    (
                        (*name).to_owned(),
                        event.metrics.get(index).copied().unwrap_or_default(),
                    )
                })
                .collect();
            InstrumentationEventView {
                event: event.event,
                kind: event.kind.to_owned(),
                metrics: values,
            }
        })
        .collect();
    InstrumentationView {
        frame,
        metrics,
        events,
        objects: Vec::new(),
        values: Vec::new(),
        validation: report.validation.as_ref().map(|validation| ValidationView {
            errors: validation.errors,
            messages: validation.messages.clone(),
        }),
    }
}

pub fn shader_instrumentation_view(
    frame: u32,
    event: u32,
    report: &godray_direct3d::windows::ShaderInstrumentationReport,
) -> crate::view::ShaderInstrumentationView {
    crate::view::ShaderInstrumentationView::new(
        frame,
        event,
        report.stage.name(),
        Some(report.pipeline.raw()),
        None,
        false,
        None,
        &report.layout,
        &report.counters,
    )
}

pub fn profile_view(
    capture: &Capture,
    frame: u32,
    profile: &godray_direct3d::windows::Profile,
) -> crate::view::ProfileView {
    crate::adapter::query_report::replay_profile_view(
        profile.frame,
        profile.phases.iter().map(|phase| (phase.name, phase.nanos)),
        profile.total_nanos,
        profile.commands,
        profile.resources,
        profile.submissions,
        profile
            .validation
            .as_ref()
            .map(|report| (report.errors, report.messages.as_slice())),
        profile.samples.as_deref(),
        &profile.diagnostics,
        Vec::new(),
        |samples| profile_gpu(capture, frame, samples),
    )
}

pub fn profile_text(
    capture: &Capture,
    frame: u32,
    profile: &godray_direct3d::windows::Profile,
) -> String {
    crate::adapter::query_report::replay_profile_text_from(
        profile.frame,
        profile.phases.iter().map(|phase| (phase.name, phase.nanos)),
        profile.total_nanos,
        profile.commands,
        profile.resources,
        profile.submissions,
        profile
            .validation
            .as_ref()
            .map(|report| (report.errors, report.messages.as_slice())),
        profile.samples.as_deref(),
        &profile.diagnostics,
        |samples| profile_gpu(capture, frame, samples),
    )
}
