use std::ffi::OsString;
use std::path::PathBuf;

use clap::{Args, Parser, Subcommand, ValueEnum};
use godray_model::vulkan::ContentStage;

use crate::{Error, build_event_filter, content};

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
    pub(crate) fn options(&self) -> godray_image::ImageCompareOptions {
        godray_image::ImageCompareOptions {
            absolute_tolerance: self.image_tolerance,
            relative_tolerance: self.relative_tolerance,
            ignore_alpha: self.ignore_alpha,
            nan_equal: self.nan_equal,
        }
    }

    pub(crate) fn requested(&self) -> bool {
        self.options() != godray_image::ImageCompareOptions::default() || self.diff_out.is_some()
    }

    pub(crate) fn resolved(&self) -> Result<Option<godray_image::ImageCompareOptions>, Error> {
        for value in [self.image_tolerance, self.relative_tolerance] {
            if !value.is_finite() || value < 0.0 {
                return Err(Error::Image(godray_image::Error::InvalidTolerance {
                    value,
                }));
            }
        }
        Ok(self.requested().then(|| self.options()))
    }
}

#[derive(Args, Clone, Debug, Default)]
pub(crate) struct RemoteArgs {
    #[arg(
        long,
        value_name = "HOST",
        help = "SSH destination (user@host) on which to run the command, capture frames or replay a capture"
    )]
    pub(crate) remote: Option<String>,
    #[arg(
        long,
        value_name = "PATH",
        help = "SSH executable used for remote commands; defaults to ssh"
    )]
    pub(crate) ssh: Option<PathBuf>,
    #[arg(
        long,
        value_name = "COMMAND",
        help = "Godray command used on the remote host; defaults to godray"
    )]
    pub(crate) remote_godray: Option<String>,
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
    #[command(flatten)]
    pub(crate) remote: RemoteArgs,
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
pub(crate) enum ContentStageArg {
    Start,
    End,
}

#[derive(Clone, Copy, Debug, ValueEnum)]
pub(crate) enum ShaderTraceArg {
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
pub(crate) enum PropertyArg {
    Differs,
    Fails,
    Identical,
    Validation,
}

impl From<PropertyArg> for godray_minimize::Property {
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
pub(crate) enum GeometryStageArg {
    PreRasterization,
    Vertex,
    TessellationControl,
    TessellationEvaluation,
    Geometry,
    Mesh,
}

impl From<GeometryStageArg> for godray_query::geometry::ExportStage {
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
pub(crate) enum AspectArg {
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

impl From<EventAccessArg> for godray_query::AccessFilter {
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
        help = "Filter by event kind or group (draw, dispatch, copy, resolve, clear, barrier, pass, marker, present, query, execute, build, state, discard, action, other); repeatable or comma separated"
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
    pub(crate) fn build(&self) -> Result<godray_query::EventFilter, Error> {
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
    pub(crate) fn build(&self) -> Result<godray_query::SyncFilter, Error> {
        if let (Some(from), Some(to)) = (self.from, self.to)
            && from > to
        {
            return Err(Error::SyncFilter(format!(
                "event range start {from} is after end {to}"
            )));
        }
        Ok(godray_query::SyncFilter {
            resource: self.resource,
            event: self.event,
            from: self.from,
            to: self.to,
            layout: self.layout.clone(),
        })
    }

    pub(crate) fn kinds(&self) -> &[String] {
        &self.kind
    }
}

#[derive(Clone, Copy, Debug, ValueEnum)]
pub(crate) enum ImageAspectArg {
    Color,
    Depth,
    Stencil,
    Plane0,
    Plane1,
    Plane2,
}

impl From<ImageAspectArg> for godray_image::ImageAspect {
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
pub(crate) enum AuditSeverityArg {
    Info,
    Warning,
    Error,
    Critical,
}

impl From<AuditSeverityArg> for godray_query::AuditSeverity {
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
            AspectArg::Color => Self::Aspect(godray_image::ImageAspect::Color),
            AspectArg::Depth => Self::Aspect(godray_image::ImageAspect::Depth),
            AspectArg::Stencil => Self::Aspect(godray_image::ImageAspect::Stencil),
            AspectArg::Plane0 => Self::Aspect(godray_image::ImageAspect::Plane0),
            AspectArg::Plane1 => Self::Aspect(godray_image::ImageAspect::Plane1),
            AspectArg::Plane2 => Self::Aspect(godray_image::ImageAspect::Plane2),
            AspectArg::Planes => Self::Recombined,
        }
    }
}

impl From<ImageAspectArg> for content::AspectChoice {
    fn from(value: ImageAspectArg) -> Self {
        Self::Aspect(value.into())
    }
}

#[derive(Args)]
pub(crate) struct CaptureOptions {
    #[arg(long, help = "Capture file to write")]
    pub(crate) out: Option<PathBuf>,
    #[arg(
        long,
        default_value = "1",
        help = "Frame index or inclusive range to capture (1-based), such as 3 or 3..5"
    )]
    pub(crate) frames: String,
    #[arg(long, help = "Terminate the program after this many seconds")]
    pub(crate) timeout: Option<u64>,
    #[arg(long, help = "Terminate the program once the capture is written")]
    pub(crate) exit: bool,
    #[arg(
        long,
        help = "Fail the capture if its output would exceed this many bytes"
    )]
    pub(crate) max_bytes: Option<u64>,
    #[arg(
        long,
        help = "Enable the Vulkan validation layer in the captured application"
    )]
    pub(crate) validate: bool,
}

