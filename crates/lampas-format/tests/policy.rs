use lampas_format::policy::{Category, LONG_DISTANCE_MIN_BYTES, compress, compress_parts};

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

#[test]
fn adaptive_compression_skips_incompressible_payloads_and_keeps_storage_gain() {
    let mut state = 0x1234_5678_u32;
    let random: Vec<u8> = (0..64 * 1024)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            (state >> 24) as u8
        })
        .collect();
    assert!(compress(Category::Texture, &random).unwrap().is_none());
    assert_eq!(
        compress(Category::Texture, b"tiny")
            .unwrap()
            .map(|data| data.len()),
        None
    );

    let cases = [
        (Category::Command, vec![9_u8; 4096]),
        (Category::Metadata, b"key=value\n".repeat(512)),
        (Category::Geometry, vec![0_u8; 64 * 1024]),
        (
            Category::Texture,
            vec![3_u8; LONG_DISTANCE_MIN_BYTES + 1024],
        ),
    ];
    let mut raw_total = 0u64;
    let mut stored_total = 0u64;
    for (category, payload) in cases {
        let stored = compress(category, &payload).unwrap().unwrap();
        assert!(stored.len() * 10 < payload.len(), "{}", category.name());
        assert_eq!(
            zstd::bulk::decompress(&stored, payload.len()).unwrap(),
            payload
        );
        raw_total += payload.len() as u64;
        stored_total += stored.len() as u64;
    }
    assert!(stored_total * 20 < raw_total);
    let parts: [&[u8]; 3] = [&[1_u8; 2048], &[1_u8; 2048], &[1_u8; 2048]];
    let stored = compress(Category::Metadata, &vec![1_u8; 6144])
        .unwrap()
        .unwrap();
    let stored_parts = lampas_format::policy::compress_parts(Category::Metadata, &parts)
        .unwrap()
        .unwrap();
    assert!(stored_parts.len() < 6144);
    assert_eq!(
        zstd::bulk::decompress(&stored_parts, 6144).unwrap(),
        vec![1_u8; 6144]
    );
    assert!(stored.len() < 6144);
    assert!(
        compress_parts(Category::Texture, &[&random])
            .unwrap()
            .is_none()
    );
}
