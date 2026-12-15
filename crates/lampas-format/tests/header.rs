use lampas_core::GraphicsApi;
use lampas_format::Error;
use lampas_format::header::{DigestScheme, HEADER_LEN, Header};

#[test]
fn file_header_round_trips_every_api_and_digest() {
    for api in [
        GraphicsApi::Vulkan,
        GraphicsApi::Direct3D12,
        GraphicsApi::Metal,
        GraphicsApi::Direct3D11,
    ] {
        for digest in [DigestScheme::Whole, DigestScheme::Sections] {
            let header = Header {
                api,
                digest,
                directory_len: 0x1234,
            };
            let bytes = header.encode();
            assert_eq!(bytes.len(), HEADER_LEN);
            assert_eq!(Header::decode(&bytes).unwrap(), header);
        }
    }
}

#[test]
fn file_header_decode_rejects_malformed_bytes() {
    let pristine = Header {
        api: GraphicsApi::Vulkan,
        digest: DigestScheme::Whole,
        directory_len: 0,
    }
    .encode();
    let mut bytes = pristine;
    bytes[0] ^= 0xFF;
    assert!(matches!(Header::decode(&bytes), Err(Error::Magic(_))));
    let mut bytes = pristine;
    bytes[10] = 1;
    assert!(matches!(Header::decode(&bytes), Err(Error::HeaderPadding)));
    let mut bytes = pristine;
    bytes[12] = 1;
    assert!(matches!(
        Header::decode(&bytes),
        Err(Error::HeaderLength { .. })
    ));
    let mut bytes = pristine;
    bytes[8] = u8::MAX;
    assert!(matches!(Header::decode(&bytes), Err(Error::Api(u8::MAX))));
    let mut bytes = pristine;
    bytes[9] = u8::MAX;
    assert!(matches!(
        Header::decode(&bytes),
        Err(Error::DigestScheme(u8::MAX))
    ));
    let mut bytes = pristine;
    bytes[11] = 1;
    assert!(matches!(Header::decode(&bytes), Err(Error::HeaderPadding)));
}
