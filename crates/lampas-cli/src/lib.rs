use std::collections::BTreeSet;
use std::ffi::OsString;
use std::path::PathBuf;

use clap::{Args, Parser, Subcommand, ValueEnum};
use lampas_frame::{Capture, Frame};
use lampas_model::vulkan::ContentStage;
use thiserror::Error;

mod adb;
pub mod android;
mod android_replay;
mod annotations;
mod buffer;
pub mod calls;
pub mod content;
mod diff;
mod direct3d;
mod direct3d11;
mod direct3d_content;
#[cfg(unix)]
pub mod embed;
pub mod format;
mod init;
mod launcher;
mod metal;
mod replay_compare;
mod replay_image;
mod replay_target;
pub mod report;
mod search;
pub mod session;
pub mod shader;
mod shader_source;
pub mod stack;
mod target;
mod texel;
mod views;
mod vulkan;

#[derive(Debug, Error)]
pub enum Error {
    #[error("{0}")]
    Frame(#[from] lampas_frame::Error),
    #[error("{0}")]
    Adapter(#[from] lampas_query::adapter::Error),
    #[error("{0}")]
    Geometry(#[from] lampas_frame::geometry::Error),
    #[error("{0}")]
    GeometryQuery(#[from] lampas_query::geometry::Error),
    #[error("{0}")]
    MeshGeometry(#[from] lampas_frame::meshgeom::Error),
    #[error("{0}")]
    Vulkan(#[from] lampas_capture::Error),
    #[error("{0}")]
    Replay(#[from] lampas_replay::Error),
    #[error("{0}")]
    Direct3D(#[from] lampas_direct3d::file::Error),
    #[error("{0}")]
    DxDump(#[from] lampas_direct3d::dxdmp::Error),
    #[error("{0}")]
    Metal(#[from] lampas_metal::file::Error),
    #[error("Direct3D 11 captures do not support {command} yet")]
    Direct3D11Unsupported { command: &'static str },
    #[error("replay raised {count} Metal validation error(s):\n{messages}")]
    MetalValidation { count: usize, messages: String },
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error("{0}")]
    Image(#[from] lampas_image::Error),
    #[error("{0}")]
    Capture(#[from] lampas_format::Error),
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
    MissingContent(u32, lampas_model::vulkan::ContentStage),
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
    #[error("{0}")]
    BufferQuery(#[from] lampas_query::buffer::Error),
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
        source: lampas_shader::Error,
    },
    #[error("shader source {target}: {message}")]
    ShaderSource { target: String, message: String },
    #[error("{path} has no event {event}")]
    MissingEvent { path: PathBuf, event: u32 },
    #[error("{path} has no frame {frame}")]
    MissingFrame { path: PathBuf, frame: u32 },
    #[error("{path} carries no frame")]
    NoFrames { path: PathBuf },
    #[error("event {event} has no target; pass --image")]
    MissingEventTarget { event: u32 },
    #[error("resource {resource} has no writer in the frame")]
    FlowNoWriter { resource: u32 },
    #[error("{path} has no resource {resource}")]
    MissingResource { path: PathBuf, resource: u32 },
    #[error("replay raised {count} Vulkan validation error(s)")]
    ReplayValidation { count: usize },
    #[error("texel query: {0}")]
    TexelQuery(String),
    #[error("replay raised {count} Direct3D 12 validation error(s):\n{messages}")]
    Direct3DValidation { count: usize, messages: String },
    #[error("replay raised {count} Direct3D 11 validation error(s):\n{messages}")]
    Direct3D11Validation { count: usize, messages: String },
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
    Minimize(lampas_minimize::oracle::Error),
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
    #[error(
        "capture was recorded in {recorded}; replay must run there, but this host is {current}"
    )]
    EnvironmentMismatch { recorded: String, current: String },
    #[error("{message}")]
    Remote { message: String, code: i32 },
    #[error("{0}")]
    Environment(#[from] lampas_environment::Error),
    #[error("{0}")]
    Provision(#[from] lampas_provision::Error),
    #[error("{0}")]
    Update(#[from] lampas_update::Error),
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

thread_local! {
    static NOTES: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

pub(crate) fn note(text: impl AsRef<str>) {
    let text = text.as_ref();
    NOTES.with(|slot| {
        let mut slot = slot.borrow_mut();
        if let Some(buffer) = slot.as_mut() {
            buffer.push_str(text);
            buffer.push('\n');
        } else {
            eprintln!("{text}");
        }
    });
}

pub(crate) fn capture_notes<T>(action: impl FnOnce() -> T) -> (T, String) {
    let previous = NOTES.with(|slot| slot.borrow_mut().replace(String::new()));
    let result = action();
    let notes = NOTES
        .with(|slot| slot.borrow_mut().take())
        .unwrap_or_default();
    NOTES.with(|slot| *slot.borrow_mut() = previous);
    (result, notes)
}

#[derive(Args, Clone, Debug, Default)]
pub(crate) struct ImageCompareArgs {
    #[arg(
        long,
        default_value_t = 0.0,
        value_name = "ABS",
        help = "Absolute per-channel tolerance for image comparisons"
    )]
    pub(crate) image_tolerance: f64,
    #[arg(
        long,
        default_value_t = 0.0,
        value_name = "REL",
        help = "Relative per-channel tolerance for image comparisons"
    )]
    pub(crate) relative_tolerance: f64,
    #[arg(long, help = "Ignore alpha channel differences when comparing images")]
    pub(crate) ignore_alpha: bool,
    #[arg(
        long,
        help = "Treat NaN values at the same pixel as equal when comparing images"
    )]
    pub(crate) nan_equal: bool,
    #[arg(
        long,
        value_name = "DIR",
        help = "Write differing image heatmaps as PNG files into this directory"
    )]
    pub(crate) diff_out: Option<PathBuf>,
}

impl ImageCompareArgs {
    pub(crate) fn options(&self) -> lampas_image::ImageCompareOptions {
        lampas_image::ImageCompareOptions {
            absolute_tolerance: self.image_tolerance,
            relative_tolerance: self.relative_tolerance,
            ignore_alpha: self.ignore_alpha,
            nan_equal: self.nan_equal,
        }
    }

    pub(crate) fn requested(&self) -> bool {
        self.options() != lampas_image::ImageCompareOptions::default() || self.diff_out.is_some()
    }

    pub(crate) fn resolved(&self) -> Result<Option<lampas_image::ImageCompareOptions>, Error> {
        for value in [self.image_tolerance, self.relative_tolerance] {
            if !value.is_finite() || value < 0.0 {
                return Err(Error::Image(lampas_image::Error::InvalidTolerance {
                    value,
                }));
            }
        }
        Ok(self.requested().then(|| self.options()))
    }
}

#[derive(Args, Clone, Debug, Default)]
pub(crate) struct ReplayTargetArgs {
    #[arg(
        long,
        help = "Device serial of the replay environment (Android ADB device)"
    )]
    pub(crate) device: Option<String>,
    #[arg(long, help = "ADB executable used to reach an Android replay device")]
    pub(crate) adb: Option<PathBuf>,
}

#[derive(Args, Clone, Debug, Default)]
pub(crate) struct ShaderDebugArgs {
    #[arg(
        long = "pdb-dir",
        value_name = "DIR",
        help = "Directory to search recursively for external shader PDB files; may be repeated"
    )]
    pub(crate) pdb_dir: Vec<PathBuf>,
}

#[derive(Clone, Copy, Debug, ValueEnum)]
enum ContentStageArg {
    Start,
    End,
}

#[derive(Clone, Copy, Debug, ValueEnum)]
enum ShaderTraceArg {
    Vertex,
    TessellationControl,
    TessellationEvaluation,
    Geometry,
    Fragment,
    Compute,
    Task,
    Mesh,
    Object,
    Tile,
    RayGeneration,
    Intersection,
    AnyHit,
    ClosestHit,
    Miss,
    Callable,
}

#[derive(Clone, Copy, Debug, ValueEnum)]
enum PropertyArg {
    Differs,
    Fails,
    Identical,
    Validation,
}

impl From<PropertyArg> for lampas_minimize::Property {
    fn from(value: PropertyArg) -> Self {
        match value {
            PropertyArg::Differs => Self::Differs,
            PropertyArg::Fails => Self::Fails,
            PropertyArg::Identical => Self::Identical,
            PropertyArg::Validation => Self::Validation,
        }
    }
}

#[derive(Clone, Copy, Debug, ValueEnum)]
enum GeometryStageArg {
    PreRasterization,
    Vertex,
    TessellationControl,
    TessellationEvaluation,
    Geometry,
    Mesh,
}

impl From<GeometryStageArg> for lampas_query::geometry::ExportStage {
    fn from(value: GeometryStageArg) -> Self {
        match value {
            GeometryStageArg::PreRasterization => Self::PreRasterization,
            GeometryStageArg::Vertex => Self::Vertex,
            GeometryStageArg::TessellationControl => Self::TessellationControl,
            GeometryStageArg::TessellationEvaluation => Self::TessellationEvaluation,
            GeometryStageArg::Geometry => Self::Geometry,
            GeometryStageArg::Mesh => Self::Mesh,
        }
    }
}

impl From<ContentStageArg> for ContentStage {
    fn from(value: ContentStageArg) -> Self {
        match value {
            ContentStageArg::Start => Self::Start,
            ContentStageArg::End => Self::End,
        }
    }
}

#[derive(Clone, Copy, Debug, ValueEnum)]
enum AspectArg {
    Color,
    Depth,
    Stencil,
    Plane0,
    Plane1,
    Plane2,
    /// Recombine every plane of a multi-planar image into RGB.
    Planes,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub(crate) enum EventAccessArg {
    Read,
    Write,
    State,
}

impl From<EventAccessArg> for lampas_query::AccessFilter {
    fn from(value: EventAccessArg) -> Self {
        match value {
            EventAccessArg::Read => Self::Read,
            EventAccessArg::Write => Self::Write,
            EventAccessArg::State => Self::State,
        }
    }
}

#[derive(Args, Clone, Debug, Default)]
pub(crate) struct EventFilterArgs {
    #[arg(
        long,
        value_delimiter = ',',
        value_name = "KIND",
        help = "Only list events of this kind or group; may be repeated or comma separated (draw, dispatch, copy, resolve, clear, barrier, pass, marker, present, query, execute, build, state, discard, action, other or an exact event kind name)"
    )]
    pub(crate) kind: Vec<String>,
    #[arg(
        long,
        value_name = "TEXT",
        help = "Only list events whose label contains this text (case-insensitive)"
    )]
    pub(crate) find: Option<String>,
    #[arg(
        long,
        value_name = "ID",
        help = "Only list events accessing this resource; may be repeated"
    )]
    pub(crate) resource: Vec<u32>,
    #[arg(
        long,
        value_name = "ID",
        help = "Only list events using this pipeline or state object; may be repeated"
    )]
    pub(crate) pipeline: Vec<u32>,
    #[arg(
        long,
        value_enum,
        help = "Only list events with an access of this kind"
    )]
    pub(crate) access: Option<EventAccessArg>,
    #[arg(
        long,
        value_name = "EVENT",
        help = "Only list events with this event id or later"
    )]
    pub(crate) from: Option<u32>,
    #[arg(
        long,
        value_name = "EVENT",
        help = "Only list events up to this event id"
    )]
    pub(crate) to: Option<u32>,
}

impl EventFilterArgs {
    pub(crate) fn build(&self) -> Result<lampas_query::EventFilter, Error> {
        build_event_filter(
            &self.kind,
            self.find.as_deref(),
            &self.resource,
            &self.pipeline,
            self.access,
            self.from,
            self.to,
        )
    }
}

#[derive(Args, Clone, Debug, Default)]
pub(crate) struct SyncFilterArgs {
    #[arg(long, help = "Only show operations on this resource id")]
    pub(crate) resource: Option<u32>,
    #[arg(long, help = "Only show operations issued at this event id")]
    pub(crate) event: Option<u32>,
    #[arg(
        long,
        value_name = "EVENT",
        help = "Only show operations at or after this event id"
    )]
    pub(crate) from: Option<u32>,
    #[arg(
        long,
        value_name = "EVENT",
        help = "Only show operations at or before this event id"
    )]
    pub(crate) to: Option<u32>,
    #[arg(
        long,
        value_delimiter = ',',
        value_name = "KIND",
        help = "Only show operations of this kind; may be repeated or comma separated"
    )]
    pub(crate) kind: Vec<String>,
    #[arg(
        long,
        value_name = "LAYOUT",
        help = "Only show operations or diagnostics involving this state or layout name (case-insensitive)"
    )]
    pub(crate) layout: Option<String>,
}

impl SyncFilterArgs {
    pub(crate) fn build(&self) -> Result<lampas_query::SyncFilter, Error> {
        if let (Some(from), Some(to)) = (self.from, self.to)
            && from > to
        {
            return Err(Error::SyncFilter(format!(
                "event range start {from} is after end {to}"
            )));
        }
        Ok(lampas_query::SyncFilter {
            resource: self.resource,
            event: self.event,
            from: self.from,
            to: self.to,
            kinds: self.kind.clone(),
            layout: self.layout.clone(),
        })
    }
}

#[derive(Clone, Copy, Debug, ValueEnum)]
enum ImageAspectArg {
    Color,
    Depth,
    Stencil,
    Plane0,
    Plane1,
    Plane2,
}

