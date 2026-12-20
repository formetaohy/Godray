use std::collections::BTreeMap;

use crate::{HistoryRequest, HistoryTests, HistoryVariantResult, QueryError};
use lampas_core::ObjectId;
use lampas_direct3d::d3d11::Capture;
use lampas_image::ImageAspect;
use lampas_model::ContentStage;
use lampas_model::direct3d11 as md;

use crate::adapter::Error;
use crate::adapter::direct3d11::sampling::{pixel_readings, resource_format, sample_pixel};
use crate::adapter::history::{self, ProbePlan, ProbeTarget};
use crate::adapter::selection::{AspectChoice, Selection};

fn d3d_error(message: impl Into<String>) -> Error {
    Error::Direct3D(lampas_direct3d::file::Error::Windows(message.into()))
}

fn map_history_error(
    error: QueryError,
    path: &std::path::Path,
    resource: ObjectId,
    aspect: ImageAspect,
) -> Error {
    match error {
        QueryError::MissingResource(_) => Error::MissingResource {
            path: path.to_path_buf(),
            resource: resource.raw(),
        },
        QueryError::NotImage(_) => d3d_error(format!(
            "Direct3D 11 resource {} is a buffer and has no pixels",
            resource.raw()
        )),
        QueryError::UnreadableFormat { image, format } => d3d_error(format!(
            "Direct3D 11 resource {} uses format {format}, which pixel history cannot read",
            image.raw()
        )),
        QueryError::MissingSubresource { image, mip, layer } => Error::MissingSubresource {
            id: image.raw(),
            mip,
            layer,
        },
        QueryError::PixelOutside {
            extent, mip, x, y, ..
        } => d3d_error(format!(
            "pixel {x},{y} is outside {}x{} mip {mip}",
            extent[0], extent[1]
        )),
        QueryError::MissingAspect { image, aspect: _ } => Error::MissingSubresourceAspect {
            id: image.raw(),
            mip: 0,
            layer: 0,
            aspect: aspect.name(),
        },
    }
}

const VULKAN_LOGIC_OP_CLEAR: u32 = 0;
const VULKAN_LOGIC_OP_COPY: u32 = 3;
const VULKAN_LOGIC_OP_NO_OP: u32 = 5;
const BLEND_ZERO: u32 = 1;
const BLEND_ONE: u32 = 2;
const BLEND_OP_ADD: u32 = 1;
const BLEND_OP_REV_SUBTRACT: u32 = 3;

#[derive(Clone, Copy, PartialEq, Eq)]
enum BlendEffect {
    SourceIdentity,
    Composite,
    KeepsDestination,
}

fn blend_effect(op: u32, source: u32, destination: u32) -> BlendEffect {
    if op == BLEND_OP_ADD {
        if source == BLEND_ZERO && destination == BLEND_ONE {
            BlendEffect::KeepsDestination
        } else if source == BLEND_ONE && destination == BLEND_ZERO {
            BlendEffect::SourceIdentity
        } else {
            BlendEffect::Composite
        }
    } else if op == BLEND_OP_REV_SUBTRACT && source == BLEND_ZERO && destination == BLEND_ONE {
        BlendEffect::KeepsDestination
    } else {
        BlendEffect::Composite
    }
}

fn blend_channel_writable(color: BlendEffect, alpha: BlendEffect, write_mask: u32) -> u8 {
    let mut channels = 0u8;
    match color {
        BlendEffect::SourceIdentity | BlendEffect::Composite => {
            channels |= (write_mask & 0x7) as u8;
        }
        BlendEffect::KeepsDestination => {}
    }
    match alpha {
        BlendEffect::SourceIdentity | BlendEffect::Composite => {
            if write_mask & 0x8 != 0 {
                channels |= 0x8;
            }
        }
        BlendEffect::KeepsDestination => {}
    }
    channels
}

fn logic_op_to_display(raw: u32) -> u32 {
    match raw {
        0 => 0,
        1 => 15,
        2 => 3,
        3 => 12,
        4 => 5,
        5 => 10,
        6 => 1,
        7 => 14,
        8 => 7,
        9 => 8,
        10 => 6,
        11 => 9,
        12 => 2,
        13 => 4,
        14 => 11,
        15 => 13,
        _ => 5,
    }
}

