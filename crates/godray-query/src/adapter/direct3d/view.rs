use godray_core::ObjectId;
use godray_direct3d::file::Capture;
use godray_model::direct3d as md;

use crate::view::{AttachmentView, EventsView, FrameView, FramesView, PassView, PassesView};

use super::model::{command_description, descriptor_resource_id};
use super::report::query_frame;
use super::state::D3d12State;

fn beginning_access(access: &md::RenderPassBeginningAccess) -> String {
    match access {
        md::RenderPassBeginningAccess::Discard => "discard",
        md::RenderPassBeginningAccess::Preserve => "preserve",
        md::RenderPassBeginningAccess::Clear(_) => "clear",
        md::RenderPassBeginningAccess::NoAccess => "no-access",
        md::RenderPassBeginningAccess::PreserveLocalRender { .. } => "preserve-local-render",
        md::RenderPassBeginningAccess::PreserveLocalSrv { .. } => "preserve-local-srv",
        md::RenderPassBeginningAccess::PreserveLocalUav { .. } => "preserve-local-uav",
    }
    .to_owned()
}

fn ending_access(access: &md::RenderPassEndingAccess) -> String {
    match access {
        md::RenderPassEndingAccess::Discard => "discard",
        md::RenderPassEndingAccess::Preserve => "preserve",
        md::RenderPassEndingAccess::Resolve(_) => "resolve",
        md::RenderPassEndingAccess::NoAccess => "no-access",
        md::RenderPassEndingAccess::PreserveLocalRender { .. } => "preserve-local-render",
        md::RenderPassEndingAccess::PreserveLocalSrv { .. } => "preserve-local-srv",
        md::RenderPassEndingAccess::PreserveLocalUav { .. } => "preserve-local-uav",
    }
    .to_owned()
}

fn resolve_destination(access: &md::RenderPassEndingAccess) -> Option<u32> {
    match access {
        md::RenderPassEndingAccess::Resolve(resolve) => Some(resolve.destination.raw()),
        _ => None,
    }
}

fn format_of(capture: &Capture, resource: ObjectId) -> Option<String> {
    capture
        .resources
        .get(&resource)
        .and_then(|entry| entry.resource.pixel_format())
        .map(|format| format.bare_name().to_owned())
}

fn descriptor_resource(state: &D3d12State, reference: md::DescriptorRef) -> Option<ObjectId> {
    state.descriptor(reference).and_then(descriptor_resource_id)
}

fn is_derived_graphics_action(command: &md::Command) -> bool {
    matches!(
        command,
        md::Command::DrawInstanced { .. }
            | md::Command::DrawIndexedInstanced { .. }
            | md::Command::DispatchMesh { .. }
            | md::Command::ExecuteIndirect { .. }
            | md::Command::ClearBoundDepthStencilView { .. }
            | md::Command::ClearBoundRenderTargetViews { .. }
    )
}

fn derived_attachments(capture: &Capture, state: &D3d12State) -> Vec<AttachmentView> {
    let mut attachments = Vec::new();
    for target in &state.render_targets {
        if let Some(resource) = descriptor_resource(state, *target) {
            attachments.push(
                AttachmentView::new(resource.raw(), "color")
                    .with_format(format_of(capture, resource)),
            );
        }
    }
    if let Some(depth) = state.depth_stencil
        && let Some(resource) = descriptor_resource(state, depth)
    {
        attachments.push(
            AttachmentView::new(resource.raw(), "depth-stencil")
                .with_format(format_of(capture, resource)),
        );
    }
    attachments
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
        .frame_indices()
        .into_iter()
        .map(|frame| {
            let query = query_frame(capture, frame);
            let passes = passes_view(capture, frame).passes.len();
            let entry = capture.frames.get(&frame);
            let submissions = entry.map(|entry| entry.submissions.len()).unwrap_or(0);
            let presents = usize::from(entry.is_some_and(|entry| entry.present.is_some()));
            FrameView::from_query(&query, passes, submissions, presents)
        })
        .collect();
    FramesView { frames }
}

pub fn passes_view(capture: &Capture, frame: u32) -> PassesView {
    let entry = capture.frames.get(&frame);
    let commands: Vec<&md::Command> = entry
        .map(|entry| entry.commands().collect())
        .unwrap_or_default();
    let owners: Vec<u64> = entry
        .map(|entry| {
            entry
                .command_owners()
                .map(|(_, sequence)| sequence)
                .collect()
        })
        .unwrap_or_default();
    let mut state = D3d12State::new(capture, frame);
    let mut passes: Vec<PassView> = Vec::new();
    let mut explicit: Option<usize> = None;
    let mut derived: Option<(Vec<(u32, String)>, usize)> = None;
    for (position, command) in commands.iter().enumerate() {
        if position == 0 || owners.get(position) != owners.get(position - 1) {
            state.reset_command_list();
            explicit = None;
            derived = None;
        }
        let event = position as u32 + 1;
        match command {
            md::Command::BeginRenderPass {
                render_targets,
                depth_stencil,
                ..
            } => {
                derived = None;
                let mut attachments = Vec::new();
                for target in render_targets {
                    let Some(resource) = descriptor_resource(&state, target.view) else {
                        continue;
                    };
                    let view = AttachmentView::new(resource.raw(), "color")
                        .with_load(Some(beginning_access(&target.beginning)))
                        .with_store(Some(ending_access(&target.ending)))
                        .with_resolve(resolve_destination(&target.ending))
                        .with_format(format_of(capture, resource));
                    attachments.push(view);
                }
                if let Some(depth) = depth_stencil
                    && let Some(resource) = descriptor_resource(&state, depth.view)
                {
                    attachments.push(
                        AttachmentView::new(resource.raw(), "depth-stencil")
                            .with_load(Some(beginning_access(&depth.depth_beginning)))
                            .with_store(Some(ending_access(&depth.depth_ending)))
                            .with_resolve(resolve_destination(&depth.depth_ending))
                            .with_format(format_of(capture, resource)),
                    );
                }
                passes.push(
                    PassView::new(event, "render-pass", command_description(command))
                        .with_attachments(attachments),
                );
                explicit = Some(passes.len() - 1);
            }
            md::Command::EndRenderPass => {
                if let Some(index) = explicit.take() {
                    passes[index].end_event = Some(event);
                }
            }
            _ if explicit.is_none() && is_derived_graphics_action(command) => {
                let attachments = derived_attachments(capture, &state);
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
                    if let Some((_, index)) = derived.as_ref() {
                        passes[*index].end_event = Some(event);
                    }
                }
            }
            _ => {}
        }
        state.apply(command);
    }
    PassesView { frame, passes }
}