impl From<ImageAspectArg> for lampas_image::ImageAspect {
    fn from(value: ImageAspectArg) -> Self {
        match value {
            ImageAspectArg::Color => Self::Color,
            ImageAspectArg::Depth => Self::Depth,
            ImageAspectArg::Stencil => Self::Stencil,
            ImageAspectArg::Plane0 => Self::Plane0,
            ImageAspectArg::Plane1 => Self::Plane1,
            ImageAspectArg::Plane2 => Self::Plane2,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, ValueEnum)]
enum AuditSeverityArg {
    Info,
    Warning,
    Error,
    Critical,
}

impl From<AuditSeverityArg> for lampas_query::AuditSeverity {
    fn from(value: AuditSeverityArg) -> Self {
        match value {
            AuditSeverityArg::Info => Self::Info,
            AuditSeverityArg::Warning => Self::Warning,
            AuditSeverityArg::Error => Self::Error,
            AuditSeverityArg::Critical => Self::Critical,
        }
    }
}

impl From<AspectArg> for content::AspectChoice {
    fn from(value: AspectArg) -> Self {
        match value {
            AspectArg::Color => Self::Aspect(lampas_image::ImageAspect::Color),
            AspectArg::Depth => Self::Aspect(lampas_image::ImageAspect::Depth),
            AspectArg::Stencil => Self::Aspect(lampas_image::ImageAspect::Stencil),
            AspectArg::Plane0 => Self::Aspect(lampas_image::ImageAspect::Plane0),
            AspectArg::Plane1 => Self::Aspect(lampas_image::ImageAspect::Plane1),
            AspectArg::Plane2 => Self::Aspect(lampas_image::ImageAspect::Plane2),
            AspectArg::Planes => Self::Recombined,
        }
    }
}

#[derive(Args)]
pub(crate) struct CaptureOptions {
    #[arg(long, help = "Capture file to write")]
    out: Option<PathBuf>,
    #[arg(
        long,
        default_value = "1",
        help = "Frame index or inclusive range to capture (1-based), such as 3 or 3..5"
    )]
    frames: String,
    #[arg(long, help = "Terminate the program after this many seconds")]
    timeout: Option<u64>,
    #[arg(long, help = "Terminate the program once the capture is written")]
    exit: bool,
    #[arg(
        long,
        help = "Fail the capture if its output would exceed this many bytes"
    )]
    max_bytes: Option<u64>,
    #[arg(
        long,
        help = "Enable the Vulkan validation layer in the captured application"
    )]
    validate: bool,
}

#[derive(Args)]
pub(crate) struct FrameArg {
    #[arg(
        long,
        help = "Frame index to inspect; defaults to the last captured frame"
    )]
    frame: Option<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum CaptureApi {
    Vulkan,
    Direct3d,
    Metal,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum InitComponent {
    Adb,
    Ndk,
    D3d12,
    Dxc,
}

impl From<InitComponent> for lampas_environment::Component {
    fn from(value: InitComponent) -> Self {
        match value {
            InitComponent::Adb => Self::Adb,
            InitComponent::Ndk => Self::Ndk,
            InitComponent::D3d12 => Self::D3d12,
            InitComponent::Dxc => Self::Dxc,
        }
    }
}

#[derive(Args)]
pub(crate) struct BufferArgs {
    #[command(flatten)]
    pub(crate) frame: FrameArg,
    pub(crate) capture: PathBuf,
    #[arg(long, help = "Buffer resource id from the resources listing")]
    pub(crate) resource: u32,
    #[arg(
        long,
        value_enum,
        default_value = "end",
        help = "Capture stage to decode; with --event, start decodes right before the event and end right after"
    )]
    pub(crate) stage: ContentStageArg,
    #[arg(
        long,
        help = "Decode content right after this event executes, or right before it with --stage start, by replaying the frame"
    )]
    pub(crate) event: Option<u32>,
    #[arg(long, help = "Enable the validation layer during event replay")]
    pub(crate) validate: bool,
    #[arg(
        long,
        conflicts_with = "format",
        help = "Shader label, id or entry filter whose reflection supplies the row layout"
    )]
    pub(crate) shader: Option<String>,
    #[arg(
        long,
        conflicts_with = "format",
        help = "Shader buffer binding by name, set:binding or slot for --shader"
    )]
    pub(crate) binding: Option<String>,
    #[arg(
        long,
        conflicts_with_all = ["shader", "binding"],
        help = "Explicit row format: f16/f32/f64, bf16, f8e4m3/f8e5m2/f8e8m0, f6e2m3/f6e3m2, f4e2m1, mxint8, i8..i64, u8..u64 or bool, with xN vectors and matRxC or xRxC matrices such as f32x4, float4 or mat4x3; mxfp4, mxfp6e2m3, mxfp6e3m2, mxfp8e4m3, mxfp8e5m2 and mxint8block decode 32-element blocks with a leading E8M0 scale byte, and sub-byte elements pack least-significant bit first"
    )]
    pub(crate) format: Option<String>,
    #[arg(long, help = "Interpret explicit matrices as row-major")]
    pub(crate) row_major: bool,
    #[arg(
        long,
        default_value_t = 0,
        help = "Byte offset of the selection within buffer content"
    )]
    pub(crate) offset: u64,
    #[arg(long, help = "Byte stride between rows; defaults to the layout size")]
    pub(crate) stride: Option<u32>,
    #[arg(
        long,
        help = "Number of rows in the selection; defaults to every whole row"
    )]
    pub(crate) count: Option<u32>,
    #[arg(long, conflicts_with = "page", help = "First selected row to show")]
    pub(crate) first: Option<u32>,
    #[arg(
        long,
        conflicts_with = "page",
        help = "Maximum rows to show; defaults to every selected row"
    )]
    pub(crate) limit: Option<u32>,
    #[arg(
        long,
        conflicts_with_all = ["first", "limit"],
        help = "Zero-based page of rows to show"
    )]
    pub(crate) page: Option<u32>,
    #[arg(
        long,
        requires = "page",
        help = "Rows per page for --page; defaults to 64"
    )]
    pub(crate) page_size: Option<u32>,
    #[arg(
        long,
        value_name = "FILE",
        conflicts_with = "json",
        help = "Write selected rows to a .csv or .json file"
    )]
    pub(crate) out: Option<PathBuf>,
    #[arg(long, help = "Overwrite an existing export file")]
    pub(crate) force: bool,
    #[arg(long, help = "Emit machine readable json")]
    pub(crate) json: bool,
    #[command(flatten)]
    pub(crate) target: ReplayTargetArgs,
    #[command(flatten)]
    pub(crate) debug: ShaderDebugArgs,
}

