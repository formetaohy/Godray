#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("spir-v module is empty")]
    Empty,
    #[error("spir-v module is not word aligned: {0} bytes")]
    Misaligned(usize),
    #[error("spir-v parse failure: {0}")]
    Parse(String),
    #[error("shader lowering failed: {0}")]
    Lowering(String),
    #[error("spir-v module has no memory model")]
    NoMemoryModel,
    #[error("spir-v module declares no entry point")]
    NoEntryPoint,
    #[error("spir-v disassembly failure: {0}")]
    Disassembly(String),
    #[error("spir-v type {type_id} has no statically known layout")]
    UnsupportedLayout { type_id: u32 },
    #[error("spir-v type {type_id} nests beyond the {limit} level layout limit")]
    NestingLimit { type_id: u32, limit: u32 },
    #[error("spir-v module has no {stage} entry point")]
    NoStageEntry { stage: &'static str },
    #[error("geometry shader output streams cannot be exported to a single stream")]
    GeometryStream,
    #[error("geometry shader never emits a vertex")]
    GeometryNoEmit,
    #[error("geometry shader instance input cannot be resolved at location {location}")]
    GeometryInstanceMissing { location: u32 },
    #[error(
        "the producer shader outputs occupy every interface location; instance forwarding has no free slot"
    )]
    GeometryNoForwardLocation,
    #[error(
        "geometry shader emits vertices inside function %{function} that no geometry entry point reaches"
    )]
    GeometryEmitOutsideEntry { function: u32 },
    #[error("mesh entry point misses execution mode {mode}")]
    NoExecutionMode { mode: &'static str },
    #[error("output variable %{variable} pointee type %{type_id} is not a fixed-size array")]
    OutputNotArray { variable: u32, type_id: u32 },
    #[error(
        "tessellation control output variable %{variable} array length {array_length} disagrees with the {output_vertices} output vertices execution mode"
    )]
    ControlVertexCount {
        variable: u32,
        array_length: u32,
        output_vertices: u32,
    },
    #[error(
        "array length constant %{length} is a specialization constant without a value override"
    )]
    UnknownArrayLength { length: u32 },
    #[error("type %{type_id} cannot be mirrored into the capture buffer")]
    UnmirrorableType { type_id: u32 },
    #[error("write to output variable %{variable} cannot be mirrored statically")]
    UnmirrorableStore { variable: u32 },
    #[error("output pointer %{pointer} escapes into uninstrumentable dataflow")]
    PointerEscapes { pointer: u32 },
    #[error("specialization constant id {spec_id} is already used in the module")]
    SpecIdConflict { spec_id: u32 },
    #[error("type %{type_id} is a runtime array which has no fixed layout")]
    RuntimeArray { type_id: u32 },
    #[error("mesh output type nests beyond the {limit} level limit")]
    TypeNestingLimit { limit: u32 },
    #[error("task shader emits mesh workgroups {count} times; extraction requires a single emit")]
    MultipleEmits { count: u32 },
    #[error("payload type %{type_id} cannot be transferred between task and mesh modules")]
    UntransferablePayload { type_id: u32 },
    #[error("spir-v layout size exceeds the supported bound")]
    LayoutOverflow,
    #[error("spir-v opcode {opcode:#x} cannot be preserved through shader instrumentation")]
    UnpreservedInstruction { opcode: u32 },
    #[error("spir-v module uses annotation {value} that godray cannot interpret")]
    UnsupportedAnnotation { value: u32 },
    #[error("shader counter buffer holds {bytes} bytes, but {needed} are required")]
    CounterBuffer { bytes: usize, needed: usize },
    #[error("overdraw buffer holds {bytes} bytes, but {needed} are required")]
    OverdrawBuffer { bytes: usize, needed: usize },
    #[error("fragment shader push constant block cannot carry the overdraw tag")]
    OverdrawPushConstant,
    #[error("trace capacity {capacity} is outside 1..={max}")]
    TraceCapacity { capacity: u32, max: u32 },
    #[error("trace output buffer holds {bytes} bytes, but capacity {capacity} needs {needed}")]
    TraceBuffer {
        bytes: usize,
        capacity: u32,
        needed: usize,
    },
    #[error(
        "trace record slot {slot} carries point {tag}, but only {points} points were instrumented"
    )]
    TraceRecord { slot: u32, tag: u32, points: u32 },
    #[error("trace record slot {slot} carries unknown marker {kind}")]
    TraceMarker { slot: u32, kind: u32 },
    #[error("shader entry point function %{function} has no entry block label")]
    TraceEntry { function: u32 },
    #[error("shader message capacity {capacity} is outside 1..={max}")]
    MessageCapacity { capacity: u32, max: u32 },
    #[error("shader message buffer holds {bytes} bytes, but capacity {capacity} needs {needed}")]
    MessageBuffer {
        bytes: usize,
        capacity: u32,
        needed: usize,
    },
    #[error(
        "shader message record slot {slot} names site {site}, but only {sites} sites were instrumented"
    )]
    MessageSite { slot: u32, site: u32, sites: u32 },
    #[error("shader message format is malformed: {0}")]
    MessageFormat(String),
    #[error("shader message instrumentation cannot handle {0}")]
    MessageUnsupported(String),
    #[error("shader access trace capacity {capacity} is outside 1..={max}")]
    AccessTraceCapacity { capacity: u32, max: u32 },
    #[error(
        "shader access trace buffer holds {bytes} bytes, but capacity {capacity} needs {needed}"
    )]
    AccessTraceBuffer {
        bytes: usize,
        capacity: u32,
        needed: usize,
    },
    #[error("shader access trace record slot {slot} has unsupported kind {kind}")]
    AccessTraceRecord { slot: u32, kind: u32 },
    #[error("shader input variable %{variable} has no typed pointer pointee")]
    TraceInput { variable: u32 },
    #[error("dxbc bytecode is malformed: {0}")]
    DxbcMalformed(&'static str),
    #[error("dxbc access trace counter buffer holds {bytes} bytes, but {needed} are required")]
    DxbcAccessBuffer { bytes: usize, needed: usize },
    #[error("dxbc instrumentation cannot handle {0}")]
    DxbcUnsupported(String),
    #[error("dxil runtime data is malformed: {0}")]
    RdatMalformed(&'static str),
    #[error("llvm bitcode is malformed: {0}")]
    BitcodeMalformed(&'static str),
    #[error("dxil module text is malformed: {0}")]
    DxilMalformed(&'static str),
    #[error("dxil instrumentation cannot handle {0}")]
    DxilUnsupported(String),
    #[error("msl shader source is malformed: {0}")]
    MslMalformed(&'static str),
    #[error("msl instrumentation cannot handle {0}")]
    MslUnsupported(String),
    #[error("metal library is malformed: {0}")]
    MetallibMalformed(&'static str),
    #[error("metal library reflection cannot handle {0}")]
    MetallibUnsupported(String),
}

pub type Result<T> = std::result::Result<T, Error>;
