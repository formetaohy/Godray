use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use godray_core::ObjectId;
use godray_direct3d::file::Capture;
use godray_direct3d::windows::root_signature::{
    DescriptorRangeDesc, RootDescriptorKind, RootParameterBody, parse_root_signature,
};
use godray_model::ContentStage;
use godray_model::direct3d as md;
use godray_shader::LayoutType;
use godray_shader::dxbc::reflect::{ConstantBuffer, Reflection};
use godray_shader::reflect::ShaderStage;

use crate::adapter::Error;
use crate::adapter::debug::DebugSearch;
use crate::constants::{ConstantBinding, ConstantKind, Constants, constant_window};

use super::scope::{
    BindingScope, RootArgumentValue, gpu_address_buffer, gpu_handle_reference,
    local_record_argument, local_record_offsets, root_argument_slot,
};
use super::state::{D3d12State, RootArgument};
use super::stateobject::{
    generic_program, program_name, signature_desc, state_graph, work_graph_program,
};

fn is_draw_or_dispatch(command: &md::Command) -> bool {
    matches!(
        command,
        md::Command::DrawInstanced { .. }
            | md::Command::DrawIndexedInstanced { .. }
            | md::Command::Dispatch { .. }
            | md::Command::DispatchMesh { .. }
            | md::Command::DispatchRays { .. }
            | md::Command::DispatchGraph { .. }
            | md::Command::ExecuteIndirect { .. }
    )
}

pub(super) fn stage_for_subobject(
    subobject: &md::PipelineSubobject,
) -> Option<(ShaderStage, &'static str, u32, &[u8])> {
    let stage = match subobject {
        md::PipelineSubobject::VertexShader(code) => {
            (ShaderStage::Vertex, "vs", 1, code.as_slice())
        }
        md::PipelineSubobject::HullShader(code) => {
            (ShaderStage::TessellationControl, "hs", 2, code.as_slice())
        }
        md::PipelineSubobject::DomainShader(code) => (
            ShaderStage::TessellationEvaluation,
            "ds",
            3,
            code.as_slice(),
        ),
        md::PipelineSubobject::GeometryShader(code) => {
            (ShaderStage::Geometry, "gs", 4, code.as_slice())
        }
        md::PipelineSubobject::PixelShader(code) => {
            (ShaderStage::Fragment, "ps", 5, code.as_slice())
        }
        md::PipelineSubobject::ComputeShader(code) => {
            (ShaderStage::Compute, "cs", 0, code.as_slice())
        }
        md::PipelineSubobject::AmplificationShader(code) => {
            (ShaderStage::Task, "as", 6, code.as_slice())
        }
        md::PipelineSubobject::MeshShader(code) => (ShaderStage::Mesh, "ms", 7, code.as_slice()),
        _ => return None,
    };
    (!stage.3.is_empty()).then_some(stage)
}

pub(super) fn stage_for_pipeline(
    pipeline: &md::PipelineDesc,
) -> Vec<(ShaderStage, &'static str, u32, &[u8])> {
    let mut stages = Vec::new();
    match pipeline {
        md::PipelineDesc::Graphics(graphics) => {
            for (stage, name, visibility, code) in [
                (ShaderStage::Vertex, "vs", 1, graphics.vs.as_slice()),
                (
                    ShaderStage::TessellationControl,
                    "hs",
                    2,
                    graphics.hs.as_slice(),
                ),
                (
                    ShaderStage::TessellationEvaluation,
                    "ds",
                    3,
                    graphics.ds.as_slice(),
                ),
                (ShaderStage::Geometry, "gs", 4, graphics.gs.as_slice()),
                (ShaderStage::Fragment, "ps", 5, graphics.ps.as_slice()),
            ] {
                if !code.is_empty() {
                    stages.push((stage, name, visibility, code));
                }
            }
        }
        md::PipelineDesc::Compute(compute) => {
            stages.push((ShaderStage::Compute, "cs", 0, compute.cs.as_slice()));
        }
        md::PipelineDesc::Stream(stream) => {
            for subobject in &stream.subobjects {
                if let Some(stage) = stage_for_subobject(subobject) {
                    stages.push(stage);
                }
            }
        }
    }
    stages
}

fn shader_reflection(
    bytecode: &[u8],
    stage: ShaderStage,
    search: &DebugSearch,
) -> Result<Option<Reflection>, String> {
    super::reflect_bytecode(bytecode, stage, search)
}

pub(crate) fn buffer_size(capture: &Capture, resource: ObjectId) -> Option<u64> {
    match &capture.resources.get(&resource)?.resource.kind {
        md::ResourceKind::Buffer { size } => Some(*size),
        md::ResourceKind::Texture(_) => None,
    }
}

fn written_before(capture: &Capture, frame: u32, event: u32) -> BTreeSet<ObjectId> {
    crate::adapter::written_before(&super::query_frame(capture, frame).events, event)
}

struct BoundBuffer {
    binding_index: usize,
    resource: ObjectId,
    offset: u64,
    effective: u64,
}

fn lookup_descriptor(
    descriptors: &BTreeMap<md::DescriptorRef, md::Descriptor>,
    base: md::DescriptorRef,
    offset: u32,
) -> Option<(ObjectId, u64, u32)> {
    let index = base.index.checked_add(offset)?;
    let reference = md::DescriptorRef {
        heap: base.heap,
        index,
    };
    match descriptors.get(&reference)? {
        md::Descriptor::ConstantBufferView {
            buffer,
            offset,
            size,
        } => Some(((*buffer)?, *offset, *size)),
        _ => None,
    }
}

const UNBOUNDED_DESCRIPTOR_COUNT: u32 = u32::MAX;
const MAX_CONSTANT_BUFFER_SLOTS: u32 = 1024;

