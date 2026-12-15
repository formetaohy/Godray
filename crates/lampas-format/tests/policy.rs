use lampas_format::policy::{Category, LONG_DISTANCE_MIN_BYTES, compress};

#[test]
fn compression_policy_compresses_only_above_threshold_and_when_smaller() {
    assert!(compress(Category::Metadata, &[7_u8; 95]).unwrap().is_none());
    assert!(
        compress(Category::Texture, &[7_u8; 4095])
            .unwrap()
            .is_none()
    );
    assert!(compress(Category::Command, &[]).unwrap().is_none());

    let payload = vec![42_u8; 8192];
    let compressed = compress(Category::Texture, &payload).unwrap().unwrap();
    assert!(compressed.len() < payload.len());
    assert_eq!(
        zstd::bulk::decompress(&compressed, payload.len()).unwrap(),
        payload
    );

    let mut payload = vec![0_u8; 4096];
    let mut state = 0x9E37_79B9_u32;
    for byte in &mut payload {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        *byte = (state >> 24) as u8;
    }
    if let Some(stored) = compress(Category::Texture, &payload).unwrap() {
        assert_eq!(
            zstd::bulk::decompress(&stored, payload.len()).unwrap(),
            payload
        );
    }

    let payload = vec![5_u8; LONG_DISTANCE_MIN_BYTES + 16];
    let compressed = compress(Category::Geometry, &payload).unwrap().unwrap();
    assert_eq!(
        zstd::bulk::decompress(&compressed, payload.len()).unwrap(),
        payload
    );
}
