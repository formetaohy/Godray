use std::collections::{BTreeMap, BTreeSet};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::{HistoryRequest, HistoryTests, HistoryVariantResult};
use godray_core::ObjectId;
use godray_direct3d::d3d12::Capture;
use godray_image::{ImageAspect, PixelFormat};
use godray_model::ContentStage;
use godray_model::d3d12 as md;

use crate::adapter::Error;
use crate::adapter::d3d12::sampling::{pixel_readings, sample_pixel};
use crate::adapter::d3d12::state::D3d12State;
use crate::adapter::d3d12::stateobject::resolve_generic_program;
use crate::adapter::history::{
    self, ProbePlan, ProbeTarget, VULKAN_LOGIC_OP_CLEAR, VULKAN_LOGIC_OP_COPY,
    VULKAN_LOGIC_OP_NO_OP, blend_channel_writable, blend_effect, logic_op_to_display,
};
use crate::adapter::selection::{AspectChoice, Selection};

const D3D12_COMPARE_SHIFT: u32 = 1;
const D3D12_CULL_SHIFT: u32 = 1;
type ReplayContents = Result<BTreeMap<ObjectId, Vec<u8>>, String>;

fn active_target(desc: &md::BlendDesc, slot: Option<u32>) -> Option<md::RenderTargetBlend> {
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
    target: Option<md::RenderTargetBlend>,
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
        3 => 3,
        4 => 10,
        _ => 0,
    }
}

fn descriptor_view(
    descriptors: &BTreeMap<md::DescriptorRef, md::Descriptor>,
    reference: md::DescriptorRef,
) -> Option<(ObjectId, u32)> {
    match descriptors.get(&reference)? {
        md::Descriptor::RenderTargetView {
            resource: Some(resource),
            ..
        } => Some((*resource, 0)),
        md::Descriptor::DepthStencilView {
            resource: Some(resource),
            desc,
        } => Some((*resource, desc.map_or(0, |desc| desc.flags))),
        _ => None,
    }
}

fn resource_format(capture: &Capture, resource: ObjectId) -> Option<PixelFormat> {
    capture.resources.get(&resource)?.resource.pixel_format()
}

fn depth_binding(state: &D3d12State) -> Option<(ObjectId, u32)> {
    let reference = state.depth_stencil?;
    descriptor_view(&state.descriptors, reference)
}