fn emit_descriptor_table_cbuffer(
    capture: &Capture,
    descriptors: &BTreeMap<md::DescriptorRef, md::Descriptor>,
    ranges: &[DescriptorRangeDesc],
    argument: Option<md::DescriptorRef>,
    cbuffer: &ConstantBuffer,
    layout: &LayoutType,
    stage: ShaderStage,
    node: Option<&str>,
    bindings: &mut Vec<ConstantBinding>,
    needed: &mut BTreeSet<ObjectId>,
    resolved: &mut Vec<BoundBuffer>,
) -> bool {
    let Some(range) = ranges.iter().find(|range| {
        range.range_type == 2
            && range.space == cbuffer.space
            && cbuffer.register >= range.base_register
            && cbuffer.register < range.base_register.saturating_add(range.count)
    }) else {
        return false;
    };
    let Some(base) = argument else {
        bindings.push(ConstantBinding {
            stage: stage.name().to_owned(),
            kind: ConstantKind::ConstantBuffer,
            set: Some(cbuffer.space),
            binding: Some(cbuffer.register),
            bank: None,
            node: node.map(str::to_owned),
            name: cbuffer.name.clone(),
            resource: None,
            offset: 0,
            size: u64::from(layout.size()),
            layout: Some(layout.clone()),
            bytes: None,
            issue: Some("descriptor table is not bound to this root parameter".to_owned()),
            access: None,
        });
        return true;
    };
    let unbounded = cbuffer.count == UNBOUNDED_DESCRIPTOR_COUNT;
    let array = cbuffer.count > 1;
    let slots = if unbounded {
        MAX_CONSTANT_BUFFER_SLOTS
    } else {
        cbuffer.count.clamp(1, MAX_CONSTANT_BUFFER_SLOTS)
    };
    let requested = u64::from(layout.size());
    for element in 0..slots {
        let name = if array {
            format!("{}[{element}]", cbuffer.name)
        } else {
            cbuffer.name.clone()
        };
        let Some(register) = cbuffer.register.checked_add(element) else {
            break;
        };
        let covered = register >= range.base_register
            && register < range.base_register.saturating_add(range.count);
        if !covered {
            break;
        }
        let offset = range.offset.checked_add(register - range.base_register);
        let Some(table_offset) = offset else {
            bindings.push(ConstantBinding {
                stage: stage.name().to_owned(),
                kind: ConstantKind::ConstantBuffer,
                set: Some(cbuffer.space),
                binding: Some(register),
                bank: None,
                node: node.map(str::to_owned),
                name,
                resource: None,
                offset: 0,
                size: requested,
                layout: Some(layout.clone()),
                bytes: None,
                issue: Some("Direct3D 12 descriptor table offset overflow".to_owned()),
                access: None,
            });
            break;
        };
        match lookup_descriptor(descriptors, base, table_offset) {
            Some((resource, descriptor_offset, descriptor_size)) => {
                let limit = buffer_size(capture, resource)
                    .unwrap_or(0)
                    .min(descriptor_offset.saturating_add(u64::from(descriptor_size)));
                let window = constant_window(layout, descriptor_offset, limit, None);
                needed.insert(resource);
                let binding_index = bindings.len();
                bindings.push(ConstantBinding {
                    stage: stage.name().to_owned(),
                    kind: ConstantKind::ConstantBuffer,
                    set: Some(cbuffer.space),
                    binding: Some(register),
                    bank: None,
                    node: node.map(str::to_owned),
                    name,
                    resource: Some(resource),
                    offset: descriptor_offset,
                    size: window.requested,
                    layout: Some(layout.clone()),
                    bytes: None,
                    issue: window.short.then(|| {
                        format!(
                            "buffer {} holds {limit} bytes, shorter than the constant buffer",
                            resource.raw()
                        )
                    }),
                    access: None,
                });
                resolved.push(BoundBuffer {
                    binding_index,
                    resource,
                    offset: descriptor_offset,
                    effective: window.effective,
                });
            }
            None => {
                if unbounded && element > 0 {
                    break;
                }
                bindings.push(ConstantBinding {
                    stage: stage.name().to_owned(),
                    kind: ConstantKind::ConstantBuffer,
                    set: Some(cbuffer.space),
                    binding: Some(register),
                    bank: None,
                    node: node.map(str::to_owned),
                    name,
                    resource: None,
                    offset: 0,
                    size: requested,
                    layout: Some(layout.clone()),
                    bytes: None,
                    issue: Some(format!(
                        "descriptor {}:{} is not a constant buffer view",
                        base.heap.raw(),
                        base.index.saturating_add(table_offset)
                    )),
                    access: None,
                });
                if unbounded {
                    break;
                }
            }
        }
    }
    true
}

fn emit_heap_cbuffer_bindings(
    capture: &Capture,
    state: &D3d12State,
    stage: ShaderStage,
    bytecode: &[u8],
    access: Option<&godray_shader::access::AccessSet>,
    bindings: &mut Vec<ConstantBinding>,
    needed: &mut BTreeSet<ObjectId>,
    resolved: &mut Vec<BoundBuffer>,
) {
    let heap_bindings = godray_direct3d::windows::dxil_heap_bindings(bytecode);
    if heap_bindings.is_empty() {
        return;
    }
    let bound = state.heaps.iter().copied().find(|heap| {
        capture
            .descriptor_heaps
            .get(heap)
            .is_some_and(|desc| desc.heap_type == 0)
    });
    for heap_binding in heap_bindings {
        if heap_binding.heap != godray_shader::HeapKind::Resource
            || heap_binding.kind != godray_shader::BindingKind::UniformBuffer
        {
            continue;
        }
        let layout = heap_binding.layout.clone();
        let targets: Vec<(u32, md::Descriptor)> = match (bound, heap_binding.index) {
            (Some(heap), Some(index)) => state
                .descriptor(md::DescriptorRef { heap, index })
                .cloned()
                .map(|descriptor| (index, descriptor))
                .into_iter()
                .collect(),
            (Some(heap), None) => {
                let range = md::DescriptorRef { heap, index: 0 }..=md::DescriptorRef {
                    heap,
                    index: u32::MAX,
                };
                let mut entries: Vec<(u32, md::Descriptor)> = state
                    .descriptors
                    .range(range)
                    .map(|(reference, descriptor)| (reference.index, descriptor.clone()))
                    .collect();
                entries.sort_by_key(|(index, _)| *index);
                entries
            }
            (None, _) => Vec::new(),
        };
        if targets.is_empty() {
            bindings.push(ConstantBinding {
                stage: stage.name().to_owned(),
                kind: ConstantKind::ConstantBuffer,
                set: Some(0),
                binding: Some(heap_binding.index.unwrap_or(0)),
                bank: None,
                node: None,
                name: heap_binding.index.map_or_else(
                    || "ResourceDescriptorHeap[]".to_owned(),
                    |index| format!("ResourceDescriptorHeap[{index}]"),
                ),
                resource: None,
                offset: 0,
                size: heap_binding
                    .size
                    .map(u64::from)
                    .or_else(|| layout.as_ref().map(|layout| u64::from(layout.size())))
                    .unwrap_or(0),
                layout,
                bytes: None,
                issue: Some(
                    "resource descriptor heap is not bound or holds no constant buffer view"
                        .to_owned(),
                ),
                access: None,
            });
            continue;
        }
        for (index, descriptor) in targets {
            let md::Descriptor::ConstantBufferView {
                buffer: Some(resource),
                offset,
                size,
            } = descriptor
            else {
                continue;
            };
            let limit = if size == 0 {
                buffer_size(capture, resource).unwrap_or(0)
            } else {
                buffer_size(capture, resource)
                    .unwrap_or(0)
                    .min(offset.saturating_add(u64::from(size)))
            };
            let (requested, effective, issue) = match layout.as_ref() {
                Some(layout) => {
                    let window = constant_window(layout, offset, limit, None);
                    (
                        window.requested,
                        window.effective,
                        window.short.then(|| {
                            format!(
                                "buffer {} holds {} bytes, shorter than the constant buffer",
                                resource.raw(),
                                buffer_size(capture, resource).unwrap_or(0)
                            )
                        }),
                    )
                }
                None => {
                    let requested = u64::from(size);
                    let effective = requested.min(limit.saturating_sub(offset));
                    (
                        requested,
                        effective,
                        (effective < requested).then(|| {
                            format!(
                                "buffer {} holds {} bytes, shorter than the constant buffer view",
                                resource.raw(),
                                buffer_size(capture, resource).unwrap_or(0)
                            )
                        }),
                    )
                }
            };
            needed.insert(resource);
            let access_role = access
                .and_then(|access| {
                    access.heap_access(godray_shader::HeapKind::Resource, Some(index))
                })
                .map(crate::BindingAccess::from_shader);
            resolved.push(BoundBuffer {
                binding_index: bindings.len(),
                resource,
                offset,
                effective,
            });
            bindings.push(ConstantBinding {
                stage: stage.name().to_owned(),
                kind: ConstantKind::ConstantBuffer,
                set: Some(0),
                binding: Some(index),
                bank: None,
                node: None,
                name: format!("ResourceDescriptorHeap[{index}]"),
                resource: Some(resource),
                offset,
                size: requested,
                layout: layout.clone(),
                bytes: None,
                issue,
                access: access_role,
            });
        }
    }
}

