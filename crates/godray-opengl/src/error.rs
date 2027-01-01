use godray_core::GraphicsApi;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("capture: {0}")]
    Capture(#[from] godray_format::Error),
    #[error("model: {0}")]
    Model(#[from] godray_model::Error),
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error("capture names graphics API {actual}, expected {expected}")]
    UnexpectedApi {
        actual: GraphicsApi,
        expected: GraphicsApi,
    },
    #[error("capture carries no capture environment record")]
    MissingEnvironment,
    #[error("capture has duplicate {kind} {id}")]
    DuplicateObject { kind: &'static str, id: u32 },
    #[error("capture {kind} {id} is missing")]
    MissingObject { kind: &'static str, id: u32 },
    #[error("capture frame {frame} is missing")]
    MissingFrame { frame: u32 },
    #[error("capture has no frame {frame}; available frames: {available}")]
    UnknownFrame { frame: u32, available: String },
    #[error("capture resource {resource} is missing")]
    MissingResource { resource: u32 },
    #[error("capture has duplicate frame {frame}")]
    DuplicateFrame { frame: u32 },
    #[error("capture frame {frame} duplicates its {part}")]
    DuplicateFramePart { frame: u32, part: &'static str },
    #[error("capture frame {frame} is missing its {part}")]
    IncompleteFrame { frame: u32, part: &'static str },
    #[error("capture frame {frame} content capture statistics are inconsistent")]
    InvalidContentStats { frame: u32 },
    #[error("invalid override: {0}")]
    InvalidOverride(String),
    #[error("opengl windows: {0}")]
    Windows(String),
}
