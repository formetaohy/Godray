use std::collections::{BTreeMap, BTreeSet};

use lampas_core::ObjectId;
use lampas_direct3d::file::Capture;
use lampas_direct3d::windows::root_signature::{
    DescriptorRangeDesc, RootDescriptorKind, RootParameterBody, parse_root_signature,
};
use lampas_model::ContentStage;
use lampas_model::direct3d as md;
use lampas_shader::dxbc::reflect::{ConstantBuffer, Reflection};
use lampas_shader::reflect::ShaderStage;

use crate::adapter::Error;
use crate::constants::{ConstantBinding, ConstantKind, Constants};

#[derive(Clone)]
enum RootArgument {
    Table {
        base: md::DescriptorRef,
    },
    Constants {
        values: Vec<u32>,
    },
    Buffer {
        kind: md::RootBufferViewKind,
        resource: ObjectId,
        offset: u64,
    },
}

#[derive(Clone, Default)]
struct ConstantState {
    pipeline: Option<ObjectId>,
    state_object: Option<ObjectId>,
    graphics_root: Option<ObjectId>,
    compute_root: Option<ObjectId>,
    graphics_arguments: BTreeMap<u32, RootArgument>,
    compute_arguments: BTreeMap<u32, RootArgument>,
}

impl ConstantState {
    fn apply(&mut self, command: &md::Command) {
        match command {
            md::Command::SetPipelineState { pipeline } => {
                self.pipeline = *pipeline;
                self.state_object = None;
            }
            md::Command::ClearState { pipeline } => {
                self.pipeline = *pipeline;
                self.state_object = None;
                self.graphics_root = None;
                self.compute_root = None;
                self.graphics_arguments.clear();
                self.compute_arguments.clear();
            }
            md::Command::SetStateObject { state_object } => {
                self.state_object = *state_object;
                self.pipeline = None;
            }
            md::Command::SetGraphicsRootSignature { root_signature } => {
                self.graphics_root = *root_signature;
                self.graphics_arguments.clear();
            }
            md::Command::SetComputeRootSignature { root_signature } => {
                self.compute_root = *root_signature;
                self.compute_arguments.clear();
            }
            md::Command::SetGraphicsRootDescriptorTable {
                root_parameter,
                base,
            } => {
                self.graphics_arguments
                    .insert(*root_parameter, RootArgument::Table { base: *base });
            }
            md::Command::SetComputeRootDescriptorTable {
                root_parameter,
                base,
            } => {
                self.compute_arguments
                    .insert(*root_parameter, RootArgument::Table { base: *base });
            }
            md::Command::SetGraphicsRoot32BitConstant {
                root_parameter,
                value,
                offset,
            } => set_constant(
                &mut self.graphics_arguments,
                *root_parameter,
                &[*value],
                *offset,
            ),
            md::Command::SetComputeRoot32BitConstant {
                root_parameter,
                value,
                offset,
            } => set_constant(
                &mut self.compute_arguments,
                *root_parameter,
                &[*value],
                *offset,
            ),
            md::Command::SetGraphicsRoot32BitConstants {
                root_parameter,
                values,
                offset,
            } => set_constant(
                &mut self.graphics_arguments,
                *root_parameter,
                values,
                *offset,
            ),
            md::Command::SetComputeRoot32BitConstants {
                root_parameter,
                values,
                offset,
            } => set_constant(
                &mut self.compute_arguments,
                *root_parameter,
                values,
                *offset,
            ),
            md::Command::SetGraphicsRootBufferView {
                root_parameter,
                kind,
                resource,
                offset,
            } => {
                self.graphics_arguments.insert(
                    *root_parameter,
                    RootArgument::Buffer {
                        kind: *kind,
                        resource: *resource,
                        offset: *offset,
                    },
                );
            }
            md::Command::SetComputeRootBufferView {
                root_parameter,
                kind,
                resource,
                offset,
            } => {
                self.compute_arguments.insert(
                    *root_parameter,
                    RootArgument::Buffer {
                        kind: *kind,
                        resource: *resource,
                        offset: *offset,
                    },
                );
            }
            _ => {}
        }
    }
}

