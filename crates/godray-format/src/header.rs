use std::ops::Range;

use godray_core::GraphicsApi;

use crate::error::Error;

pub const MAGIC: [u8; 8] = *b"LAMPACAP";
pub const HEADER_LEN: usize = 24;

const API_OFFSET: usize = 8;
const DIGEST_OFFSET: usize = 9;
const RESERVED: Range<usize> = 10..12;
const HEADER_LEN_OFFSET: Range<usize> = 12..20;
const DIRECTORY_LEN_OFFSET: Range<usize> = 20..24;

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
    pub directory_len: u32,
}

impl Header {
    pub fn encode(self) -> [u8; HEADER_LEN] {
        let mut bytes = [0u8; HEADER_LEN];
        bytes[..MAGIC.len()].copy_from_slice(&MAGIC);
        bytes[API_OFFSET] = self.api.code();
        bytes[DIGEST_OFFSET] = self.digest.code();
        bytes[HEADER_LEN_OFFSET].copy_from_slice(&(HEADER_LEN as u64).to_le_bytes());
        bytes[DIRECTORY_LEN_OFFSET].copy_from_slice(&self.directory_len.to_le_bytes());
        bytes
    }

    pub fn decode(bytes: &[u8; HEADER_LEN]) -> Result<Self, Error> {
        if bytes[..MAGIC.len()] != MAGIC {
            return Err(Error::Magic(
                bytes[..MAGIC.len()]
                    .try_into()
                    .expect("godray magic length"),
            ));
        }
        if bytes[RESERVED].iter().any(|byte| *byte != 0) {
            return Err(Error::HeaderPadding);
        }
        let found = u64::from_le_bytes(
            bytes[HEADER_LEN_OFFSET]
                .try_into()
                .expect("godray header length field"),
        );
        let expected = HEADER_LEN as u64;
        if found != expected {
            return Err(Error::HeaderLength { found, expected });
        }
        let code = bytes[API_OFFSET];
        let api = GraphicsApi::from_code(code).ok_or(Error::Api(code))?;
        let digest = DigestScheme::from_code(bytes[DIGEST_OFFSET])
            .ok_or(Error::DigestScheme(bytes[DIGEST_OFFSET]))?;
        let directory_len = u32::from_le_bytes(
            bytes[DIRECTORY_LEN_OFFSET]
                .try_into()
                .expect("godray directory length field"),
        );
        Ok(Self {
            api,
            digest,
            directory_len,
        })
    }
}
