use godray_model::vulkan::names;
use godray_vulkan::frame::{Capture, EventKind, Frame, FrameOp};

use crate::view::{AttachmentView, EventsView, FrameView, FramesView, PassView, PassesView};

use super::model::query_frame;

fn load_op(op: u32) -> Option<String> {
    names::attachment_load_op(op).map(str::to_owned)
}

fn store_op(op: u32) -> Option<String> {
    names::attachment_store_op(op).map(str::to_owned)
}

pub fn events_view(
    capture: &Capture,
    frame: &Frame,
    filter: &crate::EventFilter,
    only_draws: bool,
    limit: Option<usize>,
) -> EventsView {
    let query = query_frame(capture, frame);
    crate::view::events_view(&query, filter, only_draws, limit)
}

pub fn passes_view(_capture: &Capture, frame: &Frame) -> PassesView {
    let mut passes = Vec::new();
    for (index, event) in frame.events.iter().enumerate() {
        let kind = match event.kind {
            EventKind::Pass => "render-pass",
            EventKind::Subpass => "subpass",
            _ => continue,
        };
        let end_event = frame.events[index + 1..]
            .iter()
            .take_while(|next| next.depth > event.depth)
            .last()
            .map(|last| last.id.raw());
        let attachments = event
            .attachments
            .iter()
            .filter(|attachment| !attachment.image.is_none())
            .map(|attachment| {
                let role = attachment.usage.name().replace('_', "-");
                let mut view = AttachmentView::new(attachment.image.raw(), role)
                    .with_load(load_op(attachment.load_op))
                    .with_store(store_op(attachment.store_op))
                    .with_resolve(
                        attachment
                            .resolve
                            .filter(|resolve| !resolve.is_none())
                            .map(|resolve| resolve.raw()),
                    )
                    .with_format(
                        attachment
                            .format
                            .map(|format| format.bare_name().to_owned()),
                    );
                if attachment
                    .usage
                    .contains(godray_vulkan::frame::AttachmentUsage::DEPTH_STENCIL)
                    && attachment.stencil_load_op != attachment.load_op
                {
                    view.load = Some(format!(
                        "depth:{},stencil:{}",
                        load_op(attachment.load_op).unwrap_or_else(|| "?".to_owned()),
                        load_op(attachment.stencil_load_op).unwrap_or_else(|| "?".to_owned())
                    ));
                    view.store = Some(format!(
                        "depth:{},stencil:{}",
                        store_op(attachment.store_op).unwrap_or_else(|| "?".to_owned()),
                        store_op(attachment.stencil_store_op).unwrap_or_else(|| "?".to_owned())
                    ));
                }
                view
            })
            .collect();
        let mut pass = PassView::new(event.id.raw(), kind, event.label.clone())
            .with_depth(Some(event.depth))
            .with_attachments(attachments);
        pass.end_event = end_event;
        passes.push(pass);
    }
    PassesView {
        frame: frame.frame,
        passes,
    }
}

pub fn frames_view(capture: &Capture) -> FramesView {
    let mut frames = Vec::new();
    for &index in &capture.frames {
        let model = match Frame::build(capture, index) {
            Ok(frame) => frame,
            Err(_) => continue,
        };
        frames.push(frame_view(capture, &model));
    }
    FramesView { frames }
}

pub fn frame_view(capture: &Capture, frame: &Frame) -> FrameView {
    let query = query_frame(capture, frame);
    let passes = passes_view(capture, frame).passes.len();
    let submissions = capture
        .frame_ops
        .iter()
        .filter(|operation| {
            operation.frame_index() == frame.frame && matches!(operation, FrameOp::Submit(_))
        })
        .count();
    let presents = capture
        .frame_ops
        .iter()
        .filter(|operation| {
            operation.frame_index() == frame.frame && matches!(operation, FrameOp::Present(_))
        })
        .count();
    FrameView::from_query(&query, passes, submissions, presents)
}