#[derive(Parser)]
#[command(
    name = "lampas",
    version,
    about = "Frame capture and inspection for Vulkan, Direct3D 12, Direct3D 11 and Metal"
)]
pub struct Arguments {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    #[command(about = "Launch a program detached with capture armed")]
    Launch {
        #[arg(long, help = "Target name; generated when omitted")]
        name: Option<String>,
        #[arg(
            long,
            value_delimiter = ',',
            help = "Graphics APIs to hook in the launched program; defaults to vulkan,direct3d,metal"
        )]
        apis: Option<Vec<CaptureApi>>,
        #[arg(
            long,
            help = "Write program stdout and stderr to this file; defaults inside the target directory"
        )]
        log: Option<PathBuf>,
        #[arg(
            long,
            help = "Enable API validation layers in the launched program (Vulkan validation layer, Direct3D debug layer, Metal validation)"
        )]
        validate: bool,
        #[arg(
            required = true,
            num_args = 1..,
            trailing_var_arg = true,
            allow_hyphen_values = true,
            help = "Program to run, followed by its arguments"
        )]
        program: Vec<OsString>,
    },
    #[command(about = "Trigger a running target to capture its next presented frames")]
    Capture {
        #[arg(long, help = "Target name; defaults to the only running target")]
        target: Option<String>,
        #[arg(long, help = "Capture file to write")]
        out: Option<PathBuf>,
        #[arg(
            long,
            default_value_t = 0,
            help = "Number of presented frames to skip before capturing"
        )]
        skip: u32,
        #[arg(
            long,
            default_value_t = 1,
            help = "Number of consecutive presented frames to capture"
        )]
        frames: u32,
        #[arg(
            long,
            default_value_t = 60,
            help = "Seconds to wait for the capture to finish"
        )]
        timeout: u64,
        #[arg(
            long,
            help = "Fail the capture if its output would exceed this many bytes"
        )]
        max_bytes: Option<u64>,
        #[command(flatten)]
        debug: ShaderDebugArgs,
    },
    #[command(about = "List running launched targets")]
    Targets,
    #[command(about = "Stop a running launched target")]
    Stop {
        #[arg(long, help = "Target name; defaults to the only running target")]
        target: Option<String>,
        #[arg(
            long,
            default_value_t = 5,
            help = "Seconds to wait before forcing termination"
        )]
        timeout: u64,
    },
    #[command(about = "Capture frames from an Android application through ADB")]
    Android {
        #[command(flatten)]
        options: CaptureOptions,
        #[arg(
            long,
            help = "ADB device serial; defaults to the only connected device"
        )]
        device: Option<String>,
        #[arg(
            long,
            required_unless_present = "process",
            help = "Android package name to capture"
        )]
        package: Option<String>,
        #[arg(
            long,
            help = "Android process name to capture, such as package:remote; defaults to every process of the package"
        )]
        process: Option<String>,
        #[arg(
            long,
            help = "Launcher activity component, such as package/.MainActivity; defaults to the package launcher activity"
        )]
        activity: Option<String>,
        #[arg(long, help = "Android capture layer library to deploy")]
        layer: Option<PathBuf>,
        #[arg(long, help = "ADB executable to run")]
        adb: Option<PathBuf>,
    },
    #[command(about = "Show a capture overview")]
    Summary {
        #[command(flatten)]
        frame: FrameArg,
        capture: PathBuf,
        #[arg(long, help = "Emit machine readable json")]
        json: bool,
    },
    #[command(about = "List frame events or API calls")]
    Events {
        #[command(flatten)]
        frame: FrameArg,
        capture: PathBuf,
        #[arg(
            long,
            conflicts_with = "calls",
            help = "Only list draw and dispatch events"
        )]
        draws: bool,
        #[arg(
            long,
            conflicts_with_all = ["kind", "find", "resource", "pipeline", "access", "from", "to"],
            help = "List API calls instead of frame events"
        )]
        calls: bool,
        #[command(flatten)]
        filter: EventFilterArgs,
        #[arg(long, help = "Stop after this many entries")]
        limit: Option<usize>,
        #[arg(long, help = "Emit machine readable json")]
        json: bool,
    },
    #[command(about = "List captured frames and their event summaries")]
    Frames {
        capture: PathBuf,
        #[arg(long, help = "Emit machine readable json")]
        json: bool,
    },
    #[command(about = "List render passes in a frame")]
    Passes {
        #[command(flatten)]
        frame: FrameArg,
        capture: PathBuf,
        #[arg(
            long,
            help = "Include pass resource dependency edges and unused targets"
        )]
        deps: bool,
        #[arg(
            long,
            conflicts_with_all = ["json", "deps"],
            help = "Emit the pass dependency graph in Graphviz DOT format"
        )]
        dot: bool,
        #[arg(long, help = "Emit machine readable json")]
        json: bool,
    },
    #[command(about = "List resources written in the frame that no later event reads")]
    Unused {
        #[command(flatten)]
        frame: FrameArg,
        capture: PathBuf,
        #[arg(long, help = "Emit machine readable json")]
        json: bool,
    },
    #[command(about = "Show the full state of one frame event")]
    Draw {
        #[command(flatten)]
        frame: FrameArg,
        capture: PathBuf,
        #[arg(help = "Event id from the events listing")]
        event: u32,
        #[arg(long, help = "Emit machine readable json")]
        json: bool,
    },
    #[command(about = "Compare the state of two events within or across captures")]
    StateDiff {
        #[command(flatten)]
        frame: FrameArg,
        capture: PathBuf,
        #[arg(help = "Event id from the left capture")]
        left: u32,
        #[arg(help = "Event id from the right capture")]
        right: u32,
        #[arg(
            long,
            value_name = "PATH",
            help = "Capture containing the right event; defaults to the left capture"
        )]
        right_capture: Option<PathBuf>,
        #[arg(
            long,
            help = "Frame of the right event; defaults to the left frame in the same capture, or the frame at the same position in a different right capture"
        )]
        right_frame: Option<u32>,
        #[arg(
            long,
            value_delimiter = ',',
            value_name = "CATEGORY",
            help = "Only compare these categories; may be repeated or comma separated (state, binding, attachment, root-parameter)"
        )]
        category: Vec<String>,
        #[arg(long, help = "Exit with code 3 when the events differ")]
        fail_on_difference: bool,
        #[arg(long, help = "Emit machine readable json")]
        json: bool,
    },
    #[command(
        about = "Show captured GPU device fault reports, shader abort messages or DirectX dump files"
    )]
    Fault {
        capture: PathBuf,
        #[arg(long, help = "Emit machine readable json")]
        json: bool,
    },
    #[command(about = "List captured API debug and validation messages")]
    Diagnostics {
        #[command(flatten)]
        frame: FrameArg,
        capture: PathBuf,
        #[arg(
            long,
            value_delimiter = ',',
            value_name = "SEVERITY",
            help = "Only show messages with this severity; may be repeated or comma separated (verbose, info, warning, error, corruption)"
        )]
        severity: Vec<String>,
        #[arg(
            long,
            value_delimiter = ',',
            value_name = "CATEGORY",
            help = "Only show messages in this category; may be repeated or comma separated"
        )]
        category: Vec<String>,
        #[arg(
            long,
            value_name = "EVENT",
            help = "Only show messages recorded for this event id"
        )]
        event: Option<u32>,
        #[arg(long, help = "Emit machine readable json")]
        json: bool,
    },
    #[command(
        about = "Report capture blockers, API diagnostics, faults, sync issues and unused targets"
    )]
    Audit {
        #[command(flatten)]
        frame: FrameArg,
        capture: PathBuf,
        #[arg(
            long,
            value_enum,
            default_value = "info",
            help = "Minimum severity to report: info, warning, error or critical"
        )]
        severity: AuditSeverityArg,
        #[arg(
            long,
            value_enum,
            help = "Exit with code 3 when any finding reaches this severity"
        )]
        fail_on: Option<AuditSeverityArg>,
        #[arg(long, help = "Emit machine readable json")]
        json: bool,
    },
    #[command(about = "Show the call stack recorded for an event or resource")]
    Stack {
        #[command(flatten)]
        frame: FrameArg,
        capture: PathBuf,
        #[arg(
            long,
            conflicts_with = "resource",
            required_unless_present = "resource",
            help = "Event id from the events listing"
        )]
        event: Option<u32>,
        #[arg(
            long,
            conflicts_with = "event",
            required_unless_present = "event",
            help = "Resource id from the resources listing"
        )]
        resource: Option<u32>,
        #[arg(
            long,
            value_name = "DIR",
            help = "Directory or file containing module PDB, ELF, Mach-O or DWARF symbols; may be repeated"
        )]
        symbols: Vec<PathBuf>,
        #[arg(long, help = "Emit machine readable json")]
        json: bool,
    },
    #[command(about = "List captured resources")]
    Resources {
        #[command(flatten)]
        frame: FrameArg,
        capture: PathBuf,
        #[arg(long, help = "Filter by resource kind")]
        kind: Option<String>,
        #[arg(long, help = "Only list resources read or written by this event")]
        event: Option<u32>,
        #[arg(long, help = "Emit machine readable json")]
        json: bool,
    },
    #[command(about = "Summarize captured resource memory footprints, heaps and aliasing")]
    Memory {
        #[command(flatten)]
        frame: FrameArg,
        capture: PathBuf,
        #[arg(
            long,
            help = "Keep only the largest N resources and allocations; totals still cover the whole capture"
        )]
        limit: Option<usize>,
        #[arg(long, help = "Emit machine readable json")]
        json: bool,
    },
    #[command(about = "Show which events read or write a resource")]
    Usage {
        #[command(flatten)]
        frame: FrameArg,
        capture: PathBuf,
        #[arg(help = "Resource id from the resources listing")]
        resource: u32,
        #[arg(
            long,
            help = "Trace actual shader binding array elements and device address ranges by replaying with instrumented shaders"
        )]
        dynamic: bool,
        #[arg(long, help = "Emit machine readable json")]
        json: bool,
        #[command(flatten)]
        target: ReplayTargetArgs,
    },
    #[command(about = "Trace resource dependencies into and out of one event")]
    Flow {
        #[command(flatten)]
        frame: FrameArg,
        capture: PathBuf,
        #[arg(
            help = "Event id from the events listing",
            required_unless_present = "resource",
            conflicts_with = "resource"
        )]
        event: Option<u32>,
        #[arg(
            long,
            help = "Resource id to trace from its last writer",
            required_unless_present = "event",
            conflicts_with = "event"
        )]
        resource: Option<u32>,
        #[arg(
            long,
            default_value_t = 8,
            help = "Maximum dependency hops to follow in each direction"
        )]
        depth: u32,
        #[arg(
            long,
            help = "Trace actual shader binding array elements and device address ranges by replaying with instrumented shaders"
        )]
        dynamic: bool,
        #[arg(long, help = "Emit machine readable json")]
        json: bool,
        #[command(flatten)]
        target: ReplayTargetArgs,
    },
    #[command(about = "List resource barriers, layout transitions and ownership transfers")]
    Sync {
        #[command(flatten)]
        frame: FrameArg,
        capture: PathBuf,
        #[command(flatten)]
        filter: SyncFilterArgs,
        #[arg(long, help = "Emit machine readable json")]
        json: bool,
    },
    #[command(about = "Export captured buffer or image content")]
    Content {
        #[command(flatten)]
        frame: FrameArg,
        capture: PathBuf,
        #[arg(long, help = "Resource id to export; defaults to the presented image")]
        resource: Option<u32>,
        #[arg(
            long,
            value_enum,
            default_value = "end",
            help = "Capture stage to export; ignored when --event is given"
        )]
        stage: ContentStageArg,
        #[arg(
            long,
            help = "Export the resource content right after this event executes by replaying the frame"
        )]
        event: Option<u32>,
        #[arg(long, help = "Enable the validation layer during event replay")]
        validate: bool,
        #[arg(
            long,
            default_value_t = 0,
            help = "Mip level to export",
            conflicts_with = "dir"
        )]
        mip: u32,
        #[arg(
            long,
            default_value_t = 0,
            help = "Array layer to export",
            conflicts_with = "dir"
        )]
        layer: u32,
        #[arg(
            long,
            default_value_t = 0,
            help = "Sample index of a multisampled image to export",
            conflicts_with = "dir"
        )]
        sample: u32,
        #[arg(
            long,
            value_enum,
            help = "Image aspect to export; defaults to the first captured aspect"
        )]
        aspect: Option<AspectArg>,
        #[arg(
            long,
            help = "Export every subresource into this directory instead of one file",
            conflicts_with = "out"
        )]
        dir: Option<PathBuf>,
        #[arg(
            long,
            help = "Zero based depth slice of a 3D image to export instead of the whole volume"
        )]
        slice: Option<u32>,
        #[arg(
            long,
            help = "Destination file; .raw, .png, .exr and .dds are supported"
        )]
        out: Option<PathBuf>,
        #[arg(long, help = "Overwrite destination files that already exist")]
        force: bool,
        #[command(flatten)]
        target: ReplayTargetArgs,
    },
    #[command(about = "Decode buffer content as structured rows")]
    Buffer(Box<BufferArgs>),
    #[command(about = "Summarize captured buffer or image content values")]
    Stats {
        #[command(flatten)]
        frame: FrameArg,
        capture: PathBuf,
        #[arg(long, help = "Resource id to inspect; defaults to the presented image")]
        resource: Option<u32>,
        #[arg(
            long,
            value_enum,
            default_value = "end",
            help = "Capture stage to inspect; ignored when --event is given"
        )]
        stage: ContentStageArg,
        #[arg(
            long,
            help = "Summarize the resource content right after this event executes by replaying the frame"
        )]
        event: Option<u32>,
        #[arg(long, help = "Enable the validation layer during event replay")]
        validate: bool,
        #[arg(long, default_value_t = 0, help = "Mip level to inspect")]
        mip: u32,
        #[arg(long, default_value_t = 0, help = "Array layer to inspect")]
        layer: u32,
        #[arg(
            long,
            default_value_t = 0,
            help = "Sample index of a multisampled image to inspect"
        )]
        sample: u32,
        #[arg(
            long,
            value_enum,
            help = "Image aspect to inspect; defaults to the first captured aspect"
        )]
        aspect: Option<ImageAspectArg>,
        #[arg(
            long,
            help = "Zero based depth slice of a 3D image to inspect instead of the whole volume"
        )]
        slice: Option<u32>,
        #[arg(long, help = "Emit machine readable json")]
        json: bool,
        #[command(flatten)]
        target: ReplayTargetArgs,
    },
    #[command(about = "Decode image texel values at one coordinate or inside a pixel region")]
    Texel {
        #[command(flatten)]
        frame: FrameArg,
        capture: PathBuf,
        #[arg(
            long,
            help = "Image resource id to read; defaults to the presented image"
        )]
        resource: Option<u32>,
        #[arg(
            long,
            value_enum,
            default_value = "end",
            help = "Capture stage to read; with --event, start reads before the event and end reads after it"
        )]
        stage: ContentStageArg,
        #[arg(
            long,
            help = "Read resource content relative to this event by replaying the frame"
        )]
        event: Option<u32>,
        #[arg(long, default_value_t = 0, help = "Mip level to read")]
        mip: u32,
        #[arg(long, default_value_t = 0, help = "Array layer to read")]
        layer: u32,
        #[arg(
            long,
            default_value_t = 0,
            help = "Sample index of a multisampled image to read"
        )]
        sample: u32,
        #[arg(
            long,
            value_enum,
            help = "Image aspect to read; defaults to the first captured aspect"
        )]
        aspect: Option<ImageAspectArg>,
        #[arg(long, help = "Zero based depth slice of a 3D image to read")]
        slice: Option<u32>,
        #[arg(
            long,
            value_name = "X",
            requires = "y",
            help = "Pixel x coordinate to read"
        )]
        x: Option<u32>,
        #[arg(
            long,
            value_name = "Y",
            requires = "x",
            help = "Pixel y coordinate to read"
        )]
        y: Option<u32>,
        #[arg(
            long,
            num_args = 4,
            value_names = ["X", "Y", "W", "H"],
            conflicts_with_all = ["x", "y"],
            help = "Rectangular pixel region to read; at most 4096 texels"
        )]
        region: Option<Vec<u32>>,
        #[arg(long, help = "Enable the validation layer during event replay")]
        validate: bool,
        #[arg(long, help = "Emit machine readable json")]
        json: bool,
        #[command(flatten)]
        target: ReplayTargetArgs,
    },
    #[command(about = "Replay the captured frame and optionally export or override it")]
    Replay {
        #[command(flatten)]
        frame: FrameArg,
        capture: PathBuf,
        #[arg(
            long,
            help = "Write the replayed presented image to .png, .exr or .raw"
        )]
        out: Option<PathBuf>,
        #[arg(long, help = "Overwrite destination files that already exist")]
        force: bool,
        #[arg(long, help = "Do not compare the replayed image with the capture")]
        no_compare: bool,
        #[arg(long, help = "Enable the validation layer during replay")]
        validate: bool,
        #[arg(
            long,
            help = "Replay only up to this event and read back the image it targets"
        )]
        event: Option<u32>,
        #[arg(
            long,
            help = "Image to read back; defaults to the presented image, or the event target"
        )]
        image: Option<u32>,
        #[arg(
            long,
            value_name = "ID=FILE",
            help = "Replace a captured shader: Vulkan ID=SPIR-V, Direct3D 11 shader ID=FILE, Metal library ID=FILE, Direct3D 12 pipeline:ID:STAGE=FILE or state:ID:library:INDEX=FILE; may be repeated"
        )]
        shader: Vec<String>,
        #[arg(
            long,
            value_name = "TARGET[@ENTRY]=FILE",
            help = "Compile a replacement shader from source during replay: Vulkan ID=GLSL/HLSL, Direct3D 11 ID=HLSL, Direct3D 12 pipeline:ID:STAGE or state:ID:library:INDEX=HLSL, Metal library ID=MSL; @ENTRY names the entry point otherwise taken from the capture; validates stage, entry point and reflection contract; may be repeated"
        )]
        shader_source: Vec<String>,
        #[arg(
            long,
            value_name = "ID=FILE",
            help = "Replace a captured buffer or image start content with a raw file of the same size; may be repeated"
        )]
        content: Vec<String>,
        #[arg(
            long,
            value_name = "EVENT:ID=FILE",
            help = "Inject raw buffer or image content before a captured event executes; may be repeated"
        )]
        edit: Vec<String>,
        #[arg(
            long,
            value_name = "STATE=VALUE",
            help = "Override graphics pipeline state during replay: cull=none|front|back, front-face=cw|ccw, fill-mode=solid|wireframe, depth-test=on|off, depth-write=on|off, depth-compare=never|less|equal|less-equal|greater|not-equal|greater-equal|always, depth-bias=constant,slope,clamp, viewport=x,y,width,height[,min-depth,max-depth], scissor=left,top,right,bottom, stencil-test=on|off, stencil-reference=N, stencil-read-mask=M, stencil-write-mask=M, stencil-front=fail,pass,zfail,compare, stencil-back=fail,pass,zfail,compare, blend=on|off or blend[SLOT]=on|off, blend-constants=r,g,b,a, blend-src-color=FACTOR, blend-dst-color=FACTOR, blend-color-op=add|subtract|reverse-subtract|min|max (same for blend-src-alpha, blend-dst-alpha, blend-alpha-op, each accepting [SLOT]), alpha-to-coverage=on|off, sample-mask=M, write-mask=none|rgba|0..15 or write-mask[SLOT]=...; may be repeated"
        )]
        state: Vec<String>,
        #[command(flatten)]
        image_compare: ImageCompareArgs,
        #[arg(long, help = "Emit machine readable json")]
        json: bool,
        #[command(flatten)]
        target: ReplayTargetArgs,
    },
    #[command(about = "Measure per-event GPU time by replaying the frame")]
    Profile {
        #[command(flatten)]
        frame: FrameArg,
        capture: PathBuf,
        #[arg(long, help = "Enable the validation layer during replay")]
        validate: bool,
        #[arg(long, help = "Measure pipeline statistics counters alongside GPU time")]
        counters: bool,
        #[arg(long, help = "Emit machine readable json")]
        json: bool,
        #[command(flatten)]
        target: ReplayTargetArgs,
    },
    #[command(about = "Decode the indices and vertices one draw consumed")]
    Geometry {
        #[command(flatten)]
        frame: FrameArg,
        capture: PathBuf,
        #[arg(help = "Event id of the draw from the events listing")]
        event: u32,
        #[arg(long, help = "Enable the validation layer during replay")]
        validate: bool,
        #[arg(long, default_value_t = 0, help = "Instance of the draw to decode")]
        instance: u32,
        #[arg(
            long,
            help = "Sub-draw of an indirect call to decode; defaults to listing every draw of the call"
        )]
        sub: Option<u32>,
        #[arg(long, default_value_t = 0, help = "First vertex or index to print")]
        first: u32,
        #[arg(
            long,
            help = "How many vertices or indices to print; defaults to every consumed one"
        )]
        count: Option<u32>,
        #[arg(
            long,
            help = "Export the post-transform mesh of the draw as a Wavefront OBJ file"
        )]
        out: Option<PathBuf>,
        #[arg(
            long,
            help = "Export the tessellation control output cage instead of the final vertex stage"
        )]
        cage: bool,
        #[arg(
            long,
            value_enum,
            conflicts_with = "cage",
            requires = "out",
            help = "Shader stage output to inspect or export: vertex, tessellation-control, tessellation-evaluation, geometry, mesh or pre-rasterization"
        )]
        stage: Option<GeometryStageArg>,
        #[arg(long, help = "Overwrite an existing export file instead of failing")]
        force: bool,
        #[arg(long, help = "Emit machine readable json")]
        json: bool,
        #[command(flatten)]
        target: ReplayTargetArgs,
    },
    #[command(about = "Inspect and export ray tracing acceleration structures")]
    Acceleration {
        #[command(flatten)]
        frame: FrameArg,
        capture: PathBuf,
        #[arg(long, help = "Only show structures built by this event")]
        event: Option<u32>,
        #[arg(long, help = "Only show the acceleration structure with this id")]
        resource: Option<u32>,
        #[arg(long, help = "Write selected triangles as a Wavefront OBJ file")]
        out: Option<PathBuf>,
        #[arg(long, help = "Overwrite the destination file if it already exists")]
        force: bool,
        #[arg(long, help = "Emit machine readable json")]
        json: bool,
        #[command(flatten)]
        target: ReplayTargetArgs,
    },
    #[command(about = "Trace every event that wrote one pixel")]
    History {
        #[command(flatten)]
        frame: FrameArg,
        capture: PathBuf,
        #[arg(help = "Pixel x coordinate")]
        x: u32,
        #[arg(help = "Pixel y coordinate")]
        y: u32,
        #[arg(long, help = "Image to trace; defaults to the presented image")]
        resource: Option<u32>,
        #[arg(
            long,
            value_enum,
            default_value = "color",
            help = "Image aspect to trace"
        )]
        aspect: ImageAspectArg,
        #[arg(long, default_value_t = 0, help = "Mip level of the pixel")]
        mip: u32,
        #[arg(long, default_value_t = 0, help = "Array layer of the pixel")]
        layer: u32,
        #[arg(
            long,
            default_value_t = 64,
            help = "Stop after this many candidate writers"
        )]
        events: usize,
        #[arg(
            long,
            help = "Drop candidate shader writers whose instrumented execution does not access this image"
        )]
        dynamic: bool,
        #[arg(long, help = "Enable the validation layer during replay")]
        validate: bool,
        #[arg(long, help = "Emit machine readable json")]
        json: bool,
        #[command(flatten)]
        target: ReplayTargetArgs,
    },
    #[command(about = "Trace the scalar values a shader invocation computes")]
    Trace {
        #[command(flatten)]
        frame: FrameArg,
        capture: PathBuf,
        #[arg(help = "Event id of the draw or dispatch from the events listing")]
        event: u32,
        #[arg(long, value_enum, help = "Shader stage to trace")]
        stage: ShaderTraceArg,
        #[arg(
            long,
            help = "Ray tracing shader group or hit group index to target; defaults to the only matching group"
        )]
        group: Option<u32>,
        #[arg(
            long,
            num_args = 2,
            value_names = ["X", "Y"],
            help = "Fragment invocation pixel coordinates"
        )]
        pixel: Option<Vec<u32>>,
        #[arg(long, help = "Vertex invocation vertex index")]
        vertex: Option<u32>,
        #[arg(long, default_value_t = 0, help = "Vertex invocation instance index")]
        instance: u32,
        #[arg(
            long,
            num_args = 3,
            value_names = ["X", "Y", "Z"],
            help = "Compute, mesh, task, object, tile or ray tracing invocation global id or launch id"
        )]
        invocation: Option<Vec<u32>>,
        #[arg(
            long,
            num_args = 3,
            value_names = ["X", "Y", "Z"],
            conflicts_with_all = ["pixel", "vertex", "invocation", "primitive", "invocation_index", "tess_coord"],
            help = "Trace every invocation of this compute workgroup"
        )]
        workgroup: Option<Vec<u32>>,
        #[arg(
            long,
            value_name = "FILE",
            help = "Write the trace as JSON into this file"
        )]
        out: Option<PathBuf>,
        #[arg(long, help = "Overwrite an existing export file instead of failing")]
        force: bool,
        #[arg(long, help = "Geometry primitive or tessellation patch index to trace")]
        primitive: Option<u32>,
        #[arg(
            long,
            help = "Geometry or tessellation control invocation index to trace; defaults to 0"
        )]
        invocation_index: Option<u32>,
        #[arg(
            long,
            num_args = 3,
            value_names = ["U", "V", "W"],
            help = "Tessellation evaluation vertex coordinates to trace"
        )]
        tess_coord: Option<Vec<f32>>,
        #[arg(
            long,
            help = "Shader export name to trace within a Direct3D 12 state object or work graph"
        )]
        export: Option<String>,
        #[arg(
            long,
            default_value_t = 4096,
            help = "Maximum number of trace records to keep"
        )]
        records: u32,
        #[arg(
            long,
            value_name = "FILE:LINE",
            help = "Only keep trace records at this source location (FILE:LINE or LINE); may be repeated"
        )]
        source: Vec<String>,
        #[arg(long, help = "Enable the validation layer during tracing")]
        validate: bool,
        #[arg(long, help = "Emit machine readable json")]
        json: bool,
        #[command(flatten)]
        target: ReplayTargetArgs,
    },
    #[command(about = "Show shader debug printf messages for one event")]
    Messages {
        #[command(flatten)]
        frame: FrameArg,
        capture: PathBuf,
        #[arg(help = "Event id of the draw or dispatch from the events listing")]
        event: u32,
        #[arg(long, value_enum, help = "Only show messages from this shader stage")]
        stage: Option<ShaderTraceArg>,
        #[arg(
            long,
            help = "Only show messages from this ray tracing shader group or hit group index"
        )]
        group: Option<u32>,
        #[arg(
            long,
            help = "Shader export or hit group to select within a Direct3D 12 state object or work graph"
        )]
        export: Option<String>,
        #[arg(
            long,
            default_value_t = 1024,
            help = "Maximum number of messages to capture"
        )]
        limit: u32,
        #[arg(long, help = "Enable the validation layer during replay")]
        validate: bool,
        #[arg(long, help = "Emit machine readable json")]
        json: bool,
        #[command(flatten)]
        target: ReplayTargetArgs,
    },
    #[command(about = "List shader modules")]
    Shaders {
        capture: PathBuf,
        #[arg(
            long,
            help = "Write captured shader modules into this directory (SPIR-V, DXBC/DXIL or Metal library)"
        )]
        dump: Option<PathBuf>,
        #[arg(long, help = "Write shader disassembly into this directory")]
        disassemble: Option<PathBuf>,
        #[arg(long, help = "Overwrite destination files that already exist")]
        force: bool,
        #[arg(
            long,
            value_name = "TEXT",
            conflicts_with_all = ["dump", "disassemble"],
            help = "Search shader disassembly for a case-insensitive substring"
        )]
        find: Option<String>,
        #[arg(
            long,
            value_enum,
            requires = "find",
            help = "Only search shaders of this stage"
        )]
        stage: Option<ShaderTraceArg>,
        #[arg(
            long,
            default_value_t = 100,
            requires = "find",
            help = "Keep at most this many matching lines"
        )]
        limit: usize,
        #[arg(long, help = "Emit machine readable json")]
        json: bool,
    },
    #[command(about = "Show shader reflection layouts and resource bindings")]
    Reflection {
        capture: PathBuf,
        #[arg(long, help = "Only show the shader with this id or label")]
        shader: Option<String>,
        #[arg(long, help = "Emit machine readable json")]
        json: bool,
        #[command(flatten)]
        debug: ShaderDebugArgs,
    },
    #[command(about = "Show constant buffer and push constant variable values at one event")]
    Constants {
        #[command(flatten)]
        frame: FrameArg,
        capture: PathBuf,
        #[arg(help = "Event id of the draw or dispatch from the events listing")]
        event: u32,
        #[arg(long, value_enum, help = "Only show constants for this shader stage")]
        stage: Option<ShaderTraceArg>,
        #[arg(
            long,
            help = "Trace actual shader binding array elements by replaying with instrumented shaders"
        )]
        dynamic: bool,
        #[arg(long, help = "Emit machine readable json")]
        json: bool,
        #[command(flatten)]
        target: ReplayTargetArgs,
        #[command(flatten)]
        debug: ShaderDebugArgs,
    },
    #[command(about = "List pipelines")]
    Pipelines {
        capture: PathBuf,
        #[arg(long, help = "Emit machine readable json")]
        json: bool,
    },
    #[command(about = "Show Direct3D 12 state object database capture state and operations")]
    Databases {
        capture: PathBuf,
        #[arg(long, help = "Emit machine readable json")]
        json: bool,
    },
    #[command(about = "Report shader instrumentation metrics and captured values")]
    Instrumentation {
        #[command(flatten)]
        frame: FrameArg,
        capture: PathBuf,
        #[arg(
            long,
            help = "Event id of the draw or dispatch to instrument with shader bytecode counters"
        )]
        event: Option<u32>,
        #[arg(
            long,
            value_enum,
            requires = "event",
            help = "Shader stage to instrument for --event"
        )]
        stage: Option<ShaderTraceArg>,
        #[arg(
            long,
            help = "Ray tracing shader group or hit group index to instrument; defaults to the only matching group"
        )]
        group: Option<u32>,
        #[arg(
            long,
            num_args = 2,
            value_names = ["X", "Y"],
            help = "Fragment invocation pixel coordinates to capture values for"
        )]
        pixel: Option<Vec<u32>>,
        #[arg(long, help = "Vertex invocation vertex index to capture values for")]
        vertex: Option<u32>,
        #[arg(long, default_value_t = 0, help = "Vertex invocation instance index")]
        instance: u32,
        #[arg(
            long,
            num_args = 3,
            value_names = ["X", "Y", "Z"],
            help = "Compute, mesh or task invocation global id to capture values for"
        )]
        invocation: Option<Vec<u32>>,
        #[arg(
            long,
            help = "Geometry primitive or tessellation patch index to capture values for"
        )]
        primitive: Option<u32>,
        #[arg(
            long,
            help = "Geometry or tessellation control invocation index to capture values for"
        )]
        invocation_index: Option<u32>,
        #[arg(
            long,
            num_args = 3,
            value_names = ["U", "V", "W"],
            help = "Tessellation evaluation vertex coordinates to capture values for"
        )]
        tess_coord: Option<Vec<f32>>,
        #[arg(
            long,
            num_args = 3,
            value_names = ["X", "Y", "Z"],
            conflicts_with_all = ["pixel", "vertex", "invocation"],
            help = "Trace every invocation of this compute workgroup"
        )]
        workgroup: Option<Vec<u32>>,
        #[arg(long, help = "Shader export name to instrument within a state object")]
        export: Option<String>,
        #[arg(
            long,
            default_value_t = 4096,
            help = "Maximum number of shader value trace records to keep"
        )]
        records: u32,
        #[arg(long, help = "Enable the validation layer during instrumentation")]
        validate: bool,
        #[arg(long, help = "Emit machine readable json")]
        json: bool,
        #[command(flatten)]
        target: ReplayTargetArgs,
    },
    #[command(about = "List queue submissions and presents")]
    Submissions {
        #[command(flatten)]
        frame: FrameArg,
        capture: PathBuf,
        #[arg(long, help = "Emit machine readable json")]
        json: bool,
    },
    #[command(about = "Verify a capture file")]
    Validate {
        capture: PathBuf,
        #[arg(long, help = "Emit machine readable json")]
        json: bool,
    },
    #[command(about = "Decode GPU queries captured in the frame")]
    Timing {
        #[command(flatten)]
        frame: FrameArg,
        capture: PathBuf,
        #[arg(long, help = "Emit machine readable json")]
        json: bool,
    },
    #[command(about = "Shrink a capture to the smallest frame that still satisfies an oracle")]
    Minimize {
        #[command(flatten)]
        frame: FrameArg,
        capture: PathBuf,
        #[arg(long, help = "Destination of the minimized capture")]
        out: PathBuf,
        #[arg(
            long,
            help = "Fail the minimized capture if its output would exceed this many bytes"
        )]
        max_bytes: Option<u64>,
        #[arg(
            long,
            value_enum,
            default_value_t = PropertyArg::Fails,
            help = "Property the minimized capture must preserve"
        )]
        property: PropertyArg,
        #[arg(
            long,
            num_args = 1..,
            allow_hyphen_values = true,
            help = "Run a custom oracle instead, as the last arguments; {capture} expands to the candidate path, exit code 0 means the property holds"
        )]
        oracle: Vec<String>,
        #[arg(long, help = "Disable the validation layer in the replay oracle")]
        no_validate: bool,
        #[command(flatten)]
        target: ReplayTargetArgs,
    },
    #[command(about = "Persist bookmarks, notes and object renames in a capture")]
    Annotate {
        capture: PathBuf,
        #[arg(
            long,
            help = "Frame for a frame or event annotation; defaults to the last captured frame for events"
        )]
        frame: Option<u32>,
        #[arg(long, conflicts_with = "resource", help = "Event id to annotate")]
        event: Option<u32>,
        #[arg(
            long,
            conflicts_with = "event",
            help = "Resource id to annotate or rename"
        )]
        resource: Option<u32>,
        #[arg(
            long,
            conflicts_with = "unbookmark",
            help = "Mark the target as a bookmark"
        )]
        bookmark: bool,
        #[arg(
            long,
            conflicts_with = "bookmark",
            help = "Remove the bookmark from the target"
        )]
        unbookmark: bool,
        #[arg(
            long,
            value_name = "TEXT",
            help = "Set a note on the target; an empty string clears it"
        )]
        note: Option<String>,
        #[arg(
            long,
            value_name = "NAME",
            requires = "resource",
            help = "Rename the target resource"
        )]
        rename: Option<String>,
        #[arg(
            long,
            conflicts_with_all = ["bookmark", "unbookmark", "note", "rename"],
            help = "Clear bookmarks and notes on the target"
        )]
        clear: bool,
    },
    #[command(about = "List persisted capture annotations, bookmarks, notes and renames")]
    Annotations {
        capture: PathBuf,
        #[arg(long, help = "Emit machine readable json")]
        json: bool,
    },
    #[command(about = "Compare two captures")]
    Diff {
        #[command(flatten)]
        frame: FrameArg,
        left: PathBuf,
        right: PathBuf,
        #[arg(long, help = "Compare captured resource content byte by byte as well")]
        content: bool,
        #[arg(
            long,
            default_value_t = 16,
            help = "Keep at most this many divergences per report category"
        )]
        limit: usize,
        #[command(flatten)]
        image_compare: ImageCompareArgs,
        #[arg(long, requires = "diff_out", help = "Overwrite existing heatmap files")]
        force: bool,
        #[arg(long, help = "Exit with code 3 when the captures differ")]
        fail_on_difference: bool,
        #[arg(
            long,
            conflicts_with = "frame",
            help = "Frame to compare from the left capture; defaults to --frame"
        )]
        left_frame: Option<u32>,
        #[arg(
            long,
            conflicts_with = "frame",
            help = "Frame to compare from the right capture; defaults to --frame"
        )]
        right_frame: Option<u32>,
        #[arg(long, help = "Emit machine readable json")]
        json: bool,
    },
    #[command(about = "Inspect or install the capture layer")]
    Layer {
        #[arg(long, help = "Write a Vulkan layer manifest into this directory")]
        manifest: Option<PathBuf>,
    },
    #[command(
        about = "Run commands in a persistent cache daemon",
        long_about = "Manage cross-process persistent cache sessions. Use `lampas session` subcommands to start, list, run commands in and stop sessions; there is no interactive mode."
    )]
    Session {
        #[command(subcommand)]
        command: SessionCommand,
    },
    #[command(about = "Download and configure external environments Lampas depends on")]
    Init {
        #[arg(
            long,
            value_enum,
            value_delimiter = ',',
            help = "Environment to initialize; may be repeated or comma separated; defaults to every environment for this host"
        )]
        component: Option<Vec<InitComponent>>,
    },
    #[command(about = "Update lampas to the latest release")]
    Update,
}