pub fn constants_text(
    capture: &Capture,
    frame: u32,
    event: u32,
    stage_filter: Option<ShaderStage>,
    pdb_dirs: &[PathBuf],
) -> Result<String, Error> {
    let report = constants_report(capture, frame, event, stage_filter, pdb_dirs)?;
    Ok(crate::constants::constants_text(&report))
}

pub fn constants_report(
    capture: &Capture,
    frame: u32,
    event: u32,
    stage_filter: Option<ShaderStage>,
    pdb_dirs: &[PathBuf],
) -> Result<Constants, Error> {
    constants_report_with_dynamic(capture, frame, event, stage_filter, pdb_dirs, None)
}

pub fn constants_report_with_dynamic(
    capture: &Capture,
    frame: u32,
    event: u32,
    stage_filter: Option<ShaderStage>,
    pdb_dirs: &[PathBuf],
    dynamic: Option<&godray_shader::access_trace::DynamicAccess>,
) -> Result<Constants, Error> {
    let entry = capture.frames.get(&frame).ok_or(Error::Direct3D(
        godray_direct3d::file::Error::MissingFrame { frame },
    ))?;
    let commands: Vec<&md::Command> = entry.commands().collect();
    let command = commands
        .get(event.saturating_sub(1) as usize)
        .filter(|_| event != 0)
        .ok_or_else(|| Error::MissingEvent {
            path: capture.path.clone(),
            event,
        })?;
    if !is_draw_or_dispatch(command) {
        return Err(Error::UnsupportedQuery(format!(
            "event {event} is not a draw or dispatch"
        )));
    }
    let state = D3d12State::state_at(capture, frame, event)?;
    let search = DebugSearch::new(&capture.path, &capture.debug_files, pdb_dirs);
    if matches!(command, md::Command::DispatchGraph { .. }) {
        match &state.program {
            Some(md::SetProgram::WorkGraph {
                program_identifier,
                node_local_root_arguments_table,
                ..
            }) => {
                return work_graph_constants_report(
                    capture,
                    frame,
                    event,
                    &state,
                    *program_identifier,
                    *node_local_root_arguments_table,
                    stage_filter,
                    &search,
                );
            }
            Some(md::SetProgram::MlirProgram { .. }) => {
                return Err(Error::UnsupportedQuery(
                    "Direct3D 12 MLIR program bytecode is compiled by the driver and carries no shader reflection or constants layout".to_owned(),
                ));
            }
            _ => {}
        }
    }
    if let Some(state_object) = state.state_object {
        return state_object_constants_report(
            capture,
            frame,
            event,
            command,
            state_object,
            &state,
            stage_filter,
            &search,
        );
    }
    let Some(pipeline_id) = state.pipeline else {
        return Ok(Constants {
            frame,
            event,
            bindings: Vec::new(),
            elements: Vec::new(),
        });
    };
    let Some(pipeline) = capture.pipelines.get(&pipeline_id) else {
        return Err(Error::Direct3D(
            godray_direct3d::file::Error::MissingPipeline {
                pipeline: pipeline_id.raw(),
            },
        ));
    };
    let graphics = !pipeline.compute_only();
    let signature = state
        .root_signature_blob(capture, graphics)
        .and_then(|blob| parse_root_signature(blob).ok());
    let arguments = if graphics {
        &state.graphics_arguments
    } else {
        &state.compute_arguments
    };
    let written = written_before(capture, frame, event);
    let mut bindings = Vec::new();
    let mut needed = BTreeSet::new();
    let mut resolved = Vec::new();
    let mut stage_access = BTreeMap::new();
    for (stage, _name, visibility, bytecode) in stage_for_pipeline(pipeline) {
        if stage_filter.is_some_and(|requested| requested != stage) {
            continue;
        }
        stage_access.insert(
            stage.name().to_owned(),
            super::super::shader_access::direct3d(bytecode).filter(|access| access.complete),
        );
        let reflection = match shader_reflection(bytecode, stage, &search) {
            Ok(Some(reflection)) => reflection,
            Ok(None) => {
                bindings.push(ConstantBinding {
                    stage: stage.name().to_owned(),
                    kind: ConstantKind::ConstantBuffer,
                    set: None,
                    binding: None,
                    bank: None,
                    node: None,
                    name: String::new(),
                    resource: None,
                    offset: 0,
                    size: 0,
                    layout: None,
                    bytes: None,
                    issue: Some("shader carries no reflection".to_owned()),
                    access: None,
                });
                continue;
            }
            Err(error) => {
                bindings.push(ConstantBinding {
                    stage: stage.name().to_owned(),
                    kind: ConstantKind::ConstantBuffer,
                    set: None,
                    binding: None,
                    bank: None,
                    node: None,
                    name: String::new(),
                    resource: None,
                    offset: 0,
                    size: 0,
                    layout: None,
                    bytes: None,
                    issue: Some(error),
                    access: None,
                });
                continue;
            }
        };
        for cbuffer in &reflection.constant_buffers {
            let layout = cbuffer.layout.clone();
            let Some(signature) = &signature else {
                bindings.push(ConstantBinding {
                    stage: stage.name().to_owned(),
                    kind: ConstantKind::ConstantBuffer,
                    set: Some(cbuffer.space),
                    binding: Some(cbuffer.register),
                    bank: None,
                    node: None,
                    name: cbuffer.name.clone(),
                    resource: None,
                    offset: 0,
                    size: u64::from(layout.size()),
                    layout: Some(layout),
                    bytes: None,
                    issue: Some("no parsable root signature is bound".to_owned()),
                    access: None,
                });
                continue;
            };
            let mut handled = false;
            for (index, parameter) in signature.parameters.iter().enumerate() {
                if !parameter.visible_to(visibility) {
                    continue;
                }
                match &parameter.body {
                    RootParameterBody::DescriptorTable { ranges } => {
                        let table =
                            arguments
                                .get(&(index as u32))
                                .and_then(|argument| match argument {
                                    RootArgument::Table { base } => Some(*base),
                                    _ => None,
                                });
                        if emit_descriptor_table_cbuffer(
                            capture,
                            &state.descriptors,
                            ranges,
                            table,
                            cbuffer,
                            &layout,
                            stage,
                            None,
                            &mut bindings,
                            &mut needed,
                            &mut resolved,
                        ) {
                            handled = true;
                            break;
                        }
                    }
                    RootParameterBody::Constants {
                        register,
                        space,
                        count,
                    } if cbuffer.count <= 1
                        && *space == cbuffer.space
                        && *register == cbuffer.register =>
                    {
                        handled = true;
                        let bytes = match arguments.get(&(index as u32)) {
                            Some(RootArgument::Constants { values }) => {
                                let mut words = values.clone();
                                words.resize(*count as usize, 0);
                                let mut bytes = Vec::with_capacity(words.len() * 4);
                                for word in words {
                                    bytes.extend_from_slice(&word.to_le_bytes());
                                }
                                Some(bytes)
                            }
                            _ => None,
                        };
                        let issue = bytes
                            .is_none()
                            .then(|| "root constants are not bound for this parameter".to_owned());
                        bindings.push(ConstantBinding {
                            stage: stage.name().to_owned(),
                            kind: ConstantKind::RootConstants,
                            set: Some(*space),
                            binding: Some(*register),
                            bank: None,
                            node: None,
                            name: cbuffer.name.clone(),
                            resource: None,
                            offset: 0,
                            size: u64::from(*count) * 4,
                            layout: Some(layout.clone()),
                            bytes,
                            issue,
                            access: None,
                        });
                        break;
                    }
                    RootParameterBody::Descriptor {
                        kind: RootDescriptorKind::Cbv,
                        register,
                        space,
                    } if cbuffer.count <= 1
                        && *space == cbuffer.space
                        && *register == cbuffer.register =>
                    {
                        handled = true;
                        let argument = match arguments.get(&(index as u32)) {
                            Some(RootArgument::Buffer {
                                kind: md::RootBufferViewKind::ConstantBuffer,
                                resource,
                                offset,
                            }) => Some((*resource, *offset)),
                            _ => None,
                        };
                        let Some((resource, offset)) = argument else {
                            bindings.push(ConstantBinding {
                                stage: stage.name().to_owned(),
                                kind: ConstantKind::ConstantBuffer,
                                set: Some(*space),
                                binding: Some(*register),
                                bank: None,
                                node: None,
                                name: cbuffer.name.clone(),
                                resource: None,
                                offset: 0,
                                size: u64::from(layout.size()),
                                layout: Some(layout.clone()),
                                bytes: None,
                                issue: Some(
                                    "root constant buffer view is not bound for this parameter"
                                        .to_owned(),
                                ),
                                access: None,
                            });
                            break;
                        };
                        let limit = buffer_size(capture, resource).unwrap_or(0);
                        let window = constant_window(&layout, offset, limit, None);
                        needed.insert(resource);
                        resolved.push(BoundBuffer {
                            binding_index: bindings.len(),
                            resource,
                            offset,
                            effective: window.effective,
                        });
                        bindings.push(ConstantBinding {
                            stage: stage.name().to_owned(),
                            kind: ConstantKind::ConstantBuffer,
                            set: Some(*space),
                            binding: Some(*register),
                            bank: None,
                            node: None,
                            name: cbuffer.name.clone(),
                            resource: Some(resource),
                            offset,
                            size: window.requested,
                            layout: Some(layout.clone()),
                            bytes: None,
                            issue: window.short.then(|| {
                                format!(
                                    "buffer {} holds {limit} bytes, shorter than the constant buffer",
                                    resource.raw()
                                )
                            }),
                        access: None,
                        });
                        break;
                    }
                    _ => {}
                }
            }
            if !handled {
                bindings.push(ConstantBinding {
                    stage: stage.name().to_owned(),
                    kind: ConstantKind::ConstantBuffer,
                    set: Some(cbuffer.space),
                    binding: Some(cbuffer.register),
                    bank: None,
                    node: None,
                    name: cbuffer.name.clone(),
                    resource: None,
                    offset: 0,
                    size: u64::from(layout.size()),
                    layout: Some(layout),
                    bytes: None,
                    issue: Some(format!(
                        "no root parameter binds constant buffer register {} space {}",
                        cbuffer.register, cbuffer.space
                    )),
                    access: None,
                });
            }
        }
        emit_heap_cbuffer_bindings(
            capture,
            &state,
            stage,
            bytecode,
            stage_access.get(stage.name()).and_then(Option::as_ref),
            &mut bindings,
            &mut needed,
            &mut resolved,
        );
    }
    crate::adapter::shader_access::annotate_constants(
        &mut bindings,
        &stage_access,
        godray_shader::access::BindingClass::ConstantBuffer,
    );
    let mut elements = Vec::new();
    if let Some(dynamic) = dynamic {
        for binding in &mut bindings {
            if !matches!(
                binding.kind,
                ConstantKind::ConstantBuffer | ConstantKind::RootConstants
            ) {
                continue;
            }
            let (Some(set), Some(slot)) = (binding.set, binding.binding) else {
                continue;
            };
            let Some(shader_stage) = super::access::stage_by_name(&binding.stage) else {
                continue;
            };
            let Some(stage_access) = super::access::validated_stage(dynamic, shader_stage) else {
                continue;
            };
            let role = stage_access.bindings.iter().find(|entry| {
                entry.binding.class == godray_shader::access::BindingClass::ConstantBuffer
                    && entry.binding.space == set
                    && entry.binding.binding.checked_add(entry.element) == Some(slot)
            });
            binding.access = Some(
                role.map(|entry| crate::BindingAccess::from_shader(entry.access))
                    .unwrap_or(crate::BindingAccess::Unused),
            );
        }
        for stage_access in &dynamic.stages {
            if !stage_access.complete() {
                continue;
            }
            for entry in &stage_access.bindings {
                if entry.binding.class != godray_shader::access::BindingClass::ConstantBuffer {
                    continue;
                }
                elements.push(crate::constants::ConstantElementAccess {
                    stage: stage_access.stage.name().to_owned(),
                    set: entry.binding.space,
                    binding: entry.binding.binding,
                    element: entry.element,
                    access: crate::BindingAccess::from_shader(entry.access),
                });
            }
        }
    }
    resolve_bound_buffers(
        capture,
        frame,
        event,
        &written,
        &needed,
        &resolved,
        &mut bindings,
    )?;
    Ok(Constants {
        frame,
        event,
        bindings,
        elements,
    })
}

