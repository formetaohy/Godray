use lampas_shader::abort::{format, messages};

fn push_scalar(data: &mut Vec<u8>, size: usize, value: u64) {
    while !data.len().is_multiple_of(size) {
        data.push(0);
    }
    data.extend_from_slice(&value.to_le_bytes()[..size]);
}

fn payload(format: &str, arguments: &[(usize, u64)]) -> Vec<u8> {
    let mut data = format.as_bytes().to_vec();
    data.push(0);
    while !data.len().is_multiple_of(4) {
        data.push(0);
    }
    for &(size, value) in arguments {
        push_scalar(&mut data, size, value);
    }
    data
}

fn emit(data: &mut Vec<u8>, payload: &[u8]) {
    data.extend_from_slice(&(payload.len() as u64).to_le_bytes());
    data.extend_from_slice(payload);
    while !data.len().is_multiple_of(8) {
        data.push(0);
    }
}

#[test]
fn formats_printf_style_abort_payloads() {
    assert_eq!(format(&payload("just a message", &[])), "just a message");
    assert_eq!(format(&payload("bad index: %u", &[(4, 7)])), "bad index: 7");
    assert_eq!(
        format(&payload(
            "u=%u i=%d f=%f b=%u",
            &[
                (4, 42),
                (4, u64::from((-1i32) as u32)),
                (4, u64::from(1.5f32.to_bits())),
                (4, 1),
            ],
        )),
        "u=42 i=-1 f=1.500000 b=1"
    );
    assert_eq!(
        format(&payload(
            "%05d %+d % d %#x %#X %#o",
            &[
                (4, u64::from((-7i32) as u32)),
                (4, 3),
                (4, 3),
                (4, 255),
                (4, 255),
                (4, 8),
            ]
        )),
        "-0007 +3  3 0xff 0XFF 010"
    );
    assert_eq!(
        format(&payload(
            "%1.2f",
            &[(4, u64::from(std::f32::consts::PI.to_bits()))]
        )),
        "3.14"
    );
    assert_eq!(
        format(&payload("%.2e", &[(4, u64::from(1234.5f32.to_bits()))])),
        "1.23e+03"
    );
    assert_eq!(
        format(&payload("%g", &[(4, u64::from(1234.5f32.to_bits()))])),
        "1234.5"
    );
}

#[test]
fn formats_vectors_wide_scalars_and_pointers() {
    assert_eq!(
        format(&payload(
            "v=%v3f",
            &[
                (4, u64::from(1.0f32.to_bits())),
                (4, u64::from(2.0f32.to_bits())),
                (4, u64::from(3.0f32.to_bits())),
            ],
        )),
        "v=1.000000, 2.000000, 3.000000"
    );
    assert_eq!(
        format(&payload(
            "half=%hf double=%lf ul=%ul ptr=%p",
            &[
                (2, 0x3e00),
                (8, 2.5f64.to_bits()),
                (8, 0x1_0000_0000),
                (8, 0x1234),
            ],
        )),
        "half=1.500000 double=2.500000 ul=4294967296 ptr=0x1234"
    );
    assert_eq!(
        format(&payload(
            "%llx %ld",
            &[(8, 0xdead_beef), (8, (-5i64) as u64)]
        )),
        "deadbeef -5"
    );
}

#[test]
fn preserves_unknown_directives_and_marks_missing_arguments() {
    assert_eq!(format(&payload("%% %s %%", &[])), "% %s %");
    assert_eq!(
        format(&payload("x=%d y=%u", &[(4, 5)])),
        "x=5 y=<missing arg>"
    );
    assert_eq!(format(&payload("trailing %", &[])), "trailing %");
    assert_eq!(
        format(b"plain bytes without terminator"),
        "plain bytes without terminator"
    );
    assert_eq!(format(&payload("wide=%ld", &[(8, 9)])), "wide=9");
}

#[test]
fn stops_on_truncated_or_corrupt_abort_message_frames() {
    let first = payload("first %u", &[(4, 3)]);
    let second = payload("second", &[]);
    let mut data = Vec::new();
    emit(&mut data, &first);
    emit(&mut data, &second);
    assert_eq!(messages(&data), vec![first.as_slice(), second.as_slice()]);

    let mut empty = Vec::new();
    emit(&mut empty, &[]);
    emit(&mut empty, &first);
    assert_eq!(messages(&empty), vec![&[][..], first.as_slice()]);

    let mut truncated = 8u64.to_le_bytes().to_vec();
    truncated.extend_from_slice(b"short");
    assert!(messages(&truncated).is_empty());

    let mut oversized = u64::MAX.to_le_bytes().to_vec();
    oversized.extend_from_slice(&first);
    assert!(messages(&oversized).is_empty());
    assert!(messages(&[0; 7]).is_empty());
}

#[test]
fn formats_flags_precision_and_float_edge_cases() {
    assert_eq!(
        format(&payload(
            "%+06d %-5u %#08x %#.0o",
            &[(4, 12), (4, 7), (4, 255), (4, 0)],
        )),
        "+00012 7     0x0000ff 0"
    );
    assert_eq!(
        format(&payload(
            "%.2g %#g %#.1g %g",
            &[
                (4, u64::from(99.9f32.to_bits())),
                (4, 0),
                (4, u64::from(1.0f32.to_bits())),
                (4, u64::from(0.00009999999f32.to_bits())),
            ],
        )),
        "1e+02 0.00000 1. 0.0001"
    );
    let rounded = format(&payload("%.2lg", &[(8, 99.9f64.to_bits())]));
    assert_eq!(rounded, "1e+02");
    assert_eq!(
        format(&payload(
            "%a %#a %A %.1a %la %.2a",
            &[
                (4, 0),
                (4, 0),
                (4, u64::from(1.5f32.to_bits())),
                (4, u64::from(1.99f32.to_bits())),
                (8, 1),
                (4, 0),
            ],
        )),
        "0x0p+0 0x0.p+0 0X1.8P+0 0x2.0p+0 0x1p-1074 0x0.00p+0"
    );
    let clamped = format(&payload("%200d", &[(4, 1)]));
    assert_eq!(clamped.len(), 100);
    assert!(clamped.ends_with('1'));
}