impl Arguments {
    #[cfg(test)]
    pub(crate) fn into_command(self) -> Command {
        self.command
    }
}

impl Command {
    fn frame(&self) -> Option<u32> {
        match self {
            Self::Summary { frame, .. }
            | Self::Events { frame, .. }
            | Self::Passes { frame, .. }
            | Self::Unused { frame, .. }
            | Self::Draw { frame, .. }
            | Self::StateDiff { frame, .. }
            | Self::Audit { frame, .. }
            | Self::Stack { frame, .. }
            | Self::Resources { frame, .. }
            | Self::Memory { frame, .. }
            | Self::Usage { frame, .. }
            | Self::Flow { frame, .. }
            | Self::Sync { frame, .. }
            | Self::Content { frame, .. }
            | Self::Stats { frame, .. }
            | Self::Texel { frame, .. }
            | Self::Replay { frame, .. }
            | Self::Profile { frame, .. }
            | Self::Geometry { frame, .. }
            | Self::Acceleration { frame, .. }
            | Self::History { frame, .. }
            | Self::Trace { frame, .. }
            | Self::Messages { frame, .. }
            | Self::Constants { frame, .. }
            | Self::Instrumentation { frame, .. }
            | Self::Submissions { frame, .. }
            | Self::Timing { frame, .. }
            | Self::Minimize { frame, .. }
            | Self::Diff { frame, .. }
            | Self::Diagnostics { frame, .. } => frame.frame,
            Self::Buffer(arguments) => arguments.frame.frame,
            _ => None,
        }
    }
}