#[derive(Args)]
pub(crate) struct FrameArg {
    #[arg(
        long,
        help = "Frame number from the frames listing to inspect; defaults to the last captured frame"
    )]
    pub(crate) frame: Option<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum CaptureApi {
    Vulkan,
    Direct3d,
    Metal,
}

impl CaptureApi {
    pub(crate) const fn name(self) -> &'static str {
        match self {
            Self::Vulkan => "vulkan",
            Self::Direct3d => "direct3d",
            Self::Metal => "metal",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum InitComponent {
    Adb,
    Ndk,
    D3d12,
    Dxc,
}

impl From<InitComponent> for godray_environment::Component {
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
        help = "Capture stage: start/end; with --event, start means before and end after"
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
        help = "Row format: f16/f32/f64, bf16, f8e4m3/f8e5m2/f8e8m0, f6e2m3/f6e3m2, f4e2m1, mxint8, i8..i64, u8..u64, bool, xN vectors, matRxC; mxfp/mxint8block formats decode 32-element blocks with an E8M0 scale byte"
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
        help = "Write selected rows to a .csv or .json file"
    )]
    pub(crate) out: Option<PathBuf>,
    #[arg(long, help = "Overwrite an existing export file")]
    pub(crate) force: bool,
    #[command(flatten)]
    pub(crate) target: ReplayTargetArgs,
    #[command(flatten)]
    pub(crate) debug: ShaderDebugArgs,
}

#[derive(Parser)]
#[command(
    name = "godray",
    bin_name = "godray",
    version,
    disable_help_subcommand = true,
    about = "Frame capture and inspection for Vulkan, Direct3D 12, Direct3D 11 and Metal"
)]
pub struct Arguments {
    #[command(subcommand)]
    pub(crate) command: Command,
}

