use std::path::PathBuf;

use thiserror::Error;

#[derive(Debug, Error)]
pub enum Error {
    #[error("{0}")]
    Frame(#[from] godray_vulkan::frame::Error),
    #[error("{0}")]
    Adapter(#[from] godray_query::adapter::Error),
    #[error("{0}")]
    Geometry(#[from] godray_vulkan::frame::geometry::Error),
    #[error("{0}")]
    GeometryQuery(#[from] godray_query::geometry::Error),
    #[error("{0}")]
    MeshGeometry(#[from] godray_vulkan::frame::meshgeom::Error),
    #[error("{0}")]
    Vulkan(#[from] godray_vulkan::layer::Error),
    #[error("{0}")]
    Replay(#[from] godray_vulkan::Error),
    #[error("{0}")]
    Direct3D(#[from] godray_direct3d::Error),
    #[error("{0}")]
    OpenGL(#[from] godray_opengl::Error),
    #[error("{0}")]
    DxDump(#[from] godray_direct3d::dxdmp::Error),
    #[error("Direct3D 11 captures do not support {command} yet")]
    Direct3D11Unsupported { command: &'static str },
    #[error("overdraw: {0}")]
    Overdraw(String),
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error("{0}")]
    Image(#[from] godray_image::Error),
    #[error("{0}")]
    Capture(#[from] godray_format::Error),
    #[error("json encoding failure: {0}")]
    Json(#[from] serde_json::Error),
    #[error("{command} is not supported for {api} captures")]
    UnsupportedCommand {
        command: &'static str,
        api: &'static str,
    },
    #[error("no program to launch; use -- <program> [args...]")]
    MissingProgram,
    #[error("{0}")]
    Target(String),
    #[error("target {name} does not exist")]
    TargetUnknown { name: String },
    #[error("target {name} pid {pid} is not running")]
    TargetExited { name: String, pid: u32 },
    #[error("target {name} pid {pid} is already running")]
    TargetRunning { name: String, pid: u32 },
    #[error("no running target")]
    NoTargets,
    #[error("multiple running targets: {names}; pass --target")]
    MultipleTargets { names: String },
    #[error("capture of target {target} timed out after {seconds} second(s)")]
    CaptureTimeout { target: String, seconds: u64 },
    #[error("executable has no parent directory")]
    MissingExecutableDirectory,
    #[error("cannot start {program}: {source}")]
    Spawn {
        program: String,
        source: std::io::Error,
    },
    #[error("exists: {path}")]
    DestinationExists { path: PathBuf },
    #[error(
        "no capture {path} (frames {frames}, exit {exit_code:?}); the layer may not have loaded or the program presented fewer frames"
    )]
    NoCapture {
        path: PathBuf,
        exit_code: Option<i32>,
        frames: String,
    },
    #[error("capture {path} failed: {message}")]
    CaptureFailed { path: PathBuf, message: String },
    #[error("resource {0} is a buffer and has no subresources")]
    BufferSubresource(u32),
    #[error("resource {0} has no {1} content")]
    MissingContent(u32, godray_model::vulkan::ContentStage),
    #[error("resource {0} content is incomplete")]
    IncompleteContent(u32),
    #[error("{path}: no extension; use .raw .png .exr .dds")]
    MissingExtension { path: PathBuf },
    #[error("content needs --out or --dir")]
    MissingDestination,
    #[error("{path}: unsupported .{extension}; use .raw .png .exr .dds")]
    UnsupportedExtension { path: PathBuf, extension: String },
    #[error("{0} has no presented image")]
    NoPresentedImage(PathBuf),
    #[error("resource {id} has no mip {mip} layer {layer}")]
    MissingSubresource { id: u32, mip: u32, layer: u32 },
    #[error("resource {id} mip {mip} layer {layer} has no {aspect} aspect")]
    MissingSubresourceAspect {
        id: u32,
        mip: u32,
        layer: u32,
        aspect: &'static str,
    },
    #[error("resource {id} has no {aspect} aspect")]
    MissingAspect { id: u32, aspect: &'static str },
    #[error("resource {id} is {kind}, not a buffer")]
    NotBuffer { id: u32, kind: String },
    #[error("stats --out requires an image resource")]
    StatsOverlayBuffer,
    #[error("{0}")]
    BufferQuery(#[from] godray_query::buffer::Error),
    #[error("{path}: unsupported buffer export; use .csv or .json")]
    BufferOutput { path: PathBuf },
    #[error("{path}: resource {id} has {slices} depth slices; use --dir, --slice or .raw")]
    MultiSlice { id: u32, slices: u32, path: PathBuf },
    #[error("a depth slice was requested but the content is not an image")]
    NotImage,
    #[error("a depth slice was requested but the image holds {depth} of them")]
    NotVolumetric { depth: u32 },
    #[error("shader {id}: {source}")]
    Shader {
        id: u32,
        source: godray_shader::Error,
    },
    #[error("shader source {target}: {message}")]
    ShaderSource { target: String, message: String },
    #[error("{path} has no event {event}")]
    MissingEvent { path: PathBuf, event: u32 },
    #[error("{path} has no frame {frame}; available frames: {frames}")]
    MissingFrame {
        path: PathBuf,
        frame: u32,
        frames: String,
    },
    #[error("{path} carries no frame")]
    NoFrames { path: PathBuf },
    #[error("event {event} has no target; pass --image")]
    MissingEventTarget { event: u32 },
    #[error("resource {resource} has no writer in the frame")]
    FlowNoWriter { resource: u32 },
    #[error("{path} has no resource {resource}")]
    MissingResource { path: PathBuf, resource: u32 },
    #[error("{path} has no pipeline or state object {pipeline}")]
    MissingPipeline { path: PathBuf, pipeline: u32 },
    #[error("replay raised {count} Vulkan validation error(s)")]
    ReplayValidation { count: usize },
    #[error("texel query: {0}")]
    TexelQuery(String),
    #[error("replay raised {count} Direct3D 12 validation error(s):\n{messages}")]
    Direct3DValidation { count: usize, messages: String },
    #[error("replay raised {count} Direct3D 11 validation error(s):\n{messages}")]
    Direct3D11Validation { count: usize, messages: String },
    #[error("replay raised {count} OpenGL validation error(s):\n{messages}")]
    OpenGLValidation { count: usize, messages: String },
    #[error("replay differs in {differing}/{total} bytes")]
    ReplayMismatch { differing: u64, total: u64 },
    #[error("replay could not read {bytes} byte(s), so equality is unproven")]
    ReplayUnreadable { bytes: u64 },
    #[error(
        "replay compared {spans} span(s) of {resources} resource(s) whose ordering the capture cannot prove, so equality is unproven"
    )]
    ReplayUnproven { spans: usize, resources: usize },
    #[error(
        "replay could not compare {resources} captured resource(s) holding {bytes} byte(s), so equality is unproven"
    )]
    ReplayUncovered { resources: usize, bytes: u64 },
    #[error(
        "the frame uses {resources} resource(s) the capture holds no content for, so equality is unproven"
    )]
    ReplayUncaptured { resources: usize },
    #[error("replay never compared {bytes} captured byte(s), so equality is unproven")]
    ReplayUnverified { bytes: u64 },
    #[error("the capture holds no byte the replay can compare, so equality is unproven")]
    ReplayNoBytes,
    #[error("replay reproduced {count} captured query value(s) differently")]
    QueryMismatch { count: usize },
    #[error("the captures differ")]
    CapturesDiffer,
    #[error("the events differ")]
    EventsDiffer,
    #[error("cannot diff captures from different APIs: left {left}, right {right}")]
    DiffApi {
        left: &'static str,
        right: &'static str,
    },
    #[error("image comparison options require --content for diff")]
    ImageOptionsNeedContent,
    #[error(
        "unknown state-diff category {0:?}; expected state, binding, attachment or root-parameter"
    )]
    StateDiffCategory(String),
    #[error("audit found {count} finding(s) at or above {severity}")]
    AuditFailed {
        severity: &'static str,
        count: usize,
    },
    #[error("{0}")]
    Minimize(godray_minimize::oracle::Error),
    #[error("shader trace records must be between 1 and {max}")]
    ShaderTraceRecords { max: u32 },
    #[error("shader trace selection: {0}")]
    ShaderTraceSelection(&'static str),
    #[error("source filter: {0}")]
    SourceFilter(String),
    #[error("event filter: {0}")]
    EventFilter(String),
    #[error("diagnostic filter: {0}")]
    DiagnosticFilter(String),
    #[error("sync filter: {0}")]
    SyncFilter(String),
    #[error("{0}")]
    ResourceKind(String),
    #[error("shader instrumentation selection: {0}")]
    ShaderInstrumentationSelection(&'static str),
    #[error("shader message limit must be between 1 and {max}")]
    MessageLimit { max: u32 },
    #[error("shader message stage selection: {0}")]
    MessageStage(&'static str),
    #[error("no call stack recorded for {target}")]
    MissingStack { target: String },
    #[error("symbol file {path}: {message}")]
    StackSymbol { path: PathBuf, message: String },
    #[error("{0}")]
    Session(String),
    #[error("{0}")]
    Annotation(String),
    #[error("{0}")]
    Android(String),
    #[error("{0}")]
    Forward(String),
    #[error(
        "capture was recorded on {recorded}; remote host {target} is {remote}; replay requires the same operating system and architecture"
    )]
    RemoteEnvironment {
        recorded: String,
        target: String,
        remote: String,
    },
    #[error(
        "capture was recorded on {recorded}; replay requires the same operating system and architecture, but this host is {current}; pass --remote <host> to replay on a matching remote host"
    )]
    EnvironmentMismatch { recorded: String, current: String },
    #[error("{message}")]
    Remote { message: String, code: i32 },
    #[error("{0}")]
    Environment(#[from] godray_environment::Error),
    #[error("{0}")]
    Provision(#[from] godray_provision::Error),
    #[error("{0}")]
    Update(#[from] godray_update::Error),
    #[error("{0}")]
    Uninstall(#[from] godray_uninstall::Error),
    #[error("{source}")]
    Reported {
        output: String,
        #[source]
        source: Box<Error>,
    },
}

impl Error {
    pub fn with_output(self, output: String) -> Self {
        if output.is_empty() {
            return self;
        }
        Self::Reported {
            output,
            source: Box::new(self),
        }
    }

    pub fn split_output(self) -> (Self, String) {
        match self {
            Self::Reported { output, source } => (*source, output),
            other => (other, String::new()),
        }
    }

    pub const fn exit_code(&self) -> i32 {
        match self {
            Self::Reported { source, .. } => source.exit_code(),
            Self::ReplayMismatch { .. }
            | Self::ReplayUnproven { .. }
            | Self::ReplayUncovered { .. }
            | Self::ReplayUncaptured { .. }
            | Self::ReplayUnverified { .. }
            | Self::ReplayNoBytes
            | Self::ReplayUnreadable { .. }
            | Self::QueryMismatch { .. }
            | Self::CapturesDiffer
            | Self::EventsDiffer
            | Self::AuditFailed { .. } => 3,
            Self::Remote { code, .. } => *code,
            _ => 1,
        }
    }
}