fn aspect_probes(
    capture: &Capture,
    request: &HistoryRequest,
    depth: Option<ObjectId>,
) -> Vec<ProbeTarget> {
    let mut probes = vec![ProbeTarget {
        resource: request.image,
        aspect: request.aspect,
    }];
    if request.aspect == ImageAspect::Color
        && let Some(depth) = depth
        && depth != request.image
        && let Some(format) = resource_format(capture, depth)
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

fn tests_from_parts(
    depth_state: &md::DepthStencilDesc,
    blend_state: &md::BlendDesc,
    sample_mask: u32,
    rasterizer_state: &md::RasterizerDesc,
    primitive_topology: u32,
    depth_flags: u32,
    viewports_known: bool,
    scissors_known: bool,
    color_slot: Option<u32>,
) -> HistoryTests {
    let target = active_target(blend_state, color_slot);
    let color_write_mask = target.map(|target| u32::from(target.render_target_write_mask) & 0xf);
    let blend = target.is_some_and(|target| target.blend_enable);
    let logic_op_enable = target.is_some_and(|target| target.logic_op_enable);
    let logic_op = target.map_or(0, |target| logic_op_to_display(target.logic_op));
    let write_mask = color_write_mask.unwrap_or(0xf);
    let channels = channels(write_mask, blend, logic_op_enable, logic_op, target);
    let depth_compare = depth_state.depth_func.saturating_sub(D3D12_COMPARE_SHIFT);
    let cull_mode = rasterizer_state.cull_mode.saturating_sub(D3D12_CULL_SHIFT);
    HistoryTests {
        depth_test: depth_state.depth_enable,
        depth_write: depth_state.depth_write_mask != 0,
        depth_compare,
        stencil_test: depth_state.stencil_enable,
        cull_mode,
        topology: topology_to_display(primitive_topology),
        color_write_mask,
        color_write_enable: None,
        blend,
        logic_op_enable,
        logic_op,
        channels,
        rasterizer_discard: false,
        sample_mask: [sample_mask, 0],
        depth_read_only: depth_flags & 1 != 0,
        stencil_read_only: depth_flags & 2 != 0,
        discard_rectangles: None,
        exclusive_scissors: 0,
        viewport_known: viewports_known,
        scissor_known: scissors_known,
    }
}

fn tests_from_graphics(
    graphics: &md::GraphicsPipelineView<'_>,
    depth_flags: u32,
    viewports_known: bool,
    scissors_known: bool,
    color_slot: Option<u32>,
) -> HistoryTests {
    tests_from_parts(
        &graphics.depth_stencil_state,
        &graphics.blend_state,
        graphics.sample_mask,
        &graphics.rasterizer_state,
        graphics.primitive_topology_type,
        depth_flags,
        viewports_known,
        scissors_known,
        color_slot,
    )
}

fn default_render_target_blend() -> md::RenderTargetBlend {
    md::RenderTargetBlend {
        blend_enable: false,
        logic_op_enable: false,
        src_blend: 1,
        dest_blend: 0,
        blend_op: 1,
        src_blend_alpha: 1,
        dest_blend_alpha: 0,
        blend_op_alpha: 1,
        logic_op: 0,
        render_target_write_mask: 0xf,
    }
}

fn default_blend_state() -> md::BlendDesc {
    md::BlendDesc {
        alpha_to_coverage_enable: false,
        independent_blend_enable: false,
        render_targets: [default_render_target_blend(); 8],
    }
}

fn default_rasterizer_state() -> md::RasterizerDesc {
    md::RasterizerDesc {
        fill_mode: 3,
        cull_mode: 3,
        front_counter_clockwise: false,
        depth_bias: 0,
        depth_bias_clamp: 0.0,
        slope_scaled_depth_bias: 0.0,
        depth_clip_enable: true,
        multisample_enable: false,
        antialiased_line_enable: false,
        forced_sample_count: 0,
        conservative_raster: 0,
    }
}

fn default_depth_stencil_state() -> md::DepthStencilDesc {
    let stencil_op = md::DepthStencilOp {
        stencil_fail_op: 1,
        stencil_depth_fail_op: 1,
        stencil_pass_op: 1,
        stencil_func: 8,
    };
    md::DepthStencilDesc {
        depth_enable: true,
        depth_write_mask: 1,
        depth_func: 2,
        stencil_enable: false,
        stencil_read_mask: 0xff,
        stencil_write_mask: 0xff,
        front_face: stencil_op,
        back_face: stencil_op,
    }
}

fn tests_from_program(
    graphics: &super::stateobject::GenericProgramGraphics,
    depth_flags: u32,
    viewports_known: bool,
    scissors_known: bool,
    color_slot: Option<u32>,
) -> (HistoryTests, u32) {
    let depth_state = graphics
        .depth_stencil
        .unwrap_or_else(default_depth_stencil_state);
    let blend_state = graphics.blend.clone().unwrap_or_else(default_blend_state);
    let rasterizer = graphics.rasterizer.unwrap_or_else(default_rasterizer_state);
    let tests = tests_from_parts(
        &depth_state,
        &blend_state,
        graphics.sample_mask.unwrap_or(u32::MAX),
        &rasterizer,
        graphics.primitive_topology.unwrap_or(0),
        depth_flags,
        viewports_known,
        scissors_known,
        color_slot,
    );
    (tests, u32::from(depth_state.stencil_write_mask))
}

fn plan_for_draw(
    capture: &Capture,
    request: &HistoryRequest,
    state: &D3d12State,
) -> Result<ProbePlan, Error> {
    let depth = depth_binding(state);
    let probes = aspect_probes(capture, request, depth.map(|view| view.0));
    let color_slot = state
        .render_targets
        .iter()
        .position(|target| {
            descriptor_view(&state.descriptors, *target).is_some_and(|view| view.0 == request.image)
        })
        .map(|index| index as u32);
    let depth_flags = depth.map_or(0, |view| view.1);
    let viewports_known = !state.viewports.is_empty();
    let scissors_known = !state.scissors.is_empty();
    let (tests, stencil_write_mask, variant_replay) = if let Some(pipeline_id) = state.pipeline {
        let Some(graphics) = capture
            .pipelines
            .get(&pipeline_id)
            .and_then(md::PipelineDesc::graphics)
        else {
            return Ok(ProbePlan {
                probes,
                blockers: Vec::new(),
                tests: None,
                color_slot,
                variant_replay: false,
            });
        };
        let tests = tests_from_graphics(
            &graphics,
            depth_flags,
            viewports_known,
            scissors_known,
            color_slot,
        );
        (
            Some(tests),
            u32::from(graphics.depth_stencil_state.stencil_write_mask),
            true,
        )
    } else if let Some(graphics) = resolve_generic_program(capture, state)? {
        let (tests, stencil_write_mask) = tests_from_program(
            &graphics,
            depth_flags,
            viewports_known,
            scissors_known,
            color_slot,
        );
        (Some(tests), stencil_write_mask, graphics.variant_replay)
    } else {
        return Ok(ProbePlan {
            probes,
            blockers: Vec::new(),
            tests: None,
            color_slot,
            variant_replay: false,
        });
    };
    let Some(tests) = tests else {
        return Ok(ProbePlan {
            probes,
            blockers: Vec::new(),
            tests: None,
            color_slot,
            variant_replay,
        });
    };
    let mut blockers = history::analytic_blockers(&tests, request.aspect);
    if request.aspect == ImageAspect::Stencil
        && stencil_write_mask == 0
        && !blockers.contains(&"stencil write mask")
    {
        blockers.push("stencil write mask");
    }
    Ok(ProbePlan {
        probes,
        blockers,
        tests: Some(tests),
        color_slot,
        variant_replay,
    })
}

fn analyze(
    capture: &Capture,
    frame: u32,
    request: &HistoryRequest,
) -> Result<BTreeMap<u32, ProbePlan>, Error> {
    let mut plans = BTreeMap::new();
    let Some(entry) = capture.frames.get(&frame) else {
        return Ok(plans);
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
        if matches!(
            command,
            md::Command::DrawInstanced { .. }
                | md::Command::DrawIndexedInstanced { .. }
                | md::Command::DispatchMesh { .. }
                | md::Command::ExecuteIndirect { .. }
        ) {
            plans.insert(event, plan_for_draw(capture, request, &state)?);
        }
        state.apply(command);
    }
    Ok(plans)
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
        let static_query = crate::adapter::d3d12::query_frame(capture, frame);
        let candidates = static_query.dynamic_candidates(resource, true);
        let traces = if candidates.is_empty() {
            Default::default()
        } else {
            crate::adapter::d3d12::access::probe_events(capture, frame, &candidates)?
        };
        crate::adapter::d3d12::query_frame_with_access(capture, frame, &traces)
    } else {
        crate::adapter::d3d12::query_frame(capture, frame)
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
            "Direct3D 12",
            |message| Error::Direct3D(godray_direct3d::Error::Windows(message)),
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
    let plans_by_event = analyze(capture, frame, &request)?;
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
    let mut replay_precomputed = BTreeMap::new();
    {
        let mut before_known = initial_snapshot.is_some();
        let mut keys: BTreeSet<(u32, Vec<ObjectId>)> = BTreeSet::new();
        for (entry, plan) in history.entries.iter().zip(plans.iter()) {
            if !entry.carries_value || !plan.blockers.is_empty() {
                continue;
            }
            let probes = if plan.probes.is_empty() {
                vec![ProbeTarget { resource, aspect }]
            } else {
                plan.probes.clone()
            };
            let mut resources: Vec<ObjectId> = Vec::new();
            for probe in &probes {
                if !resources.contains(&probe.resource) {
                    resources.push(probe.resource);
                }
            }
            let event = entry.writer.event;
            if !before_known {
                keys.insert((event.saturating_sub(1), resources.clone()));
                before_known = true;
            }
            keys.insert((event, resources));
        }
        if keys.len() > 1 {
            let keys: Vec<(u32, Vec<ObjectId>)> = keys.into_iter().collect();
            let batched = godray_direct3d::replay_history_probes(capture, frame, &keys)
                .ok()
                .filter(|values| values.len() == keys.len())
                .unwrap_or_else(|| (0..keys.len()).map(|_| None).collect());
            let pending: Vec<usize> = batched
                .iter()
                .enumerate()
                .filter_map(|(index, value)| value.is_none().then_some(index))
                .collect();
            for (key, value) in keys.iter().cloned().zip(batched) {
                if let Some(value) = value {
                    replay_precomputed
                        .insert(key, Ok(value.into_iter().next().unwrap_or_default()));
                }
            }
            if !pending.is_empty() {
                let slots: Vec<OnceLock<ReplayContents>> =
                    (0..pending.len()).map(|_| OnceLock::new()).collect();
                let next = AtomicUsize::new(0);
                let workers = std::thread::available_parallelism()
                    .map(|count| count.get())
                    .unwrap_or(1)
                    .min(3)
                    .min(pending.len());
                std::thread::scope(|scope| {
                    for _ in 0..workers {
                        scope.spawn(|| {
                            loop {
                                let position = next.fetch_add(1, Ordering::Relaxed);
                                if position >= pending.len() {
                                    break;
                                }
                                let index = pending[position];
                                let (event, resources) = &keys[index];
                                let result = godray_direct3d::replay(
                                    capture,
                                    frame,
                                    &godray_model::replay::ReplayOptions {
                                        compare: false,
                                        validate: false,
                                        boundary: Some(*event),
                                        readback: resources.clone(),
                                        variant: None,
                                        state: Default::default(),
                                        image_compare: None,
                                    },
                                )
                                .map(|outcome| outcome.readback)
                                .map_err(|error| error.to_string());
                                slots[position].set(result).unwrap_or_else(|_| {
                                    unreachable!("history probe recorded once")
                                });
                            }
                        });
                    }
                });
                for (&index, slot) in pending.iter().zip(slots) {
                    if let Some(result) = slot.into_inner() {
                        replay_precomputed.insert(keys[index].clone(), result);
                    }
                }
            }
        }
    }
    let replay = move |event: u32, resources: &[ObjectId]| {
        if let Some(result) = replay_precomputed.remove(&(event, resources.to_vec())) {
            return result
                .map_err(|message| Error::Direct3D(godray_direct3d::Error::Windows(message)));
        }
        let outcome = godray_direct3d::replay(
            capture,
            frame,
            &godray_model::replay::ReplayOptions {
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
    let candidates: Vec<usize> = history
        .entries
        .iter()
        .enumerate()
        .filter(|(index, entry)| {
            matches!(entry.writer.kind, "draw" | "dispatch-mesh")
                && entry.probed
                && !entry.changed
                && entry.blockers.is_empty()
                && plans.get(*index).is_some_and(|plan| plan.variant_replay)
        })
        .map(|(index, _)| index)
        .collect();
    let mut selected: Vec<(usize, Vec<history::VariantKind>)> = Vec::new();
    let mut budget_hit = false;
    for index in candidates {
        let entry = &history.entries[index];
        let variants = history::candidate_variants(
            entry.tests.as_ref(),
            plans.get(index).and_then(|plan| plan.color_slot),
        );
        if variants.is_empty() {
            continue;
        }
        if selected.len() >= history::variant_budget() {
            budget_hit = true;
            break;
        }
        selected.push((index, variants));
    }
    if budget_hit {
        history.notes.push(format!(
            "pixel history stopped testing pipeline variants after {} unchanged draw writers, so the rest stay unclassified",
            history::variant_budget()
        ));
    }
    let targets: Vec<(u32, Vec<history::VariantKind>, crate::HistorySnapshot)> = selected
        .iter()
        .map(|(index, variants)| {
            let entry = &history.entries[*index];
            (entry.writer.event, variants.clone(), entry.after.clone())
        })
        .collect();
    let mut offsets = Vec::with_capacity(targets.len() + 1);
    offsets.push(0usize);
    for (_, variants, _) in &targets {
        offsets.push(offsets[offsets.len() - 1] + variants.len());
    }
    let tasks: Vec<(usize, history::VariantKind)> = targets
        .iter()
        .enumerate()
        .flat_map(|(group, (_, variants, _))| {
            variants.iter().copied().map(move |kind| (group, kind))
        })
        .collect();
    if !tasks.is_empty() {
        let slots: Vec<OnceLock<Result<bool, String>>> =
            (0..tasks.len()).map(|_| OnceLock::new()).collect();
        let next = AtomicUsize::new(0);
        let workers = std::thread::available_parallelism()
            .map(|count| count.get())
            .unwrap_or(1)
            .min(3)
            .min(tasks.len());
        std::thread::scope(|scope| {
            for _ in 0..workers {
                scope.spawn(|| {
                    loop {
                        let task = next.fetch_add(1, Ordering::Relaxed);
                        if task >= tasks.len() {
                            break;
                        }
                        let (group, kind) = tasks[task];
                        let (event, _, after) = &targets[group];
                        let result = godray_direct3d::replay(
                            capture,
                            frame,
                            &godray_model::replay::ReplayOptions {
                                compare: false,
                                validate: false,
                                boundary: Some(*event),
                                readback: vec![resource],
                                variant: Some(godray_model::replay::ReplayVariant {
                                    event: *event,
                                    kind: kind.replay_kind(),
                                }),
                                state: Default::default(),
                                image_compare: None,
                            },
                        )
                        .map(|outcome| {
                            outcome
                                .readback
                                .get(&resource)
                                .and_then(|data| {
                                    pixel_readings(capture, resource, data, selection, x, y)
                                        .ok()
                                        .map(history::snapshot_from_readings)
                                })
                                .is_some_and(|snapshot| history::variant_changed(after, &snapshot))
                        })
                        .map_err(|error| error.to_string());
                        slots[task]
                            .set(result)
                            .unwrap_or_else(|_| unreachable!("variant replay recorded once"));
                    }
                });
            }
        });
        let results: Vec<Result<bool, String>> = slots
            .into_iter()
            .map(|slot| {
                slot.into_inner()
                    .unwrap_or_else(|| unreachable!("variant replay slot filled"))
            })
            .collect();
        for (group, (index, _)) in selected.iter().enumerate() {
            let range = offsets[group]..offsets[group + 1];
            let mut failure = None;
            for result in &results[range.clone()] {
                if let Err(error) = result {
                    failure = Some(error.clone());
                    break;
                }
            }
            if let Some(error) = failure {
                history
                    .notes
                    .push(format!("variant replay unavailable: {error}"));
                break;
            }
            let variants: Vec<HistoryVariantResult> = targets[group]
                .1
                .iter()
                .zip(results[range].iter())
                .map(|(kind, wrote)| HistoryVariantResult {
                    name: kind.name(),
                    wrote: *wrote
                        .as_ref()
                        .unwrap_or_else(|_| unreachable!("checked above")),
                })
                .collect();
            history::apply_variant_result(&mut history.entries[*index], variants);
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
        let outcome = godray_direct3d::replay(
            capture,
            frame,
            &godray_model::replay::ReplayOptions {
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
                return Err(Error::Direct3DValidation {
                    count: validation.errors,
                    messages: validation.messages.join("\n"),
                });
            }
        }
    }
    Ok(out)
}
