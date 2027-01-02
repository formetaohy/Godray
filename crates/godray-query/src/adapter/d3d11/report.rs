use crate::adapter::io::d3d_error;
use std::collections::{BTreeMap, BTreeSet};

use crate::{
    Access, AttachmentReport, BindingReport, BlendStateReport, BlendTargetReport,
    DepthStencilStateReport, DrawParameters, Event, EventKind, Frame as QueryFrame, IndexStream,
    PipelineInfo, PixelInfo, QueryValues, RasterizerStateReport, ResourceAccess, ResourceInfo,
    ScissorStateReport, StencilFaceReport, SubmissionInfo, TimestampSample, TimingInfo,
    VertexStream, ViewportStateReport,
};
use godray_core::ObjectId;
use godray_direct3d::d3d11::Capture;
use godray_image::PixelFormat;
use godray_model::d3d11 as md;
use godray_model::profile::{GpuProfile, ProfileSample, ProfileSpan};
use godray_shader::BindingKind;
use godray_shader::dxbc::reflect::Reflection;
use godray_shader::reflect::ShaderStage as QueryShaderStage;

use crate::adapter::Error;
use crate::adapter::d3d11::command_description;
use crate::adapter::d3d11::sampling::resource_format;
use crate::adapter::geometry_contents::{BufferWriteSpans, EventBuffers};
use crate::adapter::names;
use crate::adapter::push_access;
use crate::geometry::{GeometryIssue, analysis_issues, empty_draw};
use crate::view::{AttachmentView, EventsView, FrameView, FramesView, PassView, PassesView};

pub fn shader_instrumentation_text(
    frame: u32,
    event: u32,
    report: &godray_model::replay::D3D11ShaderInstrumentationReport,
) -> String {
    use std::fmt::Write as _;
    let mut out = String::new();
    let _ = writeln!(
        out,
        "instrumentation frame {frame} event {event} stage {} shader {} blocks {} instructions {}",
        report.stage.name(),
        report.shader.raw(),
        report.layout.blocks.len(),
        report.layout.instructions.len()
    );
    crate::adapter::d3d12::shader_counters_text(&mut out, &report.layout, &report.counters);
    out
}

pub fn shader_instrumentation_view(
    frame: u32,
    event: u32,
    report: &godray_model::replay::D3D11ShaderInstrumentationReport,
) -> crate::view::ShaderInstrumentationView {
    crate::view::ShaderInstrumentationView::new(
        frame,
        event,
        report.stage.name(),
        None,
        Some(report.shader.raw()),
        false,
        None,
        &report.layout,
        &report.counters,
    )
}

fn mip_count(width: u32, height: u32, depth: u32) -> u32 {
    let extent = width.max(height).max(depth).max(1);
    u32::BITS - extent.leading_zeros()
}

fn pixel_info(kind: &md::ResourceKind) -> (Option<PixelInfo>, Option<String>) {
    let format = resource_format(kind);
    let info = format.map(|format| {
        let (extent, mips, layers, samples) = match kind {
            md::ResourceKind::Buffer(_) => unreachable!("buffer has no pixel info"),
            md::ResourceKind::Texture1D(desc) => (
                [desc.width, 1, 1],
                if desc.mip_levels == 0 {
                    mip_count(desc.width, 1, 1)
                } else {
                    desc.mip_levels
                },
                desc.array_size.max(1),
                1,
            ),
            md::ResourceKind::Texture2D(desc) => (
                [desc.width, desc.height, 1],
                if desc.mip_levels == 0 {
                    mip_count(desc.width, desc.height, 1)
                } else {
                    desc.mip_levels
                },
                desc.array_size.max(1),
                desc.sample_count.max(1),
            ),
            md::ResourceKind::Texture3D(desc) => (
                [desc.width, desc.height, desc.depth],
                if desc.mip_levels == 0 {
                    mip_count(desc.width, desc.height, desc.depth)
                } else {
                    desc.mip_levels
                },
                1,
                1,
            ),
        };
        PixelInfo {
            format,
            format_name: format.bare_name().to_owned(),
            extent,
            mip_levels: mips,
            layers,
            samples,
        }
    });
    let unreadable = match kind {
        md::ResourceKind::Buffer(_) => None,
        md::ResourceKind::Texture1D(desc) if info.is_none() => Some(format!("0x{:x}", desc.format)),
        md::ResourceKind::Texture2D(desc) if info.is_none() => Some(format!("0x{:x}", desc.format)),
        md::ResourceKind::Texture3D(desc) if info.is_none() => Some(format!("0x{:x}", desc.format)),
        _ => None,
    };
    (info, unreadable)
}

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
        resources: BTreeMap::new(),
        presented: capture.presented_image(frame),
    };
    for resource in capture.resources.values() {
        let (pixel, unreadable_format) = pixel_info(&resource.resource.kind);
        result.resources.insert(
            resource.id,
            ResourceInfo {
                id: resource.id,
                kind: resource.resource.kind.kind_name().to_owned(),
                name: capture.names.get(&resource.id).cloned().unwrap_or_default(),
                pixel,
                unreadable_format,
            },
        );
    }
    let Some(entry) = capture.frames.get(&frame) else {
        return result;
    };
    let mut depth = 0u32;
    md::walk_command_state(
        &entry.commands,
        D3d11DrawState::default(),
        |index, command, state| {
            let event_id = index as u32 + 1;
            if matches!(command, md::Command::EndEvent) {
                depth = depth.saturating_sub(1);
            }
            let mut dynamic = Vec::new();
            let accesses = command_accesses(
                capture,
                command,
                state,
                0,
                cache,
                traces.get(&event_id),
                &mut dynamic,
            );
            let mut event = Event::new(
                event_id,
                event_kind(command),
                crate::adapter::d3d11::command_description(command),
            )
            .with_accesses(accesses)
            .with_execution(depth, 0, 1);
            let pipeline = if is_dispatch_command(command)
                || matches!(
                    command,
                    md::Command::SetShader {
                        stage: md::ShaderStage::Compute,
                        ..
                    }
                ) {
                state.shaders[stage_index(md::ShaderStage::Compute)]
            } else {
                state.shaders[stage_index(md::ShaderStage::Vertex)]
                    .or(state.shaders[stage_index(md::ShaderStage::Compute)])
            };
            event.pipeline = pipeline.filter(|pipeline| !pipeline.is_none());
            event.dynamic = dynamic;
            if matches!(command, md::Command::ExecuteCommandList { .. })
                && super::command_contains_draw(capture, command)
            {
                event.contains_draw = true;
            }
            if let Some(draw) = direct_draw_parameters(command) {
                event.draw = Some(draw);
            }
            if matches!(command, md::Command::BeginEvent { .. }) {
                depth = depth.saturating_add(1);
            }
            result.events.push(event);
        },
    );
    let derived: Vec<u32> = passes_view(capture, frame)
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

fn shader_uses_atomics(cache: &mut super::cache::Cache, shader: Option<ObjectId>) -> bool {
    shader
        .filter(|id| !id.is_none())
        .and_then(|id| cache.access(id))
        .is_some_and(|access| access.atomics)
}

fn command_uses_atomics(
    cache: &mut super::cache::Cache,
    state: &[Option<ObjectId>; 6],
    command: &md::Command,
) -> bool {
    let stages: &[md::ShaderStage] = if is_dispatch_command(command) {
        &[md::ShaderStage::Compute]
    } else {
        &[
            md::ShaderStage::Vertex,
            md::ShaderStage::Hull,
            md::ShaderStage::Domain,
            md::ShaderStage::Geometry,
            md::ShaderStage::Pixel,
        ]
    };
    stages
        .iter()
        .any(|stage| shader_uses_atomics(cache, state[stage_index(*stage)]))
}

fn scan_list_atomics(
    capture: &Capture,
    commands: &[md::Command],
    state: &mut [Option<ObjectId>; 6],
    cache: &mut super::cache::Cache,
) -> bool {
    let mut atomics = false;
    for command in commands {
        match command {
            md::Command::SetShader { stage, shader, .. } => {
                state[stage_index(*stage)] = *shader;
            }
            md::Command::ExecuteCommandList {
                list,
                restore_state,
            } => {
                if let Some(inner) = capture.command_lists.get(list) {
                    let mut inner_state = *state;
                    if scan_list_atomics(capture, &inner.commands, &mut inner_state, cache) {
                        atomics = true;
                    }
                    if !*restore_state {
                        *state = inner_state;
                    }
                }
            }
            command
                if (is_graphics_draw_command(command) || is_dispatch_command(command))
                    && command_uses_atomics(cache, state, command) =>
            {
                atomics = true;
            }
            _ => {}
        }
    }
    atomics
}

fn event_atomic_flags(
    capture: &Capture,
    frame: u32,
    cache: &mut super::cache::Cache,
) -> BTreeMap<u32, bool> {
    let mut flags = BTreeMap::new();
    let Some(entry) = capture.frames.get(&frame) else {
        return flags;
    };
    md::walk_command_state(&entry.commands, [None; 6], |index, command, state| {
        let event = index as u32 + 1;
        let atomic = match command {
            md::Command::SetShader { stage, shader, .. } => {
                state[stage_index(*stage)] = *shader;
                false
            }
            md::Command::ExecuteCommandList {
                list,
                restore_state,
            } => {
                let mut atomic = false;
                if let Some(inner) = capture.command_lists.get(list) {
                    let mut inner_state = *state;
                    atomic = scan_list_atomics(capture, &inner.commands, &mut inner_state, cache);
                    if !*restore_state {
                        *state = inner_state;
                    }
                }
                atomic
            }
            command if is_graphics_draw_command(command) || is_dispatch_command(command) => {
                command_uses_atomics(cache, state, command)
            }
            _ => false,
        };
        flags.insert(event, atomic);
    });
    flags
}

