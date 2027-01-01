use godray_core::GraphicsApi;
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