#[derive(Subcommand)]
pub(crate) enum Command {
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
        #[arg(long, help = "Enable API validation layers (Vulkan, Direct3D, Metal)")]
        validate: bool,
        #[command(flatten)]
        remote: RemoteArgs,
        #[arg(
            required = true,
            num_args = 1..,
            trailing_var_arg = true,
            allow_hyphen_values = true,
            help = "Program to run, followed by its arguments"
        )]
        program: Vec<OsString>,
    },
    #[command(about = "Re-arm a captured running target for another capture")]
    Arm {
        #[arg(long, help = "Target name; defaults to the only running target")]
        target: Option<String>,
        #[command(flatten)]
        remote: RemoteArgs,
    },
    #[command(about = "Trigger a running target to capture its next presented frames")]
    Capture {
        #[arg(long, help = "Target name; defaults to the only running target")]
        target: Option<String>,
        #[arg(long, help = "Capture file to write")]
        out: Option<PathBuf>,
        #[arg(
            long,
            help = "Only capture frames from this graphics API; defaults to whichever API loads first"
        )]
        api: Option<CaptureApi>,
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
        #[command(flatten)]
        remote: RemoteArgs,
    },
    #[command(about = "List running launched targets")]
    Targets {
        #[command(flatten)]
        remote: RemoteArgs,
    },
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
        #[command(flatten)]
        remote: RemoteArgs,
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
            help = "Activity component (package/.MainActivity); defaults to package launcher"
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
        #[arg(long, help = "Stop after this many entries or calls")]
        limit: Option<usize>,
    },
    #[command(about = "List captured frames and their event summaries")]
    Frames { capture: PathBuf },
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
            conflicts_with = "deps",
            help = "Emit the pass dependency graph in Graphviz DOT format"
        )]
        dot: bool,
    },
    #[command(about = "List resources written in the frame that no later event reads")]
    Unused {
        #[command(flatten)]
        frame: FrameArg,
        capture: PathBuf,
    },
    #[command(about = "Show the full state of one frame event")]
    Draw {
        #[command(flatten)]
        frame: FrameArg,
        capture: PathBuf,
        #[arg(help = "Event id from the events listing")]
        event: u32,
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
            help = "Right capture frame; defaults to the left frame or matching frame position"
        )]
        right_frame: Option<u32>,
        #[arg(
            long,
            value_delimiter = ',',
            value_name = "CATEGORY",
            help = "Compare only these categories: state, binding, attachment, root-parameter; repeatable or comma separated"
        )]
        category: Vec<String>,
        #[arg(long, help = "Exit with code 3 when the events differ")]
        fail_on_difference: bool,
    },
    #[command(
        about = "Show captured GPU device fault reports, shader abort messages or DirectX dump files"
    )]
    Fault { capture: PathBuf },
    #[command(about = "List captured API debug and validation messages")]
    Diagnostics {
        #[command(flatten)]
        frame: FrameArg,
        capture: PathBuf,
        #[arg(
            long,
            value_delimiter = ',',
            value_name = "SEVERITY",
            help = "Filter by severity: verbose, info, warning, error, corruption; repeatable or comma separated"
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
        #[arg(
            long,
            help = "Keep at most this many messages; the summary still reports the full count"
        )]
        limit: Option<usize>,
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
        #[arg(
            long,
            help = "Keep at most this many findings; the summary still reports the full count"
        )]
        limit: Option<usize>,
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
    },
    #[command(about = "List captured resources")]
    Resources {
        #[command(flatten)]
        frame: FrameArg,
        capture: PathBuf,
        #[arg(
            long,
            value_delimiter = ',',
            value_name = "KIND",
            help = "Only list resources of this kind or family (buffer, texture, shader, pipeline, acceleration, ...); repeatable or comma separated"
        )]
        kind: Vec<String>,
        #[arg(long, help = "Only list resources read or written by this event")]
        event: Option<u32>,
        #[arg(
            long,
            help = "Keep at most this many resources; the summary still reports the full count"
        )]
        limit: Option<usize>,
    },
    #[command(about = "Summarize captured resource memory footprints, heaps and aliasing")]
    Memory {
        #[command(flatten)]
        frame: FrameArg,
        capture: PathBuf,
        #[arg(
            long,
            help = "Keep only the largest N resources and allocations; totals cover the full capture"
        )]
        limit: Option<usize>,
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
            help = "Trace dynamic binding elements and device addresses by replaying with instrumented shaders"
        )]
        dynamic: bool,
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
            help = "Trace dynamic binding elements and device addresses by replaying with instrumented shaders"
        )]
        dynamic: bool,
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
        #[arg(
            long,
            help = "Keep at most this many operations; the summary still reports the full count"
        )]
        limit: Option<usize>,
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
        #[arg(
            long,
            value_name = "FILE",
            help = "Write an anomaly overlay PNG to this file (NaN, +Inf, -Inf, negative and above-one pixels are colored)"
        )]
        out: Option<PathBuf>,
        #[arg(long, help = "Overwrite an existing overlay file")]
        force: bool,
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
            help = "Capture stage: start/end; with --event, start means before and end after"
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
            help = "Replace shader: ID=SPIR-V/HLSL (D3D11) / MSL (Metal) / DXIL (D3D12 pipeline:ID:STAGE or state:ID:library:INDEX); repeatable"
        )]
        shader: Vec<String>,
        #[arg(
            long,
            value_name = "TARGET[@ENTRY]=FILE",
            help = "Compile replacement shader: TARGET[@ENTRY]=FILE (Vulkan GLSL/HLSL, D3D11/D3D12 HLSL, Metal MSL); repeatable"
        )]
        shader_source: Vec<String>,
        #[arg(
            long,
            value_name = "ID=FILE",
            help = "Replace start content with a raw, PNG, EXR or DDS file; raw files accept @OFFSET or @START..END patches: ID=FILE[@PATCH]; repeatable"
        )]
        content: Vec<String>,
        #[arg(
            long,
            value_name = "EVENT:ID=FILE",
            help = "Inject content before an event; raw files accept @OFFSET or @START..END patches: EVENT:ID=FILE[@PATCH]; repeatable"
        )]
        edit: Vec<String>,
        #[arg(
            long,
            value_name = "STATE=VALUE",
            help = "Override pipeline state as KEY=VALUE; repeatable: cull, front-face, fill-mode, topology, rasterizer-discard, depth-test, depth-write, depth-compare, depth-bias, depth-bounds, viewport, scissor, stencil-*, blend*, logic-op, alpha-to-coverage, sample-mask, write-mask[SLOT]"
        )]
        state: Vec<String>,
        #[command(flatten)]
        image_compare: ImageCompareArgs,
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
        #[command(flatten)]
        target: ReplayTargetArgs,
    },
    #[command(
        about = "Analyze per-pixel fragment overdraw and depth complexity by replaying the frame"
    )]
    Overdraw {
        #[command(flatten)]
        frame: FrameArg,
        capture: PathBuf,
        #[arg(
            long,
            value_delimiter = ',',
            value_name = "EVENT",
            help = "Only analyze this draw event; repeatable or comma separated; defaults to every draw"
        )]
        event: Vec<u32>,
        #[arg(long, help = "Enable the validation layer during replay")]
        validate: bool,
        #[arg(
            long,
            value_name = "FILE",
            conflicts_with = "dir",
            help = "Write the overdraw heatmap PNG for the single analyzed event"
        )]
        out: Option<PathBuf>,
        #[arg(
            long,
            value_name = "DIR",
            conflicts_with = "out",
            help = "Write per-event and per-pass overdraw heatmap PNGs into this directory"
        )]
        dir: Option<PathBuf>,
        #[arg(
            long,
            value_name = "FILE",
            requires = "out",
            help = "Compare the heatmap against a screenshot PNG side by side into --out"
        )]
        screenshot: Option<PathBuf>,
        #[arg(long, help = "Overwrite existing heatmap files")]
        force: bool,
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
            help = "Shader stage: vertex, tessellation-control, tessellation-evaluation, geometry, mesh, pre-rasterization"
        )]
        stage: Option<GeometryStageArg>,
        #[arg(long, help = "Overwrite an existing export file instead of failing")]
        force: bool,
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
        #[command(flatten)]
        target: ReplayTargetArgs,
    },
    #[command(
        about = "Report overlapping top-level acceleration structure instances by world-space bounds"
    )]
    Overlap {
        #[command(flatten)]
        frame: FrameArg,
        capture: PathBuf,
        #[arg(long, help = "Only analyze top-level structures built by this event")]
        event: Option<u32>,
        #[arg(long, help = "Only analyze the acceleration structure with this id")]
        resource: Option<u32>,
        #[arg(
            long,
            default_value_t = 64,
            help = "Keep at most this many overlapping instance pairs"
        )]
        limit: usize,
    },
    #[command(about = "Trace ray tracing shader binding table records to shader groups")]
    Sbt {
        #[command(flatten)]
        frame: FrameArg,
        capture: PathBuf,
        #[arg(long, help = "Only show the ray tracing dispatch with this event id")]
        event: Option<u32>,
        #[arg(
            long,
            default_value_t = 256,
            help = "Keep at most this many records per shader binding table region"
        )]
        limit: usize,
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
            help = "Drop writers whose instrumented execution does not access this image"
        )]
        dynamic: bool,
        #[arg(long, help = "Enable the validation layer during replay")]
        validate: bool,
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
        #[arg(
            long,
            help = "Keep at most this many shader modules when listing; the summary still reports the full count"
        )]
        modules: Option<usize>,
    },
    #[command(about = "Show shader reflection layouts and resource bindings")]
    Reflection {
        capture: PathBuf,
        #[arg(long, help = "Only show the shader with this id or label")]
        shader: Option<String>,
        #[arg(
            long,
            default_value_t = 64,
            help = "Keep at most this many shaders; defaults to 64 and the summary still reports the full count"
        )]
        limit: usize,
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
        #[command(flatten)]
        target: ReplayTargetArgs,
        #[command(flatten)]
        debug: ShaderDebugArgs,
    },
    #[command(about = "List pipelines")]
    Pipelines {
        capture: PathBuf,
        #[arg(
            long,
            help = "Keep at most this many pipelines; the summary still reports the full count"
        )]
        limit: Option<usize>,
    },
    #[command(about = "Show Direct3D 12 state object database capture state and operations")]
    Databases { capture: PathBuf },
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
        #[command(flatten)]
        target: ReplayTargetArgs,
    },
    #[command(about = "List queue submissions and presents")]
    Submissions {
        #[command(flatten)]
        frame: FrameArg,
        capture: PathBuf,
        #[arg(
            long,
            help = "Keep at most this many submissions; the summary still reports the full count"
        )]
        limit: Option<usize>,
    },
    #[command(about = "Verify a capture file")]
    Validate { capture: PathBuf },
    #[command(about = "Decode GPU queries captured in the frame")]
    Timing {
        #[command(flatten)]
        frame: FrameArg,
        capture: PathBuf,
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
            help = "Custom oracle command; {capture} expands to candidate path, exit code 0 means it holds"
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
            help = "Frame number to annotate; defaults to the last captured frame for events"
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
    Annotations { capture: PathBuf },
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
            help = "Frame number from the left capture to compare; defaults to --frame"
        )]
        left_frame: Option<u32>,
        #[arg(
            long,
            conflicts_with = "frame",
            help = "Frame number from the right capture to compare; defaults to --frame"
        )]
        right_frame: Option<u32>,
    },
    #[command(about = "Inspect or install the capture layer")]
    Layer {
        #[arg(long, help = "Write a Vulkan layer manifest into this directory")]
        manifest: Option<PathBuf>,
    },
    #[command(
        about = "Run commands in a persistent cache daemon",
        long_about = "Manage cross-process persistent cache sessions. Use `godray session` subcommands to start, list, run commands in and stop sessions; there is no interactive mode."
    )]
    Session {
        #[command(subcommand)]
        command: SessionCommand,
    },
    #[command(about = "Download and configure external environments Godray depends on")]
    Init {
        #[arg(
            long,
            value_enum,
            value_delimiter = ',',
            help = "Environment to initialize; repeatable or comma separated; defaults to all host environments"
        )]
        component: Option<Vec<InitComponent>>,
    },
    #[command(about = "Update godray to the latest release")]
    Update,
    #[command(about = "Uninstall godray installed by the install script")]
    Uninstall {
        #[arg(long, help = "Print what would be removed without removing anything")]
        dry_run: bool,
        #[arg(short = 'y', long, help = "Skip the confirmation prompt")]
        yes: bool,
    },
    #[command(hide = true)]
    UninstallCleanup {
        #[arg(long)]
        directory: PathBuf,
        #[arg(long)]
        parent: u32,
    },
    #[command(hide = true)]
    Relay,
}

