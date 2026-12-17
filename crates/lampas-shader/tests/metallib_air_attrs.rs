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

fn base_writer() -> Writer {
    let mut writer = Writer::new();
    writer.begin_block(8, 3);
    writer.record(1, &[1]);
    writer.record(2, &chars(b"air64-apple-macosx14.0.0"));
    writer.begin_block(17, 3);
    writer.record(1, &[5]);
    writer.record(2, &[]);
    writer.record(7, &[32]);
    writer.record(3, &[]);
    writer.record(7, &[8]);
    writer.record(21, &[0, 0, 3]);
    writer.end_block();
    let mut fields = vec![4u64, 0, 0, 0, 1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    fields.extend(chars(b"kernel_fn"));
    writer.record(8, &fields);
    writer.begin_block(11, 3);
    writer.record(1, &[1]);
    writer.record(4, &[signed_encode(0)]);
    writer.end_block();
    writer
}

fn attribute_groups(writer: &mut Writer, groups: &[&[u64]]) {
    writer.begin_block(10, 3);
    for group in groups {
        writer.record(3, group);
    }
    writer.end_block();
}

fn finish_bitcode(writer: Writer, groups: &[&[u64]], list: &[u64]) -> Vec<u8> {
    let mut writer = writer;
    attribute_groups(&mut writer, groups);
    writer.begin_block(9, 3);
    writer.record(2, list);
    writer.end_block();
    writer.begin_block(12, 3);
    writer.record(1, &[1]);
    writer.record(10, &[]);
    writer.end_block();
    writer.end_block();
    let mut out = Vec::new();
    out.extend(writer_bytes(writer));
    out
}

fn writer_bytes(writer: Writer) -> Vec<u8> {
    writer.finish()
}

#[test]
fn allocsize_printing() {
    let mut writer = base_writer();
    let elem2_num3: u64 = (2u64 << 32) | 3;
    let elem4_none: u64 = (4u64 << 32) | 0xffff_ffff;
    let bitcode = finish_bitcode(
        writer_empty_groups(&mut writer),
        &[
            &[3, 0xffff_ffff, 1, 51, elem2_num3],
            &[4, 0xffff_ffff, 1, 51, elem4_none],
        ],
        &[3, 4],
    );
    let text = air::disassemble(&bitcode).expect("bitcode disassembles");
    assert!(text.contains("allocsize(2,3) allocsize(4)"), "{text}");
}

fn writer_empty_groups(writer: &mut Writer) -> Writer {
    std::mem::replace(writer, Writer::new())
}

#[test]
fn vscale_range_printing() {
    let mut writer = base_writer();
    let min2_max8: u64 = (2u64 << 32) | 8;
    let min1_no_max: u64 = 1u64 << 32;
    let bitcode = finish_bitcode(
        writer_empty_groups(&mut writer),
        &[
            &[3, 0xffff_ffff, 1, 74, min2_max8],
            &[4, 0xffff_ffff, 1, 74, min1_no_max],
        ],
        &[3, 4],
    );
    let text = air::disassemble(&bitcode).expect("bitcode disassembles");
    assert!(
        text.contains("vscale_range(2,8) vscale_range(1,0)"),
        "{text}"
    );
}

#[test]
fn uwtable_printing() {
    let mut writer = base_writer();
    let bitcode = finish_bitcode(
        writer_empty_groups(&mut writer),
        &[&[3, 0xffff_ffff, 1, 33, 2], &[4, 0xffff_ffff, 1, 33, 1]],
        &[3, 4],
    );
    let text = air::disassemble(&bitcode).expect("bitcode disassembles");
    assert!(text.contains("uwtable uwtable(sync)"), "{text}");
}

#[test]
fn memory_printing() {
    let mut writer = base_writer();
    let version2: u64 = 2u64 << 56;
    let readwrite_all = version2 | 0xfff;
    let argmem_read = version2 | 1;
    let bitcode = finish_bitcode(
        writer_empty_groups(&mut writer),
        &[
            &[3, 0xffff_ffff, 1, 86, readwrite_all],
            &[4, 0xffff_ffff, 1, 86, argmem_read],
        ],
        &[3, 4],
    );
    let text = air::disassemble(&bitcode).expect("bitcode disassembles");
    assert!(text.contains("memory(readwrite)"), "{text}");
    assert!(text.contains("memory(argmem: read)"), "{text}");
}

#[test]
fn memory_legacy_version_zero() {
    let mut writer = base_writer();
    let version0_legacy: u64 = 1 | (3 << 2) | (3 << 4);
    let bitcode = finish_bitcode(
        writer_empty_groups(&mut writer),
        &[&[3, 0xffff_ffff, 1, 86, version0_legacy]],
        &[3],
    );
    let text = air::disassemble(&bitcode).expect("bitcode disassembles");
    assert!(
        text.contains("memory(readwrite, argmem: read, target_mem: none)"),
        "{text}"
    );
}

#[test]
fn captures_printing() {
    let mut writer = base_writer();
    let full: u64 = (0xf << 4) | 0xf;
    let ret_only: u64 = 0xc;
    let mixed: u64 = (0x2 << 4) | 0x1;
    let bitcode = finish_bitcode(
        writer_empty_groups(&mut writer),
        &[
            &[3, 1, 1, 102, full],
            &[4, 1, 1, 102, ret_only],
            &[5, 1, 1, 102, mixed],
        ],
        &[3, 4, 5],
    );
    let text = air::disassemble(&bitcode).expect("bitcode disassembles");
    assert!(text.contains("captures(address, provenance)"), "{text}");
    assert!(text.contains("captures(ret: provenance)"), "{text}");
    assert!(
        text.contains("captures(address, ret: address_is_null)"),
        "{text}"
    );
}

#[test]
fn denormal_fpenv_printing() {
    let mut writer = base_writer();
    let simple: u64 = 1 | (1 << 2);
    let simple = simple | (simple << 4);
    let float_override: u64 = (2 << 4) | ((2 << 2) << 4);
    let bitcode = finish_bitcode(
        writer_empty_groups(&mut writer),
        &[
            &[3, 0xffff_ffff, 1, 106, simple],
            &[4, 0xffff_ffff, 1, 106, float_override],
        ],
        &[3, 4],
    );
    let text = air::disassemble(&bitcode).expect("bitcode disassembles");
    assert!(text.contains("denormal_fpenv(preservesign)"), "{text}");
    assert!(
        text.contains("denormal_fpenv(float: positivezero)"),
        "{text}"
    );
}

#[test]
fn nofpclass_printing() {
    let mut writer = base_writer();
    let bitcode = finish_bitcode(
        writer_empty_groups(&mut writer),
        &[&[3, 1, 1, 87, 0x3ff], &[4, 1, 1, 87, 0x3 | 0x4]],
        &[3, 4],
    );
    let text = air::disassemble(&bitcode).expect("bitcode disassembles");
    assert!(text.contains("nofpclass(all)"), "{text}");
    assert!(text.contains("nofpclass(nan ninf)"), "{text}");
}

#[test]
fn dead_on_return_printing() {
    let mut writer = base_writer();
    let bitcode = finish_bitcode(
        writer_empty_groups(&mut writer),
        &[&[3, 1, 1, 103, u64::MAX], &[4, 1, 1, 103, 16]],
        &[3, 4],
    );
    let text = air::disassemble(&bitcode).expect("bitcode disassembles");
    assert!(text.contains("dead_on_return dead_on_return(16)"), "{text}");
}

#[test]
fn type_attribute_printing() {
    let mut writer = base_writer();
    let i32_type = 1u64;
    let bitcode = finish_bitcode(
        writer_empty_groups(&mut writer),
        &[&[3, 1, 6, 3, i32_type], &[4, 1, 5, 29]],
        &[3, 4],
    );
    let text = air::disassemble(&bitcode).expect("bitcode disassembles");
    assert!(text.contains("byval(i32)"), "{text}");
    assert!(text.contains("sret"), "{text}");
}

#[test]
fn range_attribute_printing() {
    let mut writer = base_writer();
    let entry: Vec<u64> = vec![3, 1, 7, 92, 32, signed_encode(0), signed_encode(256)];
    let bitcode = finish_bitcode(writer_empty_groups(&mut writer), &[&entry], &[3]);
    let text = air::disassemble(&bitcode).expect("bitcode disassembles");
    assert!(text.contains("range(i32 0, 256)"), "{text}");
}

#[test]
fn initializes_attribute_printing() {
    let mut writer = base_writer();
    let entry: Vec<u64> = vec![3, 1, 8, 94, 1, 64, signed_encode(0), signed_encode(8)];
    let bitcode = finish_bitcode(writer_empty_groups(&mut writer), &[&entry], &[3]);
    let text = air::disassemble(&bitcode).expect("bitcode disassembles");
    assert!(text.contains("initializes(i64 (0, 8))"), "{text}");
}

#[test]
fn string_attribute_escaping() {
    let mut writer = base_writer();
    let mut key = chars(b"target-cpu");
    key.push(0);
    let mut value = chars(b"apple-m1");
    value.push(0);
    let mut entry = vec![3u64, 0xffff_ffff, 4];
    entry.extend(key);
    entry.extend(value);
    let bitcode = finish_bitcode(writer_empty_groups(&mut writer), &[&entry], &[3]);
    let text = air::disassemble(&bitcode).expect("bitcode disassembles");
    assert!(text.contains("\"target-cpu\"=\"apple-m1\""), "{text}");
}

#[test]
fn attribute_canonical_ordering() {
    let mut writer = base_writer();
    let bitcode = finish_bitcode(
        writer_empty_groups(&mut writer),
        &[&[3, 0xffff_ffff, 0, 18, 0, 2, 0, 14, 0, 54]],
        &[3],
    );
    let text = air::disassemble(&bitcode).expect("bitcode disassembles");
    assert!(
        text.contains("attributes #0 = { alwaysinline noinline nounwind strictfp }"),
        "{text}"
    );
}

#[test]
fn calling_convention_in_define() {
    let mut writer = Writer::new();
    writer.begin_block(8, 3);
    writer.record(1, &[1]);
    writer.begin_block(17, 3);
    writer.record(1, &[2]);
    writer.record(2, &[]);
    writer.record(21, &[0, 0]);
    writer.end_block();
    let mut fields = vec![1u64, 8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    fields.extend(chars(b"fast_fn"));
    writer.record(8, &fields);
    writer.begin_block(12, 3);
    writer.record(1, &[1]);
    writer.record(10, &[]);
    writer.end_block();
    writer.end_block();
    let bitcode = writer.finish();
    let text = air::disassemble(&bitcode).expect("bitcode disassembles");
    assert!(text.contains("define fastcc void @fast_fn"), "{text}");
}

#[test]
fn return_attribute_printed_before_type() {
    let mut writer = Writer::new();
    writer.begin_block(8, 3);
    writer.record(1, &[1]);
    writer.begin_block(17, 3);
    writer.record(1, &[3]);
    writer.record(2, &[]);
    writer.record(7, &[32]);
    writer.record(21, &[0, 1]);
    writer.end_block();
    let mut fields = vec![2u64, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    fields.extend(chars(b"signed_fn"));
    writer.record(8, &fields);
    writer.begin_block(10, 3);
    writer.record(3, &[3, 0, 0, 24]);
    writer.end_block();
    writer.begin_block(9, 3);
    writer.record(2, &[3]);
    writer.end_block();
    writer.begin_block(12, 3);
    writer.record(1, &[1]);
    writer.record(10, &[1, 1]);
    writer.end_block();
    writer.end_block();
    let bitcode = writer.finish();
    let text = air::disassemble(&bitcode).expect("bitcode disassembles");
    assert!(text.contains("define signext i32 @signed_fn"), "{text}");
}
