use std::ops::Range;

use lampas_core::GraphicsApi;

use crate::error::Error;

pub const MAGIC: [u8; 8] = *b"LAMPACAP";
pub const BASE_HEADER_LEN: usize = 24;
pub const HEADER_LEN: usize = 28;

const API_OFFSET: usize = 8;
const DIGEST_OFFSET: usize = 9;
const VERSION_OFFSET: Range<usize> = 10..12;
const HEADER_LEN_OFFSET: Range<usize> = 12..20;
const DIRECTORY_LEN_OFFSET: Range<usize> = 20..24;
const FLAGS_OFFSET: Range<usize> = 24..28;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum FormatVersion {
    Legacy,
    V1,
    V2,
}

impl FormatVersion {
    pub const MIN: Self = Self::Legacy;
    pub const MAX: Self = Self::V2;
    pub const LATEST: Self = Self::V2;

    pub const fn code(self) -> u16 {
        match self {
            Self::Legacy => 0,
            Self::V1 => 1,
            Self::V2 => 2,
        }
    }

    pub const fn from_code(code: u16) -> Option<Self> {
        match code {
            0 => Some(Self::Legacy),
            1 => Some(Self::V1),
            2 => Some(Self::V2),
            _ => None,
        }
    }

    pub const fn header_len(self) -> usize {
        match self {
            Self::Legacy => BASE_HEADER_LEN,
            Self::V1 | Self::V2 => HEADER_LEN,
        }
    }

    pub const fn has_flags(self) -> bool {
        !matches!(self, Self::Legacy)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DigestScheme {
    Whole,
    Sections,
}

impl DigestScheme {
    pub const fn code(self) -> u8 {
        match self {
            Self::Whole => 0,
            Self::Sections => 1,
        }
    }

    pub const fn from_code(code: u8) -> Option<Self> {
        match code {
            0 => Some(Self::Whole),
            1 => Some(Self::Sections),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Header {
    pub api: GraphicsApi,
    pub digest: DigestScheme,
    pub version: FormatVersion,
    flags: u32,
    pub directory_len: u32,
}

impl Header {
    pub fn new(
        version: FormatVersion,
        api: GraphicsApi,
        digest: DigestScheme,
        directory_len: u32,
    ) -> Self {
        Self {
            api,
            digest,
            version,
            flags: 0,
            directory_len,
        }
    }

    pub const fn encoded_len(&self) -> usize {
        self.version.header_len()
    }

    pub const fn flags(&self) -> u32 {
        self.flags
    }

    pub fn encode(self) -> Vec<u8> {
        assert!(
            self.version != FormatVersion::Legacy || self.flags == 0,
            "legacy capture headers cannot carry flags"
        );
        let len = self.encoded_len();
        let mut bytes = vec![0u8; len];
        bytes[..MAGIC.len()].copy_from_slice(&MAGIC);
        bytes[API_OFFSET] = self.api.code();
        bytes[DIGEST_OFFSET] = self.digest.code();
        bytes[VERSION_OFFSET].copy_from_slice(&self.version.code().to_le_bytes());
        bytes[HEADER_LEN_OFFSET].copy_from_slice(&(len as u64).to_le_bytes());
        bytes[DIRECTORY_LEN_OFFSET].copy_from_slice(&self.directory_len.to_le_bytes());
        if self.version.has_flags() {
            bytes[FLAGS_OFFSET].copy_from_slice(&self.flags.to_le_bytes());
        }
        bytes
    }

    pub(crate) fn layout(bytes: &[u8; BASE_HEADER_LEN]) -> Result<(FormatVersion, usize), Error> {
        if bytes[..MAGIC.len()] != MAGIC {
            return Err(Error::Magic(
                bytes[..MAGIC.len()]
                    .try_into()
                    .expect("lampas magic length"),
            ));
        }
        let code = u16::from_le_bytes(
            bytes[VERSION_OFFSET]
                .try_into()
                .expect("lampas version field"),
        );
        let version = FormatVersion::from_code(code).ok_or(Error::UnsupportedVersion {
            found: code,
            min: FormatVersion::MIN.code(),
            max: FormatVersion::MAX.code(),
        })?;
        let found = u64::from_le_bytes(
            bytes[HEADER_LEN_OFFSET]
                .try_into()
                .expect("lampas header length field"),
        );
        let expected = version.header_len();
        if found != expected as u64 {
            return Err(Error::HeaderLength {
                found,
                expected: expected as u64,
            });
        }
        Ok((version, expected))
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, Error> {
        if bytes.len() < BASE_HEADER_LEN {
            return Err(Error::HeaderLength {
                found: bytes.len() as u64,
                expected: BASE_HEADER_LEN as u64,
            });
        }
        let prefix: &[u8; BASE_HEADER_LEN] = bytes[..BASE_HEADER_LEN]
            .try_into()
            .expect("lampas header prefix");
        let (version, expected) = Self::layout(prefix)?;
        if bytes.len() != expected {
            return Err(Error::HeaderLength {
                found: bytes.len() as u64,
                expected: expected as u64,
            });
        }
        let api_code = bytes[API_OFFSET];
        let api = GraphicsApi::from_code(api_code).ok_or(Error::Api(api_code))?;
        let digest = DigestScheme::from_code(bytes[DIGEST_OFFSET])
            .ok_or(Error::DigestScheme(bytes[DIGEST_OFFSET]))?;
        let flags = if version.has_flags() {
            u32::from_le_bytes(
                bytes[FLAGS_OFFSET]
                    .try_into()
                    .expect("lampas header flags field"),
            )
        } else {
            0
        };
        if flags != 0 {
            return Err(Error::HeaderFlags(flags));
        }
        let directory_len = u32::from_le_bytes(
            bytes[DIRECTORY_LEN_OFFSET]
                .try_into()
                .expect("lampas directory length field"),
        );
        Ok(Self {
            api,
            digest,
            version,
            flags,
            directory_len,
        })
    }
}