fn set_constant(
    arguments: &mut BTreeMap<u32, RootArgument>,
    root_parameter: u32,
    values: &[u32],
    offset: u32,
) {
    let argument = arguments
        .entry(root_parameter)
        .or_insert_with(|| RootArgument::Constants { values: Vec::new() });
    let RootArgument::Constants { values: existing } = argument else {
        *argument = RootArgument::Constants { values: Vec::new() };
        let RootArgument::Constants { values: existing } = argument else {
            unreachable!("root constants were just installed");
        };
        let end = (offset as usize).saturating_add(values.len());
        existing.resize(end, 0);
        existing[offset as usize..end].copy_from_slice(values);
        return;
    };
    let end = (offset as usize).saturating_add(values.len());
    existing.resize(end.max(existing.len()), 0);
    existing[offset as usize..end].copy_from_slice(values);
}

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

fn stage_for_pipeline(pipeline: &md::PipelineDesc) -> Vec<(ShaderStage, &'static str, u32, &[u8])> {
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
                match subobject {
                    md::PipelineSubobject::VertexShader(code) => {
                        stages.push((ShaderStage::Vertex, "vs", 1, code.as_slice()));
                    }
                    md::PipelineSubobject::HullShader(code) => {
                        stages.push((ShaderStage::TessellationControl, "hs", 2, code.as_slice()))
                    }
                    md::PipelineSubobject::DomainShader(code) => stages.push((
                        ShaderStage::TessellationEvaluation,
                        "ds",
                        3,
                        code.as_slice(),
                    )),
                    md::PipelineSubobject::GeometryShader(code) => {
                        stages.push((ShaderStage::Geometry, "gs", 4, code.as_slice()));
                    }
                    md::PipelineSubobject::PixelShader(code) => {
                        stages.push((ShaderStage::Fragment, "ps", 5, code.as_slice()));
                    }
                    md::PipelineSubobject::ComputeShader(code) => {
                        stages.push((ShaderStage::Compute, "cs", 0, code.as_slice()));
                    }
                    md::PipelineSubobject::AmplificationShader(code) => {
                        stages.push((ShaderStage::Task, "as", 6, code.as_slice()));
                    }
                    md::PipelineSubobject::MeshShader(code) => {
                        stages.push((ShaderStage::Mesh, "ms", 7, code.as_slice()));
                    }
                    _ => {}
                }
            }
        }
    }
    stages
}

fn shader_reflection(bytecode: &[u8], stage: ShaderStage) -> Result<Option<Reflection>, String> {
    match lampas_shader::dxbc::reflect::reflection(bytecode) {
        Ok(Some(mut reflection)) => {
            reflection.stage = stage;
            return Ok(Some(reflection));
        }
        Ok(None) => {}
        Err(error) => return Err(error.to_string()),
    }
    match lampas_shader::dxil::reflect::reflection(bytecode) {
        Ok(Some(mut reflection)) => {
            reflection.stage = stage;
            return Ok(Some(reflection));
        }
        Ok(None) => {}
        Err(error) => return Err(error.to_string()),
    }
    lampas_direct3d::windows::reflect_d3d12_shader(bytecode, stage)
}

fn buffer_size(capture: &Capture, resource: ObjectId) -> Option<u64> {
    match &capture.resources.get(&resource)?.resource.kind {
        md::ResourceKind::Buffer { size } => Some(*size),
        md::ResourceKind::Texture(_) => None,
    }
}

fn written_before(capture: &Capture, frame: u32, event: u32) -> BTreeSet<ObjectId> {
    let query = super::query_frame(capture, frame);
    let mut written = BTreeSet::new();
    for candidate in &query.events {
        if candidate.id >= event {
            continue;
        }
        for access in &candidate.accesses {
            if access.access.is_write() {
                written.insert(access.resource);
            }
        }
    }
    written
}

struct BoundBuffer {
    binding_index: usize,
    resource: ObjectId,
    offset: u64,
    effective: u64,
}

fn lookup_descriptor(
    capture: &Capture,
    frame: u32,
    base: md::DescriptorRef,
    offset: u32,
) -> Option<(ObjectId, u64)> {
    let index = base.index.checked_add(offset)?;
    let reference = md::DescriptorRef {
        heap: base.heap,
        index,
    };
    match capture.descriptors.get(&(frame, reference))? {
        md::Descriptor::ConstantBufferView { buffer, offset, .. } => Some(((*buffer)?, *offset)),
        _ => None,
    }
}

