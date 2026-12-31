use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::str::FromStr;

use godray_core::{CallStack, CaptureEnvironment, GraphicsApi, ObjectId};
use godray_format::{
    CaptureReader, CaptureStats, ChunkSpool, Section, SectionKind, SpoolTarget, Verification,
};
use godray_model::ContentCaptureStats;
use godray_model::ContentStage;
use godray_model::annotation::Annotations;
use godray_model::direct3d as md;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum Error {
    #[error("capture: {0}")]
    Capture(#[from] godray_format::Error),
    #[error("model: {0}")]
    Model(#[from] godray_model::Error),
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error("capture names graphics API {0}, expected Direct3D 12")]
    WrongApi(GraphicsApi),
    #[error("capture carries no capture environment record")]
    MissingEnvironment,
    #[error("capture names graphics API {actual}, expected {expected}")]
    UnexpectedApi {
        actual: GraphicsApi,
        expected: GraphicsApi,
    },
    #[error("direct3d capture has duplicate {kind} {id}")]
    DuplicateObject { kind: &'static str, id: u32 },
    #[error("direct3d capture {kind} {id} is missing")]
    MissingObject { kind: &'static str, id: u32 },
    #[error("direct3d capture frame {frame} is missing")]
    MissingFrame { frame: u32 },
    #[error("capture has no frame {frame}; available frames: {available}")]
    UnknownFrame { frame: u32, available: String },
    #[error("direct3d capture resource {resource} is missing")]
    MissingResource { resource: u32 },
    #[error("direct3d capture root signature {root_signature} is missing")]
    MissingRootSignature { root_signature: u32 },
    #[error("direct3d capture pipeline {pipeline} is missing")]
    MissingPipeline { pipeline: u32 },
    #[error("direct3d capture descriptor heap {heap} is missing")]
    MissingDescriptorHeap { heap: u32 },
    #[error("direct3d capture queue {queue} is missing")]
    MissingQueue { queue: u32 },
    #[error("direct3d capture fence {fence} is missing")]
    MissingFence { fence: u32 },
    #[error("direct3d capture heap {heap} is missing")]
    MissingHeap { heap: u32 },
    #[error("direct3d capture query heap {heap} is missing")]
    MissingQueryHeap { heap: u32 },
    #[error("direct3d capture command signature {signature} is missing")]
    MissingCommandSignature { signature: u32 },
    #[error("direct3d capture swapchain {swapchain} is missing")]
    MissingSwapchain { swapchain: u32 },
    #[error("direct3d capture duplicates frame {frame}")]
    DuplicateFrame { frame: u32 },
    #[error("direct3d capture duplicates resource {resource}")]
    DuplicateResource { resource: u32 },
    #[error("direct3d capture duplicates root signature {root_signature}")]
    DuplicateRootSignature { root_signature: u32 },
    #[error("direct3d capture duplicates pipeline {pipeline}")]
    DuplicatePipeline { pipeline: u32 },
    #[error("direct3d capture duplicates descriptor heap {heap}")]
    DuplicateDescriptorHeap { heap: u32 },
    #[error("direct3d capture duplicates queue {queue}")]
    DuplicateQueue { queue: u32 },
    #[error("direct3d capture duplicates fence {fence}")]
    DuplicateFence { fence: u32 },
    #[error("direct3d capture duplicates heap {heap}")]
    DuplicateHeap { heap: u32 },
    #[error("direct3d capture duplicates query heap {heap}")]
    DuplicateQueryHeap { heap: u32 },
    #[error("direct3d capture duplicates command signature {signature}")]
    DuplicateCommandSignature { signature: u32 },
    #[error("direct3d capture duplicates swapchain {swapchain}")]
    DuplicateSwapchain { swapchain: u32 },
    #[error("direct3d capture duplicates state object {state_object}")]
    DuplicateStateObject { state_object: u32 },
    #[error("direct3d capture duplicates state object identifier {state_object} {name}")]
    DuplicateStateObjectIdentifier { state_object: u32, name: String },
    #[error("direct3d capture duplicates buffer address for resource {resource}")]
    DuplicateBufferAddress { resource: u32 },
    #[error("direct3d capture state object {state_object} is missing")]
    MissingStateObject { state_object: u32 },
    #[error("direct3d capture meta command {meta_command} is missing")]
    MissingMetaCommand { meta_command: u32 },
    #[error("direct3d capture duplicates meta command {meta_command}")]
    DuplicateMetaCommand { meta_command: u32 },
    #[error("direct3d capture duplicates protected session {session}")]
    DuplicateProtectedSession { session: u32 },
    #[error("direct3d capture duplicates protected object binding for {object}")]
    DuplicateProtectedObject { object: u32 },
    #[error("direct3d capture duplicates shader cache session {session}")]
    DuplicateShaderCacheSession { session: u32 },
    #[error("direct3d capture shader cache session {session} is missing")]
    MissingShaderCacheSession { session: u32 },
    #[error("direct3d capture duplicates video object {object}")]
    DuplicateVideoObject { object: u32 },
    #[error("direct3d capture {kind} {object} is missing")]
    MissingVideoObject { kind: &'static str, object: u32 },
    #[error("direct3d capture duplicates PSDB binding for object {object}")]
    DuplicatePsdbBinding { object: u32 },
    #[error("direct3d capture duplicates state object database {database}")]
    DuplicateStateObjectDatabase { database: u32 },
    #[error("direct3d capture duplicates shader debug file {path}")]
    DuplicateDebugFile { path: String },
    #[error("direct3d capture state object database {database} is missing")]
    MissingStateObjectDatabase { database: u32 },
    #[error("direct3d state object database: {0}")]
    StateObjectDatabase(String),
    #[error("direct3d capture frame {frame} duplicates its {part}")]
    DuplicateFramePart { frame: u32, part: &'static str },
    #[error("direct3d capture frame {frame} is missing its {part}")]
    IncompleteFrame { frame: u32, part: &'static str },
    #[error(
        "direct3d capture frame {frame} query result event {event} is outside its {commands} commands"
    )]
    InvalidQueryResultEvent {
        frame: u32,
        event: u32,
        commands: u32,
    },
    #[error("direct3d capture frame {frame} query result for heap {heap} is invalid: {message}")]
    InvalidQueryResult {
        frame: u32,
        heap: u32,
        message: String,
    },
    #[error("direct3d capture frame {frame} content capture statistics are inconsistent")]
    InvalidContentStats { frame: u32 },
    #[error("direct3d capture carries blocker: {0}")]
    Blocker(String),
    #[error("invalid direct3d override: {0}")]
    InvalidOverride(String),
    #[error("direct3d windows: {0}")]
    Windows(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ShaderStage {
    Vertex,
    Pixel,
    Domain,
    Hull,
    Geometry,
    Compute,
    Amplification,
    Mesh,
}

impl ShaderStage {
    pub fn parse(name: &str) -> Option<Self> {
        Some(match name {
            "vs" => Self::Vertex,
            "ps" => Self::Pixel,
            "ds" => Self::Domain,
            "hs" => Self::Hull,
            "gs" => Self::Geometry,
            "cs" => Self::Compute,
            "as" => Self::Amplification,
            "ms" => Self::Mesh,
            _ => return None,
        })
    }

    pub const fn name(self) -> &'static str {
        match self {
            Self::Vertex => "vs",
            Self::Pixel => "ps",
            Self::Domain => "ds",
            Self::Hull => "hs",
            Self::Geometry => "gs",
            Self::Compute => "cs",
            Self::Amplification => "as",
            Self::Mesh => "ms",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ShaderTarget {
    Pipeline {
        pipeline: ObjectId,
        stage: ShaderStage,
    },
    StateLibrary {
        state_object: ObjectId,
        library: u32,
    },
}

impl std::fmt::Display for ShaderTarget {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Pipeline { pipeline, stage } => {
                write!(f, "pipeline:{}:{}", pipeline.raw(), stage.name())
            }
            Self::StateLibrary {
                state_object,
                library,
            } => write!(f, "state:{}:library:{library}", state_object.raw()),
        }
    }
}

impl FromStr for ShaderTarget {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let parts: Vec<&str> = text.split(':').collect();
        match parts.as_slice() {
            ["pipeline", pipeline, stage] => {
                let pipeline = pipeline.parse::<u32>().map_err(|_| {
                    format!("shader target pipeline id {pipeline:?} is not a number")
                })?;
                let stage = ShaderStage::parse(stage).ok_or_else(|| {
                    format!("shader stage {stage:?} is not one of vs ps ds hs gs cs as ms")
                })?;
                Ok(Self::Pipeline {
                    pipeline: ObjectId::from_raw(pipeline),
                    stage,
                })
            }
            ["state", state_object, "library", library] => {
                let state_object = state_object.parse::<u32>().map_err(|_| {
                    format!("shader target state object id {state_object:?} is not a number")
                })?;
                let library = library.parse::<u32>().map_err(|_| {
                    format!("shader target library index {library:?} is not a number")
                })?;
                Ok(Self::StateLibrary {
                    state_object: ObjectId::from_raw(state_object),
                    library,
                })
            }
            _ => Err(format!(
                "shader target {text:?} must be pipeline:ID:STAGE or state:ID:library:INDEX"
            )),
        }
    }
}

fn validate_shader_bytecode(bytecode: &[u8]) -> Result<(), String> {
    if bytecode.len() < 32 {
        return Err(format!(
            "carries {} bytes, expected at least a 32 byte DXBC container",
            bytecode.len()
        ));
    }
    if &bytecode[..4] != b"DXBC" {
        return Err("is not a DXBC container".to_owned());
    }
    Ok(())
}

fn replace_shader_slot(
    stage: ShaderStage,
    slot: &mut Vec<u8>,
    bytecode: Vec<u8>,
) -> Result<(), String> {
    if slot.is_empty() {
        return Err(format!("pipeline has no {} shader", stage.name()));
    }
    *slot = bytecode;
    Ok(())
}

fn replace_pipeline_shader(
    desc: &mut md::PipelineDesc,
    stage: ShaderStage,
    bytecode: Vec<u8>,
) -> Result<(), String> {
    match desc {
        md::PipelineDesc::Graphics(graphics) => match stage {
            ShaderStage::Vertex => replace_shader_slot(stage, &mut graphics.vs, bytecode),
            ShaderStage::Pixel => replace_shader_slot(stage, &mut graphics.ps, bytecode),
            ShaderStage::Domain => replace_shader_slot(stage, &mut graphics.ds, bytecode),
            ShaderStage::Hull => replace_shader_slot(stage, &mut graphics.hs, bytecode),
            ShaderStage::Geometry => replace_shader_slot(stage, &mut graphics.gs, bytecode),
            _ => Err(format!("graphics pipeline has no {} shader", stage.name())),
        },
        md::PipelineDesc::Compute(compute) => {
            if stage == ShaderStage::Compute {
                replace_shader_slot(stage, &mut compute.cs, bytecode)
            } else {
                Err(format!("compute pipeline has no {} shader", stage.name()))
            }
        }
        md::PipelineDesc::Stream(stream) => {
            let matches = |subobject: &md::PipelineSubobject| {
                matches!(
                    (stage, subobject),
                    (ShaderStage::Vertex, md::PipelineSubobject::VertexShader(_))
                        | (ShaderStage::Pixel, md::PipelineSubobject::PixelShader(_))
                        | (ShaderStage::Domain, md::PipelineSubobject::DomainShader(_))
                        | (ShaderStage::Hull, md::PipelineSubobject::HullShader(_))
                        | (
                            ShaderStage::Geometry,
                            md::PipelineSubobject::GeometryShader(_)
                        )
                        | (
                            ShaderStage::Compute,
                            md::PipelineSubobject::ComputeShader(_)
                        )
                        | (
                            ShaderStage::Amplification,
                            md::PipelineSubobject::AmplificationShader(_)
                        )
                        | (ShaderStage::Mesh, md::PipelineSubobject::MeshShader(_))
                )
            };
            let indices: Vec<usize> = stream
                .subobjects
                .iter()
                .enumerate()
                .filter(|(_, subobject)| matches(subobject))
                .map(|(index, _)| index)
                .collect();
            if indices.is_empty() {
                return Err(format!(
                    "pipeline state stream has no {} shader",
                    stage.name()
                ));
            }
            if indices.len() > 1 {
                return Err(format!(
                    "pipeline state stream carries {} {} shaders",
                    indices.len(),
                    stage.name()
                ));
            }
            let subobject = &mut stream.subobjects[indices[0]];
            match subobject {
                md::PipelineSubobject::VertexShader(bytes)
                | md::PipelineSubobject::PixelShader(bytes)
                | md::PipelineSubobject::DomainShader(bytes)
                | md::PipelineSubobject::HullShader(bytes)
                | md::PipelineSubobject::GeometryShader(bytes)
                | md::PipelineSubobject::ComputeShader(bytes)
                | md::PipelineSubobject::AmplificationShader(bytes)
                | md::PipelineSubobject::MeshShader(bytes) => {
                    *bytes = bytecode;
                    Ok(())
                }
                _ => unreachable!("matched shader subobject"),
            }
        }
    }
}

#[derive(Clone, Debug)]
pub struct Resource {
    pub id: ObjectId,
    pub name: String,
    pub resource: md::ResourceDesc,
    pub created: u32,
}

#[derive(Clone, Copy, Debug)]
pub struct Queue {
    pub desc: md::QueueDesc,
    pub timestamp_frequency: u64,
}

#[derive(Clone, Debug)]
pub struct StateObjectDatabase {
    pub path: String,
    pub desc: md::StateObjectDatabaseDesc,
    pub operations: Vec<md::StateObjectDatabaseOperation>,
}

#[derive(Clone, Debug, Default)]
pub struct Frame {
    pub submissions: Vec<md::Submission>,
    pub present: Option<md::Present>,
    pub fence_values: BTreeMap<ObjectId, u64>,
    pub resource_states: BTreeMap<ObjectId, Vec<u32>>,
    pub resource_layouts: BTreeMap<ObjectId, Vec<Option<u32>>>,
    pub query_results: Vec<md::QueryResult>,
    pub event_stacks: BTreeMap<u32, u32>,
    pub begun: bool,
    pub ended: bool,
}

impl Frame {
    pub fn commands(&self) -> impl Iterator<Item = &md::Command> {
        self.command_lists().flatten()
    }

    pub fn command_lists(&self) -> impl Iterator<Item = &[md::Command]> {
        self.submissions
            .iter()
            .filter_map(|submission| match submission {
                md::Submission::Execute { commands, .. } => Some(commands.as_slice()),
                _ => None,
            })
    }

    pub fn command_owners(&self) -> impl Iterator<Item = (u32, u64)> + '_ {
        self.submissions
            .iter()
            .enumerate()
            .filter_map(|(index, submission)| match submission {
                md::Submission::Execute {
                    queue, commands, ..
                } => {
                    let sequence = index as u64 + 1;
                    Some(std::iter::repeat_n((queue.raw(), sequence), commands.len()))
                }
                _ => None,
            })
            .flatten()
    }
}

#[derive(Clone, Debug)]
pub struct Capture {
    pub info: Option<md::CaptureInfo>,
    pub environment: CaptureEnvironment,
    pub device: Option<md::DeviceInfo>,
    pub runtime: Option<md::RuntimeInfo>,
    pub depth_uav: Option<md::DepthUavSupport>,
    pub debug_break: Option<md::DebugBreakSupport>,
    pub byte_offset_views: Option<md::ByteOffsetViewsSupport>,
    pub variable_group_shared: Option<md::VariableGroupSharedLimits>,
    pub raytracing2: Option<md::Raytracing2Support>,
    pub application_identity: Option<md::ApplicationIdentity>,
    pub state_object_databases: BTreeMap<ObjectId, StateObjectDatabase>,
    pub state_object_database_capture: Option<md::StateObjectDatabaseCapture>,
    pub names: BTreeMap<ObjectId, String>,
    pub annotation_mode: Option<u32>,
    pub driver_messages: Option<bool>,
    pub dump_file: Option<md::DumpFileConfig>,
    pub resources: BTreeMap<ObjectId, Resource>,
    pub root_signatures: BTreeMap<ObjectId, md::RootSignature>,
    pub pipelines: BTreeMap<ObjectId, md::PipelineDesc>,
    pub descriptor_heaps: BTreeMap<ObjectId, md::DescriptorHeapDesc>,
    pub queues: BTreeMap<ObjectId, Queue>,
    pub fences: BTreeMap<ObjectId, md::FenceDesc>,
    pub heaps: BTreeMap<ObjectId, md::HeapDesc>,
    pub query_heaps: BTreeMap<ObjectId, md::QueryHeapDesc>,
    pub command_signatures: BTreeMap<ObjectId, md::CommandSignature>,
    pub swapchains: BTreeMap<ObjectId, md::SwapchainDesc>,
    pub state_objects: BTreeMap<ObjectId, md::StateObject>,
    pub meta_commands: BTreeMap<ObjectId, md::MetaCommand>,
    pub protected_sessions: BTreeMap<ObjectId, md::ProtectedSessionDesc>,
    pub protected_objects: BTreeMap<ObjectId, ObjectId>,
    pub shader_cache_sessions: BTreeMap<ObjectId, md::ShaderCacheSessionDesc>,
    pub video_objects: BTreeMap<ObjectId, md::VideoObject>,
    pub video_prestate: Vec<md::VideoPrestate>,
    pub acceleration_prestate: Vec<md::Command>,
    pub acceleration_contents: BTreeMap<u32, Vec<md::AccelerationContent>>,
    pub psdb_bindings: BTreeMap<ObjectId, Option<md::PsdbBinding>>,
    pub state_object_identifiers: BTreeMap<(ObjectId, md::IdentifierKind, String), Vec<u8>>,
    pub buffer_addresses: BTreeMap<ObjectId, u64>,
    pub tile_mappings: Vec<(u32, md::TileMappingOperation)>,
    pub descriptors: BTreeMap<(u32, md::DescriptorRef), md::Descriptor>,
    pub frames: BTreeMap<u32, Frame>,
    pub contents: BTreeMap<(u32, ObjectId, ContentStage), Vec<u8>>,
    pub sparse_contents: BTreeMap<(u32, ObjectId, ContentStage), Vec<md::SparseContentChunk>>,
    pub content_reuses_start: BTreeSet<(u32, ObjectId)>,
    pub content_reuses: godray_model::ContentReuseMap,
    pub content_part_reuses: godray_model::ContentPartReuseMap,
    pub content_stats: BTreeMap<u32, ContentCaptureStats>,
    pub shader_overrides: BTreeSet<ShaderTarget>,
    pub event_edits: BTreeMap<(u32, u32, ObjectId), Vec<u8>>,
    pub stacks: BTreeMap<u32, CallStack>,
    pub resource_stacks: BTreeMap<ObjectId, u32>,
    pub annotations: Annotations,
    pub faults: Vec<md::D3dFaultReport>,
    pub diagnostics: Vec<godray_model::DiagnosticMessage>,
    pub debug_files: BTreeMap<String, Vec<u8>>,
    pub blockers: Vec<String>,
    pub warnings: Vec<String>,
    pub stats: CaptureStats,
    pub file_bytes: u64,
    pub stored_bytes: u64,
    pub chunks: u64,
    pub path: PathBuf,
}

impl Capture {
    pub fn load(path: &Path, verification: Verification) -> Result<Self, Error> {
        Self::load_with(path, verification, true)
    }

    pub fn load_unannotated(path: &Path, verification: Verification) -> Result<Self, Error> {
        Self::load_with(path, verification, false)
    }

    fn load_with(
        path: &Path,
        verification: Verification,
        apply_annotations: bool,
    ) -> Result<Self, Error> {
        let mut reader = CaptureReader::open(path, verification)?;
        let api = reader.api();
        if api != GraphicsApi::Direct3D12 {
            return Err(Error::WrongApi(api));
        }
        let mut capture = Self {
            info: None,
            environment: CaptureEnvironment::current(),
            device: None,
            runtime: None,
            depth_uav: None,
            debug_break: None,
            byte_offset_views: None,
            variable_group_shared: None,
            raytracing2: None,
            application_identity: None,
            state_object_databases: BTreeMap::new(),
            state_object_database_capture: None,
            names: BTreeMap::new(),
            annotation_mode: None,
            driver_messages: None,
            dump_file: None,
            resources: BTreeMap::new(),
            root_signatures: BTreeMap::new(),
            pipelines: BTreeMap::new(),
            descriptor_heaps: BTreeMap::new(),
            queues: BTreeMap::new(),
            fences: BTreeMap::new(),
            heaps: BTreeMap::new(),
            query_heaps: BTreeMap::new(),
            command_signatures: BTreeMap::new(),
            swapchains: BTreeMap::new(),
            state_objects: BTreeMap::new(),
            meta_commands: BTreeMap::new(),
            protected_sessions: BTreeMap::new(),
            protected_objects: BTreeMap::new(),
            shader_cache_sessions: BTreeMap::new(),
            video_objects: BTreeMap::new(),
            video_prestate: Vec::new(),
            acceleration_prestate: Vec::new(),
            acceleration_contents: BTreeMap::new(),
            psdb_bindings: BTreeMap::new(),
            state_object_identifiers: BTreeMap::new(),
            buffer_addresses: BTreeMap::new(),
            tile_mappings: Vec::new(),
            descriptors: BTreeMap::new(),
            frames: BTreeMap::new(),
            contents: BTreeMap::new(),
            sparse_contents: BTreeMap::new(),
            content_reuses_start: BTreeSet::new(),
            content_reuses: godray_model::ContentReuseMap::new(),
            content_part_reuses: BTreeMap::new(),
            content_stats: BTreeMap::new(),
            shader_overrides: BTreeSet::new(),
            event_edits: BTreeMap::new(),
            stacks: BTreeMap::new(),
            resource_stacks: BTreeMap::new(),
            annotations: Annotations::default(),
            faults: Vec::new(),
            diagnostics: Vec::new(),
            debug_files: BTreeMap::new(),
            blockers: Vec::new(),
            warnings: Vec::new(),
            stats: CaptureStats {
                api,
                chunks: 0,
                stream: godray_format::StreamStats::default(),
            },
            file_bytes: 0,
            stored_bytes: 0,
            chunks: 0,
            path: path.to_owned(),
        };
        struct PendingBlock {
            frame: u32,
            stage: ContentStage,
            resource: ObjectId,
            data_len: u64,
            keys: Vec<[u8; 16]>,
        }
        struct PendingPartBlock {
            frame: u32,
            stage: ContentStage,
            resource: ObjectId,
            offset: u64,
            total: u64,
            data_len: u64,
            keys: Vec<[u8; 16]>,
        }
        let mut current_frame: u32 = 0;
        let mut environment = None;
        let mut database_transactions: BTreeMap<ObjectId, bool> = BTreeMap::new();
        let mut pending_blocks: Vec<PendingBlock> = Vec::new();
        let mut pending_part_blocks: Vec<PendingPartBlock> = Vec::new();
        let mut pending_parts: BTreeMap<
            (u32, ObjectId, ContentStage),
            Vec<godray_model::ContentFragment>,
        > = BTreeMap::new();
        while let Some(chunk) = reader.next_metadata_chunk()? {
            if chunk.id == godray_format::ids::ANNOTATION {
                capture
                    .annotations
                    .apply(&godray_model::AnnotationRecord::decode(&chunk.data)?);
                continue;
            }
            let record = match md::Record::decode(chunk.id, &chunk.data) {
                Ok(record) => record,
                Err(godray_model::Error::UnknownChunk(id)) => {
                    capture.warnings.push(format!("skipped unknown chunk {id}"));
                    continue;
                }
                Err(error) => return Err(error.into()),
            };
            match record {
                md::Record::CaptureInfo(info) => capture.info = Some(info),
                md::Record::CaptureEnvironment(info) => environment = Some(info),
                md::Record::Device(info) => capture.device = Some(info),
                md::Record::Runtime(runtime) => capture.runtime = Some(runtime),
                md::Record::DepthUavSupport(support) => capture.depth_uav = Some(support),
                md::Record::DebugBreakSupport(support) => capture.debug_break = Some(support),
                md::Record::ByteOffsetViewsSupport(support) => {
                    capture.byte_offset_views = Some(support);
                }
                md::Record::VariableGroupSharedLimits(support) => {
                    capture.variable_group_shared = Some(support);
                }
                md::Record::Raytracing2Support(support) => {
                    capture.raytracing2 = Some(support);
                }
                md::Record::ApplicationIdentity(identity) => {
                    capture.application_identity = Some(identity);
                }
                md::Record::StateObjectDatabase { id, path, desc } => {
                    if capture
                        .state_object_databases
                        .insert(
                            id,
                            StateObjectDatabase {
                                path,
                                desc,
                                operations: Vec::new(),
                            },
                        )
                        .is_some()
                    {
                        return Err(Error::DuplicateStateObjectDatabase { database: id.raw() });
                    }
                }
                md::Record::StateObjectDatabaseOperation {
                    database,
                    operation,
                } => {
                    capture.validate_database_operation(
                        &mut database_transactions,
                        database,
                        &operation,
                    )?;
                    capture
                        .state_object_databases
                        .get_mut(&database)
                        .expect("validated state object database exists")
                        .operations
                        .push(operation);
                }
                md::Record::StateObjectDatabaseCapture(config) => {
                    capture.state_object_database_capture = Some(config);
                }
                md::Record::ObjectNamed { id, name } => {
                    capture.names.insert(id, name.clone());
                    if let Some(resource) = capture.resources.get_mut(&id) {
                        resource.name = name.clone();
                        resource.resource.name = name;
                    }
                }
                md::Record::AnnotationMode(mode) => capture.annotation_mode = Some(mode),
                md::Record::DriverReportedMessages(enabled) => {
                    capture.driver_messages = Some(enabled);
                }
                md::Record::DumpFile(config) => capture.dump_file = Some(config),
                md::Record::Resource {
                    id,
                    resource,
                    created,
                } => {
                    let name = resource.name.clone();
                    if capture
                        .resources
                        .insert(
                            id,
                            Resource {
                                id,
                                name,
                                resource,
                                created,
                            },
                        )
                        .is_some()
                    {
                        return Err(Error::DuplicateResource { resource: id.raw() });
                    }
                }
                md::Record::RootSignature {
                    id,
                    mut root_signature,
                } => {
                    if root_signature.blob.is_empty()
                        && let Some(library) = &root_signature.library
                        && let Ok(blob) =
                            crate::windows::root_signature::library_root_signature_blob(library)
                    {
                        root_signature.blob = blob;
                    }
                    if capture.root_signatures.insert(id, root_signature).is_some() {
                        return Err(Error::DuplicateRootSignature {
                            root_signature: id.raw(),
                        });
                    }
                }
                md::Record::Pipeline { id, pipeline } => {
                    if capture.pipelines.insert(id, pipeline).is_some() {
                        return Err(Error::DuplicatePipeline { pipeline: id.raw() });
                    }
                }
                md::Record::DescriptorHeap { id, heap } => {
                    if capture.descriptor_heaps.insert(id, heap).is_some() {
                        return Err(Error::DuplicateDescriptorHeap { heap: id.raw() });
                    }
                }
                md::Record::Queue {
                    id,
                    queue,
                    timestamp_frequency,
                } => {
                    if capture
                        .queues
                        .insert(
                            id,
                            Queue {
                                desc: queue,
                                timestamp_frequency,
                            },
                        )
                        .is_some()
                    {
                        return Err(Error::DuplicateQueue { queue: id.raw() });
                    }
                }
                md::Record::Fence { id, fence } => {
                    if capture.fences.insert(id, fence).is_some() {
                        return Err(Error::DuplicateFence { fence: id.raw() });
                    }
                }
                md::Record::Heap { id, heap } => {
                    if capture.heaps.insert(id, heap).is_some() {
                        return Err(Error::DuplicateHeap { heap: id.raw() });
                    }
                }
                md::Record::QueryHeap { id, heap } => {
                    if capture.query_heaps.insert(id, heap).is_some() {
                        return Err(Error::DuplicateQueryHeap { heap: id.raw() });
                    }
                }
                md::Record::CommandSignature { id, signature } => {
                    if capture.command_signatures.insert(id, signature).is_some() {
                        return Err(Error::DuplicateCommandSignature {
                            signature: id.raw(),
                        });
                    }
                }
                md::Record::Swapchain { id, swapchain } => {
                    if capture.swapchains.insert(id, swapchain).is_some() {
                        return Err(Error::DuplicateSwapchain {
                            swapchain: id.raw(),
                        });
                    }
                }
                md::Record::StateObject { id, state_object } => {
                    if capture.state_objects.insert(id, state_object).is_some() {
                        return Err(Error::DuplicateStateObject {
                            state_object: id.raw(),
                        });
                    }
                }
                md::Record::MetaCommand { id, meta_command } => {
                    if capture.meta_commands.insert(id, meta_command).is_some() {
                        return Err(Error::DuplicateMetaCommand {
                            meta_command: id.raw(),
                        });
                    }
                }
                md::Record::StateObjectIdentifier(identifier) => {
                    let key = (
                        identifier.state_object,
                        identifier.kind,
                        identifier.name.clone(),
                    );
                    if capture
                        .state_object_identifiers
                        .insert(key, identifier.data)
                        .is_some()
                    {
                        return Err(Error::DuplicateStateObjectIdentifier {
                            state_object: identifier.state_object.raw(),
                            name: identifier.name,
                        });
                    }
                }
                md::Record::ProtectedSession { id, session } => {
                    if capture.protected_sessions.insert(id, session).is_some() {
                        return Err(Error::DuplicateProtectedSession { session: id.raw() });
                    }
                }
                md::Record::ProtectedObject { object, session } => {
                    if capture.protected_objects.insert(object, session).is_some() {
                        return Err(Error::DuplicateProtectedObject {
                            object: object.raw(),
                        });
                    }
                }
                md::Record::ShaderCacheSession { id, desc } => {
                    if capture.shader_cache_sessions.insert(id, desc).is_some() {
                        return Err(Error::DuplicateShaderCacheSession { session: id.raw() });
                    }
                }
                md::Record::Video { id, object } => {
                    if capture.video_objects.insert(id, object).is_some() {
                        return Err(Error::DuplicateVideoObject { object: id.raw() });
                    }
                }
                md::Record::VideoPrestate(prestate) => capture.video_prestate.push(prestate),
                md::Record::AccelerationPrestate(commands) => {
                    capture.acceleration_prestate.extend(commands)
                }
                md::Record::AccelerationContent { frame, entries } => {
                    capture
                        .acceleration_contents
                        .entry(frame)
                        .or_default()
                        .extend(entries);
                }
                md::Record::PsdbBinding { object, binding } => {
                    if capture.psdb_bindings.insert(object, binding).is_some() {
                        return Err(Error::DuplicatePsdbBinding {
                            object: object.raw(),
                        });
                    }
                }
                md::Record::BufferAddress { resource, address } => {
                    if capture.buffer_addresses.insert(resource, address).is_some() {
                        return Err(Error::DuplicateBufferAddress {
                            resource: resource.raw(),
                        });
                    }
                }
                md::Record::Descriptor {
                    frame,
                    heap,
                    index,
                    descriptor,
                } => {
                    capture
                        .descriptors
                        .insert((frame, md::DescriptorRef { heap, index }), descriptor);
                }
                md::Record::Submission { frame, submission } => {
                    capture
                        .frames
                        .entry(frame)
                        .or_default()
                        .submissions
                        .push(submission);
                }
                md::Record::FrameBegin(frame) => {
                    if frame == 0 {
                        return Err(Error::DuplicateFrame { frame });
                    }
                    let entry = capture.frames.entry(frame).or_default();
                    if entry.begun {
                        return Err(Error::DuplicateFrame { frame });
                    }
                    entry.begun = true;
                    current_frame = current_frame.max(frame);
                }
                md::Record::FrameEnd(frame) => {
                    let entry = capture.frames.entry(frame).or_default();
                    if entry.ended {
                        return Err(Error::DuplicateFramePart {
                            frame,
                            part: "end marker",
                        });
                    }
                    entry.ended = true;
                }
                md::Record::Present { frame, present } => {
                    let entry = capture.frames.entry(frame).or_default();
                    if entry.present.is_some() {
                        return Err(Error::DuplicateFramePart {
                            frame,
                            part: "present",
                        });
                    }
                    entry.present = Some(present);
                }
                md::Record::QueryResult { frame, result } => {
                    let entry = capture.frames.entry(frame).or_default();
                    entry.query_results.push(result);
                }
                md::Record::FenceValue {
                    frame,
                    fence,
                    value,
                } => {
                    let entry = capture.frames.entry(frame).or_default();
                    if entry.fence_values.insert(fence, value).is_some() {
                        return Err(Error::DuplicateFramePart {
                            frame,
                            part: "fence value",
                        });
                    }
                }
                md::Record::TileMapping { frame, operation } => {
                    capture.tile_mappings.push((frame, operation));
                }
                md::Record::ResourceState {
                    frame,
                    resource,
                    states,
                } => {
                    let entry = capture.frames.entry(frame).or_default();
                    if entry.resource_states.insert(resource, states).is_some() {
                        return Err(Error::DuplicateFramePart {
                            frame,
                            part: "resource state",
                        });
                    }
                }
                md::Record::ResourceLayout {
                    frame,
                    resource,
                    layouts,
                } => {
                    let entry = capture.frames.entry(frame).or_default();
                    if entry.resource_layouts.insert(resource, layouts).is_some() {
                        return Err(Error::DuplicateFramePart {
                            frame,
                            part: "resource layout",
                        });
                    }
                }
                md::Record::Content {
                    frame,
                    stage,
                    resource,
                    data,
                } => {
                    capture.contents.insert((frame, resource, stage), data);
                }
                md::Record::ContentBlocks {
                    frame,
                    stage,
                    resource,
                    data_len,
                    keys,
                } => {
                    pending_blocks.push(PendingBlock {
                        frame,
                        stage,
                        resource,
                        data_len,
                        keys,
                    });
                }
                md::Record::ContentPart {
                    frame,
                    stage,
                    resource,
                    offset,
                    total,
                    data,
                } => {
                    pending_parts
                        .entry((frame, resource, stage))
                        .or_default()
                        .push(godray_model::ContentFragment::data(offset, total, data));
                }
                md::Record::ContentPartBlocks {
                    frame,
                    stage,
                    resource,
                    offset,
                    total,
                    data_len,
                    keys,
                } => {
                    pending_part_blocks.push(PendingPartBlock {
                        frame,
                        stage,
                        resource,
                        offset,
                        total,
                        data_len,
                        keys,
                    });
                }
                md::Record::SparseContent {
                    frame,
                    stage,
                    resource,
                    total,
                    chunks,
                } => {
                    let size = capture.resources.get(&resource).map(|entry| {
                        if let md::ResourceKind::Buffer { size } = entry.resource.kind {
                            size
                        } else {
                            total
                        }
                    });
                    if let Some(size) = size
                        && size != total
                    {
                        return Err(Error::Windows(format!(
                            "Direct3D 12 sparse content for resource {} has total {total}, expected {size}",
                            resource.raw()
                        )));
                    }
                    let mut end = 0u64;
                    for chunk in &chunks {
                        if chunk.offset < end
                            || chunk.offset.checked_add(chunk.data.len() as u64) > Some(total)
                        {
                            return Err(Error::Windows(format!(
                                "Direct3D 12 sparse content for resource {} has an invalid chunk at offset {}",
                                resource.raw(),
                                chunk.offset
                            )));
                        }
                        end = chunk.offset + chunk.data.len() as u64;
                    }
                    capture
                        .sparse_contents
                        .insert((frame, resource, stage), chunks);
                }
                md::Record::ContentReuse(reuse) => {
                    if !capture.resources.contains_key(&reuse.resource) {
                        return Err(Error::MissingResource {
                            resource: reuse.resource.raw(),
                        });
                    }
                    if capture
                        .content_reuses
                        .insert((reuse.frame, reuse.resource, reuse.stage), reuse.source)
                        .is_some()
                    {
                        return Err(Error::DuplicateFramePart {
                            frame: reuse.frame,
                            part: "content reuse",
                        });
                    }
                    if reuse.stage == ContentStage::End
                        && reuse.source
                            == godray_model::ContentSource::new(reuse.frame, ContentStage::Start)
                    {
                        capture
                            .content_reuses_start
                            .insert((reuse.frame, reuse.resource));
                    }
                }
                md::Record::ContentPartReuse(reuse) => {
                    if !capture.resources.contains_key(&reuse.resource) {
                        return Err(Error::MissingResource {
                            resource: reuse.resource.raw(),
                        });
                    }
                    pending_parts
                        .entry((reuse.frame, reuse.resource, reuse.stage))
                        .or_default()
                        .push(godray_model::ContentFragment::reuse(reuse));
                }
                md::Record::ContentStats { frame, stats } => {
                    if !stats.is_consistent() {
                        return Err(Error::InvalidContentStats { frame });
                    }
                    capture
                        .content_stats
                        .entry(frame)
                        .and_modify(|entry| entry.merge(&stats))
                        .or_insert(stats);
                }
                md::Record::Fault(report) => capture.faults.push(report),
                md::Record::Diagnostic(message) => capture.diagnostics.push(message),
                md::Record::DebugFile(file) => {
                    if capture
                        .debug_files
                        .insert(file.path.clone(), file.data)
                        .is_some()
                    {
                        return Err(Error::DuplicateDebugFile { path: file.path });
                    }
                }
                md::Record::Blocker(reason) => capture.blockers.push(reason),
                md::Record::Warning(reason) => capture.warnings.push(reason),
                md::Record::CallStack { id, stack } => {
                    capture.stacks.insert(id, stack);
                }
                md::Record::ResourceStack { resource, stack } => {
                    capture.resource_stacks.insert(resource, stack);
                }
                md::Record::EventStacks {
                    frame,
                    first,
                    stacks,
                } => {
                    let entry = capture.frames.entry(frame).or_default();
                    for (offset, stack) in stacks.into_iter().enumerate() {
                        if stack != 0 {
                            let event = first.saturating_add(offset as u32);
                            entry.event_stacks.insert(event, stack);
                        }
                    }
                }
            }
        }
        for PendingBlock {
            frame,
            stage,
            resource,
            data_len,
            keys,
        } in pending_blocks
        {
            let data = godray_format::content::resolve_dedup_content(&mut reader, data_len, &keys)?;
            capture.contents.insert((frame, resource, stage), data);
        }
        for PendingPartBlock {
            frame,
            stage,
            resource,
            offset,
            total,
            data_len,
            keys,
        } in pending_part_blocks
        {
            let data = godray_format::content::resolve_dedup_content(&mut reader, data_len, &keys)?;
            pending_parts
                .entry((frame, resource, stage))
                .or_default()
                .push(godray_model::ContentFragment::data(offset, total, data));
        }
        capture.content_part_reuses = godray_model::resolve_content_fragments(
            pending_parts,
            &mut capture.contents,
            &capture.content_reuses,
        )
        .map_err(|error| Error::Windows(format!("Direct3D 12 {error}")))?;
        for (&(frame, resource, stage), &source) in &capture.content_reuses {
            if !capture.resources.contains_key(&resource) {
                return Err(Error::MissingResource {
                    resource: resource.raw(),
                });
            }
            if let Err(message) = godray_model::validate_content_reuse(
                &capture.contents,
                &capture.content_reuses,
                resource,
                frame,
                stage,
                source,
            ) {
                return Err(Error::Windows(format!(
                    "Direct3D 12 frame {frame} content reuse for resource {} at {stage} is invalid: {message}",
                    resource.raw()
                )));
            }
        }
        if apply_annotations {
            for (object, name) in capture.annotations.renames() {
                capture.names.insert(*object, name.clone());
                if let Some(resource) = capture.resources.get_mut(object) {
                    resource.name = name.clone();
                    resource.resource.name = name.clone();
                }
            }
        }
        let stats = reader.stats();
        capture.stats = stats;
        capture.file_bytes = reader.file_len();
        capture.stored_bytes = stats.stream.stored_bytes;
        capture.chunks = stats.chunks;
        for (&frame, entry) in &capture.frames {
            if !entry.begun {
                return Err(Error::IncompleteFrame {
                    frame,
                    part: "begin marker",
                });
            }
            if !entry.ended {
                return Err(Error::IncompleteFrame {
                    frame,
                    part: "end marker",
                });
            }
            if entry.submissions.is_empty() && entry.present.is_none() {
                return Err(Error::IncompleteFrame {
                    frame,
                    part: "submission",
                });
            }
        }
        for (_, reference) in capture.descriptors.keys() {
            if !capture.descriptor_heaps.contains_key(&reference.heap) {
                return Err(Error::MissingDescriptorHeap {
                    heap: reference.heap.raw(),
                });
            }
        }
        for descriptor in capture.descriptors.values() {
            capture.require_descriptor_content(descriptor)?;
            capture.validate_depth_uav_descriptor(descriptor)?;
            capture.validate_byte_offset_view_descriptor(descriptor)?;
        }
        for resource in capture.resources.values() {
            if let md::ResourcePlacement::Placed { heap, .. } = resource.resource.placement {
                capture.require_memory_heap(heap)?;
            }
        }
        for (_, operation) in &capture.tile_mappings {
            capture.validate_tile_mapping(operation)?;
        }
        for &resource in capture.buffer_addresses.keys() {
            capture.require_resource(resource)?;
        }
        for (&meta_command, entry) in &capture.meta_commands {
            if !entry.creation.references.is_empty() {
                capture.validate_meta_payload(None, &entry.creation, None)?;
            }
            let _ = meta_command;
        }
        for (&state_object, entry) in &capture.state_objects {
            if let Some(base) = entry.base {
                capture.require_state_object(base)?;
            }
            capture.validate_state_object_desc(state_object)?;
        }
        for (&object, video) in &capture.video_objects {
            if let Some(session) = video.protected_session()
                && !capture.protected_sessions.contains_key(&session)
            {
                return Err(Error::MissingObject {
                    kind: "protected session",
                    id: session.raw(),
                });
            }
            match video {
                md::VideoObject::Encoder { desc, .. } => {
                    if desc.configuration.codec() != desc.codec {
                        return Err(Error::Windows(format!(
                            "direct3d video encoder {} configuration does not match codec",
                            object.raw()
                        )));
                    }
                }
                md::VideoObject::EncoderHeap { desc, .. } => {
                    let level_codec = match desc.level {
                        md::VideoEncoderLevel::H264(_) => md::VIDEO_ENCODER_CODEC_H264,
                        md::VideoEncoderLevel::Hevc { .. } => md::VIDEO_ENCODER_CODEC_HEVC,
                        md::VideoEncoderLevel::Av1 { .. } => md::VIDEO_ENCODER_CODEC_AV1,
                    };
                    if level_codec != desc.codec || desc.resolutions.is_empty() {
                        return Err(Error::Windows(format!(
                            "direct3d video encoder heap {} descriptor is inconsistent",
                            object.raw()
                        )));
                    }
                }
                md::VideoObject::ExtensionCommand { parameters, .. } => {
                    capture.validate_video_payload(
                        parameters,
                        &format!("extension command {} creation", object.raw()),
                    )?;
                }
                _ => {}
            }
        }
        for (&pipeline, desc) in &capture.pipelines {
            if let md::PipelineDesc::Stream(stream) = desc {
                for subobject in &stream.subobjects {
                    if let md::PipelineSubobject::Psdb {
                        session: Some(session),
                        ..
                    } = subobject
                    {
                        capture.require_shader_cache_session(*session)?;
                    }
                }
            }
            let _ = pipeline;
        }
        for (&object, binding) in &capture.psdb_bindings {
            if !capture.pipelines.contains_key(&object)
                && !capture.state_objects.contains_key(&object)
            {
                return Err(Error::MissingObject {
                    kind: "pipeline or state object",
                    id: object.raw(),
                });
            }
            if let Some(binding) = binding {
                capture.require_shader_cache_session(binding.session)?;
            }
        }
        for ((state_object, _, _), data) in &capture.state_object_identifiers {
            capture.require_state_object(*state_object)?;
            if data.is_empty() {
                return Err(Error::Windows(format!(
                    "direct3d state object {state_object} identifier is empty"
                )));
            }
        }
        let frames: Vec<u32> = capture.frames.keys().copied().collect();
        for frame in frames {
            let entry = capture
                .frames
                .get(&frame)
                .expect("enumerated frame exists")
                .clone();
            let mut descriptors: BTreeSet<md::DescriptorRef> = capture
                .descriptors_for_frame(frame)
                .keys()
                .copied()
                .collect();
            for submission in &entry.submissions {
                capture.validate_submission(frame, submission, &mut descriptors)?;
            }
            if let Some(present) = entry.present {
                capture.require_swapchain(present.swapchain)?;
                capture.require_resource(present.image)?;
                if capture.resource(present.image)?.created > frame {
                    return Err(Error::MissingResource {
                        resource: present.image.raw(),
                    });
                }
            }
            for fence in entry.fence_values.keys() {
                capture.require_fence(*fence)?;
            }
            for (resource, states) in &entry.resource_states {
                capture.require_resource(*resource)?;
                let expected = capture
                    .resources
                    .get(resource)
                    .map(|entry| entry.resource.subresource_count() as usize)
                    .unwrap_or(0);
                if states.len() != expected {
                    return Err(Error::Windows(format!(
                        "direct3d frame {frame} resource {} has {} captured states, expected {expected}",
                        resource.raw(),
                        states.len()
                    )));
                }
            }
            for (resource, layouts) in &entry.resource_layouts {
                capture.require_resource(*resource)?;
                let expected = capture
                    .resources
                    .get(resource)
                    .map(|entry| entry.resource.subresource_count() as usize)
                    .unwrap_or(0);
                if layouts.len() != expected {
                    return Err(Error::Windows(format!(
                        "direct3d frame {frame} resource {} has {} captured layouts, expected {expected}",
                        resource.raw(),
                        layouts.len()
                    )));
                }
            }
            let commands = u32::try_from(entry.commands().count()).unwrap_or(u32::MAX);
            for result in &entry.query_results {
                capture.require_query_heap(result.heap)?;
                let heap = &capture.query_heaps[&result.heap];
                if result.event == 0 || result.event > commands {
                    return Err(Error::InvalidQueryResultEvent {
                        frame,
                        event: result.event,
                        commands,
                    });
                }
                if result.index >= heap.count {
                    return Err(Error::InvalidQueryResult {
                        frame,
                        heap: result.heap.raw(),
                        message: format!(
                            "query index {} is outside the {} heap slots",
                            result.index, heap.count
                        ),
                    });
                }
                if result.counters == 0 || result.values.len() != result.counters as usize {
                    return Err(Error::InvalidQueryResult {
                        frame,
                        heap: result.heap.raw(),
                        message: format!(
                            "{} values do not match {} counters",
                            result.values.len(),
                            result.counters
                        ),
                    });
                }
            }
        }
        capture.environment = environment.ok_or(Error::MissingEnvironment)?;
        Ok(capture)
    }

    fn validate_submission(
        &self,
        frame: u32,
        submission: &md::Submission,
        descriptors: &mut BTreeSet<md::DescriptorRef>,
    ) -> Result<(), Error> {
        if let md::Submission::HostWrite {
            resource,
            offset,
            data,
        } = submission
        {
            let entry = self.resource(*resource)?;
            if entry.created > frame {
                return Err(Error::MissingResource {
                    resource: resource.raw(),
                });
            }
            let size = entry.resource.buffer_size().unwrap_or(0);
            if offset.saturating_add(data.len() as u64) > size {
                return Err(Error::Windows(format!(
                    "direct3d frame {frame} host write to resource {} exceeds its {size}-byte buffer",
                    resource.raw()
                )));
            }
            return Ok(());
        }
        if let md::Submission::HostTextureWrite {
            resource,
            subresource,
            destination_box,
            row_pitch,
            depth_pitch,
            data,
        } = submission
        {
            let entry = self.resource(*resource)?;
            if entry.created > frame {
                return Err(Error::MissingResource {
                    resource: resource.raw(),
                });
            }
            if entry.resource.is_buffer() {
                return Err(Error::Windows(format!(
                    "direct3d frame {frame} host texture write targets buffer resource {}",
                    resource.raw()
                )));
            }
            crate::subresource::validate_write(
                &entry.resource,
                *subresource,
                destination_box.as_ref(),
                *row_pitch,
                *depth_pitch,
                data,
            )
            .map_err(|message| {
                Error::Windows(format!(
                    "direct3d frame {frame} host texture write to resource {} subresource {subresource} is invalid: {message}",
                    resource.raw()
                ))
            })?;
            return Ok(());
        }
        if let md::Submission::VideoEncoderCpuResolve {
            encoder,
            input,
            output,
        } = submission
        {
            let Some(md::VideoObject::Encoder { desc, .. }) = self.video_objects.get(encoder)
            else {
                return Err(Error::MissingVideoObject {
                    kind: "video encoder",
                    object: encoder.raw(),
                });
            };
            if input.configuration.codec() != desc.codec {
                return Err(Error::Windows(format!(
                    "direct3d frame {frame} encoder CPU resolve configuration does not match encoder {} codec",
                    encoder.raw()
                )));
            }
            self.validate_video_metadata_buffer(
                &input.hw_metadata,
                "encoder CPU resolve hardware metadata",
            )?;
            let _ = output;
            return Ok(());
        }
        if let md::Submission::VideoDeviceExecuteExtensionCommand {
            extension_command,
            parameters,
            output,
        } = submission
        {
            match self.video_objects.get(extension_command) {
                Some(md::VideoObject::ExtensionCommand { .. }) => {}
                _ => {
                    return Err(Error::MissingVideoObject {
                        kind: "video extension command",
                        object: extension_command.raw(),
                    });
                }
            }
            self.validate_video_payload(parameters, "device extension command parameters")?;
            self.validate_video_payload(output, "device extension command output")?;
            let _ = frame;
            return Ok(());
        }
        self.require_queue(submission.queue())?;
        match submission {
            md::Submission::Execute { commands, .. } => {
                for command in commands {
                    self.validate_command(frame, command, descriptors)?;
                }
            }
            md::Submission::HostWrite { .. }
            | md::Submission::HostTextureWrite { .. }
            | md::Submission::VideoEncoderCpuResolve { .. }
            | md::Submission::VideoDeviceExecuteExtensionCommand { .. } => {}
            md::Submission::Signal { fence, .. } | md::Submission::Wait { fence, .. } => {
                self.require_fence(*fence)?;
            }
            md::Submission::Marker { .. } => {}
            md::Submission::UpdateTileMappings { update, .. } => {
                self.require_resource(update.resource)?;
                if let Some(heap) = update.heap {
                    self.require_memory_heap(heap)?;
                }
            }
            md::Submission::CopyTileMappings { copy, .. } => {
                self.require_resource(copy.destination)?;
                self.require_resource(copy.source)?;
            }
        }
        Ok(())
    }

    fn validate_tile_mapping(&self, operation: &md::TileMappingOperation) -> Result<(), Error> {
        match operation {
            md::TileMappingOperation::Update(update) => {
                self.require_resource(update.resource)?;
                if let Some(heap) = update.heap {
                    self.require_memory_heap(heap)?;
                }
            }
            md::TileMappingOperation::Copy(copy) => {
                self.require_resource(copy.destination)?;
                self.require_resource(copy.source)?;
            }
        }
        Ok(())
    }

    fn validate_command(
        &self,
        frame: u32,
        command: &md::Command,
        descriptors: &mut BTreeSet<md::DescriptorRef>,
    ) -> Result<(), Error> {
        match command {
            md::Command::Barrier(md::ResourceBarrier::Transition { resource, .. }) => {
                self.require_resource(*resource)?;
            }
            md::Command::Barrier(md::ResourceBarrier::Uav {
                resource: Some(resource),
            }) => {
                self.require_resource(*resource)?;
            }
            md::Command::Barrier(md::ResourceBarrier::Aliasing { before, after }) => {
                if let Some(resource) = before {
                    self.require_resource(*resource)?;
                }
                if let Some(resource) = after {
                    self.require_resource(*resource)?;
                }
            }
            md::Command::Barrier(md::ResourceBarrier::Uav { resource: None }) => {}
            md::Command::CopyBufferRegion {
                destination,
                source,
                ..
            }
            | md::Command::CopyResource {
                destination,
                source,
            } => {
                self.require_resource(*destination)?;
                self.require_resource(*source)?;
            }
            md::Command::CopyTextureRegion {
                destination,
                source,
                ..
            } => {
                self.require_copy_location(destination)?;
                self.require_copy_location(source)?;
            }
            md::Command::SetPipelineState {
                pipeline: Some(pipeline),
            } => {
                if !self.pipelines.contains_key(pipeline) {
                    return Err(Error::MissingPipeline {
                        pipeline: pipeline.raw(),
                    });
                }
            }
            md::Command::SetPipelineState { pipeline: None }
            | md::Command::ClearState { pipeline: None }
            | md::Command::Marker(_) => {}
            md::Command::ClearState {
                pipeline: Some(pipeline),
            } => {
                if !self.pipelines.contains_key(pipeline) {
                    return Err(Error::MissingPipeline {
                        pipeline: pipeline.raw(),
                    });
                }
            }
            md::Command::SetDescriptorHeaps { heaps } => {
                for heap in heaps {
                    self.require_descriptor_heap(*heap)?;
                }
            }
            md::Command::SetGraphicsRootSignature {
                root_signature: Some(root),
            }
            | md::Command::SetComputeRootSignature {
                root_signature: Some(root),
            } => {
                if !self.root_signatures.contains_key(root) {
                    return Err(Error::MissingRootSignature {
                        root_signature: root.raw(),
                    });
                }
            }
            md::Command::SetGraphicsRootSignature {
                root_signature: None,
            }
            | md::Command::SetComputeRootSignature {
                root_signature: None,
            } => {}
            md::Command::SetGraphicsRootDescriptorTable { base, .. }
            | md::Command::SetComputeRootDescriptorTable { base, .. } => {
                self.require_descriptor_bounds(*base, 1)?;
            }
            md::Command::SetGraphicsRootBufferView { resource, .. }
            | md::Command::SetComputeRootBufferView { resource, .. } => {
                if !resource.is_none() {
                    self.require_resource(*resource)?;
                }
            }
            md::Command::IASetVertexBuffers { views, .. } => {
                for view in views {
                    self.require_resource(view.resource)?;
                }
            }
            md::Command::IASetIndexBuffer { view } => {
                if let Some(view) = view {
                    self.require_resource(view.resource)?;
                }
            }
            md::Command::SOSetTargets { targets, .. } => {
                for target in targets {
                    self.require_resource(target.buffer)?;
                    self.require_resource(target.filled_size_buffer)?;
                }
            }
            md::Command::OMSetRenderTargets {
                render_targets,
                depth_stencil,
            } => {
                for target in render_targets {
                    self.require_descriptor_ref_in(frame, *target, descriptors)?;
                }
                if let Some(target) = depth_stencil {
                    self.require_descriptor_ref_in(frame, *target, descriptors)?;
                }
            }
            md::Command::ClearDepthStencilView { view, .. }
            | md::Command::ClearRenderTargetView { view, .. } => {
                self.require_descriptor_ref_in(frame, *view, descriptors)?;
            }
            md::Command::ClearUnorderedAccessViewUint {
                gpu_view,
                cpu_view,
                resource,
                ..
            }
            | md::Command::ClearUnorderedAccessViewFloat {
                gpu_view,
                cpu_view,
                resource,
                ..
            } => {
                self.require_descriptor_ref_in(frame, *gpu_view, descriptors)?;
                self.require_descriptor_ref_in(frame, *cpu_view, descriptors)?;
                self.require_resource(*resource)?;
            }
            md::Command::ResolveSubresource {
                destination,
                source,
                ..
            } => {
                self.require_resource(*destination)?;
                self.require_resource(*source)?;
            }
            md::Command::ExecuteIndirect {
                command_signature,
                argument_buffer,
                count_buffer,
                ..
            } => {
                self.require_command_signature(*command_signature)?;
                self.require_resource(*argument_buffer)?;
                if let Some(buffer) = count_buffer {
                    self.require_resource(*buffer)?;
                }
            }
            md::Command::BeginQuery { heap, .. } | md::Command::EndQuery { heap, .. } => {
                self.require_query_heap(*heap)?;
            }
            md::Command::ResolveQueryData {
                heap, destination, ..
            } => {
                self.require_query_heap(*heap)?;
                self.require_resource(*destination)?;
            }
            md::Command::SetPredication {
                buffer: Some(buffer),
                ..
            } => {
                self.require_resource(*buffer)?;
            }
            md::Command::SetPredication { buffer: None, .. } => {}
            md::Command::CopyTiles {
                resource, buffer, ..
            } => {
                self.require_resource(*resource)?;
                self.require_resource(*buffer)?;
            }
            md::Command::SetGraphicsRoot32BitConstant { .. }
            | md::Command::SetComputeRoot32BitConstant { .. }
            | md::Command::SetGraphicsRoot32BitConstants { .. }
            | md::Command::SetComputeRoot32BitConstants { .. }
            | md::Command::IASetPrimitiveTopology { .. }
            | md::Command::RSSetViewports { .. }
            | md::Command::RSSetScissorRects { .. }
            | md::Command::OMSetBlendFactor { .. }
            | md::Command::OMSetStencilRef { .. }
            | md::Command::OMSetDepthBounds { .. }
            | md::Command::OMSetFrontAndBackStencilRef { .. }
            | md::Command::SetSamplePositions { .. }
            | md::Command::SetViewInstanceMask { .. }
            | md::Command::RSSetShadingRate { .. }
            | md::Command::RSSetDepthBias { .. }
            | md::Command::IASetIndexBufferStripCutValue { .. }
            | md::Command::DrawInstanced { .. }
            | md::Command::DrawIndexedInstanced { .. }
            | md::Command::Dispatch { .. }
            | md::Command::DispatchMesh { .. } => {}
            md::Command::EnhancedBarriers { barriers } => {
                for barrier in barriers {
                    match barrier {
                        md::EnhancedBarrier::Global { .. } => {}
                        md::EnhancedBarrier::Texture { resource, .. }
                        | md::EnhancedBarrier::Buffer { resource, .. } => {
                            self.require_resource(*resource)?;
                        }
                        md::EnhancedBarrier::DescriptorHeap {
                            descriptor,
                            num_descriptors,
                            ..
                        } => {
                            self.require_descriptor_bounds(*descriptor, *num_descriptors)?;
                        }
                    }
                }
            }
            md::Command::ResolveSubresourceRegion {
                destination,
                source,
                ..
            } => {
                self.require_resource(*destination)?;
                self.require_resource(*source)?;
            }
            md::Command::RSSetShadingRateImage { resource } => {
                if let Some(resource) = resource {
                    self.require_resource(*resource)?;
                }
            }
            md::Command::WriteBufferImmediate { values, .. } => {
                for value in values {
                    self.require_resource(value.resource)?;
                }
            }
            md::Command::SetStateObject {
                state_object: Some(state_object),
            } => {
                self.require_state_object(*state_object)?;
            }
            md::Command::SetStateObject { state_object: None } => {}
            md::Command::BuildRaytracingAccelerationStructure { build } => {
                self.require_buffer_address(build.destination)?;
                if let Some(source) = build.source {
                    self.require_buffer_address(source)?;
                }
                if let Some(scratch) = build.scratch {
                    self.require_buffer_address(scratch)?;
                }
                for info in &build.postbuild {
                    self.require_buffer_address(info.destination)?;
                }
                match &build.inputs {
                    md::AccelerationStructureInputs::TopLevel { instance_descs, .. } => {
                        if let Some(address) = instance_descs {
                            self.require_buffer_address(*address)?;
                        }
                    }
                    md::AccelerationStructureInputs::BottomLevel { geometries, .. } => {
                        for geometry in geometries {
                            match geometry {
                                md::AccelerationStructureGeometry::Triangles {
                                    triangles, ..
                                } => {
                                    for address in [triangles.transform, triangles.index_buffer]
                                        .into_iter()
                                        .flatten()
                                    {
                                        self.require_buffer_address(address)?;
                                    }
                                    if let Some(buffer) = triangles.vertex_buffer {
                                        self.require_buffer_address(buffer.address)?;
                                    }
                                }
                                md::AccelerationStructureGeometry::Aabbs { aabbs, .. } => {
                                    if let Some(buffer) = aabbs.aabbs {
                                        self.require_buffer_address(buffer.address)?;
                                    }
                                }
                                md::AccelerationStructureGeometry::OmmTriangles {
                                    triangles,
                                    linkage,
                                    ..
                                } => {
                                    for address in [triangles.transform, triangles.index_buffer]
                                        .into_iter()
                                        .flatten()
                                    {
                                        self.require_buffer_address(address)?;
                                    }
                                    if let Some(buffer) = triangles.vertex_buffer {
                                        self.require_buffer_address(buffer.address)?;
                                    }
                                    if let Some(buffer) = linkage.index_buffer {
                                        self.require_buffer_address(buffer.address)?;
                                    }
                                    if let Some(address) = linkage.array {
                                        self.require_buffer_address(address)?;
                                    }
                                }
                            }
                        }
                    }
                    md::AccelerationStructureInputs::OpacityMicromapArray {
                        input_buffer,
                        per_omm_descs,
                        ..
                    } => {
                        if let Some(address) = input_buffer {
                            self.require_buffer_address(*address)?;
                        }
                        if let Some(buffer) = per_omm_descs {
                            self.require_buffer_address(buffer.address)?;
                        }
                    }
                }
            }
            md::Command::EmitRaytracingPostbuildInfo { emit } => {
                self.require_buffer_address(emit.destination)?;
                for source in &emit.sources {
                    self.require_buffer_address(*source)?;
                }
            }
            md::Command::CopyRaytracingAccelerationStructure { copy } => {
                self.require_buffer_address(copy.destination)?;
                self.require_buffer_address(copy.source)?;
            }
            md::Command::DispatchRays { desc } => {
                for address in [
                    desc.ray_generation.map(|range| range.address),
                    desc.miss.map(|range| range.address),
                    desc.hit_group.map(|range| range.address),
                    desc.callable.map(|range| range.address),
                ]
                .into_iter()
                .flatten()
                {
                    self.require_buffer_address(address)?;
                }
            }
            md::Command::SetProgram { program } => match program {
                md::SetProgram::GenericPipeline { .. }
                | md::SetProgram::RaytracingPipeline { .. }
                | md::SetProgram::MlirProgram { .. } => {}
                md::SetProgram::WorkGraph {
                    backing_memory,
                    node_local_root_arguments_table,
                    ..
                } => {
                    if let Some(range) = backing_memory {
                        self.require_buffer_address(range.address)?;
                    }
                    if let Some(range) = node_local_root_arguments_table {
                        self.require_buffer_address(range.address)?;
                    }
                }
            },
            md::Command::DispatchGraph { input } => match input {
                md::DispatchGraphInput::NodeGpu(address)
                | md::DispatchGraphInput::MultiNodeGpu(address) => {
                    self.require_buffer_address(*address)?;
                }
                md::DispatchGraphInput::NodeCpu(_) | md::DispatchGraphInput::MultiNodeCpu(_) => {}
                md::DispatchGraphInput::MlirProgram(bindings) => {
                    for binding in bindings {
                        match &binding.value {
                            md::MlirProgramBindingValue::GpuVirtualAddress(range) => {
                                self.require_buffer_address(range.address)?;
                            }
                            md::MlirProgramBindingValue::GpuDescriptor(reference) => {
                                self.require_descriptor_bounds(*reference, 1)?;
                            }
                            md::MlirProgramBindingValue::Cpu(_) => {}
                        }
                    }
                }
            },
            md::Command::BeginRenderPass {
                render_targets,
                depth_stencil,
                ..
            } => {
                for target in render_targets {
                    self.require_descriptor_ref_in(frame, target.view, descriptors)?;
                    if let md::RenderPassEndingAccess::Resolve(resolve) = &target.ending {
                        self.require_resource(resolve.source)?;
                        self.require_resource(resolve.destination)?;
                    }
                }
                if let Some(depth) = depth_stencil {
                    self.require_descriptor_ref_in(frame, depth.view, descriptors)?;
                    for ending in [&depth.depth_ending, &depth.stencil_ending] {
                        if let md::RenderPassEndingAccess::Resolve(resolve) = ending {
                            self.require_resource(resolve.source)?;
                            self.require_resource(resolve.destination)?;
                        }
                    }
                }
            }
            md::Command::EndRenderPass => {}
            md::Command::AtomicCopyBuffer {
                destination,
                source,
                dependencies,
                ..
            } => {
                self.require_resource(*destination)?;
                self.require_resource(*source)?;
                for dependency in dependencies {
                    self.require_resource(dependency.resource)?;
                }
            }
            md::Command::DiscardResource { resource, .. } => {
                self.require_resource(*resource)?;
            }
            md::Command::InitializeMetaCommand {
                meta_command,
                payload,
            }
            | md::Command::ExecuteMetaCommand {
                meta_command,
                payload,
            } => {
                self.require_meta_command(*meta_command)?;
                self.validate_meta_payload(Some(frame), payload, Some(descriptors))?;
            }
            md::Command::CopyBufferRegions { regions } => {
                for region in regions {
                    self.require_resource(region.destination)?;
                    self.require_resource(region.source)?;
                }
            }
            md::Command::CopyTextureRegions { copies } => {
                for copy in copies {
                    match &copy.desc {
                        md::TextureCopyDesc::TextureToTexture {
                            destination,
                            source,
                            ..
                        } => {
                            self.require_resource(*destination)?;
                            self.require_resource(*source)?;
                        }
                        md::TextureCopyDesc::BufferToTexture {
                            buffer, texture, ..
                        }
                        | md::TextureCopyDesc::TextureToBuffer {
                            buffer, texture, ..
                        } => {
                            self.require_resource(*buffer)?;
                            self.require_resource(*texture)?;
                        }
                    }
                }
            }
            md::Command::CopyResources { pairs } => {
                for pair in pairs {
                    self.require_resource(pair.destination)?;
                    self.require_resource(pair.source)?;
                }
            }
            md::Command::CopyTilesAsync {
                resource, buffer, ..
            } => {
                self.require_resource(*resource)?;
                self.require_resource(*buffer)?;
            }
            md::Command::ResolveSubresourceRegionAsync {
                destination,
                source,
                ..
            } => {
                self.require_resource(*destination)?;
                self.require_resource(*source)?;
            }
            md::Command::ResolveQueryDataAsync {
                heap, destination, ..
            } => {
                self.require_query_heap(*heap)?;
                self.require_resource(*destination)?;
            }
            md::Command::ClearBoundDepthStencilView { .. }
            | md::Command::ClearBoundRenderTargetViews { .. } => {}
            md::Command::ClearTextureSubresources { clears } => {
                for clear in clears {
                    self.require_resource(clear.texture)?;
                }
            }
            md::Command::FillBuffers { fills } => {
                for fill in fills {
                    self.require_resource(fill.buffer)?;
                }
            }
            md::Command::FenceWaitBarrier { barriers, fences } => {
                for barrier in barriers {
                    match barrier {
                        md::EnhancedBarrier::Global { .. } => {}
                        md::EnhancedBarrier::Texture { resource, .. }
                        | md::EnhancedBarrier::Buffer { resource, .. } => {
                            self.require_resource(*resource)?;
                        }
                        md::EnhancedBarrier::DescriptorHeap {
                            descriptor,
                            num_descriptors,
                            ..
                        } => {
                            self.require_descriptor_bounds(*descriptor, *num_descriptors)?;
                        }
                    }
                }
                for fence in fences {
                    self.require_fence(fence.fence)?;
                }
            }
            md::Command::FenceSignalBarrier {
                barriers, fence, ..
            } => {
                for barrier in barriers {
                    match barrier {
                        md::EnhancedBarrier::Global { .. } => {}
                        md::EnhancedBarrier::Texture { resource, .. }
                        | md::EnhancedBarrier::Buffer { resource, .. } => {
                            self.require_resource(*resource)?;
                        }
                        md::EnhancedBarrier::DescriptorHeap {
                            descriptor,
                            num_descriptors,
                            ..
                        } => {
                            self.require_descriptor_bounds(*descriptor, *num_descriptors)?;
                        }
                    }
                }
                self.require_fence(*fence)?;
            }
            md::Command::LinearAlgebraMatrixConversion { conversions } => {
                for conversion in conversions {
                    self.require_buffer_address(conversion.source)?;
                    self.require_buffer_address(conversion.destination)?;
                }
            }
            md::Command::DescriptorWrites { writes } => {
                for write in writes {
                    self.require_descriptor_bounds(write.reference, 1)?;
                    if let Some(descriptor) = &write.descriptor {
                        self.require_descriptor_content(descriptor)?;
                        self.validate_byte_offset_view_descriptor(descriptor)?;
                        descriptors.insert(write.reference);
                    } else {
                        descriptors.remove(&write.reference);
                    }
                }
            }
            md::Command::CopyDescriptors { ranges, .. } => {
                for range in ranges {
                    self.require_descriptor_bounds(range.destination, range.num_descriptors)?;
                    self.require_descriptor_bounds(range.source, range.num_descriptors)?;
                }
            }
            md::Command::ExecuteIndirectRtasOperations { operations, .. } => {
                for operation in operations {
                    for (address, _) in operation.addresses() {
                        self.require_buffer_address(address)?;
                    }
                }
            }
            md::Command::VideoDecodeFrame {
                decoder,
                output,
                input,
            } => {
                self.require_video_object(*decoder, "video decoder")?;
                if input.frame_arguments.len() > 10 {
                    return Err(Error::Windows(format!(
                        "direct3d decode command carries {} frame arguments, expected at most 10",
                        input.frame_arguments.len()
                    )));
                }
                for frame in &input.reference_frames {
                    if let Some(texture) = frame.texture {
                        self.require_resource(texture)?;
                    }
                }
                if let Some(heaps) = &input.reference_heaps {
                    if heaps.len() != input.reference_frames.len() {
                        return Err(Error::Windows(format!(
                            "direct3d decode command has {} reference heaps for {} reference frames",
                            heaps.len(),
                            input.reference_frames.len()
                        )));
                    }
                    for heap in heaps.iter().flatten() {
                        self.require_video_object(*heap, "video decoder heap")?;
                    }
                }
                if let Some(heap) = input.heap {
                    self.require_video_object(heap, "video decoder heap")?;
                }
                if let Some(buffer) = input.compressed_bitstream.buffer {
                    self.require_resource(buffer)?;
                }
                if let Some(texture) = output.texture {
                    self.require_resource(texture)?;
                }
                if let Some(texture) = output.conversion.reference_texture {
                    self.require_resource(texture)?;
                }
                if let Some(histograms) = &output.histograms {
                    if histograms.len() > 4 {
                        return Err(Error::Windows(format!(
                            "direct3d decode command carries {} histograms, expected at most 4",
                            histograms.len()
                        )));
                    }
                    for histogram in histograms {
                        if let Some(buffer) = histogram.buffer {
                            self.require_resource(buffer)?;
                        }
                    }
                }
            }
            md::Command::VideoProcessFrames {
                processor,
                output,
                inputs,
            } => {
                let Some(md::VideoObject::Processor { .. }) = self.video_objects.get(processor)
                else {
                    return Err(Error::MissingVideoObject {
                        kind: "video processor",
                        object: processor.raw(),
                    });
                };
                for stream in &output.streams {
                    if let Some(texture) = stream.texture {
                        self.require_resource(texture)?;
                    }
                }
                for input in inputs {
                    for stream in &input.streams {
                        if let Some(texture) = stream.texture {
                            self.require_resource(texture)?;
                        }
                        for frame in stream.past_frames.iter().chain(stream.future_frames.iter()) {
                            if let Some(texture) = frame.texture {
                                self.require_resource(texture)?;
                            }
                        }
                    }
                    if let Some(lut) = &input.lut {
                        for texture in [
                            lut.transform_1dlut,
                            lut.input_spacing_1dlut,
                            lut.transform_3dlut,
                        ]
                        .into_iter()
                        .flatten()
                        {
                            self.require_resource(texture)?;
                        }
                    }
                }
            }
            md::Command::VideoEstimateMotion {
                estimator,
                output,
                input,
            } => {
                self.require_video_object(*estimator, "video motion estimator")?;
                if let Some(texture) = input.input_texture {
                    self.require_resource(texture)?;
                }
                if let Some(texture) = input.reference_texture {
                    self.require_resource(texture)?;
                }
                if let Some(heap) = input.hint_heap {
                    self.require_video_object(heap, "video motion vector heap")?;
                }
                if let Some(heap) = output.motion_vector_heap {
                    self.require_video_object(heap, "video motion vector heap")?;
                }
            }
            md::Command::VideoResolveMotionVectorHeap { output, input } => {
                if let Some(heap) = input.motion_vector_heap {
                    self.require_video_object(heap, "video motion vector heap")?;
                }
                if let Some(texture) = output.motion_vector_texture {
                    self.require_resource(texture)?;
                }
            }
            md::Command::VideoEncodeFrame {
                encoder,
                heap,
                input,
                output,
            } => {
                let Some(md::VideoObject::Encoder {
                    desc: encoder_desc, ..
                }) = self.video_objects.get(encoder)
                else {
                    return Err(Error::MissingVideoObject {
                        kind: "video encoder",
                        object: encoder.raw(),
                    });
                };
                let Some(md::VideoObject::EncoderHeap {
                    desc: heap_desc, ..
                }) = self.video_objects.get(heap)
                else {
                    return Err(Error::MissingVideoObject {
                        kind: "video encoder heap",
                        object: heap.raw(),
                    });
                };
                if heap_desc.codec != encoder_desc.codec {
                    return Err(Error::Windows(format!(
                        "direct3d encode frame heap {} codec does not match encoder {}",
                        heap.raw(),
                        encoder.raw()
                    )));
                }
                let codec = input.picture.data.codec();
                if codec != encoder_desc.codec || input.sequence.gop.codec() != codec {
                    return Err(Error::Windows(format!(
                        "direct3d encode frame codec does not match encoder {}",
                        encoder.raw()
                    )));
                }
                self.validate_video_reference_frames(&input.picture.reference_frames)?;
                if let Some(frame) = input.input_frame {
                    self.require_resource(frame)?;
                }
                if let Some(buffer) = output.bitstream.buffer {
                    self.require_resource(buffer)?;
                }
                if let Some(texture) = output.reconstructed_picture.texture {
                    self.require_resource(texture)?;
                }
                self.validate_video_metadata_buffer(
                    &output.output_metadata,
                    "encode frame output metadata",
                )?;
            }
            md::Command::VideoEncodeFrame1 {
                encoder,
                heap,
                input,
                output,
            } => {
                let Some(md::VideoObject::Encoder {
                    desc: encoder_desc, ..
                }) = self.video_objects.get(encoder)
                else {
                    return Err(Error::MissingVideoObject {
                        kind: "video encoder",
                        object: encoder.raw(),
                    });
                };
                let Some(md::VideoObject::EncoderHeap {
                    desc: heap_desc, ..
                }) = self.video_objects.get(heap)
                else {
                    return Err(Error::MissingVideoObject {
                        kind: "video encoder heap",
                        object: heap.raw(),
                    });
                };
                if heap_desc.codec != encoder_desc.codec {
                    return Err(Error::Windows(format!(
                        "direct3d encode frame1 heap {} codec does not match encoder {}",
                        heap.raw(),
                        encoder.raw()
                    )));
                }
                let codec = input.picture.data.codec();
                if codec != encoder_desc.codec || input.sequence.gop.codec() != codec {
                    return Err(Error::Windows(format!(
                        "direct3d encode frame1 codec does not match encoder {}",
                        encoder.raw()
                    )));
                }
                self.validate_video_picture_control1(&input.picture)?;
                if let Some(frame) = input.input_frame {
                    self.require_resource(frame)?;
                }
                match &output.bitstream {
                    md::VideoEncoderBitstreamOutput::FullFrame { buffer, .. } => {
                        if let Some(buffer) = buffer {
                            self.require_resource(*buffer)?;
                        }
                    }
                    md::VideoEncoderBitstreamOutput::Subregions { subregions, .. } => {
                        for subregion in subregions {
                            for resource in
                                [subregion.bitstream, subregion.size, subregion.offset_buffer]
                                    .into_iter()
                                    .flatten()
                            {
                                self.require_resource(resource)?;
                            }
                            if let Some(fence) = subregion.fence {
                                self.require_fence(fence)?;
                            }
                        }
                    }
                }
                if let Some(texture) = output.reconstructed_picture.texture {
                    self.require_resource(texture)?;
                }
                if let Some(picture) = output.frame_analysis_reconstructed_picture
                    && let Some(texture) = picture.texture
                {
                    self.require_resource(texture)?;
                }
                self.validate_video_metadata_buffer(
                    &output.output_metadata,
                    "encode frame1 output metadata",
                )?;
            }
            md::Command::VideoResolveEncoderOutputMetadata { input, output } => {
                self.validate_video_metadata_buffer(
                    &input.hw_metadata,
                    "resolve metadata hardware metadata",
                )?;
                self.validate_video_metadata_buffer(
                    &output.resolved_layout,
                    "resolved encoder metadata",
                )?;
            }
            md::Command::VideoResolveEncoderOutputMetadata1 { input, output } => {
                if let Some(configuration) = &input.configuration
                    && configuration.codec() != input.codec
                {
                    return Err(Error::Windows(
                        "direct3d resolve metadata1 configuration does not match codec".to_owned(),
                    ));
                }
                self.validate_video_metadata_buffer(
                    &input.hw_metadata,
                    "resolve metadata1 hardware metadata",
                )?;
                self.validate_video_metadata_buffer(
                    &output.resolved_layout,
                    "resolved encoder metadata1",
                )?;
                for resource in [
                    output.output_qp_map,
                    output.output_satd_map,
                    output.output_bit_allocation_map,
                ]
                .into_iter()
                .flatten()
                {
                    self.require_resource(resource)?;
                }
                if let Some(buffer) = &output.resolved_frame_psnr {
                    self.validate_video_metadata_buffer(buffer, "resolved frame PSNR")?;
                }
                if let Some(buffer) = &output.resolved_subregions_psnr {
                    self.validate_video_metadata_buffer(buffer, "resolved subregions PSNR")?;
                }
            }
            md::Command::VideoResolveEncoderInputParamLayout { output, input } => {
                if let Some(buffer) = output.layout_buffer {
                    self.require_resource(buffer)?;
                }
                let session = &input.session;
                if session.configuration.codec() != session.codec {
                    return Err(Error::Windows(
                        "direct3d input map session configuration does not match codec".to_owned(),
                    ));
                }
                match &input.data {
                    md::VideoEncoderInputMapData::QuantizationMatrix { quantization_map } => {
                        if let Some(resource) = quantization_map {
                            self.require_resource(*resource)?;
                        }
                    }
                    md::VideoEncoderInputMapData::DirtyRegions {
                        dirty_regions_map, ..
                    } => {
                        if let Some(resource) = dirty_regions_map {
                            self.require_resource(*resource)?;
                        }
                    }
                    md::VideoEncoderInputMapData::MotionVectors(map) => {
                        let count = map.hints_per_pixel as usize;
                        if map.motion_vector_maps.len() != count
                            || map.motion_vector_map_subresources.len() != count
                            || map.motion_vector_maps_metadata.len() != count
                            || map.motion_vector_maps_metadata_subresources.len() != count
                        {
                            return Err(Error::Windows(
                                "direct3d motion vector input map arrays do not match hints per pixel"
                                    .to_owned(),
                            ));
                        }
                        for resource in map
                            .motion_vector_maps
                            .iter()
                            .chain(map.motion_vector_maps_metadata.iter())
                            .flatten()
                        {
                            self.require_resource(*resource)?;
                        }
                        if let Some(configuration) = &map.picture_control_configuration
                            && configuration.codec() != session.codec
                        {
                            return Err(Error::Windows(
                                "direct3d motion vector picture control codec does not match session"
                                    .to_owned(),
                            ));
                        }
                    }
                }
            }
            md::Command::VideoInitializeExtensionCommand {
                extension_command,
                parameters,
            }
            | md::Command::VideoExecuteExtensionCommand {
                extension_command,
                parameters,
            } => {
                match self.video_objects.get(extension_command) {
                    Some(md::VideoObject::ExtensionCommand { .. }) => {}
                    _ => {
                        return Err(Error::MissingVideoObject {
                            kind: "video extension command",
                            object: extension_command.raw(),
                        });
                    }
                }
                self.validate_video_payload(parameters, "extension command parameters")?;
            }
            md::Command::VideoSetProtectedSession { session } => {
                if let Some(session) = session
                    && !self.protected_sessions.contains_key(session)
                {
                    return Err(Error::MissingObject {
                        kind: "protected session",
                        id: session.raw(),
                    });
                }
            }
        }
        Ok(())
    }

    fn validate_video_payload(
        &self,
        payload: &md::VideoParameterPayload,
        name: &str,
    ) -> Result<(), Error> {
        if payload.data.len() > md::MAX_VIDEO_PARAMETER_BYTES {
            return Err(Error::Windows(format!(
                "direct3d {name} has {} bytes, exceeding the limit",
                payload.data.len()
            )));
        }
        for reference in &payload.references {
            let offset = reference.offset as usize;
            if offset
                .checked_add(8)
                .is_none_or(|end| end > payload.data.len())
            {
                return Err(Error::Windows(format!(
                    "direct3d {name} reference offset {offset} exceeds {} payload bytes",
                    payload.data.len()
                )));
            }
            self.require_resource(reference.resource)?;
        }
        Ok(())
    }

    fn validate_video_metadata_buffer(
        &self,
        buffer: &md::VideoEncoderMetadataBuffer,
        name: &str,
    ) -> Result<(), Error> {
        if let Some(resource) = buffer.buffer {
            self.require_resource(resource)?;
        }
        let _ = name;
        Ok(())
    }

    fn validate_video_reference_frames(
        &self,
        frames: &[md::VideoEncoderReferenceFrame],
    ) -> Result<(), Error> {
        for frame in frames {
            if let Some(texture) = frame.texture {
                self.require_resource(texture)?;
            }
        }
        Ok(())
    }

    fn validate_video_picture_control1(
        &self,
        picture: &md::VideoEncoderPictureControl1,
    ) -> Result<(), Error> {
        self.validate_video_reference_frames(&picture.reference_frames)?;
        if let Some(motion_vectors) = &picture.motion_vectors {
            match motion_vectors {
                md::VideoEncoderFrameMotionVectors::Gpu(resource) => {
                    self.require_resource(*resource)?;
                }
                md::VideoEncoderFrameMotionVectors::Cpu(_) => {}
            }
        }
        if let Some(dirty_regions) = &picture.dirty_regions {
            match dirty_regions {
                md::VideoEncoderDirtyRegions::Gpu(resource) => {
                    self.require_resource(*resource)?;
                }
                md::VideoEncoderDirtyRegions::Cpu { .. } => {}
            }
        }
        if let Some(resource) = picture.quantization_texture_map {
            self.require_resource(resource)?;
        }
        if let Some(frame_analysis) = &picture.frame_analysis {
            if let Some(resource) = frame_analysis.downscaled_frame {
                self.require_resource(resource)?;
            }
            self.validate_video_reference_frames(&frame_analysis.downscaled_references)?;
        }
        Ok(())
    }

    fn require_video_object(&self, object: ObjectId, kind: &'static str) -> Result<(), Error> {
        if self.video_objects.contains_key(&object) {
            Ok(())
        } else {
            Err(Error::MissingVideoObject {
                kind,
                object: object.raw(),
            })
        }
    }

    fn validate_meta_payload(
        &self,
        frame: Option<u32>,
        payload: &md::MetaCommandPayload,
        descriptors: Option<&BTreeSet<md::DescriptorRef>>,
    ) -> Result<(), Error> {
        for reference in &payload.references {
            let offset = reference.offset() as usize;
            if offset
                .checked_add(8)
                .is_none_or(|end| end > payload.data.len())
            {
                return Err(Error::Windows(format!(
                    "direct3d meta command reference offset {offset} exceeds {} payload bytes",
                    payload.data.len()
                )));
            }
            match reference {
                md::MetaCommandReference::BufferAddress { address, .. } => {
                    self.require_buffer_address(*address)?;
                }
                md::MetaCommandReference::CpuDescriptor { descriptor, .. }
                | md::MetaCommandReference::GpuDescriptor { descriptor, .. } => match frame {
                    Some(frame) => match descriptors {
                        Some(descriptors) => {
                            self.require_descriptor_ref_in(frame, *descriptor, descriptors)?;
                        }
                        None => self.require_descriptor_ref(frame, *descriptor)?,
                    },
                    None => self.require_descriptor_heap(descriptor.heap)?,
                },
            }
        }
        Ok(())
    }

    fn require_meta_command(&self, meta_command: ObjectId) -> Result<(), Error> {
        if self.meta_commands.contains_key(&meta_command) {
            Ok(())
        } else {
            Err(Error::MissingMetaCommand {
                meta_command: meta_command.raw(),
            })
        }
    }

    fn validate_database_operation(
        &self,
        active_transactions: &mut BTreeMap<ObjectId, bool>,
        database: ObjectId,
        operation: &md::StateObjectDatabaseOperation,
    ) -> Result<(), Error> {
        if !self.state_object_databases.contains_key(&database) {
            return Err(Error::MissingStateObjectDatabase {
                database: database.raw(),
            });
        }
        match operation {
            md::StateObjectDatabaseOperation::SetApplicationDesc { .. } => {}
            md::StateObjectDatabaseOperation::StorePipelineStateDesc { key, pipeline, .. } => {
                validate_database_key(key, "pipeline state descriptor")?;
                self.validate_pipeline_model(pipeline)?;
            }
            md::StateObjectDatabaseOperation::StorePipelineStateDesc1 { groups, pipeline } => {
                validate_database_groups(groups, "pipeline state descriptor")?;
                self.validate_pipeline_model(pipeline)?;
            }
            md::StateObjectDatabaseOperation::StoreStateObjectDesc {
                key,
                state_object,
                parent_key,
                ..
            } => {
                validate_database_key(key, "state object descriptor")?;
                if let Some(parent) = parent_key {
                    validate_database_key(parent, "state object descriptor parent")?;
                }
                self.validate_state_object_model(
                    &format!(
                        "state object database {} stored state object",
                        database.raw()
                    ),
                    state_object,
                )?;
            }
            md::StateObjectDatabaseOperation::StoreStateObjectDesc1 {
                groups,
                state_object,
                parent_group_key,
                created_object,
                grow_from_object,
            } => {
                validate_database_groups(groups, "state object descriptor")?;
                if let Some(parent) = parent_group_key {
                    validate_database_key(parent, "state object descriptor parent group")?;
                }
                if let Some(object) = created_object {
                    self.require_state_object(*object)?;
                }
                if let Some(object) = grow_from_object {
                    self.require_state_object(*object)?;
                }
                self.validate_state_object_model(
                    &format!(
                        "state object database {} stored state object",
                        database.raw()
                    ),
                    state_object,
                )?;
            }
            md::StateObjectDatabaseOperation::BeginTransaction { .. } => {
                let active = active_transactions.entry(database).or_insert(false);
                if *active {
                    return Err(Error::StateObjectDatabase(format!(
                        "state object database {} begins a transaction while one is active",
                        database.raw()
                    )));
                }
                *active = true;
            }
            md::StateObjectDatabaseOperation::CommitTransaction
            | md::StateObjectDatabaseOperation::RollbackTransaction => {
                let active = active_transactions.entry(database).or_insert(false);
                if !*active {
                    return Err(Error::StateObjectDatabase(format!(
                        "state object database {} ends a transaction that is not active",
                        database.raw()
                    )));
                }
                *active = false;
            }
            md::StateObjectDatabaseOperation::Checkpoint { .. } => {}
        }
        Ok(())
    }

    fn validate_pipeline_model(&self, pipeline: &md::PipelineDesc) -> Result<(), Error> {
        match pipeline {
            md::PipelineDesc::Graphics(graphics) => {
                if let Some(root) = graphics.root_signature
                    && !self.root_signatures.contains_key(&root)
                {
                    return Err(Error::MissingRootSignature {
                        root_signature: root.raw(),
                    });
                }
            }
            md::PipelineDesc::Compute(compute) => {
                if let Some(root) = compute.root_signature
                    && !self.root_signatures.contains_key(&root)
                {
                    return Err(Error::MissingRootSignature {
                        root_signature: root.raw(),
                    });
                }
            }
            md::PipelineDesc::Stream(stream) => {
                for subobject in &stream.subobjects {
                    match subobject {
                        md::PipelineSubobject::RootSignature {
                            root_signature: Some(root),
                        } => {
                            if !self.root_signatures.contains_key(root) {
                                return Err(Error::MissingRootSignature {
                                    root_signature: root.raw(),
                                });
                            }
                        }
                        md::PipelineSubobject::Psdb {
                            session: Some(session),
                            ..
                        } => self.require_shader_cache_session(*session)?,
                        _ => {}
                    }
                }
            }
        }
        Ok(())
    }

    fn validate_state_object_model(
        &self,
        owner: &str,
        desc: &md::StateObjectDesc,
    ) -> Result<(), Error> {
        for root in &desc.roots {
            if *root as usize >= desc.subobjects.len() {
                return Err(Error::Windows(format!(
                    "direct3d {owner} root references subobject {root} of {}",
                    desc.subobjects.len()
                )));
            }
        }
        for subobject in &desc.subobjects {
            self.validate_subobject(owner, desc, subobject)?;
        }
        Ok(())
    }

    fn validate_subobject(
        &self,
        owner: &str,
        desc: &md::StateObjectDesc,
        subobject: &md::StateSubobject,
    ) -> Result<(), Error> {
        match subobject {
            md::StateSubobject::GlobalRootSignature {
                root_signature: Some(root),
            }
            | md::StateSubobject::LocalRootSignature {
                root_signature: Some(root),
            } => {
                if !self.root_signatures.contains_key(root) {
                    return Err(Error::MissingRootSignature {
                        root_signature: root.raw(),
                    });
                }
            }
            md::StateSubobject::ExistingCollection {
                collection: Some(collection),
                ..
            } => {
                self.require_state_object(*collection)?;
            }
            md::StateSubobject::ExistingCollectionByKey { key, .. } => {
                validate_database_key(key, "existing collection by key")?;
            }
            md::StateSubobject::SubobjectToExportsAssociation { subobject, .. } => {
                if *subobject as usize >= desc.subobjects.len() {
                    return Err(Error::Windows(format!(
                        "direct3d {owner} association references subobject {subobject} of {}",
                        desc.subobjects.len()
                    )));
                }
            }
            md::StateSubobject::GenericProgram { subobjects, .. } => {
                for subobject in subobjects {
                    if *subobject as usize >= desc.subobjects.len() {
                        return Err(Error::Windows(format!(
                            "direct3d {owner} generic program references subobject {subobject} of {}",
                            desc.subobjects.len()
                        )));
                    }
                }
            }
            md::StateSubobject::Psdb {
                session: Some(session),
                ..
            } => self.require_shader_cache_session(*session)?,
            md::StateSubobject::PartialGraphicsProgram { subobjects, .. } => {
                for subobject in subobjects {
                    if *subobject as usize >= desc.subobjects.len() {
                        return Err(Error::Windows(format!(
                            "direct3d {owner} partial graphics program references subobject {subobject} of {}",
                            desc.subobjects.len()
                        )));
                    }
                }
            }
            md::StateSubobject::StateObjectConfig { .. }
            | md::StateSubobject::GlobalRootSignature {
                root_signature: None,
            }
            | md::StateSubobject::LocalRootSignature {
                root_signature: None,
            }
            | md::StateSubobject::DxilLibrary { .. }
            | md::StateSubobject::ExistingCollection {
                collection: None, ..
            }
            | md::StateSubobject::DxilSubobjectToExportsAssociation { .. }
            | md::StateSubobject::HitGroup { .. }
            | md::StateSubobject::RaytracingShaderConfig { .. }
            | md::StateSubobject::RaytracingPipelineConfig { .. }
            | md::StateSubobject::RaytracingPipelineConfig1 { .. }
            | md::StateSubobject::NodeMask { .. }
            | md::StateSubobject::Flags { .. }
            | md::StateSubobject::WorkGraph { .. }
            | md::StateSubobject::Psdb { session: None, .. }
            | md::StateSubobject::GlobalSerializedRootSignature { .. }
            | md::StateSubobject::LocalSerializedRootSignature { .. }
            | md::StateSubobject::OutputLinkageSignature { .. }
            | md::StateSubobject::PrerasterizationOutputLinkageSignature { .. }
            | md::StateSubobject::PrerasterizationShadersPartialProgramFields { .. }
            | md::StateSubobject::PixelShaderPartialProgramFields { .. }
            | md::StateSubobject::MlirProgram { .. }
            | md::StateSubobject::Graphics(_) => {}
        }
        Ok(())
    }

    fn require_shader_cache_session(&self, session: ObjectId) -> Result<(), Error> {
        if self.shader_cache_sessions.contains_key(&session) {
            Ok(())
        } else {
            Err(Error::MissingShaderCacheSession {
                session: session.raw(),
            })
        }
    }

    fn validate_state_object_desc(&self, state_object: ObjectId) -> Result<(), Error> {
        let entry = self
            .state_objects
            .get(&state_object)
            .expect("validated state object exists");
        self.validate_state_object_model(
            &format!("state object {}", state_object.raw()),
            &entry.desc,
        )
    }

    fn require_descriptor_ref(
        &self,
        frame: u32,
        reference: md::DescriptorRef,
    ) -> Result<(), Error> {
        self.require_descriptor_heap(reference.heap)?;
        if !self.descriptors.contains_key(&(frame, reference)) {
            return Err(Error::Windows(format!(
                "direct3d frame {frame} command references unrecorded descriptor {}:{}",
                reference.heap.raw(),
                reference.index
            )));
        }
        Ok(())
    }

    fn require_descriptor_ref_in(
        &self,
        frame: u32,
        reference: md::DescriptorRef,
        descriptors: &BTreeSet<md::DescriptorRef>,
    ) -> Result<(), Error> {
        self.require_descriptor_heap(reference.heap)?;
        if !self.descriptors.contains_key(&(frame, reference)) && !descriptors.contains(&reference)
        {
            return Err(Error::Windows(format!(
                "direct3d frame {frame} command references unrecorded descriptor {}:{}",
                reference.heap.raw(),
                reference.index
            )));
        }
        Ok(())
    }

    fn validate_depth_uav_descriptor(&self, descriptor: &md::Descriptor) -> Result<(), Error> {
        let md::Descriptor::UnorderedAccessView {
            resource: Some(resource),
            desc: Some(desc),
            ..
        } = descriptor
        else {
            return Ok(());
        };
        let Some(entry) = self.resources.get(resource) else {
            return Ok(());
        };
        if !entry.resource.is_depth_stencil() {
            return Ok(());
        }
        if !entry.resource.supports_depth_uav() {
            return Err(Error::Windows(format!(
                "direct3d descriptor creates a UAV of depth-stencil resource {} that lacks the required flags or supported format",
                resource.raw()
            )));
        }
        let Some(capabilities) = self.depth_uav else {
            return Err(Error::Windows(format!(
                "direct3d descriptor creates a UAV of depth-stencil resource {}, but the capture does not record depth UAV support",
                resource.raw()
            )));
        };
        if !capabilities.supported {
            return Err(Error::Windows(format!(
                "direct3d descriptor creates a UAV of depth-stencil resource {}, but the captured device does not support depth UAVs",
                resource.raw()
            )));
        }
        let plane = match &desc.dimension {
            md::UavDimension::Texture1D { .. } | md::UavDimension::Texture1DArray { .. } => 0,
            md::UavDimension::Texture2D { plane_slice, .. }
            | md::UavDimension::Texture2DArray { plane_slice, .. } => *plane_slice,
            _ => {
                return Err(Error::Windows(format!(
                    "direct3d descriptor creates an unsupported UAV dimension for depth-stencil resource {}",
                    resource.raw()
                )));
            }
        };
        if matches!(
            entry.resource.pixel_format(),
            Some(godray_image::PixelFormat::D32SfloatS8Uint)
        ) {
            if capabilities.d32s8_interleaved {
                if plane != 0 || desc.format != 17 {
                    return Err(Error::Windows(format!(
                        "direct3d interleaved D32S8 depth-stencil resource {} requires an R32G32_UINT UAV on plane 0",
                        resource.raw()
                    )));
                }
            } else {
                let expected = match plane {
                    0 => 21,
                    1 => 22,
                    _ => {
                        return Err(Error::Windows(format!(
                            "direct3d depth-stencil resource {} has only two planes, not plane {plane}",
                            resource.raw()
                        )));
                    }
                };
                if desc.format != expected {
                    return Err(Error::Windows(format!(
                        "direct3d separate D32S8 depth-stencil resource {} plane {plane} requires UAV format {expected:#x}, not {:#x}",
                        resource.raw(),
                        desc.format
                    )));
                }
            }
        } else if plane != 0 {
            return Err(Error::Windows(format!(
                "direct3d depth-stencil resource {} has one UAV plane, not plane {plane}",
                resource.raw()
            )));
        }
        Ok(())
    }

    fn validate_byte_offset_view_descriptor(
        &self,
        descriptor: &md::Descriptor,
    ) -> Result<(), Error> {
        let (
            resource,
            counter_resource,
            format,
            offset,
            size,
            structure_byte_stride,
            counter_offset,
            flags,
            kind,
        ) = match descriptor {
            md::Descriptor::ShaderResourceView {
                resource: Some(resource),
                desc:
                    Some(md::SrvDesc {
                        format,
                        dimension:
                            md::SrvDimension::BufferByteOffset {
                                offset,
                                size,
                                structure_byte_stride,
                                flags,
                            },
                        ..
                    }),
            } => (
                *resource,
                None,
                *format,
                *offset,
                *size,
                *structure_byte_stride,
                0,
                *flags,
                "shader resource view",
            ),
            md::Descriptor::UnorderedAccessView {
                resource: Some(resource),
                counter_resource,
                desc:
                    Some(md::UavDesc {
                        format,
                        dimension:
                            md::UavDimension::BufferByteOffset {
                                offset,
                                size,
                                structure_byte_stride,
                                counter_offset,
                                flags,
                            },
                    }),
            } => (
                *resource,
                *counter_resource,
                *format,
                *offset,
                *size,
                *structure_byte_stride,
                *counter_offset,
                *flags,
                "unordered access view",
            ),
            _ => return Ok(()),
        };
        let Some(capabilities) = self.byte_offset_views else {
            return Err(Error::Windows(format!(
                "direct3d descriptor creates a byte-offset {kind}, but the capture does not record byte-offset view support"
            )));
        };
        if !capabilities.supported {
            return Err(Error::Windows(format!(
                "direct3d descriptor creates a byte-offset {kind}, but the captured device does not support byte-offset views"
            )));
        }
        if flags & !1 != 0 {
            return Err(Error::Windows(format!(
                "direct3d byte-offset {kind} carries unknown flags {flags:#x}"
            )));
        }
        let Some(entry) = self.resources.get(&resource) else {
            return Err(Error::MissingResource {
                resource: resource.raw(),
            });
        };
        let md::ResourceKind::Buffer { size: buffer_size } = entry.resource.kind else {
            return Err(Error::Windows(format!(
                "direct3d descriptor creates a byte-offset {kind} on resource {}, which is not a buffer",
                resource.raw()
            )));
        };
        if offset > buffer_size {
            return Err(Error::Windows(format!(
                "direct3d byte-offset {kind} offset {offset} exceeds buffer {} size {buffer_size}",
                resource.raw()
            )));
        }
        let effective_size = if size == 0 {
            buffer_size - offset
        } else {
            size
        };
        let end = offset.checked_add(effective_size).ok_or_else(|| {
            Error::Windows(format!(
                "direct3d byte-offset {kind} range overflows for buffer {}",
                resource.raw()
            ))
        })?;
        if end > buffer_size {
            return Err(Error::Windows(format!(
                "direct3d byte-offset {kind} range {offset}..{end} exceeds buffer {} size {buffer_size}",
                resource.raw()
            )));
        }
        let raw = flags & 1 != 0;
        if raw {
            if structure_byte_stride != 0 {
                return Err(Error::Windows(format!(
                    "direct3d raw byte-offset {kind} for buffer {} must use zero stride",
                    resource.raw()
                )));
            }
            if offset % 16 != 0 {
                return Err(Error::Windows(format!(
                    "direct3d raw byte-offset {kind} offset {offset} for buffer {} is not 16-byte aligned",
                    resource.raw()
                )));
            }
            if effective_size % 4 != 0 {
                return Err(Error::Windows(format!(
                    "direct3d raw byte-offset {kind} size {effective_size} for buffer {} is not a multiple of 4 bytes",
                    resource.raw()
                )));
            }
        } else if structure_byte_stride != 0 {
            if format != 0 {
                return Err(Error::Windows(format!(
                    "direct3d structured byte-offset {kind} for buffer {} must use UNKNOWN format",
                    resource.raw()
                )));
            }
            if effective_size % u64::from(structure_byte_stride) != 0 {
                return Err(Error::Windows(format!(
                    "direct3d structured byte-offset {kind} size {effective_size} for buffer {} is not a multiple of stride {structure_byte_stride}",
                    resource.raw()
                )));
            }
            let alignment = u64::from(structure_byte_stride.isolate_lowest_one()).min(16);
            if offset % alignment != 0 {
                return Err(Error::Windows(format!(
                    "direct3d structured byte-offset {kind} offset {offset} for buffer {} is not aligned to {alignment}",
                    resource.raw()
                )));
            }
        } else if format == 0 {
            return Err(Error::Windows(format!(
                "direct3d byte-offset {kind} for buffer {} is neither raw, structured nor typed",
                resource.raw()
            )));
        } else {
            let Some(pixel_format) =
                godray_image::PixelFormat::from_dxgi_resource_code(format, false)
            else {
                return Err(Error::Windows(format!(
                    "direct3d typed byte-offset {kind} for buffer {} uses unknown format {format}",
                    resource.raw()
                )));
            };
            if pixel_format.is_compressed() {
                return Err(Error::Windows(format!(
                    "direct3d typed byte-offset {kind} for buffer {} uses block-compressed format {format}",
                    resource.raw()
                )));
            }
            let element = u64::from(pixel_format.block().bytes);
            if element > 0 {
                if effective_size % element != 0 {
                    return Err(Error::Windows(format!(
                        "direct3d typed byte-offset {kind} size {effective_size} for buffer {} is not a multiple of element size {element}",
                        resource.raw()
                    )));
                }
                let alignment = if element.is_power_of_two() {
                    element
                } else {
                    element.isolate_lowest_one()
                };
                if alignment != 0 && offset % alignment != 0 {
                    return Err(Error::Windows(format!(
                        "direct3d typed byte-offset {kind} offset {offset} for buffer {} is not aligned to {alignment}",
                        resource.raw()
                    )));
                }
            }
        }
        if let Some(counter) = counter_resource {
            let Some(counter_entry) = self.resources.get(&counter) else {
                return Err(Error::MissingResource {
                    resource: counter.raw(),
                });
            };
            let md::ResourceKind::Buffer { size: counter_size } = counter_entry.resource.kind
            else {
                return Err(Error::Windows(format!(
                    "direct3d byte-offset {kind} counter resource {} is not a buffer",
                    counter.raw()
                )));
            };
            if counter_offset % 4 != 0 {
                return Err(Error::Windows(format!(
                    "direct3d byte-offset {kind} counter offset {counter_offset} for buffer {} is not 4-byte aligned",
                    counter.raw()
                )));
            }
            if counter_offset
                .checked_add(4)
                .is_none_or(|counter_end| counter_end > counter_size)
            {
                return Err(Error::Windows(format!(
                    "direct3d byte-offset {kind} counter range {counter_offset}..+4 exceeds buffer {} size {counter_size}",
                    counter.raw()
                )));
            }
        } else if counter_offset != 0 {
            return Err(Error::Windows(format!(
                "direct3d byte-offset {kind} declares counter offset {counter_offset} without a counter resource"
            )));
        }
        Ok(())
    }

    fn require_descriptor_content(&self, descriptor: &md::Descriptor) -> Result<(), Error> {
        match descriptor {
            md::Descriptor::ConstantBufferView { buffer, .. } => {
                if let Some(buffer) = buffer {
                    self.require_resource(*buffer)?;
                }
            }
            md::Descriptor::ShaderResourceView { resource, .. }
            | md::Descriptor::RenderTargetView { resource, .. }
            | md::Descriptor::DepthStencilView { resource, .. } => {
                if let Some(resource) = resource {
                    self.require_resource(*resource)?;
                }
            }
            md::Descriptor::UnorderedAccessView {
                resource,
                counter_resource,
                ..
            } => {
                if let Some(resource) = resource {
                    self.require_resource(*resource)?;
                }
                if let Some(resource) = counter_resource {
                    self.require_resource(*resource)?;
                }
            }
            md::Descriptor::SamplerFeedbackUnorderedAccessView { resource, feedback } => {
                if let Some(resource) = resource {
                    self.require_resource(*resource)?;
                }
                if let Some(feedback) = feedback {
                    self.require_resource(*feedback)?;
                }
            }
            md::Descriptor::Sampler(_) => {}
        }
        Ok(())
    }

    fn require_descriptor_bounds(
        &self,
        reference: md::DescriptorRef,
        count: u32,
    ) -> Result<(), Error> {
        let heap =
            self.descriptor_heaps
                .get(&reference.heap)
                .ok_or(Error::MissingDescriptorHeap {
                    heap: reference.heap.raw(),
                })?;
        let end = reference.index.checked_add(count);
        if end.is_none_or(|end| end > heap.num_descriptors) {
            return Err(Error::Windows(format!(
                "direct3d descriptor range {}:{} count {count} exceeds heap capacity {}",
                reference.heap.raw(),
                reference.index,
                heap.num_descriptors
            )));
        }
        Ok(())
    }

    fn require_copy_location(&self, location: &md::TextureCopyLocation) -> Result<(), Error> {
        match location {
            md::TextureCopyLocation::Resource { resource, .. }
            | md::TextureCopyLocation::PlacedFootprint { resource, .. } => {
                self.require_resource(*resource)
            }
        }
    }

    fn require_resource(&self, resource: ObjectId) -> Result<(), Error> {
        if self.resources.contains_key(&resource) {
            Ok(())
        } else {
            Err(Error::MissingResource {
                resource: resource.raw(),
            })
        }
    }

    fn require_descriptor_heap(&self, heap: ObjectId) -> Result<(), Error> {
        if self.descriptor_heaps.contains_key(&heap) {
            Ok(())
        } else {
            Err(Error::MissingDescriptorHeap { heap: heap.raw() })
        }
    }

    fn require_memory_heap(&self, heap: ObjectId) -> Result<(), Error> {
        if self.heaps.contains_key(&heap) {
            Ok(())
        } else {
            Err(Error::MissingHeap { heap: heap.raw() })
        }
    }

    fn require_queue(&self, queue: ObjectId) -> Result<(), Error> {
        if self.queues.contains_key(&queue) {
            Ok(())
        } else {
            Err(Error::MissingQueue { queue: queue.raw() })
        }
    }

    fn require_fence(&self, fence: ObjectId) -> Result<(), Error> {
        if self.fences.contains_key(&fence) {
            Ok(())
        } else {
            Err(Error::MissingFence { fence: fence.raw() })
        }
    }

    fn require_query_heap(&self, heap: ObjectId) -> Result<(), Error> {
        if self.query_heaps.contains_key(&heap) {
            Ok(())
        } else {
            Err(Error::MissingQueryHeap { heap: heap.raw() })
        }
    }

    fn require_command_signature(&self, signature: ObjectId) -> Result<(), Error> {
        if self.command_signatures.contains_key(&signature) {
            Ok(())
        } else {
            Err(Error::MissingCommandSignature {
                signature: signature.raw(),
            })
        }
    }

    fn require_swapchain(&self, swapchain: ObjectId) -> Result<(), Error> {
        if self.swapchains.contains_key(&swapchain) {
            Ok(())
        } else {
            Err(Error::MissingSwapchain {
                swapchain: swapchain.raw(),
            })
        }
    }

    fn require_state_object(&self, state_object: ObjectId) -> Result<(), Error> {
        if self.state_objects.contains_key(&state_object) {
            Ok(())
        } else {
            Err(Error::MissingStateObject {
                state_object: state_object.raw(),
            })
        }
    }

    fn require_buffer_address(&self, address: md::BufferAddress) -> Result<(), Error> {
        self.require_resource(address.resource)
    }

    pub fn frame_indices(&self) -> Vec<u32> {
        self.frames.keys().copied().collect()
    }

    pub fn select_frame(&self, requested: Option<u32>) -> Result<u32, Error> {
        match requested {
            Some(frame) if self.frames.contains_key(&frame) => Ok(frame),
            Some(frame) => Err(Error::UnknownFrame {
                frame,
                available: self
                    .frames
                    .keys()
                    .map(u32::to_string)
                    .collect::<Vec<_>>()
                    .join(" "),
            }),
            None => self
                .frames
                .keys()
                .next_back()
                .copied()
                .ok_or(Error::MissingFrame { frame: 0 }),
        }
    }

    pub fn content(&self, frame: u32, resource: ObjectId, stage: ContentStage) -> Option<&[u8]> {
        godray_model::resolve_content(&self.contents, &self.content_reuses, frame, resource, stage)
    }

    pub fn sparse_content(
        &self,
        frame: u32,
        resource: ObjectId,
        stage: ContentStage,
    ) -> Option<&[md::SparseContentChunk]> {
        self.sparse_contents
            .get(&(frame, resource, stage))
            .map(Vec::as_slice)
    }

    pub fn override_start_content(
        &mut self,
        frame: u32,
        resource: ObjectId,
        data: Vec<u8>,
    ) -> Result<(), Error> {
        if !self.frames.contains_key(&frame) {
            return Err(Error::MissingFrame { frame });
        }
        let entry = self
            .resources
            .get(&resource)
            .ok_or(Error::MissingResource {
                resource: resource.raw(),
            })?;
        let expected = self
            .contents
            .get(&(frame, resource, ContentStage::Start))
            .or_else(|| self.contents.get(&(frame, resource, ContentStage::End)))
            .map(Vec::len)
            .or_else(|| entry.resource.buffer_size().map(|size| size as usize));
        if let Some(expected) = expected
            && data.len() != expected
        {
            return Err(Error::Windows(format!(
                "start content override for resource {} has {} bytes, expected {expected}",
                resource.raw(),
                data.len()
            )));
        }
        self.contents
            .insert((frame, resource, ContentStage::Start), data);
        Ok(())
    }

    pub fn shader_bytecode(&self, target: ShaderTarget) -> Result<&[u8], Error> {
        match target {
            ShaderTarget::Pipeline { pipeline, stage } => {
                let desc = self.pipelines.get(&pipeline).ok_or_else(|| {
                    Error::InvalidOverride(format!(
                        "Direct3D 12 pipeline {} is missing",
                        pipeline.raw()
                    ))
                })?;
                let bytes: &[u8] = match desc {
                    md::PipelineDesc::Graphics(graphics) => match stage {
                        ShaderStage::Vertex => &graphics.vs,
                        ShaderStage::Pixel => &graphics.ps,
                        ShaderStage::Domain => &graphics.ds,
                        ShaderStage::Hull => &graphics.hs,
                        ShaderStage::Geometry => &graphics.gs,
                        _ => {
                            return Err(Error::InvalidOverride(format!(
                                "Direct3D 12 pipeline {} has no {} shader",
                                pipeline.raw(),
                                stage.name()
                            )));
                        }
                    },
                    md::PipelineDesc::Compute(compute) => {
                        if stage != ShaderStage::Compute {
                            return Err(Error::InvalidOverride(format!(
                                "Direct3D 12 pipeline {} has no {} shader",
                                pipeline.raw(),
                                stage.name()
                            )));
                        }
                        &compute.cs
                    }
                    md::PipelineDesc::Stream(stream) => {
                        let mut found = None;
                        for subobject in &stream.subobjects {
                            let candidate = match (stage, subobject) {
                                (
                                    ShaderStage::Vertex,
                                    md::PipelineSubobject::VertexShader(bytes),
                                )
                                | (ShaderStage::Pixel, md::PipelineSubobject::PixelShader(bytes))
                                | (
                                    ShaderStage::Domain,
                                    md::PipelineSubobject::DomainShader(bytes),
                                )
                                | (ShaderStage::Hull, md::PipelineSubobject::HullShader(bytes))
                                | (
                                    ShaderStage::Geometry,
                                    md::PipelineSubobject::GeometryShader(bytes),
                                )
                                | (
                                    ShaderStage::Compute,
                                    md::PipelineSubobject::ComputeShader(bytes),
                                )
                                | (
                                    ShaderStage::Amplification,
                                    md::PipelineSubobject::AmplificationShader(bytes),
                                )
                                | (ShaderStage::Mesh, md::PipelineSubobject::MeshShader(bytes)) => {
                                    Some(bytes.as_slice())
                                }
                                _ => None,
                            };
                            if let Some(bytes) = candidate {
                                found = Some(bytes);
                                break;
                            }
                        }
                        found.ok_or_else(|| {
                            Error::InvalidOverride(format!(
                                "Direct3D 12 pipeline {} has no {} shader",
                                pipeline.raw(),
                                stage.name()
                            ))
                        })?
                    }
                };
                if bytes.is_empty() {
                    return Err(Error::InvalidOverride(format!(
                        "Direct3D 12 pipeline {} has an empty {} shader",
                        pipeline.raw(),
                        stage.name()
                    )));
                }
                Ok(bytes)
            }
            ShaderTarget::StateLibrary {
                state_object,
                library,
            } => {
                let object = self.state_objects.get(&state_object).ok_or_else(|| {
                    Error::InvalidOverride(format!(
                        "Direct3D 12 state object {} is missing",
                        state_object.raw()
                    ))
                })?;
                let mut index = 0u32;
                for subobject in &object.desc.subobjects {
                    if let md::StateSubobject::DxilLibrary { library: bytes, .. } = subobject {
                        if index == library {
                            if bytes.is_empty() {
                                return Err(Error::InvalidOverride(format!(
                                    "Direct3D 12 state object {} DXIL library {library} is empty",
                                    state_object.raw()
                                )));
                            }
                            return Ok(bytes);
                        }
                        index += 1;
                    }
                }
                Err(Error::InvalidOverride(format!(
                    "shader {target}: state object {} has {index} DXIL libraries",
                    state_object.raw()
                )))
            }
        }
    }

    pub fn override_shader(
        &mut self,
        target: ShaderTarget,
        bytecode: Vec<u8>,
    ) -> Result<(), Error> {
        if self.shader_overrides.contains(&target) {
            return Err(Error::InvalidOverride(format!(
                "shader {target} is replaced more than once"
            )));
        }
        validate_shader_bytecode(&bytecode).map_err(|message| {
            Error::InvalidOverride(format!("shader {target} replacement {message}"))
        })?;
        match target {
            ShaderTarget::Pipeline { pipeline, stage } => {
                let desc = self.pipelines.get_mut(&pipeline).ok_or_else(|| {
                    Error::InvalidOverride(format!(
                        "Direct3D 12 pipeline {} is missing",
                        pipeline.raw()
                    ))
                })?;
                replace_pipeline_shader(desc, stage, bytecode).map_err(|message| {
                    Error::InvalidOverride(format!("shader {target}: {message}"))
                })?;
            }
            ShaderTarget::StateLibrary {
                state_object,
                library,
            } => {
                let object = self.state_objects.get_mut(&state_object).ok_or_else(|| {
                    Error::InvalidOverride(format!(
                        "Direct3D 12 state object {} is missing",
                        state_object.raw()
                    ))
                })?;
                let mut index = 0u32;
                let mut found = false;
                for subobject in &mut object.desc.subobjects {
                    if let md::StateSubobject::DxilLibrary { library: bytes, .. } = subobject {
                        if index == library {
                            *bytes = bytecode.clone();
                            found = true;
                            break;
                        }
                        index += 1;
                    }
                }
                if !found {
                    return Err(Error::InvalidOverride(format!(
                        "shader {target}: state object {} has {index} DXIL libraries",
                        state_object.raw()
                    )));
                }
            }
        }
        self.shader_overrides.insert(target);
        Ok(())
    }

    pub fn override_event_content(
        &mut self,
        frame: u32,
        event: u32,
        resource: ObjectId,
        data: Vec<u8>,
    ) -> Result<(), Error> {
        let frame_entry = self
            .frames
            .get(&frame)
            .ok_or(Error::MissingFrame { frame })?;
        let count = frame_entry.commands().count() as u32;
        if event == 0 || event > count {
            return Err(Error::InvalidOverride(format!(
                "event {event} does not exist in frame {frame} with {count} event(s)"
            )));
        }
        let entry = self.resource(resource)?;
        let expected = if entry.resource.is_buffer() {
            entry.resource.buffer_size().ok_or_else(|| {
                Error::InvalidOverride(format!(
                    "event edit for buffer {} has no size",
                    resource.raw()
                ))
            })? as usize
        } else if let md::ResourceKind::Texture(texture) = &entry.resource.kind
            && texture.sample_count > 1
        {
            let layout = crate::layout::msaa_layout(&entry.resource).map_err(|message| {
                Error::InvalidOverride(format!(
                    "multisampled texture {} has no editable content shape: {message}",
                    resource.raw()
                ))
            })?;
            usize::try_from(layout.total_bytes).map_err(|_| {
                Error::InvalidOverride(format!(
                    "multisampled texture {} content does not fit this host",
                    resource.raw()
                ))
            })?
        } else {
            self.contents
                .iter()
                .find(|((_, id, _), _)| *id == resource)
                .map(|(_, data)| data.len())
                .ok_or_else(|| {
                    Error::InvalidOverride(format!(
                        "texture {} has no captured content shape to edit",
                        resource.raw()
                    ))
                })?
        };
        if data.len() != expected {
            return Err(Error::InvalidOverride(format!(
                "event edit for resource {} has {} bytes, expected {expected}",
                resource.raw(),
                data.len()
            )));
        }
        if self.event_edits.contains_key(&(frame, event, resource)) {
            return Err(Error::InvalidOverride(format!(
                "resource {} content is replaced more than once at event {event}",
                resource.raw()
            )));
        }
        self.event_edits.insert((frame, event, resource), data);
        Ok(())
    }

    pub fn resource(&self, resource: ObjectId) -> Result<&Resource, Error> {
        self.resources.get(&resource).ok_or(Error::MissingResource {
            resource: resource.raw(),
        })
    }

    pub fn descriptors_for_frame(
        &self,
        frame: u32,
    ) -> BTreeMap<md::DescriptorRef, &md::Descriptor> {
        self.descriptors
            .range(
                (
                    frame,
                    md::DescriptorRef {
                        heap: ObjectId::from_raw(0),
                        index: 0,
                    },
                )..,
            )
            .take_while(|((candidate, _), _)| *candidate == frame)
            .map(|((_, reference), descriptor)| (*reference, descriptor))
            .collect()
    }

    pub fn presented_image(&self, frame: u32) -> Option<ObjectId> {
        self.frames
            .get(&frame)
            .and_then(|entry| entry.present)
            .map(|present| present.image)
    }

    pub fn check_replayable(&self, frame: u32) -> Result<&Frame, Error> {
        if let Some(blocker) = self.blockers.first() {
            return Err(Error::Blocker(blocker.clone()));
        }
        self.frames.get(&frame).ok_or(Error::MissingFrame { frame })
    }
}

pub fn write(path: &Path, records: &[md::Record]) -> Result<godray_format::Written, Error> {
    write_limited(path, records, None)
}

pub fn write_limited(
    path: &Path,
    records: &[md::Record],
    max_bytes: Option<u64>,
) -> Result<godray_format::Written, Error> {
    if !records
        .iter()
        .any(|record| matches!(record, md::Record::CaptureEnvironment(_)))
    {
        return Err(Error::MissingEnvironment);
    }
    let target = SpoolTarget::temporary();
    let mut objects = ChunkSpool::new(&target);
    let mut contents = ChunkSpool::new(&target);
    let mut recordings = ChunkSpool::new(&target);
    let mut frames = ChunkSpool::new(&target);
    let mut content_entries = Vec::new();
    for record in records {
        match record {
            md::Record::Content { data, .. } | md::Record::ContentPart { data, .. } => {
                content_entries.push((record.category(), data.as_slice()));
            }
            md::Record::ContentBlocks { .. } | md::Record::ContentPartBlocks { .. } => {
                return Err(Error::Windows(
                    "Direct3D 12 content blocks are generated from content records".to_owned(),
                ));
            }
            _ => {}
        }
    }
    let mut content_keys = if content_entries.is_empty() {
        Vec::new()
    } else {
        godray_format::content::push_dedup_contents(&mut contents, &content_entries)?
    }
    .into_iter();
    for record in records {
        match record {
            md::Record::Content {
                frame,
                stage,
                resource,
                data,
            } => {
                let keys = content_keys
                    .next()
                    .expect("content keys match content records");
                let blocks = md::Record::ContentBlocks {
                    frame: *frame,
                    stage: *stage,
                    resource: *resource,
                    data_len: data.len() as u64,
                    keys,
                };
                let payload = blocks.encode()?;
                contents.push(blocks.chunk_id(), blocks.category(), &payload)?;
            }
            md::Record::ContentPart {
                frame,
                stage,
                resource,
                offset,
                total,
                data,
            } => {
                let keys = content_keys
                    .next()
                    .expect("content keys match content records");
                let blocks = md::Record::ContentPartBlocks {
                    frame: *frame,
                    stage: *stage,
                    resource: *resource,
                    offset: *offset,
                    total: *total,
                    data_len: data.len() as u64,
                    keys,
                };
                let payload = blocks.encode()?;
                contents.push(blocks.chunk_id(), blocks.category(), &payload)?;
            }
            md::Record::ContentBlocks { .. } | md::Record::ContentPartBlocks { .. } => {
                unreachable!("content blocks were rejected before writing records");
            }
            _ => {
                let payload = record.encode()?;
                let spool = match record {
                    md::Record::ContentReuse(_) | md::Record::ContentPartReuse(_) => &mut contents,
                    md::Record::SparseContent { .. } => &mut contents,
                    md::Record::Submission { .. } | md::Record::Present { .. } => &mut recordings,
                    md::Record::FrameBegin(_) | md::Record::FrameEnd(_) => &mut frames,
                    _ => &mut objects,
                };
                spool.push(record.chunk_id(), record.category(), &payload)?;
            }
        }
    }
    let sections = [
        Section {
            kind: SectionKind::Objects,
            spool: &objects,
        },
        Section {
            kind: SectionKind::Contents,
            spool: &contents,
        },
        Section {
            kind: SectionKind::Recordings,
            spool: &recordings,
        },
        Section {
            kind: SectionKind::Frames,
            spool: &frames,
        },
    ];
    Ok(godray_format::write_limited(
        path,
        GraphicsApi::Direct3D12,
        &sections,
        max_bytes,
    )?)
}

fn push_count(out: &mut String, name: &str, count: usize) {
    use std::fmt::Write as _;
    if count > 0 {
        let _ = writeln!(out, "{name} {count}");
    }
}

pub fn summary(capture: &Capture) -> String {
    use std::fmt::Write as _;
    let mut out = String::new();
    let _ = writeln!(out, "file {}", capture.path.display());
    let _ = writeln!(out, "size {} chunks={}", capture.file_bytes, capture.chunks);
    let _ = writeln!(out, "api {}", GraphicsApi::Direct3D12);
    let _ = writeln!(out, "origin {}", capture.environment.describe());
    if let Some(info) = &capture.info {
        let _ = writeln!(out, "executable {}", info.executable);
        let _ = writeln!(out, "featureLevel 0x{:x}", info.feature_level);
    }
    if let Some(device) = &capture.device {
        let _ = writeln!(out, "device {}", device.name);
        let _ = writeln!(out, "adapterLuid 0x{:016x}", device.adapter_luid);
    }
    if let Some(runtime) = &capture.runtime {
        let _ = writeln!(out, "runtimeSdkVersion {}", runtime.sdk_version);
    }
    if let Some(depth) = capture.depth_uav {
        let _ = writeln!(
            out,
            "depthUav {} d32s8Layout {}",
            if depth.supported {
                "supported"
            } else {
                "unsupported"
            },
            if depth.d32s8_interleaved {
                "interleaved"
            } else {
                "separate"
            }
        );
    }
    if let Some(debug_break) = capture.debug_break {
        let _ = writeln!(
            out,
            "debugBreak halt={} liveDebugging={} cpu={}",
            debug_break.halt_supported,
            debug_break.live_debugging_supported,
            debug_break.cpu_supported
        );
    }
    if let Some(byte_offset) = capture.byte_offset_views {
        let _ = writeln!(
            out,
            "byteOffsetViews {}",
            if byte_offset.supported {
                "supported"
            } else {
                "unsupported"
            }
        );
    }
    if let Some(limits) = capture.variable_group_shared {
        let _ = writeln!(
            out,
            "variableGroupShared cs={} as={} ms={}",
            limits.compute, limits.amplification, limits.mesh
        );
    }
    if let Some(support) = capture.raytracing2 {
        let _ = writeln!(
            out,
            "raytracing2 clusters={} compressedTemplate={}",
            support.clusters_and_ptlas_supported, support.template_instance_prefers_compressed1
        );
    }
    let database_operations: usize = capture
        .state_object_databases
        .values()
        .map(|database| database.operations.len())
        .sum();
    push_count(&mut out, "resources", capture.resources.len());
    push_count(&mut out, "rootSignatures", capture.root_signatures.len());
    push_count(&mut out, "pipelines", capture.pipelines.len());
    push_count(&mut out, "descriptorHeaps", capture.descriptor_heaps.len());
    push_count(&mut out, "queues", capture.queues.len());
    push_count(&mut out, "fences", capture.fences.len());
    push_count(&mut out, "heaps", capture.heaps.len());
    push_count(&mut out, "queryHeaps", capture.query_heaps.len());
    push_count(
        &mut out,
        "commandSignatures",
        capture.command_signatures.len(),
    );
    push_count(&mut out, "swapchains", capture.swapchains.len());
    push_count(&mut out, "stateObjects", capture.state_objects.len());
    push_count(&mut out, "metaCommands", capture.meta_commands.len());
    push_count(&mut out, "video", capture.video_objects.len());
    push_count(
        &mut out,
        "stateObjectDatabases",
        capture.state_object_databases.len(),
    );
    push_count(
        &mut out,
        "stateObjectDatabaseOperations",
        database_operations,
    );
    push_count(
        &mut out,
        "shaderCacheSessions",
        capture.shader_cache_sessions.len(),
    );
    push_count(
        &mut out,
        "stateObjectIdentifiers",
        capture.state_object_identifiers.len(),
    );
    push_count(&mut out, "bufferAddresses", capture.buffer_addresses.len());
    push_count(&mut out, "faults", capture.faults.len());
    let _ = writeln!(out, "frames {}", capture.frames.len());
    for (&frame, entry) in &capture.frames {
        let _ = writeln!(out, "frame {frame} commands {}", entry.commands().count());
        if let Some(present) = entry.present {
            let _ = writeln!(
                out,
                "frame {frame} present {}#{} image {}",
                present.swapchain.raw(),
                present.image_index,
                present.image.raw()
            );
        }
    }
    let content_bytes: u64 = capture
        .contents
        .values()
        .map(|data| data.len() as u64)
        .sum();
    if content_bytes > 0 {
        let _ = writeln!(out, "contentBytes {content_bytes}");
    }
    let capture_stats = content_capture_stats(capture);
    if capture_stats != ContentCaptureStats::default() {
        let _ = writeln!(out, "contentCapture {}", capture_stats.summary());
    }
    let stream = capture.stats.stream;
    if stream.dedup_blocks > 0
        || stream.dedup_references > 0
        || stream.dedup_raw_bytes > 0
        || stream.dedup_stored_bytes > 0
        || stream.dedup_reused_blocks > 0
    {
        let _ = writeln!(out, "contentDedup {}", stream.dedup_summary(content_bytes));
    }
    if !capture.blockers.is_empty() {
        let _ = writeln!(out, "blockers {}", capture.blockers.len());
        for blocker in &capture.blockers {
            let _ = writeln!(out, "blocker {blocker}");
        }
    }
    if !capture.warnings.is_empty() {
        let _ = writeln!(out, "warnings {}", capture.warnings.len());
        for warning in &capture.warnings {
            let _ = writeln!(out, "warning {warning}");
        }
    }
    out
}

pub fn validate_text(capture: &Capture) -> String {
    use std::fmt::Write as _;
    let mut out = String::new();
    let _ = writeln!(out, "valid {}", capture.path.display());
    let _ = writeln!(out, "api {}", GraphicsApi::Direct3D12);
    let _ = writeln!(out, "chunks {}", capture.chunks);
    let _ = writeln!(
        out,
        "raw {} stored {}",
        capture.stats.stream.raw_bytes, capture.stored_bytes
    );
    if let Some(runtime) = &capture.runtime {
        let _ = writeln!(out, "runtimeSdkVersion {}", runtime.sdk_version);
    }
    if let Some(depth) = capture.depth_uav {
        let _ = writeln!(
            out,
            "depthUav {} d32s8Layout {}",
            if depth.supported {
                "supported"
            } else {
                "unsupported"
            },
            if depth.d32s8_interleaved {
                "interleaved"
            } else {
                "separate"
            }
        );
    }
    if let Some(debug_break) = capture.debug_break {
        let _ = writeln!(
            out,
            "debugBreak halt={} liveDebugging={} cpu={}",
            debug_break.halt_supported,
            debug_break.live_debugging_supported,
            debug_break.cpu_supported
        );
    }
    if let Some(byte_offset) = capture.byte_offset_views {
        let _ = writeln!(
            out,
            "byteOffsetViews {}",
            if byte_offset.supported {
                "supported"
            } else {
                "unsupported"
            }
        );
    }
    if let Some(limits) = capture.variable_group_shared {
        let _ = writeln!(
            out,
            "variableGroupShared cs={} as={} ms={}",
            limits.compute, limits.amplification, limits.mesh
        );
    }
    if let Some(support) = capture.raytracing2 {
        let _ = writeln!(
            out,
            "raytracing2 clusters={} compressedTemplate={}",
            support.clusters_and_ptlas_supported, support.template_instance_prefers_compressed1
        );
    }
    push_count(&mut out, "resources", capture.resources.len());
    push_count(&mut out, "rootSignatures", capture.root_signatures.len());
    push_count(&mut out, "pipelines", capture.pipelines.len());
    push_count(&mut out, "descriptorHeaps", capture.descriptor_heaps.len());
    push_count(&mut out, "queues", capture.queues.len());
    push_count(&mut out, "fences", capture.fences.len());
    push_count(&mut out, "heaps", capture.heaps.len());
    push_count(&mut out, "queryHeaps", capture.query_heaps.len());
    push_count(
        &mut out,
        "commandSignatures",
        capture.command_signatures.len(),
    );
    push_count(&mut out, "swapchains", capture.swapchains.len());
    push_count(&mut out, "stateObjects", capture.state_objects.len());
    push_count(&mut out, "metaCommands", capture.meta_commands.len());
    push_count(&mut out, "video", capture.video_objects.len());
    let database_operations: usize = capture
        .state_object_databases
        .values()
        .map(|database| database.operations.len())
        .sum();
    push_count(
        &mut out,
        "stateObjectDatabases",
        capture.state_object_databases.len(),
    );
    push_count(
        &mut out,
        "stateObjectDatabaseOperations",
        database_operations,
    );
    push_count(
        &mut out,
        "shaderCacheSessions",
        capture.shader_cache_sessions.len(),
    );
    push_count(
        &mut out,
        "stateObjectIdentifiers",
        capture.state_object_identifiers.len(),
    );
    push_count(&mut out, "bufferAddresses", capture.buffer_addresses.len());
    let query_results: usize = capture
        .frames
        .values()
        .map(|entry| entry.query_results.len())
        .sum();
    push_count(&mut out, "queryResults", query_results);
    push_count(&mut out, "tileMappings", capture.tile_mappings.len());
    push_count(&mut out, "descriptors", capture.descriptors.len());
    let content_bytes: u64 = capture
        .contents
        .values()
        .map(|data| data.len() as u64)
        .sum();
    let content_stats = content_capture_stats(capture);
    if content_stats != ContentCaptureStats::default() {
        let _ = writeln!(out, "contentCapture {}", content_stats.summary());
    }
    let stream = capture.stats.stream;
    if stream.dedup_blocks > 0
        || stream.dedup_references > 0
        || stream.dedup_raw_bytes > 0
        || stream.dedup_stored_bytes > 0
        || stream.dedup_reused_blocks > 0
    {
        let _ = writeln!(out, "contentDedup {}", stream.dedup_summary(content_bytes));
    }
    let _ = writeln!(out, "frames {}", capture.frames.len());
    if !capture.blockers.is_empty() {
        let _ = writeln!(out, "blockers {}", capture.blockers.len());
        for blocker in &capture.blockers {
            let _ = writeln!(out, "blocker {blocker}");
        }
    }
    if !capture.warnings.is_empty() {
        let _ = writeln!(out, "warnings {}", capture.warnings.len());
        for warning in &capture.warnings {
            let _ = writeln!(out, "warning {warning}");
        }
    }
    out
}

fn validate_database_key(key: &[u8], what: &str) -> Result<(), Error> {
    if key.is_empty() {
        return Err(Error::StateObjectDatabase(format!("{what} key is empty")));
    }
    Ok(())
}

fn validate_database_groups(
    groups: &[md::StateObjectDatabaseGroup],
    what: &str,
) -> Result<(), Error> {
    for group in groups {
        validate_database_key(&group.key, what)?;
    }
    Ok(())
}

pub fn frame_resources(capture: &Capture, frame: u32) -> Vec<ObjectId> {
    content_end_resources(capture, frame).into_iter().collect()
}

pub fn content_end_resources(capture: &Capture, frame: u32) -> BTreeSet<ObjectId> {
    godray_model::content_end_resources(&capture.contents, &capture.content_reuses, frame)
}

pub fn content_capture_stats(capture: &Capture) -> ContentCaptureStats {
    godray_model::content_capture_stats(
        &capture.content_stats,
        &capture.contents,
        &capture.content_reuses,
    )
}