fn load_resource_contents(
    capture: &Capture,
    frame: u32,
    event: u32,
    written: &BTreeSet<ObjectId>,
    needed: &BTreeSet<ObjectId>,
) -> Result<BTreeMap<ObjectId, Vec<u8>>, Error> {
    let mut contents: BTreeMap<ObjectId, Vec<u8>> = BTreeMap::new();
    let replay: Vec<ObjectId> = needed
        .iter()
        .copied()
        .filter(|resource| written.contains(resource))
        .collect();
    for resource in needed
        .iter()
        .copied()
        .filter(|resource| !written.contains(resource))
    {
        if let Some(data) = capture.content(frame, resource, ContentStage::Start) {
            contents.insert(resource, data.to_vec());
        }
    }
    if !replay.is_empty() {
        let outcome = godray_direct3d::windows::replay(
            capture,
            frame,
            &godray_direct3d::windows::ReplayOptions {
                compare: false,
                validate: false,
                boundary: Some(event.saturating_sub(1)),
                readback: replay,
                variant: None,
                state: Default::default(),
                image_compare: None,
            },
        )?;
        contents.extend(outcome.readback);
    }
    Ok(contents)
}

fn resolve_bound_buffers(
    capture: &Capture,
    frame: u32,
    event: u32,
    written: &BTreeSet<ObjectId>,
    needed: &BTreeSet<ObjectId>,
    resolved: &[BoundBuffer],
    bindings: &mut [ConstantBinding],
) -> Result<(), Error> {
    let contents = load_resource_contents(capture, frame, event, written, needed)?;
    for bound in resolved {
        let Some(data) = contents.get(&bound.resource) else {
            if bindings[bound.binding_index].issue.is_none() {
                bindings[bound.binding_index].issue =
                    Some("buffer content is unavailable in the capture".to_owned());
            }
            continue;
        };
        let start = usize::try_from(bound.offset).unwrap_or(usize::MAX);
        let end = start.saturating_add(usize::try_from(bound.effective).unwrap_or(usize::MAX));
        if let Some(bytes) = data.get(start..end) {
            bindings[bound.binding_index].bytes = Some(bytes.to_vec());
        } else if bindings[bound.binding_index].issue.is_none() {
            bindings[bound.binding_index].issue =
                Some("buffer content is truncated in the capture".to_owned());
        }
    }
    Ok(())
}

