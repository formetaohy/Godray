use std::ops::Range;

use lampas_core::GraphicsApi;

use crate::error::Error;

pub const MAGIC: [u8; 8] = *b"LAMPACAP";
pub const HEADER_LEN: usize = 24;

const API_OFFSET: usize = 8;
const RESERVED: Range<usize> = 9..12;
const HEADER_LEN_OFFSET: Range<usize> = 12..20;
const DIRECTORY_LEN_OFFSET: Range<usize> = 20..24;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Header {
    pub api: GraphicsApi,
    pub directory_len: u32,
}

impl Header {
    pub fn encode(self) -> [u8; HEADER_LEN] {
        let mut bytes = [0u8; HEADER_LEN];
        bytes[..MAGIC.len()].copy_from_slice(&MAGIC);
        bytes[API_OFFSET] = self.api.code();
        bytes[HEADER_LEN_OFFSET].copy_from_slice(&(HEADER_LEN as u64).to_le_bytes());
        bytes[DIRECTORY_LEN_OFFSET].copy_from_slice(&self.directory_len.to_le_bytes());
        bytes
    }

    pub fn decode(bytes: &[u8; HEADER_LEN]) -> Result<Self, Error> {
        if bytes[..MAGIC.len()] != MAGIC {
            return Err(Error::Magic(
                bytes[..MAGIC.len()]
                    .try_into()
                    .expect("lampas magic length"),
            ));
        }
        if bytes[RESERVED].iter().any(|byte| *byte != 0) {
            return Err(Error::HeaderPadding);
        }
        let found = u64::from_le_bytes(
            bytes[HEADER_LEN_OFFSET]
                .try_into()
                .expect("lampas header length field"),
        );
        let expected = HEADER_LEN as u64;
        if found != expected {
            return Err(Error::HeaderLength { found, expected });
        }
        let code = bytes[API_OFFSET];
        let api = GraphicsApi::from_code(code).ok_or(Error::Api(code))?;
        let directory_len = u32::from_le_bytes(
            bytes[DIRECTORY_LEN_OFFSET]
                .try_into()
                .expect("lampas directory length field"),
        );
        Ok(Self { api, directory_len })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encode_and_decode_every_api() {
        for api in [
            GraphicsApi::Vulkan,
            GraphicsApi::Direct3D12,
            GraphicsApi::Metal,
            GraphicsApi::Direct3D11,
        ] {
            let header = Header {
                api,
                directory_len: 0x1234,
            };
            assert_eq!(Header::decode(&header.encode()).unwrap(), header);
        }
    }

    #[test]
    fn decode_rejects_bad_magic() {
        let mut bytes = Header {
            api: GraphicsApi::Vulkan,
            directory_len: 0,
        }
        .encode();
        bytes[0] ^= 0xFF;
        assert!(matches!(Header::decode(&bytes), Err(Error::Magic(_))));
    }

    #[test]
    fn decode_rejects_reserved_bytes() {
        let mut bytes = Header {
            api: GraphicsApi::Vulkan,
            directory_len: 0,
        }
        .encode();
        bytes[RESERVED.start] = 1;
        assert!(matches!(Header::decode(&bytes), Err(Error::HeaderPadding)));
    }

    #[test]
    fn decode_rejects_wrong_header_length() {
        let mut bytes = Header {
            api: GraphicsApi::Vulkan,
            directory_len: 0,
        }
        .encode();
        bytes[HEADER_LEN_OFFSET.start] = 1;
        assert!(matches!(
            Header::decode(&bytes),
            Err(Error::HeaderLength { .. })
        ));
    }

    #[test]
    fn decode_rejects_unknown_api() {
        let mut bytes = Header {
            api: GraphicsApi::Vulkan,
            directory_len: 0,
        }
        .encode();
        bytes[API_OFFSET] = u8::MAX;
        assert!(matches!(Header::decode(&bytes), Err(Error::Api(_))));
    }
}
