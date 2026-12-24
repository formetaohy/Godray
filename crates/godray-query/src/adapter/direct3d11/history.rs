use crate::adapter::io::d3d_error;
use std::collections::BTreeMap;

use crate::{HistoryRequest, HistoryTests, HistoryVariantResult};
use godray_core::ObjectId;
use godray_direct3d::d3d11::Capture;
use godray_image::ImageAspect;
use godray_model::ContentStage;
use godray_model::direct3d11 as md;

use crate::adapter::Error;
use crate::adapter::direct3d11::sampling::{
    pixel_readings, pixel_readings_from_element, resource_format, sample_pixel,
};
use crate::adapter::history::{
    self, ProbePlan, ProbeTarget, VULKAN_LOGIC_OP_CLEAR, VULKAN_LOGIC_OP_COPY,
    VULKAN_LOGIC_OP_NO_OP, blend_channel_writable, blend_effect, logic_op_to_display,
};
use crate::adapter::selection::{AspectChoice, Selection};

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
        _ => md::DepthStencilDesc::default(),
    }
}

fn rasterizer_desc(capture: &Capture, state: &Bindings) -> md::RasterizerDesc {
    match state
        .rasterizer_state
        .and_then(|id| capture.states.get(&id))
    {
        Some(md::StateObject::Rasterizer(desc)) => *desc,
        _ => md::RasterizerDesc::default(),
    }
}

