use std::collections::BTreeMap;

use crate::{HistoryRequest, HistoryTests, HistoryVariantResult, QueryError};
use lampas_core::ObjectId;
use lampas_direct3d::file::Capture;
use lampas_image::{ImageAspect, PixelFormat};
use lampas_model::ContentStage;
use lampas_model::direct3d as md;

use crate::adapter::Error;
use crate::adapter::direct3d::sampling::{pixel_readings, sample_pixel};
use crate::adapter::direct3d::state::D3d12State;
use crate::adapter::direct3d::stateobject::resolve_generic_program;
use crate::adapter::history::{self, ProbePlan, ProbeTarget};
use crate::adapter::selection::{AspectChoice, Selection};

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
        QueryError::NotImage(_) => Error::Direct3D(lampas_direct3d::file::Error::Windows(format!(
            "Direct3D 12 resource {} is a buffer and has no pixels",
            resource.raw()
        ))),
        QueryError::UnreadableFormat { image, format } => {
            Error::Direct3D(lampas_direct3d::file::Error::Windows(format!(
                "Direct3D 12 resource {} uses format {format}, which pixel history cannot read",
                image.raw()
            )))
        }
        QueryError::MissingSubresource { image, mip, layer } => Error::MissingSubresource {
            id: image.raw(),
            mip,
            layer,
        },
        QueryError::PixelOutside {
            extent, mip, x, y, ..
        } => Error::Direct3D(lampas_direct3d::file::Error::Windows(format!(
            "pixel {x},{y} is outside {}x{} mip {mip}",
            extent[0], extent[1]
        ))),
        QueryError::MissingAspect { image, aspect: _ } => Error::MissingSubresourceAspect {
            id: image.raw(),
            mip: 0,
            layer: 0,
            aspect: aspect.name(),
        },
    }
}

