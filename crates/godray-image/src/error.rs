#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{format} has no {aspect} aspect to decode")]
    MissingAspect {
        format: &'static str,
        aspect: &'static str,
    },
    #[error("{format} is a compressed format that godray has no block decoder for")]
    MissingDecoder { format: &'static str },
    #[error(
        "{format} data is too small: need {needed} bytes for {width}x{height} rows of {pitch} bytes, got {available}"
    )]
    Truncated {
        format: &'static str,
        width: u32,
        height: u32,
        pitch: u32,
        needed: u64,
        available: u64,
    },
    #[error(
        "image row pitch {pitch} is smaller than the {minimum} bytes of a {width} wide row of {format}"
    )]
    RowPitch {
        format: &'static str,
        width: u32,
        pitch: u32,
        minimum: u32,
    },
    #[error("image extent {0}x{1} is empty")]
    EmptyExtent(u32, u32),
    #[error("image extent {width}x{height}x{depth} exceeds the supported decoded size")]
    ExtentTooLarge { width: u32, height: u32, depth: u32 },
    #[error("anomaly overlay requires one depth slice, but the image holds {depth}")]
    OverlayDepth { depth: u32 },
    #[error("{format} requires power of two dimensions, got {width}x{height}")]
    NonPowerOfTwo {
        format: &'static str,
        width: u32,
        height: u32,
    },
    #[error("image holds {depth} depth plane(s), so plane {index} does not exist")]
    OutOfDepth { index: u32, depth: u32 },
    #[error("texel {x},{y} lies outside the {width}x{height} decoded window")]
    OutsideWindow {
        x: u32,
        y: u32,
        width: u32,
        height: u32,
    },
    #[error("ycbcr conversion value {value} is not modeled")]
    UnsupportedYcbcr { value: u32 },
    #[error("YCbCr recombination cannot combine these planes: {0}")]
    InvalidRecombine(String),
    #[error("DDS cannot encode {format} {aspect}: {reason}")]
    Dds {
        format: &'static str,
        aspect: &'static str,
        reason: &'static str,
    },
    #[error("image comparison requires identical extents, got {left:?} and {right:?}")]
    CompareExtent { left: [u32; 3], right: [u32; 3] },
    #[error("image comparison requires identical aspects, got {left} and {right}")]
    CompareAspect {
        left: &'static str,
        right: &'static str,
    },
    #[error("image comparison tolerance {value} must be finite and nonnegative")]
    InvalidTolerance { value: f64 },
    #[error("png: {0}")]
    Png(String),
    #[error("PNG palette must hold 1..=256 RGBA colours, got {0} bytes")]
    InvalidPalette(usize),
    #[error("exr: {0}")]
    Exr(String),
    #[error("image import: {0}")]
    Import(String),
}

pub type Result<T> = std::result::Result<T, Error>;
