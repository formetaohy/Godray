use std::collections::BTreeMap;

use lampas_core::ObjectId;
use lampas_direct3d::file::Capture;
use lampas_direct3d::windows::root_signature::{RootSignatureDesc, parse_root_signature};
use lampas_model::direct3d as md;
use lampas_shader::access::BindingClass;
use lampas_shader::access_trace::{DynamicAccess, StageAccess};
use lampas_shader::reflect::ShaderStage;

use crate::BindingReport;
use crate::adapter::Error;
use crate::adapter::direct3d::descriptor_resource_id;
use crate::adapter::direct3d::report::{
    command_graphics_state, d3d12_binding_slot, d3d12_stage_visibility,
};
use crate::adapter::direct3d::scope::{BindingScope, root_argument_slot};
use crate::adapter::direct3d::state::D3d12State;
use crate::frame::{
    Access, BindingAccess as ReportBindingAccess, ElementAccess, ResourceDynamicAccess,
};

pub const DEFAULT_CAPACITY: u32 = 1 << 14;

pub fn probe_event(capture: &Capture, frame: u32, event: u32) -> Result<DynamicAccess, Error> {
    Ok(lampas_direct3d::windows::dynamic_access(
        capture,
        frame,
        event,
        false,
        DEFAULT_CAPACITY,
    )?)
}

pub fn probe_frame(capture: &Capture, frame: u32) -> Result<BTreeMap<u32, DynamicAccess>, Error> {
    Ok(lampas_direct3d::windows::dynamic_access_frame(
        capture,
        frame,
        false,
        DEFAULT_CAPACITY,
    )?)
}

fn role_access(role: lampas_shader::access::BindingAccess) -> Option<Access> {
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

pub(crate) fn validated_stage(dynamic: &DynamicAccess, stage: ShaderStage) -> Option<&StageAccess> {
    dynamic
        .stages
        .iter()
        .find(|entry| entry.stage == stage && entry.complete())
}

pub(crate) fn stage_by_name(name: &str) -> Option<ShaderStage> {
    [
        ShaderStage::Vertex,
        ShaderStage::TessellationControl,
        ShaderStage::TessellationEvaluation,
        ShaderStage::Geometry,
        ShaderStage::Fragment,
        ShaderStage::Compute,
        ShaderStage::Task,
        ShaderStage::Mesh,
        ShaderStage::RayGeneration,
        ShaderStage::Intersection,
        ShaderStage::AnyHit,
        ShaderStage::ClosestHit,
        ShaderStage::Miss,
        ShaderStage::Callable,
        ShaderStage::Object,
        ShaderStage::Tile,
        ShaderStage::Node,
    ]
    .into_iter()
    .find(|stage| stage.name() == name)
}

fn head_access(entry: &lampas_shader::access_trace::BindingElementAccess) -> Option<Access> {
    role_access(entry.access)
}

fn bind_kind(class: BindingClass) -> Option<&'static str> {
    match class {
        BindingClass::ConstantBuffer => Some("cbuffer"),
        BindingClass::ShaderResource => Some("srv"),
        BindingClass::UnorderedAccess => Some("uav"),
        BindingClass::Buffer | BindingClass::Texture => None,
    }
}

fn push_dynamic_binding(
    resources: &mut BTreeMap<ObjectId, ResourceDynamicAccess>,
    resource: ObjectId,
    access: Access,
    element: ElementAccess,
) {
    let record = resources
        .entry(resource)
        .or_insert_with(|| ResourceDynamicAccess {
            resource,
            access,
            elements: Vec::new(),
            ranges: Vec::new(),
        });
    record.access = merge_access(Some(record.access), access);
    if !record.elements.contains(&element) {
        record.elements.push(element);
    }
}

fn bound_descriptor_heap(capture: &Capture, state: &D3d12State) -> Option<ObjectId> {
    state.heaps.iter().copied().find(|heap| {
        capture
            .descriptor_heaps
            .get(heap)
            .is_some_and(|desc| desc.heap_type == 0)
    })
}

fn heap_resource(state: &D3d12State, heap: Option<ObjectId>, index: u32) -> Option<ObjectId> {
    let reference = md::DescriptorRef { heap: heap?, index };
    state.descriptor(reference).and_then(descriptor_resource_id)
}