fn active_target(desc: &md::BlendDesc, slot: Option<u32>) -> Option<md::RenderTargetBlendDesc> {
    let index = if desc.independent_blend_enable {
        slot.unwrap_or(0) as usize
    } else {
        0
    };
    desc.render_targets.get(index).copied()
}

fn channels(
    write_mask: u32,
    blend: bool,
    logic_op_enable: bool,
    logic_op: u32,
    target: Option<md::RenderTargetBlendDesc>,
) -> u8 {
    if logic_op_enable {
        if logic_op == VULKAN_LOGIC_OP_CLEAR || logic_op == VULKAN_LOGIC_OP_COPY {
            return (write_mask & 0xf) as u8;
        }
        if logic_op == VULKAN_LOGIC_OP_NO_OP {
            return 0;
        }
        return (write_mask & 0xf) as u8;
    }
    if blend && let Some(target) = target {
        return blend_channel_writable(
            blend_effect(target.blend_op, target.src_blend, target.dest_blend),
            blend_effect(
                target.blend_op_alpha,
                target.src_blend_alpha,
                target.dest_blend_alpha,
            ),
            write_mask,
        );
    }
    (write_mask & 0xf) as u8
}

fn topology_to_display(raw: u32) -> u32 {
    match raw {
        1 => 0,
        2 => 1,
        3 => 2,
        4 => 3,
        5 => 4,
        10 => 6,
        11 => 7,
        12 => 8,
        13 => 9,
        33..=64 => 10,
        _ => 0,
    }
}

pub(super) fn default_depth_stencil_desc() -> md::DepthStencilDesc {
    md::DepthStencilDesc {
        depth_enable: true,
        depth_write_mask: 1,
        depth_func: 2,
        stencil_enable: false,
        stencil_read_mask: 0xff,
        stencil_write_mask: 0xff,
        front_face: md::StencilOpDesc {
            stencil_fail_op: 1,
            stencil_depth_fail_op: 1,
            stencil_pass_op: 1,
            stencil_func: 8,
        },
        back_face: md::StencilOpDesc {
            stencil_fail_op: 1,
            stencil_depth_fail_op: 1,
            stencil_pass_op: 1,
            stencil_func: 8,
        },
    }
}

pub(super) fn default_rasterizer_desc() -> md::RasterizerDesc {
    md::RasterizerDesc {
        fill_mode: 3,
        cull_mode: 3,
        front_counter_clockwise: false,
        depth_bias: 0,
        depth_bias_clamp: 0.0,
        slope_scaled_depth_bias: 0.0,
        depth_clip_enable: true,
        scissor_enable: false,
        multisample_enable: true,
        antialiased_line_enable: false,
        forced_sample_count: 0,
        conservative_raster: 0,
    }
}

fn default_target_blend() -> md::RenderTargetBlendDesc {
    md::RenderTargetBlendDesc {
        blend_enable: false,
        src_blend: 2,
        dest_blend: 1,
        blend_op: 1,
        src_blend_alpha: 2,
        dest_blend_alpha: 1,
        blend_op_alpha: 1,
        render_target_write_mask: 0xf,
        logic_op_enable: false,
        logic_op: 0,
    }
}

pub(super) fn default_blend_desc() -> md::BlendDesc {
    md::BlendDesc {
        alpha_to_coverage_enable: false,
        independent_blend_enable: false,
        render_targets: [default_target_blend(); 8],
    }
}

#[derive(Clone)]
struct Bindings {
    context_state: Option<ObjectId>,
    saved_states: std::collections::BTreeMap<Option<ObjectId>, Bindings>,
    render_targets: Vec<Option<ObjectId>>,
    depth_stencil: Option<ObjectId>,
    depth_flags: u32,
    depth_stencil_state: Option<ObjectId>,
    rasterizer_state: Option<ObjectId>,
    blend_state: Option<ObjectId>,
    blend_factor: [f32; 4],
    sample_mask: u32,
    stencil_ref: u32,
    topology: u32,
    viewports_known: bool,
    scissors_known: bool,
}

impl Default for Bindings {
    fn default() -> Self {
        Self {
            context_state: None,
            saved_states: std::collections::BTreeMap::new(),
            render_targets: Vec::new(),
            depth_stencil: None,
            depth_flags: 0,
            depth_stencil_state: None,
            rasterizer_state: None,
            blend_state: None,
            blend_factor: [1.0; 4],
            sample_mask: u32::MAX,
            stencil_ref: 0,
            topology: 0,
            viewports_known: false,
            scissors_known: false,
        }
    }
}

