use lampas_core::binary::{Error, PayloadSink, Reader, Writer};

#[test]
fn writer_reader_round_trip_preserves_scalars_payloads_and_utf8() {
    let mut writer = Writer::with_capacity(64);
    writer.u8(0xAB);
    writer.bool(true);
    writer.bool(false);
    writer.u16(0xBEEF);
    writer.u32(0xDEAD_BEEF);
    writer.u64(0x0123_4567_89AB_CDEF);
    writer.i32(-42);
    writer.f32(1.5);
    writer.f64(-2.25);
    writer.count(3).unwrap();
    writer.bytes(&[1, 2, 3]);
    writer.string("héllo").unwrap();
    writer.count(7).unwrap();
    assert!(!writer.is_empty());
    let payload = writer.finish();

    let mut reader = Reader::new(&payload);
    assert_eq!(reader.u8().unwrap(), 0xAB);
    assert!(reader.bool().unwrap());
    assert!(!reader.bool().unwrap());
    assert_eq!(reader.u16().unwrap(), 0xBEEF);
    assert_eq!(reader.u32().unwrap(), 0xDEAD_BEEF);
    assert_eq!(reader.u64().unwrap(), 0x0123_4567_89AB_CDEF);
    assert_eq!(reader.i32().unwrap(), -42);
    assert_eq!(reader.f32().unwrap(), 1.5);
    assert_eq!(reader.f64().unwrap(), -2.25);
    assert_eq!(reader.bytes().unwrap(), vec![1, 2, 3]);
    assert_eq!(reader.string().unwrap(), "héllo");
    assert_eq!(reader.count().unwrap(), 7);
    assert_eq!(reader.position(), payload.len());
    assert_eq!(reader.remaining(), 0);
    reader.finish().unwrap();

    let mut vec_sink: Vec<u8> = Vec::new();
    vec_sink.u8(1);
    vec_sink.u32(2);
    vec_sink.u64(3);
    vec_sink.bytes(&[4, 5]);
    let mut writer_sink = Writer::new();
    writer_sink.u8(1);
    writer_sink.u32(2);
    writer_sink.u64(3);
    writer_sink.bytes(&[4, 5]);
    assert_eq!(vec_sink, writer_sink.as_slice());
    let mut writer_sink = Writer::new();
    PayloadSink::u32(&mut writer_sink, 2);
    assert_eq!(writer_sink.finish(), 2_u32.to_le_bytes());
}

#[test]
fn reader_fails_fast_on_truncation_overflow_and_trailing_bytes() {
    let mut reader = Reader::new(&[0x01, 0x02]);
    assert!(matches!(
        reader.u32(),
        Err(Error::Truncated {
            offset: 0,
            needed: 4,
            available: 2
        })
    ));
    assert_eq!(reader.position(), 0);
    assert_eq!(reader.u16().unwrap(), 0x0201);
    assert!(matches!(
        reader.u8(),
        Err(Error::Truncated {
            offset: 2,
            needed: 1,
            available: 0
        })
    ));
    assert!(matches!(
        Reader::new(&[1, 2, 3]).slice(usize::MAX),
        Err(Error::Truncated { .. })
    ));

    let mut trailing = Reader::new(&[1, 2, 3]);
    assert_eq!(trailing.u8().unwrap(), 1);
    assert!(matches!(trailing.finish(), Err(Error::Trailing(2))));
}

#[test]
fn reader_rejects_malformed_bool_utf8_and_length_prefixes() {
    for value in [2_u8, 3, u8::MAX] {
        let bytes = [value];
        let mut reader = Reader::new(&bytes);
        assert!(matches!(
            reader.bool(),
            Err(Error::Discriminant { kind: "bool", value: found }) if found == u32::from(value)
        ));
    }

    let mut invalid_utf8 = Writer::new();
    invalid_utf8.u32(2);
    invalid_utf8.bytes(&[0xFF, 0xFE]);
    let payload = invalid_utf8.finish();
    assert!(matches!(
        Reader::new(&payload).string(),
        Err(Error::Utf8(_))
    ));

    let mut short_bytes = Writer::new();
    short_bytes.u32(100);
    short_bytes.bytes(&[1, 2, 3]);
    let payload = short_bytes.finish();
    assert!(matches!(
        Reader::new(&payload).bytes(),
        Err(Error::Truncated {
            offset: 4,
            needed: 100,
            available: 3
        })
    ));

    let mut short_string = Writer::new();
    short_string.u32(10);
    short_string.bytes(b"abc");
    let payload = short_string.finish();
    assert!(matches!(
        Reader::new(&payload).string(),
        Err(Error::Truncated {
            offset: 4,
            needed: 10,
            available: 3
        })
    ));
}

#[test]
fn writer_patch_count_and_usize_boundaries_fail_fast() {
    let mut writer = Writer::new();
    writer.u32(0);
    writer.u8(9);
    writer.patch_u32(0, 77).unwrap();
    let payload = writer.finish();
    let mut reader = Reader::new(&payload);
    assert_eq!(reader.u32().unwrap(), 77);
    assert_eq!(reader.u8().unwrap(), 9);

    let mut writer = Writer::new();
    writer.u8(1);
    assert!(writer.patch_u32(1, 1).is_err());
    assert!(writer.patch_u32(usize::MAX, 1).is_err());

    if usize::BITS > 32 {
        assert!(matches!(
            Writer::new().count(usize::MAX),
            Err(Error::LengthOverflow(value)) if value == usize::MAX
        ));
    }

    let mut writer = Writer::new();
    writer.u64(1234);
    let payload = writer.finish();
    assert_eq!(Reader::new(&payload).usize().unwrap(), 1234_usize);

    if usize::BITS < 64 {
        let mut writer = Writer::new();
        writer.u64(u64::MAX);
        let payload = writer.finish();
        assert!(matches!(
            Reader::new(&payload).usize(),
            Err(Error::IntegerRange {
                value: u64::MAX,
                target: "usize"
            })
        ));
    }
}
