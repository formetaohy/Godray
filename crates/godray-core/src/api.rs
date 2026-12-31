use std::fmt;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, PartialOrd, Ord)]
pub enum GraphicsApi {
    Vulkan,
    Direct3D12,
    Direct3D11,
    OpenGL,
}

impl GraphicsApi {
    pub const fn code(self) -> u8 {
        match self {
            Self::Vulkan => 0,
            Self::Direct3D12 => 1,
            Self::Direct3D11 => 2,
            Self::OpenGL => 3,
        }
    }

    pub const fn from_code(code: u8) -> Option<Self> {
        match code {
            0 => Some(Self::Vulkan),
            1 => Some(Self::Direct3D12),
            2 => Some(Self::Direct3D11),
            3 => Some(Self::OpenGL),
            _ => None,
        }
    }

    pub const fn name(self) -> &'static str {
        match self {
            Self::Vulkan => "Vulkan",
            Self::Direct3D12 => "Direct3D 12",
            Self::Direct3D11 => "Direct3D 11",
            Self::OpenGL => "OpenGL",
        }
    }
}

impl fmt::Display for GraphicsApi {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.name())
    }
}
