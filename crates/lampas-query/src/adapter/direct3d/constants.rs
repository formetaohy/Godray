use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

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
use crate::adapter::debug::DebugSearch;
use crate::constants::{ConstantBinding, ConstantKind, Constants};

use super::stateobject::{ExportReflection, signature_desc, state_graph};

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
    program: Option<md::SetProgram>,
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
                self.program = None;
            }
            md::Command::ClearState { pipeline } => {
                self.pipeline = *pipeline;
                self.state_object = None;
                self.program = None;
                self.graphics_root = None;
                self.compute_root = None;
                self.graphics_arguments.clear();
                self.compute_arguments.clear();
            }
            md::Command::SetStateObject { state_object } => {
                self.state_object = *state_object;
                self.pipeline = None;
                self.program = None;
            }
            md::Command::SetProgram { program } => {
                self.program = Some(program.clone());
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
                if resource.is_none() {
                    self.graphics_arguments.remove(root_parameter);
                } else {
                    self.graphics_arguments.insert(
                        *root_parameter,
                        RootArgument::Buffer {
                            kind: *kind,
                            resource: *resource,
                            offset: *offset,
                        },
                    );
                }
            }
            md::Command::SetComputeRootBufferView {
                root_parameter,
                kind,
                resource,
                offset,
            } => {
                if resource.is_none() {
                    self.compute_arguments.remove(root_parameter);
                } else {
                    self.compute_arguments.insert(
                        *root_parameter,
                        RootArgument::Buffer {
                            kind: *kind,
                            resource: *resource,
                            offset: *offset,
                        },
                    );
                }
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

fn shader_reflection(
    bytecode: &[u8],
    stage: ShaderStage,
    search: &DebugSearch,
) -> Result<Option<Reflection>, String> {
    super::reflect_bytecode(bytecode, stage, search)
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
    argument: Option<md::DescriptorRef>,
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
        let Some(base) = argument else {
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
        return Some(match lookup_descriptor(capture, frame, base, offset) {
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
    pdb_dirs: &[PathBuf],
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
    let search = DebugSearch::new(&capture.path, &capture.debug_files, pdb_dirs);
    if matches!(command, md::Command::DispatchGraph { .. }) {
        match &state.program {
            Some(md::SetProgram::WorkGraph {
                program_identifier,
                node_local_root_arguments_table,
                ..
            }) => {
                return work_graph_constants_text(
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
                    "Direct3D 12 MLIR program constants are not decoded yet".to_owned(),
                ));
            }
            _ => {}
        }
    }
    if let Some(state_object) = state.state_object {
        return state_object_constants_text(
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
    let graphics = !pipeline.compute_only();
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
                        match descriptor_table_binding(capture, frame, ranges, table, cbuffer) {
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
                                    node: None,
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
                                    node: None,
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
                            node: None,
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
                            node: None,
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
    Ok(crate::constants::constants_text(&Constants {
        frame,
        event,
        bindings,
    }))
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
    Ok(contents)
}

#[allow(clippy::too_many_arguments)]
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

struct RayRecord {
    export: String,
    arguments: Vec<u8>,
}

fn table_content(capture: &Capture, frame: u32, resource: ObjectId) -> Option<&[u8]> {
    capture
        .content(frame, resource, ContentStage::End)
        .or_else(|| capture.content(frame, resource, ContentStage::Start))
}

fn decode_ray_record(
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

fn decode_ray_table(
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

fn gpu_handle_reference(capture: &Capture, ptr: u64) -> Option<md::DescriptorRef> {
    for (heap, desc) in &capture.descriptor_heaps {
        if desc.increment == 0 || ptr < desc.gpu_start {
            continue;
        }
        let offset = ptr - desc.gpu_start;
        if !offset.is_multiple_of(u64::from(desc.increment)) {
            continue;
        }
        let index = offset / u64::from(desc.increment);
        if index < u64::from(desc.num_descriptors) {
            return Some(md::DescriptorRef {
                heap: *heap,
                index: index as u32,
            });
        }
    }
    None
}

fn gpu_address_buffer(capture: &Capture, address: u64) -> Option<(ObjectId, u64)> {
    for (resource, base) in &capture.buffer_addresses {
        if address < *base {
            continue;
        }
        let size = match &capture.resources.get(resource)?.resource.kind {
            md::ResourceKind::Buffer { size } => *size,
            md::ResourceKind::Texture(_) => continue,
        };
        let offset = address - base;
        if offset < size.max(1) {
            return Some((*resource, offset));
        }
    }
    None
}

enum RecordSlot {
    Constants(Vec<u32>),
    Table(md::DescriptorRef),
    Buffer(ObjectId, u64),
}

struct BindingScope<'a> {
    signature: &'a lampas_direct3d::windows::root_signature::RootSignatureDesc,
    argument: &'a dyn Fn(usize) -> Option<RecordSlot>,
}

fn emit_state_bindings(
    capture: &Capture,
    frame: u32,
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
                    } if *space == cbuffer.space && *register == cbuffer.register => {
                        handled = true;
                        let bytes = root_argument(index).and_then(|slot| match slot {
                            RecordSlot::Constants(values) => {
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
                        });
                        break;
                    }
                    RootParameterBody::Descriptor {
                        kind: RootDescriptorKind::Cbv,
                        register,
                        space,
                    } if *space == cbuffer.space && *register == cbuffer.register => {
                        handled = true;
                        let argument = root_argument(index).and_then(|slot| match slot {
                            RecordSlot::Buffer(resource, offset) => Some((resource, offset)),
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
                            node: node_field.clone(),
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
                    RootParameterBody::DescriptorTable { ranges } => {
                        let slot = root_argument(index);
                        let argument = slot.as_ref().and_then(|slot| match slot {
                            RecordSlot::Table(base) => Some(*base),
                            _ => None,
                        });
                        match descriptor_table_binding(capture, frame, ranges, argument, cbuffer) {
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
                                    node: node_field.clone(),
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
                                    node: node_field.clone(),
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
            });
        }
    }
}
fn program_identifier_bytes(identifier: &md::ProgramIdentifier) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(32);
    for word in identifier.opaque_data {
        bytes.extend_from_slice(&word.to_le_bytes());
    }
    bytes
}

const STATE_OBJECT_FLAG_WORK_GRAPHS_USE_GRAPHICS_STATE: u32 = 0x40;

fn root_argument_slot(
    arguments: &BTreeMap<u32, RootArgument>,
) -> impl Fn(usize) -> Option<RecordSlot> + '_ {
    move |index| match arguments.get(&(index as u32)) {
        Some(RootArgument::Constants { values }) => Some(RecordSlot::Constants(values.clone())),
        Some(RootArgument::Table { base }) => Some(RecordSlot::Table(*base)),
        Some(RootArgument::Buffer {
            resource, offset, ..
        }) => Some(RecordSlot::Buffer(*resource, *offset)),
        None => None,
    }
}

fn root_parameter_record_bytes(body: &RootParameterBody) -> u64 {
    match body {
        RootParameterBody::Constants { count, .. } => u64::from(*count) * 4,
        _ => 8,
    }
}

fn local_record_offsets(
    desc: &lampas_direct3d::windows::root_signature::RootSignatureDesc,
) -> Vec<u64> {
    let mut offsets = Vec::with_capacity(desc.parameters.len());
    let mut cursor = 0u64;
    for parameter in &desc.parameters {
        offsets.push(cursor);
        cursor = cursor.saturating_add(root_parameter_record_bytes(&parameter.body));
    }
    offsets
}

fn local_record_footprint(
    desc: &lampas_direct3d::windows::root_signature::RootSignatureDesc,
) -> u64 {
    desc.parameters
        .iter()
        .map(|parameter| root_parameter_record_bytes(&parameter.body))
        .fold(0u64, u64::saturating_add)
}

fn local_record_argument(
    capture: &Capture,
    desc: &lampas_direct3d::windows::root_signature::RootSignatureDesc,
    offsets: &[u64],
    bytes: &[u8],
    index: usize,
) -> Option<RecordSlot> {
    let body = &desc.parameters.get(index)?.body;
    let cursor = usize::try_from(*offsets.get(index)?).ok()?;
    match body {
        RootParameterBody::Constants { count, .. } => {
            let count = usize::try_from(*count).ok()?;
            let end = cursor.checked_add(count.checked_mul(4)?)?;
            let slice = bytes.get(cursor..end)?;
            let mut words = Vec::with_capacity(count);
            for chunk in slice.as_chunks::<4>().0 {
                words.push(u32::from_le_bytes(*chunk));
            }
            Some(RecordSlot::Constants(words))
        }
        RootParameterBody::DescriptorTable { .. } => {
            let end = cursor.checked_add(8)?;
            let handle: [u8; 8] = bytes.get(cursor..end)?.try_into().ok()?;
            let address = u64::from_le_bytes(handle);
            gpu_handle_reference(capture, address).map(RecordSlot::Table)
        }
        RootParameterBody::Descriptor {
            kind: RootDescriptorKind::Cbv,
            ..
        } => {
            let end = cursor.checked_add(8)?;
            let handle: [u8; 8] = bytes.get(cursor..end)?.try_into().ok()?;
            let address = u64::from_le_bytes(handle);
            gpu_address_buffer(capture, address)
                .map(|(resource, offset)| RecordSlot::Buffer(resource, offset))
        }
        _ => None,
    }
}

struct WorkGraphInstance {
    label: String,
    export: ExportReflection,
    explicit_index: Option<u32>,
    local_signature: Option<lampas_direct3d::windows::root_signature::RootSignatureDesc>,
    local_index: Option<u32>,
    local_record: Option<Vec<u8>>,
}

#[allow(clippy::too_many_arguments)]
fn work_graph_constants_text(
    capture: &Capture,
    frame: u32,
    event: u32,
    state: &ConstantState,
    program_identifier: md::ProgramIdentifier,
    node_local_root_arguments_table: Option<md::BufferRangeStride>,
    stage_filter: Option<ShaderStage>,
    search: &DebugSearch,
) -> Result<String, Error> {
    let identifier = program_identifier_bytes(&program_identifier);
    let (state_object, captured_name) = capture
        .state_object_identifiers
        .iter()
        .find_map(|((object, kind, name), data)| {
            (*kind == md::IdentifierKind::Program && data.as_slice() == identifier.as_slice())
                .then(|| (*object, name.clone()))
        })
        .or_else(|| state.state_object.map(|object| (object, String::new())))
        .ok_or_else(|| {
            Error::Direct3D(lampas_direct3d::file::Error::Windows(
                "Direct3D 12 SetProgram used a program identifier that was not recorded by capture"
                    .to_owned(),
            ))
        })?;
    if !capture.state_objects.contains_key(&state_object) {
        return Err(Error::Direct3D(
            lampas_direct3d::file::Error::MissingStateObject {
                state_object: state_object.raw(),
            },
        ));
    }
    let graph = state_graph(capture, state_object, search)?;
    let program_name = if !captured_name.is_empty() {
        if !graph.work_graphs.contains_key(&captured_name) {
            return Err(Error::UnsupportedQuery(format!(
                "Direct3D 12 state object {} has no work graph program {captured_name:?}",
                state_object.raw()
            )));
        }
        captured_name
    } else if graph.work_graphs.len() == 1 {
        graph
            .work_graphs
            .keys()
            .next()
            .expect("one work graph program")
            .clone()
    } else {
        return Err(Error::UnsupportedQuery(format!(
            "Direct3D 12 state object {} has no recorded work graph program identifier",
            state_object.raw()
        )));
    };
    let nodes = graph
        .work_graphs
        .get(&program_name)
        .expect("work graph program was just checked");
    let mut instances: Vec<WorkGraphInstance> = Vec::new();
    let mut explicit_exports: BTreeSet<String> = BTreeSet::new();
    for node in nodes {
        let Some(export) = graph.exports.get(&node.shader).cloned() else {
            return Err(Error::UnsupportedQuery(format!(
                "Direct3D 12 work graph {program_name:?} node shader {:?} has no reflection export",
                node.shader
            )));
        };
        explicit_exports.insert(node.shader.clone());
        let explicit_index = match node.overrides.local_root_arguments_table_index {
            Some(index) if index != u32::MAX => Some(index),
            Some(_) => None,
            None => export.local_root_arguments_table_index,
        };
        let label = node
            .overrides
            .new_name
            .as_ref()
            .map(|id| format!("{}[{}]", id.name, id.array_index))
            .unwrap_or_else(|| node.shader.clone());
        instances.push(WorkGraphInstance {
            label,
            export,
            explicit_index,
            local_signature: None,
            local_index: None,
            local_record: None,
        });
    }
    for (name, export) in &graph.exports {
        if export.stage == ShaderStage::Node && !explicit_exports.contains(name) {
            instances.push(WorkGraphInstance {
                label: name.clone(),
                export: export.clone(),
                explicit_index: export.local_root_arguments_table_index,
                local_signature: None,
                local_index: None,
                local_record: None,
            });
        }
    }
    let global_desc = graph
        .global_blob
        .as_deref()
        .map(signature_desc)
        .transpose()?;
    let default_signature = graph
        .export_default_signature
        .first()
        .map(|(_, blob)| blob.as_slice());
    for instance in &mut instances {
        let blob = graph
            .export_signature
            .get(&instance.export.name)
            .map(Vec::as_slice)
            .or(default_signature);
        if let Some(blob) = blob {
            instance.local_signature = Some(signature_desc(blob)?);
        }
    }
    let mut used_indices = BTreeSet::new();
    for instance in &instances {
        if instance.local_signature.is_some()
            && let Some(index) = instance.explicit_index
        {
            used_indices.insert(index);
        }
    }
    let mut next_index = 0u32;
    for instance in &mut instances {
        if instance.local_signature.is_none() {
            continue;
        }
        if let Some(index) = instance.explicit_index {
            instance.local_index = Some(index);
        } else {
            while used_indices.contains(&next_index) {
                next_index = next_index.checked_add(1).ok_or_else(|| {
                    Error::Direct3D(lampas_direct3d::file::Error::Windows(
                        "Direct3D 12 work graph node local root arguments table index overflow"
                            .to_owned(),
                    ))
                })?;
            }
            used_indices.insert(next_index);
            instance.local_index = Some(next_index);
            next_index = next_index.saturating_add(1);
        }
    }
    let written = written_before(capture, frame, event);
    let mut table_resources = BTreeSet::new();
    if let Some(range) = node_local_root_arguments_table
        && instances
            .iter()
            .any(|instance| instance.local_signature.is_some())
    {
        table_resources.insert(range.address.resource);
    }
    let table_contents = load_resource_contents(capture, frame, event, &written, &table_resources)?;
    for instance in &mut instances {
        let (Some(range), Some(desc), Some(index)) = (
            node_local_root_arguments_table,
            &instance.local_signature,
            instance.local_index,
        ) else {
            continue;
        };
        let footprint = local_record_footprint(desc);
        if range.stride != 0 && range.stride < footprint {
            return Err(Error::Direct3D(lampas_direct3d::file::Error::Windows(
                format!(
                    "Direct3D 12 work graph node local root arguments table stride {} is smaller than local root signature footprint {footprint}",
                    range.stride
                ),
            )));
        }
        let offset = range
            .address
            .offset
            .checked_add(u64::from(index).checked_mul(range.stride).ok_or_else(|| {
                Error::Direct3D(lampas_direct3d::file::Error::Windows(
                    "Direct3D 12 work graph node local root arguments row offset overflow"
                        .to_owned(),
                ))
            })?)
            .ok_or_else(|| {
                Error::Direct3D(lampas_direct3d::file::Error::Windows(
                    "Direct3D 12 work graph node local root arguments row offset overflow"
                        .to_owned(),
                ))
            })?;
        let end = offset.checked_add(footprint).ok_or_else(|| {
            Error::Direct3D(lampas_direct3d::file::Error::Windows(
                "Direct3D 12 work graph node local root arguments row size overflow".to_owned(),
            ))
        })?;
        if range.size != 0
            && end
                > range
                    .address
                    .offset
                    .checked_add(range.size)
                    .ok_or_else(|| {
                        Error::Direct3D(lampas_direct3d::file::Error::Windows(
                            "Direct3D 12 work graph node local root arguments table size overflow"
                                .to_owned(),
                        ))
                    })?
        {
            return Err(Error::Direct3D(lampas_direct3d::file::Error::Windows(
                format!(
                    "Direct3D 12 work graph node local root arguments table entry {index} lies outside the table"
                ),
            )));
        }
        if let Some(data) = table_contents.get(&range.address.resource) {
            let start = usize::try_from(offset).ok();
            let end = usize::try_from(end).ok();
            if let (Some(start), Some(end)) = (start, end)
                && let Some(bytes) = data.get(start..end)
            {
                instance.local_record = Some(bytes.to_vec());
            }
        }
    }
    let arguments = if graph.object_flags & STATE_OBJECT_FLAG_WORK_GRAPHS_USE_GRAPHICS_STATE != 0 {
        &state.graphics_arguments
    } else {
        &state.compute_arguments
    };
    let global_argument = root_argument_slot(arguments);
    let mut bindings = Vec::new();
    let mut needed = BTreeSet::new();
    let mut resolved = Vec::new();
    for instance in &instances {
        if instance.export.constant_buffers.is_empty() {
            continue;
        }
        let stage_matches = stage_filter.is_none_or(|requested| {
            requested == instance.export.stage
                || (requested == ShaderStage::Compute && instance.export.stage == ShaderStage::Node)
        });
        if !stage_matches {
            continue;
        }
        let reflection = Reflection {
            stage: instance.export.stage,
            constant_buffers: instance.export.constant_buffers.clone(),
            bindings: Vec::new(),
        };
        let mut scopes = Vec::with_capacity(2);
        if let Some(desc) = &global_desc {
            scopes.push(BindingScope {
                signature: desc,
                argument: &global_argument,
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
            });
        }
        emit_state_bindings(
            capture,
            frame,
            &mut bindings,
            instance.export.stage,
            Some(&instance.label),
            &reflection,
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
    Ok(crate::constants::constants_text(&Constants {
        frame,
        event,
        bindings,
    }))
}

fn state_object_constants_text(
    capture: &Capture,
    frame: u32,
    event: u32,
    command: &md::Command,
    state_object: ObjectId,
    state: &ConstantState,
    stage_filter: Option<ShaderStage>,
    search: &DebugSearch,
) -> Result<String, Error> {
    let object = capture
        .state_objects
        .get(&state_object)
        .ok_or(Error::Direct3D(
            lampas_direct3d::file::Error::MissingStateObject {
                state_object: state_object.raw(),
            },
        ))?;
    let graph = state_graph(capture, state_object, search)?;
    let exports: Vec<_> = graph.exports.values().cloned().collect();
    let is_raytracing =
        object.desc.object_type == 1 || matches!(command, md::Command::DispatchRays { .. });
    if !is_raytracing {
        return Err(Error::UnsupportedQuery(
            "Direct3D 12 non-raytracing state object constants are not decoded yet".to_owned(),
        ));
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
        Some(RootArgument::Constants { values }) => Some(RecordSlot::Constants(values.clone())),
        Some(RootArgument::Table { base }) => Some(RecordSlot::Table(*base)),
        Some(RootArgument::Buffer {
            resource, offset, ..
        }) => Some(RecordSlot::Buffer(*resource, *offset)),
        None => None,
    };
    let mut needed = BTreeSet::new();
    let mut resolved = Vec::new();
    if let Some(desc) = &global_desc {
        let global_scope = [BindingScope {
            signature: desc,
            argument: &global_argument,
        }];
        for export in &exports {
            if export.constant_buffers.is_empty() {
                continue;
            }
            if stage_filter.is_some_and(|requested| requested != export.stage) {
                continue;
            }
            let reflection = Reflection {
                stage: export.stage,
                constant_buffers: export.constant_buffers.clone(),
                bindings: Vec::new(),
            };
            emit_state_bindings(
                capture,
                frame,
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
                        Some(RecordSlot::Constants(out))
                    }
                    Some(RootParameterBody::DescriptorTable { .. }) => {
                        let bytes = arguments.get(cursor..cursor.checked_add(8)?)?;
                        resolve_gpu_reference(bytes).map(RecordSlot::Table)
                    }
                    Some(RootParameterBody::Descriptor {
                        kind: RootDescriptorKind::Cbv,
                        ..
                    }) => {
                        let bytes = arguments.get(cursor..cursor.checked_add(8)?)?;
                        let handle: [u8; 8] = bytes.try_into().ok()?;
                        let address = u64::from_le_bytes(handle);
                        gpu_address_buffer(capture, address)
                            .map(|(resource, offset)| RecordSlot::Buffer(resource, offset))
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
                        .map(|entry| entry.constant_buffers.clone())
                        .unwrap_or_default(),
                    bindings: Vec::new(),
                };
                let local_scope = [BindingScope {
                    signature: &desc,
                    argument: &record_argument,
                }];
                emit_state_bindings(
                    capture,
                    frame,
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
    Ok(crate::constants::constants_text(&Constants {
        frame,
        event,
        bindings,
    }))
}