fn blend_desc(capture: &Capture, state: &Bindings) -> md::BlendDesc {
    match state.blend_state.and_then(|id| capture.states.get(&id)) {
        Some(md::StateObject::Blend(desc)) => **desc,
        _ => md::BlendDesc::default(),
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

fn subresource_index(capture: &Capture, resource: ObjectId, mip: u32, layer: u32) -> Option<u32> {
    let entry = capture.resources.get(&resource)?;
    let mip_levels = match &entry.resource.kind {
        md::ResourceKind::Texture2D(texture) => texture.mip_levels.max(1),
        md::ResourceKind::Texture1D(texture) => texture.mip_levels.max(1),
        md::ResourceKind::Texture3D(_) => return Some(mip),
        md::ResourceKind::Buffer(_) => return None,
    };
    layer.checked_mul(mip_levels)?.checked_add(mip)
}

fn batch_supported(capture: &Capture, resource: ObjectId, mip: u32, layer: u32) -> bool {
    let Some(entry) = capture.resources.get(&resource) else {
        return false;
    };
    let md::ResourceKind::Texture2D(texture) = &entry.resource.kind else {
        return false;
    };
    if texture.sample_count > 1
        || mip >= texture.mip_levels.max(1)
        || layer >= texture.array_size.max(1)
    {
        return false;
    }
    if godray_direct3d::d3d11::planar_layout(&entry.resource.kind)
        .ok()
        .flatten()
        .is_some()
    {
        return false;
    }
    resource_format(&entry.resource.kind).is_some_and(|format| {
        let block = format.block();
        block.width == 1 && block.height == 1
    })
}

fn merge_probe_target(
    map: &mut BTreeMap<u32, Vec<godray_direct3d::windows::PixelProbeTarget>>,
    event: u32,
    targets: &[godray_direct3d::windows::PixelProbeTarget],
) {
    let entry = map.entry(event).or_default();
    for target in targets {
        if !entry
            .iter()
            .any(|existing| existing.resource == target.resource)
        {
            entry.push(target.clone());
        }
    }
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
        let static_query = crate::adapter::direct3d11::query_frame(capture, frame);
        let candidates = static_query.dynamic_candidates(resource, true);
        let traces = if candidates.is_empty() {
            Default::default()
        } else {
            super::access::probe_events(capture, frame, &candidates)?
        };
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
    let mut history = crate::history(&query, request, None, None).map_err(|error| {
        history::map_query_error(
            error,
            &capture.path,
            resource,
            aspect,
            "Direct3D 11",
            d3d_error,
        )
    })?;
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
    let mut batch_probes: BTreeMap<u32, Vec<godray_direct3d::windows::PixelProbeTarget>> =
        BTreeMap::new();
    let mut batch_supported_for_all = true;
    let mut before_needed = initial_snapshot.is_none();
    for (index, entry) in history.entries.iter().enumerate() {
        let plan = plans.get(index).cloned().unwrap_or_default();
        if !entry.carries_value || !plan.blockers.is_empty() {
            continue;
        }
        let probes = if plan.probes.is_empty() {
            vec![ProbeTarget { resource, aspect }]
        } else {
            plan.probes
        };
        let mut resources = Vec::new();
        for probe in &probes {
            if !resources.contains(&probe.resource) {
                resources.push(probe.resource);
            }
        }
        let mut targets = Vec::with_capacity(resources.len());
        for target_resource in resources {
            if !batch_supported(capture, target_resource, mip, layer) {
                batch_supported_for_all = false;
                break;
            }
            let Some(subresource) = subresource_index(capture, target_resource, mip, layer) else {
                batch_supported_for_all = false;
                break;
            };
            targets.push(godray_direct3d::windows::PixelProbeTarget {
                resource: target_resource,
                subresource,
                x,
                y,
            });
        }
        if !batch_supported_for_all {
            break;
        }
        let event = entry.writer.event;
        if before_needed {
            merge_probe_target(&mut batch_probes, event.saturating_sub(1), &targets);
            before_needed = false;
        }
        merge_probe_target(&mut batch_probes, event, &targets);
    }
    let batch_normal = if batch_supported_for_all && !batch_probes.is_empty() {
        let requests: Vec<godray_direct3d::windows::PixelProbeEvent> = batch_probes
            .into_iter()
            .map(
                |(event, targets)| godray_direct3d::windows::PixelProbeEvent {
                    event,
                    targets,
                    variants: Vec::new(),
                },
            )
            .collect();
        godray_direct3d::windows::history_probe_d3d11(capture, frame, &requests, false).ok()
    } else {
        None
    };
    if let Some(outcome) = batch_normal {
        let pixels = outcome.pixels;
        let replay = |event: u32, resources: &[ObjectId]| {
            let mut readback = BTreeMap::new();
            for resource in resources {
                let data = pixels
                    .get(&(event, *resource))
                    .ok_or_else(|| Error::IncompleteContent(resource.raw()))?;
                readback.insert(*resource, data.clone());
            }
            Ok(readback)
        };
        if let Err(error) = history::probe(
            &mut history,
            initial_snapshot,
            &plans,
            replay,
            |resource, probe_aspect, data| {
                pixel_readings_from_element(capture, resource, data, probe_aspect, mip, layer, x, y)
                    .map(Some)
            },
        ) {
            history
                .notes
                .push(format!("replay probe unavailable: {error}"));
        }
    } else {
        let replay = |event: u32, resources: &[ObjectId]| {
            let outcome = godray_direct3d::windows::replay_d3d11(
                capture,
                frame,
                &godray_direct3d::windows::ReplayOptions {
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
    let mut variant_requests: Vec<(usize, Vec<history::VariantKind>)> = Vec::new();
    for index in candidates {
        let entry = &history.entries[index];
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
        variant_requests.push((index, variants));
        tested = tested.saturating_add(1);
    }
    let batched_variants = if variant_requests.is_empty() {
        None
    } else {
        subresource_index(capture, resource, mip, layer)
            .filter(|_| batch_supported(capture, resource, mip, layer))
            .and_then(|subresource| {
                let requests: Vec<godray_direct3d::windows::PixelProbeEvent> = variant_requests
                    .iter()
                    .map(
                        |(index, variants)| godray_direct3d::windows::PixelProbeEvent {
                            event: history.entries[*index].writer.event,
                            targets: vec![godray_direct3d::windows::PixelProbeTarget {
                                resource,
                                subresource,
                                x,
                                y,
                            }],
                            variants: variants.iter().map(|kind| kind.replay_kind()).collect(),
                        },
                    )
                    .collect();
                godray_direct3d::windows::history_probe_d3d11(capture, frame, &requests, false).ok()
            })
    };
    if let Some(outcome) = batched_variants {
        for (index, variants) in &variant_requests {
            let after = history.entries[*index].after.clone();
            let event = history.entries[*index].writer.event;
            let results = variants
                .iter()
                .map(|kind| {
                    let replay_kind = kind.replay_kind();
                    let wrote = outcome
                        .variants
                        .get(&event)
                        .and_then(|entries| entries.iter().find(|entry| entry.kind == replay_kind))
                        .and_then(|entry| entry.pixels.get(&resource))
                        .and_then(|data| {
                            pixel_readings_from_element(
                                capture, resource, data, aspect, mip, layer, x, y,
                            )
                            .ok()
                            .map(history::snapshot_from_readings)
                        })
                        .is_some_and(|snapshot| history::variant_changed(&after, &snapshot));
                    HistoryVariantResult {
                        name: kind.name(),
                        wrote,
                    }
                })
                .collect();
            history::apply_variant_result(&mut history.entries[*index], results);
        }
    } else {
        for (index, variants) in variant_requests {
            let entry = history.entries[index].clone();
            let mut results = Vec::new();
            let mut failed = None;
            for kind in variants {
                let outcome = match godray_direct3d::windows::replay_d3d11(
                    capture,
                    frame,
                    &godray_direct3d::windows::ReplayOptions {
                        compare: false,
                        validate: false,
                        boundary: Some(entry.writer.event),
                        readback: vec![resource],
                        variant: Some(godray_direct3d::windows::ReplayVariant {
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
        }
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
        crate::serde_support::json(&history)?
    } else {
        crate::adapter::query_report::history_text(&history)
    };
    if validate {
        let outcome = godray_direct3d::windows::replay_d3d11(
            capture,
            frame,
            &godray_direct3d::windows::ReplayOptions {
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