#[derive(Subcommand)]
pub enum SessionCommand {
    #[command(about = "Start a persistent background session")]
    Start {
        #[arg(long, help = "Session name; generated when omitted")]
        name: Option<String>,
    },
    #[command(about = "List running sessions")]
    List,
    #[command(about = "Run one lampas command in a session and exit with its status")]
    Run {
        name: String,
        #[arg(
            required = true,
            num_args = 1..,
            trailing_var_arg = true,
            allow_hyphen_values = true,
            help = "Lampas arguments to run in the session"
        )]
        command: Vec<String>,
    },
    #[command(about = "Stop a persistent session")]
    Stop { name: String },
    #[command(hide = true)]
    Serve {
        #[arg(long)]
        name: String,
    },
}

pub(crate) fn select_frame(
    data: &Capture,
    path: &std::path::Path,
    frame: Option<u32>,
) -> Result<u32, Error> {
    data.selected_frame(frame).ok_or_else(|| match frame {
        Some(frame) => Error::MissingFrame {
            path: path.to_path_buf(),
            frame,
        },
        None => Error::NoFrames {
            path: path.to_path_buf(),
        },
    })
}

pub fn run() -> Result<(), Error> {
    let arguments = match Arguments::try_parse() {
        Ok(arguments) => arguments,
        Err(error) => {
            let code = error.exit_code();
            let _ = error.print();
            if matches!(
                error.kind(),
                clap::error::ErrorKind::DisplayHelp
                    | clap::error::ErrorKind::DisplayVersion
                    | clap::error::ErrorKind::DisplayHelpOnMissingArgumentOrSubcommand
            ) {
                print_update_notification();
            }
            std::process::exit(code);
        }
    };
    if let Command::Session { command } = arguments.command {
        let output = session::dispatch(command)?;
        print!("{output}");
        return Ok(());
    }
    let notify = !matches!(&arguments.command, Command::Update);
    let mut session = session::Session::default();
    let (result, notes) = capture_notes(|| execute(arguments.command, &mut session));
    if !notes.is_empty() {
        eprint!("{notes}");
    }
    let output = match result {
        Ok(output) => output,
        Err(error) => {
            let (error, output) = error.split_output();
            if !output.is_empty() {
                print!("{output}");
            }
            return Err(error);
        }
    };
    print!("{output}");
    if notify {
        print_update_notification();
    }
    Ok(())
}

fn print_update_notification() {
    if let Some(notice) = lampas_update::notification() {
        eprintln!("w {notice}");
    }
}

fn replay_minimize_oracle(
    property: lampas_minimize::Property,
    validate: bool,
    frame: Option<u32>,
) -> Result<lampas_minimize::OracleKind, Error> {
    #[cfg(target_os = "android")]
    {
        Ok(lampas_minimize::OracleKind::InProcess {
            property,
            validate,
            frame,
            runner: Box::new(move |candidate, validate, frame| {
                let mut argv = vec!["lampas".to_owned(), "replay".to_owned()];
                if validate {
                    argv.push("--validate".to_owned());
                }
                if let Some(frame) = frame {
                    argv.push("--frame".to_owned());
                    argv.push(frame.to_string());
                }
                argv.push(candidate.display().to_string());
                let outcome = crate::embed::run_embedded(&argv);
                (!outcome.crashed).then(|| lampas_minimize::ReplayRun {
                    code: Some(outcome.code),
                    stdout: outcome.stdout,
                    stderr: outcome.stderr,
                })
            }),
        })
    }
    #[cfg(not(target_os = "android"))]
    {
        Ok(lampas_minimize::OracleKind::Replay {
            property,
            lampas: lampas_minimize::lampas_executable().map_err(Error::Minimize)?,
            validate,
            frame,
        })
    }
}

pub(crate) fn finish_probe(
    mut text: String,
    validation: Option<&lampas_replay::ValidationReport>,
) -> Result<String, Error> {
    let errors = report::validation(&mut text, validation);
    if errors > 0 {
        return Err(Error::ReplayValidation { count: errors }.with_output(text));
    }
    Ok(text)
}

pub(crate) fn finish_probe_json(
    text: String,
    validation: Option<&lampas_replay::ValidationReport>,
) -> Result<String, Error> {
    let errors = validation.map_or(0, lampas_replay::ValidationReport::errors);
    if errors > 0 {
        return Err(Error::ReplayValidation { count: errors }.with_output(text));
    }
    Ok(text)
}

pub(crate) fn build_diagnostic_filter(
    severities: &[String],
    categories: &[String],
    event: Option<u32>,
) -> Result<lampas_query::DiagnosticFilter, Error> {
    let mut parsed_severities = Vec::with_capacity(severities.len());
    for name in severities {
        let parsed = lampas_model::DiagnosticSeverity::parse(name).ok_or_else(|| {
            Error::DiagnosticFilter(format!(
                "unknown severity {name:?}; expected verbose, info, warning, error or corruption"
            ))
        })?;
        if !parsed_severities.contains(&parsed) {
            parsed_severities.push(parsed);
        }
    }
    let mut parsed_categories = Vec::with_capacity(categories.len());
    for name in categories {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return Err(Error::DiagnosticFilter(
                "category filter must not be empty".to_owned(),
            ));
        }
        if !parsed_categories
            .iter()
            .any(|existing: &String| existing.eq_ignore_ascii_case(trimmed))
        {
            parsed_categories.push(trimmed.to_owned());
        }
    }
    Ok(lampas_query::DiagnosticFilter {
        severities: parsed_severities,
        categories: parsed_categories,
        event,
    })
}

pub(crate) fn build_event_filter(
    kinds: &[String],
    find: Option<&str>,
    resources: &[u32],
    pipelines: &[u32],
    access: Option<EventAccessArg>,
    from: Option<u32>,
    to: Option<u32>,
) -> Result<lampas_query::EventFilter, Error> {
    let mut parsed_kinds = Vec::with_capacity(kinds.len());
    for name in kinds {
        let parsed = lampas_query::EventKindFilter::parse(name).ok_or_else(|| {
            Error::EventFilter(format!(
                "unknown event kind {name:?}; expected an exact event kind name or one of draw, dispatch, copy, resolve, clear, barrier, pass, marker, present, query, execute, build, state, discard, action, other"
            ))
        })?;
        if !parsed_kinds.contains(&parsed) {
            parsed_kinds.push(parsed);
        }
    }
    if let Some(from) = from
        && let Some(to) = to
        && from > to
    {
        return Err(Error::EventFilter(format!(
            "event range start {from} is after end {to}"
        )));
    }
    let find = match find {
        Some("") => {
            return Err(Error::EventFilter(
                "label search text must not be empty".to_owned(),
            ));
        }
        other => other.map(str::to_owned),
    };
    Ok(lampas_query::EventFilter {
        kinds: parsed_kinds,
        find,
        resources: resources.to_vec(),
        pipelines: pipelines.to_vec(),
        access: access.map(Into::into),
        from,
        to,
    })
}