fn descriptor_table_binding(
    capture: &Capture,
    frame: u32,
    ranges: &[DescriptorRangeDesc],
    argument: Option<&RootArgument>,
    cbuffer: &ConstantBuffer,
) -> Option<Result<(ObjectId, u64, u64), String>> {
    for range in ranges {
        if range.range_type != 2
            || range.space != cbuffer.space
            || cbuffer.register < range.base_register
            || cbuffer.register >= range.base_register.saturating_add(range.count)
        {
            continue;
        }
        let Some(RootArgument::Table { base }) = argument else {
            return Some(Err(
                "descriptor table is not bound to this root parameter".to_owned()
            ));
        };
        let offset = match range
            .offset
            .checked_add(cbuffer.register - range.base_register)
        {
            Some(offset) => offset,
            None => {
                return Some(Err(
                    "Direct3D 12 descriptor table offset overflow".to_owned()
                ));
            }
        };
        return Some(match lookup_descriptor(capture, frame, *base, offset) {
            Some((resource, descriptor_offset)) => Ok((
                resource,
                descriptor_offset,
                u64::from(cbuffer.layout.size()),
            )),
            None => Err(format!(
                "descriptor {}:{} is not a constant buffer view",
                base.heap.raw(),
                base.index.saturating_add(offset)
            )),
        });
    }
    None
}

