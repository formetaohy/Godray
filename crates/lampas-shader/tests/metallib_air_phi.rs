use lampas_shader::metallib::air;
use lampas_shader::metallib::air::bitwrite::Writer;

fn chars(text: &[u8]) -> Vec<u64> {
    text.iter().map(|byte| u64::from(*byte)).collect()
}

fn signed_encode(value: i64) -> u64 {
    if value < 0 {
        ((-value) as u64) << 1 | 1
    } else {
        (value as u64) << 1
    }
}

#[test]
fn branch_phi_cmp() {
    let mut writer = Writer::new();
    writer.begin_block(8, 3);
    writer.record(1, &[1]);
    writer.record(2, &chars(b"air64-apple-macosx14.0.0"));
    writer.begin_block(17, 3);
    writer.record(1, &[4]);
    writer.record(2, &[]);
    writer.record(7, &[32]);
    writer.record(7, &[1]);
    writer.record(21, &[0, 1]);
    writer.end_block();
    let mut fields = vec![3u64, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    fields.extend(chars(b"loop_fn"));
    writer.record(8, &fields);
    writer.begin_block(11, 3);
    writer.record(1, &[1]);
    writer.record(4, &[signed_encode(0)]);
    writer.record(4, &[signed_encode(1)]);
    writer.record(4, &[signed_encode(100)]);
    writer.end_block();
    writer.begin_block(12, 3);
    writer.record(1, &[3]);
    writer.record(16, &[1, signed_encode(1), 0, signed_encode(2), 1]);
    writer.record(28, &[1, 1, 32]);
    writer.record(11, &[1, 2, 2]);
    writer.record(2, &[1, 1, 0]);
    writer.record(11, &[0]);
    writer.record(10, &[1, 2]);
    writer.end_block();
    writer.end_block();
    let bitcode = writer.finish();
    let text = air::disassemble(&bitcode).expect("phi bitcode disassembles");
    println!("{text}");
    assert!(text.contains("define i32 @loop_fn"), "{text}");
    assert!(text.contains("phi i32"), "{text}");
    assert!(text.contains("icmp eq i32"), "{text}");
    assert!(text.contains("bb0:"), "{text}");
    assert!(text.contains("bb1:"), "{text}");
    assert!(text.contains("bb2:"), "{text}");
}
