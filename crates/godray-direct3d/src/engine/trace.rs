use std::collections::{BTreeMap, BTreeSet};
use std::ffi::c_void;

use godray_core::ObjectId;
use godray_model::d3d12 as md;
use godray_shader::dxbc::trace as dxbc_trace;
use godray_shader::message::{
    HEADER_BYTES as MESSAGE_HEADER_BYTES, Message, MessageSite,
    RECORD_BYTES as MESSAGE_RECORD_BYTES, decode_records as decode_message_records,
};
use godray_shader::trace::{Trace, TracePoint, TraceScope, TraceStage, decode_records};
use windows::Win32::Graphics::Direct3D::ID3DBlob;
use windows::Win32::Graphics::Direct3D12::*;
use windows::core::Interface;

use crate::Error;
use crate::engine::root_signature;

fn windows_error(message: impl Into<String>) -> Error {
    Error::Windows(message.into())
}

#[derive(Clone)]
pub(super) struct TracedShader {
    pub bytecode: Vec<u8>,
    pub points: Vec<TracePoint>,
    pub message_sites: Vec<MessageSite>,
    pub uav_slot: u32,
    pub buffer_bytes: u64,
    pub counter_offset: Option<u64>,
    pub counts: Option<godray_shader::counts::Plan>,
    pub access_sites: usize,
    pub access_unresolved: bool,
    pub zero_initialized: bool,
}

#[derive(Clone)]
pub(super) struct TracePlan {
    pub event: u32,
    pub stage: TraceStage,
    pub pipeline: ObjectId,
    pub scope: Option<TraceScope>,
    pub capacity: u32,
    pub instrumented: TracedShader,
    pub static_access: Option<godray_shader::access::AccessSet>,
    pub dxbc_access: Option<Vec<godray_shader::dxbc::access_trace::SiteAccess>>,
    pub target: TraceTarget,
}

#[derive(Clone)]
pub(super) struct RayTracingIdentifier {
    pub export: String,
    pub captured: Vec<u8>,
}

impl RayTracingIdentifier {
    pub fn captured(&self) -> &[u8] {
        &self.captured
    }
}

#[derive(Clone)]
pub(super) enum TraceTarget {
    Pipeline {
        pipeline: ObjectId,
        root_signature: ObjectId,
        root_parameter: u32,
    },
    Raytracing {
        state_object: ObjectId,
        patches: BTreeMap<ObjectId, StateObjectPatch>,
        root_blob: Vec<u8>,
        root_node_mask: u32,
        root_parameter: u32,
        identifiers: Vec<RayTracingIdentifier>,
    },
    WorkGraph {
        state_object: ObjectId,
        program_name: String,
        captured_program_identifier: Vec<u8>,
        patches: BTreeMap<ObjectId, StateObjectPatch>,
        root_blob: Vec<u8>,
        root_node_mask: u32,
        root_parameter: u32,
    },
    GenericProgram {
        state_object: ObjectId,
        program_name: String,
        patches: BTreeMap<ObjectId, StateObjectPatch>,
        root_blob: Vec<u8>,
        root_node_mask: u32,
        root_parameter: u32,
    },
}

#[derive(Clone, Debug, Default)]
pub(super) struct StateObjectPatch {
    pub libraries: Vec<LibraryPatch>,
    pub root: Option<RootSignaturePatch>,
}

#[derive(Clone, Debug)]
pub(super) struct LibraryPatch {
    pub subobject: usize,
    pub bytes: Vec<u8>,
}

#[derive(Clone, Debug)]
pub(super) enum RootSignaturePatch {
    Reference { root_signature: ObjectId },
    Serialized { subobject: usize, blob: Vec<u8> },
    AppendSerialized { blob: Vec<u8> },
}

fn supports_dxbc_stage(stage: TraceStage) -> bool {
    matches!(
        stage,
        TraceStage::Vertex
            | TraceStage::TessellationControl
            | TraceStage::TessellationEvaluation
            | TraceStage::Geometry
            | TraceStage::Fragment
            | TraceStage::Compute
    )
}

fn supports_mesh_stage(stage: TraceStage) -> bool {
    matches!(stage, TraceStage::Task | TraceStage::Mesh)
}

fn supports_ray_stage(stage: TraceStage) -> bool {
    matches!(
        stage,
        TraceStage::RayGeneration
            | TraceStage::Intersection
            | TraceStage::AnyHit
            | TraceStage::ClosestHit
            | TraceStage::Miss
            | TraceStage::Callable
    )
}

fn is_graphics_stage(stage: TraceStage) -> bool {
    stage != TraceStage::Compute
}

fn graphics_stage_shader(graphics: &md::GraphicsPipeline, stage: TraceStage) -> &[u8] {
    match stage {
        TraceStage::Vertex => &graphics.vs,
        TraceStage::TessellationControl => &graphics.hs,
        TraceStage::TessellationEvaluation => &graphics.ds,
        TraceStage::Geometry => &graphics.gs,
        TraceStage::Fragment => &graphics.ps,
        _ => &[],
    }
}

fn stream_stage_shader(stream: &md::StreamPipeline, stage: TraceStage) -> Option<&[u8]> {
    stream
        .subobjects
        .iter()
        .find_map(|subobject| match (stage, subobject) {
            (TraceStage::Vertex, md::PipelineSubobject::VertexShader(bytes))
            | (TraceStage::TessellationControl, md::PipelineSubobject::HullShader(bytes))
            | (TraceStage::TessellationEvaluation, md::PipelineSubobject::DomainShader(bytes))
            | (TraceStage::Geometry, md::PipelineSubobject::GeometryShader(bytes))
            | (TraceStage::Fragment, md::PipelineSubobject::PixelShader(bytes))
            | (TraceStage::Compute, md::PipelineSubobject::ComputeShader(bytes))
            | (TraceStage::Task, md::PipelineSubobject::AmplificationShader(bytes))
            | (TraceStage::Mesh, md::PipelineSubobject::MeshShader(bytes)) => {
                Some(bytes.as_slice())
            }
            _ => None,
        })
}

fn preceding_position_row(description: &md::PipelineDesc) -> Option<u32> {
    let bytecode = match description {
        md::PipelineDesc::Graphics(graphics) => {
            if !graphics.gs.is_empty() {
                &graphics.gs
            } else if !graphics.ds.is_empty() {
                &graphics.ds
            } else {
                &graphics.vs
            }
        }
        md::PipelineDesc::Stream(stream) => [
            TraceStage::Mesh,
            TraceStage::Geometry,
            TraceStage::TessellationEvaluation,
            TraceStage::Vertex,
        ]
        .into_iter()
        .find_map(|stage| stream_stage_shader(stream, stage))?,
        _ => return None,
    };
    godray_shader::dxil::reflect::output_position_row(bytecode)
}

fn missing_fragment_shader(description: &md::PipelineDesc) -> bool {
    match description {
        md::PipelineDesc::Graphics(graphics) => graphics.ps.is_empty(),
        md::PipelineDesc::Stream(stream) => !stream.subobjects.iter().any(|subobject| {
            matches!(
                subobject,
                md::PipelineSubobject::PixelShader(bytes) if !bytes.is_empty()
            )
        }),
        md::PipelineDesc::Compute(_) => false,
    }
}

fn pipeline_bytecode(
    pipeline: ObjectId,
    stage: TraceStage,
    description: &md::PipelineDesc,
    word: &'static str,
) -> Result<Vec<u8>, Error> {
    let bytecode = match description {
        md::PipelineDesc::Graphics(graphics) if is_graphics_stage(stage) => {
            graphics_stage_shader(graphics, stage)
        }
        md::PipelineDesc::Compute(compute) if stage == TraceStage::Compute => &compute.cs,
        md::PipelineDesc::Stream(stream) => stream_stage_shader(stream, stage).unwrap_or(&[]),
        _ => {
            return Err(windows_error(format!(
                "Direct3D 12 pipeline {} cannot run a {} {word}",
                pipeline.raw(),
                stage.name()
            )));
        }
    };
    if bytecode.is_empty() {
        return Err(windows_error(format!(
            "Direct3D 12 pipeline {} has no {} shader",
            pipeline.raw(),
            stage.name()
        )));
    }
    Ok(bytecode.to_vec())
}

pub(super) enum ShaderBinding {
    Pipeline {
        pipeline: ObjectId,
        root_signature: ObjectId,
    },
    GenericProgram {
        state_object: ObjectId,
        program_name: String,
        program_identifier: md::ProgramIdentifier,
    },
}

fn program_identifier_bytes(identifier: &md::ProgramIdentifier) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(32);
    for word in identifier.opaque_data {
        bytes.extend_from_slice(&word.to_le_bytes());
    }
    bytes
}

fn find_captured_program(
    capture: &crate::d3d12::Capture,
    identifier: &md::ProgramIdentifier,
) -> Result<(ObjectId, String, Vec<u8>), Error> {
    let bytes = program_identifier_bytes(identifier);
    capture
        .state_object_identifiers
        .iter()
        .find_map(|((state_object, kind, name), data)| {
            (*kind == md::IdentifierKind::Program && data.as_slice() == bytes.as_slice())
                .then(|| (*state_object, name.clone(), data.clone()))
        })
        .ok_or_else(|| {
            windows_error(
                "Direct3D 12 SetProgram used a program identifier that was not recorded by capture",
            )
        })
}

pub(super) fn scan_binding(
    capture: &crate::d3d12::Capture,
    commands: &[&md::Command],
    index: usize,
    stage: TraceStage,
) -> Result<ShaderBinding, Error> {
    scan_binding_mode(capture, commands, index, stage, "shader trace")
}

fn scan_binding_mode(
    capture: &crate::d3d12::Capture,
    commands: &[&md::Command],
    index: usize,
    stage: TraceStage,
    word: &'static str,
) -> Result<ShaderBinding, Error> {
    let mut pipeline = None;
    let mut state_object = None;
    let mut program = None;
    let mut graphics_root = None;
    let mut compute_root = None;
    for command in &commands[..index] {
        match command {
            md::Command::SetPipelineState { pipeline: value } => {
                pipeline = *value;
                state_object = None;
                program = None;
            }
            md::Command::SetStateObject {
                state_object: value,
            } => {
                pipeline = None;
                state_object = *value;
                program = None;
            }
            md::Command::SetProgram {
                program: md::SetProgram::GenericPipeline { program_identifier },
            } => {
                program = Some(*program_identifier);
            }
            md::Command::ClearState { pipeline: value } => {
                pipeline = *value;
                state_object = None;
                program = None;
                graphics_root = None;
                compute_root = None;
            }
            md::Command::SetGraphicsRootSignature { root_signature } => {
                graphics_root = *root_signature;
            }
            md::Command::SetComputeRootSignature { root_signature } => {
                compute_root = *root_signature;
            }
            _ => {}
        }
    }
    if let Some(identifier) = program {
        let (program_state_object, program_name, _) = find_captured_program(capture, &identifier)?;
        if let Some(bound_state_object) = state_object
            && program_state_object != bound_state_object
        {
            return Err(windows_error(format!(
                "Direct3D 12 generic program {:?} belongs to state object {}, not bound state object {}",
                program_name,
                program_state_object.raw(),
                bound_state_object.raw()
            )));
        }
        return Ok(ShaderBinding::GenericProgram {
            state_object: program_state_object,
            program_name,
            program_identifier: identifier,
        });
    }
    if let Some(bound_state_object) = state_object {
        return Err(windows_error(format!(
            "Direct3D 12 state object {} {word} requires SetProgram with a generic program",
            bound_state_object.raw()
        )));
    }
    let pipeline = pipeline.ok_or_else(|| {
        windows_error(format!(
            "Direct3D 12 event has no bound pipeline for {} {word}",
            stage.name()
        ))
    })?;
    let root_signature = if is_graphics_stage(stage) {
        graphics_root
    } else {
        compute_root
    }
    .ok_or_else(|| {
        windows_error(format!(
            "Direct3D 12 event has no bound root signature for {} {word}",
            stage.name()
        ))
    })?;
    Ok(ShaderBinding::Pipeline {
        pipeline,
        root_signature,
    })
}

#[derive(Clone)]
pub(super) struct ExportCandidate {
    pub export_name: String,
    pub original_name: String,
    pub stage: TraceStage,
    pub owner: ObjectId,
    pub subobject: usize,
}

enum RootLocation {
    Reference {
        owner: ObjectId,
        root_signature: ObjectId,
    },
    Serialized {
        owner: ObjectId,
        subobject: usize,
        blob: Vec<u8>,
    },
}

fn library_exports(
    owner: ObjectId,
    subobject: usize,
    library: &[u8],
    cache: &mut BTreeMap<(ObjectId, usize), Vec<godray_shader::dxil::trace::LibraryExport>>,
) -> Result<Vec<godray_shader::dxil::trace::LibraryExport>, Error> {
    let key = (owner, subobject);
    if let Some(exports) = cache.get(&key) {
        return Ok(exports.clone());
    }
    let ir = super::dxc::disassemble_ir(library).map_err(windows_error)?;
    let exports = godray_shader::dxil::trace::library_exports(&ir)
        .map_err(|error| windows_error(format!("Direct3D 12 DXIL library exports: {error}")))?;
    cache.insert(key, exports.clone());
    Ok(exports)
}

fn collect_exports(
    capture: &crate::d3d12::Capture,
    state_object: ObjectId,
    depth: usize,
    cache: &mut BTreeMap<(ObjectId, usize), Vec<godray_shader::dxil::trace::LibraryExport>>,
) -> Result<Vec<ExportCandidate>, Error> {
    if depth > 16 {
        return Err(windows_error(format!(
            "Direct3D 12 state object {state_object} nests collections too deeply for shader trace",
            state_object = state_object.raw()
        )));
    }
    let object = capture
        .state_objects
        .get(&state_object)
        .ok_or(Error::MissingStateObject {
            state_object: state_object.raw(),
        })?;
    let mut candidates = Vec::new();
    if let Some(base) = object.base {
        candidates.extend(collect_exports(capture, base, depth + 1, cache)?);
    }
    for (index, subobject) in object.desc.subobjects.iter().enumerate() {
        match subobject {
            md::StateSubobject::DxilLibrary { library, exports } => {
                let entries = library_exports(state_object, index, library, cache)?;
                if exports.is_empty() {
                    for entry in entries {
                        candidates.push(ExportCandidate {
                            export_name: entry.name.clone(),
                            original_name: entry.name,
                            stage: entry.stage,
                            owner: state_object,
                            subobject: index,
                        });
                    }
                } else {
                    for export in exports {
                        let original = export.rename.as_deref().unwrap_or(&export.name);
                        let entry = entries
                            .iter()
                            .find(|entry| entry.name == original)
                            .ok_or_else(|| {
                                windows_error(format!(
                                    "Direct3D 12 state object {} DXIL library {index} has no export {original:?}",
                                    state_object.raw()
                                ))
                            })?;
                        candidates.push(ExportCandidate {
                            export_name: export.name.clone(),
                            original_name: original.to_owned(),
                            stage: entry.stage,
                            owner: state_object,
                            subobject: index,
                        });
                    }
                }
            }
            md::StateSubobject::ExistingCollection {
                collection: Some(collection),
                exports,
            } => {
                let nested = collect_exports(capture, *collection, depth + 1, cache)?;
                if exports.is_empty() {
                    candidates.extend(nested);
                } else {
                    for export in exports {
                        let original = export.rename.as_deref().unwrap_or(&export.name);
                        let found = nested
                            .iter()
                            .find(|candidate| candidate.export_name == original)
                            .cloned()
                            .ok_or_else(|| {
                                windows_error(format!(
                                    "Direct3D 12 state object {} collection {} has no export {original:?}",
                                    state_object.raw(),
                                    collection.raw()
                                ))
                            })?;
                        candidates.push(ExportCandidate {
                            export_name: export.name.clone(),
                            ..found
                        });
                    }
                }
            }
            _ => {}
        }
    }
    Ok(candidates)
}