pub fn constants_text(
    capture: &Capture,
    frame: u32,
    event: u32,
    stage_filter: Option<ShaderStage>,
) -> Result<String, Error> {
    let entry = capture.frames.get(&frame).ok_or(Error::Direct3D(
        lampas_direct3d::file::Error::MissingFrame { frame },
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
    let mut state = ConstantState::default();
    for command in commands.iter().take(event as usize - 1) {
        state.apply(command);
    }
    if state.state_object.is_some() {
        return Err(Error::UnsupportedQuery(
            "Direct3D 12 state object constants are not decoded yet".to_owned(),
        ));
    }
    let Some(pipeline_id) = state.pipeline else {
        return Ok(crate::constants::constants_text(&Constants {
            frame,
            event,
            bindings: Vec::new(),
        }));
    };
    let Some(pipeline) = capture.pipelines.get(&pipeline_id) else {
        return Err(Error::Direct3D(
            lampas_direct3d::file::Error::MissingPipeline {
                pipeline: pipeline_id.raw(),
            },
        ));
    };
    let graphics = !matches!(pipeline, md::PipelineDesc::Compute(_));
    let root_id = if graphics {
        state.graphics_root.or_else(|| pipeline.root_signature())
    } else {
        state.compute_root.or_else(|| pipeline.root_signature())
    };
    let signature = root_id.and_then(|id| {
        let root = capture.root_signatures.get(&id)?;
        parse_root_signature(&root.blob).ok()
    });
    let arguments = if graphics {
        &state.graphics_arguments
    } else {
        &state.compute_arguments
    };
    let written = written_before(capture, frame, event);
    let mut bindings = Vec::new();
    let mut needed = BTreeSet::new();
    let mut resolved = Vec::new();
    for (stage, _name, visibility, bytecode) in stage_for_pipeline(pipeline) {
        if stage_filter.is_some_and(|requested| requested != stage) {
            continue;
        }
        let reflection = match shader_reflection(bytecode, stage) {
            Ok(Some(reflection)) => reflection,
            Ok(None) => {
                bindings.push(ConstantBinding {
                    stage: stage.name().to_owned(),
                    kind: ConstantKind::ConstantBuffer,
                    set: None,
                    binding: None,
                    bank: None,
                    name: String::new(),
                    resource: None,
                    offset: 0,
                    size: 0,
                    layout: None,
                    bytes: None,
                    issue: Some("shader carries no reflection".to_owned()),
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
                    name: String::new(),
                    resource: None,
                    offset: 0,
                    size: 0,
                    layout: None,
                    bytes: None,
                    issue: Some(error),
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
                    name: cbuffer.name.clone(),
                    resource: None,
                    offset: 0,
                    size: u64::from(layout.size()),
                    layout: Some(layout),
                    bytes: None,
                    issue: Some("no parsable root signature is bound".to_owned()),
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
                        match descriptor_table_binding(
                            capture,
                            frame,
                            ranges,
                            arguments.get(&(index as u32)),
                            cbuffer,
                        ) {
                            Some(Ok((resource, offset, requested))) => {
                                handled = true;
                                let limit = buffer_size(capture, resource).unwrap_or(0);
                                let effective = if offset >= limit {
                                    0
                                } else {
                                    offset.saturating_add(requested).min(limit) - offset
                                };
                                needed.insert(resource);
                                resolved.push(BoundBuffer {
                                    binding_index: bindings.len(),
                                    resource,
                                    offset,
                                    effective,
                                });
                                bindings.push(ConstantBinding {
                                    stage: stage.name().to_owned(),
                                    kind: ConstantKind::ConstantBuffer,
                                    set: Some(cbuffer.space),
                                    binding: Some(cbuffer.register),
                                    bank: None,
                                    name: cbuffer.name.clone(),
                                    resource: Some(resource),
                                    offset,
                                    size: requested,
                                    layout: Some(layout.clone()),
                                    bytes: None,
                                    issue: (effective < requested).then(|| {
                                        format!(
                                            "buffer {} holds {limit} bytes, shorter than the constant buffer",
                                            resource.raw()
                                        )
                                    }),
                                });
                                break;
                            }
                            Some(Err(error)) => {
                                handled = true;
                                bindings.push(ConstantBinding {
                                    stage: stage.name().to_owned(),
                                    kind: ConstantKind::ConstantBuffer,
                                    set: Some(cbuffer.space),
                                    binding: Some(cbuffer.register),
                                    bank: None,
                                    name: cbuffer.name.clone(),
                                    resource: None,
                                    offset: 0,
                                    size: u64::from(layout.size()),
                                    layout: Some(layout.clone()),
                                    bytes: None,
                                    issue: Some(error),
                                });
                                break;
                            }
                            None => {}
                        }
                    }
                    RootParameterBody::Constants {
                        register,
                        space,
                        count,
                    } if *space == cbuffer.space && *register == cbuffer.register => {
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
                            name: cbuffer.name.clone(),
                            resource: None,
                            offset: 0,
                            size: u64::from(*count) * 4,
                            layout: Some(layout.clone()),
                            bytes,
                            issue,
                        });
                        break;
                    }
                    RootParameterBody::Descriptor {
                        kind: RootDescriptorKind::Cbv,
                        register,
                        space,
                    } if *space == cbuffer.space && *register == cbuffer.register => {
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
                            });
                            break;
                        };
                        let requested = u64::from(layout.size());
                        let limit = buffer_size(capture, resource).unwrap_or(0);
                        let effective = if offset >= limit {
                            0
                        } else {
                            offset.saturating_add(requested).min(limit) - offset
                        };
                        needed.insert(resource);
                        resolved.push(BoundBuffer {
                            binding_index: bindings.len(),
                            resource,
                            offset,
                            effective,
                        });
                        bindings.push(ConstantBinding {
                            stage: stage.name().to_owned(),
                            kind: ConstantKind::ConstantBuffer,
                            set: Some(*space),
                            binding: Some(*register),
                            bank: None,
                            name: cbuffer.name.clone(),
                            resource: Some(resource),
                            offset,
                            size: requested,
                            layout: Some(layout.clone()),
                            bytes: None,
                            issue: (effective < requested).then(|| {
                                format!(
                                    "buffer {} holds {limit} bytes, shorter than the constant buffer",
                                    resource.raw()
                                )
                            }),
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
                });
            }
        }
    }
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
        let outcome = lampas_direct3d::windows::replay(
            capture,
            frame,
            &lampas_direct3d::windows::ReplayOptions {
                compare: false,
                validate: false,
                boundary: Some(event.saturating_sub(1)),
                readback: replay,
                variant: None,
            },
        )?;
        contents.extend(outcome.readback);
    }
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
    Ok(crate::constants::constants_text(&Constants {
        frame,
        event,
        bindings,
    }))
}