pub(crate) fn execute(command: Command, session: &mut session::Session) -> Result<String, Error> {
    if let Some(output) = annotations::dispatch(&command, session)? {
        return Ok(output);
    }
    let frame = command.frame();
    if let Some(output) = replay_target::dispatch(&command, frame)? {
        return Ok(output);
    }
    if let Some(output) = views::dispatch(&command, frame, session)? {
        return Ok(output);
    }
    if let Some(output) = texel::dispatch(&command, frame, session)? {
        return Ok(output);
    }
    if let Some(output) = buffer::dispatch(&command, frame, session)? {
        return Ok(output);
    }
    if let Some(output) = direct3d::dispatch(&command, frame, session)? {
        return Ok(output);
    }
    if let Some(output) = direct3d11::dispatch(&command, frame, session)? {
        return Ok(output);
    }
    if let Some(output) = metal::dispatch(&command, frame, session)? {
        return Ok(output);
    }
    if let Some(output) = vulkan::dispatch(&command, frame, session)? {
        return Ok(output);
    }
    let output = match command {
        Command::Launch {
            name,
            apis,
            log,
            validate,
            program,
        } => target::launch(target::LaunchArgs {
            name,
            apis: apis
                .map(|apis| {
                    apis.into_iter()
                        .map(|api| match api {
                            CaptureApi::Vulkan => target::Api::Vulkan,
                            CaptureApi::Direct3d => target::Api::Direct3d,
                            CaptureApi::Metal => target::Api::Metal,
                        })
                        .collect()
                })
                .unwrap_or_else(|| {
                    vec![
                        target::Api::Vulkan,
                        target::Api::Direct3d,
                        target::Api::Metal,
                    ]
                }),
            log,
            program,
            validation: validate,
        })?,
        Command::Capture {
            target,
            out,
            skip,
            frames,
            timeout,
            max_bytes,
            debug,
        } => target::capture(target::CaptureArgs {
            target,
            out,
            skip,
            frames,
            timeout,
            max_bytes,
            pdb_dir: debug.pdb_dir,
        })?,
        Command::Targets => target::targets()?,
        Command::Stop { target, timeout } => target::stop(target::StopArgs { target, timeout })?,
        Command::Android {
            options,
            device,
            package,
            process,
            activity,
            layer,
            adb,
        } => {
            let outcome = android::run(android::AndroidCaptureArgs {
                device,
                package,
                process,
                activity,
                out: options.out,
                frames: options.frames,
                timeout: options.timeout,
                exit_after_capture: options.exit,
                max_output_bytes: options.max_bytes,
                layer,
                adb,
                validate: options.validate,
            })?;
            format!("capture {}\n", outcome.path.display())
        }
        Command::Summary { capture, .. } => {
            let entry = session.load(&capture)?;
            let index = select_frame(&entry.borrow(), &capture, frame)?;
            let frame = session.frame(&capture, index)?;
            let data = entry.borrow();
            report::issues(&frame);
            format!(
                "{}{}",
                report::summary(&data, &capture, &frame),
                lampas_query::adapter::vulkan::memory_report(&data, index)
                    .totals
                    .summary_line()
            )
        }
        Command::Events {
            capture,
            draws,
            calls,
            filter,
            limit,
            ..
        } => {
            let entry = session.load(&capture)?;
            let index = select_frame(&entry.borrow(), &capture, frame)?;
            if calls {
                let data = entry.borrow();
                crate::calls::text(&data, index)?
            } else {
                let filter = filter.build()?;
                let frame = session.frame(&capture, index)?;
                let data = entry.borrow();
                report::issues(&frame);
                report::events(&data, &frame, &filter, draws, limit)
            }
        }
        Command::Resources {
            capture,
            kind,
            event,
            ..
        } => {
            let entry = session.load(&capture)?;
            let index = select_frame(&entry.borrow(), &capture, frame)?;
            let filter = match event {
                Some(event) => {
                    let frame = session.frame(&capture, index)?;
                    report::issues(&frame);
                    let entry = frame
                        .events
                        .iter()
                        .find(|candidate| candidate.id.raw() == event)
                        .ok_or(Error::MissingEvent {
                            path: capture.clone(),
                            event,
                        })?;
                    Some(
                        entry
                            .edges
                            .iter()
                            .map(|edge| edge.resource)
                            .chain(entry.syncs.iter().map(|point| point.resource))
                            .collect::<BTreeSet<_>>(),
                    )
                }
                None => None,
            };
            let data = entry.borrow();
            report::resources(&data, index, kind.as_deref(), filter.as_ref())
        }
        Command::Content {
            capture,
            resource,
            stage,
            mip,
            layer,
            sample,
            aspect,
            dir,
            slice,
            out,
            force,
            ..
        } => {
            let entry = session.load(&capture)?;
            let index = select_frame(&entry.borrow(), &capture, frame)?;
            let mut data = entry.borrow_mut();
            let target = content::target(&data, &capture, index, resource)?;
            data.attach_content(&capture, |frame, candidate, _stage| {
                frame == index && candidate == target
            })?;
            if let Some(directory) = dir {
                let exported = content::export_all(
                    &data,
                    &capture,
                    index,
                    Some(target.raw()),
                    stage.into(),
                    aspect.map(Into::into),
                    slice,
                    &directory,
                    force,
                )?;
                format!(
                    "wrote {} files={} size={}\n",
                    directory.display(),
                    exported.files.len(),
                    format::bytes(exported.bytes)
                )
            } else {
                let out = out.ok_or(Error::MissingDestination)?;
                let exported = content::export(
                    &data,
                    &capture,
                    index,
                    Some(target.raw()),
                    stage.into(),
                    content::Selection {
                        mip_level: mip,
                        array_layer: layer,
                        sample,
                        aspect: aspect.map(Into::into),
                        depth_slice: slice,
                    },
                    &out,
                    force,
                )?;
                format!(
                    "wrote {} {} {}\n",
                    out.display(),
                    format::bytes(exported.bytes),
                    exported.format
                )
            }
        }
        Command::Stats {
            capture,
            resource,
            stage,
            mip,
            layer,
            sample,
            aspect,
            slice,
            json,
            ..
        } => {
            let entry = session.load(&capture)?;
            let index = select_frame(&entry.borrow(), &capture, frame)?;
            let mut data = entry.borrow_mut();
            let target = content::target(&data, &capture, index, resource)?;
            data.attach_content(&capture, |frame_id, candidate, _stage| {
                frame_id == index && candidate == target
            })?;
            let statistics = content::statistics(
                &data,
                index,
                target,
                stage.into(),
                content::Selection {
                    mip_level: mip,
                    array_layer: layer,
                    sample,
                    aspect: aspect.map(|value| {
                        content::AspectChoice::Aspect(lampas_image::ImageAspect::from(value))
                    }),
                    depth_slice: slice,
                },
            )?;
            if json {
                crate::views::json(&lampas_query::statistics::StatisticsView::new(
                    index,
                    &statistics,
                ))?
            } else {
                lampas_query::adapter::query_report::statistics_text(&statistics)
            }
        }
        Command::Replay {
            capture,
            out,
            force,
            no_compare,
            validate,
            event,
            image,
            shader,
            shader_source,
            content,
            edit,
            state,
            image_compare,
            json: emit_json,
            ..
        } => {
            let image_compare_options = image_compare.resolved()?;
            let mut overrides = parse_overrides(&shader, &content, &edit)?;
            let state_override = parse_state_overrides(&state)
                .map_err(|message| Error::Replay(lampas_replay::Error::InvalidOverride(message)))?;
            let entry = session.load(&capture)?;
            let index = select_frame(&entry.borrow(), &capture, frame)?;
            let frame = session.frame(&capture, index)?;
            let mut data = entry.borrow_mut();
            shader_source::apply_vulkan_overrides(&data, &shader_source, &mut overrides)?;
            let boundary = match event {
                Some(event) => {
                    let entry = frame
                        .events
                        .iter()
                        .find(|candidate| candidate.id.raw() == event)
                        .ok_or(Error::MissingEvent {
                            path: capture.clone(),
                            event,
                        })?;
                    let resource = image
                        .map(lampas_core::ObjectId::from_raw)
                        .or_else(|| entry.targets.first().copied().or(entry.depth_target))
                        .filter(|id| !id.is_none());
                    Some(lampas_replay::Boundary {
                        event,
                        depth: entry.depth,
                        resource,
                        probe: None,
                    })
                }
                None => None,
            };
            let readback = match image
                .map(lampas_core::ObjectId::from_raw)
                .or_else(|| boundary.and_then(|boundary| boundary.resource))
                .or_else(|| data.presented_image(index))
            {
                Some(target) => target,
                None => match event {
                    Some(event) => return Err(Error::MissingEventTarget { event }),
                    None => return Err(Error::NoPresentedImage(capture.clone())),
                },
            };
            let plans: Vec<lampas_replay::DevicePlan> = (0..data.devices.len())
                .map(|device_index| lampas_replay::DevicePlan::of(&data, device_index))
                .collect::<Result<_, _>>()?;
            let options = lampas_replay::Options {
                compare: !no_compare,
                validate,
                profile: false,
                profile_counters: false,
                boundary,
                target: Some(readback),
                frame: Some(index),
                variant: None,
                overrides,
                state: state_override,
                image_compare: image_compare_options,
            };
            let federation =
                std::thread::scope(|scope| -> Result<lampas_replay::Federation, Error> {
                    let plans_ref = &plans;
                    let federation_thread = scope.spawn(|| {
                        lampas_replay::Federation::create_planned(
                            plans_ref,
                            validate,
                            Default::default(),
                        )
                    });
                    let attach_result = data.attach_content(&capture, |frame, id, stage| {
                        frame == index
                            && match stage {
                                ContentStage::Start => true,
                                ContentStage::End => !no_compare || id == readback,
                            }
                    });
                    let federation_result = federation_thread
                        .join()
                        .expect("lampas federation creation thread must not panic");
                    attach_result?;
                    Ok(federation_result?)
                })?;
            let report = lampas_replay::replay_with_federation(&data, &options, federation)?;
            if let Some(directory) = image_compare.diff_out.as_deref() {
                let images = report
                    .comparison
                    .as_ref()
                    .map_or(&[][..], |comparison| comparison.images.as_slice());
                let written = replay_image::export_heatmaps(directory, images, force)?;
                note(format!("heatmaps {} files={written}", directory.display()));
            }
            if let Some(path) = out.as_ref() {
                content::write_image(
                    report.width,
                    report.height,
                    1,
                    report.format,
                    report.aspect,
                    &report.pixels,
                    path,
                    force,
                )?;
            }
            let text = if emit_json {
                let state = if report.boundary.is_some() {
                    lampas_query::view::ReplayCompareState::NotApplicable
                } else if let Some(comparison) = &report.comparison {
                    replay_compare::state(
                        false,
                        false,
                        comparison.unresolved_differing(),
                        comparison.proven,
                        comparison.identical,
                    )
                } else if no_compare || !report.overrides.is_empty() {
                    lampas_query::view::ReplayCompareState::Skipped
                } else {
                    lampas_query::view::ReplayCompareState::Unavailable
                };
                let compare = match &report.comparison {
                    Some(comparison) => {
                        let view = lampas_query::view::ReplayCompareView::new(
                            state,
                            comparison.compared_resources,
                            comparison.total_bytes,
                        )
                        .with_differing(
                            comparison.differing_bytes,
                            comparison
                                .differences
                                .iter()
                                .map(|difference| lampas_query::view::ReplayDifferenceView {
                                    resource: difference.resource.raw(),
                                    differing: difference.differing,
                                    compared: difference.compared,
                                    max_difference: difference.max_difference,
                                    first_difference: difference.first_difference,
                                })
                                .collect(),
                        )
                        .with_tolerated(comparison.tolerated_bytes)
                        .with_images(crate::replay_image::views(&comparison.images))
                        .with_coverage(
                            lampas_query::view::ReplayCoverageView {
                                uncovered_resources: comparison.uncovered_resources,
                                uncovered_bytes: comparison.uncovered_bytes,
                                uncaptured_resources: comparison.uncaptured_resources,
                                uncaptured_bytes: comparison.uncaptured_bytes,
                                end_only_resources: comparison.end_only_resources,
                                end_only_bytes: comparison.end_only_bytes,
                                unreadable_bytes: comparison.unreadable_bytes,
                                unverified_bytes: comparison.unverified_bytes,
                                unproven_bytes: comparison.unproven_bytes,
                                discarded_bytes: comparison.discarded_bytes,
                                relocated_bytes: comparison.relocated_bytes,
                                nondeterministic_bytes: comparison.nondeterministic_bytes,
                                unordered_bytes: comparison.unordered_bytes,
                            },
                        );
                        match comparison.first_difference {
                            Some((resource, offset)) => view.with_first_difference(Some(
                                lampas_query::view::ReplayFirstDifferenceView {
                                    resource: resource.raw(),
                                    offset,
                                },
                            )),
                            None => view,
                        }
                    }
                    None => lampas_query::view::ReplayCompareView::new(state, 0, 0),
                };
                let queries = lampas_query::view::ReplayQueryView {
                    verified: report.queries.verified,
                    mismatched: report.queries.mismatched,
                    unavailable: report.queries.unavailable,
                    superseded: report.queries.superseded,
                    not_reproducible: report.queries.not_reproducible,
                    skipped_commands: report.queries.skipped_commands,
                };
                let view = lampas_query::view::ReplayView::new(
                    capture.display().to_string(),
                    data.api.name(),
                    index,
                    compare,
                )
                .with_boundary(report.boundary)
                .with_image(Some(lampas_query::view::ReplayImageView {
                    resource: report.image.raw(),
                    width: report.width,
                    height: report.height,
                    format: report.format.name().to_owned(),
                    aspect: report.aspect.name().to_owned(),
                }))
                .with_queries((!queries.is_empty()).then_some(queries))
                .with_validation(report.validation.as_ref().map(|validation| {
                    lampas_query::view::ValidationView {
                        errors: validation.errors(),
                        messages: validation.messages.clone(),
                    }
                }))
                .with_warnings(report.warnings.clone())
                .with_capabilities(
                    report
                        .capabilities
                        .iter()
                        .map(lampas_query::view::ReplayCapabilityView::from)
                        .collect(),
                )
                .with_overrides(report.overrides.clone())
                .with_output(out.as_ref().map(|path| path.display().to_string()));
                crate::views::json(&view)?
            } else {
                report::replay(&report, &data, out.as_deref())
            };
            if let Some(validation) = &report.validation {
                let count = validation
                    .messages
                    .iter()
                    .filter(|message| message.starts_with("error"))
                    .count();
                if count > 0 {
                    return Err(Error::ReplayValidation { count }.with_output(text));
                }
            }
            if let Some(comparison) = &report.comparison
                && !comparison.equivalent()
            {
                if comparison.unresolved_differing() > 0 {
                    return Err(Error::ReplayMismatch {
                        differing: comparison.unresolved_differing(),
                        total: comparison.total_bytes,
                    }
                    .with_output(text));
                }
                if comparison.unreadable_bytes > 0 {
                    return Err(Error::ReplayUnreadable {
                        bytes: comparison.unreadable_bytes,
                    }
                    .with_output(text));
                }
                if !comparison.unordered.is_empty() {
                    return Err(Error::ReplayUnproven {
                        spans: comparison.unordered.len(),
                        resources: comparison
                            .unordered
                            .iter()
                            .map(|span| span.resource)
                            .collect::<BTreeSet<_>>()
                            .len(),
                    }
                    .with_output(text));
                }
                if comparison.uncovered_resources > 0 {
                    return Err(Error::ReplayUncovered {
                        resources: comparison.uncovered_resources,
                        bytes: comparison.uncovered_bytes,
                    }
                    .with_output(text));
                }
                if comparison.uncaptured_resources > 0 {
                    return Err(Error::ReplayUncaptured {
                        resources: comparison.uncaptured_resources,
                    }
                    .with_output(text));
                }
                if comparison.total_bytes == 0 {
                    return Err(Error::ReplayNoBytes.with_output(text));
                }
                return Err(Error::ReplayUnverified {
                    bytes: comparison
                        .unverified_bytes
                        .saturating_add(comparison.unproven_bytes),
                }
                .with_output(text));
            }
            if report.queries.mismatched > 0 {
                return Err(Error::QueryMismatch {
                    count: report.queries.mismatched,
                }
                .with_output(text));
            }
            text
        }
        Command::Profile {
            capture,
            validate,
            counters,
            json,
            ..
        } => {
            let entry = session.load(&capture)?;
            let index = select_frame(&entry.borrow(), &capture, frame)?;
            let mut data = entry.borrow_mut();
            data.attach_content(&capture, |frame, _, stage| {
                frame == index && stage == ContentStage::Start
            })?;
            let (profile, validation) = lampas_replay::profile_frame(
                &data,
                &lampas_replay::Options {
                    compare: false,
                    validate,
                    profile: true,
                    profile_counters: counters,
                    boundary: None,
                    target: None,
                    frame: Some(index),
                    variant: None,
                    overrides: Default::default(),
                    state: Default::default(),
                    image_compare: None,
                },
            )?;
            if json {
                let view = lampas_query::view::ProfileView::gpu_only(index, &profile)
                    .with_validation(validation.as_ref().map(lampas_query::view::validation_view));
                let text = crate::views::json(&view)?;
                return crate::finish_probe_json(text, validation.as_ref());
            }
            let mut out = report::profile(&profile);
            let errors = report::validation(&mut out, validation.as_ref());
            if errors > 0 {
                return Err(Error::ReplayValidation { count: errors }.with_output(out));
            }
            out
        }
        Command::Draw { .. }
        | Command::StateDiff { .. }
        | Command::Buffer(_)
        | Command::Usage { .. }
        | Command::Flow { .. }
        | Command::Sync { .. }
        | Command::Fault { .. }
        | Command::Diagnostics { .. }
        | Command::Audit { .. }
        | Command::Texel { .. }
        | Command::Stack { .. }
        | Command::Messages { .. }
        | Command::Geometry { .. }
        | Command::Acceleration { .. }
        | Command::History { .. }
        | Command::Pipelines { .. }
        | Command::Instrumentation { .. }
        | Command::Constants { .. }
        | Command::Submissions { .. }
        | Command::Timing { .. }
        | Command::Frames { .. }
        | Command::Passes { .. }
        | Command::Unused { .. } => {
            unreachable!("query commands dispatch through their API adapter")
        }
        Command::Trace {
            capture,
            event,
            stage,
            group,
            pixel,
            vertex,
            instance,
            invocation,
            workgroup,
            primitive,
            invocation_index,
            tess_coord,
            export,
            records,
            source,
            validate,
            json,
            out,
            force,
            ..
        } => {
            if export.is_some() {
                return Err(Error::ShaderTraceSelection(
                    "--export is only supported for Direct3D 12 ray tracing and state object shader traces",
                ));
            }
            let filters = parse_source_filters(&source)?;
            let scope = trace_scope(
                stage,
                workgroup.as_deref(),
                pixel.as_deref(),
                vertex,
                instance,
                invocation.as_deref(),
                primitive,
                invocation_index,
                tess_coord.as_deref(),
            )?;
            if records == 0 || records > lampas_shader::trace::MAX_CAPACITY {
                return Err(Error::ShaderTraceRecords {
                    max: lampas_shader::trace::MAX_CAPACITY,
                });
            }
            let entry = session.load(&capture)?;
            let index = select_frame(&entry.borrow(), &capture, frame)?;
            let mut data = entry.borrow_mut();
            data.attach_content(&capture, |frame_id, _, _| frame_id == index)?;
            let trace =
                lampas_replay::trace::trace(&data, index, event, scope, group, validate, records)?;
            let view =
                lampas_query::view::ShaderTraceView::new(&trace.value, trace.validation.as_ref())
                    .with_source_filter(&filters);
            if let Some(out) = out {
                let text = crate::views::json(&view)?;
                crate::content::write_file(&out, text.as_bytes(), force)?;
                if json {
                    return crate::finish_probe_json(text, trace.validation.as_ref());
                }
                return crate::finish_probe(
                    format!(
                        "wrote {} records={} bytes={}\n",
                        out.display(),
                        trace.value.records.len(),
                        text.len()
                    ),
                    trace.validation.as_ref(),
                );
            }
            if json {
                let text = crate::views::json(&view)?;
                return crate::finish_probe_json(text, trace.validation.as_ref());
            }
            crate::finish_probe(
                report::shader_trace_filtered(&trace.value, &filters),
                trace.validation.as_ref(),
            )?
        }
        Command::Shaders {
            capture,
            dump,
            disassemble,
            force,
            find,
            stage,
            limit,
            json,
        } => {
            let entry = session.load(&capture)?;
            let data = entry.borrow();
            if let Some(pattern) = find {
                let shaders = report::vulkan_shader_disassembly(&data)?;
                if json {
                    search::json(&pattern, limit, stage.map(search::trace_stage), &shaders)?
                } else {
                    search::text(&pattern, limit, stage.map(search::trace_stage), &shaders)
                }
            } else {
                let view = report::shaders_view(&data);
                let text = if json {
                    crate::views::json(&view)?
                } else {
                    report::shaders(&data)
                };
                if let Some(directory) = dump {
                    let written = report::dump_shaders(&data, &directory, force)?;
                    note(format!("spirv {} files={written}", directory.display()));
                }
                if let Some(directory) = disassemble {
                    let written = shader::disassemble_all(&data, &directory, force)?;
                    note(format!("spvasm {} files={written}", directory.display()));
                }
                text
            }
        }
        Command::Reflection {
            capture,
            shader,
            json,
            debug: _,
        } => {
            let entry = session.load(&capture)?;
            let data = entry.borrow();
            if json {
                let shaders = lampas_query::reflection::filtered(
                    lampas_query::adapter::vulkan::reflection::reflection(&data),
                    shader.as_deref(),
                );
                crate::views::json(&lampas_query::view::ReflectionView::new(&shaders))?
            } else {
                lampas_query::adapter::vulkan::vulkan_reflection_text(&data, shader.as_deref())
            }
        }
        Command::Validate { capture, .. } => {
            let data = Capture::load_verified(&capture)?;
            let index = data.frame_index().ok_or_else(|| Error::NoFrames {
                path: capture.clone(),
            })?;
            let frame = Frame::build(&data, index)?;
            report::issues(&frame);
            let validation = report::Validation::of(&data, &frame);
            format!(
                "{}{}",
                report::validate(&validation, &capture),
                lampas_query::adapter::vulkan::memory_report(&data, index)
                    .totals
                    .summary_line()
            )
        }
        Command::Minimize {
            capture,
            out,
            max_bytes,
            property,
            oracle,
            no_validate,
            ..
        } => {
            let plan = lampas_minimize::load_plan(&capture, frame).map_err(Error::Minimize)?;
            let kind = if oracle.is_empty() {
                replay_minimize_oracle(property.into(), !no_validate, frame)?
            } else {
                let mut arguments = oracle;
                let program = arguments.remove(0);
                lampas_minimize::OracleKind::Shell { program, arguments }
            };
            let mut tester = lampas_minimize::ProcessOracle::new(kind);
            let outcome = lampas_minimize::minimize_limited(
                plan.as_ref(),
                &capture,
                &out,
                &mut tester,
                max_bytes,
            )
            .map_err(Error::Minimize)?;
            report::minimize(&outcome, tester.notes())
        }
        Command::Diff {
            left,
            right,
            content,
            limit,
            image_compare,
            force,
            fail_on_difference,
            left_frame,
            right_frame,
            json,
            ..
        } => {
            if !content && image_compare.requested() {
                return Err(Error::ImageOptionsNeedContent);
            }
            let image_options = image_compare.options();
            image_compare.resolved()?;
            diff::run(
                &left,
                &right,
                left_frame.or(frame),
                right_frame.or(frame),
                content,
                limit,
                fail_on_difference,
                image_options,
                image_compare.diff_out.as_deref(),
                force,
                json,
            )?
        }
        Command::Annotations { .. } | Command::Annotate { .. } => {
            unreachable!("annotations dispatch before backend adapters")
        }
        Command::Memory { .. } => {
            unreachable!("memory dispatch before backend adapters")
        }
        Command::Databases { capture, .. } => {
            let api = lampas_format::RawFile::open(&capture)?.api;
            return Err(Error::UnsupportedCommand {
                command: "databases",
                api: api.name(),
            });
        }
        Command::Layer { manifest } => {
            let executable = std::env::current_exe()?;
            let directory = executable
                .parent()
                .ok_or(Error::MissingExecutableDirectory)?;
            let library = lampas_capture::resolve_library(directory)?;
            match manifest {
                None => format!("{}\n", library.display()),
                Some(output) => {
                    let path = lampas_capture::write_manifest(&output, &library)?;
                    format!("{}\n", path.display())
                }
            }
        }
        Command::Session { .. } => unreachable!("lampas session dispatches before execute"),
        Command::Init { component } => init::run(component.as_deref())?,
        Command::Update => lampas_update::run()?,
    };
    Ok(output)
}