fn scan_state_object(
    capture: &crate::d3d12::Capture,
    commands: &[&md::Command],
    index: usize,
    word: &'static str,
) -> Result<ObjectId, Error> {
    let mut bound = None;
    let mut program = None;
    for command in &commands[..index] {
        match command {
            md::Command::SetStateObject { state_object } => bound = *state_object,
            md::Command::ClearState { .. } => {
                bound = None;
                program = None;
            }
            md::Command::SetProgram {
                program: md::SetProgram::RaytracingPipeline { program_identifier },
            } => program = Some(*program_identifier),
            _ => {}
        }
    }
    if let Some(state_object) = bound {
        return Ok(state_object);
    }
    if let Some(identifier) = program {
        let mut bytes = Vec::with_capacity(32);
        for word in identifier.opaque_data {
            bytes.extend_from_slice(&word.to_le_bytes());
        }
        for ((state_object, kind, _), data) in &capture.state_object_identifiers {
            if *kind == md::IdentifierKind::Program
                && data.as_slice() == bytes.as_slice()
                && capture
                    .state_objects
                    .get(state_object)
                    .is_some_and(|object| object.desc.object_type == 3)
            {
                return Ok(*state_object);
            }
        }
    }
    Err(windows_error(format!(
        "Direct3D 12 ray tracing {word} requires a bound raytracing state object"
    )))
}

fn raygen_export_name(
    capture: &crate::d3d12::Capture,
    frame: u32,
    state_object: ObjectId,
    desc: &md::DispatchRaysDesc,
) -> Result<String, Error> {
    let range = desc.ray_generation.ok_or_else(|| {
        windows_error("Direct3D 12 DispatchRays has no ray generation shader record")
    })?;
    let content = capture
        .content(
            frame,
            range.address.resource,
            godray_model::ContentStage::End,
        )
        .or_else(|| {
            capture.content(
                frame,
                range.address.resource,
                godray_model::ContentStage::Start,
            )
        })
        .ok_or_else(|| {
            windows_error(format!(
                "Direct3D 12 capture has no content for ray generation shader table buffer {}",
                range.address.resource.raw()
            ))
        })?;
    let offset = usize::try_from(range.address.offset).map_err(|_| {
        windows_error("Direct3D 12 ray generation shader record offset does not fit this host")
    })?;
    let end = offset
        .checked_add(32)
        .ok_or_else(|| windows_error("Direct3D 12 ray generation shader record offset overflow"))?;
    let bytes = content.get(offset..end).ok_or_else(|| {
        windows_error(format!(
            "Direct3D 12 ray generation shader record lies outside buffer {} content",
            range.address.resource.raw()
        ))
    })?;
    capture
        .state_object_identifiers
        .iter()
        .find_map(|((object, kind, name), data)| {
            (*object == state_object
                && *kind == md::IdentifierKind::Shader
                && data.as_slice() == bytes)
                .then(|| name.clone())
        })
        .ok_or_else(|| {
            windows_error(format!(
                "Direct3D 12 ray generation shader identifier does not match any export of state object {}",
                state_object.raw()
            ))
        })
}

fn select_export(
    capture: &crate::d3d12::Capture,
    frame: u32,
    state_object: ObjectId,
    command: &md::DispatchRaysDesc,
    candidates: &[ExportCandidate],
    stage: TraceStage,
    export: Option<&str>,
) -> Result<ExportCandidate, Error> {
    if let Some(name) = export {
        let matching: Vec<&ExportCandidate> = candidates
            .iter()
            .filter(|candidate| candidate.export_name == name)
            .collect();
        return match matching.as_slice() {
            [candidate] => {
                if candidate.stage != stage {
                    Err(windows_error(format!(
                        "Direct3D 12 state object {} export {name:?} is a {} shader, not {}",
                        state_object.raw(),
                        candidate.stage.name(),
                        stage.name()
                    )))
                } else {
                    Ok((*candidate).clone())
                }
            }
            [] => Err(windows_error(format!(
                "Direct3D 12 state object {} has no export {name:?}",
                state_object.raw()
            ))),
            _ => Err(windows_error(format!(
                "Direct3D 12 state object {} exports {name:?} more than once",
                state_object.raw()
            ))),
        };
    }
    if stage == TraceStage::RayGeneration {
        let name = raygen_export_name(capture, frame, state_object, command)?;
        let matching: Vec<&ExportCandidate> = candidates
            .iter()
            .filter(|candidate| candidate.export_name == name)
            .collect();
        return match matching.as_slice() {
            [candidate] if candidate.stage == TraceStage::RayGeneration => Ok((*candidate).clone()),
            [candidate] => Err(windows_error(format!(
                "Direct3D 12 ray generation export {name:?} is a {} shader",
                candidate.stage.name()
            ))),
            [] => Err(windows_error(format!(
                "Direct3D 12 state object {} shader identifier for {name:?} has no matching export",
                state_object.raw()
            ))),
            _ => Err(windows_error(format!(
                "Direct3D 12 state object {} exports {name:?} more than once",
                state_object.raw()
            ))),
        };
    }
    let matching: Vec<&ExportCandidate> = candidates
        .iter()
        .filter(|candidate| candidate.stage == stage)
        .collect();
    match matching.as_slice() {
        [candidate] => Ok((*candidate).clone()),
        [] => Err(windows_error(format!(
            "Direct3D 12 state object {} has no {} shader export",
            state_object.raw(),
            stage.name()
        ))),
        _ => {
            let names = matching
                .iter()
                .map(|candidate| candidate.export_name.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            Err(windows_error(format!(
                "Direct3D 12 state object {} has multiple {} shader exports ({names}); pass --export NAME to select one",
                state_object.raw(),
                stage.name()
            )))
        }
    }
}

fn collect_local_root_uav_slots(
    capture: &crate::d3d12::Capture,
    state_object: ObjectId,
    depth: usize,
    occupied: &mut godray_shader::dxil::UavRanges,
) -> Result<(), Error> {
    if depth > 16 {
        return Err(windows_error(format!(
            "Direct3D 12 state object {state_object} nests collections too deeply for shader trace",
            state_object = state_object.raw()
        )));
    }
    let object = capture
        .state_objects
        .get(&state_object)
        .ok_or(Error::MissingStateObject {
            state_object: state_object.raw(),
        })?;
    for subobject in &object.desc.subobjects {
        match subobject {
            md::StateSubobject::LocalRootSignature {
                root_signature: Some(root_signature),
            } => {
                let root = capture.root_signatures.get(root_signature).ok_or(
                    Error::MissingRootSignature {
                        root_signature: root_signature.raw(),
                    },
                )?;
                let blob =
                    root_signature::resolve_root_signature_blob(root).map_err(windows_error)?;
                let (_, local) = inspect_root_signature(&blob)?;
                occupied.merge(&local);
            }
            md::StateSubobject::ExistingCollection {
                collection: Some(collection),
                ..
            } => collect_local_root_uav_slots(capture, *collection, depth + 1, occupied)?,
            _ => {}
        }
    }
    if let Some(base) = object.base {
        collect_local_root_uav_slots(capture, base, depth + 1, occupied)?;
    }
    Ok(())
}

fn find_global_root_signature(
    capture: &crate::d3d12::Capture,
    state_object: ObjectId,
    depth: usize,
) -> Result<Option<RootLocation>, Error> {
    if depth > 16 {
        return Err(windows_error(format!(
            "Direct3D 12 state object {state_object} nests collections too deeply for shader trace",
            state_object = state_object.raw()
        )));
    }
    let object = capture
        .state_objects
        .get(&state_object)
        .ok_or(Error::MissingStateObject {
            state_object: state_object.raw(),
        })?;
    for (index, subobject) in object.desc.subobjects.iter().enumerate() {
        match subobject {
            md::StateSubobject::GlobalRootSignature { root_signature } => {
                let root_signature = root_signature.ok_or_else(|| {
                    windows_error(format!(
                        "Direct3D 12 state object {} has a null global root signature",
                        state_object.raw()
                    ))
                })?;
                return Ok(Some(RootLocation::Reference {
                    owner: state_object,
                    root_signature,
                }));
            }
            md::StateSubobject::GlobalSerializedRootSignature { blob } => {
                return Ok(Some(RootLocation::Serialized {
                    owner: state_object,
                    subobject: index,
                    blob: blob.clone(),
                }));
            }
            _ => {}
        }
    }
    if let Some(base) = object.base
        && let Some(root) = find_global_root_signature(capture, base, depth + 1)?
    {
        return Ok(Some(root));
    }
    for subobject in &object.desc.subobjects {
        if let md::StateSubobject::ExistingCollection {
            collection: Some(collection),
            ..
        } = subobject
            && let Some(root) = find_global_root_signature(capture, *collection, depth + 1)?
        {
            return Ok(Some(root));
        }
    }
    Ok(None)
}

#[derive(Clone, Copy)]
enum PlanMode {
    Trace {
        scope: TraceScope,
        capacity: u32,
    },
    Counts,
    Messages {
        stage: TraceStage,
        site_base: u32,
        capacity: u32,
    },
    Access {
        capacity: u32,
    },
    OverdrawLog {
        width: u32,
        height: u32,
        capacity: u32,
        tag: u32,
    },
}

impl PlanMode {
    fn word(self) -> &'static str {
        match self {
            Self::Trace { .. } => "shader trace",
            Self::Counts => "shader instrumentation",
            Self::Messages { .. } => "shader messages",
            Self::Access { .. } => "dynamic access trace",
            Self::OverdrawLog { .. } => "overdraw",
        }
    }

    fn parameters(self) -> (Option<TraceScope>, u32) {
        match self {
            Self::Trace { scope, capacity } => (Some(scope), capacity),
            Self::Counts | Self::OverdrawLog { .. } => (None, 0),
            Self::Messages { capacity, .. } | Self::Access { capacity } => (None, capacity),
        }
    }

    fn error_prefix(self) -> &'static str {
        match self {
            Self::Trace { .. } => "Direct3D 12 shader trace instrumentation",
            Self::Counts => "Direct3D 12 shader instrumentation",
            Self::Messages { .. } => "Direct3D 12 shader messages instrumentation",
            Self::Access { .. } => "Direct3D 12 dynamic access instrumentation",
            Self::OverdrawLog { .. } => "Direct3D 12 overdraw instrumentation",
        }
    }
}

struct StateObjectTraceData {
    patches: BTreeMap<ObjectId, StateObjectPatch>,
    root_blob: Vec<u8>,
    root_node_mask: u32,
    root_parameter: u32,
    instrumented: TracedShader,
    static_access: Option<godray_shader::access::AccessSet>,
}

pub(super) struct StateObjectPatches {
    pub patches: BTreeMap<ObjectId, StateObjectPatch>,
    pub root_blob: Vec<u8>,
    pub root_node_mask: u32,
    pub root_parameter: u32,
}

pub(super) struct StateObjectStageContext {
    pub candidate: ExportCandidate,
    pub library: Vec<u8>,
    pub root_blob: Vec<u8>,
    pub root_node_mask: u32,
    pub root_parameter: u32,
    pub occupied_uav_slots: godray_shader::dxil::UavRanges,
    root_patch: (ObjectId, RootSignaturePatch),
}

pub(super) fn prepare_state_object_context(
    capture: &crate::d3d12::Capture,
    state_object: ObjectId,
    candidate: ExportCandidate,
    word: &'static str,
) -> Result<StateObjectStageContext, Error> {
    let library = capture
        .state_objects
        .get(&candidate.owner)
        .and_then(|object| object.desc.subobjects.get(candidate.subobject))
        .and_then(|subobject| match subobject {
            md::StateSubobject::DxilLibrary { library, .. } => Some(library.clone()),
            _ => None,
        })
        .ok_or_else(|| {
            windows_error(format!(
                "Direct3D 12 state object {} library subobject {} is missing",
                candidate.owner.raw(),
                candidate.subobject
            ))
        })?;
    let location = find_global_root_signature(capture, state_object, 0)?;
    let (root_blob, root_node_mask, root_patch) = match location {
        Some(RootLocation::Reference {
            owner,
            root_signature,
        }) => {
            let root = capture.root_signatures.get(&root_signature).ok_or(
                Error::MissingRootSignature {
                    root_signature: root_signature.raw(),
                },
            )?;
            let blob = root_signature::resolve_root_signature_blob(root).map_err(windows_error)?;
            (
                blob,
                root.node_mask,
                (owner, RootSignaturePatch::Reference { root_signature }),
            )
        }
        Some(RootLocation::Serialized {
            owner,
            subobject,
            blob,
        }) => (
            blob,
            0,
            (
                owner,
                RootSignaturePatch::Serialized {
                    subobject,
                    blob: Vec::new(),
                },
            ),
        ),
        None => {
            let embedded =
                root_signature::embedded_root_signature_blob(&library).ok_or_else(|| {
                    windows_error(format!(
                        "Direct3D 12 state object {} has no global root signature or shader-embedded root signature to extend for {word}",
                        state_object.raw()
                    ))
                })?;
            (
                embedded,
                0,
                (
                    candidate.owner,
                    RootSignaturePatch::AppendSerialized { blob: Vec::new() },
                ),
            )
        }
    };
    let (root_parameter, mut occupied_uav_slots) = inspect_root_signature(&root_blob)?;
    collect_local_root_uav_slots(capture, state_object, 0, &mut occupied_uav_slots)?;
    Ok(StateObjectStageContext {
        candidate,
        library,
        root_blob,
        root_node_mask,
        root_parameter,
        occupied_uav_slots,
        root_patch,
    })
}