pub(super) struct RayRecord {
    pub(super) export: String,
    pub(super) arguments: Vec<u8>,
}

pub(super) fn table_content(capture: &Capture, frame: u32, resource: ObjectId) -> Option<&[u8]> {
    capture
        .content(frame, resource, ContentStage::End)
        .or_else(|| capture.content(frame, resource, ContentStage::Start))
}

pub(super) fn decode_ray_record(
    capture: &Capture,
    frame: u32,
    range: Option<&md::BufferRange>,
    identifiers: &BTreeMap<Vec<u8>, String>,
) -> Option<RayRecord> {
    let range = range?;
    let content = table_content(capture, frame, range.address.resource)?;
    let start = usize::try_from(range.address.offset).ok()?;
    let size = usize::try_from(range.size).ok()?;
    let record = content.get(start..start.checked_add(size)?)?;
    let identifier: Vec<u8> = record.get(..32)?.to_vec();
    let export = identifiers.get(&identifier)?.clone();
    Some(RayRecord {
        export,
        arguments: record.get(32..).unwrap_or(&[]).to_vec(),
    })
}

pub(super) fn decode_ray_table(
    capture: &Capture,
    frame: u32,
    table: Option<&md::BufferRangeStride>,
    identifiers: &BTreeMap<Vec<u8>, String>,
) -> Vec<RayRecord> {
    let mut records = Vec::new();
    let Some(table) = table else {
        return records;
    };
    let Some(content) = table_content(capture, frame, table.address.resource) else {
        return records;
    };
    let base = usize::try_from(table.address.offset).unwrap_or(usize::MAX);
    let stride = usize::try_from(table.stride).unwrap_or(0);
    let size = usize::try_from(table.size).unwrap_or(usize::MAX);
    if stride < 32 || size < stride {
        return records;
    };
    for index in 0..size / stride {
        let Some(start) = base.checked_add(index * stride) else {
            break;
        };
        let Some(record) = content.get(start..start + stride) else {
            break;
        };
        let identifier: Vec<u8> = match record.get(..32) {
            Some(bytes) => bytes.to_vec(),
            None => break,
        };
        if let Some(export) = identifiers.get(&identifier) {
            records.push(RayRecord {
                export: export.clone(),
                arguments: record.get(32..).unwrap_or(&[]).to_vec(),
            });
        }
    }
    records
}