fn parse_override_spec(
    option: &'static str,
    spec: &str,
) -> Result<(lampas_core::ObjectId, std::path::PathBuf), Error> {
    parse_id_file(option, spec)
        .map_err(|message| Error::Replay(lampas_replay::Error::InvalidOverride(message)))
}

pub(crate) fn parse_id_file(
    option: &str,
    spec: &str,
) -> Result<(lampas_core::ObjectId, std::path::PathBuf), String> {
    let (id, path) = spec
        .split_once('=')
        .ok_or_else(|| format!("{option} expects ID=FILE, got {spec:?}"))?;
    let id = id
        .parse::<u32>()
        .map_err(|_| format!("{option} object id {id:?} is not a number"))?;
    if path.is_empty() {
        return Err(format!(
            "{option} override for object {id} has no file path"
        ));
    }
    Ok((
        lampas_core::ObjectId::from_raw(id),
        std::path::PathBuf::from(path),
    ))
}

pub(crate) fn parse_target_file(
    option: &str,
    spec: &str,
) -> Result<(String, std::path::PathBuf), String> {
    let (target, path) = spec
        .split_once('=')
        .ok_or_else(|| format!("{option} expects TARGET=FILE, got {spec:?}"))?;
    if target.is_empty() {
        return Err(format!("{option} override has no target before '='"));
    }
    if path.is_empty() {
        return Err(format!("{option} override for {target} has no file path"));
    }
    Ok((target.to_owned(), std::path::PathBuf::from(path)))
}

fn parse_edit_spec(spec: &str) -> Result<(u32, lampas_core::ObjectId, std::path::PathBuf), Error> {
    parse_edit_file(spec)
        .map_err(|message| Error::Replay(lampas_replay::Error::InvalidOverride(message)))
}

pub(crate) fn parse_edit_file(
    spec: &str,
) -> Result<(u32, lampas_core::ObjectId, std::path::PathBuf), String> {
    let (prefix, path) = spec
        .split_once('=')
        .ok_or_else(|| format!("--edit expects EVENT:ID=FILE, got {spec:?}"))?;
    let (event, id) = prefix
        .split_once(':')
        .ok_or_else(|| format!("--edit expects EVENT:ID=FILE, got {spec:?}"))?;
    let event = event
        .parse::<u32>()
        .map_err(|_| format!("--edit event {event:?} is not a number"))?;
    let id = id
        .parse::<u32>()
        .map_err(|_| format!("--edit object id {id:?} is not a number"))?;
    if path.is_empty() {
        return Err(format!(
            "--edit override for event {event} resource {id} has no file path"
        ));
    }
    Ok((
        event,
        lampas_core::ObjectId::from_raw(id),
        std::path::PathBuf::from(path),
    ))
}

pub(crate) fn parse_content_files(
    contents: &[String],
) -> Result<Vec<(lampas_core::ObjectId, Vec<u8>)>, Error> {
    let mut parsed = std::collections::BTreeMap::new();
    for spec in contents {
        let (id, path) = parse_override_spec("--content", spec)?;
        let bytes = std::fs::read(&path)?;
        if parsed.insert(id, bytes).is_some() {
            return Err(Error::Replay(lampas_replay::Error::InvalidOverride(
                format!("resource {} content is replaced more than once", id.raw()),
            )));
        }
    }
    Ok(parsed.into_iter().collect())
}

pub(crate) fn parse_state_overrides(
    specs: &[String],
) -> Result<lampas_model::StateOverride, String> {
    let mut state = lampas_model::StateOverride::default();
    for spec in specs {
        state.insert_spec(spec)?;
    }
    Ok(state)
}

fn parse_overrides(
    shaders: &[String],
    contents: &[String],
    edits: &[String],
) -> Result<lampas_replay::Overrides, Error> {
    let mut overrides = lampas_replay::Overrides::default();
    for spec in shaders {
        let (id, path) = parse_override_spec("--shader", spec)?;
        let bytes = std::fs::read(&path)?;
        let length = u32::try_from(bytes.len()).map_err(|_| {
            Error::Replay(lampas_replay::Error::InvalidOverride(format!(
                "--shader {} file {} is too large",
                id.raw(),
                path.display()
            )))
        })?;
        if bytes.len() % 4 != 0 {
            return Err(Error::Replay(lampas_replay::Error::InvalidOverride(
                format!(
                    "--shader {} file {} carries {length} bytes, which is not a multiple of 4",
                    id.raw(),
                    path.display()
                ),
            )));
        }
        let words = bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|chunk| u32::from_le_bytes(*chunk))
            .collect();
        overrides.insert_shader(id, words)?;
    }
    for (id, bytes) in parse_content_files(contents)? {
        overrides.insert_content(id, bytes)?;
    }
    for spec in edits {
        let (event, id, path) = parse_edit_spec(spec)?;
        let bytes = std::fs::read(&path)?;
        overrides.insert_edit(event, id, bytes)?;
    }
    Ok(overrides)
}

pub(crate) fn parse_source_filters(
    specs: &[String],
) -> Result<Vec<lampas_shader::debug::SourceFilter>, Error> {
    specs
        .iter()
        .map(|spec| {
            lampas_shader::debug::SourceFilter::parse(spec)
                .map_err(|message| Error::SourceFilter(format!("{spec}: {message}")))
        })
        .collect()
}

fn trace_scope(
    stage: ShaderTraceArg,
    workgroup: Option<&[u32]>,
    pixel: Option<&[u32]>,
    vertex: Option<u32>,
    instance: u32,
    invocation: Option<&[u32]>,
    primitive: Option<u32>,
    invocation_index: Option<u32>,
    tess_coord: Option<&[f32]>,
) -> Result<lampas_shader::trace::TraceScope, Error> {
    use lampas_shader::trace::TraceScope;
    if let Some(workgroup) = workgroup {
        if !matches!(stage, ShaderTraceArg::Compute) {
            return Err(Error::ShaderTraceSelection(
                "workgroup tracing requires --stage compute",
            ));
        }
        if pixel.is_some()
            || vertex.is_some()
            || invocation.is_some()
            || primitive.is_some()
            || invocation_index.is_some()
            || tess_coord.is_some()
        {
            return Err(Error::ShaderTraceSelection(
                "workgroup tracing cannot be combined with an invocation selection",
            ));
        }
        let [x, y, z] = workgroup else {
            return Err(Error::ShaderTraceSelection(
                "workgroup tracing requires three workgroup coordinates",
            ));
        };
        return Ok(TraceScope::Workgroup {
            workgroup: [*x, *y, *z],
        });
    }
    Ok(TraceScope::Invocation(trace_invocation(
        stage,
        pixel,
        vertex,
        instance,
        invocation,
        primitive,
        invocation_index,
        tess_coord,
    )?))
}

pub(crate) fn trace_export(
    out: &std::path::Path,
    view: &lampas_query::view::ShaderTraceView,
    force: bool,
) -> Result<String, Error> {
    let text = crate::views::json(view)?;
    crate::content::write_file(out, text.as_bytes(), force)?;
    Ok(format!("wrote {} bytes={}\n", out.display(), text.len()))
}