pub(super) fn finalize_state_object_patches(
    context: &StateObjectStageContext,
    assembled_library: Vec<u8>,
    uav_slot: u32,
) -> Result<StateObjectPatches, Error> {
    let assembled = if root_signature::contains_root_signature(&assembled_library) {
        root_signature::strip_root_signature(&assembled_library).map_err(windows_error)?
    } else {
        assembled_library
    };
    let extended_blob = materialize_root_signature(&context.root_blob, uav_slot)?;
    let root_patch = match &context.root_patch {
        (owner, RootSignaturePatch::Serialized { subobject, .. }) => (
            *owner,
            RootSignaturePatch::Serialized {
                subobject: *subobject,
                blob: extended_blob.clone(),
            },
        ),
        (owner, RootSignaturePatch::AppendSerialized { .. }) => (
            *owner,
            RootSignaturePatch::AppendSerialized {
                blob: extended_blob.clone(),
            },
        ),
        (owner, patch) => (*owner, patch.clone()),
    };
    let mut patches: BTreeMap<ObjectId, StateObjectPatch> = BTreeMap::new();
    patches
        .entry(context.candidate.owner)
        .or_default()
        .libraries
        .push(LibraryPatch {
            subobject: context.candidate.subobject,
            bytes: assembled,
        });
    patches.entry(root_patch.0).or_default().root = Some(root_patch.1);
    Ok(StateObjectPatches {
        patches,
        root_blob: extended_blob,
        root_node_mask: context.root_node_mask,
        root_parameter: context.root_parameter,
    })
}

pub(super) fn generic_program_candidates(
    capture: &crate::d3d12::Capture,
    state_object: ObjectId,
    program_name: &str,
) -> Result<Vec<ExportCandidate>, Error> {
    let exports = resolve_generic_program_exports(capture, state_object, program_name)?;
    let mut cache = BTreeMap::new();
    let candidates = collect_exports(capture, state_object, 0, &mut cache)?;
    Ok(candidates
        .into_iter()
        .filter(|candidate| exports.contains(&candidate.export_name))
        .collect())
}

