use std::collections::BTreeMap;

use lampas_core::ObjectId;
use lampas_metal::file::Capture;
use lampas_shader::access::BindingAccess;
use lampas_shader::access_trace::{DynamicAccess, StageAccess};
use lampas_shader::reflect::ShaderStage;

use crate::adapter::Error;
use crate::adapter::metal::report::{MetalFrameState, view_resource};
use crate::frame::{
    Access, BindingAccess as ReportBindingAccess, ElementAccess, ResourceDynamicAccess,
};

pub fn probe_event(capture: &Capture, frame: u32, event: u32) -> Result<DynamicAccess, Error> {
    Ok(lampas_metal::access_trace::dynamic_access(
        capture,
        frame,
        event,
        false,
        lampas_metal::access_trace::DEFAULT_CAPACITY,
    )?)
}

pub fn probe_frame(capture: &Capture, frame: u32) -> Result<BTreeMap<u32, DynamicAccess>, Error> {
    Ok(lampas_metal::access_trace::dynamic_access_frame(
        capture,
        frame,
        false,
        lampas_metal::access_trace::DEFAULT_CAPACITY,
    )?)
}

pub(crate) fn stage_by_name(name: &str) -> Option<ShaderStage> {
    Some(match name {
        "vertex" => ShaderStage::Vertex,
        "fragment" => ShaderStage::Fragment,
        "tile" => ShaderStage::Tile,
        "object" => ShaderStage::Object,
        "mesh" => ShaderStage::Mesh,
        "compute" => ShaderStage::Compute,
        _ => return None,
    })
}

fn stage_index(stage: ShaderStage) -> usize {
    match stage {
        ShaderStage::Vertex => 0,
        ShaderStage::Fragment => 1,
        ShaderStage::Tile => 2,
        ShaderStage::Object => 3,
        ShaderStage::Mesh => 4,
        _ => 5,
    }
}

fn role_access(role: BindingAccess) -> Option<Access> {
    match (role.read, role.write) {
        (true, true) => Some(Access::ReadWrite),
        (true, false) => Some(Access::Read),
        (false, true) => Some(Access::Write),
        (false, false) => None,
    }
}

fn combine_access(existing: Access, incoming: Access) -> Access {
    let read = matches!(existing, Access::Read | Access::ReadWrite)
        || matches!(incoming, Access::Read | Access::ReadWrite);
    let write = matches!(existing, Access::Write | Access::ReadWrite)
        || matches!(incoming, Access::Write | Access::ReadWrite);
    match (read, write) {
        (true, true) => Access::ReadWrite,
        (true, false) => Access::Read,
        (false, true) => Access::Write,
        (false, false) => Access::State,
    }
}

fn merge_access(existing: Option<Access>, incoming: Access) -> Access {
    existing.map_or(incoming, |existing| combine_access(existing, incoming))
}

pub(crate) struct EventDynamicAccess {
    pub stages: Vec<ShaderStage>,
    pub resources: BTreeMap<ObjectId, ResourceDynamicAccess>,
}

pub(crate) fn map_event_access(
    capture: &Capture,
    state: &MetalFrameState,
    dynamic: &DynamicAccess,
) -> EventDynamicAccess {
    let mut stages = Vec::new();
    let mut resources: BTreeMap<ObjectId, ResourceDynamicAccess> = BTreeMap::new();
    for stage_kind in [
        ShaderStage::Vertex,
        ShaderStage::Fragment,
        ShaderStage::Tile,
        ShaderStage::Object,
        ShaderStage::Mesh,
        ShaderStage::Compute,
    ] {
        let Some(stage_access) = dynamic.stage(stage_kind) else {
            continue;
        };
        if !stage_access.complete() {
            continue;
        }
        stages.push(stage_kind);
        let index = stage_index(stage_kind);
        for entry in &stage_access.bindings {
            let Some(access) = role_access(entry.access) else {
                continue;
            };
            let Some(slot) = entry.binding.binding.checked_add(entry.element) else {
                continue;
            };
            let resource = match entry.binding.class {
                lampas_shader::access::BindingClass::Buffer => {
                    state.buffers[index].get(&slot).copied()
                }
                lampas_shader::access::BindingClass::Texture => state.textures[index]
                    .get(&slot)
                    .and_then(|texture| texture.map(|texture| view_resource(capture, texture))),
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
            record.access = merge_access(Some(record.access), access);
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
