use godray_shader::reflect::ShaderStage;

use crate::view::GeometryStageView;

use super::cache::Cache;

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
    capture: &godray_vulkan::frame::Capture,
    frame: &godray_vulkan::frame::Frame,
    event: u32,
    fragment: bool,
    cache: &mut Cache,
) -> Vec<GeometryStageView> {
    let Some(entry) = frame.event(event) else {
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
        let Some(view) =
            cache.stage_view(capture, active.module, active.stage, &active.entry_point)
        else {
            continue;
        };
        stages.push((rank, (*view).clone()));
    }
    stages.sort_by_key(|(rank, _)| *rank);
    stages.into_iter().map(|(_, view)| view).collect()
}

pub(super) fn event_stages_cached(
    cache: &mut Cache,
    capture: &godray_vulkan::frame::Capture,
    frame: &godray_vulkan::frame::Frame,
    event: u32,
) -> Vec<GeometryStageView> {
    collect_stages(capture, frame, event, false, cache)
}

pub(super) fn event_stages(
    capture: &godray_vulkan::frame::Capture,
    frame: &godray_vulkan::frame::Frame,
    event: u32,
) -> Vec<GeometryStageView> {
    let mut cache = Cache::new();
    event_stages_cached(&mut cache, capture, frame, event)
}

pub fn interface_stages_cached(
    cache: &mut Cache,
    capture: &godray_vulkan::frame::Capture,
    frame: &godray_vulkan::frame::Frame,
    event: u32,
) -> Vec<GeometryStageView> {
    collect_stages(capture, frame, event, true, cache)
}

pub fn interface_stages(
    capture: &godray_vulkan::frame::Capture,
    frame: &godray_vulkan::frame::Frame,
    event: u32,
) -> Vec<GeometryStageView> {
    let mut cache = Cache::new();
    interface_stages_cached(&mut cache, capture, frame, event)
}

pub fn interface_findings_cached(
    cache: &mut Cache,
    capture: &godray_vulkan::frame::Capture,
    frame: &godray_vulkan::frame::Frame,
) -> Vec<crate::shader_interface::InterfaceFinding> {
    let findings = frame
        .events
        .iter()
        .filter(|event| event.kind == godray_vulkan::frame::EventKind::Draw)
        .flat_map(|event| {
            crate::shader_interface::interface_findings(
                event.id.raw(),
                &collect_stages(capture, frame, event.id.raw(), true, cache),
            )
        })
        .collect();
    crate::shader_interface::dedupe_interface_findings(findings)
}