pub(super) fn find_generic_program_export(
    capture: &crate::d3d12::Capture,
    state_object: ObjectId,
    program_name: &str,
    stage: TraceStage,
) -> Result<Option<ExportCandidate>, Error> {
    let candidates = generic_program_candidates(capture, state_object, program_name)?;
    let matching: Vec<&ExportCandidate> = candidates
        .iter()
        .filter(|candidate| candidate.stage == stage)
        .collect();
    match matching.as_slice() {
        [] => Ok(None),
        [candidate] => Ok(Some((*candidate).clone())),
        _ => {
            let names = matching
                .iter()
                .map(|candidate| candidate.export_name.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            Err(windows_error(format!(
                "Direct3D 12 generic program {program_name:?} has multiple {} shader exports ({names})",
                stage.name()
            )))
        }
    }
}

fn find_work_graph(
    capture: &crate::d3d12::Capture,
    state_object: ObjectId,
    program_name: &str,
    depth: usize,
) -> Result<Option<Vec<md::WorkGraphNode>>, Error> {
    if depth > 16 {
        return Err(windows_error(format!(
            "Direct3D 12 state object {state_object} nests collections too deeply for shader trace",
            state_object = state_object.raw()
        )));
    }
    let object = capture
        .state_objects
        .get(&state_object)
        .ok_or(Error::MissingStateObject {
            state_object: state_object.raw(),
        })?;
    for subobject in &object.desc.subobjects {
        if let md::StateSubobject::WorkGraph {
            program_name: name,
            nodes,
            ..
        } = subobject
            && name == program_name
        {
            return Ok(Some(nodes.clone()));
        }
    }
    if let Some(base) = object.base
        && let Some(nodes) = find_work_graph(capture, base, program_name, depth + 1)?
    {
        return Ok(Some(nodes));
    }
    for subobject in &object.desc.subobjects {
        if let md::StateSubobject::ExistingCollection {
            collection: Some(collection),
            ..
        } = subobject
            && let Some(nodes) = find_work_graph(capture, *collection, program_name, depth + 1)?
        {
            return Ok(Some(nodes));
        }
    }
    Ok(None)
}

fn find_generic_program(
    capture: &crate::d3d12::Capture,
    state_object: ObjectId,
    program_name: &str,
    depth: usize,
) -> Result<Option<Vec<String>>, Error> {
    if depth > 16 {
        return Err(windows_error(format!(
            "Direct3D 12 state object {state_object} nests collections too deeply for shader trace",
            state_object = state_object.raw()
        )));
    }
    let object = capture
        .state_objects
        .get(&state_object)
        .ok_or(Error::MissingStateObject {
            state_object: state_object.raw(),
        })?;
    for subobject in &object.desc.subobjects {
        if let md::StateSubobject::GenericProgram {
            program_name: name,
            exports,
            ..
        } = subobject
            && name == program_name
        {
            return Ok(Some(exports.clone()));
        }
    }
    if let Some(base) = object.base
        && let Some(exports) = find_generic_program(capture, base, program_name, depth + 1)?
    {
        return Ok(Some(exports));
    }
    for subobject in &object.desc.subobjects {
        if let md::StateSubobject::ExistingCollection {
            collection: Some(collection),
            ..
        } = subobject
            && let Some(exports) =
                find_generic_program(capture, *collection, program_name, depth + 1)?
        {
            return Ok(Some(exports));
        }
    }
    Ok(None)
}

fn find_partial_graphics_program(
    capture: &crate::d3d12::Capture,
    state_object: ObjectId,
    program_name: &str,
    depth: usize,
) -> Result<Option<Vec<String>>, Error> {
    if depth > 16 {
        return Err(windows_error(format!(
            "Direct3D 12 state object {state_object} nests collections too deeply for shader trace",
            state_object = state_object.raw()
        )));
    }
    let object = capture
        .state_objects
        .get(&state_object)
        .ok_or(Error::MissingStateObject {
            state_object: state_object.raw(),
        })?;
    for subobject in &object.desc.subobjects {
        if let md::StateSubobject::PartialGraphicsProgram {
            program_name: name,
            exports,
            ..
        } = subobject
            && name == program_name
        {
            return Ok(Some(exports.clone()));
        }
    }
    if let Some(base) = object.base
        && let Some(exports) =
            find_partial_graphics_program(capture, base, program_name, depth + 1)?
    {
        return Ok(Some(exports));
    }
    for subobject in &object.desc.subobjects {
        if let md::StateSubobject::ExistingCollection {
            collection: Some(collection),
            ..
        } = subobject
            && let Some(exports) =
                find_partial_graphics_program(capture, *collection, program_name, depth + 1)?
        {
            return Ok(Some(exports));
        }
    }
    Ok(None)
}

fn resolve_generic_program_exports(
    capture: &crate::d3d12::Capture,
    state_object: ObjectId,
    program_name: &str,
) -> Result<std::collections::BTreeSet<String>, Error> {
    let raw = find_generic_program(capture, state_object, program_name, 0)?.ok_or_else(|| {
        windows_error(format!(
            "Direct3D 12 state object {} has no generic program {program_name:?}",
            state_object.raw()
        ))
    })?;
    let mut active = std::collections::BTreeSet::new();
    let mut resolved = std::collections::BTreeSet::new();
    for export in raw {
        resolve_program_export(
            capture,
            state_object,
            &export,
            0,
            &mut active,
            &mut resolved,
        )?;
    }
    if resolved.is_empty() {
        return Err(windows_error(format!(
            "Direct3D 12 generic program {program_name:?} has no shader exports"
        )));
    }
    Ok(resolved)
}

fn resolve_program_export(
    capture: &crate::d3d12::Capture,
    state_object: ObjectId,
    export: &str,
    depth: usize,
    active: &mut std::collections::BTreeSet<String>,
    resolved: &mut std::collections::BTreeSet<String>,
) -> Result<(), Error> {
    if depth > 16 {
        return Err(windows_error(format!(
            "Direct3D 12 generic program partial exports nest too deeply at {export:?}"
        )));
    }
    if !active.insert(export.to_owned()) {
        return Err(windows_error(format!(
            "Direct3D 12 generic program partial export cycle includes {export:?}"
        )));
    }
    if let Some(exports) = find_partial_graphics_program(capture, state_object, export, 0)? {
        if exports.is_empty() {
            return Err(windows_error(format!(
                "Direct3D 12 partial graphics program {export:?} has no shader exports"
            )));
        }
        for inner in exports {
            resolve_program_export(capture, state_object, &inner, depth + 1, active, resolved)?;
        }
    } else {
        resolved.insert(export.to_owned());
    }
    active.remove(export);
    Ok(())
}

fn select_named_export(
    context: &str,
    state_object: ObjectId,
    candidates: &[ExportCandidate],
    eligible: impl Fn(&ExportCandidate) -> bool,
    stage: TraceStage,
    export: Option<&str>,
) -> Result<Option<ExportCandidate>, Error> {
    if let Some(name) = export {
        let matching: Vec<&ExportCandidate> = candidates
            .iter()
            .filter(|candidate| eligible(candidate) && candidate.export_name == name)
            .collect();
        return match matching.as_slice() {
            [candidate] => {
                if candidate.stage != stage {
                    Err(windows_error(format!(
                        "Direct3D 12 {context} state object {} export {name:?} is a {} shader, not {}",
                        state_object.raw(),
                        candidate.stage.name(),
                        stage.name()
                    )))
                } else {
                    Ok(Some((*candidate).clone()))
                }
            }
            [] => Err(windows_error(format!(
                "Direct3D 12 {context} state object {} has no export {name:?}",
                state_object.raw()
            ))),
            _ => Err(windows_error(format!(
                "Direct3D 12 {context} state object {} exports {name:?} more than once",
                state_object.raw()
            ))),
        };
    }
    let matching: Vec<&ExportCandidate> = candidates
        .iter()
        .filter(|candidate| eligible(candidate) && candidate.stage == stage)
        .collect();
    match matching.as_slice() {
        [candidate] => Ok(Some((*candidate).clone())),
        [] => Ok(None),
        _ => {
            let names = matching
                .iter()
                .map(|candidate| candidate.export_name.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            Err(windows_error(format!(
                "Direct3D 12 {context} state object {} has multiple {} shader exports ({names}); pass --export NAME to select one",
                state_object.raw(),
                stage.name()
            )))
        }
    }
}

fn plan_work_graph_trace(
    capture: &crate::d3d12::Capture,
    event: u32,
    commands: &[&md::Command],
    index: usize,
    stage: TraceStage,
    export: Option<&str>,
    input: &md::DispatchGraphInput,
    mode: PlanMode,
) -> Result<Option<TracePlan>, Error> {
    if matches!(input, md::DispatchGraphInput::MlirProgram(_)) {
        return Err(windows_error(format!(
            "Direct3D 12 MLIR programs are compiled by the driver and cannot be instrumented for {}",
            mode.word()
        )));
    }
    if stage != TraceStage::Compute {
        return Err(windows_error(format!(
            "Direct3D 12 work graph {} supports only compute node shaders, not {}",
            mode.word(),
            stage.name()
        )));
    }
    let mut identifier = None;
    for command in &commands[..index] {
        match command {
            md::Command::SetProgram {
                program:
                    md::SetProgram::WorkGraph {
                        program_identifier, ..
                    },
            } => identifier = Some(*program_identifier),
            md::Command::SetProgram { .. } => identifier = None,
            md::Command::ClearState { .. } => identifier = None,
            _ => {}
        }
    }
    let identifier = identifier.ok_or_else(|| {
        windows_error(format!(
            "Direct3D 12 DispatchGraph {} requires SetProgram with a work graph program",
            mode.word()
        ))
    })?;
    let (state_object, program_name, captured_program_identifier) =
        find_captured_program(capture, &identifier)?;
    let object = capture
        .state_objects
        .get(&state_object)
        .ok_or(Error::MissingStateObject {
            state_object: state_object.raw(),
        })?;
    if object.desc.object_type != 4 {
        return Err(windows_error(format!(
            "Direct3D 12 work graph program {:?} requires an executable state object, got state object {}",
            program_name,
            state_object.raw()
        )));
    }
    let nodes = find_work_graph(capture, state_object, &program_name, 0)?.ok_or_else(|| {
        windows_error(format!(
            "Direct3D 12 state object {} has no work graph program {program_name:?}",
            state_object.raw()
        ))
    })?;
    let mut cache = BTreeMap::new();
    let candidates = collect_exports(capture, state_object, 0, &mut cache)?;
    let Some(candidate) = select_named_export(
        &format!("work graph {program_name:?}"),
        state_object,
        &candidates,
        |candidate| {
            nodes.is_empty()
                || nodes
                    .iter()
                    .any(|node| node.shader == candidate.export_name)
        },
        stage,
        export,
    )?
    else {
        return Ok(None);
    };
    let data = prepare_state_object_data(capture, state_object, &candidate, stage, mode)?;
    if captured_program_identifier.len() != 32 {
        return Err(windows_error(format!(
            "Direct3D 12 work graph program identifier has {} bytes, expected 32",
            captured_program_identifier.len()
        )));
    }
    let (scope, capacity) = mode.parameters();
    Ok(Some(TracePlan {
        event,
        stage,
        pipeline: state_object,
        scope,
        capacity,
        instrumented: data.instrumented,
        static_access: data.static_access,
        dxbc_access: None,
        target: TraceTarget::WorkGraph {
            state_object,
            program_name,
            captured_program_identifier,
            patches: data.patches,
            root_blob: data.root_blob,
            root_node_mask: data.root_node_mask,
            root_parameter: data.root_parameter,
        },
    }))
}

fn prepare_state_object_data(
    capture: &crate::d3d12::Capture,
    state_object: ObjectId,
    candidate: &ExportCandidate,
    stage: TraceStage,
    mode: PlanMode,
) -> Result<StateObjectTraceData, Error> {
    let context =
        prepare_state_object_context(capture, state_object, candidate.clone(), mode.word())?;
    let ir = super::dxc::disassemble_ir(&context.library).map_err(windows_error)?;
    let static_access = matches!(mode, PlanMode::Access { .. })
        .then(|| godray_shader::access::dxil_ir(&ir))
        .flatten();
    let (instrumented_ir, uav_slot, traced) = match mode {
        PlanMode::Trace { scope, capacity } => {
            let instrumented = godray_shader::dxil::trace::instrument_library_scope(
                &ir,
                &context.candidate.original_name,
                scope,
                capacity,
                &context.occupied_uav_slots,
                None,
            )
            .map_err(|error| windows_error(format!("{}: {error}", mode.error_prefix())))?;
            (
                instrumented.ir,
                instrumented.uav_slot,
                TracedShader {
                    bytecode: Vec::new(),
                    points: instrumented.points,
                    message_sites: Vec::new(),
                    uav_slot: instrumented.uav_slot,
                    buffer_bytes: instrumented.buffer_bytes,
                    counter_offset: Some(instrumented.counter_offset),
                    counts: None,
                    access_sites: 0,
                    access_unresolved: false,
                    zero_initialized: false,
                },
            )
        }
        PlanMode::Counts => {
            let instrumented = godray_shader::dxil::counts::instrument_library(
                &ir,
                &candidate.original_name,
                stage,
                &context.occupied_uav_slots,
            )
            .map_err(|error| windows_error(format!("{}: {error}", mode.error_prefix())))?;
            (
                instrumented.ir,
                instrumented.uav_slot,
                TracedShader {
                    bytecode: Vec::new(),
                    points: Vec::new(),
                    message_sites: Vec::new(),
                    uav_slot: instrumented.uav_slot,
                    buffer_bytes: instrumented.buffer_bytes,
                    counter_offset: None,
                    counts: Some(instrumented.plan),
                    access_sites: 0,
                    access_unresolved: false,
                    zero_initialized: true,
                },
            )
        }
        PlanMode::Messages {
            stage,
            site_base,
            capacity,
        } => {
            let Some(instrumented) = godray_shader::dxil::message::instrument_library(
                &ir,
                &context.candidate.original_name,
                stage,
                site_base,
                capacity,
                &context.occupied_uav_slots,
                None,
            )
            .map_err(|error| windows_error(format!("{}: {error}", mode.error_prefix())))?
            else {
                return Ok(StateObjectTraceData {
                    patches: BTreeMap::new(),
                    root_blob: context.root_blob,
                    root_node_mask: context.root_node_mask,
                    root_parameter: 0,
                    instrumented: TracedShader {
                        bytecode: Vec::new(),
                        points: Vec::new(),
                        message_sites: Vec::new(),
                        uav_slot: 0,
                        buffer_bytes: 0,
                        counter_offset: None,
                        counts: None,
                        access_sites: 0,
                        access_unresolved: false,
                        zero_initialized: false,
                    },
                    static_access,
                });
            };
            (
                instrumented.ir,
                instrumented.uav_slot,
                TracedShader {
                    bytecode: Vec::new(),
                    points: Vec::new(),
                    message_sites: instrumented.sites,
                    uav_slot: instrumented.uav_slot,
                    buffer_bytes: instrumented.buffer_bytes,
                    counter_offset: None,
                    counts: None,
                    access_sites: 0,
                    access_unresolved: false,
                    zero_initialized: true,
                },
            )
        }
        PlanMode::Access { capacity } => {
            let instrumented = godray_shader::dxil::access_trace::instrument_library(
                &ir,
                &context.candidate.original_name,
                stage,
                capacity,
                &context.occupied_uav_slots,
            )
            .map_err(|error| windows_error(format!("{}: {error}", mode.error_prefix())))?;
            if instrumented.sites == 0 {
                return Ok(StateObjectTraceData {
                    patches: BTreeMap::new(),
                    root_blob: context.root_blob,
                    root_node_mask: context.root_node_mask,
                    root_parameter: 0,
                    instrumented: TracedShader {
                        bytecode: Vec::new(),
                        points: Vec::new(),
                        message_sites: Vec::new(),
                        uav_slot: 0,
                        buffer_bytes: 0,
                        counter_offset: None,
                        counts: None,
                        access_sites: 0,
                        access_unresolved: instrumented.unresolved,
                        zero_initialized: false,
                    },
                    static_access,
                });
            }
            (
                instrumented.ir,
                instrumented.uav_slot,
                TracedShader {
                    bytecode: Vec::new(),
                    points: Vec::new(),
                    message_sites: Vec::new(),
                    uav_slot: instrumented.uav_slot,
                    buffer_bytes: instrumented.buffer_bytes,
                    counter_offset: None,
                    counts: None,
                    access_sites: instrumented.sites,
                    access_unresolved: instrumented.unresolved,
                    zero_initialized: true,
                },
            )
        }
        PlanMode::OverdrawLog {
            width,
            height,
            capacity,
            tag,
        } => {
            let instrumented = godray_shader::dxil::overdraw::instrument_log_library(
                &ir,
                &context.candidate.original_name,
                stage,
                width,
                height,
                &context.occupied_uav_slots,
                capacity,
                tag,
                None,
            )
            .map_err(|error| windows_error(format!("{}: {error}", mode.error_prefix())))?;
            (
                instrumented.ir,
                instrumented.uav_slot,
                TracedShader {
                    bytecode: Vec::new(),
                    points: Vec::new(),
                    message_sites: Vec::new(),
                    uav_slot: instrumented.uav_slot,
                    buffer_bytes: instrumented.buffer_bytes,
                    counter_offset: None,
                    counts: None,
                    access_sites: 0,
                    access_unresolved: false,
                    zero_initialized: true,
                },
            )
        }
    };
    let assembled = super::dxc::assemble_container(&instrumented_ir).map_err(windows_error)?;
    let finalized = finalize_state_object_patches(&context, assembled, uav_slot)?;
    Ok(StateObjectTraceData {
        patches: finalized.patches,
        root_blob: finalized.root_blob,
        root_node_mask: finalized.root_node_mask,
        root_parameter: finalized.root_parameter,
        instrumented: traced,
        static_access,
    })
}

fn plan_generic_program_trace(
    capture: &crate::d3d12::Capture,
    event: u32,
    state_object: ObjectId,
    program_name: &str,
    program_identifier: &md::ProgramIdentifier,
    stage: TraceStage,
    export: Option<&str>,
    mode: PlanMode,
) -> Result<Option<TracePlan>, Error> {
    let object = capture
        .state_objects
        .get(&state_object)
        .ok_or(Error::MissingStateObject {
            state_object: state_object.raw(),
        })?;
    if object.desc.object_type != 4 {
        return Err(windows_error(format!(
            "Direct3D 12 generic program {program_name:?} requires an executable state object, got state object {}",
            state_object.raw()
        )));
    }
    let (_, _, captured_program_identifier) = find_captured_program(capture, program_identifier)?;
    let candidates = generic_program_candidates(capture, state_object, program_name)?;
    let Some(candidate) = select_named_export(
        &format!("generic program {program_name:?}"),
        state_object,
        &candidates,
        |_| true,
        stage,
        export,
    )?
    else {
        return Ok(None);
    };
    let data = prepare_state_object_data(capture, state_object, &candidate, stage, mode)?;
    if captured_program_identifier.len() != 32 {
        return Err(windows_error(format!(
            "Direct3D 12 generic program identifier has {} bytes, expected 32",
            captured_program_identifier.len()
        )));
    }
    let (scope, capacity) = mode.parameters();
    Ok(Some(TracePlan {
        event,
        stage,
        pipeline: state_object,
        scope,
        capacity,
        instrumented: data.instrumented,
        static_access: data.static_access,
        dxbc_access: None,
        target: TraceTarget::GenericProgram {
            state_object,
            program_name: program_name.to_owned(),
            patches: data.patches,
            root_blob: data.root_blob,
            root_node_mask: data.root_node_mask,
            root_parameter: data.root_parameter,
        },
    }))
}

fn plan_instrumented(
    capture: &crate::d3d12::Capture,
    frame: u32,
    event: u32,
    stage: TraceStage,
    export: Option<&str>,
    mode: PlanMode,
) -> Result<TracePlan, Error> {
    let word = mode.word();
    if !supports_dxbc_stage(stage) && !supports_mesh_stage(stage) && !supports_ray_stage(stage) {
        return Err(windows_error(format!(
            "Direct3D 12 {word} supports only vertex, tessellation control, tessellation evaluation, geometry, fragment, compute, task, mesh and ray tracing stages, not {}",
            stage.name()
        )));
    }
    if let PlanMode::Trace { scope, .. } = mode
        && scope.stage() != stage
    {
        return Err(windows_error(
            "Direct3D 12 shader trace stage does not match its invocation",
        ));
    }
    let frame_entry = capture.check_replayable(frame)?;
    if event == 0 {
        return Err(windows_error(format!(
            "Direct3D 12 {word} event ids start at 1"
        )));
    }
    let commands: Vec<&md::Command> = frame_entry.commands().collect();
    let index = usize::try_from(event - 1)
        .ok()
        .filter(|index| *index < commands.len())
        .ok_or_else(|| windows_error(format!("Direct3D 12 frame {frame} has no event {event}")))?;
    let command = commands[index];
    if let md::Command::DispatchGraph { input } = command {
        return plan_work_graph_trace(
            capture,
            event,
            commands.as_slice(),
            index,
            stage,
            export,
            input,
            mode,
        )
        .and_then(|plan| {
            plan.ok_or_else(|| {
                windows_error(format!(
                    "Direct3D 12 work graph has no {} shader export to run {word}",
                    stage.name()
                ))
            })
        });
    }
    if supports_ray_stage(stage) {
        let md::Command::DispatchRays { desc } = command else {
            return Err(windows_error(format!(
                "Direct3D 12 ray tracing {word} requires a DispatchRays event, but event {event} is not DispatchRays"
            )));
        };
        return plan_raytracing_trace(
            capture,
            frame,
            event,
            commands.as_slice(),
            index,
            stage,
            export,
            desc,
            mode,
        );
    }
    if stage == TraceStage::Compute {
        if !matches!(
            command,
            md::Command::Dispatch { .. } | md::Command::ExecuteIndirect { .. }
        ) {
            return Err(windows_error(format!(
                "Direct3D 12 compute {word} requires a dispatch event, but event {event} is not a dispatch"
            )));
        }
    } else if supports_mesh_stage(stage) {
        if !matches!(
            command,
            md::Command::DispatchMesh { .. } | md::Command::ExecuteIndirect { .. }
        ) {
            return Err(windows_error(format!(
                "Direct3D 12 {} {word} requires a DispatchMesh event, but event {event} is not a mesh dispatch",
                stage.name()
            )));
        }
    } else if supports_dxbc_stage(stage)
        && !matches!(
            command,
            md::Command::DrawInstanced { .. }
                | md::Command::DrawIndexedInstanced { .. }
                | md::Command::ExecuteIndirect { .. }
        )
    {
        return Err(windows_error(format!(
            "Direct3D 12 {} {word} requires a draw event, but event {event} is not a draw",
            stage.name()
        )));
    }
    let (pipeline, root_signature) = match scan_binding_mode(
        capture, &commands, index, stage, word,
    )? {
        ShaderBinding::GenericProgram {
            state_object,
            program_name,
            program_identifier,
        } => {
            return plan_generic_program_trace(
                    capture,
                    event,
                    state_object,
                    &program_name,
                    &program_identifier,
                    stage,
                    export,
                    mode,
                )
                .and_then(|plan| {
                    plan.ok_or_else(|| {
                        windows_error(format!(
                            "Direct3D 12 generic program {program_name:?} has no {} shader export to run {} {word}",
                            stage.name(),
                            stage.name()
                        ))
                    })
                });
        }
        ShaderBinding::Pipeline {
            pipeline,
            root_signature,
        } => (pipeline, root_signature),
    };
    if export.is_some() {
        return Err(windows_error(
            "--export requires a Direct3D 12 state object or work graph event",
        ));
    }
    let pipeline_desc = capture
        .pipelines
        .get(&pipeline)
        .ok_or(Error::MissingPipeline {
            pipeline: pipeline.raw(),
        })?;
    let synthesize_empty = stage == TraceStage::Fragment
        && matches!(mode, PlanMode::OverdrawLog { .. })
        && missing_fragment_shader(pipeline_desc);
    let bytecode = if synthesize_empty {
        Vec::new()
    } else {
        pipeline_bytecode(pipeline, stage, pipeline_desc, word)?
    };
    let position_row = (stage == TraceStage::Fragment)
        .then(|| preceding_position_row(pipeline_desc))
        .flatten();
    let root = capture
        .root_signatures
        .get(&root_signature)
        .ok_or(Error::MissingRootSignature {
            root_signature: root_signature.raw(),
        })?;
    let root_blob = root_signature::resolve_root_signature_blob(root).map_err(windows_error)?;
    let (root_parameter, occupied) = inspect_root_signature(&root_blob)?;
    let lines = if bytecode.is_empty() {
        None
    } else {
        crate::debug::shader_lines(&capture.path, &capture.debug_files, &bytecode)
    };
    let (instrumented, dxbc_access) = if matches!(mode, PlanMode::Access { .. })
        && !godray_shader::dxil::is_dxil_container(&bytecode)
    {
        let instrumented =
            godray_shader::dxbc::access_trace::instrument_reserved(&bytecode, occupied.mask64())
                .map_err(|error| windows_error(format!("{}: {error}", mode.error_prefix())))?;
        let traced = TracedShader {
            bytecode: instrumented.bytecode,
            points: Vec::new(),
            message_sites: Vec::new(),
            uav_slot: instrumented.uav_slot,
            buffer_bytes: u64::from(instrumented.buffer_bytes),
            counter_offset: None,
            counts: None,
            access_sites: instrumented.sites.len(),
            access_unresolved: instrumented.unresolved,
            zero_initialized: true,
        };
        (traced, Some(instrumented.sites))
    } else {
        (
            instrument_pipeline_shader(
                stage,
                &bytecode,
                &occupied,
                mode,
                lines.as_ref(),
                position_row,
            )?,
            None,
        )
    };
    let static_access = matches!(mode, PlanMode::Access { .. })
        .then(|| super::shader_access(&bytecode))
        .flatten();
    let (scope, capacity) = mode.parameters();
    Ok(TracePlan {
        event,
        stage,
        pipeline,
        scope,
        capacity,
        instrumented,
        static_access,
        dxbc_access,
        target: TraceTarget::Pipeline {
            pipeline,
            root_signature,
            root_parameter,
        },
    })
}

fn instrument_pipeline_shader(
    stage: TraceStage,
    bytecode: &[u8],
    occupied: &godray_shader::dxil::UavRanges,
    mode: PlanMode,
    lines: Option<&godray_shader::dxbc::spdb::LineTable>,
    position_row: Option<u32>,
) -> Result<TracedShader, Error> {
    if bytecode.is_empty() {
        let PlanMode::OverdrawLog {
            width,
            height,
            capacity,
            tag,
        } = mode
        else {
            return Err(windows_error(format!(
                "Direct3D 12 {} shader is missing",
                stage.name()
            )));
        };
        if stage != TraceStage::Fragment {
            return Err(windows_error(format!(
                "{}: overdraw requires a pixel shader",
                mode.error_prefix()
            )));
        }
        let instrumented = godray_shader::dxil::overdraw::instrument_log_empty(
            width,
            height,
            occupied,
            capacity,
            tag,
            position_row,
        )
        .map_err(|error| windows_error(format!("{}: {error}", mode.error_prefix())))?;
        let assembled = super::dxc::assemble_container(&instrumented.ir).map_err(windows_error)?;
        return Ok(TracedShader {
            bytecode: assembled,
            points: Vec::new(),
            message_sites: Vec::new(),
            uav_slot: instrumented.uav_slot,
            buffer_bytes: instrumented.buffer_bytes,
            counter_offset: None,
            counts: None,
            access_sites: 0,
            access_unresolved: false,
            zero_initialized: true,
        });
    }
    if godray_shader::dxil::is_dxil_container(bytecode) {
        let ir = super::dxc::disassemble_ir(bytecode).map_err(windows_error)?;
        match mode {
            PlanMode::Trace { scope, capacity } => {
                let instrumented = godray_shader::dxil::trace::instrument_scope(
                    &ir,
                    scope,
                    capacity,
                    occupied,
                    position_row,
                )
                .map_err(|error| windows_error(format!("{}: {error}", mode.error_prefix())))?;
                let assembled =
                    super::dxc::assemble_container(&instrumented.ir).map_err(windows_error)?;
                Ok(TracedShader {
                    bytecode: assembled,
                    points: instrumented.points,
                    message_sites: Vec::new(),
                    uav_slot: instrumented.uav_slot,
                    buffer_bytes: instrumented.buffer_bytes,
                    counter_offset: Some(instrumented.counter_offset),
                    counts: None,
                    access_sites: 0,
                    access_unresolved: false,
                    zero_initialized: false,
                })
            }
            PlanMode::Counts => {
                let instrumented = godray_shader::dxil::counts::instrument(&ir, occupied)
                    .map_err(|error| windows_error(format!("{}: {error}", mode.error_prefix())))?;
                let assembled =
                    super::dxc::assemble_container(&instrumented.ir).map_err(windows_error)?;
                Ok(TracedShader {
                    bytecode: assembled,
                    points: Vec::new(),
                    message_sites: Vec::new(),
                    uav_slot: instrumented.uav_slot,
                    buffer_bytes: instrumented.buffer_bytes,
                    counter_offset: None,
                    counts: Some(instrumented.plan),
                    access_sites: 0,
                    access_unresolved: false,
                    zero_initialized: true,
                })
            }
            PlanMode::Messages {
                stage,
                site_base,
                capacity,
            } => {
                let Some(instrumented) = godray_shader::dxil::message::instrument(
                    &ir,
                    stage,
                    site_base,
                    capacity,
                    occupied,
                    position_row,
                )
                .map_err(|error| windows_error(format!("{}: {error}", mode.error_prefix())))?
                else {
                    return Ok(TracedShader {
                        bytecode: bytecode.to_vec(),
                        points: Vec::new(),
                        message_sites: Vec::new(),
                        uav_slot: 0,
                        buffer_bytes: 0,
                        counter_offset: None,
                        counts: None,
                        access_sites: 0,
                        access_unresolved: false,
                        zero_initialized: false,
                    });
                };
                let assembled =
                    super::dxc::assemble_container(&instrumented.ir).map_err(windows_error)?;
                Ok(TracedShader {
                    bytecode: assembled,
                    points: Vec::new(),
                    message_sites: instrumented.sites,
                    uav_slot: instrumented.uav_slot,
                    buffer_bytes: instrumented.buffer_bytes,
                    counter_offset: None,
                    counts: None,
                    access_sites: 0,
                    access_unresolved: false,
                    zero_initialized: true,
                })
            }
            PlanMode::OverdrawLog {
                width,
                height,
                capacity,
                tag,
            } => {
                if stage != TraceStage::Fragment {
                    return Err(windows_error(format!(
                        "{}: overdraw requires a pixel shader",
                        mode.error_prefix()
                    )));
                }
                let instrumented = godray_shader::dxil::overdraw::instrument_log(
                    &ir,
                    width,
                    height,
                    occupied,
                    capacity,
                    tag,
                    position_row,
                )
                .map_err(|error| windows_error(format!("{}: {error}", mode.error_prefix())))?;
                let assembled =
                    super::dxc::assemble_container(&instrumented.ir).map_err(windows_error)?;
                Ok(TracedShader {
                    bytecode: assembled,
                    points: Vec::new(),
                    message_sites: Vec::new(),
                    uav_slot: instrumented.uav_slot,
                    buffer_bytes: instrumented.buffer_bytes,
                    counter_offset: None,
                    counts: None,
                    access_sites: 0,
                    access_unresolved: false,
                    zero_initialized: true,
                })
            }
            PlanMode::Access { capacity } => {
                let instrumented = godray_shader::dxil::access_trace::instrument(
                    &ir, stage, capacity, occupied,
                )
                .map_err(|error| windows_error(format!("{}: {error}", mode.error_prefix())))?;
                if instrumented.sites == 0 {
                    return Ok(TracedShader {
                        bytecode: bytecode.to_vec(),
                        points: Vec::new(),
                        message_sites: Vec::new(),
                        uav_slot: 0,
                        buffer_bytes: 0,
                        counter_offset: None,
                        counts: None,
                        access_sites: 0,
                        access_unresolved: instrumented.unresolved,
                        zero_initialized: false,
                    });
                }
                let assembled =
                    super::dxc::assemble_container(&instrumented.ir).map_err(windows_error)?;
                Ok(TracedShader {
                    bytecode: assembled,
                    points: Vec::new(),
                    message_sites: Vec::new(),
                    uav_slot: instrumented.uav_slot,
                    buffer_bytes: instrumented.buffer_bytes,
                    counter_offset: None,
                    counts: None,
                    access_sites: instrumented.sites,
                    access_unresolved: instrumented.unresolved,
                    zero_initialized: true,
                })
            }
        }
    } else {
        let occupied = occupied.mask64();
        match mode {
            PlanMode::Trace { scope, capacity } => {
                let instrumented = dxbc_trace::instrument_reserved_scope_with_lines(
                    bytecode, scope, capacity, occupied, lines,
                )
                .map_err(|error| windows_error(format!("{}: {error}", mode.error_prefix())))?;
                Ok(TracedShader {
                    bytecode: instrumented.bytecode,
                    points: instrumented.points,
                    message_sites: Vec::new(),
                    uav_slot: instrumented.uav_slot,
                    buffer_bytes: instrumented.buffer_bytes,
                    counter_offset: instrumented.counter_offset,
                    counts: None,
                    access_sites: 0,
                    access_unresolved: false,
                    zero_initialized: false,
                })
            }
            PlanMode::Counts => {
                let instrumented = godray_shader::dxbc::counts::instrument_reserved_with_lines(
                    bytecode, occupied, lines,
                )
                .map_err(|error| windows_error(format!("{}: {error}", mode.error_prefix())))?;
                let buffer_bytes = instrumented.plan.buffer_bytes();
                Ok(TracedShader {
                    bytecode: instrumented.bytecode,
                    points: Vec::new(),
                    message_sites: Vec::new(),
                    uav_slot: instrumented.uav_slot,
                    buffer_bytes,
                    counter_offset: None,
                    counts: Some(instrumented.plan),
                    access_sites: 0,
                    access_unresolved: false,
                    zero_initialized: true,
                })
            }
            PlanMode::Messages {
                stage,
                site_base,
                capacity,
            } => {
                let instrumented = godray_shader::dxbc::message::instrument_reserved_with_lines(
                    bytecode,
                    stage.shader_stage(),
                    site_base,
                    capacity,
                    occupied,
                    lines,
                )
                .map_err(|error| windows_error(format!("{}: {error}", mode.error_prefix())))?;
                let Some(instrumented) = instrumented else {
                    return Ok(TracedShader {
                        bytecode: bytecode.to_vec(),
                        points: Vec::new(),
                        message_sites: Vec::new(),
                        uav_slot: 0,
                        buffer_bytes: 0,
                        counter_offset: None,
                        counts: None,
                        access_sites: 0,
                        access_unresolved: false,
                        zero_initialized: false,
                    });
                };
                Ok(TracedShader {
                    bytecode: instrumented.bytecode,
                    points: Vec::new(),
                    message_sites: instrumented.sites,
                    uav_slot: instrumented.uav_slot,
                    buffer_bytes: u64::from(MESSAGE_HEADER_BYTES)
                        + u64::from(capacity) * u64::from(MESSAGE_RECORD_BYTES),
                    counter_offset: None,
                    counts: None,
                    access_sites: 0,
                    access_unresolved: false,
                    zero_initialized: true,
                })
            }
            PlanMode::OverdrawLog {
                width,
                height,
                capacity,
                tag,
            } => {
                if stage != TraceStage::Fragment {
                    return Err(windows_error(format!(
                        "{}: overdraw requires a pixel shader",
                        mode.error_prefix()
                    )));
                }
                let instrumented = godray_shader::dxbc::overdraw::instrument_log(
                    bytecode, width, height, occupied, capacity, tag,
                )
                .map_err(|error| windows_error(format!("{}: {error}", mode.error_prefix())))?;
                Ok(TracedShader {
                    bytecode: instrumented.bytecode,
                    points: Vec::new(),
                    message_sites: Vec::new(),
                    uav_slot: instrumented.uav_slot,
                    buffer_bytes: instrumented.buffer_bytes,
                    counter_offset: None,
                    counts: None,
                    access_sites: 0,
                    access_unresolved: false,
                    zero_initialized: true,
                })
            }
            PlanMode::Access { .. } => Err(windows_error(
                "Direct3D 12 dynamic access tracing requires DXIL shader bytecode",
            )),
        }
    }
}

pub(super) fn plan_trace_scope(
    capture: &crate::d3d12::Capture,
    frame: u32,
    event: u32,
    stage: TraceStage,
    scope: TraceScope,
    export: Option<&str>,
    capacity: u32,
) -> Result<TracePlan, Error> {
    plan_instrumented(
        capture,
        frame,
        event,
        stage,
        export,
        PlanMode::Trace { scope, capacity },
    )
}

pub(super) fn plan_counts(
    capture: &crate::d3d12::Capture,
    frame: u32,
    event: u32,
    stage: TraceStage,
    export: Option<&str>,
) -> Result<TracePlan, Error> {
    plan_instrumented(capture, frame, event, stage, export, PlanMode::Counts)
}

pub(super) fn plan_overdraw(
    capture: &crate::d3d12::Capture,
    frame: u32,
    event: u32,
    width: u32,
    height: u32,
) -> Result<TracePlan, Error> {
    validate_overdraw_buffer(width, height)?;
    let capacity = godray_shader::overdraw::log_capacity();
    plan_instrumented(
        capture,
        frame,
        event,
        TraceStage::Fragment,
        None,
        PlanMode::OverdrawLog {
            width,
            height,
            capacity,
            tag: event,
        },
    )
}

pub(super) fn plan_overdraw_many(
    capture: &crate::d3d12::Capture,
    frame: u32,
    requests: &[(u32, u32, u32)],
) -> Result<Vec<Result<TracePlan, Error>>, Error> {
    let frame_entry = capture.check_replayable(frame)?;
    let command_count = frame_entry.commands().count();
    let plan_one = |event: u32, width: u32, height: u32| -> Result<TracePlan, Error> {
        if event == 0 {
            return Err(windows_error("Direct3D 12 overdraw event ids start at 1"));
        }
        if usize::try_from(event).map_or(true, |index| index > command_count) {
            return Err(windows_error(format!(
                "Direct3D 12 frame {frame} has no event {event}"
            )));
        }
        plan_overdraw(capture, frame, event, width, height)
    };
    let workers = std::thread::available_parallelism()
        .map(std::num::NonZero::get)
        .unwrap_or(1)
        .min(requests.len())
        .max(1);
    if workers == 1 {
        return Ok(requests
            .iter()
            .map(|&(event, width, height)| plan_one(event, width, height))
            .collect());
    }
    let next = std::sync::atomic::AtomicUsize::new(0);
    let slots: Vec<std::sync::Mutex<Option<Result<TracePlan, Error>>>> = requests
        .iter()
        .map(|_| std::sync::Mutex::new(None))
        .collect();
    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| {
                loop {
                    let index = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let Some(&(event, width, height)) = requests.get(index) else {
                        break;
                    };
                    let result = plan_one(event, width, height);
                    *slots[index].lock().expect("overdraw plan slot lock") = Some(result);
                }
            });
        }
    });
    Ok(slots
        .into_iter()
        .map(|slot| {
            slot.into_inner()
                .expect("overdraw plan slot lock")
                .expect("overdraw plan slot filled")
        })
        .collect())
}