fn trace_invocation(
    stage: ShaderTraceArg,
    pixel: Option<&[u32]>,
    vertex: Option<u32>,
    instance: u32,
    invocation: Option<&[u32]>,
    primitive: Option<u32>,
    invocation_index: Option<u32>,
    tess_coord: Option<&[f32]>,
) -> Result<lampas_shader::trace::Invocation, Error> {
    use lampas_shader::trace::Invocation;
    let reject = |unexpected: bool, message: &'static str| -> Result<(), Error> {
        if unexpected {
            Err(Error::ShaderTraceSelection(message))
        } else {
            Ok(())
        }
    };
    let point = |invocation: Option<&[u32]>| -> Result<[u32; 3], Error> {
        let invocation = invocation.ok_or(Error::ShaderTraceSelection(
            "this stage requires --invocation X Y Z",
        ))?;
        let [x, y, z] = invocation else {
            return Err(Error::ShaderTraceSelection(
                "this stage requires three invocation coordinates",
            ));
        };
        Ok([*x, *y, *z])
    };
    match stage {
        ShaderTraceArg::Vertex => {
            reject(
                pixel.is_some()
                    || invocation.is_some()
                    || primitive.is_some()
                    || invocation_index.is_some()
                    || tess_coord.is_some(),
                "vertex tracing selects its invocation with --vertex and --instance",
            )?;
            let vertex = vertex.ok_or(Error::ShaderTraceSelection(
                "vertex tracing requires --vertex",
            ))?;
            Ok(Invocation::Vertex { vertex, instance })
        }
        ShaderTraceArg::Fragment => {
            reject(
                vertex.is_some()
                    || invocation.is_some()
                    || primitive.is_some()
                    || invocation_index.is_some()
                    || tess_coord.is_some(),
                "fragment tracing selects its invocation with --pixel",
            )?;
            let pixel = pixel.ok_or(Error::ShaderTraceSelection(
                "fragment tracing requires --pixel X Y",
            ))?;
            let [x, y] = pixel else {
                return Err(Error::ShaderTraceSelection(
                    "fragment tracing requires two pixel coordinates",
                ));
            };
            Ok(Invocation::Fragment { x: *x, y: *y })
        }
        ShaderTraceArg::Compute => {
            reject(
                pixel.is_some()
                    || vertex.is_some()
                    || primitive.is_some()
                    || invocation_index.is_some()
                    || tess_coord.is_some(),
                "compute tracing selects its invocation with --invocation X Y Z",
            )?;
            let [x, y, z] = point(invocation)?;
            Ok(Invocation::Compute { x, y, z })
        }
        ShaderTraceArg::Task => {
            reject(
                pixel.is_some()
                    || vertex.is_some()
                    || primitive.is_some()
                    || invocation_index.is_some()
                    || tess_coord.is_some(),
                "task tracing selects its invocation with --invocation X Y Z",
            )?;
            let [x, y, z] = point(invocation)?;
            Ok(Invocation::Task { x, y, z })
        }
        ShaderTraceArg::Mesh => {
            reject(
                pixel.is_some()
                    || vertex.is_some()
                    || primitive.is_some()
                    || invocation_index.is_some()
                    || tess_coord.is_some(),
                "mesh tracing selects its invocation with --invocation X Y Z",
            )?;
            let [x, y, z] = point(invocation)?;
            Ok(Invocation::Mesh { x, y, z })
        }
        ShaderTraceArg::Object => {
            reject(
                pixel.is_some()
                    || vertex.is_some()
                    || primitive.is_some()
                    || invocation_index.is_some()
                    || tess_coord.is_some(),
                "object tracing selects its invocation with --invocation X Y Z",
            )?;
            let [x, y, z] = point(invocation)?;
            Ok(Invocation::Object { x, y, z })
        }
        ShaderTraceArg::Tile => {
            reject(
                pixel.is_some()
                    || vertex.is_some()
                    || primitive.is_some()
                    || invocation_index.is_some()
                    || tess_coord.is_some(),
                "tile tracing selects its invocation with --invocation X Y Z",
            )?;
            let [x, y, z] = point(invocation)?;
            Ok(Invocation::Tile { x, y, z })
        }
        ShaderTraceArg::Geometry => {
            reject(
                pixel.is_some() || vertex.is_some() || invocation.is_some() || tess_coord.is_some(),
                "geometry tracing selects its invocation with --primitive and --invocation-index",
            )?;
            let primitive = primitive.ok_or(Error::ShaderTraceSelection(
                "geometry tracing requires --primitive",
            ))?;
            Ok(Invocation::Geometry {
                primitive,
                invocation: invocation_index.unwrap_or(0),
            })
        }
        ShaderTraceArg::TessellationControl => {
            reject(
                pixel.is_some() || vertex.is_some() || invocation.is_some() || tess_coord.is_some(),
                "tessellation control tracing selects its invocation with --primitive and --invocation-index",
            )?;
            let patch = primitive.ok_or(Error::ShaderTraceSelection(
                "tessellation control tracing requires --primitive",
            ))?;
            Ok(Invocation::TessellationControl {
                patch,
                vertex: invocation_index.unwrap_or(0),
            })
        }
        ShaderTraceArg::TessellationEvaluation => {
            reject(
                pixel.is_some()
                    || vertex.is_some()
                    || invocation.is_some()
                    || invocation_index.is_some(),
                "tessellation evaluation tracing selects its invocation with --primitive and --tess-coord U V W",
            )?;
            let patch = primitive.ok_or(Error::ShaderTraceSelection(
                "tessellation evaluation tracing requires --primitive",
            ))?;
            let coord = tess_coord.ok_or(Error::ShaderTraceSelection(
                "tessellation evaluation tracing requires --tess-coord U V W",
            ))?;
            let [u, v, w] = coord else {
                return Err(Error::ShaderTraceSelection(
                    "tessellation evaluation tracing requires three tessellation coordinates",
                ));
            };
            Ok(Invocation::TessellationEvaluation {
                patch,
                coord: [*u, *v, *w],
            })
        }
        ShaderTraceArg::RayGeneration
        | ShaderTraceArg::Intersection
        | ShaderTraceArg::AnyHit
        | ShaderTraceArg::ClosestHit
        | ShaderTraceArg::Miss
        | ShaderTraceArg::Callable => {
            use lampas_shader::trace::TraceStage;
            let stage = match stage {
                ShaderTraceArg::RayGeneration => TraceStage::RayGeneration,
                ShaderTraceArg::Intersection => TraceStage::Intersection,
                ShaderTraceArg::AnyHit => TraceStage::AnyHit,
                ShaderTraceArg::ClosestHit => TraceStage::ClosestHit,
                ShaderTraceArg::Miss => TraceStage::Miss,
                ShaderTraceArg::Callable => TraceStage::Callable,
                _ => unreachable!("ray tracing stage arm"),
            };
            reject(
                pixel.is_some()
                    || vertex.is_some()
                    || primitive.is_some()
                    || invocation_index.is_some()
                    || tess_coord.is_some(),
                "ray tracing stages select their invocation with --invocation X Y Z",
            )?;
            let [x, y, z] = point(invocation)?;
            Ok(Invocation::Ray { stage, x, y, z })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> std::path::PathBuf {
        let path = std::env::temp_dir().join(format!(
            "lampas-cli-override-{name}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&path).unwrap();
        path
    }

    #[test]
    fn parse_overrides_reads_shader_words_and_content_bytes() {
        let directory = temp_dir("ok");
        let shader = directory.join("shader.spv");
        let content = directory.join("content.raw");
        let header: Vec<u32> = vec![0x0723_0203, 0x0001_0000, 0, 4, 0];
        let mut shader_bytes = Vec::new();
        for word in &header {
            shader_bytes.extend_from_slice(&word.to_le_bytes());
        }
        std::fs::write(&shader, &shader_bytes).unwrap();
        std::fs::write(&content, [1u8, 2, 3, 4]).unwrap();
        let overrides = parse_overrides(
            &[format!("15={}", shader.display())],
            &[format!("7={}", content.display())],
            &[],
        )
        .unwrap();
        assert_eq!(
            overrides.summary(),
            vec!["shader 15 words=5", "content 7 bytes=4"]
        );
        assert_eq!(overrides.shaders().next().unwrap().0.raw(), 15);
        assert_eq!(overrides.contents().next().unwrap().1, &[1, 2, 3, 4]);

        std::fs::write(&shader, [0u8; 5]).unwrap();
        let error = parse_overrides(&[format!("15={}", shader.display())], &[], &[]).unwrap_err();
        assert!(error.to_string().contains("not a multiple of 4"));
        let _ = std::fs::remove_dir_all(&directory);
    }

    #[test]
    fn parse_overrides_rejects_malformed_and_duplicate_specifications() {
        let directory = temp_dir("bad");
        let content = directory.join("content.raw");
        std::fs::write(&content, [9u8; 2]).unwrap();
        let error = parse_overrides(&["15".to_owned()], &[], &[]).unwrap_err();
        assert!(error.to_string().contains("expects ID=FILE"));
        let error = parse_overrides(&["x=file".to_owned()], &[], &[]).unwrap_err();
        assert!(error.to_string().contains("is not a number"));
        let error = parse_overrides(&[], &["7=".to_owned()], &[]).unwrap_err();
        assert!(error.to_string().contains("has no file path"));
        let spec = format!("7={}", content.display());
        let error = parse_overrides(&[], &[spec.clone(), spec], &[]).unwrap_err();
        assert!(error.to_string().contains("more than once"));
        let error = parse_overrides(&[], &[], &["12:7".to_owned()]).unwrap_err();
        assert!(error.to_string().contains("expects EVENT:ID=FILE"));
        let error = parse_overrides(&[], &[], &["x:7=file".to_owned()]).unwrap_err();
        assert!(error.to_string().contains("not a number"));
        let error = parse_overrides(&[], &[], &["12:x=file".to_owned()]).unwrap_err();
        assert!(error.to_string().contains("not a number"));
        let error = parse_overrides(&[], &[], &["12:7=".to_owned()]).unwrap_err();
        assert!(error.to_string().contains("has no file path"));
        let edit = format!("12:7={}", content.display());
        let overrides = parse_overrides(&[], &[], std::slice::from_ref(&edit)).unwrap();
        assert_eq!(
            overrides.summary(),
            vec!["edit event 12 resource 7 bytes=2"]
        );
        let overrides = parse_overrides(&[], &[], &[edit.clone(), edit]).unwrap_err();
        assert!(overrides.to_string().contains("more than once"));
        let _ = std::fs::remove_dir_all(&directory);
    }

    #[test]
    fn parse_state_overrides_parses_reports_and_rejects_bad_specs() {
        let state = parse_state_overrides(&[
            "cull=back".to_owned(),
            "depth-test=off".to_owned(),
            "blend[1]=on".to_owned(),
            "write-mask=0x5".to_owned(),
        ])
        .unwrap();
        assert_eq!(
            state.summary(),
            vec![
                "cull=back",
                "depth-test=off",
                "blend[1]=on",
                "write-mask=rb",
            ]
        );
        let error = parse_state_overrides(&["cull=sideways".to_owned()]).unwrap_err();
        assert!(error.contains("cull expects"));
        let error = parse_state_overrides(&["unknown=on".to_owned()]).unwrap_err();
        assert!(error.contains("unknown state override key"));
        let state = parse_state_overrides(&[
            "front-face=ccw".to_owned(),
            "fill-mode=wireframe".to_owned(),
            "depth-bias=1,0.5,0.25".to_owned(),
            "viewport=0,0,64,32".to_owned(),
            "scissor=0,0,64,32".to_owned(),
            "stencil-reference=7".to_owned(),
            "stencil-front=keep,replace,zero,less".to_owned(),
            "blend-constants=1,1,1,1".to_owned(),
            "blend-src-color=src-alpha".to_owned(),
            "blend[0]=on".to_owned(),
            "alpha-to-coverage=on".to_owned(),
            "sample-mask=0xff".to_owned(),
        ])
        .unwrap();
        assert_eq!(state.summary().len(), 12);
        let error = parse_state_overrides(&["viewport=0,0".to_owned()]).unwrap_err();
        assert!(error.contains("viewport expects"));
        let error = parse_state_overrides(&["blend-src-color=sideways".to_owned()]).unwrap_err();
        assert!(error.contains("blend factor"));
    }

    #[test]
    fn trace_invocation_selects_ray_stages_and_launch_ids() {
        let invocation = trace_invocation(
            ShaderTraceArg::ClosestHit,
            None,
            None,
            0,
            Some(&[4, 5, 6]),
            None,
            None,
            None,
        )
        .unwrap();
        assert_eq!(
            invocation,
            lampas_shader::trace::Invocation::Ray {
                stage: lampas_shader::trace::TraceStage::ClosestHit,
                x: 4,
                y: 5,
                z: 6,
            }
        );
        assert_eq!(invocation.describe(), "closest-hit launch 4,5,6");
        let error = trace_invocation(
            ShaderTraceArg::RayGeneration,
            None,
            None,
            0,
            None,
            None,
            None,
            None,
        )
        .unwrap_err();
        assert!(error.to_string().contains("--invocation X Y Z"));
        let error = trace_invocation(
            ShaderTraceArg::Miss,
            Some(&[1, 2]),
            None,
            0,
            Some(&[0, 0, 0]),
            None,
            None,
            None,
        )
        .unwrap_err();
        assert!(error.to_string().contains("ray tracing stages"));
    }

    #[test]
    fn content_override_files_parse_once_per_resource() {
        let directory = temp_dir("content");
        let content = directory.join("content.raw");
        std::fs::write(&content, [1u8, 2, 3, 4]).unwrap();
        let spec = format!("7={}", content.display());
        let parsed =
            parse_content_files(&[spec.clone(), format!("8={}", content.display())]).unwrap();
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].0.raw(), 7);
        assert_eq!(parsed[0].1, vec![1, 2, 3, 4]);
        let error = parse_content_files(&[spec.clone(), spec]).unwrap_err();
        assert!(error.to_string().contains("more than once"));
        let _ = std::fs::remove_dir_all(&directory);
    }

    #[test]
    fn source_filters_parse_and_reject_invalid_specs() {
        let filters = parse_source_filters(&["probe.hlsl:12".to_owned(), "7".to_owned()])
            .expect("valid filters");
        assert_eq!(filters.len(), 2);
        assert!(
            filters[0].matches(&lampas_shader::debug::SourceLocation::new(
                Some("work\\shaders\\probe.hlsl".to_owned()),
                12,
                1,
            ))
        );
        assert!(filters[1].matches(&lampas_shader::debug::SourceLocation::new(None, 7, 1)));
        let error = parse_source_filters(&["probe.hlsl".to_owned()]).unwrap_err();
        assert!(error.to_string().contains("FILE:LINE"));
    }

    #[test]
    fn frame_is_scoped_to_capture_inspection_commands() {
        let parsed =
            Arguments::try_parse_from(["lampas", "summary", "capture.lcap", "--frame", "2"])
                .unwrap();
        assert_eq!(parsed.command.frame(), Some(2));
        let parsed =
            Arguments::try_parse_from(["lampas", "events", "capture.lcap", "--frame", "3"])
                .unwrap();
        assert_eq!(parsed.command.frame(), Some(3));
        let parsed = Arguments::try_parse_from(["lampas", "layer"]).unwrap();
        assert_eq!(parsed.command.frame(), None);
        assert!(Arguments::try_parse_from(["lampas", "layer", "--frame", "2"]).is_err());
        assert!(
            Arguments::try_parse_from([
                "lampas",
                "android",
                "--frame",
                "2",
                "--package",
                "com.example.app",
            ])
            .is_err()
        );
    }
}
