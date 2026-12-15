use lampas_core::ObjectId;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum Error {
    #[error("the frame has no event {0}")]
    MissingEvent(u32),
    #[error("event {event} is a {kind}, not a draw")]
    NotDraw { event: u32, kind: &'static str },
    #[error("event {event} carries no captured draw parameters")]
    MissingDraw { event: u32 },
    #[error("event {event} has no captured state")]
    MissingState { event: u32 },
    #[error("event {event} has no graphics pipeline")]
    MissingPipeline { event: u32 },
    #[error("pipeline {} is missing from the capture", pipeline.raw())]
    MissingPipelineObject { pipeline: ObjectId },
    #[error("geometry of {0} is not available; only vertex fetching draws carry it")]
    UnsupportedDraw(&'static str),
    #[error(
        "event {event} records device-generated commands, whose draw data lives only on the device"
    )]
    UnsupportedGenerated { event: u32 },
    #[error(
        "event {event} issues {count} draw(s); pass --sub with a value below {count} to choose one"
    )]
    SubDrawOutOfRange { event: u32, count: u32 },
    #[error(
        "event {event} reads its draw count indirect, but the count buffer cannot hold a count for its {count} draw limit"
    )]
    IndirectCount { event: u32, count: u32 },
    #[error(
        "event {event} draws {count} instance(s); pass --instance with a value below {count} to choose one"
    )]
    InstanceOutOfRange { event: u32, count: u32 },
    #[error("event {event} uses index type {kind}, which geometry cannot decode")]
    UnsupportedIndexType { event: u32, kind: u32 },
    #[error(
        "vertex attribute {location} uses format {format}, which geometry cannot decode as numeric vertex data"
    )]
    UnsupportedVertexFormat { location: u32, format: u32 },
    #[error("vertex attribute {location} refers to binding {binding}, which the draw never bound")]
    MissingVertexBinding { location: u32, binding: u32 },
    #[error("buffer {} is missing from the capture", buffer.raw())]
    MissingBuffer { buffer: ObjectId },
    #[error("the capture holds no content for buffer {}", buffer.raw())]
    MissingBufferContent { buffer: ObjectId },
    #[error(
        "buffer {buffer} holds {limit} bytes, but fetching vertex {vertex} attribute {location} reads {size} bytes from offset {offset}"
    )]
    BufferOverrun {
        buffer: u32,
        vertex: u32,
        location: u32,
        offset: u64,
        size: u64,
        limit: u64,
    },
    #[error(
        "index {index} at draw position {position} resolves to vertex {vertex}, which no vertex buffer can address"
    )]
    VertexOverflow {
        index: u32,
        position: u32,
        vertex: i64,
    },
    #[error(
        "event {event} binds an index buffer but its {size} bytes cannot hold the drawn indices"
    )]
    IndexOverrun { event: u32, size: u64 },
    #[error(
        "event {event} addresses indirect draw {draw} at offset {offset} stride {stride}, which wraps past the indirect buffer address space"
    )]
    IndirectAddress {
        event: u32,
        draw: u32,
        offset: u64,
        stride: u64,
    },
    #[error(
        "event {event} draws from a transform feedback counter holding {value} at offset {offset} with vertex stride {stride}, which cannot yield a vertex count"
    )]
    InvalidByteCount {
        event: u32,
        value: u32,
        offset: u32,
        stride: u32,
    },
    #[error(
        "event {event} reads its draw count from byte {offset} of a counter buffer holding {size} byte(s)"
    )]
    ByteCountOverrun { event: u32, offset: u64, size: u64 },
}