fn validate_overdraw_buffer(width: u32, height: u32) -> Result<(), Error> {
    godray_shader::overdraw::buffer_bytes(width, height)
        .map(|_| ())
        .map_err(|error| windows_error(format!("Direct3D 12 overdraw buffer: {error}")))
}

pub(super) struct AccessTarget {
    pub stage: TraceStage,
    pub export: Option<String>,
}

pub(super) struct AccessPlan {
    pub trace: Option<TracePlan>,
    pub unresolved: bool,
    pub static_access: Option<godray_shader::access::AccessSet>,
}

fn pipeline_event_stages(command: &md::Command) -> Vec<TraceStage> {
    match command {
        md::Command::DrawInstanced { .. } | md::Command::DrawIndexedInstanced { .. } => vec![
            TraceStage::Vertex,
            TraceStage::TessellationControl,
            TraceStage::TessellationEvaluation,
            TraceStage::Geometry,
            TraceStage::Fragment,
        ],
        md::Command::Dispatch { .. } => vec![TraceStage::Compute],
        md::Command::DispatchMesh { .. } => vec![TraceStage::Task, TraceStage::Mesh],
        md::Command::ExecuteIndirect { .. } => vec![
            TraceStage::Vertex,
            TraceStage::TessellationControl,
            TraceStage::TessellationEvaluation,
            TraceStage::Geometry,
            TraceStage::Fragment,
            TraceStage::Compute,
        ],
        _ => Vec::new(),
    }
}

fn ray_record_export(record: &[u8], identifiers: &BTreeMap<Vec<u8>, String>) -> Option<String> {
    identifiers.get(record.get(..32)?).cloned()
}

fn ray_table_exports(
    capture: &crate::d3d12::Capture,
    frame: u32,
    table: &md::BufferRangeStride,
    identifiers: &BTreeMap<Vec<u8>, String>,
    used: &mut BTreeSet<String>,
) {
    let Some(content) = capture
        .content(
            frame,
            table.address.resource,
            godray_model::ContentStage::End,
        )
        .or_else(|| {
            capture.content(
                frame,
                table.address.resource,
                godray_model::ContentStage::Start,
            )
        })
    else {
        return;
    };
    let Ok(base) = usize::try_from(table.address.offset) else {
        return;
    };
    let Ok(stride) = usize::try_from(table.stride) else {
        return;
    };
    let Ok(size) = usize::try_from(table.size) else {
        return;
    };
    if stride < 32 || size < stride {
        return;
    }
    for index in 0..size / stride {
        let Some(start) = base.checked_add(index * stride) else {
            break;
        };
        let Some(record) = content.get(start..start.saturating_add(stride)) else {
            break;
        };
        if let Some(export) = ray_record_export(record, identifiers) {
            used.insert(export);
        }
    }
}

fn ray_used_exports(
    capture: &crate::d3d12::Capture,
    frame: u32,
    state_object: ObjectId,
    desc: &md::DispatchRaysDesc,
) -> Result<BTreeSet<String>, Error> {
    let identifiers: BTreeMap<Vec<u8>, String> = capture
        .state_object_identifiers
        .iter()
        .filter(|((owner, kind, _), _)| {
            *owner == state_object && *kind == md::IdentifierKind::Shader
        })
        .map(|((_, _, name), data)| (data.clone(), name.clone()))
        .collect();
    let mut records = BTreeSet::new();
    if let Some(range) = &desc.ray_generation
        && let Some(content) = capture
            .content(
                frame,
                range.address.resource,
                godray_model::ContentStage::End,
            )
            .or_else(|| {
                capture.content(
                    frame,
                    range.address.resource,
                    godray_model::ContentStage::Start,
                )
            })
        && let Ok(offset) = usize::try_from(range.address.offset)
        && let Some(record) = content.get(offset..offset.saturating_add(32))
        && let Some(export) = ray_record_export(record, &identifiers)
    {
        records.insert(export);
    }
    for table in [&desc.miss, &desc.hit_group, &desc.callable]
        .into_iter()
        .flatten()
    {
        ray_table_exports(capture, frame, table, &identifiers, &mut records);
    }
    let mut used = BTreeSet::new();
    for export in records {
        used.insert(export.clone());
        if let Some(hit_group) = find_hit_group(capture, state_object, &export, 0)? {
            for member in [
                hit_group.closest_hit,
                hit_group.any_hit,
                hit_group.intersection,
            ]
            .into_iter()
            .flatten()
            {
                used.insert(member);
            }
        }
    }
    Ok(used)
}