pub fn atomic_written_resources(
    capture: &Capture,
    frame: u32,
    candidates: &BTreeSet<ObjectId>,
) -> BTreeSet<ObjectId> {
    let mut result = BTreeSet::new();
    if candidates.is_empty() {
        return result;
    }
    let query = query_frame(capture, frame);
    let mut cache = super::cache::Cache::new(capture);
    let flags = event_atomic_flags(capture, frame, &mut cache);
    for event in &query.events {
        if !flags.get(&event.id).copied().unwrap_or(false) {
            continue;
        }
        if !event
            .accesses
            .iter()
            .any(|access| access.access.is_write() && candidates.contains(&access.resource))
        {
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

pub fn atomic_derived_resources(capture: &Capture, frame: u32) -> BTreeSet<ObjectId> {
    let query = query_frame(capture, frame);
    let mut cache = super::cache::Cache::new(capture);
    let flags = event_atomic_flags(capture, frame, &mut cache);
    let mut tainted = BTreeSet::new();
    for event in &query.events {
        let mut atomic = flags.get(&event.id).copied().unwrap_or(false);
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

fn additive_blend_source(factor: u32) -> bool {
    !matches!(factor, 1 | 7 | 8 | 9 | 10)
}

fn additive_blend_target(blend: &md::BlendDesc, slot: usize) -> bool {
    let target = if blend.independent_blend_enable {
        blend.render_targets.get(slot)
    } else {
        blend.render_targets.first()
    };
    let Some(target) = target else {
        return false;
    };
    if !target.blend_enable || target.logic_op_enable {
        return false;
    }
    let color = target.render_target_write_mask & 0x7 != 0
        && target.blend_op == 1
        && target.dest_blend == 2
        && additive_blend_source(target.src_blend);
    let alpha = target.render_target_write_mask & 0x8 != 0
        && target.blend_op_alpha == 1
        && target.dest_blend_alpha == 2
        && additive_blend_source(target.src_blend_alpha);
    color || alpha
}

fn additive_blend_draw_targets(
    capture: &Capture,
    state: &D3d11DrawState,
    result: &mut BTreeSet<ObjectId>,
) {
    if state.sample_mask == 0 {
        return;
    }
    let blend = d3d11_blend_desc(capture, state);
    for (slot, view) in state.render_targets.iter().enumerate() {
        let Some(view) = view else {
            continue;
        };
        if !additive_blend_target(&blend, slot) {
            continue;
        }
        let Some(entry) = capture.views.get(view) else {
            continue;
        };
        let Some(resource) = capture.resources.get(&entry.resource) else {
            continue;
        };
        let Some(format) = resource_format(&resource.resource.kind) else {
            continue;
        };
        if format.numeric_class() == Some(godray_image::NumericClass::Float) {
            result.insert(entry.resource);
        }
    }
}

fn scan_additive_blend_list(
    capture: &Capture,
    commands: &[md::Command],
    state: &mut D3d11DrawState,
    result: &mut BTreeSet<ObjectId>,
) {
    *state = md::walk_command_state(commands, state.clone(), |_, command, state| {
        if is_graphics_draw_command(command) {
            additive_blend_draw_targets(capture, state, result);
        } else if let md::Command::ExecuteCommandList {
            list,
            restore_state,
        } = command
        {
            if let Some(inner) = capture.command_lists.get(list) {
                let mut inner_state = state.clone();
                scan_additive_blend_list(capture, &inner.commands, &mut inner_state, result);
                if !*restore_state {
                    *state = inner_state;
                }
            }
        } else {
            apply_state_command(capture, state, command, 0);
        }
    });
}

fn additive_blend_events(capture: &Capture, frame: u32) -> BTreeMap<u32, BTreeSet<ObjectId>> {
    let mut result = BTreeMap::new();
    let Some(entry) = capture.frames.get(&frame) else {
        return result;
    };
    md::walk_command_state(
        &entry.commands,
        D3d11DrawState::default(),
        |index, command, state| {
            let mut targets = BTreeSet::new();
            if is_graphics_draw_command(command) {
                additive_blend_draw_targets(capture, state, &mut targets);
            } else if let md::Command::ExecuteCommandList {
                list,
                restore_state,
            } = command
            {
                if let Some(inner) = capture.command_lists.get(list) {
                    let mut inner_state = state.clone();
                    scan_additive_blend_list(
                        capture,
                        &inner.commands,
                        &mut inner_state,
                        &mut targets,
                    );
                    if !*restore_state {
                        *state = inner_state;
                    }
                }
            } else {
                apply_state_command(capture, state, command, 0);
            }
            if !targets.is_empty() {
                result.insert(index as u32 + 1, targets);
            }
        },
    );
    result
}

pub fn additive_blend_written_resources(
    capture: &Capture,
    frame: u32,
    candidates: &BTreeSet<ObjectId>,
) -> BTreeSet<ObjectId> {
    if candidates.is_empty() {
        return BTreeSet::new();
    }
    let mut result = BTreeSet::new();
    for targets in additive_blend_events(capture, frame).into_values() {
        for id in targets {
            if candidates.contains(&id) {
                result.insert(id);
            }
        }
    }
    result
}

pub fn additive_blend_derived_resources(capture: &Capture, frame: u32) -> BTreeSet<ObjectId> {
    let mut direct = additive_blend_events(capture, frame);
    if direct.is_empty() {
        return BTreeSet::new();
    }
    let query = query_frame(capture, frame);
    let mut tainted = BTreeSet::new();
    for event in &query.events {
        let sources = direct.remove(&event.id).unwrap_or_default();
        let reads_tainted = event.accesses.iter().any(|access| {
            matches!(access.access, Access::Read | Access::ReadWrite)
                && tainted.contains(&access.resource)
        });
        tainted.extend(sources);
        if reads_tainted {
            for access in &event.accesses {
                if access.access.is_write() {
                    tainted.insert(access.resource);
                }
            }
        }
    }
    tainted
}

fn direct_draw_parameters(command: &md::Command) -> Option<DrawParameters> {
    match command {
        md::Command::Draw {
            vertex_count,
            start_vertex,
        } => Some(DrawParameters::direct(
            *vertex_count,
            0,
            1,
            *start_vertex,
            0,
            0,
            0,
        )),
        md::Command::DrawIndexed {
            index_count,
            start_index,
            base_vertex,
        } => Some(DrawParameters::direct(
            0,
            *index_count,
            1,
            0,
            *start_index,
            *base_vertex,
            0,
        )),
        md::Command::DrawInstanced {
            vertex_count_per_instance,
            instance_count,
            start_vertex,
            start_instance,
        } => Some(DrawParameters::direct(
            *vertex_count_per_instance,
            0,
            *instance_count,
            *start_vertex,
            0,
            0,
            *start_instance,
        )),
        md::Command::DrawIndexedInstanced {
            index_count_per_instance,
            instance_count,
            start_index,
            base_vertex,
            start_instance,
        } => Some(DrawParameters::direct(
            0,
            *index_count_per_instance,
            *instance_count,
            0,
            *start_index,
            *base_vertex,
            *start_instance,
        )),
        _ => None,
    }
}

pub(crate) fn event_kind(command: &md::Command) -> EventKind {
    match command {
        md::Command::Draw { .. }
        | md::Command::DrawIndexed { .. }
        | md::Command::DrawInstanced { .. }
        | md::Command::DrawIndexedInstanced { .. }
        | md::Command::DrawAuto => EventKind::Draw,
        md::Command::DrawInstancedIndirect { .. }
        | md::Command::DrawIndexedInstancedIndirect { .. } => EventKind::ExecuteIndirect,
        md::Command::Dispatch { .. } | md::Command::DispatchIndirect { .. } => EventKind::Dispatch,
        md::Command::ClearRenderTargetView { .. }
        | md::Command::ClearDepthStencilView { .. }
        | md::Command::ClearUnorderedAccessViewUint { .. }
        | md::Command::ClearUnorderedAccessViewFloat { .. }
        | md::Command::ClearView { .. } => EventKind::Clear,
        md::Command::CopyResource { .. }
        | md::Command::CopySubresourceRegion { .. }
        | md::Command::CopySubresourceRegion1 { .. }
        | md::Command::CopyStructureCount { .. } => EventKind::Copy,
        md::Command::UpdateSubresource { .. }
        | md::Command::UpdateSubresource1 { .. }
        | md::Command::MapWrite { .. }
        | md::Command::WriteSubresource { .. } => EventKind::Copy,
        md::Command::ResolveSubresource { .. } => EventKind::Resolve,
        md::Command::GenerateMips(_) => EventKind::Resolve,
        md::Command::CopyTiles { .. } | md::Command::UpdateTiles { .. } => EventKind::CopyTiles,
        md::Command::SetStreamOutputTargets { .. } => EventKind::StreamOutput,
        md::Command::ExecuteCommandList { .. } => EventKind::Execute,
        md::Command::DiscardResource(_) | md::Command::DiscardView { .. } => EventKind::Discard,
        md::Command::TiledResourceBarrier { .. } => EventKind::Barrier,
        md::Command::BeginQuery(_)
        | md::Command::EndQuery(_)
        | md::Command::SetPredication { .. } => EventKind::Query,
        md::Command::SetMarker { .. } | md::Command::BeginEvent { .. } | md::Command::EndEvent => {
            EventKind::Marker
        }
        md::Command::VideoDecoderBeginFrame { .. }
        | md::Command::VideoDecoderBeginFrame1 { .. }
        | md::Command::VideoDecoderSubmitBuffers { .. }
        | md::Command::VideoDecoderSubmitBuffers1 { .. }
        | md::Command::VideoDecoderSubmitBuffers2 { .. }
        | md::Command::VideoDecoderEndFrame { .. }
        | md::Command::VideoProcessorBlt { .. }
        | md::Command::VideoCryptoEncryptionBlt { .. }
        | md::Command::VideoCryptoDecryptionBlt { .. } => EventKind::Copy,
        md::Command::VideoDecoderGetBuffer { .. }
        | md::Command::VideoDecoderReleaseBuffer { .. }
        | md::Command::VideoDecoderExtension { .. }
        | md::Command::VideoDecoderEnableDownsampling { .. }
        | md::Command::VideoDecoderUpdateDownsampling { .. }
        | md::Command::VideoProcessorSetOutputExtension { .. }
        | md::Command::VideoProcessorSetStreamExtension { .. }
        | md::Command::VideoProcessorSetOutputHdrMetadata { .. }
        | md::Command::VideoProcessorSetStreamHdrMetadata { .. }
        | md::Command::VideoCryptoNegotiateKeyExchange { .. }
        | md::Command::VideoCryptoStartSessionKeyRefresh { .. }
        | md::Command::VideoCryptoFinishSessionKeyRefresh { .. }
        | md::Command::VideoCryptoGetEncryptionBltKey { .. }
        | md::Command::VideoAuthNegotiateKeyExchange { .. }
        | md::Command::VideoAuthQuery { .. }
        | md::Command::VideoAuthConfigure { .. }
        | md::Command::VideoProcessorSetOutputTargetRect { .. }
        | md::Command::VideoProcessorSetOutputBackgroundColor { .. }
        | md::Command::VideoProcessorSetOutputColorSpace { .. }
        | md::Command::VideoProcessorSetOutputAlphaFillMode { .. }
        | md::Command::VideoProcessorSetOutputConstriction { .. }
        | md::Command::VideoProcessorSetOutputStereoMode { .. }
        | md::Command::VideoProcessorSetStreamFrameFormat { .. }
        | md::Command::VideoProcessorSetStreamColorSpace { .. }
        | md::Command::VideoProcessorSetStreamOutputRate { .. }
        | md::Command::VideoProcessorSetStreamSourceRect { .. }
        | md::Command::VideoProcessorSetStreamDestRect { .. }
        | md::Command::VideoProcessorSetStreamAlpha { .. }
        | md::Command::VideoProcessorSetStreamPalette { .. }
        | md::Command::VideoProcessorSetStreamPixelAspectRatio { .. }
        | md::Command::VideoProcessorSetStreamLumaKey { .. }
        | md::Command::VideoProcessorSetStreamStereoFormat { .. }
        | md::Command::VideoProcessorSetStreamAutoProcessingMode { .. }
        | md::Command::VideoProcessorSetStreamFilter { .. }
        | md::Command::VideoProcessorSetStreamRotation { .. }
        | md::Command::VideoProcessorSetOutputColorSpace1 { .. }
        | md::Command::VideoProcessorSetOutputShaderUsage { .. }
        | md::Command::VideoProcessorSetStreamColorSpace1 { .. }
        | md::Command::VideoProcessorSetStreamMirror { .. } => EventKind::State,
        md::Command::UpdateTileMappings { .. }
        | md::Command::CopyTileMappings { .. }
        | md::Command::ResizeTilePool { .. } => EventKind::State,
        _ => EventKind::Other,
    }
}

pub(crate) fn view_target(capture: &Capture, id: ObjectId) -> (Option<ObjectId>, md::ViewKind) {
    match capture.views.get(&id) {
        Some(view) => (Some(view.resource), view.kind),
        None => (Some(id), md::ViewKind::ShaderResource),
    }
}

fn push_view(capture: &Capture, out: &mut Vec<ResourceAccess>, id: ObjectId, access: Access) {
    let (resource, _) = view_target(capture, id);
    if let Some(resource) = resource {
        push_access(out, resource, access);
    }
}

fn push_views(
    capture: &Capture,
    out: &mut Vec<ResourceAccess>,
    views: &[Option<ObjectId>],
    access: Access,
) {
    for view in views.iter().flatten() {
        push_view(capture, out, *view, access);
    }
}

fn push_buffers(out: &mut Vec<ResourceAccess>, buffers: &[Option<ObjectId>], access: Access) {
    for buffer in buffers.iter().flatten() {
        push_access(out, *buffer, access);
    }
}

fn push_shader_access(
    capture: &Capture,
    state: &D3d11DrawState,
    stages: &[md::ShaderStage],
    cache: &mut super::cache::Cache,
    skip: &[godray_shader::reflect::ShaderStage],
    out: &mut Vec<ResourceAccess>,
) {
    for &stage in stages {
        if skip.contains(&super::access::shader_stage(stage)) {
            continue;
        }
        let index = stage_index(stage);
        let Some(shader) = state.shaders[index] else {
            continue;
        };
        let Some(access) = cache.access(shader).filter(|access| access.complete) else {
            for buffer in state.constant_buffers[index].values() {
                push_access(out, buffer.buffer, Access::Read);
            }
            for view in state.shader_resources[index].values() {
                push_view(capture, out, *view, Access::Read);
            }
            let uavs = match stage {
                md::ShaderStage::Pixel => Some(&state.om_uavs),
                md::ShaderStage::Compute => Some(&state.cs_uavs),
                _ => None,
            };
            if let Some(uavs) = uavs {
                for view in uavs.values() {
                    push_view(capture, out, *view, Access::ReadWrite);
                }
            }
            continue;
        };
        for binding in access.reads.union(&access.writes) {
            let Some(role) = access.access(binding.class, binding.space, binding.binding) else {
                continue;
            };
            match binding.class {
                godray_shader::access::BindingClass::ConstantBuffer => {
                    if let Some(buffer) = state.constant_buffers[index].get(&binding.binding) {
                        push_access(out, buffer.buffer, Access::Read);
                    }
                }
                godray_shader::access::BindingClass::ShaderResource => {
                    if let Some(view) = state.shader_resources[index].get(&binding.binding) {
                        push_view(capture, out, *view, Access::Read);
                    }
                }
                godray_shader::access::BindingClass::UnorderedAccess => {
                    let view = match stage {
                        md::ShaderStage::Pixel => state.om_uavs.get(&binding.binding),
                        md::ShaderStage::Compute => state.cs_uavs.get(&binding.binding),
                        _ => None,
                    };
                    if let Some(view) = view {
                        let access = match (role.read, role.write) {
                            (true, true) => Access::ReadWrite,
                            (true, false) => Access::Read,
                            (false, true) => Access::Write,
                            (false, false) => continue,
                        };
                        push_view(capture, out, *view, access);
                    }
                }
                _ => {}
            }
        }
    }
}

fn annotate_bindings_access(
    bindings: &mut [BindingReport],
    access: &godray_shader::access::AccessSet,
) {
    for binding in bindings {
        let kind = match binding.kind {
            "cbuffer" => godray_shader::BindingKind::UniformBuffer,
            "srv" => godray_shader::BindingKind::SampledImage {
                depth: false,
                arrayed: false,
                multisampled: false,
                combined: false,
            },
            "uav" => godray_shader::BindingKind::StorageBuffer { read_only: false },
            "acceleration-structure" => godray_shader::BindingKind::AccelerationStructure,
            _ => continue,
        };
        binding.access =
            super::super::shader_access::binding_access(access, kind, binding.set, binding.binding);
    }
}

fn command_accesses(
    capture: &Capture,
    command: &md::Command,
    state: &mut D3d11DrawState,
    depth: u32,
    cache: &mut super::cache::Cache,
    dynamic: Option<&godray_shader::access_trace::DynamicAccess>,
    dynamic_out: &mut Vec<crate::ResourceDynamicAccess>,
) -> Vec<ResourceAccess> {
    let mut out: Vec<ResourceAccess> = Vec::new();
    if let md::Command::ExecuteCommandList {
        list,
        restore_state,
    } = command
    {
        if depth < 8
            && let Some(command_list) = capture.command_lists.get(list)
        {
            let mut inner = state.clone();
            let mut discarded = Vec::new();
            for inner_command in &command_list.commands {
                for access in command_accesses(
                    capture,
                    inner_command,
                    &mut inner,
                    depth + 1,
                    cache,
                    None,
                    &mut discarded,
                ) {
                    if let Some(existing) = out
                        .iter_mut()
                        .find(|candidate| candidate.resource == access.resource)
                    {
                        existing.access = existing.access.merge(access.access);
                    } else {
                        out.push(access);
                    }
                }
            }
            if !*restore_state {
                *state = inner;
            }
        }
        return out;
    }
    match command {
        md::Command::SetVertexBuffers { slots, .. } => {
            for slot in slots.iter().flatten() {
                push_access(&mut out, slot.resource, Access::Read);
            }
        }
        md::Command::SetIndexBuffer {
            resource: Some(resource),
            ..
        } => push_access(&mut out, *resource, Access::Read),
        md::Command::SetConstantBuffers { buffers, .. }
        | md::Command::SetConstantBufferRanges { buffers, .. } => {
            push_buffers(&mut out, buffers, Access::State);
        }
        md::Command::SetShaderResources { views, .. } => {
            push_views(capture, &mut out, views, Access::State);
        }
        md::Command::SetUnorderedAccessViews { views, .. } => {
            push_views(capture, &mut out, views, Access::State);
        }
        md::Command::SetRenderTargets {
            render_targets,
            depth_stencil,
        } => {
            push_views(capture, &mut out, render_targets, Access::State);
            if let Some(depth) = depth_stencil {
                push_view(capture, &mut out, *depth, Access::State);
            }
        }
        md::Command::SetRenderTargetsAndUnorderedAccessViews {
            render_targets,
            depth_stencil,
            uavs,
            ..
        } => {
            if let Some(render_targets) = render_targets {
                push_views(capture, &mut out, render_targets, Access::State);
            }
            if let Some(depth) = depth_stencil {
                push_view(capture, &mut out, *depth, Access::State);
            }
            if let Some(uavs) = uavs {
                push_views(capture, &mut out, uavs, Access::State);
            }
        }
        md::Command::ClearRenderTargetView { view, .. }
        | md::Command::ClearDepthStencilView { view, .. }
        | md::Command::ClearUnorderedAccessViewUint { view, .. }
        | md::Command::ClearUnorderedAccessViewFloat { view, .. }
        | md::Command::ClearView { view, .. }
        | md::Command::DiscardView { view, .. } => {
            push_view(capture, &mut out, *view, Access::Write);
        }
        md::Command::DrawInstancedIndirect { buffer, .. }
        | md::Command::DrawIndexedInstancedIndirect { buffer, .. }
        | md::Command::DispatchIndirect { buffer, .. } => {
            push_access(&mut out, *buffer, Access::Read);
        }
        md::Command::SetStreamOutputTargets { targets } => {
            for target in targets.iter().flatten() {
                push_access(&mut out, target.buffer, Access::Write);
            }
        }
        md::Command::CopyStructureCount {
            destination,
            source,
            ..
        } => {
            push_access(&mut out, *destination, Access::Write);
            push_view(capture, &mut out, *source, Access::Read);
        }
        md::Command::CopyResource {
            destination,
            source,
        }
        | md::Command::CopySubresourceRegion {
            destination,
            source,
            ..
        }
        | md::Command::CopySubresourceRegion1 {
            destination,
            source,
            ..
        }
        | md::Command::ResolveSubresource {
            destination,
            source,
            ..
        } => {
            push_access(&mut out, *source, Access::Read);
            push_access(&mut out, *destination, Access::Write);
        }
        md::Command::UpdateSubresource { destination, .. }
        | md::Command::UpdateSubresource1 { destination, .. }
        | md::Command::MapWrite {
            resource: destination,
            ..
        }
        | md::Command::DiscardResource(destination)
        | md::Command::WriteSubresource {
            resource: destination,
            ..
        }
        | md::Command::ResizeTilePool {
            tile_pool: destination,
            ..
        } => push_access(&mut out, *destination, Access::Write),
        md::Command::GenerateMips(view) => {
            push_view(capture, &mut out, *view, Access::ReadWrite);
        }
        md::Command::SetResourceMinLOD { resource, .. } => {
            push_access(&mut out, *resource, Access::State);
        }
        md::Command::TiledResourceBarrier { before, after } => {
            if let Some(before) = before {
                push_access(&mut out, *before, Access::State);
            }
            if let Some(after) = after {
                push_access(&mut out, *after, Access::State);
            }
        }
        md::Command::UpdateTileMappings { update } => {
            push_access(&mut out, update.resource, Access::Write);
            if let Some(tile_pool) = update.tile_pool {
                push_access(&mut out, tile_pool, Access::ReadWrite);
            }
        }
        md::Command::CopyTileMappings { copy } => {
            push_access(&mut out, copy.source, Access::Read);
            push_access(&mut out, copy.destination, Access::Write);
        }
        md::Command::CopyTiles {
            tiled_resource,
            buffer,
            flags,
            ..
        } => {
            const LINEAR_BUFFER_TO_TILED: u32 = 2;
            const TILED_TO_LINEAR_BUFFER: u32 = 4;
            match (
                flags & LINEAR_BUFFER_TO_TILED != 0,
                flags & TILED_TO_LINEAR_BUFFER != 0,
            ) {
                (true, false) => {
                    push_access(&mut out, *buffer, Access::Read);
                    push_access(&mut out, *tiled_resource, Access::Write);
                }
                (false, true) => {
                    push_access(&mut out, *tiled_resource, Access::Read);
                    push_access(&mut out, *buffer, Access::Write);
                }
                _ => {
                    push_access(&mut out, *tiled_resource, Access::ReadWrite);
                    push_access(&mut out, *buffer, Access::ReadWrite);
                }
            }
        }
        md::Command::UpdateTiles { destination, .. } => {
            push_access(&mut out, *destination, Access::Write);
        }
        md::Command::AcquireKeyedMutex { resource, .. }
        | md::Command::ReleaseKeyedMutex { resource, .. } => {
            push_access(&mut out, *resource, Access::State);
        }
        md::Command::VideoDecoderBeginFrame { output_view, .. }
        | md::Command::VideoDecoderBeginFrame1 { output_view, .. } => {
            if let Some(md::VideoObject::DecoderOutputView { resource, .. }) =
                capture.video_objects.get(output_view)
            {
                push_access(&mut out, *resource, Access::Write);
            }
            if let md::Command::VideoDecoderBeginFrame1 {
                histogram_buffers, ..
            } = command
            {
                for buffer in histogram_buffers.iter().flatten() {
                    push_access(&mut out, *buffer, Access::Write);
                }
            }
        }
        md::Command::VideoDecoderExtension { extension, .. } => {
            for resource in extension.resources.iter().flatten() {
                push_access(&mut out, *resource, Access::ReadWrite);
            }
        }
        md::Command::VideoCryptoEncryptionBlt {
            source,
            destination,
            ..
        }
        | md::Command::VideoCryptoDecryptionBlt {
            source,
            destination,
            ..
        } => {
            push_access(&mut out, *source, Access::Read);
            push_access(&mut out, *destination, Access::Write);
        }
        md::Command::VideoProcessorBlt {
            output_view,
            streams,
            ..
        } => {
            if let Some(md::VideoObject::ProcessorOutputView { resource, .. }) =
                capture.video_objects.get(output_view)
            {
                push_access(&mut out, *resource, Access::Write);
            }
            for stream in streams {
                for view in stream.view_ids() {
                    if let Some(md::VideoObject::ProcessorInputView { resource, .. }) =
                        capture.video_objects.get(&view)
                    {
                        push_access(&mut out, *resource, Access::Read);
                    }
                }
            }
        }
        _ => {}
    }
    if is_graphics_draw_command(command) {
        let layout_slots: Option<std::collections::BTreeSet<u32>> = state
            .input_layout
            .and_then(|layout| capture.input_layouts.get(&layout))
            .map(|layout| {
                layout
                    .elements
                    .iter()
                    .map(|element| element.input_slot)
                    .collect()
            });
        for (slot, binding) in &state.vertex_buffers {
            let used = layout_slots
                .as_ref()
                .is_none_or(|slots| slots.contains(slot));
            if used && !binding.resource.is_none() {
                push_access(&mut out, binding.resource, Access::Read);
            }
        }
        if is_indexed_draw_command(command)
            && let Some(Some(resource)) = state.index_buffer
            && !resource.is_none()
        {
            push_access(&mut out, resource, Access::Read);
        }
        if state.sample_mask != 0 {
            let blend = d3d11_blend_desc(capture, state);
            for (slot, view) in state.render_targets.iter().enumerate() {
                let Some(view) = view else {
                    continue;
                };
                let target = if blend.independent_blend_enable {
                    blend.render_targets.get(slot)
                } else {
                    blend.render_targets.first()
                };
                if target.is_none_or(|target| target.render_target_write_mask & 0xf != 0) {
                    push_view(capture, &mut out, *view, Access::Write);
                }
            }
            let depth_stencil = d3d11_depth_stencil_desc(capture, state);
            if let Some(view) = state.depth_stencil {
                let flags = capture.views.get(&view).map_or(0, |entry| entry.desc.flags);
                let depth_read = depth_stencil.depth_enable;
                let depth_write =
                    depth_read && depth_stencil.depth_write_mask != 0 && flags & 1 == 0;
                let stencil_read = depth_stencil.stencil_enable;
                let stencil_ops_write = [depth_stencil.front_face, depth_stencil.back_face]
                    .iter()
                    .any(|face| {
                        face.stencil_fail_op != 1
                            || face.stencil_depth_fail_op != 1
                            || face.stencil_pass_op != 1
                    });
                let stencil_write = stencil_read
                    && depth_stencil.stencil_write_mask != 0
                    && stencil_ops_write
                    && flags & 2 == 0;
                let access = match (depth_read || stencil_read, depth_write || stencil_write) {
                    (true, true) => Some(Access::ReadWrite),
                    (true, false) => Some(Access::Read),
                    (false, true) => Some(Access::Write),
                    (false, false) => None,
                };
                if let Some(access) = access {
                    push_view(capture, &mut out, view, access);
                }
            }
        }
        let mapped =
            dynamic.map(|dynamic| super::access::map_event_access(capture, state, dynamic));
        let skip = mapped
            .as_ref()
            .map(|mapped| mapped.stages.as_slice())
            .unwrap_or(&[]);
        push_shader_access(
            capture,
            state,
            &[
                md::ShaderStage::Vertex,
                md::ShaderStage::Hull,
                md::ShaderStage::Domain,
                md::ShaderStage::Geometry,
                md::ShaderStage::Pixel,
            ],
            cache,
            skip,
            &mut out,
        );
        if let Some(mapped) = mapped {
            for detail in mapped.resources.into_values() {
                push_access(&mut out, detail.resource, detail.access);
                dynamic_out.push(detail);
            }
        }
    } else if is_dispatch_command(command) {
        let mapped =
            dynamic.map(|dynamic| super::access::map_event_access(capture, state, dynamic));
        let skip = mapped
            .as_ref()
            .map(|mapped| mapped.stages.as_slice())
            .unwrap_or(&[]);
        push_shader_access(
            capture,
            state,
            &[md::ShaderStage::Compute],
            cache,
            skip,
            &mut out,
        );
        if let Some(mapped) = mapped {
            for detail in mapped.resources.into_values() {
                push_access(&mut out, detail.resource, detail.access);
                dynamic_out.push(detail);
            }
        }
    }
    apply_state_command(capture, state, command, depth);
    out
}

fn is_graphics_draw_command(command: &md::Command) -> bool {
    matches!(
        command,
        md::Command::Draw { .. }
            | md::Command::DrawIndexed { .. }
            | md::Command::DrawInstanced { .. }
            | md::Command::DrawIndexedInstanced { .. }
            | md::Command::DrawAuto
            | md::Command::DrawInstancedIndirect { .. }
            | md::Command::DrawIndexedInstancedIndirect { .. }
    )
}

fn is_indexed_draw_command(command: &md::Command) -> bool {
    matches!(
        command,
        md::Command::DrawIndexed { .. }
            | md::Command::DrawIndexedInstanced { .. }
            | md::Command::DrawIndexedInstancedIndirect { .. }
    )
}

fn is_dispatch_command(command: &md::Command) -> bool {
    matches!(
        command,
        md::Command::Dispatch { .. } | md::Command::DispatchIndirect { .. }
    )
}

pub fn usage_text(capture: &Capture, frame: u32, resource: ObjectId) -> Result<String, Error> {
    let query = query_frame(capture, frame);
    let usage = crate::usage(&query, resource).map_err(|_| Error::MissingResource {
        path: capture.path.clone(),
        resource: resource.raw(),
    })?;
    Ok(crate::adapter::query_report::usage_text(&usage))
}

struct FaultContext {
    fault: usize,
    frame: u32,
    event: u32,
    command: String,
    render_targets: Vec<u32>,
    depth: Option<u32>,
}

fn fault_contexts(capture: &Capture) -> Vec<FaultContext> {
    let mut contexts = Vec::new();
    for (index, fault) in capture.faults.iter().enumerate() {
        let (Some(frame), Some(event)) = (fault.frame, fault.event) else {
            continue;
        };
        let Ok((state, command)) = d3d11_state(capture, frame, event) else {
            continue;
        };
        let render_targets = state
            .render_targets
            .iter()
            .flatten()
            .filter_map(|view| view_target(capture, *view).0.map(ObjectId::raw))
            .collect();
        let depth = state
            .depth_stencil
            .and_then(|view| view_target(capture, view).0.map(ObjectId::raw));
        contexts.push(FaultContext {
            fault: index,
            frame,
            event,
            command: command_description(command),
            render_targets,
            depth,
        });
    }
    contexts
}

pub fn fault_text(capture: &Capture) -> String {
    use std::fmt::Write as _;

    let mut out = crate::adapter::d3d12::fault_report_text(&capture.faults);
    for context in fault_contexts(capture) {
        let targets = if context.render_targets.is_empty() {
            "-".to_owned()
        } else {
            context
                .render_targets
                .iter()
                .map(u32::to_string)
                .collect::<Vec<_>>()
                .join(",")
        };
        let depth = context
            .depth
            .map_or_else(|| "-".to_owned(), |depth| depth.to_string());
        let _ = writeln!(
            out,
            "fault-context fault={} frame={} event={} command={} renderTargets={targets} depth={depth}",
            context.fault,
            context.frame,
            context.event,
            crate::adapter::format::quote(&context.command),
        );
    }
    out
}

pub fn fault_view(capture: &Capture) -> crate::adapter::d3d12::fault::FaultsView {
    let mut view = crate::adapter::d3d12::fault::fault_view(&capture.faults);
    view.contexts = fault_contexts(capture)
        .into_iter()
        .map(|context| crate::adapter::d3d12::fault::FaultContextView {
            fault: context.fault,
            frame: context.frame,
            event: context.event,
            command: context.command,
            render_targets: context.render_targets,
            depth: context.depth,
        })
        .collect();
    view
}

fn resource_format_name(capture: &Capture, resource: ObjectId) -> Option<String> {
    let entry = capture.resources.get(&resource)?;
    resource_format(&entry.resource.kind).map(|format| format.bare_name().to_owned())
}

fn resource_view_attachment(
    capture: &Capture,
    view: ObjectId,
    role: &'static str,
) -> Option<AttachmentView> {
    let (Some(resource), _) = view_target(capture, view) else {
        return None;
    };
    Some(
        AttachmentView::new(resource.raw(), role)
            .with_format(resource_format_name(capture, resource)),
    )
}

fn state_attachments(capture: &Capture, state: &D3d11DrawState) -> Vec<AttachmentView> {
    let mut attachments = Vec::new();
    for view in state.render_targets.iter().flatten() {
        if let Some(attachment) = resource_view_attachment(capture, *view, "color") {
            attachments.push(attachment);
        }
    }
    if let Some(view) = state.depth_stencil
        && let Some(attachment) = resource_view_attachment(capture, view, "depth-stencil")
    {
        attachments.push(attachment);
    }
    attachments
}

fn clear_attachments(capture: &Capture, command: &md::Command) -> Vec<AttachmentView> {
    let (view, role) = match command {
        md::Command::ClearRenderTargetView { view, .. } => (*view, "color"),
        md::Command::ClearDepthStencilView { view, .. } => (*view, "depth-stencil"),
        _ => return Vec::new(),
    };
    resource_view_attachment(capture, view, role)
        .into_iter()
        .collect()
}

fn attachment_key(attachments: &[AttachmentView]) -> Vec<(u32, String)> {
    attachments
        .iter()
        .map(|attachment| (attachment.resource, attachment.role.clone()))
        .collect()
}

pub fn events_view(
    capture: &Capture,
    frame: u32,
    filter: &crate::EventFilter,
    only_draws: bool,
    limit: Option<usize>,
) -> EventsView {
    let query = query_frame(capture, frame);
    crate::view::events_view(&query, filter, only_draws, limit)
}

pub fn frames_view(capture: &Capture) -> FramesView {
    let frames = capture
        .frames
        .keys()
        .copied()
        .map(|frame| {
            let query = query_frame(capture, frame);
            let passes = passes_view(capture, frame).passes.len();
            let submissions = submissions(capture, frame).len();
            let presents = usize::from(
                capture
                    .frames
                    .get(&frame)
                    .is_some_and(|entry| entry.present.is_some()),
            );
            FrameView::from_query(&query, passes, submissions, presents)
        })
        .collect();
    FramesView { frames }
}

pub fn passes_view(capture: &Capture, frame: u32) -> PassesView {
    let commands = capture
        .frames
        .get(&frame)
        .map(|entry| entry.commands.as_slice())
        .unwrap_or(&[]);
    let mut passes: Vec<PassView> = Vec::new();
    let mut derived: Option<(Vec<(u32, String)>, usize)> = None;
    md::walk_command_state(
        commands,
        D3d11DrawState::default(),
        |index, command, state| {
            let event = index as u32 + 1;
            let graphics = is_graphics_draw_command(command)
                || matches!(
                    command,
                    md::Command::ClearRenderTargetView { .. }
                        | md::Command::ClearDepthStencilView { .. }
                );
            if graphics {
                let attachments = if state.render_targets.iter().any(Option::is_some)
                    || state.depth_stencil.is_some()
                    || is_graphics_draw_command(command)
                {
                    state_attachments(capture, state)
                } else {
                    clear_attachments(capture, command)
                };
                let key = attachment_key(&attachments);
                if !key.is_empty() {
                    let same = derived
                        .as_ref()
                        .is_some_and(|(active_key, _)| *active_key == key);
                    if !same {
                        passes.push(
                            PassView::new(event, "derived", "render-targets")
                                .with_attachments(attachments),
                        );
                        derived = Some((key, passes.len() - 1));
                    }
                    if let Some((_, pass_index)) = derived.as_ref() {
                        passes[*pass_index].end_event = Some(event);
                    }
                }
            }
            apply_state_command(capture, state, command, 0);
        },
    );
    PassesView { frame, passes }
}

#[derive(Clone, Copy)]
pub(crate) struct D3d11ConstantBuffer {
    pub(crate) buffer: ObjectId,
    first_constant: u32,
    num_constants: Option<u32>,
}

#[derive(Clone)]
pub(crate) struct D3d11DrawState {
    context_state: Option<ObjectId>,
    saved_states: BTreeMap<Option<ObjectId>, D3d11DrawState>,
    pub(super) input_layout: Option<ObjectId>,
    pub(super) vertex_buffers: BTreeMap<u32, md::VertexBufferSlot>,
    index_buffer: Option<Option<ObjectId>>,
    index_format: u32,
    index_offset: u32,
    topology: Option<u32>,
    shaders: [Option<ObjectId>; 6],
    class_instances: [Vec<Option<ObjectId>>; 6],
    pub(crate) constant_buffers: [BTreeMap<u32, D3d11ConstantBuffer>; 6],
    pub(crate) shader_resources: [BTreeMap<u32, ObjectId>; 6],
    samplers: [BTreeMap<u32, Option<ObjectId>>; 6],
    render_targets: Vec<Option<ObjectId>>,
    depth_stencil: Option<ObjectId>,
    pub(crate) cs_uavs: BTreeMap<u32, ObjectId>,
    pub(crate) om_uavs: BTreeMap<u32, ObjectId>,
    blend_state: Option<ObjectId>,
    blend_factor: Option<[f32; 4]>,
    sample_mask: u32,
    depth_stencil_state: Option<ObjectId>,
    stencil_ref: u32,
    rasterizer_state: Option<ObjectId>,
    viewports: Vec<godray_model::direct3d::Viewport>,
    scissors: Vec<godray_model::direct3d::Rect>,
}

impl Default for D3d11DrawState {
    fn default() -> Self {
        Self {
            context_state: None,
            saved_states: BTreeMap::new(),
            input_layout: None,
            vertex_buffers: BTreeMap::new(),
            index_buffer: None,
            index_format: 0,
            index_offset: 0,
            topology: None,
            shaders: [None; 6],
            class_instances: std::array::from_fn(|_| Vec::new()),
            constant_buffers: std::array::from_fn(|_| BTreeMap::new()),
            shader_resources: std::array::from_fn(|_| BTreeMap::new()),
            samplers: std::array::from_fn(|_| BTreeMap::new()),
            render_targets: Vec::new(),
            depth_stencil: None,
            cs_uavs: BTreeMap::new(),
            om_uavs: BTreeMap::new(),
            blend_state: None,
            blend_factor: None,
            sample_mask: u32::MAX,
            depth_stencil_state: None,
            stencil_ref: 0,
            rasterizer_state: None,
            viewports: Vec::new(),
            scissors: Vec::new(),
        }
    }
}

impl D3d11DrawState {
    fn snapshot(&self) -> Self {
        let mut copy = self.clone();
        copy.saved_states = BTreeMap::new();
        copy.context_state = None;
        copy
    }

    fn clear_pipeline(&mut self) {
        let saved = std::mem::take(&mut self.saved_states);
        let active = self.context_state;
        *self = Self::default();
        self.context_state = active;
        self.saved_states = saved;
    }

    fn swap_context_state(&mut self, target: ObjectId, previous: Option<ObjectId>) {
        let old = self.snapshot();
        if let Some(previous) = previous {
            self.saved_states.insert(Some(previous), old.clone());
        }
        if let Some(active) = self.context_state {
            self.saved_states.insert(Some(active), old);
        }
        let restored = self
            .saved_states
            .get(&Some(target))
            .cloned()
            .unwrap_or_default();
        let saved = std::mem::take(&mut self.saved_states);
        *self = restored;
        self.context_state = Some(target);
        self.saved_states = saved;
    }
}

fn apply_slot_values<T: Clone>(
    slots: &mut BTreeMap<u32, T>,
    start_slot: u32,
    values: &[Option<T>],
) {
    if values.is_empty() {
        slots.retain(|slot, _| *slot < start_slot);
        return;
    }
    for (offset, value) in values.iter().enumerate() {
        let slot = start_slot + offset as u32;
        match value {
            Some(value) => {
                slots.insert(slot, value.clone());
            }
            None => {
                slots.remove(&slot);
            }
        }
    }
}

pub(crate) fn stage_index(stage: md::ShaderStage) -> usize {
    stage.code() as usize
}

fn apply_uav_state(
    slots: &mut BTreeMap<u32, ObjectId>,
    start_slot: u32,
    views: &[Option<ObjectId>],
) {
    if views.is_empty() {
        slots.retain(|slot, _| *slot < start_slot);
        return;
    }
    for (offset, view) in views.iter().enumerate() {
        let slot = start_slot + offset as u32;
        match view {
            Some(id) => {
                slots.insert(slot, *id);
            }
            None => {
                slots.remove(&slot);
            }
        }
    }
}

pub(super) fn apply_state_command(
    capture: &Capture,
    state: &mut D3d11DrawState,
    command: &md::Command,
    depth: u32,
) {
    match command {
        md::Command::SetInputLayout(layout) => state.input_layout = *layout,
        md::Command::SetVertexBuffers { start_slot, slots } => {
            if slots.is_empty() {
                state.vertex_buffers.retain(|slot, _| *slot < *start_slot);
            } else {
                for (offset, slot) in slots.iter().enumerate() {
                    let index = *start_slot + offset as u32;
                    match slot {
                        Some(slot) => {
                            state.vertex_buffers.insert(index, *slot);
                        }
                        None => {
                            state.vertex_buffers.remove(&index);
                        }
                    }
                }
            }
        }
        md::Command::SetIndexBuffer {
            resource,
            format,
            offset,
        } => {
            state.index_buffer = Some(*resource);
            state.index_format = *format;
            state.index_offset = *offset;
        }
        md::Command::SetPrimitiveTopology(topology) => state.topology = Some(*topology),
        md::Command::SetShader {
            stage,
            shader,
            class_instances,
        } => {
            let index = stage_index(*stage);
            state.shaders[index] = *shader;
            state.class_instances[index] = class_instances.clone();
        }
        md::Command::SetConstantBuffers {
            stage,
            start_slot,
            buffers,
        } => {
            let values: Vec<Option<D3d11ConstantBuffer>> = buffers
                .iter()
                .map(|buffer| {
                    buffer.map(|buffer| D3d11ConstantBuffer {
                        buffer,
                        first_constant: 0,
                        num_constants: None,
                    })
                })
                .collect();
            apply_slot_values(
                &mut state.constant_buffers[stage_index(*stage)],
                *start_slot,
                &values,
            );
        }
        md::Command::SetConstantBufferRanges {
            stage,
            start_slot,
            buffers,
            first_constants,
            num_constants,
        } => {
            let values: Vec<Option<D3d11ConstantBuffer>> = buffers
                .iter()
                .enumerate()
                .map(|(offset, buffer)| {
                    buffer.map(|buffer| D3d11ConstantBuffer {
                        buffer,
                        first_constant: first_constants.get(offset).copied().unwrap_or(0),
                        num_constants: num_constants
                            .get(offset)
                            .copied()
                            .filter(|count| *count != u32::MAX),
                    })
                })
                .collect();
            apply_slot_values(
                &mut state.constant_buffers[stage_index(*stage)],
                *start_slot,
                &values,
            );
        }
        md::Command::SetShaderResources {
            stage,
            start_slot,
            views,
        } => {
            apply_slot_values(
                &mut state.shader_resources[stage_index(*stage)],
                *start_slot,
                views,
            );
        }
        md::Command::SetSamplers {
            stage,
            start_slot,
            samplers,
        } => {
            let slots = &mut state.samplers[stage_index(*stage)];
            if samplers.is_empty() {
                slots.retain(|slot, _| *slot < *start_slot);
            } else {
                for (offset, sampler) in samplers.iter().enumerate() {
                    slots.insert(*start_slot + offset as u32, *sampler);
                }
            }
        }
        md::Command::SetRenderTargets {
            render_targets,
            depth_stencil,
        } => {
            state.render_targets = render_targets.clone();
            state.depth_stencil = *depth_stencil;
        }
        md::Command::SetRenderTargetsAndUnorderedAccessViews {
            render_targets: Some(render_targets),
            depth_stencil,
            uav_start_slot,
            uavs,
            ..
        } => {
            state.render_targets = render_targets.clone();
            state.depth_stencil = *depth_stencil;
            if let Some(uavs) = uavs {
                apply_uav_state(&mut state.om_uavs, *uav_start_slot, uavs);
            }
        }
        md::Command::SetRenderTargetsAndUnorderedAccessViews {
            depth_stencil: Some(depth),
            uav_start_slot,
            uavs,
            ..
        } => {
            state.depth_stencil = Some(*depth);
            if let Some(uavs) = uavs {
                apply_uav_state(&mut state.om_uavs, *uav_start_slot, uavs);
            }
        }
        md::Command::SetRenderTargetsAndUnorderedAccessViews {
            uav_start_slot,
            uavs: Some(uavs),
            ..
        } => {
            apply_uav_state(&mut state.om_uavs, *uav_start_slot, uavs);
        }
        md::Command::SetUnorderedAccessViews {
            start_slot, views, ..
        } => {
            apply_uav_state(&mut state.cs_uavs, *start_slot, views);
        }
        md::Command::SetBlendState {
            state: blend,
            factor,
            sample_mask,
        } => {
            state.blend_state = *blend;
            state.blend_factor = Some(*factor);
            state.sample_mask = *sample_mask;
        }
        md::Command::SetDepthStencilState {
            state: depth_stencil,
            stencil_ref,
        } => {
            state.depth_stencil_state = *depth_stencil;
            state.stencil_ref = *stencil_ref;
        }
        md::Command::SetRasterizerState(rasterizer) => state.rasterizer_state = *rasterizer,
        md::Command::SetViewports(viewports) => state.viewports = viewports.clone(),
        md::Command::SetScissorRects(rects) => state.scissors = rects.clone(),
        md::Command::ClearState => state.clear_pipeline(),
        md::Command::SwapDeviceContextState {
            state: target,
            previous,
        } => {
            state.swap_context_state(*target, *previous);
        }
        md::Command::ExecuteCommandList {
            list,
            restore_state,
        } => {
            if depth < 8
                && let Some(definition) = capture.command_lists.get(list)
            {
                let mut inner = state.clone();
                for command in &definition.commands {
                    apply_state_command(capture, &mut inner, command, depth + 1);
                }
                if !*restore_state {
                    *state = inner;
                }
            }
        }
        _ => {}
    }
}

pub(super) fn d3d11_state(
    capture: &Capture,
    frame: u32,
    event: u32,
) -> Result<(D3d11DrawState, &md::Command), Error> {
    let entry = capture.frames.get(&frame);
    let count = entry.map_or(0, |entry| entry.commands.len());
    if event == 0 || event as usize > count {
        return Err(Error::MissingEvent {
            path: capture.path.clone(),
            event,
        });
    }
    let commands = &entry.expect("checked frame entry exists").commands;
    let state = md::walk_command_state(
        &commands[..event as usize - 1],
        D3d11DrawState::default(),
        |_, command, state| apply_state_command(capture, state, command, 0),
    );
    Ok((state, &commands[event as usize - 1]))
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

fn view_label(capture: &Capture, view: ObjectId) -> (String, Option<ObjectId>) {
    match capture.views.get(&view) {
        Some(entry) => (
            format!(
                "view:{}(resource {})",
                crate::adapter::format::reference(view),
                crate::adapter::format::reference(entry.resource)
            ),
            Some(entry.resource),
        ),
        None => (
            format!("view:{} missing", crate::adapter::format::reference(view)),
            None,
        ),
    }
}

fn d3d11_rasterizer_report(desc: &md::RasterizerDesc) -> RasterizerStateReport {
    RasterizerStateReport {
        fill: names::d3d_fill_mode(desc.fill_mode),
        cull: names::d3d_cull_mode(desc.cull_mode),
        front_ccw: desc.front_counter_clockwise,
        depth_bias: f64::from(desc.depth_bias),
        depth_bias_clamp: Some(f64::from(desc.depth_bias_clamp)),
        slope_scaled_depth_bias: Some(f64::from(desc.slope_scaled_depth_bias)),
        depth_clip: Some(desc.depth_clip_enable),
        scissor: Some(desc.scissor_enable),
        multisample: Some(desc.multisample_enable),
        antialiased_line: Some(desc.antialiased_line_enable),
        forced_samples: desc.forced_sample_count,
        conservative: desc.conservative_raster,
    }
}

fn d3d11_blend_report(desc: &md::BlendDesc, sample_mask: u32) -> BlendStateReport {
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

fn d3d11_depth_stencil_report(desc: &md::DepthStencilDesc) -> DepthStencilStateReport {
    let face = |face: &md::StencilOpDesc| StencilFaceReport {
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

fn d3d11_rasterizer_desc(capture: &Capture, state: &D3d11DrawState) -> md::RasterizerDesc {
    match state
        .rasterizer_state
        .and_then(|id| capture.states.get(&id))
    {
        Some(md::StateObject::Rasterizer(desc)) => *desc,
        _ => md::RasterizerDesc::default(),
    }
}

fn d3d11_blend_desc(capture: &Capture, state: &D3d11DrawState) -> md::BlendDesc {
    match state.blend_state.and_then(|id| capture.states.get(&id)) {
        Some(md::StateObject::Blend(desc)) => **desc,
        _ => md::BlendDesc::default(),
    }
}

fn d3d11_depth_stencil_desc(capture: &Capture, state: &D3d11DrawState) -> md::DepthStencilDesc {
    match state
        .depth_stencil_state
        .and_then(|id| capture.states.get(&id))
    {
        Some(md::StateObject::DepthStencil(desc)) => *desc,
        _ => md::DepthStencilDesc::default(),
    }
}

fn d3d11_cbuffer_binding(
    state: &D3d11DrawState,
    index: usize,
    stage: &'static str,
    name: &str,
    space: u32,
    register: u32,
    layout_size: Option<u64>,
    report: &mut crate::DrawReport,
) {
    match state.constant_buffers[index].get(&register) {
        Some(bound) => {
            let offset = u64::from(bound.first_constant) * 16;
            let size = bound
                .num_constants
                .map(|count| u64::from(count) * 16)
                .or(layout_size);
            let detail = if bound.first_constant != 0 || bound.num_constants.is_some() {
                Some(format!(
                    "range firstConstant={} numConstants={}",
                    bound.first_constant,
                    bound
                        .num_constants
                        .map_or_else(|| "all".to_owned(), |count| count.to_string())
                ))
            } else {
                None
            };
            report.bindings.push(BindingReport {
                stage,
                kind: "cbuffer",
                set: space,
                binding: register,
                name: name.to_owned(),
                resource: Some(bound.buffer),
                offset,
                size,
                detail,
                access: None,
            });
        }
        None => report.bindings.push(BindingReport {
            stage,
            kind: "cbuffer",
            set: space,
            binding: register,
            name: name.to_owned(),
            resource: None,
            offset: 0,
            size: layout_size,
            detail: Some("unbound".to_owned()),
            access: None,
        }),
    }
}

fn d3d11_view_binding(
    capture: &Capture,
    stage: &'static str,
    kind: &'static str,
    space: u32,
    register: u32,
    name: &str,
    view: Option<ObjectId>,
    report: &mut crate::DrawReport,
) {
    let (resource, detail) = match view {
        Some(view) => match capture.views.get(&view) {
            Some(entry) => (
                Some(entry.resource),
                Some(format!(
                    "view={} format={} dimension={}",
                    crate::adapter::format::reference(view),
                    names::dxgi_format(entry.desc.format),
                    entry.desc.dimension
                )),
            ),
            None => (
                None,
                Some(format!(
                    "view={} missing",
                    crate::adapter::format::reference(view)
                )),
            ),
        },
        None => (None, Some("unbound".to_owned())),
    };
    report.bindings.push(BindingReport {
        stage,
        kind,
        set: space,
        binding: register,
        name: name.to_owned(),
        resource,
        offset: 0,
        size: None,
        detail,
        access: None,
    });
}

fn d3d11_sampler_binding(
    capture: &Capture,
    state: &D3d11DrawState,
    index: usize,
    stage: &'static str,
    space: u32,
    register: u32,
    name: &str,
    report: &mut crate::DrawReport,
) {
    let detail = match state.samplers[index].get(&register).copied() {
        Some(Some(id)) => match capture.states.get(&id) {
            Some(md::StateObject::Sampler(desc)) => {
                let max_lod = if desc.max_lod == f32::MAX {
                    "max".to_owned()
                } else {
                    crate::adapter::format::short(f64::from(desc.max_lod))
                };
                Some(format!(
                    "filter={:#x} address={}/{}/{} cmp={} lod={}..{} aniso={} bias={}",
                    desc.filter,
                    names::d3d_texture_address(desc.address_u),
                    names::d3d_texture_address(desc.address_v),
                    names::d3d_texture_address(desc.address_w),
                    names::d3d_compare_op(desc.comparison_func),
                    crate::adapter::format::short(f64::from(desc.min_lod)),
                    max_lod,
                    desc.max_anisotropy,
                    crate::adapter::format::short(f64::from(desc.mip_lod_bias))
                ))
            }
            _ => Some(format!("state={}", crate::adapter::format::reference(id))),
        },
        Some(None) => Some("default sampler".to_owned()),
        None => Some("unbound".to_owned()),
    };
    report.bindings.push(BindingReport {
        stage,
        kind: "sampler",
        set: space,
        binding: register,
        name: name.to_owned(),
        resource: None,
        offset: 0,
        size: None,
        detail,
        access: None,
    });
}

fn d3d11_add_reflection_bindings(
    capture: &Capture,
    state: &D3d11DrawState,
    stage: md::ShaderStage,
    reflection: &Reflection,
    report: &mut crate::DrawReport,
) {
    let index = stage_index(stage);
    let label = stage.name();
    let mut used_buffers = BTreeSet::new();
    for binding in &reflection.bindings {
        let (kind, _) = names::binding_kind(binding.kind);
        let slots = binding.count.max(1);
        if slots > 64 {
            let count = if binding.count == u32::MAX {
                "unbounded".to_owned()
            } else {
                slots.to_string()
            };
            report.bindings.push(BindingReport {
                stage: label,
                kind,
                set: binding.space,
                binding: binding.register,
                name: binding.name.clone(),
                resource: None,
                offset: 0,
                size: None,
                detail: Some(format!("array={count} unbound")),
                access: None,
            });
            continue;
        }
        for slot in 0..slots {
            let register = binding.register.saturating_add(slot);
            let name = if slots > 1 {
                format!("{}[{slot}]", binding.name)
            } else {
                binding.name.clone()
            };
            match binding.kind {
                BindingKind::UniformBuffer => {
                    used_buffers.insert((binding.space, binding.register));
                    let layout_size = reflection
                        .constant_buffers
                        .iter()
                        .find(|buffer| buffer.space == binding.space && buffer.name == binding.name)
                        .or_else(|| {
                            reflection.constant_buffers.iter().find(|buffer| {
                                buffer.space == binding.space && buffer.register == binding.register
                            })
                        })
                        .map(|buffer| u64::from(buffer.layout.size()));
                    d3d11_cbuffer_binding(
                        state,
                        index,
                        label,
                        &name,
                        binding.space,
                        register,
                        layout_size,
                        report,
                    );
                }
                BindingKind::Sampler { .. } => {
                    d3d11_sampler_binding(
                        capture,
                        state,
                        index,
                        label,
                        binding.space,
                        register,
                        &name,
                        report,
                    );
                }
                BindingKind::StorageBuffer { read_only: false }
                | BindingKind::StorageImage { read_only: false } => {
                    let view = match stage {
                        md::ShaderStage::Pixel => state.om_uavs.get(&register).copied(),
                        md::ShaderStage::Compute => state.cs_uavs.get(&register).copied(),
                        _ => None,
                    };
                    d3d11_view_binding(
                        capture,
                        label,
                        "uav",
                        binding.space,
                        register,
                        &name,
                        view,
                        report,
                    );
                }
                _ => {
                    let view = state.shader_resources[index].get(&register).copied();
                    d3d11_view_binding(
                        capture,
                        label,
                        kind,
                        binding.space,
                        register,
                        &name,
                        view,
                        report,
                    );
                }
            }
        }
    }
    for buffer in &reflection.constant_buffers {
        if used_buffers.contains(&(buffer.space, buffer.register)) {
            continue;
        }
        d3d11_cbuffer_binding(
            state,
            index,
            label,
            &buffer.name,
            buffer.space,
            buffer.register,
            Some(u64::from(buffer.layout.size())),
            report,
        );
    }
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
    md::walk_command_state(
        &entry.commands,
        D3d11DrawState::default(),
        |index, command, state| {
            let event = index as u32 + 1;
            if let Some(indices) = by_event.get(&event) {
                let mut candidates = Vec::new();
                for view in state.render_targets.iter().flatten() {
                    if let Some(entry) = capture.views.get(view) {
                        candidates.push(entry.resource);
                    }
                }
                if let Some(view) = state.depth_stencil
                    && let Some(entry) = capture.views.get(&view)
                {
                    candidates.push(entry.resource);
                }
                for &index in indices {
                    result[index] = candidates.clone();
                }
            }
            apply_state_command(capture, state, command, 0);
        },
    );
    result
}

pub fn draw_report(capture: &Capture, frame: u32, event: u32) -> Result<crate::DrawReport, Error> {
    let (state, command) = d3d11_state(capture, frame, event)?;
    let mut cache = super::cache::Cache::new(capture);
    draw_report_with_state(capture, frame, event, command, &state, &mut cache)
}

pub(crate) fn draw_report_with_state(
    capture: &Capture,
    frame: u32,
    event: u32,
    command: &md::Command,
    state: &D3d11DrawState,
    cache: &mut super::cache::Cache,
) -> Result<crate::DrawReport, Error> {
    let mut report = crate::DrawReport::new(
        frame,
        event,
        crate::adapter::d3d11::command_description(command),
    );
    let compute = matches!(
        command,
        md::Command::Dispatch { .. } | md::Command::DispatchIndirect { .. }
    );
    report.pipeline = if compute {
        state.shaders[stage_index(md::ShaderStage::Compute)]
    } else {
        state.shaders[stage_index(md::ShaderStage::Vertex)]
    };
    if report.pipeline.is_some() {
        report.pipeline_kind = Some(if compute {
            "pipeline-compute".to_owned()
        } else {
            "pipeline-graphics".to_owned()
        });
        let shader = |stage: md::ShaderStage| {
            state.shaders[stage_index(stage)]
                .map_or_else(|| "none".to_owned(), crate::adapter::format::reference)
        };
        report.pipeline_detail = Some(format!(
            "vs={} ps={} gs={} hs={} ds={} cs={} input={} topology={}",
            shader(md::ShaderStage::Vertex),
            shader(md::ShaderStage::Pixel),
            shader(md::ShaderStage::Geometry),
            shader(md::ShaderStage::Hull),
            shader(md::ShaderStage::Domain),
            shader(md::ShaderStage::Compute),
            state
                .input_layout
                .map_or_else(|| "none".to_owned(), crate::adapter::format::reference),
            state
                .topology
                .map_or_else(|| "none".to_owned(), |value| value.to_string())
        ));
    }
    for target in state.render_targets.iter().flatten() {
        let (label, resource) = view_label(capture, *target);
        report
            .render_targets
            .push(AttachmentReport { label, resource });
    }
    if let Some(depth) = state.depth_stencil {
        let (label, resource) = view_label(capture, depth);
        report.depth = Some(AttachmentReport { label, resource });
    }
    report.topology = state.topology;
    if let Some(context_state) = state.context_state
        && let Some(desc) = capture.context_states.get(&context_state)
    {
        let emulated = desc
            .emulated_interface
            .map_or_else(|| "none".to_owned(), guid_text);
        let levels = desc
            .feature_levels
            .iter()
            .map(|level| format!("{level:#x}"))
            .collect::<Vec<_>>()
            .join(",");
        report.facts.push(format!(
            "context-state {} chosen-feature-level {:#x} flags {:#x} sdk {} emulated {emulated} feature-levels {levels}",
            crate::adapter::format::reference(context_state),
            desc.chosen_feature_level,
            desc.flags,
            desc.sdk_version
        ));
    }
    report.viewports = state.viewports.len();
    report.scissors = state.scissors.len();
    report.stencil_ref = state.stencil_ref;
    report.blend_factor = state.blend_factor;
    let rasterizer = d3d11_rasterizer_desc(capture, state);
    report.rasterizer = Some(d3d11_rasterizer_report(&rasterizer));
    let blend = d3d11_blend_desc(capture, state);
    report.blend = Some(d3d11_blend_report(&blend, state.sample_mask));
    let depth_stencil = d3d11_depth_stencil_desc(capture, state);
    report.depth_stencil = Some(d3d11_depth_stencil_report(&depth_stencil));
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
    if let Some(layout_id) = state.input_layout
        && let Some(layout) = capture.input_layouts.get(&layout_id)
    {
        crate::adapter::d3d12::vertex_input_lines(&layout.elements, &mut report.extra);
    }
    let stages: &[md::ShaderStage] = if compute {
        &[md::ShaderStage::Compute]
    } else {
        &[
            md::ShaderStage::Vertex,
            md::ShaderStage::Hull,
            md::ShaderStage::Domain,
            md::ShaderStage::Geometry,
            md::ShaderStage::Pixel,
        ]
    };
    for stage in stages {
        let Some(shader_id) = state.shaders[stage_index(*stage)] else {
            continue;
        };
        let Ok(Some(reflection)) = cache.reflection(shader_id, super::access::shader_stage(*stage))
        else {
            continue;
        };
        let start = report.bindings.len();
        d3d11_add_reflection_bindings(capture, state, *stage, &reflection, &mut report);
        if let Some(access) = cache.access(shader_id).filter(|access| access.complete) {
            annotate_bindings_access(&mut report.bindings[start..], &access);
        }
    }
    for stage in stages {
        let index = stage_index(*stage);
        for (binding, instance) in state.class_instances[index].iter().enumerate() {
            let (name, detail) = match instance.and_then(|id| {
                capture
                    .class_instances
                    .get(&id)
                    .map(|(linkage, desc)| (id, *linkage, desc))
            }) {
                Some((id, linkage, desc)) => {
                    let detail = match desc {
                        md::ClassInstanceDesc::Named { index, .. } => {
                            format!(
                                "instance={} linkage={} named-index={index}",
                                crate::adapter::format::reference(id),
                                crate::adapter::format::reference(linkage)
                            )
                        }
                        md::ClassInstanceDesc::Created {
                            constant_buffer_offset,
                            constant_vector_offset,
                            texture_offset,
                            sampler_offset,
                            ..
                        } => format!(
                            "instance={} linkage={} cb={constant_buffer_offset} cv={constant_vector_offset} texture={texture_offset} sampler={sampler_offset}",
                            crate::adapter::format::reference(id),
                            crate::adapter::format::reference(linkage)
                        ),
                    };
                    (desc_name(desc).to_owned(), Some(detail))
                }
                None => ("-".to_owned(), None),
            };
            report.bindings.push(BindingReport {
                stage: stage.name(),
                kind: "class-instance",
                set: 0,
                binding: binding as u32,
                name,
                resource: None,
                offset: 0,
                size: None,
                detail,
                access: None,
            });
        }
    }
    if let Some(Some(resource)) = state.index_buffer {
        report.index_buffer = Some(IndexStream {
            resource,
            offset: u64::from(state.index_offset),
            format: state.index_format,
        });
    }
    for (slot, binding) in &state.vertex_buffers {
        report.vertex_buffers.push(VertexStream {
            binding: *slot,
            resource: binding.resource,
            offset: u64::from(binding.offset),
            size: None,
            stride: u64::from(binding.stride),
        });
    }
    let mut access_state = state.clone();
    let mut dynamic = Vec::new();
    let accesses = command_accesses(
        capture,
        command,
        &mut access_state,
        0,
        cache,
        None,
        &mut dynamic,
    );
    let unique: BTreeSet<u32> = accesses
        .iter()
        .map(|access| access.resource.raw())
        .collect();
    report.resources = unique.into_iter().map(ObjectId::from_raw).collect();
    Ok(report)
}

pub fn draw_text(capture: &Capture, frame: u32, event: u32) -> Result<String, Error> {
    let report = draw_report(capture, frame, event)?;
    Ok(crate::adapter::query_report::draw_text(&report))
}

fn interface_stages_for_state(
    state: &D3d11DrawState,
    cache: &mut super::cache::Cache,
) -> Vec<crate::view::GeometryStageView> {
    let stages = [
        (md::ShaderStage::Vertex, QueryShaderStage::Vertex),
        (md::ShaderStage::Hull, QueryShaderStage::TessellationControl),
        (
            md::ShaderStage::Domain,
            QueryShaderStage::TessellationEvaluation,
        ),
        (md::ShaderStage::Geometry, QueryShaderStage::Geometry),
        (md::ShaderStage::Pixel, QueryShaderStage::Fragment),
    ];
    let mut views = Vec::new();
    for (stage, shader_stage) in stages {
        let Some(shader_id) = state.shaders[stage_index(stage)] else {
            continue;
        };
        let Some(view) = cache.stage_view(shader_id, shader_stage) else {
            continue;
        };
        views.push((*view).clone());
    }
    views
}

pub(crate) fn interface_stages_cached(
    state: &D3d11DrawState,
    cache: &mut super::cache::Cache,
) -> Vec<crate::view::GeometryStageView> {
    interface_stages_for_state(state, cache)
}

pub fn interface_stages(
    capture: &Capture,
    frame: u32,
    event: u32,
) -> Vec<crate::view::GeometryStageView> {
    let Ok((state, _)) = d3d11_state(capture, frame, event) else {
        return Vec::new();
    };
    let mut cache = super::cache::Cache::new(capture);
    interface_stages_for_state(&state, &mut cache)
}

fn geometry_stages(
    capture: &Capture,
    frame: u32,
    event: u32,
) -> Vec<crate::view::GeometryStageView> {
    let Ok((state, _)) = d3d11_state(capture, frame, event) else {
        return Vec::new();
    };
    let mut cache = super::cache::Cache::new(capture);
    let stages = [
        (md::ShaderStage::Vertex, QueryShaderStage::Vertex),
        (md::ShaderStage::Hull, QueryShaderStage::TessellationControl),
        (
            md::ShaderStage::Domain,
            QueryShaderStage::TessellationEvaluation,
        ),
        (md::ShaderStage::Geometry, QueryShaderStage::Geometry),
    ];
    let mut views = Vec::new();
    for (stage, shader_stage) in stages {
        let Some(shader_id) = state.shaders[stage_index(stage)] else {
            continue;
        };
        let Some(view) = cache.stage_view(shader_id, shader_stage) else {
            continue;
        };
        views.push((*view).clone());
    }
    views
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
    let mut findings = Vec::new();
    md::walk_command_state(
        &entry.commands,
        D3d11DrawState::default(),
        |index, command, state| {
            let event_id = index as u32 + 1;
            if event_kind(command) == crate::EventKind::Draw {
                findings.extend(crate::shader_interface::interface_findings(
                    event_id,
                    &interface_stages_for_state(state, cache),
                ));
            }
            apply_state_command(capture, state, command, 0);
        },
    );
    crate::shader_interface::dedupe_interface_findings(findings)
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
    out: Option<&std::path::Path>,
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
    let stages = geometry_stages(capture, frame, event);
    let vertex_semantics = vertex_input_semantics(&stages);
    if let Some(out) = out {
        let (text, export) = crate::adapter::d3d11::mesh::export_obj_text(
            capture, frame, event, validate, instance, out, stage, cage, force,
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
    let query = query_frame(capture, frame);
    let writes = BufferWriteSpans::from_query(&query);
    let position =
        BufferWriteSpans::position(&query, event).ok_or_else(|| Error::MissingEvent {
            path: capture.path.clone(),
            event,
        })?;
    let mut buffers = EventBuffers::new(capture, frame, event, position, &writes);
    let (state, command) = d3d11_state(capture, frame, event)?;
    let input = geometry_input(
        capture,
        frame,
        event,
        command,
        &state,
        &mut buffers,
        vertex_semantics.as_deref(),
    )?;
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
    out: Option<&std::path::Path>,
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
    out: Option<&std::path::Path>,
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
    geometry_issues_with_query(capture, frame, &query)
}

pub fn geometry_issues_with_query(
    capture: &Capture,
    frame: u32,
    query: &QueryFrame,
) -> Result<Vec<GeometryIssue>, Error> {
    let writes = BufferWriteSpans::from_query(query);
    let Some(entry) = capture.frames.get(&frame) else {
        return Ok(Vec::new());
    };
    let mut tracker = BufferTracker::new(capture, frame);
    let mut cache = super::cache::Cache::new(capture);
    let mut issues = Vec::new();
    md::walk_command_state(
        &entry.commands,
        D3d11DrawState::default(),
        |position, command, state| {
            let Some(event) = query.events.get(position) else {
                return;
            };
            if matches!(
                event.kind,
                crate::EventKind::Draw | crate::EventKind::ExecuteIndirect
            ) {
                let stages = interface_stages_for_state(state, &mut cache);
                let vertex_semantics = vertex_input_semantics(&stages);
                let mut buffers = EventBuffers::tracked(
                    capture,
                    frame,
                    event.id,
                    position,
                    &writes,
                    tracker.contents(),
                );
                let input = geometry_input(
                    capture,
                    frame,
                    event.id,
                    command,
                    state,
                    &mut buffers,
                    vertex_semantics.as_deref(),
                );
                if let Ok(input) = input
                    && buffers.ensure(&input.ranges()).is_ok()
                {
                    if let Some(issue) = empty_draw(event.id, &event.label, &input.draws) {
                        issues.push(issue);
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
                }
            }
            apply_state_command(capture, state, command, 0);
            tracker.apply(event, command);
        },
    );
    Ok(issues)
}

struct BufferTracker<'a> {
    capture: &'a Capture,
    frame: u32,
    contents: BTreeMap<ObjectId, Option<Vec<u8>>>,
}

impl<'a> BufferTracker<'a> {
    fn new(capture: &'a Capture, frame: u32) -> Self {
        Self {
            capture,
            frame,
            contents: BTreeMap::new(),
        }
    }

    fn contents(&self) -> &BTreeMap<ObjectId, Option<Vec<u8>>> {
        &self.contents
    }

    fn width(&self, resource: ObjectId) -> Option<usize> {
        match &self.capture.resources.get(&resource)?.resource.kind {
            md::ResourceKind::Buffer(buffer) => usize::try_from(buffer.byte_width).ok(),
            _ => None,
        }
    }

    fn ensure(&mut self, resource: ObjectId) {
        if !self.contents.contains_key(&resource) {
            let start = self
                .capture
                .content(self.frame, resource, godray_model::ContentStage::Start)
                .map(<[u8]>::to_vec);
            self.contents.insert(resource, start);
        }
    }

    fn invalidate(&mut self, resource: ObjectId) {
        self.contents.insert(resource, None);
    }

    fn apply(&mut self, event: &Event, command: &md::Command) {
        let tracked_write = match command {
            md::Command::MapWrite {
                resource,
                subresource,
                data,
                ..
            } if *subresource == 0 && self.width(*resource) == Some(data.len()) => {
                self.contents.insert(*resource, Some(data.clone()));
                Some(*resource)
            }
            md::Command::UpdateSubresource {
                destination,
                destination_subresource,
                destination_box,
                data,
            }
            | md::Command::UpdateSubresource1 {
                destination,
                destination_subresource,
                destination_box,
                data,
                ..
            } => {
                self.update(
                    *destination,
                    *destination_subresource,
                    destination_box.as_ref(),
                    data,
                );
                Some(*destination)
            }
            md::Command::CopyResource {
                destination,
                source,
            } => {
                self.copy(*destination, *source);
                Some(*destination)
            }
            md::Command::CopySubresourceRegion {
                destination,
                destination_subresource,
                destination_x,
                source,
                source_subresource,
                source_box,
                ..
            }
            | md::Command::CopySubresourceRegion1 {
                destination,
                destination_subresource,
                destination_x,
                source,
                source_subresource,
                source_box,
                ..
            } => {
                self.copy_region(
                    *destination,
                    *destination_subresource,
                    *destination_x,
                    *source,
                    *source_subresource,
                    source_box.as_ref(),
                );
                Some(*destination)
            }
            _ => None,
        };
        for access in &event.accesses {
            if !access.access.is_write() || tracked_write == Some(access.resource) {
                continue;
            }
            if self.width(access.resource).is_some() {
                self.invalidate(access.resource);
            }
        }
    }

    fn update(
        &mut self,
        destination: ObjectId,
        subresource: u32,
        destination_box: Option<&godray_model::direct3d::Box3D>,
        data: &[u8],
    ) {
        let Some(width) = self.width(destination) else {
            return;
        };
        let range = if subresource != 0 {
            None
        } else {
            match destination_box {
                Some(region)
                    if region.top == 0
                        && region.front == 0
                        && region.bottom == 1
                        && region.back == 1
                        && region.right >= region.left =>
                {
                    let start = region.left as usize;
                    let length = (region.right - region.left) as usize;
                    start
                        .checked_add(length)
                        .filter(|end| *end <= width && length == data.len())
                        .map(|end| (start, end))
                }
                Some(_) => None,
                None => (width == data.len()).then_some((0, width)),
            }
        };
        let Some((start, end)) = range else {
            self.invalidate(destination);
            return;
        };
        self.ensure(destination);
        let written = match self.contents.get_mut(&destination) {
            Some(Some(buffer)) => {
                buffer[start..end].copy_from_slice(data);
                true
            }
            _ => false,
        };
        if !written {
            self.invalidate(destination);
        }
    }

    fn copy(&mut self, destination: ObjectId, source: ObjectId) {
        let Some(destination_width) = self.width(destination) else {
            return;
        };
        if self.width(source) != Some(destination_width) {
            self.invalidate(destination);
            return;
        }
        self.ensure(source);
        let data = self
            .contents
            .get(&source)
            .and_then(Option::as_deref)
            .map(<[u8]>::to_vec);
        match data {
            Some(data) => {
                self.contents.insert(destination, Some(data));
            }
            None => self.invalidate(destination),
        }
    }

    fn copy_region(
        &mut self,
        destination: ObjectId,
        destination_subresource: u32,
        destination_x: u32,
        source: ObjectId,
        source_subresource: u32,
        source_box: Option<&godray_model::direct3d::Box3D>,
    ) {
        let Some(destination_width) = self.width(destination) else {
            return;
        };
        let Some(source_width) = self.width(source) else {
            self.invalidate(destination);
            return;
        };
        if destination_subresource != 0 || source_subresource != 0 {
            self.invalidate(destination);
            return;
        }
        let range = match source_box {
            Some(region)
                if region.top == 0
                    && region.front == 0
                    && region.bottom == 1
                    && region.back == 1
                    && region.right >= region.left
                    && region.right as usize <= source_width =>
            {
                Some((region.left as usize, region.right as usize))
            }
            Some(_) => None,
            None => Some((0, source_width)),
        };
        let Some((source_start, source_end)) = range else {
            self.invalidate(destination);
            return;
        };
        let Ok(offset) = usize::try_from(destination_x) else {
            self.invalidate(destination);
            return;
        };
        let Some(end) = offset.checked_add(source_end - source_start) else {
            self.invalidate(destination);
            return;
        };
        if end > destination_width {
            self.invalidate(destination);
            return;
        }
        self.ensure(source);
        let Some(data) = self
            .contents
            .get(&source)
            .and_then(Option::as_deref)
            .and_then(|data| data.get(source_start..source_end))
            .map(<[u8]>::to_vec)
        else {
            self.invalidate(destination);
            return;
        };
        self.ensure(destination);
        let written = match self.contents.get_mut(&destination) {
            Some(Some(buffer)) => {
                buffer[offset..end].copy_from_slice(&data);
                true
            }
            _ => false,
        };
        if !written {
            self.invalidate(destination);
        }
    }
}

fn vertex_input_semantics(stages: &[crate::view::GeometryStageView]) -> Option<Vec<String>> {
    let stage = stages.iter().find(|stage| stage.stage == "vertex")?;
    Some(
        stage
            .inputs
            .iter()
            .filter(|column| column.builtin.is_none())
            .filter_map(|column| column.semantic.clone())
            .collect(),
    )
}

fn input_semantic_used(element: &md::InputElement, semantics: Option<&[String]>) -> bool {
    semantics.is_none_or(|semantics| {
        let semantic = format!("{}{}", element.semantic_name, element.semantic_index);
        semantics
            .iter()
            .any(|candidate| candidate.eq_ignore_ascii_case(&semantic))
    })
}

fn draw_state_parts(
    capture: &Capture,
    state: &D3d11DrawState,
    semantics: Option<&[String]>,
) -> Result<
    (
        Vec<crate::geometry::Attribute>,
        Vec<crate::geometry::Binding>,
    ),
    Error,
> {
    let Some(layout_id) = state.input_layout else {
        return Ok((Vec::new(), Vec::new()));
    };
    let layout = capture.input_layouts.get(&layout_id).ok_or_else(|| {
        d3d_error(format!(
            "Direct3D 11 input layout {} is missing",
            layout_id.raw()
        ))
    })?;
    let mut next_offset: BTreeMap<u32, u32> = BTreeMap::new();
    let mut used = Vec::new();
    for element in &layout.elements {
        let offset = if element.aligned_byte_offset == u32::MAX {
            *next_offset.entry(element.input_slot).or_insert(0)
        } else {
            element.aligned_byte_offset
        };
        let pixel_format = PixelFormat::from_dxgi_code(element.format);
        let end = offset.saturating_add(pixel_format.map_or(0, |format| format.block().bytes));
        next_offset.insert(element.input_slot, end);
        if input_semantic_used(element, semantics) {
            used.push((element, offset));
        }
    }
    let mut attributes = Vec::with_capacity(used.len());
    for (location, (element, offset)) in used.iter().enumerate() {
        let format = PixelFormat::from_dxgi_code(element.format).ok_or_else(|| {
            d3d_error(format!(
                "vertex attribute {location} uses Direct3D 11 format 0x{:x}, which geometry cannot decode",
                element.format
            ))
        })?;
        attributes.push(crate::geometry::Attribute {
            location: location as u32,
            binding: element.input_slot,
            offset: u64::from(*offset),
            format,
        });
    }
    let mut bindings = Vec::new();
    for (slot, binding) in &state.vertex_buffers {
        let per_instance = used
            .iter()
            .any(|(element, _)| element.input_slot == *slot && element.input_slot_class == 1);
        let divisor = used
            .iter()
            .filter(|(element, _)| element.input_slot == *slot)
            .map(|(element, _)| element.instance_data_step_rate.max(1))
            .max()
            .unwrap_or(1);
        bindings.push(crate::geometry::Binding {
            binding: *slot,
            buffer: binding.resource,
            offset: u64::from(binding.offset),
            stride: u64::from(binding.stride),
            per_instance,
            divisor,
        });
    }
    Ok((attributes, bindings))
}

fn geometry_index(
    state: &D3d11DrawState,
    event: u32,
    indexed: bool,
) -> Result<Option<crate::geometry::IndexBinding>, Error> {
    if !indexed {
        return Ok(None);
    }
    let resource = match state.index_buffer {
        Some(Some(resource)) => resource,
        _ => {
            return Err(Error::GeometryQuery(
                crate::geometry::Error::MissingIndexBuffer { event },
            ));
        }
    };
    let format = match state.index_format {
        57 => crate::geometry::IndexFormat::U16,
        42 => crate::geometry::IndexFormat::U32,
        62 => crate::geometry::IndexFormat::U8,
        code => {
            return Err(Error::GeometryQuery(
                crate::geometry::Error::UnsupportedIndexType { event, bytes: code },
            ));
        }
    };
    Ok(Some(crate::geometry::IndexBinding {
        buffer: resource,
        offset: u64::from(state.index_offset),
        format,
    }))
}

struct GeometryDraw {
    parameters: DrawParameters,
    attributes: Vec<crate::geometry::Attribute>,
    bindings: Vec<crate::geometry::Binding>,
    index: Option<crate::geometry::IndexBinding>,
    indexed: bool,
    indirect: bool,
    topology: Option<crate::geometry::Topology>,
}

fn geometry_draw_command(command: &md::Command) -> bool {
    matches!(
        command,
        md::Command::Draw { .. }
            | md::Command::DrawIndexed { .. }
            | md::Command::DrawInstanced { .. }
            | md::Command::DrawIndexedInstanced { .. }
            | md::Command::DrawInstancedIndirect { .. }
            | md::Command::DrawIndexedInstancedIndirect { .. }
            | md::Command::DrawAuto
    )
}

fn command_draw(
    capture: &Capture,
    frame: u32,
    event: u32,
    command: &md::Command,
    state: &D3d11DrawState,
    buffers: &mut EventBuffers<'_>,
    prefix: &[md::Command],
    semantics: Option<&[String]>,
) -> Result<GeometryDraw, Error> {
    let (indexed, indirect, parameters) = match command {
        md::Command::Draw { .. }
        | md::Command::DrawIndexed { .. }
        | md::Command::DrawInstanced { .. }
        | md::Command::DrawIndexedInstanced { .. } => (
            matches!(
                command,
                md::Command::DrawIndexed { .. } | md::Command::DrawIndexedInstanced { .. }
            ),
            false,
            direct_draw_parameters(command).expect("draw parameters"),
        ),
        md::Command::DrawInstancedIndirect { buffer, offset } => {
            buffers.ensure(&[*buffer])?;
            let data = buffers.data(*buffer)?;
            let values = read_words(data, u64::from(*offset), 4, *buffer, event)?;
            (
                false,
                true,
                DrawParameters::direct(values[0], 0, values[1], values[2], 0, 0, values[3]),
            )
        }
        md::Command::DrawIndexedInstancedIndirect { buffer, offset } => {
            buffers.ensure(&[*buffer])?;
            let data = buffers.data(*buffer)?;
            let values = read_words(data, u64::from(*offset), 5, *buffer, event)?;
            (
                true,
                true,
                DrawParameters::direct(
                    0,
                    values[0],
                    values[1],
                    0,
                    values[2],
                    values[3] as i32,
                    values[4],
                ),
            )
        }
        md::Command::DrawAuto => {
            let target = state
                .vertex_buffers
                .get(&0)
                .map(|binding| binding.resource)
                .ok_or_else(|| {
                    d3d_error(format!(
                        "Direct3D 11 event {event} draw-auto has no vertex buffer bound at slot 0"
                    ))
                })?;
            let vertices =
                godray_direct3d::stream_output_vertices_d3d11(capture, frame, false, prefix)?;
            let count = vertices.get(&target).copied().unwrap_or(0);
            let count = u32::try_from(count)
                .map_err(|_| d3d_error("Direct3D 11 draw-auto vertex count overflow"))?;
            (
                false,
                false,
                DrawParameters::direct(count, 0, 1, 0, 0, 0, 0),
            )
        }
        _ => {
            return Err(d3d_error(format!("event {event} is not a draw")));
        }
    };
    let (attributes, bindings) = draw_state_parts(capture, state, semantics)?;
    let index = geometry_index(state, event, indexed)?;
    Ok(GeometryDraw {
        parameters,
        attributes,
        bindings,
        index,
        indexed,
        indirect,
        topology: state
            .topology
            .and_then(crate::geometry::Topology::from_direct3d),
    })
}

fn collect_command_list_draws(
    capture: &Capture,
    frame: u32,
    event: u32,
    list_id: ObjectId,
    state: &mut D3d11DrawState,
    buffers: &mut EventBuffers<'_>,
    prefix: &mut Vec<md::Command>,
    depth: u32,
    out: &mut Vec<GeometryDraw>,
    semantics: Option<&[String]>,
) -> Result<(), Error> {
    if depth >= 8 {
        return Err(d3d_error(
            "Direct3D 11 command list nesting exceeds 8 levels",
        ));
    }
    let definition = capture.command_lists.get(&list_id).ok_or_else(|| {
        d3d_error(format!(
            "Direct3D 11 command list {} is missing in capture",
            list_id.raw()
        ))
    })?;
    for command in &definition.commands {
        match command {
            md::Command::ExecuteCommandList {
                list,
                restore_state,
            } => {
                let mut inner = state.clone();
                let mut inner_prefix = prefix.clone();
                collect_command_list_draws(
                    capture,
                    frame,
                    event,
                    *list,
                    &mut inner,
                    buffers,
                    &mut inner_prefix,
                    depth + 1,
                    out,
                    semantics,
                )?;
                if !*restore_state {
                    *state = inner;
                }
                prefix.push(command.clone());
            }
            _ if geometry_draw_command(command) => {
                out.push(command_draw(
                    capture, frame, event, command, state, buffers, prefix, semantics,
                )?);
                prefix.push(command.clone());
            }
            _ => {
                apply_state_command(capture, state, command, depth + 1);
                prefix.push(command.clone());
            }
        }
    }
    Ok(())
}

fn geometry_input(
    capture: &Capture,
    frame: u32,
    event: u32,
    command: &md::Command,
    state: &D3d11DrawState,
    buffers: &mut EventBuffers<'_>,
    semantics: Option<&[String]>,
) -> Result<crate::geometry::Input, Error> {
    let mut draws = Vec::new();
    match command {
        md::Command::ExecuteCommandList { list, .. } => {
            let frame_commands: Vec<md::Command> = capture
                .frames
                .get(&frame)
                .map(|entry| entry.commands[..event as usize - 1].to_vec())
                .unwrap_or_default();
            let mut state = state.clone();
            let mut prefix = frame_commands;
            collect_command_list_draws(
                capture,
                frame,
                event,
                *list,
                &mut state,
                buffers,
                &mut prefix,
                0,
                &mut draws,
                semantics,
            )?;
            if draws.is_empty() {
                return Err(d3d_error(format!("event {event} issues no draw")));
            }
        }
        _ if geometry_draw_command(command) => {
            let prefix: &[md::Command] = if matches!(command, md::Command::DrawAuto) {
                capture
                    .frames
                    .get(&frame)
                    .map(|entry| &entry.commands[..event as usize - 1])
                    .unwrap_or(&[])
            } else {
                &[]
            };
            draws.push(command_draw(
                capture, frame, event, command, state, buffers, prefix, semantics,
            )?);
        }
        _ => return Err(d3d_error(format!("event {event} is not a draw"))),
    }
    let label = crate::adapter::d3d11::command_description(command);
    if draws.len() == 1 {
        let draw = draws.remove(0);
        return Ok(crate::geometry::Input {
            event,
            label,
            indexed: draw.indexed,
            indirect: draw.indirect,
            draws: vec![draw.parameters],
            attributes: draw.attributes,
            bindings: draw.bindings,
            index: draw.index,
            restart: None,
            topology: draw.topology,
            draw_states: BTreeMap::new(),
        });
    }
    let mut indexed = false;
    let mut indirect = false;
    let mut parameters = Vec::with_capacity(draws.len());
    let mut draw_states = BTreeMap::new();
    for (sub, draw) in draws.into_iter().enumerate() {
        let sub = sub as u32;
        indexed |= draw.indexed;
        indirect |= draw.indirect;
        let mut draw_parameters = draw.parameters;
        draw_parameters.sub = sub;
        parameters.push(draw_parameters);
        draw_states.insert(
            sub,
            crate::geometry::DrawState {
                indexed: draw.indexed,
                attributes: Some(draw.attributes),
                bindings: draw.bindings,
                index: draw.index,
                restart: None,
                topology: draw.topology,
            },
        );
    }
    Ok(crate::geometry::Input {
        event,
        label,
        indexed,
        indirect,
        draws: parameters,
        attributes: Vec::new(),
        bindings: Vec::new(),
        index: None,
        restart: None,
        topology: None,
        draw_states,
    })
}

fn read_words(
    data: &[u8],
    offset: u64,
    count: usize,
    buffer: ObjectId,
    event: u32,
) -> Result<Vec<u32>, Error> {
    let start = usize::try_from(offset).map_err(|_| {
        d3d_error(format!(
            "Direct3D 11 indirect draw {} offset overflow",
            event
        ))
    })?;
    let end = start.checked_add(count * 4).ok_or_else(|| {
        d3d_error(format!(
            "Direct3D 11 indirect draw {} offset overflow",
            event
        ))
    })?;
    if end > data.len() {
        return Err(d3d_error(format!(
            "Direct3D 11 indirect draw {event} reads past the {}-byte buffer {}",
            data.len(),
            buffer.raw()
        )));
    }
    Ok((0..count)
        .map(|index| {
            let at = start + index * 4;
            u32::from_le_bytes(data[at..at + 4].try_into().expect("four bytes"))
        })
        .collect())
}

pub fn pipelines(capture: &Capture) -> Vec<PipelineInfo> {
    let mut pipelines = Vec::new();
    for &id in &capture.class_linkages {
        pipelines.push(PipelineInfo {
            id,
            kind: "class-linkage".to_owned(),
            fields: Vec::new(),
        });
    }
    for (id, shader) in &capture.shaders {
        let mut fields = vec![
            ("stage".to_owned(), shader.stage.name().to_owned()),
            ("bytes".to_owned(), shader.bytecode.len().to_string()),
        ];
        if shader.stream_output.is_some() {
            fields.push(("streamOutput".to_owned(), "true".to_owned()));
        }
        if let Some(linkage) = shader.class_linkage {
            fields.push(("linkage".to_owned(), linkage.raw().to_string()));
        }
        pipelines.push(PipelineInfo {
            id: *id,
            kind: "shader".to_owned(),
            fields,
        });
    }
    for (id, (linkage, desc)) in &capture.class_instances {
        let mut fields = vec![
            ("linkage".to_owned(), linkage.raw().to_string()),
            (
                "name".to_owned(),
                crate::adapter::format::quote(desc_name(desc)),
            ),
        ];
        match desc {
            md::ClassInstanceDesc::Named { index, .. } => {
                fields.push(("index".to_owned(), index.to_string()));
            }
            md::ClassInstanceDesc::Created {
                constant_buffer_offset,
                constant_vector_offset,
                texture_offset,
                sampler_offset,
                ..
            } => {
                fields.push(("cbOffset".to_owned(), constant_buffer_offset.to_string()));
                fields.push(("cvOffset".to_owned(), constant_vector_offset.to_string()));
                fields.push(("textureOffset".to_owned(), texture_offset.to_string()));
                fields.push(("samplerOffset".to_owned(), sampler_offset.to_string()));
            }
        }
        pipelines.push(PipelineInfo {
            id: *id,
            kind: "class-instance".to_owned(),
            fields,
        });
    }
    pipelines
}

fn desc_name(desc: &md::ClassInstanceDesc) -> &str {
    match desc {
        md::ClassInstanceDesc::Named { name, .. } | md::ClassInstanceDesc::Created { name, .. } => {
            name
        }
    }
}

pub fn pipelines_text(capture: &Capture, limit: Option<usize>) -> String {
    crate::adapter::query_report::pipelines_text(&pipelines(capture), limit)
}

pub fn submissions(capture: &Capture, frame: u32) -> Vec<SubmissionInfo> {
    let Some(entry) = capture.frames.get(&frame) else {
        return Vec::new();
    };
    let mut rows = vec![SubmissionInfo {
        family: None,
        sequence: 1,
        kind: "execute".to_owned(),
        queue: "q0".to_owned(),
        detail: format!("commands {}", entry.commands.len()),
    }];
    if let Some(present) = entry.present {
        rows.push(SubmissionInfo {
            family: None,
            sequence: 2,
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

pub fn submissions_text(capture: &Capture, frame: u32, limit: Option<usize>) -> String {
    crate::adapter::query_report::submissions_text(&submissions(capture, frame), limit)
}

pub fn timing(capture: &Capture, frame: u32) -> Option<TimingInfo> {
    let entry = capture.frames.get(&frame)?;
    if entry.query_results.is_empty() {
        return None;
    }
    let frequency = entry.query_results.iter().find_map(|result| {
        if result.query_type != 3 || result.data.len() < 16 {
            return None;
        }
        let frequency = u64::from_le_bytes(
            result.data[0..8]
                .try_into()
                .expect("timestamp disjoint frequency bytes"),
        );
        let disjoint = u32::from_le_bytes(
            result.data[8..12]
                .try_into()
                .expect("timestamp disjoint flag bytes"),
        ) != 0;
        (frequency != 0 && !disjoint).then_some(frequency)
    });
    let mut samples: Vec<TimestampSample> = entry
        .query_results
        .iter()
        .filter_map(|result| {
            if result.query_type != 2 || result.data.len() < 8 {
                return None;
            }
            let ticks =
                u64::from_le_bytes(result.data[0..8].try_into().expect("timestamp query bytes"));
            let nanoseconds = frequency
                .filter(|value| *value != 0)
                .map_or(0.0, |frequency| {
                    ticks as f64 * 1_000_000_000.0 / frequency as f64
                });
            Some(TimestampSample {
                event: result.event,
                heap: result.query,
                query: 0,
                ticks,
                nanoseconds,
            })
        })
        .collect();
    samples.sort_by_key(|sample| (sample.event, sample.heap.raw()));
    let mut results: Vec<&md::QueryResult> = entry.query_results.iter().collect();
    results.sort_by_key(|result| (result.query.raw(), result.event));
    let queries = results
        .into_iter()
        .map(|result| {
            let values = result
                .data
                .chunks(8)
                .map(|chunk| {
                    let mut bytes = [0u8; 8];
                    bytes[..chunk.len()].copy_from_slice(chunk);
                    u64::from_le_bytes(bytes)
                })
                .collect::<Vec<_>>();
            QueryValues {
                heap: result.query,
                query_type: result.query_type,
                counters: values.len() as u32,
                values,
            }
        })
        .collect();
    Some(TimingInfo {
        timestamp_frequency: frequency.unwrap_or(0),
        samples,
        queries,
        ..TimingInfo::default()
    })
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
    if let Some(entry) = capture.frames.get(&frame) {
        for (index, command) in entry.commands.iter().enumerate() {
            let event = index as u32 + 1;
            let Some(kind) = godray_model::profile::direct3d11_command(command) else {
                continue;
            };
            let sample = samples.get(&event).copied();
            spans.push(ProfileSpan {
                event,
                kind,
                depth: 0,
                pass: None,
                label: crate::adapter::d3d11::command_description(command),
                nanos: sample.and_then(|sample| sample.nanos),
                counters: sample
                    .map(|sample| sample.counters.clone())
                    .unwrap_or_default(),
            });
        }
    }
    GpuProfile::new(spans)
}

pub fn shaders_view(capture: &Capture) -> crate::view::ShadersView {
    let shaders = capture
        .shaders
        .iter()
        .map(|(id, shader)| {
            let detail = {
                let mut detail = Vec::new();
                if shader.stream_output.is_some() {
                    detail.push("stream-output".to_owned());
                }
                if let Some(linkage) = shader.class_linkage {
                    detail.push(format!("linkage={}", linkage.raw()));
                }
                if detail.is_empty() {
                    None
                } else {
                    Some(detail.join(","))
                }
            };
            let view = crate::view::ShaderView {
                id: Some(id.raw()),
                owner: format!("shader:{}", id.raw()),
                stage: Some(shader.stage.name().to_owned()),
                bytes: shader.bytecode.len() as u64,
                detail,
                words: None,
                label: None,
                entries: Vec::new(),
                bindings: Vec::new(),
                heap_bindings: Vec::new(),
                push_constant_bytes: None,
                used_by: Vec::new(),
                functions: Vec::new(),
                exports: Vec::new(),
                stream_output: Some(shader.stream_output.is_some()),
                class_linkage: shader.class_linkage.map(|linkage| linkage.raw()),
                issue: None,
                language: None,
                source: None,
                line_table: Vec::new(),
            };
            let debug_info = godray_direct3d::debug::shader_debug_info(
                &capture.path,
                &capture.debug_files,
                &shader.bytecode,
            );
            view.with_debug_info(debug_info.as_ref())
        })
        .collect();
    crate::view::ShadersView { shaders }
}

pub fn profile_view(
    capture: &Capture,
    frame: u32,
    profile: &godray_model::replay::Profile,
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
    profile: &godray_model::replay::Profile,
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