impl Arguments {}

impl Command {
    pub(crate) fn validation_capture(&self) -> Option<&PathBuf> {
        match self {
            Self::Content {
                capture, validate, ..
            }
            | Self::Stats {
                capture, validate, ..
            }
            | Self::Texel {
                capture, validate, ..
            }
            | Self::Replay {
                capture, validate, ..
            }
            | Self::Profile {
                capture, validate, ..
            }
            | Self::Overdraw {
                capture, validate, ..
            }
            | Self::Geometry {
                capture, validate, ..
            }
            | Self::History {
                capture, validate, ..
            }
            | Self::Trace {
                capture, validate, ..
            }
            | Self::Messages {
                capture, validate, ..
            }
            | Self::Instrumentation {
                capture, validate, ..
            } => (*validate).then_some(capture),
            Self::Buffer(arguments) => arguments.validate.then_some(&arguments.capture),
            _ => None,
        }
    }

    pub(crate) fn frame(&self) -> Option<u32> {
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
            | Self::Overdraw { frame, .. }
            | Self::Geometry { frame, .. }
            | Self::Acceleration { frame, .. }
            | Self::Overlap { frame, .. }
            | Self::Sbt { frame, .. }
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
    #[command(about = "Run one godray command in a session and exit with its status")]
    Run {
        name: String,
        #[arg(
            required = true,
            num_args = 1..,
            trailing_var_arg = true,
            allow_hyphen_values = true,
            help = "Godray arguments to run in the session"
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
