use crate::format::PixelFormat;
use crate::pixel::ImageAspect;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SliceRange {
    pub offset: u64,
    pub len: u64,
}

impl SliceRange {
    pub const fn new(offset: u64, len: u64) -> Self {
        Self { offset, len }
    }

    pub const fn end(self) -> u64 {
        self.offset.saturating_add(self.len)
    }
}

#[derive(Clone, Debug)]
pub enum SliceData<'a> {
    Borrowed(&'a [u8]),
    Owned(Vec<u8>),
}

impl SliceData<'_> {
    pub fn bytes(&self) -> &[u8] {
        match self {
            Self::Borrowed(bytes) => bytes,
            Self::Owned(bytes) => bytes,
        }
    }
}

#[derive(Clone, Debug)]
pub struct ImageSlice<'a> {
    pub aspect: ImageAspect,
    pub mip_level: u32,
    pub array_layer: u32,
    pub sample: u32,
    pub format: PixelFormat,
    pub extent: [u32; 3],
    pub row_pitch: u32,
    pub source: Option<SliceRange>,
    pub data: SliceData<'a>,
}
