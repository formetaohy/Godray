#[test]
fn overdraw_buffer_rejects_empty_and_truncated_inputs() {
    assert!(godray_shader::overdraw::buffer_bytes(0, 64).is_err());
    assert!(godray_shader::overdraw::buffer_bytes(64, 0).is_err());
    let bytes = 64u32.to_le_bytes();
    let decoded = godray_shader::overdraw::decode(1, 1, &bytes).expect("decode coverage");
    assert_eq!(decoded, vec![64]);
    assert!(godray_shader::overdraw::decode(2, 1, &bytes).is_err());
}
