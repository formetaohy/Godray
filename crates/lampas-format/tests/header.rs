use lampas_core::GraphicsApi;
use lampas_format::Error;
use lampas_format::header::{BASE_HEADER_LEN, DigestScheme, FormatVersion, HEADER_LEN, Header};

#[test]
fn file_header_round_trips_every_api_digest_and_version() {
    for api in [
        GraphicsApi::Vulkan,
        GraphicsApi::Direct3D12,
        GraphicsApi::Metal,
        GraphicsApi::Direct3D11,
    ] {
        for digest in [DigestScheme::Whole, DigestScheme::Sections] {
            for version in [FormatVersion::Legacy, FormatVersion::V1, FormatVersion::V2] {
                let header = Header::new(version, api, digest, 0x1234);
                let bytes = header.encode();
                assert_eq!(bytes.len(), version.header_len());
                assert_eq!(
                    u16::from_le_bytes(bytes[10..12].try_into().unwrap()),
                    version.code()
                );
                assert_eq!(Header::decode(&bytes).unwrap(), header);
            }
        }
    }
}

#[test]
fn file_header_matches_frozen_legacy_and_current_bytes() {
    let legacy = [
        b'L', b'A', b'M', b'P', b'A', b'C', b'A', b'P', 0, 0, 0, 0, 24, 0, 0, 0, 0, 0, 0, 0, 7, 0,
        0, 0,
    ];
    let decoded = Header::decode(&legacy).unwrap();
    assert_eq!(decoded.version, FormatVersion::Legacy);
    assert_eq!(
        Header::new(
            FormatVersion::Legacy,
            GraphicsApi::Vulkan,
            DigestScheme::Whole,
            7
        )
        .encode(),
        legacy
    );

    let first = [
        b'L', b'A', b'M', b'P', b'A', b'C', b'A', b'P', 2, 1, 1, 0, 28, 0, 0, 0, 0, 0, 0, 0, 9, 0,
        0, 0, 0, 0, 0, 0,
    ];
    let decoded = Header::decode(&first).unwrap();
    assert_eq!(decoded.version, FormatVersion::V1);
    assert_eq!(decoded.flags(), 0);
    assert_eq!(
        Header::new(
            FormatVersion::V1,
            GraphicsApi::Metal,
            DigestScheme::Sections,
            9
        )
        .encode(),
        first
    );

    let latest = [
        b'L', b'A', b'M', b'P', b'A', b'C', b'A', b'P', 2, 1, 2, 0, 28, 0, 0, 0, 0, 0, 0, 0, 9, 0,
        0, 0, 0, 0, 0, 0,
    ];
    let decoded = Header::decode(&latest).unwrap();
    assert_eq!(decoded.version, FormatVersion::V2);
    assert_eq!(
        Header::new(
            FormatVersion::V2,
            GraphicsApi::Metal,
            DigestScheme::Sections,
            9
        )
        .encode(),
        latest
    );
}

#[test]
fn file_header_encodes_versioned_layout_bytes() {
    let legacy = Header::new(
        FormatVersion::Legacy,
        GraphicsApi::Vulkan,
        DigestScheme::Whole,
        7,
    )
    .encode();
    assert_eq!(legacy.len(), BASE_HEADER_LEN);
    assert_eq!(&legacy[..8], b"LAMPACAP");
    assert_eq!(legacy[8], GraphicsApi::Vulkan.code());
    assert_eq!(legacy[9], DigestScheme::Whole.code());
    assert_eq!(&legacy[10..12], &[0, 0]);
    assert_eq!(&legacy[12..20], &(BASE_HEADER_LEN as u64).to_le_bytes());
    assert_eq!(&legacy[20..24], &7u32.to_le_bytes());

    let current = Header::new(
        FormatVersion::LATEST,
        GraphicsApi::Metal,
        DigestScheme::Sections,
        9,
    )
    .encode();
    assert_eq!(current.len(), HEADER_LEN);
    assert_eq!(&current[..8], b"LAMPACAP");
    assert_eq!(current[8], GraphicsApi::Metal.code());
    assert_eq!(current[9], DigestScheme::Sections.code());
    assert_eq!(&current[10..12], &[2, 0]);
    assert_eq!(&current[12..20], &(HEADER_LEN as u64).to_le_bytes());
    assert_eq!(&current[20..24], &9u32.to_le_bytes());
    assert_eq!(&current[24..28], &[0, 0, 0, 0]);
}

#[test]
fn file_header_decode_rejects_malformed_bytes() {
    let pristine = Header::new(
        FormatVersion::LATEST,
        GraphicsApi::Vulkan,
        DigestScheme::Whole,
        0,
    )
    .encode();
    assert!(matches!(
        Header::decode(&pristine[..BASE_HEADER_LEN]),
        Err(Error::HeaderLength {
            found: 24,
            expected: 28
        })
    ));

    let mut bytes = pristine.clone();
    bytes[0] ^= 0xFF;
    assert!(matches!(Header::decode(&bytes), Err(Error::Magic(_))));

    let mut bytes = pristine.clone();
    bytes[10] = 3;
    assert!(matches!(
        Header::decode(&bytes),
        Err(Error::UnsupportedVersion {
            found: 3,
            min: 0,
            max: 2
        })
    ));

    let mut bytes = pristine.clone();
    bytes[12] = 1;
    assert!(matches!(
        Header::decode(&bytes),
        Err(Error::HeaderLength { .. })
    ));

    let mut bytes = pristine.clone();
    bytes[8] = u8::MAX;
    assert!(matches!(Header::decode(&bytes), Err(Error::Api(u8::MAX))));

    let mut bytes = pristine.clone();
    bytes[9] = u8::MAX;
    assert!(matches!(
        Header::decode(&bytes),
        Err(Error::DigestScheme(u8::MAX))
    ));

    let mut bytes = pristine;
    bytes[24] = 1;
    assert!(matches!(Header::decode(&bytes), Err(Error::HeaderFlags(1))));

    let legacy = Header::new(
        FormatVersion::Legacy,
        GraphicsApi::Vulkan,
        DigestScheme::Whole,
        0,
    )
    .encode();
    assert_eq!(
        Header::decode(&legacy).unwrap().version,
        FormatVersion::Legacy
    );
    let mut bytes = legacy.clone();
    bytes[12..20].copy_from_slice(&(HEADER_LEN as u64).to_le_bytes());
    assert!(matches!(
        Header::decode(&bytes),
        Err(Error::HeaderLength { .. })
    ));
    let mut bytes = legacy;
    bytes[10] = 3;
    assert!(matches!(
        Header::decode(&bytes),
        Err(Error::UnsupportedVersion { found: 3, .. })
    ));
}