fn emit_state_bindings(
    capture: &Capture,
    descriptors: &BTreeMap<md::DescriptorRef, md::Descriptor>,
    bindings: &mut Vec<ConstantBinding>,
    stage: ShaderStage,
    node: Option<&str>,
    reflection: &Reflection,
    scopes: &[BindingScope<'_>],
    needed: &mut BTreeSet<ObjectId>,
    resolved: &mut Vec<BoundBuffer>,
) {
    let node_field = node.map(str::to_owned);
    for cbuffer in &reflection.constant_buffers {
        let layout = cbuffer.layout.clone();
        let mut handled = false;
        for scope in scopes {
            let signature = scope.signature;
            let root_argument = scope.argument;
            for (index, parameter) in signature.parameters.iter().enumerate() {
                if parameter.visibility != 0 {
                    continue;
                }
                match &parameter.body {
                    RootParameterBody::Constants {
                        register,
                        space,
                        count,
                    } if cbuffer.count <= 1
                        && *space == cbuffer.space
                        && *register == cbuffer.register =>
                    {
                        handled = true;
                        let bytes = root_argument(index).and_then(|slot| match slot {
                            RootArgumentValue::Constants(values) => {
                                let mut words = values;
                                words.resize(*count as usize, 0);
                                let mut bytes = Vec::with_capacity(words.len() * 4);
                                for word in words {
                                    bytes.extend_from_slice(&word.to_le_bytes());
                                }
                                Some(bytes)
                            }
                            _ => None,
                        });
                        let issue = bytes
                            .is_none()
                            .then(|| "root constants are not bound for this parameter".to_owned());
                        bindings.push(ConstantBinding {
                            stage: stage.name().to_owned(),
                            kind: ConstantKind::RootConstants,
                            set: Some(*space),
                            binding: Some(*register),
                            bank: None,
                            node: node_field.clone(),
                            name: cbuffer.name.clone(),
                            resource: None,
                            offset: 0,
                            size: u64::from(*count) * 4,
                            layout: Some(layout.clone()),
                            bytes,
                            issue,
                            access: None,
                        });
                        break;
                    }
                    RootParameterBody::Descriptor {
                        kind: RootDescriptorKind::Cbv,
                        register,
                        space,
                    } if cbuffer.count <= 1
                        && *space == cbuffer.space
                        && *register == cbuffer.register =>
                    {
                        handled = true;
                        let argument = root_argument(index).and_then(|slot| match slot {
                            RootArgumentValue::Buffer {
                                kind: md::RootBufferViewKind::ConstantBuffer,
                                resource,
                                offset,
                            } => Some((resource, offset)),
                            _ => None,
                        });
                        let Some((resource, offset)) = argument else {
                            bindings.push(ConstantBinding {
                                stage: stage.name().to_owned(),
                                kind: ConstantKind::ConstantBuffer,
                                set: Some(*space),
                                binding: Some(*register),
                                bank: None,
                                node: node_field.clone(),
                                name: cbuffer.name.clone(),
                                resource: None,
                                offset: 0,
                                size: u64::from(layout.size()),
                                layout: Some(layout.clone()),
                                bytes: None,
                                issue: Some(
                                    "root constant buffer view is not bound for this parameter"
                                        .to_owned(),
                                ),
                                access: None,
                            });
                            break;
                        };
                        let limit = buffer_size(capture, resource).unwrap_or(0);
                        let window = constant_window(&layout, offset, limit, None);
                        needed.insert(resource);
                        resolved.push(BoundBuffer {
                            binding_index: bindings.len(),
                            resource,
                            offset,
                            effective: window.effective,
                        });
                        bindings.push(ConstantBinding {
                            stage: stage.name().to_owned(),
                            kind: ConstantKind::ConstantBuffer,
                            set: Some(*space),
                            binding: Some(*register),
                            bank: None,
                            node: node_field.clone(),
                            name: cbuffer.name.clone(),
                            resource: Some(resource),
                            offset,
                            size: window.requested,
                            layout: Some(layout.clone()),
                            bytes: None,
                            issue: window.short.then(|| {
                                format!(
                                    "buffer {} holds {limit} bytes, shorter than the constant buffer",
                                    resource.raw()
                                )
                            }),
                        access: None,
                        });
                        break;
                    }
                    RootParameterBody::DescriptorTable { ranges } => {
                        let slot = root_argument(index);
                        let argument = slot.as_ref().and_then(|slot| match slot {
                            RootArgumentValue::Table(base) => Some(*base),
                            _ => None,
                        });
                        if emit_descriptor_table_cbuffer(
                            capture,
                            descriptors,
                            ranges,
                            argument,
                            cbuffer,
                            &layout,
                            stage,
                            node,
                            bindings,
                            needed,
                            resolved,
                        ) {
                            handled = true;
                            break;
                        }
                    }
                    _ => {}
                }
            }
            if handled {
                break;
            }
        }
        if !handled {
            bindings.push(ConstantBinding {
                stage: stage.name().to_owned(),
                kind: ConstantKind::ConstantBuffer,
                set: Some(cbuffer.space),
                binding: Some(cbuffer.register),
                bank: None,
                node: node_field.clone(),
                name: cbuffer.name.clone(),
                resource: None,
                offset: 0,
                size: u64::from(layout.size()),
                layout: Some(layout),
                bytes: None,
                issue: Some(format!(
                    "no root parameter binds constant buffer register {} space {}",
                    cbuffer.register, cbuffer.space
                )),
                access: None,
            });
        }
    }
}

fn work_graph_constants_report(
    capture: &Capture,
    frame: u32,
    event: u32,
    state: &D3d12State,
    program_identifier: md::ProgramIdentifier,
    node_local_root_arguments_table: Option<md::BufferRangeStride>,
    stage_filter: Option<ShaderStage>,
    search: &DebugSearch,
) -> Result<Constants, Error> {
    let written = written_before(capture, frame, event);
    let program = work_graph_program(
        capture,
        state.state_object,
        &program_identifier,
        node_local_root_arguments_table,
        search,
        &|resources| load_resource_contents(capture, frame, event, &written, resources),
    )?;
    let arguments = if program.uses_graphics_state {
        &state.graphics_arguments
    } else {
        &state.compute_arguments
    };
    let global_argument = root_argument_slot(arguments);
    let mut bindings = Vec::new();
    let mut needed = BTreeSet::new();
    let mut resolved = Vec::new();
    for instance in &program.instances {
        if instance.export.reflection.constant_buffers.is_empty() {
            continue;
        }
        let stage_matches = stage_filter.is_none_or(|requested| {
            requested == instance.export.stage
                || (requested == ShaderStage::Compute && instance.export.stage == ShaderStage::Node)
        });
        if !stage_matches {
            continue;
        }
        let mut scopes = Vec::with_capacity(2);
        if let Some(desc) = &program.global_desc {
            scopes.push(BindingScope {
                signature: desc,
                argument: &global_argument,
                label: "root",
            });
        }
        let local_offsets = instance.local_signature.as_ref().map(local_record_offsets);
        let record = instance.local_record.as_deref().unwrap_or(&[]);
        let local_closure = |index: usize| {
            let desc = instance.local_signature.as_ref()?;
            let offsets = local_offsets.as_ref()?;
            local_record_argument(capture, desc, offsets, record, index)
        };
        if let Some(desc) = &instance.local_signature {
            scopes.push(BindingScope {
                signature: desc,
                argument: &local_closure,
                label: "local-root",
            });
        }
        emit_state_bindings(
            capture,
            &state.descriptors,
            &mut bindings,
            instance.export.stage,
            Some(&instance.label),
            &instance.export.reflection,
            &scopes,
            &mut needed,
            &mut resolved,
        );
    }
    resolve_bound_buffers(
        capture,
        frame,
        event,
        &written,
        &needed,
        &resolved,
        &mut bindings,
    )?;
    Ok(Constants {
        frame,
        event,
        bindings,
        elements: Vec::new(),
    })
}

fn state_object_constants_report(
    capture: &Capture,
    frame: u32,
    event: u32,
    command: &md::Command,
    state_object: ObjectId,
    state: &D3d12State,
    stage_filter: Option<ShaderStage>,
    search: &DebugSearch,
) -> Result<Constants, Error> {
    let object = capture
        .state_objects
        .get(&state_object)
        .ok_or(Error::Direct3D(
            godray_direct3d::file::Error::MissingStateObject {
                state_object: state_object.raw(),
            },
        ))?;
    let graph = state_graph(capture, state_object, search)?;
    let exports: Vec<_> = graph.exports.values().cloned().collect();
    let is_raytracing =
        object.desc.object_type == 3 || matches!(command, md::Command::DispatchRays { .. });
    if !is_raytracing {
        let Some(md::SetProgram::GenericPipeline { program_identifier }) = &state.program else {
            return Err(Error::UnsupportedQuery(format!(
                "Direct3D 12 state object {} constants need a generic or raytracing program",
                state_object.raw()
            )));
        };
        let name = program_name(capture, state_object, program_identifier)?;
        let (declared, _) = generic_program(capture, state_object, &name)?;
        let selected: Vec<_> = if declared.is_empty() {
            graph.exports.values().cloned().collect()
        } else {
            declared
                .iter()
                .filter_map(|name| graph.exports.get(name).cloned())
                .collect()
        };
        let graphics = selected.iter().any(|export| {
            matches!(
                export.stage,
                ShaderStage::Vertex
                    | ShaderStage::Fragment
                    | ShaderStage::Geometry
                    | ShaderStage::TessellationControl
                    | ShaderStage::TessellationEvaluation
                    | ShaderStage::Task
                    | ShaderStage::Mesh
            )
        });
        let arguments = if graphics {
            &state.graphics_arguments
        } else {
            &state.compute_arguments
        };
        let global_argument = root_argument_slot(arguments);
        let global_desc = match graph.global_blob.as_deref() {
            Some(blob) => Some(signature_desc(blob)?),
            None => state
                .root_signature_blob(capture, graphics)
                .map(signature_desc)
                .transpose()?,
        };
        let mut bindings = Vec::new();
        let mut needed = BTreeSet::new();
        let mut resolved = Vec::new();
        if let Some(desc) = &global_desc {
            let global_scope = [BindingScope {
                signature: desc,
                argument: &global_argument,
                label: "root",
            }];
            for export in &selected {
                if export.constant_buffers().is_empty() {
                    continue;
                }
                if stage_filter.is_some_and(|requested| requested != export.stage) {
                    continue;
                }
                let reflection = Reflection {
                    stage: export.stage,
                    constant_buffers: export.constant_buffers().to_vec(),
                    bindings: Vec::new(),
                    linalg_matrices: Vec::new(),
                    shader_model: None,
                    entries: Vec::new(),
                    features: Vec::new(),
                };
                emit_state_bindings(
                    capture,
                    &state.descriptors,
                    &mut bindings,
                    export.stage,
                    None,
                    &reflection,
                    &global_scope,
                    &mut needed,
                    &mut resolved,
                );
            }
        }
        let written = written_before(capture, frame, event);
        resolve_bound_buffers(
            capture,
            frame,
            event,
            &written,
            &needed,
            &resolved,
            &mut bindings,
        )?;
        return Ok(Constants {
            frame,
            event,
            bindings,
            elements: Vec::new(),
        });
    }
    let mut bindings = Vec::new();
    let mut identifiers: BTreeMap<Vec<u8>, String> = BTreeMap::new();
    for ((owner, kind, name), data) in &capture.state_object_identifiers {
        if *owner == state_object && *kind == md::IdentifierKind::Shader {
            identifiers.insert(data.clone(), name.clone());
        }
    }
    let (ray_record, hit_records, miss_records, callable_records) = match command {
        md::Command::DispatchRays { desc } => (
            decode_ray_record(capture, frame, desc.ray_generation.as_ref(), &identifiers),
            decode_ray_table(capture, frame, desc.hit_group.as_ref(), &identifiers),
            decode_ray_table(capture, frame, desc.miss.as_ref(), &identifiers),
            decode_ray_table(capture, frame, desc.callable.as_ref(), &identifiers),
        ),
        _ => (None, Vec::new(), Vec::new(), Vec::new()),
    };
    let global_desc = graph
        .global_blob
        .as_deref()
        .map(signature_desc)
        .transpose()?;
    let compute_arguments = state.compute_arguments.clone();
    let global_argument = |index: usize| match compute_arguments.get(&(index as u32)) {
        Some(RootArgument::Constants { values }) => {
            Some(RootArgumentValue::Constants(values.clone()))
        }
        Some(RootArgument::Table { base }) => Some(RootArgumentValue::Table(*base)),
        Some(RootArgument::Buffer {
            kind,
            resource,
            offset,
        }) => Some(RootArgumentValue::Buffer {
            kind: *kind,
            resource: *resource,
            offset: *offset,
        }),
        None => None,
    };
    let mut needed = BTreeSet::new();
    let mut resolved = Vec::new();
    if let Some(desc) = &global_desc {
        let global_scope = [BindingScope {
            signature: desc,
            argument: &global_argument,
            label: "root",
        }];
        for export in &exports {
            if export.constant_buffers().is_empty() {
                continue;
            }
            if stage_filter.is_some_and(|requested| requested != export.stage) {
                continue;
            }
            let reflection = Reflection {
                stage: export.stage,
                constant_buffers: export.constant_buffers().to_vec(),
                bindings: Vec::new(),
                linalg_matrices: Vec::new(),
                shader_model: None,
                entries: Vec::new(),
                features: Vec::new(),
            };
            emit_state_bindings(
                capture,
                &state.descriptors,
                &mut bindings,
                export.stage,
                None,
                &reflection,
                &global_scope,
                &mut needed,
                &mut resolved,
            );
        }
    }
    let mut local_records: Vec<&RayRecord> = Vec::new();
    if let Some(record) = &ray_record {
        local_records.push(record);
    }
    local_records.extend(hit_records.iter());
    local_records.extend(miss_records.iter());
    local_records.extend(callable_records.iter());
    let mut emitted_shader: BTreeSet<String> = BTreeSet::new();
    let mut record_shaders: Vec<(&RayRecord, String)> = Vec::new();
    for record in local_records {
        for shader in graph.record_shaders(&record.export) {
            if emitted_shader.insert(shader.clone()) {
                record_shaders.push((record, shader));
            }
        }
    }
    for (record, shader) in record_shaders {
        let local_blob = graph
            .export_signature
            .get(&shader)
            .or_else(|| graph.export_signature.get(&record.export))
            .or_else(|| graph.export_default_signature.first().map(|(_, blob)| blob));
        if let Some(blob) = local_blob {
            let desc = signature_desc(blob)?;
            let arguments = record.arguments.clone();
            let mut cursors: BTreeMap<usize, usize> = BTreeMap::new();
            let mut cursor = 0usize;
            for (index, parameter) in desc.parameters.iter().enumerate() {
                cursors.insert(index, cursor);
                cursor += match &parameter.body {
                    RootParameterBody::Constants { count, .. } => (*count as usize) * 4,
                    _ => 8,
                };
            }
            let desc_copy = desc.clone();
            let parameter_bodies: Vec<RootParameterBody> = desc_copy
                .parameters
                .iter()
                .map(|parameter| parameter.body.clone())
                .collect();
            let resolve_gpu_reference = |bytes: &[u8]| {
                let handle = bytes.get(..8)?;
                let address = u64::from_le_bytes((*handle).try_into().expect("eight bytes"));
                gpu_handle_reference(capture, address)
            };
            let record_argument = move |index: usize| {
                let cursor = cursors.get(&index).copied().unwrap_or(0);
                match parameter_bodies.get(index) {
                    Some(RootParameterBody::Constants { count, .. }) => {
                        let count = *count as usize;
                        let end = cursor.checked_add(count.checked_mul(4)?)?;
                        let bytes = arguments.get(cursor..end)?;
                        let mut out = Vec::with_capacity(count);
                        for chunk in bytes.as_chunks::<4>().0 {
                            out.push(u32::from_le_bytes(*chunk));
                        }
                        Some(RootArgumentValue::Constants(out))
                    }
                    Some(RootParameterBody::DescriptorTable { .. }) => {
                        let bytes = arguments.get(cursor..cursor.checked_add(8)?)?;
                        resolve_gpu_reference(bytes).map(RootArgumentValue::Table)
                    }
                    Some(RootParameterBody::Descriptor {
                        kind: RootDescriptorKind::Cbv,
                        ..
                    }) => {
                        let bytes = arguments.get(cursor..cursor.checked_add(8)?)?;
                        let handle: [u8; 8] = bytes.try_into().ok()?;
                        let address = u64::from_le_bytes(handle);
                        gpu_address_buffer(capture, address).map(|(resource, offset)| {
                            RootArgumentValue::Buffer {
                                kind: md::RootBufferViewKind::ConstantBuffer,
                                resource,
                                offset,
                            }
                        })
                    }
                    _ => None,
                }
            };
            let export_reflection = exports.iter().find(|entry| entry.name == shader);
            let export_stage = export_reflection
                .map(|entry| entry.stage)
                .unwrap_or(ShaderStage::RayGeneration);
            if stage_filter.is_none_or(|requested| requested == export_stage) {
                let reflection = Reflection {
                    stage: export_stage,
                    constant_buffers: export_reflection
                        .map(|entry| entry.constant_buffers().to_vec())
                        .unwrap_or_default(),
                    bindings: Vec::new(),
                    linalg_matrices: Vec::new(),
                    shader_model: None,
                    entries: Vec::new(),
                    features: Vec::new(),
                };
                let local_scope = [BindingScope {
                    signature: &desc,
                    argument: &record_argument,
                    label: "local-root",
                }];
                emit_state_bindings(
                    capture,
                    &state.descriptors,
                    &mut bindings,
                    export_stage,
                    None,
                    &reflection,
                    &local_scope,
                    &mut needed,
                    &mut resolved,
                );
            }
        }
    }
    let written = written_before(capture, frame, event);
    resolve_bound_buffers(
        capture,
        frame,
        event,
        &written,
        &needed,
        &resolved,
        &mut bindings,
    )?;
    Ok(Constants {
        frame,
        event,
        bindings,
        elements: Vec::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_pipeline_shader_subobjects_have_no_stage() {
        assert!(stage_for_subobject(&md::PipelineSubobject::HullShader(Vec::new())).is_none());
        let subobject = md::PipelineSubobject::PixelShader(vec![1, 2, 3]);
        let stage = stage_for_subobject(&subobject).expect("pixel shader subobject has a stage");
        assert_eq!(stage.0, ShaderStage::Fragment);
        assert_eq!(stage.1, "ps");
        assert_eq!(stage.2, 5);
        assert_eq!(stage.3, &[1, 2, 3]);
    }
}