fn ray_access_targets(
    capture: &crate::d3d12::Capture,
    frame: u32,
    commands: &[&md::Command],
    index: usize,
    desc: &md::DispatchRaysDesc,
) -> Result<Vec<AccessTarget>, Error> {
    let state_object = scan_state_object(capture, commands, index, "dynamic access trace")?;
    let object = capture
        .state_objects
        .get(&state_object)
        .ok_or(Error::MissingStateObject {
            state_object: state_object.raw(),
        })?;
    if object.desc.object_type != 3 {
        return Err(windows_error(format!(
            "Direct3D 12 DispatchRays requires a raytracing pipeline state object, got state object {}",
            state_object.raw()
        )));
    }
    let mut cache = BTreeMap::new();
    let candidates = collect_exports(capture, state_object, 0, &mut cache)?;
    let used = ray_used_exports(capture, frame, state_object, desc)?;
    let mut seen = BTreeSet::new();
    let mut targets = Vec::new();
    for candidate in candidates {
        if !supports_ray_stage(candidate.stage) || !seen.insert(candidate.export_name.clone()) {
            continue;
        }
        if !used.is_empty()
            && !used.contains(&candidate.export_name)
            && !used.contains(&candidate.original_name)
        {
            continue;
        }
        targets.push(AccessTarget {
            stage: candidate.stage,
            export: Some(candidate.export_name),
        });
    }
    Ok(targets)
}

fn work_graph_access_targets(
    capture: &crate::d3d12::Capture,
    commands: &[&md::Command],
    index: usize,
) -> Result<Vec<AccessTarget>, Error> {
    let mut identifier = None;
    for command in &commands[..index] {
        match command {
            md::Command::SetProgram {
                program:
                    md::SetProgram::WorkGraph {
                        program_identifier, ..
                    },
            } => identifier = Some(*program_identifier),
            md::Command::SetProgram { .. } | md::Command::ClearState { .. } => identifier = None,
            _ => {}
        }
    }
    let Some(identifier) = identifier else {
        return Ok(Vec::new());
    };
    let (state_object, program_name, _) = find_captured_program(capture, &identifier)?;
    let object = capture
        .state_objects
        .get(&state_object)
        .ok_or(Error::MissingStateObject {
            state_object: state_object.raw(),
        })?;
    if object.desc.object_type != 4 {
        return Err(windows_error(format!(
            "Direct3D 12 work graph program {program_name:?} requires an executable state object, got state object {}",
            state_object.raw()
        )));
    }
    let nodes = find_work_graph(capture, state_object, &program_name, 0)?.ok_or_else(|| {
        windows_error(format!(
            "Direct3D 12 state object {} has no work graph program {program_name:?}",
            state_object.raw()
        ))
    })?;
    let wanted: BTreeSet<&str> = nodes
        .iter()
        .filter(|node| !node.shader.is_empty())
        .map(|node| node.shader.as_str())
        .collect();
    let mut cache = BTreeMap::new();
    let candidates = collect_exports(capture, state_object, 0, &mut cache)?;
    let mut seen = BTreeSet::new();
    let mut targets = Vec::new();
    for candidate in candidates {
        if candidate.stage != TraceStage::Compute || !seen.insert(candidate.export_name.clone()) {
            continue;
        }
        if !wanted.is_empty()
            && !wanted.contains(candidate.export_name.as_str())
            && !wanted.contains(candidate.original_name.as_str())
        {
            continue;
        }
        targets.push(AccessTarget {
            stage: TraceStage::Compute,
            export: Some(candidate.export_name),
        });
    }
    Ok(targets)
}

pub(super) fn access_targets(
    capture: &crate::d3d12::Capture,
    frame: u32,
    event: u32,
) -> Result<Vec<AccessTarget>, Error> {
    let frame_entry = capture.check_replayable(frame)?;
    if event == 0 {
        return Err(windows_error(
            "Direct3D 12 dynamic access trace event ids start at 1",
        ));
    }
    let commands: Vec<&md::Command> = frame_entry.commands().collect();
    let index = usize::try_from(event - 1)
        .ok()
        .filter(|index| *index < commands.len())
        .ok_or_else(|| windows_error(format!("Direct3D 12 frame {frame} has no event {event}")))?;
    match commands[index] {
        md::Command::DispatchRays { desc } => {
            ray_access_targets(capture, frame, &commands, index, desc)
        }
        md::Command::DispatchGraph { input } => {
            if matches!(input, md::DispatchGraphInput::MlirProgram(_)) {
                Ok(Vec::new())
            } else {
                work_graph_access_targets(capture, &commands, index)
            }
        }
        command => {
            let stages = pipeline_event_stages(command);
            if stages.is_empty() {
                return Ok(Vec::new());
            }
            let mut pipeline = None;
            let mut state_object = None;
            let mut program = None;
            for command in &commands[..index] {
                match command {
                    md::Command::SetPipelineState { pipeline: value } => {
                        pipeline = *value;
                        state_object = None;
                        program = None;
                    }
                    md::Command::SetStateObject {
                        state_object: value,
                    } => {
                        pipeline = None;
                        state_object = *value;
                        program = None;
                    }
                    md::Command::SetProgram { program: value } => {
                        program = Some(value.clone());
                    }
                    md::Command::ClearState { pipeline: value } => {
                        pipeline = *value;
                        state_object = None;
                        program = None;
                    }
                    _ => {}
                }
            }
            if let Some(md::SetProgram::GenericPipeline { program_identifier }) = program {
                let (state_object, program_name, _) =
                    find_captured_program(capture, &program_identifier)?;
                let candidates = generic_program_candidates(capture, state_object, &program_name)?;
                let mut seen = BTreeSet::new();
                let mut targets = Vec::new();
                for candidate in candidates {
                    if !stages.contains(&candidate.stage)
                        || !seen.insert(candidate.export_name.clone())
                    {
                        continue;
                    }
                    targets.push(AccessTarget {
                        stage: candidate.stage,
                        export: Some(candidate.export_name),
                    });
                }
                return Ok(targets);
            }
            if state_object.is_some() {
                return Ok(Vec::new());
            }
            let Some(pipeline) = pipeline else {
                return Ok(Vec::new());
            };
            let pipeline_desc = capture
                .pipelines
                .get(&pipeline)
                .ok_or(Error::MissingPipeline {
                    pipeline: pipeline.raw(),
                })?;
            let mut targets = Vec::new();
            for stage in stages {
                let bytecode = match pipeline_desc {
                    md::PipelineDesc::Graphics(graphics) if is_graphics_stage(stage) => {
                        graphics_stage_shader(graphics, stage)
                    }
                    md::PipelineDesc::Compute(compute) if stage == TraceStage::Compute => {
                        &compute.cs
                    }
                    md::PipelineDesc::Stream(stream) => {
                        let Some(bytecode) = stream_stage_shader(stream, stage) else {
                            continue;
                        };
                        bytecode
                    }
                    _ => continue,
                };
                if !bytecode.is_empty() {
                    targets.push(AccessTarget {
                        stage,
                        export: None,
                    });
                }
            }
            Ok(targets)
        }
    }
}

pub(super) fn plan_access(
    capture: &crate::d3d12::Capture,
    frame: u32,
    event: u32,
    target: &AccessTarget,
    capacity: u32,
) -> Result<AccessPlan, Error> {
    if capacity == 0 || capacity > godray_shader::access_trace::MAX_CAPACITY {
        return Err(windows_error(format!(
            "shader access trace capacity {capacity} is outside 1..={}",
            godray_shader::access_trace::MAX_CAPACITY
        )));
    }
    let mut plan = plan_instrumented(
        capture,
        frame,
        event,
        target.stage,
        target.export.as_deref(),
        PlanMode::Access { capacity },
    )?;
    let unresolved = plan.instrumented.access_unresolved
        || (plan.instrumented.access_sites == 0
            && plan.static_access.as_ref().is_some_and(|access| {
                !access.reads.is_empty()
                    || !access.writes.is_empty()
                    || !access.read_ranges.is_empty()
                    || !access.write_ranges.is_empty()
            }));
    let static_access = plan.static_access.take();
    let trace = (plan.instrumented.access_sites > 0 && !unresolved).then_some(plan);
    Ok(AccessPlan {
        trace,
        unresolved,
        static_access,
    })
}

pub(super) struct MessagePlan {
    pub pipeline: ObjectId,
    pub trace: Option<TracePlan>,
}

pub(super) struct RaytracingMessageTarget {
    pub stage: TraceStage,
    pub export: String,
}

struct HitGroupShaders {
    closest_hit: Option<String>,
    any_hit: Option<String>,
    intersection: Option<String>,
}

fn find_hit_group(
    capture: &crate::d3d12::Capture,
    state_object: ObjectId,
    name: &str,
    depth: usize,
) -> Result<Option<HitGroupShaders>, Error> {
    if depth > 16 {
        return Err(windows_error(format!(
            "Direct3D 12 state object {state_object} nests collections too deeply for shader messages",
            state_object = state_object.raw()
        )));
    }
    let object = capture
        .state_objects
        .get(&state_object)
        .ok_or(Error::MissingStateObject {
            state_object: state_object.raw(),
        })?;
    for subobject in &object.desc.subobjects {
        if let md::StateSubobject::HitGroup {
            export_name,
            closest_hit,
            any_hit,
            intersection,
            ..
        } = subobject
            && export_name == name
        {
            return Ok(Some(HitGroupShaders {
                closest_hit: closest_hit.clone(),
                any_hit: any_hit.clone(),
                intersection: intersection.clone(),
            }));
        }
    }
    if let Some(base) = object.base
        && let Some(found) = find_hit_group(capture, base, name, depth + 1)?
    {
        return Ok(Some(found));
    }
    for subobject in &object.desc.subobjects {
        if let md::StateSubobject::ExistingCollection {
            collection: Some(collection),
            ..
        } = subobject
            && let Some(found) = find_hit_group(capture, *collection, name, depth + 1)?
        {
            return Ok(Some(found));
        }
    }
    Ok(None)
}

pub(super) fn raytracing_message_targets(
    capture: &crate::d3d12::Capture,
    frame: u32,
    event: u32,
    stage: Option<TraceStage>,
    export: Option<&str>,
) -> Result<(ObjectId, Vec<RaytracingMessageTarget>), Error> {
    if let Some(stage) = stage
        && !supports_ray_stage(stage)
    {
        return Err(windows_error(format!(
            "Direct3D 12 ray tracing shader messages support only ray tracing stages, not {}",
            stage.name()
        )));
    }
    let frame_entry = capture.check_replayable(frame)?;
    if event == 0 {
        return Err(windows_error(
            "Direct3D 12 shader messages event ids start at 1",
        ));
    }
    let commands: Vec<&md::Command> = frame_entry.commands().collect();
    let index = usize::try_from(event - 1)
        .ok()
        .filter(|index| *index < commands.len())
        .ok_or_else(|| windows_error(format!("Direct3D 12 frame {frame} has no event {event}")))?;
    let md::Command::DispatchRays { desc } = commands[index] else {
        return Err(windows_error(
            "Direct3D 12 ray tracing shader messages require a DispatchRays event",
        ));
    };
    let state_object = scan_state_object(capture, &commands, index, "shader messages")?;
    let object = capture
        .state_objects
        .get(&state_object)
        .ok_or(Error::MissingStateObject {
            state_object: state_object.raw(),
        })?;
    if object.desc.object_type != 3 {
        return Err(windows_error(format!(
            "Direct3D 12 DispatchRays requires a raytracing pipeline state object, got state object {}",
            state_object.raw()
        )));
    }
    let mut cache = BTreeMap::new();
    let candidates = collect_exports(capture, state_object, 0, &mut cache)?;
    let mut targets: Vec<RaytracingMessageTarget> = Vec::new();
    let add_candidate = |candidate: &ExportCandidate,
                         requested: Option<TraceStage>,
                         targets: &mut Vec<RaytracingMessageTarget>|
     -> Result<(), Error> {
        if let Some(requested) = requested
            && candidate.stage != requested
        {
            return Err(windows_error(format!(
                "Direct3D 12 state object {} export {:?} is a {} shader, not {}",
                state_object.raw(),
                candidate.export_name,
                candidate.stage.name(),
                requested.name()
            )));
        }
        if !targets
            .iter()
            .any(|target| target.export == candidate.export_name)
        {
            targets.push(RaytracingMessageTarget {
                stage: candidate.stage,
                export: candidate.export_name.clone(),
            });
        }
        Ok(())
    };
    if let Some(name) = export {
        if let Some(shaders) = find_hit_group(capture, state_object, name, 0)? {
            let mut members = Vec::new();
            for member in [shaders.closest_hit, shaders.any_hit, shaders.intersection]
                .into_iter()
                .flatten()
            {
                if !members.contains(&member) {
                    members.push(member);
                }
            }
            let mut added = 0usize;
            for member in members {
                let matching: Vec<&ExportCandidate> = candidates
                    .iter()
                    .filter(|candidate| {
                        candidate.export_name == member || candidate.original_name == member
                    })
                    .collect();
                let candidate = match matching.as_slice() {
                    [candidate] => *candidate,
                    [] => {
                        return Err(windows_error(format!(
                            "Direct3D 12 hit group {name:?} references shader export {member:?} that the state object does not contain"
                        )));
                    }
                    _ => {
                        return Err(windows_error(format!(
                            "Direct3D 12 hit group {name:?} references shader export {member:?} more than once"
                        )));
                    }
                };
                if let Some(requested) = stage
                    && candidate.stage != requested
                {
                    continue;
                }
                add_candidate(candidate, stage, &mut targets)?;
                added += 1;
            }
            if added == 0 {
                return Err(windows_error(format!(
                    "Direct3D 12 hit group {name:?} has no {} shader",
                    stage.map(TraceStage::name).unwrap_or("message")
                )));
            }
            return Ok((state_object, targets));
        }
        let matching: Vec<&ExportCandidate> = candidates
            .iter()
            .filter(|candidate| candidate.export_name == name)
            .collect();
        match matching.as_slice() {
            [candidate] => {
                add_candidate(candidate, stage, &mut targets)?;
                Ok((state_object, targets))
            }
            [] => Err(windows_error(format!(
                "Direct3D 12 state object {} has no export {name:?}",
                state_object.raw()
            ))),
            _ => Err(windows_error(format!(
                "Direct3D 12 state object {} exports {name:?} more than once",
                state_object.raw()
            ))),
        }
    } else {
        let Some(stage) = stage else {
            return Err(windows_error(
                "Direct3D 12 ray tracing shader messages require --stage or --export",
            ));
        };
        let candidate =
            select_export(capture, frame, state_object, desc, &candidates, stage, None)?;
        targets.push(RaytracingMessageTarget {
            stage: candidate.stage,
            export: candidate.export_name,
        });
        Ok((state_object, targets))
    }
}