impl Bindings {
    fn snapshot(&self) -> Self {
        let mut copy = self.clone();
        copy.saved_states = std::collections::BTreeMap::new();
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

fn view_info(capture: &Capture, view: Option<ObjectId>) -> (Option<ObjectId>, u32) {
    let Some(view) = view else {
        return (None, 0);
    };
    match capture.views.get(&view) {
        Some(entry) => (Some(entry.resource), entry.desc.flags),
        None => (Some(view), 0),
    }
}

fn apply_state_command(capture: &Capture, state: &mut Bindings, command: &md::Command, depth: u32) {
    match command {
        md::Command::SetPrimitiveTopology(topology) => state.topology = *topology,
        md::Command::SetRenderTargets {
            render_targets,
            depth_stencil,
        } => {
            state.render_targets = render_targets.clone();
            let (resource, flags) = view_info(capture, *depth_stencil);
            state.depth_stencil = resource;
            state.depth_flags = flags;
        }
        md::Command::SetRenderTargetsAndUnorderedAccessViews {
            render_targets,
            depth_stencil,
            ..
        } => {
            if let Some(render_targets) = render_targets {
                state.render_targets = render_targets.clone();
                let (resource, flags) = view_info(capture, *depth_stencil);
                state.depth_stencil = resource;
                state.depth_flags = flags;
            } else if let Some(depth) = depth_stencil {
                let (resource, flags) = view_info(capture, Some(*depth));
                state.depth_stencil = resource;
                state.depth_flags = flags;
            }
        }
        md::Command::SetBlendState {
            state: blend,
            factor,
            sample_mask,
        } => {
            state.blend_state = *blend;
            state.blend_factor = *factor;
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
        md::Command::SetViewports(viewports) => state.viewports_known = !viewports.is_empty(),
        md::Command::SetScissorRects(rects) => state.scissors_known = !rects.is_empty(),
        md::Command::ClearState => state.clear_pipeline(),
        md::Command::SwapDeviceContextState {
            state: target,
            previous,
        } => {
            state.swap_context_state(*target, *previous);
        }
        md::Command::ExecuteCommandList {
            list,
            restore_state: false,
        } => {
            if depth >= 8 {
                return;
            }
            let Some(definition) = capture.command_lists.get(list) else {
                return;
            };
            let mut inner = state.clone();
            for command in &definition.commands {
                apply_state_command(capture, &mut inner, command, depth + 1);
            }
            *state = inner;
        }
        _ => {}
    }
}

fn depth_state_desc(capture: &Capture, state: &Bindings) -> md::DepthStencilDesc {
    match state
        .depth_stencil_state
        .and_then(|id| capture.states.get(&id))
    {
        Some(md::StateObject::DepthStencil(desc)) => *desc,
        _ => default_depth_stencil_desc(),
    }
}

fn rasterizer_desc(capture: &Capture, state: &Bindings) -> md::RasterizerDesc {
    match state
        .rasterizer_state
        .and_then(|id| capture.states.get(&id))
    {
        Some(md::StateObject::Rasterizer(desc)) => *desc,
        _ => default_rasterizer_desc(),
    }
}

fn blend_desc(capture: &Capture, state: &Bindings) -> md::BlendDesc {
    match state.blend_state.and_then(|id| capture.states.get(&id)) {
        Some(md::StateObject::Blend(desc)) => **desc,
        _ => default_blend_desc(),
    }
}

fn aspect_probes(
    capture: &Capture,
    request: &HistoryRequest,
    bindings: &Bindings,
) -> Vec<ProbeTarget> {
    let mut probes = vec![ProbeTarget {
        resource: request.image,
        aspect: request.aspect,
    }];
    if request.aspect == ImageAspect::Color
        && let Some(depth) = bindings.depth_stencil
        && depth != request.image
        && let Some(entry) = capture.resources.get(&depth)
        && let Some(format) = resource_format(&entry.resource.kind)
    {
        for aspect in [ImageAspect::Depth, ImageAspect::Stencil] {
            if format.aspect_layout(aspect).is_some() {
                probes.push(ProbeTarget {
                    resource: depth,
                    aspect,
                });
            }
        }
    }
    probes
}

fn tests_from_state(
    blend: &md::BlendDesc,
    depth_state: &md::DepthStencilDesc,
    rasterizer: &md::RasterizerDesc,
    bindings: &Bindings,
    color_slot: Option<u32>,
) -> HistoryTests {
    let target = active_target(blend, color_slot);
    let color_write_mask = target.map(|target| u32::from(target.render_target_write_mask) & 0xf);
    let blend_enable = target.is_some_and(|target| target.blend_enable);
    let logic_op_enable = target.is_some_and(|target| target.logic_op_enable);
    let logic_op = target.map_or(0, |target| logic_op_to_display(target.logic_op));
    let write_mask = color_write_mask.unwrap_or(0xf);
    let channels = channels(write_mask, blend_enable, logic_op_enable, logic_op, target);
    HistoryTests {
        depth_test: depth_state.depth_enable,
        depth_write: depth_state.depth_write_mask != 0,
        depth_compare: depth_state.depth_func.saturating_sub(1),
        stencil_test: depth_state.stencil_enable,
        cull_mode: rasterizer.cull_mode.saturating_sub(1),
        topology: topology_to_display(bindings.topology),
        color_write_mask,
        color_write_enable: None,
        blend: blend_enable,
        logic_op_enable,
        logic_op,
        channels,
        rasterizer_discard: false,
        sample_mask: [bindings.sample_mask, 0],
        depth_read_only: bindings.depth_flags & 1 != 0,
        stencil_read_only: bindings.depth_flags & 2 != 0,
        discard_rectangles: None,
        exclusive_scissors: 0,
        viewport_known: bindings.viewports_known,
        scissor_known: bindings.scissors_known,
    }
}

fn plan_for_draw(capture: &Capture, request: &HistoryRequest, bindings: &Bindings) -> ProbePlan {
    let probes = aspect_probes(capture, request, bindings);
    let color_slot = bindings
        .render_targets
        .iter()
        .position(|view| {
            let (resource, _) = view_info(capture, *view);
            resource == Some(request.image)
        })
        .map(|index| index as u32);
    let blend = blend_desc(capture, bindings);
    let depth_state = depth_state_desc(capture, bindings);
    let rasterizer = rasterizer_desc(capture, bindings);
    let tests = tests_from_state(&blend, &depth_state, &rasterizer, bindings, color_slot);
    let mut blockers = history::analytic_blockers(&tests, request.aspect);
    if request.aspect == ImageAspect::Stencil
        && depth_state.stencil_write_mask == 0
        && !blockers.contains(&"stencil write mask")
    {
        blockers.push("stencil write mask");
    }
    ProbePlan {
        probes,
        blockers,
        tests: Some(tests),
        color_slot,
        variant_replay: true,
    }
}

fn analyze(capture: &Capture, frame: u32, request: &HistoryRequest) -> BTreeMap<u32, ProbePlan> {
    let mut plans = BTreeMap::new();
    let Some(entry) = capture.frames.get(&frame) else {
        return plans;
    };
    let mut bindings = Bindings::default();
    for (index, command) in entry.commands.iter().enumerate() {
        let event = index as u32 + 1;
        if matches!(
            command,
            md::Command::Draw { .. }
                | md::Command::DrawIndexed { .. }
                | md::Command::DrawInstanced { .. }
                | md::Command::DrawIndexedInstanced { .. }
                | md::Command::DrawAuto
                | md::Command::DrawInstancedIndirect { .. }
                | md::Command::DrawIndexedInstancedIndirect { .. }
        ) {
            plans.insert(event, plan_for_draw(capture, request, &bindings));
        }
        apply_state_command(capture, &mut bindings, command, 0);
    }
    plans
}

pub fn history_text(
    capture: &Capture,
    frame: u32,
    x: u32,
    y: u32,
    id: Option<u32>,
    aspect: ImageAspect,
    mip: u32,
    layer: u32,
    events_limit: usize,
    validate: bool,
) -> Result<String, Error> {
    history_output(
        capture,
        frame,
        x,
        y,
        id,
        aspect,
        mip,
        layer,
        events_limit,
        validate,
        false,
        false,
    )
}

pub fn history_json(
    capture: &Capture,
    frame: u32,
    x: u32,
    y: u32,
    id: Option<u32>,
    aspect: ImageAspect,
    mip: u32,
    layer: u32,
    events_limit: usize,
    validate: bool,
) -> Result<String, Error> {
    history_output(
        capture,
        frame,
        x,
        y,
        id,
        aspect,
        mip,
        layer,
        events_limit,
        validate,
        false,
        true,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn history_text_dynamic(
    capture: &Capture,
    frame: u32,
    x: u32,
    y: u32,
    id: Option<u32>,
    aspect: ImageAspect,
    mip: u32,
    layer: u32,
    events_limit: usize,
    validate: bool,
) -> Result<String, Error> {
    history_output(
        capture,
        frame,
        x,
        y,
        id,
        aspect,
        mip,
        layer,
        events_limit,
        validate,
        true,
        false,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn history_json_dynamic(
    capture: &Capture,
    frame: u32,
    x: u32,
    y: u32,
    id: Option<u32>,
    aspect: ImageAspect,
    mip: u32,
    layer: u32,
    events_limit: usize,
    validate: bool,
) -> Result<String, Error> {
    history_output(
        capture,
        frame,
        x,
        y,
        id,
        aspect,
        mip,
        layer,
        events_limit,
        validate,
        true,
        true,
    )
}

#[allow(clippy::too_many_arguments)]
fn history_output(
    capture: &Capture,
    frame: u32,
    x: u32,
    y: u32,
    id: Option<u32>,
    aspect: ImageAspect,
    mip: u32,
    layer: u32,
    events_limit: usize,
    validate: bool,
    dynamic: bool,
    json: bool,
) -> Result<String, Error> {
    let resource = match id {
        Some(id) => ObjectId::from_raw(id),
        None => capture
            .presented_image(frame)
            .ok_or_else(|| Error::NoPresentedImage(capture.path.clone()))?,
    };
    if !capture.resources.contains_key(&resource) {
        return Err(Error::MissingResource {
            path: capture.path.clone(),
            resource: resource.raw(),
        });
    }
    let query = if dynamic {
        let traces = super::access::probe_frame(capture, frame)?;
        crate::adapter::direct3d11::query_frame_with_access(capture, frame, &traces)
    } else {
        crate::adapter::direct3d11::query_frame(capture, frame)
    };
    let request = HistoryRequest {
        image: resource,
        x,
        y,
        mip_level: mip,
        array_layer: layer,
        aspect,
    };
    let mut history = crate::history(&query, request, None, None)
        .map_err(|error| map_history_error(error, &capture.path, resource, aspect))?;
    let selection = Selection {
        mip_level: mip,
        array_layer: layer,
        sample: 0,
        aspect: Some(AspectChoice::Aspect(aspect)),
        depth_slice: None,
    };
    history.initial = sample_pixel(
        capture,
        resource,
        ContentStage::Start,
        frame,
        selection,
        x,
        y,
    )?;
    let initial_snapshot = capture
        .content(frame, resource, ContentStage::Start)
        .map(|data| {
            pixel_readings(capture, resource, data, selection, x, y)
                .map(history::snapshot_from_readings)
        })
        .transpose()?;
    history.end = sample_pixel(capture, resource, ContentStage::End, frame, selection, x, y)?;
    history::populate_unprobed(&mut history, events_limit);
    let plans_by_event = analyze(capture, frame, &request);
    let plans: Vec<ProbePlan> = history
        .entries
        .iter()
        .map(|entry| {
            plans_by_event
                .get(&entry.writer.event)
                .cloned()
                .unwrap_or_else(|| ProbePlan {
                    probes: vec![ProbeTarget { resource, aspect }],
                    ..ProbePlan::default()
                })
        })
        .collect();
    let replay = |event: u32, resources: &[ObjectId]| {
        let outcome = lampas_direct3d::windows::replay_d3d11(
            capture,
            frame,
            &lampas_direct3d::windows::ReplayOptions {
                compare: false,
                validate: false,
                boundary: Some(event),
                readback: resources.to_vec(),
                variant: None,
                state: Default::default(),
                image_compare: None,
            },
        )?;
        Ok(outcome.readback)
    };
    if let Err(error) = history::probe(
        &mut history,
        initial_snapshot,
        &plans,
        replay,
        |resource, probe_aspect, data| {
            let selection = Selection {
                mip_level: mip,
                array_layer: layer,
                sample: 0,
                aspect: Some(AspectChoice::Aspect(probe_aspect)),
                depth_slice: None,
            };
            pixel_readings(capture, resource, data, selection, x, y).map(Some)
        },
    ) {
        history
            .notes
            .push(format!("replay probe unavailable: {error}"));
    }
    let mut tested = 0usize;
    let candidates: Vec<usize> = history
        .entries
        .iter()
        .enumerate()
        .filter(|(_, entry)| {
            entry.writer.kind == "draw"
                && entry.probed
                && !entry.changed
                && entry.blockers.is_empty()
        })
        .map(|(index, _)| index)
        .collect();
    for index in candidates {
        let entry = history.entries[index].clone();
        let variants = history::candidate_variants(
            entry.tests.as_ref(),
            plans.get(index).and_then(|plan| plan.color_slot),
        );
        if variants.is_empty() {
            continue;
        }
        if tested >= history::variant_budget() {
            history.notes.push(format!(
                "pixel history stopped testing pipeline variants after {} unchanged draw writers, so the rest stay unclassified",
                history::variant_budget()
            ));
            break;
        }
        let mut results = Vec::new();
        let mut failed = None;
        for kind in variants {
            let outcome = match lampas_direct3d::windows::replay_d3d11(
                capture,
                frame,
                &lampas_direct3d::windows::ReplayOptions {
                    compare: false,
                    validate: false,
                    boundary: Some(entry.writer.event),
                    readback: vec![resource],
                    variant: Some(lampas_direct3d::windows::ReplayVariant {
                        event: entry.writer.event,
                        kind: kind.replay_kind(),
                    }),
                    state: Default::default(),
                    image_compare: None,
                },
            ) {
                Ok(outcome) => outcome,
                Err(error) => {
                    failed = Some(error);
                    break;
                }
            };
            let wrote = outcome
                .readback
                .get(&resource)
                .and_then(|data| {
                    pixel_readings(capture, resource, data, selection, x, y)
                        .ok()
                        .map(history::snapshot_from_readings)
                })
                .is_some_and(|snapshot| history::variant_changed(&entry.after, &snapshot));
            results.push(HistoryVariantResult {
                name: kind.name(),
                wrote,
            });
        }
        if let Some(error) = failed {
            history
                .notes
                .push(format!("variant replay unavailable: {error}"));
            break;
        }
        history::apply_variant_result(&mut history.entries[index], results);
        tested = tested.saturating_add(1);
    }
    if dynamic {
        for writer in &mut history.writers {
            if let Some(detail) = query
                .event(writer.event)
                .and_then(|event| event.dynamic_access(resource))
            {
                writer.elements = detail.elements.clone();
                writer.ranges = detail.ranges.clone();
            }
        }
        for entry in &mut history.entries {
            if let Some(detail) = query
                .event(entry.writer.event)
                .and_then(|event| event.dynamic_access(resource))
            {
                entry.writer.elements = detail.elements.clone();
                entry.writer.ranges = detail.ranges.clone();
            }
        }
    }
    let mut out = if json {
        crate::serde_support::pretty_json(&history)?
    } else {
        crate::adapter::query_report::history_text(&history)
    };
    if validate {
        let outcome = lampas_direct3d::windows::replay_d3d11(
            capture,
            frame,
            &lampas_direct3d::windows::ReplayOptions {
                compare: false,
                validate: true,
                boundary: None,
                readback: Vec::new(),
                variant: None,
                state: Default::default(),
                image_compare: None,
            },
        )?;
        if let Some(validation) = outcome.comparison.validation {
            if !json {
                use std::fmt::Write as _;
                let _ = writeln!(out, "validation errors {}", validation.errors);
                for message in &validation.messages {
                    let _ = writeln!(out, "validation {message}");
                }
            }
            if validation.errors > 0 {
                return Err(Error::Direct3D11Validation {
                    count: validation.errors,
                    messages: validation.messages.join("\n"),
                });
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use lampas_image::ImageAspect;

    use super::{
        Bindings, active_target, channels, default_blend_desc, default_depth_stencil_desc,
        default_rasterizer_desc, logic_op_to_display, tests_from_state, topology_to_display,
    };
    use crate::adapter::history::{analytic_blockers, candidate_variants};

    #[test]
    fn default_d3d11_states_match_device_defaults() {
        let depth = default_depth_stencil_desc();
        assert!(depth.depth_enable);
        assert_eq!(depth.depth_write_mask, 1);
        assert_eq!(depth.depth_func, 2);
        assert!(!depth.stencil_enable);
        assert_eq!(depth.stencil_write_mask, 0xff);
        let raster = default_rasterizer_desc();
        assert_eq!(raster.fill_mode, 3);
        assert_eq!(raster.cull_mode, 3);
        assert!(raster.depth_clip_enable);
        assert!(raster.multisample_enable);
        let blend = default_blend_desc();
        assert!(!blend.independent_blend_enable);
        assert!(
            blend
                .render_targets
                .iter()
                .all(|target| !target.blend_enable && target.render_target_write_mask == 0xf)
        );
    }

    #[test]
    fn blend_channels_and_variants_follow_d3d11_equations() {
        let mut desc = default_blend_desc();
        desc.render_targets[0].blend_enable = true;
        desc.render_targets[0].src_blend = 2;
        desc.render_targets[0].dest_blend = 1;
        let target = active_target(&desc, Some(0));
        assert_eq!(channels(0xf, true, false, 0, target), 0xf);
        desc.render_targets[0].src_blend = 1;
        desc.render_targets[0].dest_blend = 2;
        desc.render_targets[0].src_blend_alpha = 1;
        desc.render_targets[0].dest_blend_alpha = 2;
        let target = active_target(&desc, Some(0));
        assert_eq!(channels(0xf, true, false, 0, target), 0);
        let target = active_target(&desc, Some(0));
        assert_eq!(channels(0xf, true, true, logic_op_to_display(4), target), 0);
        desc.render_targets[0].render_target_write_mask = 2;
        let target = active_target(&desc, Some(0));
        assert_eq!(channels(0x2, false, false, 0, target), 0x2);
        desc.independent_blend_enable = true;
        desc.render_targets[3].render_target_write_mask = 8;
        assert_eq!(
            active_target(&desc, Some(3)).map(|target| target.render_target_write_mask),
            Some(8)
        );
        assert_eq!(logic_op_to_display(0), 0);
        assert_eq!(logic_op_to_display(4), 5);
        assert_eq!(logic_op_to_display(6), 1);
        assert_eq!(logic_op_to_display(15), 13);
        assert_eq!(topology_to_display(1), 0);
        assert_eq!(topology_to_display(4), 3);
        assert_eq!(topology_to_display(5), 4);
        assert_eq!(topology_to_display(12), 8);
        assert_eq!(topology_to_display(33), 10);
        assert_eq!(topology_to_display(64), 10);
    }

    #[test]
    fn state_tests_drive_blockers_and_variants() {
        let bindings = Bindings {
            depth_flags: 2,
            topology: 4,
            viewports_known: true,
            ..Bindings::default()
        };
        let mut blend = default_blend_desc();
        blend.render_targets[0].blend_enable = true;
        blend.render_targets[0].render_target_write_mask = 0;
        let depth = default_depth_stencil_desc();
        let raster = default_rasterizer_desc();
        let tests = tests_from_state(&blend, &depth, &raster, &bindings, Some(0));
        assert!(tests.depth_test);
        assert!(tests.depth_write);
        assert_eq!(tests.depth_compare, 1);
        assert_eq!(tests.cull_mode, 2);
        assert_eq!(tests.topology, 3);
        assert_eq!(tests.color_write_mask, Some(0));
        assert!(tests.blend);
        assert_eq!(tests.channels, 0);
        assert!(tests.stencil_read_only);
        assert!(!tests.depth_read_only);
        assert!(tests.viewport_known);
        assert_eq!(
            analytic_blockers(&tests, ImageAspect::Color),
            vec!["color write mask", "blend keeps destination"]
        );
        assert_eq!(
            analytic_blockers(&tests, ImageAspect::Stencil),
            vec!["stencil test", "stencil read-only"]
        );
        assert_eq!(
            candidate_variants(Some(&tests), Some(0))
                .into_iter()
                .map(|kind| kind.name())
                .collect::<Vec<_>>(),
            vec![
                "depthTestDisabled",
                "cullingDisabled",
                "writeMaskDisabled",
                "blendDisabled",
            ]
        );
    }
}
