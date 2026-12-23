use std::collections::BTreeMap;

use lampas_core::ObjectId;
use lampas_direct3d::d3d11::Capture;
use lampas_model::direct3d11 as md;
use lampas_shader::access_trace::{DynamicAccess, StageAccess};
use lampas_shader::reflect::ShaderStage;

use crate::adapter::Error;
use crate::adapter::direct3d11::report::{D3d11DrawState, stage_index, view_target};
use crate::frame::{
    Access, BindingAccess as ReportBindingAccess, ElementAccess, ResourceDynamicAccess,
};

pub fn probe_event(capture: &Capture, frame: u32, event: u32) -> Result<DynamicAccess, Error> {
    Ok(lampas_direct3d::windows::dynamic_access_d3d11(
        capture, frame, event, false,
    )?)
}

pub fn probe_frame(capture: &Capture, frame: u32) -> Result<BTreeMap<u32, DynamicAccess>, Error> {
    Ok(lampas_direct3d::windows::dynamic_access_frame_d3d11(
        capture, frame, false,
    )?)
}

pub fn probe_events(
    capture: &Capture,
    frame: u32,
    events: &[u32],
) -> Result<BTreeMap<u32, DynamicAccess>, Error> {
    Ok(lampas_direct3d::windows::dynamic_access_frame_events_d3d11(
        capture, frame, events, false,
    )?)
}

pub(crate) fn shader_stage(stage: md::ShaderStage) -> ShaderStage {
    match stage {
        md::ShaderStage::Vertex => ShaderStage::Vertex,
        md::ShaderStage::Pixel => ShaderStage::Fragment,
        md::ShaderStage::Compute => ShaderStage::Compute,
        md::ShaderStage::Geometry => ShaderStage::Geometry,
        md::ShaderStage::Hull => ShaderStage::TessellationControl,
        md::ShaderStage::Domain => ShaderStage::TessellationEvaluation,
    }
}

pub(crate) struct EventDynamicAccess {
    pub stages: Vec<ShaderStage>,
    pub resources: BTreeMap<ObjectId, ResourceDynamicAccess>,
}

pub(crate) fn map_event_access(
    capture: &Capture,
    state: &D3d11DrawState,
    dynamic: &DynamicAccess,
) -> EventDynamicAccess {
    let mut stages = Vec::new();
    let mut resources: BTreeMap<ObjectId, ResourceDynamicAccess> = BTreeMap::new();
    for stage in [
        md::ShaderStage::Vertex,
        md::ShaderStage::Hull,
        md::ShaderStage::Domain,
        md::ShaderStage::Geometry,
        md::ShaderStage::Pixel,
        md::ShaderStage::Compute,
    ] {
        let stage_kind = shader_stage(stage);
        let Some(stage_access) = dynamic.stage(stage_kind) else {
            continue;
        };
        if !stage_access.complete() {
            continue;
        }
        stages.push(stage_kind);
        let index = stage_index(stage);
        for entry in &stage_access.bindings {
            let Some(access) = Access::from_read_write(entry.access.read, entry.access.write)
            else {
                continue;
            };
            let Some(register) = entry.binding.binding.checked_add(entry.element) else {
                continue;
            };
            let resource = match entry.binding.class {
                lampas_shader::access::BindingClass::ConstantBuffer => state.constant_buffers
                    [index]
                    .get(&register)
                    .map(|buffer| buffer.buffer),
                lampas_shader::access::BindingClass::ShaderResource => state.shader_resources
                    [index]
                    .get(&register)
                    .and_then(|view| view_target(capture, *view).0),
                lampas_shader::access::BindingClass::UnorderedAccess => match stage {
                    md::ShaderStage::Pixel => state
                        .om_uavs
                        .get(&register)
                        .and_then(|view| view_target(capture, *view).0),
                    md::ShaderStage::Compute => state
                        .cs_uavs
                        .get(&register)
                        .and_then(|view| view_target(capture, *view).0),
                    _ => None,
                },
                _ => None,
            };
            let Some(resource) = resource else {
                continue;
            };
            let record = resources
                .entry(resource)
                .or_insert_with(|| ResourceDynamicAccess {
                    resource,
                    access,
                    elements: Vec::new(),
                    ranges: Vec::new(),
                });
            record.access = record.access.merge(access);
            let element = ElementAccess {
                stage: stage_kind.name(),
                set: entry.binding.space,
                binding: entry.binding.binding,
                element: entry.element,
                access: ReportBindingAccess::from_shader(entry.access),
            };
            if !record.elements.contains(&element) {
                record.elements.push(element);
            }
        }
    }
    for record in resources.values_mut() {
        record.elements.sort();
        record.elements.dedup();
    }
    EventDynamicAccess { stages, resources }
}

pub(crate) fn validated_stages(dynamic: &DynamicAccess) -> Vec<&StageAccess> {
    dynamic
        .stages
        .iter()
        .filter(|stage| stage.complete())
        .collect()
}