pub(super) fn plan_messages(
    capture: &crate::d3d12::Capture,
    frame: u32,
    event: u32,
    stage: TraceStage,
    export: Option<&str>,
    site_base: u32,
    capacity: u32,
) -> Result<MessagePlan, Error> {
    if capacity == 0 || capacity > godray_shader::message::MAX_CAPACITY {
        return Err(windows_error(format!(
            "shader message capacity {capacity} is outside 1..={}",
            godray_shader::message::MAX_CAPACITY
        )));
    }
    if !matches!(
        stage,
        TraceStage::Vertex
            | TraceStage::TessellationControl
            | TraceStage::TessellationEvaluation
            | TraceStage::Geometry
            | TraceStage::Fragment
            | TraceStage::Compute
            | TraceStage::Task
            | TraceStage::Mesh
            | TraceStage::RayGeneration
            | TraceStage::Intersection
            | TraceStage::AnyHit
            | TraceStage::ClosestHit
            | TraceStage::Miss
            | TraceStage::Callable
    ) {
        return Err(windows_error(format!(
            "Direct3D 12 shader messages support only vertex, tessellation control, tessellation evaluation, geometry, fragment, compute, task, mesh and ray tracing stages, not {}",
            stage.name()
        )));
    }
    let frame_entry = capture.check_replayable(frame)?;
    if event == 0 {
        return Err(windows_error(
            "Direct3D 12 shader messages event ids start at 1",
        ));
    }
    let commands: Vec<&md::Command> = frame_entry.commands().collect();
    let index = usize::try_from(event - 1)
        .ok()
        .filter(|index| *index < commands.len())
        .ok_or_else(|| windows_error(format!("Direct3D 12 frame {frame} has no event {event}")))?;
    let command = commands[index];
    if matches!(
        command,
        md::Command::DispatchGraph { .. }
            | md::Command::DispatchRays { .. }
            | md::Command::DispatchMesh { .. }
    ) {
        let plan = plan_instrumented(
            capture,
            frame,
            event,
            stage,
            export,
            PlanMode::Messages {
                stage,
                site_base,
                capacity,
            },
        )?;
        let pipeline = plan.pipeline;
        if plan.instrumented.message_sites.is_empty() {
            return Ok(MessagePlan {
                pipeline,
                trace: None,
            });
        }
        return Ok(MessagePlan {
            pipeline,
            trace: Some(plan),
        });
    }
    if supports_ray_stage(stage) {
        return Err(windows_error(format!(
            "Direct3D 12 {} shader messages require a DispatchRays event",
            stage.name()
        )));
    }
    if stage == TraceStage::Compute {
        if !matches!(
            command,
            md::Command::Dispatch { .. } | md::Command::ExecuteIndirect { .. }
        ) {
            return Err(windows_error(format!(
                "Direct3D 12 compute shader messages require a dispatch event, but event {event} is not a dispatch"
            )));
        }
    } else if supports_mesh_stage(stage) {
        if !matches!(
            command,
            md::Command::DispatchMesh { .. } | md::Command::ExecuteIndirect { .. }
        ) {
            return Err(windows_error(format!(
                "Direct3D 12 {} shader messages require a DispatchMesh event, but event {event} is not a mesh dispatch",
                stage.name()
            )));
        }
    } else if !matches!(
        command,
        md::Command::DrawInstanced { .. }
            | md::Command::DrawIndexedInstanced { .. }
            | md::Command::ExecuteIndirect { .. }
    ) {
        return Err(windows_error(format!(
            "Direct3D 12 {} shader messages require a draw event, but event {event} is not a draw",
            stage.name()
        )));
    }
    let (pipeline, root_signature) =
        match scan_binding_mode(capture, &commands, index, stage, "shader messages")? {
            ShaderBinding::GenericProgram {
                state_object,
                program_name,
                program_identifier,
            } => {
                let Some(plan) = plan_generic_program_trace(
                    capture,
                    event,
                    state_object,
                    &program_name,
                    &program_identifier,
                    stage,
                    export,
                    PlanMode::Messages {
                        stage,
                        site_base,
                        capacity,
                    },
                )?
                else {
                    return Ok(MessagePlan {
                        pipeline: state_object,
                        trace: None,
                    });
                };
                let pipeline = plan.pipeline;
                if plan.instrumented.message_sites.is_empty() {
                    return Ok(MessagePlan {
                        pipeline,
                        trace: None,
                    });
                }
                return Ok(MessagePlan {
                    pipeline,
                    trace: Some(plan),
                });
            }
            ShaderBinding::Pipeline {
                pipeline,
                root_signature,
            } => (pipeline, root_signature),
        };
    if export.is_some() {
        return Err(windows_error(
            "--export requires a Direct3D 12 state object or work graph event",
        ));
    }
    let pipeline_desc = capture
        .pipelines
        .get(&pipeline)
        .ok_or(Error::MissingPipeline {
            pipeline: pipeline.raw(),
        })?;
    let unreachable = || {
        Ok(MessagePlan {
            pipeline,
            trace: None,
        })
    };
    let bytecode = match pipeline_desc {
        md::PipelineDesc::Graphics(graphics) if is_graphics_stage(stage) => {
            graphics_stage_shader(graphics, stage)
        }
        md::PipelineDesc::Compute(compute) if stage == TraceStage::Compute => &compute.cs,
        md::PipelineDesc::Stream(stream) => {
            let Some(bytecode) = stream_stage_shader(stream, stage) else {
                return unreachable();
            };
            bytecode
        }
        _ => return unreachable(),
    };
    if bytecode.is_empty() {
        return unreachable();
    }
    let root = capture
        .root_signatures
        .get(&root_signature)
        .ok_or(Error::MissingRootSignature {
            root_signature: root_signature.raw(),
        })?;
    let root_blob = root_signature::resolve_root_signature_blob(root).map_err(windows_error)?;
    let (root_parameter, occupied) = inspect_root_signature(&root_blob)?;
    let lines = crate::debug::shader_lines(&capture.path, &capture.debug_files, bytecode);
    let position_row = (stage == TraceStage::Fragment)
        .then(|| preceding_position_row(pipeline_desc))
        .flatten();
    let instrumented = instrument_pipeline_shader(
        stage,
        bytecode,
        &occupied,
        PlanMode::Messages {
            stage,
            site_base,
            capacity,
        },
        lines.as_ref(),
        position_row,
    )?;
    if instrumented.message_sites.is_empty() {
        return unreachable();
    }
    Ok(MessagePlan {
        pipeline,
        trace: Some(TracePlan {
            event,
            stage,
            pipeline,
            scope: None,
            capacity,
            instrumented,
            static_access: None,
            dxbc_access: None,
            target: TraceTarget::Pipeline {
                pipeline,
                root_signature,
                root_parameter,
            },
        }),
    })
}

pub(super) fn conclude_messages(
    plan: &TracePlan,
    bytes: &[u8],
) -> Result<(Vec<Message>, bool), Error> {
    decode_message_records(&plan.instrumented.message_sites, bytes, plan.capacity)
        .map_err(|error| windows_error(format!("Direct3D 12 shader message decoding: {error}")))
}

fn raytracing_identifiers(
    capture: &crate::d3d12::Capture,
    state_object: ObjectId,
) -> Result<Vec<RayTracingIdentifier>, Error> {
    let mut names: Vec<&str> = capture
        .state_object_identifiers
        .keys()
        .filter_map(|(object, kind, name)| {
            (*object == state_object && *kind == md::IdentifierKind::Shader)
                .then_some(name.as_str())
        })
        .collect();
    names.sort_unstable();
    if names.is_empty() {
        return Err(windows_error(format!(
            "Direct3D 12 capture did not record any shader identifiers for state object {}",
            state_object.raw()
        )));
    }
    let mut identifiers = Vec::with_capacity(names.len());
    for export in names {
        let captured = capture
            .state_object_identifiers
            .get(&(state_object, md::IdentifierKind::Shader, export.to_owned()))
            .ok_or_else(|| {
                windows_error(format!(
                    "Direct3D 12 capture did not record shader identifier for state object {} export {export:?}",
                    state_object.raw()
                ))
            })?
            .clone();
        if captured.len() != 32 {
            return Err(windows_error(format!(
                "Direct3D 12 shader identifier for export {export:?} has {} bytes, expected 32",
                captured.len()
            )));
        }
        identifiers.push(RayTracingIdentifier {
            export: export.to_owned(),
            captured,
        });
    }
    Ok(identifiers)
}

fn plan_raytracing_trace(
    capture: &crate::d3d12::Capture,
    frame: u32,
    event: u32,
    commands: &[&md::Command],
    index: usize,
    stage: TraceStage,
    export: Option<&str>,
    desc: &md::DispatchRaysDesc,
    mode: PlanMode,
) -> Result<TracePlan, Error> {
    let state_object = scan_state_object(capture, commands, index, mode.word())?;
    let object = capture
        .state_objects
        .get(&state_object)
        .ok_or(Error::MissingStateObject {
            state_object: state_object.raw(),
        })?;
    if object.desc.object_type != 3 {
        return Err(windows_error(format!(
            "Direct3D 12 DispatchRays requires a raytracing pipeline state object, got state object {}",
            state_object.raw()
        )));
    }
    let mut cache = BTreeMap::new();
    let candidates = collect_exports(capture, state_object, 0, &mut cache)?;
    let candidate = select_export(
        capture,
        frame,
        state_object,
        desc,
        &candidates,
        stage,
        export,
    )?;
    let identifiers = raytracing_identifiers(capture, state_object)?;
    let data = prepare_state_object_data(capture, state_object, &candidate, stage, mode)?;
    let StateObjectTraceData {
        patches,
        root_blob,
        root_node_mask,
        root_parameter,
        instrumented: shader,
        static_access,
    } = data;
    let (scope, capacity) = mode.parameters();
    Ok(TracePlan {
        event,
        stage,
        pipeline: state_object,
        scope,
        capacity,
        instrumented: shader,
        static_access,
        dxbc_access: None,
        target: TraceTarget::Raytracing {
            state_object,
            patches,
            root_blob,
            root_node_mask,
            root_parameter,
            identifiers,
        },
    })
}

pub(super) fn conclude_trace(plan: &TracePlan, bytes: &[u8]) -> Result<Trace, Error> {
    let (records, truncated) = decode_records(&plan.instrumented.points, bytes, plan.capacity)
        .map_err(|error| windows_error(format!("Direct3D 12 shader trace decoding: {error}")))?;
    let scope = plan
        .scope
        .ok_or_else(|| windows_error("Direct3D 12 trace plan has no invocation"))?;
    Ok(Trace {
        pipeline: plan.pipeline,
        shader: ObjectId::NONE,
        shader_object: false,
        stage: plan.stage,
        group: None,
        scope,
        points: plan.instrumented.points.clone(),
        records,
        capacity: plan.capacity,
        truncated,
    })
}

pub(super) fn conclude_counts(
    plan: &TracePlan,
    bytes: &[u8],
) -> Result<godray_shader::counts::Counters, Error> {
    let counts =
        plan.instrumented.counts.as_ref().ok_or_else(|| {
            windows_error("Direct3D 12 instrumentation plan has no counter layout")
        })?;
    godray_shader::counts::decode(counts, bytes)
        .map_err(|error| windows_error(format!("Direct3D 12 instrumentation decoding: {error}")))
}

fn deserializer(blob: &[u8]) -> Result<ID3D12VersionedRootSignatureDeserializer, Error> {
    if blob.is_empty() {
        return Err(windows_error("Direct3D 12 root signature blob is empty"));
    }
    let mut raw: *mut c_void = std::ptr::null_mut();
    unsafe {
        D3D12CreateVersionedRootSignatureDeserializer(
            blob.as_ptr().cast(),
            blob.len(),
            &ID3D12VersionedRootSignatureDeserializer::IID,
            &mut raw,
        )
    }
    .map_err(|error| {
        windows_error(format!(
            "Direct3D 12 root signature deserialization failed: {error}"
        ))
    })?;
    if raw.is_null() {
        return Err(windows_error(
            "Direct3D 12 root signature deserializer returned no object",
        ));
    }
    Ok(unsafe { ID3D12VersionedRootSignatureDeserializer::from_raw(raw) })
}

pub(super) fn inspect_root_signature(
    blob: &[u8],
) -> Result<(u32, godray_shader::dxil::UavRanges), Error> {
    let deserializer = deserializer(blob)?;
    let pointer = unsafe { deserializer.GetUnconvertedRootSignatureDesc() };
    if pointer.is_null() {
        return Err(windows_error(
            "Direct3D 12 root signature deserializer returned no description",
        ));
    }
    let desc = unsafe { &*pointer };
    let mut occupied = godray_shader::dxil::UavRanges::default();
    let count = if desc.Version == D3D_ROOT_SIGNATURE_VERSION_1_0 {
        let desc = unsafe { &desc.Anonymous.Desc_1_0 };
        let params = if desc.NumParameters == 0 {
            &[][..]
        } else {
            if desc.pParameters.is_null() {
                return Err(windows_error(
                    "Direct3D 12 root signature description has null parameters",
                ));
            }
            unsafe { std::slice::from_raw_parts(desc.pParameters, desc.NumParameters as usize) }
        };
        for parameter in params {
            match parameter.ParameterType {
                D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE => unsafe {
                    let table = &parameter.Anonymous.DescriptorTable;
                    if table.NumDescriptorRanges != 0 && table.pDescriptorRanges.is_null() {
                        return Err(windows_error(
                            "Direct3D 12 root signature descriptor table has null ranges",
                        ));
                    }
                    let ranges = if table.NumDescriptorRanges == 0 {
                        &[][..]
                    } else {
                        std::slice::from_raw_parts(
                            table.pDescriptorRanges,
                            table.NumDescriptorRanges as usize,
                        )
                    };
                    for range in ranges {
                        if range.RangeType == D3D12_DESCRIPTOR_RANGE_TYPE_UAV
                            && range.RegisterSpace == 0
                        {
                            occupied.reserve(range.BaseShaderRegister, range.NumDescriptors);
                        }
                    }
                },
                D3D12_ROOT_PARAMETER_TYPE_UAV => unsafe {
                    let descriptor = &parameter.Anonymous.Descriptor;
                    if descriptor.RegisterSpace == 0 {
                        occupied.reserve(descriptor.ShaderRegister, 1);
                    }
                },
                _ => {}
            }
        }
        desc.NumParameters
    } else {
        let (count, params) = match desc.Version {
            version if version == D3D_ROOT_SIGNATURE_VERSION_1_2 => {
                let desc = unsafe { &desc.Anonymous.Desc_1_2 };
                (desc.NumParameters, desc.pParameters)
            }
            version if version == D3D_ROOT_SIGNATURE_VERSION_1_1 => {
                let desc = unsafe { &desc.Anonymous.Desc_1_1 };
                (desc.NumParameters, desc.pParameters)
            }
            _ => {
                return Err(windows_error(format!(
                    "Direct3D 12 root signature version {} is not supported",
                    desc.Version.0
                )));
            }
        };
        let params = if count == 0 {
            &[][..]
        } else {
            if params.is_null() {
                return Err(windows_error(
                    "Direct3D 12 root signature description has null parameters",
                ));
            }
            unsafe { std::slice::from_raw_parts(params, count as usize) }
        };
        for parameter in params {
            match parameter.ParameterType {
                D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE => unsafe {
                    let table = &parameter.Anonymous.DescriptorTable;
                    if table.NumDescriptorRanges != 0 && table.pDescriptorRanges.is_null() {
                        return Err(windows_error(
                            "Direct3D 12 root signature descriptor table has null ranges",
                        ));
                    }
                    let ranges = if table.NumDescriptorRanges == 0 {
                        &[][..]
                    } else {
                        std::slice::from_raw_parts(
                            table.pDescriptorRanges,
                            table.NumDescriptorRanges as usize,
                        )
                    };
                    for range in ranges {
                        if range.RangeType == D3D12_DESCRIPTOR_RANGE_TYPE_UAV
                            && range.RegisterSpace == 0
                        {
                            occupied.reserve(range.BaseShaderRegister, range.NumDescriptors);
                        }
                    }
                },
                D3D12_ROOT_PARAMETER_TYPE_UAV => unsafe {
                    let descriptor = &parameter.Anonymous.Descriptor;
                    if descriptor.RegisterSpace == 0 {
                        occupied.reserve(descriptor.ShaderRegister, 1);
                    }
                },
                _ => {}
            }
        }
        count
    };
    Ok((count, occupied))
}

