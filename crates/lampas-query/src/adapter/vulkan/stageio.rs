use lampas_model::vulkan::Object;
use lampas_shader::reflect::ShaderStage;

use crate::view::GeometryStageView;

fn rank(stage: ShaderStage) -> Option<u8> {
    Some(match stage {
        ShaderStage::Vertex => 0,
        ShaderStage::TessellationControl => 1,
        ShaderStage::TessellationEvaluation => 2,
        ShaderStage::Geometry => 3,
        ShaderStage::Task => 4,
        ShaderStage::Mesh => 5,
        ShaderStage::Fragment => 6,
        _ => return None,
    })
}

fn collect_stages(
    capture: &lampas_frame::Capture,
    frame: &lampas_frame::Frame,
    event: u32,
    fragment: bool,
) -> Vec<GeometryStageView> {
    let Some(entry) = frame
        .events
        .iter()
        .find(|candidate| candidate.id.raw() == event)
    else {
        return Vec::new();
    };
    let mut stages: Vec<(u8, GeometryStageView)> = Vec::new();
    for active in super::constants::active_stages(capture, entry) {
        let Some(rank) = rank(active.stage) else {
            continue;
        };
        if !fragment && rank > 5 {
            continue;
        }
        if stages.iter().any(|(existing, _)| *existing == rank) {
            continue;
        }
        let words = match capture
            .objects
            .get(active.module)
            .map(|entry| &entry.object)
        {
            Some(Object::Shader(shader)) => shader.code.clone(),
            Some(Object::ShaderObject(object)) => {
                super::reflection::words_of_object(object).unwrap_or_default()
            }
            _ => continue,
        };
        if words.is_empty() {
            continue;
        }
        let io = lampas_shader::stageio::spirv(
            &words,
            active.stage,
            (!active.entry_point.is_empty()).then_some(active.entry_point.as_str()),
        )
        .unwrap_or_default();
        stages.push((
            rank,
            GeometryStageView::of(
                active.stage,
                (!active.entry_point.is_empty()).then_some(active.entry_point),
                io,
            ),
        ));
    }
    stages.sort_by_key(|(rank, _)| *rank);
    stages.into_iter().map(|(_, view)| view).collect()
}

pub(super) fn event_stages(
    capture: &lampas_frame::Capture,
    frame: &lampas_frame::Frame,
    event: u32,
) -> Vec<GeometryStageView> {
    collect_stages(capture, frame, event, false)
}

pub fn interface_stages(
    capture: &lampas_frame::Capture,
    frame: &lampas_frame::Frame,
    event: u32,
) -> Vec<GeometryStageView> {
    collect_stages(capture, frame, event, true)
}