const D3D12_COMPARE_SHIFT: u32 = 1;
const D3D12_CULL_SHIFT: u32 = 1;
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
    for (index, command) in entry.commands().enumerate() {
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
        let traces = crate::adapter::direct3d::access::probe_frame(capture, frame)?;
        crate::adapter::direct3d::query_frame_with_access(capture, frame, &traces)
    } else {
        crate::adapter::direct3d::query_frame(capture, frame)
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
    let replay = |event: u32, resources: &[ObjectId]| {
        let outcome = lampas_direct3d::windows::replay(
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
        .filter(|(index, entry)| {
            matches!(entry.writer.kind, "draw" | "dispatch-mesh")
                && entry.probed
                && !entry.changed
                && entry.blockers.is_empty()
                && plans.get(*index).is_some_and(|plan| plan.variant_replay)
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
            let outcome = match lampas_direct3d::windows::replay(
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
        let outcome = lampas_direct3d::windows::replay(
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
                return Err(Error::Direct3DValidation {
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
    use lampas_model::direct3d as md;

    use super::{
        active_target, analyze, channels, logic_op_to_display, tests_from_graphics,
        topology_to_display,
    };
    use crate::adapter::history::{analytic_blockers, candidate_variants};

    fn blend(mask: u8, blend_enable: bool, logic: bool) -> md::BlendDesc {
        let target = md::RenderTargetBlend {
            blend_enable,
            logic_op_enable: logic,
            src_blend: 2,
            dest_blend: 1,
            blend_op: 1,
            src_blend_alpha: 2,
            dest_blend_alpha: 1,
            blend_op_alpha: 1,
            logic_op: 4,
            render_target_write_mask: mask,
        };
        md::BlendDesc {
            alpha_to_coverage_enable: false,
            independent_blend_enable: false,
            render_targets: [target; 8],
        }
    }

    fn graphics(
        depth: md::DepthStencilDesc,
        cull_mode: u32,
        blend_state: md::BlendDesc,
        sample_mask: u32,
    ) -> md::GraphicsPipeline {
        md::GraphicsPipeline {
            root_signature: None,
            vs: Vec::new(),
            ps: Vec::new(),
            ds: Vec::new(),
            hs: Vec::new(),
            gs: Vec::new(),
            stream_output: md::StreamOutput {
                entries: Vec::new(),
                buffer_strides: Vec::new(),
                rasterized_stream: 0,
            },
            blend_state,
            sample_mask,
            rasterizer_state: md::RasterizerDesc {
                fill_mode: 3,
                cull_mode,
                front_counter_clockwise: false,
                depth_bias: 0,
                depth_bias_clamp: 0.0,
                slope_scaled_depth_bias: 0.0,
                depth_clip_enable: true,
                multisample_enable: false,
                antialiased_line_enable: false,
                forced_sample_count: 0,
                conservative_raster: 0,
            },
            depth_stencil_state: depth,
            input_layout: Vec::new(),
            ib_strip_cut_value: 0,
            primitive_topology_type: 3,
            num_render_targets: 1,
            rtv_formats: [28; 8],
            dsv_format: 45,
            sample_count: 1,
            sample_quality: 0,
            node_mask: 0,
            cached_pso: Vec::new(),
            flags: 0,
        }
    }

    fn depth(depth_enable: bool, write: u32, func: u32, stencil: bool) -> md::DepthStencilDesc {
        md::DepthStencilDesc {
            depth_enable,
            depth_write_mask: write,
            depth_func: func,
            stencil_enable: stencil,
            stencil_read_mask: 0xff,
            stencil_write_mask: 0,
            front_face: md::DepthStencilOp {
                stencil_fail_op: 1,
                stencil_depth_fail_op: 1,
                stencil_pass_op: 1,
                stencil_func: 8,
            },
            back_face: md::DepthStencilOp {
                stencil_fail_op: 1,
                stencil_depth_fail_op: 1,
                stencil_pass_op: 1,
                stencil_func: 8,
            },
        }
    }

    #[test]
    fn graphics_tests_map_depth_cull_write_mask_and_variants() {
        let pipeline = graphics(
            depth(true, 1, 2, true),
            2,
            blend(0x7, true, false),
            0xffff_ffff,
        );
        let tests = tests_from_graphics(&pipeline.view(), 1, true, true, Some(0));
        assert!(tests.depth_test);
        assert!(tests.depth_write);
        assert_eq!(tests.depth_compare, 1);
        assert!(tests.stencil_test);
        assert_eq!(tests.cull_mode, 1);
        assert_eq!(tests.topology, 3);
        assert_eq!(tests.color_write_mask, Some(7));
        assert!(tests.blend);
        assert_eq!(tests.channels, 7);
        assert!(tests.depth_read_only);
        assert!(!tests.stencil_read_only);
        assert!(tests.viewport_known);
        assert_eq!(
            candidate_variants(Some(&tests), Some(0))
                .into_iter()
                .map(|kind| kind.name())
                .collect::<Vec<_>>(),
            vec![
                "depthTestDisabled",
                "stencilTestDisabled",
                "cullingDisabled",
                "writeMaskDisabled",
                "blendDisabled",
            ]
        );
        assert_eq!(
            analytic_blockers(&tests, ImageAspect::Color),
            Vec::<&'static str>::new()
        );
        let mut zero_mask = pipeline;
        zero_mask.blend_state.render_targets[0].render_target_write_mask = 0;
        let tests = tests_from_graphics(&zero_mask.view(), 1, true, true, Some(0));
        assert_eq!(
            analytic_blockers(&tests, ImageAspect::Color),
            vec!["color write mask", "blend keeps destination"]
        );
    }

    #[test]
    fn blend_channels_and_logic_op_follow_identity_equations() {
        let mut target = blend(0xf, true, false).render_targets[0];
        target.src_blend = 2;
        target.dest_blend = 1;
        assert_eq!(channels(0xf, true, false, 0, Some(target)), 0xf);
        target.src_blend = 1;
        target.dest_blend = 2;
        target.src_blend_alpha = 1;
        target.dest_blend_alpha = 2;
        assert_eq!(channels(0xf, true, false, 0, Some(target)), 0x0);
        assert_eq!(
            channels(0xf, true, true, logic_op_to_display(4), Some(target)),
            0x0
        );
        assert_eq!(channels(0xf, false, false, 0, Some(target)), 0xf);
        assert_eq!(logic_op_to_display(0), 0);
        assert_eq!(logic_op_to_display(2), 3);
        assert_eq!(logic_op_to_display(4), 5);
        assert_eq!(logic_op_to_display(6), 1);
        assert_eq!(logic_op_to_display(7), 14);
        assert_eq!(logic_op_to_display(15), 13);
        assert_eq!(
            active_target(&blend(0x7, false, false), Some(1)).map(|t| t.render_target_write_mask),
            Some(7)
        );
        assert_eq!(topology_to_display(1), 0);
        assert_eq!(topology_to_display(2), 1);
        assert_eq!(topology_to_display(4), 10);
    }

    #[test]
    fn state_object_generic_program_draws_produce_history_tests_and_blockers() {
        use lampas_core::ObjectId;
        use lampas_model::direct3d as md;

        let path = std::env::temp_dir().join(format!(
            "lampas-query-d3d12-history-state-object-{}.lcap",
            std::process::id()
        ));
        let identifier = md::ProgramIdentifier {
            opaque_data: [0x0102_0304_0506_0708, 2, 3, 4],
        };
        let mut identifier_bytes = Vec::new();
        for word in identifier.opaque_data {
            identifier_bytes.extend_from_slice(&word.to_le_bytes());
        }
        let texture = |name: &str, format: u32| md::ResourceDesc {
            name: name.to_owned(),
            heap: md::HeapType::Default,
            heap_flags: 0,
            alignment: 0,
            flags: 0,
            initial_state: 0,
            initial_layout: None,
            castable_formats: Vec::new(),
            clear: None,
            kind: md::ResourceKind::Texture(md::TextureDesc {
                dimension: md::TextureDimension::Texture2D,
                width: 4,
                height: 4,
                depth_or_array_size: 1,
                mip_levels: 1,
                format,
                sample_count: 1,
                sample_quality: 0,
                layout: 0,
                layout_guid: None,
                sampler_feedback_mip_region: [0, 0, 0],
            }),
            placement: md::ResourcePlacement::Committed,
        };
        let id = ObjectId::from_raw;
        let mut blend = blend(0x7, true, false);
        blend.render_targets[0].blend_enable = true;
        let records = vec![
            md::Record::CaptureInfo(md::CaptureInfo {
                tool_version: "0.1.0".to_owned(),
                feature_level: 0xc000,
                executable: "probe.exe".to_owned(),
                started_unix_seconds: 1,
                process_id: 2,
            }),
            md::Record::Device(md::DeviceInfo {
                name: "adapter".to_owned(),
                adapter_luid: 3,
            }),
            md::Record::Resource {
                id: id(1),
                created: 1,
                resource: texture("color", 28),
            },
            md::Record::Resource {
                id: id(2),
                created: 1,
                resource: texture("depth", 45),
            },
            md::Record::DescriptorHeap {
                id: id(3),
                heap: md::DescriptorHeapDesc {
                    heap_type: 2,
                    num_descriptors: 1,
                    flags: 0,
                    node_mask: 0,
                    gpu_start: 0,
                    increment: 32,
                },
            },
            md::Record::DescriptorHeap {
                id: id(4),
                heap: md::DescriptorHeapDesc {
                    heap_type: 3,
                    num_descriptors: 1,
                    flags: 0,
                    node_mask: 0,
                    gpu_start: 0,
                    increment: 32,
                },
            },
            md::Record::Descriptor {
                frame: 1,
                heap: id(3),
                index: 0,
                descriptor: md::Descriptor::RenderTargetView {
                    resource: Some(id(1)),
                    desc: None,
                },
            },
            md::Record::Descriptor {
                frame: 1,
                heap: id(4),
                index: 0,
                descriptor: md::Descriptor::DepthStencilView {
                    resource: Some(id(2)),
                    desc: Some(md::DsvDesc {
                        format: 45,
                        flags: 1,
                        dimension: md::DsvDimension::Texture2D { mip_slice: 0 },
                    }),
                },
            },
            md::Record::StateObject {
                id: id(6),
                state_object: md::StateObject {
                    base: None,
                    desc: md::StateObjectDesc {
                        object_type: 4,
                        roots: Vec::new(),
                        subobjects: vec![
                            md::StateSubobject::Graphics(Box::new(
                                md::PipelineSubobject::PrimitiveTopology(2),
                            )),
                            md::StateSubobject::Graphics(Box::new(
                                md::PipelineSubobject::SampleMask(0xffff_ffff),
                            )),
                            md::StateSubobject::Graphics(Box::new(md::PipelineSubobject::Blend(
                                Box::new(blend),
                            ))),
                            md::StateSubobject::Graphics(Box::new(
                                md::PipelineSubobject::DepthStencil(md::DepthStencilDesc {
                                    depth_enable: true,
                                    depth_write_mask: 1,
                                    depth_func: 2,
                                    stencil_enable: true,
                                    stencil_read_mask: 0xff,
                                    stencil_write_mask: 0,
                                    front_face: md::DepthStencilOp {
                                        stencil_fail_op: 1,
                                        stencil_depth_fail_op: 1,
                                        stencil_pass_op: 1,
                                        stencil_func: 8,
                                    },
                                    back_face: md::DepthStencilOp {
                                        stencil_fail_op: 1,
                                        stencil_depth_fail_op: 1,
                                        stencil_pass_op: 1,
                                        stencil_func: 8,
                                    },
                                }),
                            )),
                            md::StateSubobject::Graphics(Box::new(
                                md::PipelineSubobject::Rasterizer(md::RasterizerDesc {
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
                                }),
                            )),
                            md::StateSubobject::GenericProgram {
                                program_name: "Main".to_owned(),
                                exports: Vec::new(),
                                subobjects: vec![0, 1, 2, 3, 4],
                            },
                        ],
                    },
                },
            },
            md::Record::StateObjectIdentifier(md::StateObjectIdentifier {
                state_object: id(6),
                kind: md::IdentifierKind::Program,
                name: "Main".to_owned(),
                data: identifier_bytes,
            }),
            md::Record::Queue {
                id: id(20),
                queue: md::QueueDesc {
                    queue_type: 0,
                    priority: 0,
                    flags: 0,
                    node_mask: 0,
                },
                timestamp_frequency: 1,
            },
            md::Record::FrameBegin(1),
            md::Record::Submission {
                frame: 1,
                submission: md::Submission::Execute {
                    queue: id(20),
                    commands: vec![
                        md::Command::SetStateObject {
                            state_object: Some(id(6)),
                        },
                        md::Command::SetProgram {
                            program: md::SetProgram::GenericPipeline {
                                program_identifier: identifier,
                            },
                        },
                        md::Command::OMSetRenderTargets {
                            render_targets: vec![md::DescriptorRef {
                                heap: id(3),
                                index: 0,
                            }],
                            depth_stencil: Some(md::DescriptorRef {
                                heap: id(4),
                                index: 0,
                            }),
                        },
                        md::Command::RSSetViewports {
                            viewports: vec![md::Viewport {
                                top_left_x: 0.0,
                                top_left_y: 0.0,
                                width: 4.0,
                                height: 4.0,
                                min_depth: 0.0,
                                max_depth: 1.0,
                            }],
                        },
                        md::Command::DrawInstanced {
                            vertex_count_per_instance: 3,
                            instance_count: 1,
                            start_vertex_location: 0,
                            start_instance_location: 0,
                        },
                    ],
                },
            },
            md::Record::FrameEnd(1),
        ];
        let mut prepared = vec![md::Record::CaptureEnvironment(
            lampas_core::CaptureEnvironment::current(),
        )];
        prepared.extend_from_slice(&records);
        lampas_direct3d::file::write(&path, &prepared).unwrap();
        let capture = lampas_direct3d::file::Capture::load(
            &path,
            lampas_format::reader::Verification::Complete,
        )
        .unwrap();
        let request = crate::HistoryRequest {
            image: id(1),
            x: 0,
            y: 0,
            mip_level: 0,
            array_layer: 0,
            aspect: ImageAspect::Color,
        };
        let plans = analyze(&capture, 1, &request).unwrap();
        let plan = plans.get(&5).expect("draw plan");
        assert_eq!(plan.probes.len(), 3);
        assert_eq!(plan.probes[1].resource, id(2));
        assert_eq!(plan.color_slot, Some(0));
        assert!(plan.variant_replay);
        assert!(plan.blockers.is_empty());
        let tests = plan.tests.as_ref().expect("tests");
        assert!(tests.depth_test);
        assert!(tests.depth_write);
        assert_eq!(tests.depth_compare, 1);
        assert!(tests.stencil_test);
        assert_eq!(tests.cull_mode, 2);
        assert_eq!(tests.topology, 1);
        assert_eq!(tests.color_write_mask, Some(7));
        assert!(tests.blend);
        assert_eq!(tests.channels, 7);
        assert_eq!(tests.sample_mask, [0xffff_ffff, 0]);
        assert!(tests.depth_read_only);
        assert!(!tests.stencil_read_only);
        assert!(tests.viewport_known);
        assert!(!tests.scissor_known);

        let depth_request = crate::HistoryRequest {
            aspect: ImageAspect::Depth,
            ..request
        };
        let plans = analyze(&capture, 1, &depth_request).unwrap();
        let plan = plans.get(&5).expect("depth plan");
        assert_eq!(plan.blockers, vec!["depth read-only"]);
        let _ = std::fs::remove_file(&path);
    }
}