struct OwnedRootSignature {
    version: D3D_ROOT_SIGNATURE_VERSION,
    flags: D3D12_ROOT_SIGNATURE_FLAGS,
    params: Vec<D3D12_ROOT_PARAMETER1>,
    ranges: Vec<Vec<D3D12_DESCRIPTOR_RANGE1>>,
    samplers: Vec<D3D12_STATIC_SAMPLER_DESC>,
    samplers2: Vec<D3D12_STATIC_SAMPLER_DESC1>,
}

fn clone_param1(
    parameter: &D3D12_ROOT_PARAMETER1,
) -> (D3D12_ROOT_PARAMETER1, Vec<D3D12_DESCRIPTOR_RANGE1>) {
    let mut copy = *parameter;
    let mut ranges = Vec::new();
    if parameter.ParameterType == D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE {
        let table = unsafe { parameter.Anonymous.DescriptorTable };
        if table.NumDescriptorRanges != 0 {
            if table.pDescriptorRanges.is_null() {
                return (copy, ranges);
            }
            let slice = unsafe {
                std::slice::from_raw_parts(
                    table.pDescriptorRanges,
                    table.NumDescriptorRanges as usize,
                )
            };
            ranges.extend_from_slice(slice);
        }
        copy.Anonymous.DescriptorTable.NumDescriptorRanges = ranges.len() as u32;
        copy.Anonymous.DescriptorTable.pDescriptorRanges = std::ptr::null();
    }
    (copy, ranges)
}

fn clone_param0(
    parameter: &D3D12_ROOT_PARAMETER,
) -> (D3D12_ROOT_PARAMETER1, Vec<D3D12_DESCRIPTOR_RANGE1>) {
    let mut copy = D3D12_ROOT_PARAMETER1 {
        ParameterType: parameter.ParameterType,
        Anonymous: D3D12_ROOT_PARAMETER1_0 {
            DescriptorTable: D3D12_ROOT_DESCRIPTOR_TABLE1::default(),
        },
        ShaderVisibility: parameter.ShaderVisibility,
    };
    let mut ranges = Vec::new();
    match parameter.ParameterType {
        D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE => unsafe {
            let table = &parameter.Anonymous.DescriptorTable;
            if table.NumDescriptorRanges != 0 && !table.pDescriptorRanges.is_null() {
                let slice = std::slice::from_raw_parts(
                    table.pDescriptorRanges,
                    table.NumDescriptorRanges as usize,
                );
                ranges.extend(slice.iter().map(|range| D3D12_DESCRIPTOR_RANGE1 {
                    RangeType: range.RangeType,
                    NumDescriptors: range.NumDescriptors,
                    BaseShaderRegister: range.BaseShaderRegister,
                    RegisterSpace: range.RegisterSpace,
                    Flags: D3D12_DESCRIPTOR_RANGE_FLAGS(0),
                    OffsetInDescriptorsFromTableStart: range.OffsetInDescriptorsFromTableStart,
                }));
            }
            copy.Anonymous.DescriptorTable.NumDescriptorRanges = ranges.len() as u32;
            copy.Anonymous.DescriptorTable.pDescriptorRanges = std::ptr::null();
        },
        D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS => unsafe {
            copy.Anonymous.Constants = parameter.Anonymous.Constants;
        },
        D3D12_ROOT_PARAMETER_TYPE_CBV
        | D3D12_ROOT_PARAMETER_TYPE_SRV
        | D3D12_ROOT_PARAMETER_TYPE_UAV => unsafe {
            let descriptor = parameter.Anonymous.Descriptor;
            copy.Anonymous.Descriptor = D3D12_ROOT_DESCRIPTOR1 {
                ShaderRegister: descriptor.ShaderRegister,
                RegisterSpace: descriptor.RegisterSpace,
                Flags: D3D12_ROOT_DESCRIPTOR_FLAGS(0),
            };
        },
        _ => {}
    }
    (copy, ranges)
}

pub(super) fn materialize_root_signature(blob: &[u8], slot: u32) -> Result<Vec<u8>, Error> {
    let deserializer = deserializer(blob)?;
    let pointer = unsafe { deserializer.GetUnconvertedRootSignatureDesc() };
    if pointer.is_null() {
        return Err(windows_error(
            "Direct3D 12 root signature deserializer returned no description",
        ));
    }
    let desc = unsafe { &*pointer };
    let preserved_flags = D3D12_ROOT_SIGNATURE_FLAG_ALLOW_INPUT_ASSEMBLER_INPUT_LAYOUT.0
        | D3D12_ROOT_SIGNATURE_FLAG_ALLOW_STREAM_OUTPUT.0
        | D3D12_ROOT_SIGNATURE_FLAG_CBV_SRV_UAV_HEAP_DIRECTLY_INDEXED.0
        | D3D12_ROOT_SIGNATURE_FLAG_SAMPLER_HEAP_DIRECTLY_INDEXED.0;
    let mut owned = OwnedRootSignature {
        version: D3D_ROOT_SIGNATURE_VERSION_1_1,
        flags: D3D12_ROOT_SIGNATURE_FLAGS(0),
        params: Vec::new(),
        ranges: Vec::new(),
        samplers: Vec::new(),
        samplers2: Vec::new(),
    };
    if desc.Version == D3D_ROOT_SIGNATURE_VERSION_1_0 {
        let desc = unsafe { &desc.Anonymous.Desc_1_0 };
        let params = if desc.NumParameters == 0 {
            &[][..]
        } else if desc.pParameters.is_null() {
            return Err(windows_error(
                "Direct3D 12 root signature description has null parameters",
            ));
        } else {
            unsafe { std::slice::from_raw_parts(desc.pParameters, desc.NumParameters as usize) }
        };
        owned.params.reserve(params.len() + 1);
        owned.ranges.reserve(params.len() + 1);
        for parameter in params {
            let (copy, ranges) = clone_param0(parameter);
            owned.params.push(copy);
            owned.ranges.push(ranges);
        }
        if desc.NumStaticSamplers != 0 {
            if desc.pStaticSamplers.is_null() {
                return Err(windows_error(
                    "Direct3D 12 root signature description has null static samplers",
                ));
            }
            owned.samplers.extend_from_slice(unsafe {
                std::slice::from_raw_parts(desc.pStaticSamplers, desc.NumStaticSamplers as usize)
            });
        }
        owned.flags = D3D12_ROOT_SIGNATURE_FLAGS(desc.Flags.0 & preserved_flags);
    } else if desc.Version == D3D_ROOT_SIGNATURE_VERSION_1_2 {
        let desc = unsafe { &desc.Anonymous.Desc_1_2 };
        owned.version = D3D_ROOT_SIGNATURE_VERSION_1_2;
        let params = if desc.NumParameters == 0 {
            &[][..]
        } else if desc.pParameters.is_null() {
            return Err(windows_error(
                "Direct3D 12 root signature description has null parameters",
            ));
        } else {
            unsafe { std::slice::from_raw_parts(desc.pParameters, desc.NumParameters as usize) }
        };
        owned.params.reserve(params.len() + 1);
        owned.ranges.reserve(params.len() + 1);
        for parameter in params {
            let (copy, ranges) = clone_param1(parameter);
            owned.params.push(copy);
            owned.ranges.push(ranges);
        }
        if desc.NumStaticSamplers != 0 {
            if desc.pStaticSamplers.is_null() {
                return Err(windows_error(
                    "Direct3D 12 root signature description has null static samplers",
                ));
            }
            owned.samplers2.extend_from_slice(unsafe {
                std::slice::from_raw_parts(desc.pStaticSamplers, desc.NumStaticSamplers as usize)
            });
        }
        owned.flags = D3D12_ROOT_SIGNATURE_FLAGS(desc.Flags.0 & preserved_flags);
    } else if desc.Version == D3D_ROOT_SIGNATURE_VERSION_1_1 {
        let desc = unsafe { &desc.Anonymous.Desc_1_1 };
        let params = if desc.NumParameters == 0 {
            &[][..]
        } else if desc.pParameters.is_null() {
            return Err(windows_error(
                "Direct3D 12 root signature description has null parameters",
            ));
        } else {
            unsafe { std::slice::from_raw_parts(desc.pParameters, desc.NumParameters as usize) }
        };
        owned.params.reserve(params.len() + 1);
        owned.ranges.reserve(params.len() + 1);
        for parameter in params {
            let (copy, ranges) = clone_param1(parameter);
            owned.params.push(copy);
            owned.ranges.push(ranges);
        }
        if desc.NumStaticSamplers != 0 {
            if desc.pStaticSamplers.is_null() {
                return Err(windows_error(
                    "Direct3D 12 root signature description has null static samplers",
                ));
            }
            owned.samplers.extend_from_slice(unsafe {
                std::slice::from_raw_parts(desc.pStaticSamplers, desc.NumStaticSamplers as usize)
            });
        }
        owned.flags = D3D12_ROOT_SIGNATURE_FLAGS(desc.Flags.0 & preserved_flags);
    } else {
        return Err(windows_error(format!(
            "Direct3D 12 root signature version {} is not supported",
            desc.Version.0
        )));
    }
    owned.params.push(D3D12_ROOT_PARAMETER1 {
        ParameterType: D3D12_ROOT_PARAMETER_TYPE_UAV,
        Anonymous: D3D12_ROOT_PARAMETER1_0 {
            Descriptor: D3D12_ROOT_DESCRIPTOR1 {
                ShaderRegister: slot,
                RegisterSpace: 0,
                Flags: D3D12_ROOT_DESCRIPTOR_FLAG_DATA_VOLATILE,
            },
        },
        ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
    });
    owned.ranges.push(Vec::new());
    for (parameter, ranges) in owned.params.iter_mut().zip(owned.ranges.iter()) {
        if parameter.ParameterType == D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE {
            parameter.Anonymous.DescriptorTable.NumDescriptorRanges = ranges.len() as u32;
            parameter.Anonymous.DescriptorTable.pDescriptorRanges = if ranges.is_empty() {
                std::ptr::null()
            } else {
                ranges.as_ptr()
            };
        }
    }
    let desc = if owned.version == D3D_ROOT_SIGNATURE_VERSION_1_2 {
        D3D12_VERSIONED_ROOT_SIGNATURE_DESC {
            Version: D3D_ROOT_SIGNATURE_VERSION_1_2,
            Anonymous: D3D12_VERSIONED_ROOT_SIGNATURE_DESC_0 {
                Desc_1_2: D3D12_ROOT_SIGNATURE_DESC2 {
                    NumParameters: owned.params.len() as u32,
                    pParameters: owned.params.as_ptr(),
                    NumStaticSamplers: owned.samplers2.len() as u32,
                    pStaticSamplers: if owned.samplers2.is_empty() {
                        std::ptr::null()
                    } else {
                        owned.samplers2.as_ptr()
                    },
                    Flags: owned.flags,
                },
            },
        }
    } else {
        D3D12_VERSIONED_ROOT_SIGNATURE_DESC {
            Version: D3D_ROOT_SIGNATURE_VERSION_1_1,
            Anonymous: D3D12_VERSIONED_ROOT_SIGNATURE_DESC_0 {
                Desc_1_1: D3D12_ROOT_SIGNATURE_DESC1 {
                    NumParameters: owned.params.len() as u32,
                    pParameters: owned.params.as_ptr(),
                    NumStaticSamplers: owned.samplers.len() as u32,
                    pStaticSamplers: if owned.samplers.is_empty() {
                        std::ptr::null()
                    } else {
                        owned.samplers.as_ptr()
                    },
                    Flags: owned.flags,
                },
            },
        }
    };
    let mut blob: Option<ID3DBlob> = None;
    let mut error: Option<ID3DBlob> = None;
    unsafe { D3D12SerializeVersionedRootSignature(&desc, &mut blob, Some(&mut error)) }.map_err(
        |failure| {
            let detail = error
                .as_ref()
                .map(|blob| {
                    let pointer = unsafe { blob.GetBufferPointer() };
                    let size = unsafe { blob.GetBufferSize() };
                    if pointer.is_null() || size == 0 {
                        String::new()
                    } else {
                        String::from_utf8_lossy(unsafe {
                            std::slice::from_raw_parts(pointer.cast::<u8>(), size)
                        })
                        .trim()
                        .to_owned()
                    }
                })
                .filter(|detail| !detail.is_empty())
                .unwrap_or_else(|| failure.to_string());
            windows_error(format!(
                "Direct3D 12 traced root signature serialization failed: {detail}"
            ))
        },
    )?;
    let blob = blob.ok_or_else(|| {
        windows_error("Direct3D 12 traced root signature serialization produced no blob")
    })?;
    let pointer = unsafe { blob.GetBufferPointer() };
    let size = unsafe { blob.GetBufferSize() };
    if pointer.is_null() || size == 0 {
        return Err(windows_error(
            "Direct3D 12 traced root signature blob is empty",
        ));
    }
    Ok(unsafe { std::slice::from_raw_parts(pointer.cast::<u8>(), size) }.to_vec())
}

pub(super) fn create_root_signature_from_blob(
    device: &ID3D12Device,
    node_mask: u32,
    blob: &[u8],
) -> Result<ID3D12RootSignature, Error> {
    unsafe { device.CreateRootSignature(node_mask, blob) }.map_err(|error| {
        windows_error(format!(
            "Direct3D 12 CreateRootSignature for traced shader failed: {error}"
        ))
    })
}