pub(crate) fn map_state_object_access(
    capture: &Capture,
    state: &D3d12State,
    dynamic: &DynamicAccess,
    bindings: &[BindingReport],
) -> EventDynamicAccess {
    let mut stages = Vec::new();
    let mut resources: BTreeMap<ObjectId, ResourceDynamicAccess> = BTreeMap::new();
    let heap = bound_descriptor_heap(capture, state);
    for stage in &dynamic.stages {
        if !stage.complete() {
            continue;
        }
        let report_stage = match (&state.program, stage.stage) {
            (Some(md::SetProgram::WorkGraph { .. }), ShaderStage::Compute) => "node",
            _ => stage.stage.name(),
        };
        if !stages.contains(&stage.stage) {
            stages.push(stage.stage);
        }
        if let Some(report_stage) = stage_by_name(report_stage)
            && !stages.contains(&report_stage)
        {
            stages.push(report_stage);
        }
        for entry in &stage.bindings {
            let Some(register) = entry.binding.binding.checked_add(entry.element) else {
                continue;
            };
            let Some(kind) = bind_kind(entry.binding.class) else {
                continue;
            };
            let Some(access) = head_access(entry) else {
                continue;
            };
            let element = ElementAccess {
                stage: stage.stage.name(),
                set: entry.binding.space,
                binding: entry.binding.binding,
                element: entry.element,
                access: ReportBindingAccess::from_shader(entry.access),
            };
            for binding in bindings.iter().filter(|binding| {
                binding.stage == report_stage
                    && binding.kind == kind
                    && binding.set == entry.binding.space
                    && binding.binding == register
            }) {
                let Some(resource) = binding.resource else {
                    continue;
                };
                push_dynamic_binding(&mut resources, resource, access, element.clone());
            }
        }
        for entry in &stage.heaps {
            let Some(access) = role_access(entry.access) else {
                continue;
            };
            let Some(resource) = heap_resource(state, heap, entry.index) else {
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
        }
    }
    for record in resources.values_mut() {
        record.elements.sort();
        record.elements.dedup();
    }
    EventDynamicAccess { stages, resources }
}

pub(crate) fn map_event_access(
    capture: &Capture,
    command: &md::Command,
    state: &D3d12State,
    dynamic: &DynamicAccess,
) -> EventDynamicAccess {
    let mut stages = Vec::new();
    let mut resources: BTreeMap<ObjectId, ResourceDynamicAccess> = BTreeMap::new();
    if state.state_object.is_some() || state.pipeline.is_none() {
        return EventDynamicAccess { stages, resources };
    }
    let graphics = command_graphics_state(capture, state, command);
    let signature = state
        .root_signature_blob(capture, graphics)
        .and_then(|blob| parse_root_signature(blob).ok());
    let arguments = state.arguments(graphics);
    let argument = root_argument_slot(arguments);
    let scopes: Vec<BindingScope<'_>> = signature
        .iter()
        .map(|signature: &RootSignatureDesc| BindingScope {
            signature,
            argument: &argument,
            label: "root",
        })
        .collect();
    let heap = bound_descriptor_heap(capture, state);
    for stage in &dynamic.stages {
        if !stage.complete() {
            continue;
        }
        if !stages.contains(&stage.stage) {
            stages.push(stage.stage);
        }
        let visibility = d3d12_stage_visibility(stage.stage);
        for entry in &stage.bindings {
            let Some(register) = entry.binding.binding.checked_add(entry.element) else {
                continue;
            };
            let (kind, range_type) = match entry.binding.class {
                BindingClass::ConstantBuffer => ("cbuffer", 2),
                BindingClass::ShaderResource => ("srv", 0),
                BindingClass::UnorderedAccess => ("uav", 1),
                BindingClass::Buffer | BindingClass::Texture => continue,
            };
            let Some(binding) = d3d12_binding_slot(
                state,
                &scopes,
                visibility,
                stage.stage.name(),
                kind,
                range_type,
                entry.binding.space,
                register,
                "",
            ) else {
                continue;
            };
            let Some(resource) = binding.resource else {
                continue;
            };
            let Some(access) = role_access(entry.access) else {
                continue;
            };
            let element = ElementAccess {
                stage: stage.stage.name(),
                set: entry.binding.space,
                binding: entry.binding.binding,
                element: entry.element,
                access: ReportBindingAccess::from_shader(entry.access),
            };
            push_dynamic_binding(&mut resources, resource, access, element);
        }
        for entry in &stage.heaps {
            let Some(resource) = heap_resource(state, heap, entry.index) else {
                continue;
            };
            let Some(access) = role_access(entry.access) else {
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
        }
    }
    for record in resources.values_mut() {
        record.elements.sort();
        record.elements.dedup();
    }
    EventDynamicAccess { stages, resources }
}
