use lampas_core::binary::{Reader, Writer};
use lampas_image::ClearValue;
use lampas_model::Error;
use lampas_model::codec::{
    get_bytes, get_clear, get_ints, get_option_u32, get_option_u64, get_strings, get_uints,
    get_vec, put_bytes, put_clear, put_ints, put_option_u32, put_option_u64, put_strings,
    put_uints, put_vec,
};

#[test]
fn codec_round_trips_clear_values_options_strings_bytes_and_arrays() {
    let clears = [
        (ClearValue::Float([0.25, -1.5, 3.75, 1.0]), 0_u8),
        (ClearValue::Uint([0, 7, 65_535, u32::MAX]), 1),
        (ClearValue::Sint([-2_147_483_648, -1, 0, 2_147_483_647]), 2),
        (
            ClearValue::DepthStencil {
                depth: 0.625,
                stencil: 171,
            },
            3,
        ),
    ];
    for (value, tag) in clears {
        let mut writer = Writer::new();
        put_clear(&mut writer, value);
        let bytes = writer.finish();
        assert_eq!(bytes[0], tag);
        let mut reader = Reader::new(&bytes);
        assert_eq!(get_clear(&mut reader).unwrap(), value);
        reader.finish().unwrap();
    }

    let mut writer = Writer::new();
    put_option_u32(&mut writer, None);
    put_option_u32(&mut writer, Some(42));
    put_option_u32(&mut writer, Some(0));
    put_option_u64(&mut writer, Some(u64::MAX));
    put_option_u64(&mut writer, None);
    put_bytes(&mut writer, &[9, 8, 7, 6]).unwrap();
    put_bytes(&mut writer, &[]).unwrap();
    put_strings(
        &mut writer,
        &["alpha".to_owned(), String::new(), "héllo wörld".to_owned()],
    )
    .unwrap();
    put_vec(&mut writer, &[3_u32, 1, 4, 1, 5, 9], |writer, item| {
        writer.u32(*item);
        Ok(())
    })
    .unwrap();
    put_vec(&mut writer, &Vec::<u32>::new(), |writer, _item| {
        writer.u32(0);
        Ok(())
    })
    .unwrap();
    put_ints(&mut writer, &[-5_i32, 0, 123_456]);
    put_uints(&mut writer, &[0_u32, 77, u32::MAX]);
    let bytes = writer.finish();
    let mut reader = Reader::new(&bytes);
    assert_eq!(get_option_u32(&mut reader).unwrap(), None);
    assert_eq!(get_option_u32(&mut reader).unwrap(), Some(42));
    assert_eq!(get_option_u32(&mut reader).unwrap(), Some(0));
    assert_eq!(get_option_u64(&mut reader).unwrap(), Some(u64::MAX));
    assert_eq!(get_option_u64(&mut reader).unwrap(), None);
    assert_eq!(get_bytes(&mut reader).unwrap(), vec![9, 8, 7, 6]);
    assert_eq!(get_bytes(&mut reader).unwrap(), Vec::<u8>::new());
    assert_eq!(
        get_strings(&mut reader).unwrap(),
        vec!["alpha".to_owned(), String::new(), "héllo wörld".to_owned()]
    );
    let decoded = get_vec(&mut reader, |reader| Ok(reader.u32()?)).unwrap();
    assert_eq!(decoded, vec![3_u32, 1, 4, 1, 5, 9]);
    let empty: Vec<u32> = get_vec(&mut reader, |reader| Ok(reader.u32()?)).unwrap();
    assert!(empty.is_empty());
    assert_eq!(get_ints::<3>(&mut reader).unwrap(), [-5, 0, 123_456]);
    assert_eq!(get_uints::<3>(&mut reader).unwrap(), [0, 77, u32::MAX]);
    reader.finish().unwrap();
}

#[test]
fn codec_decode_rejects_unknown_tags_truncation_and_excess_lengths() {
    let mut reader = Reader::new(&[9_u8]);
    assert!(matches!(
        get_clear(&mut reader).unwrap_err(),
        Error::UnknownTag {
            kind: "clear value",
            value: 9
        }
    ));
    assert!(get_clear(&mut Reader::new(&[0_u8, 0, 0])).is_err());
    assert!(get_clear(&mut Reader::new(&[3_u8, 0, 0])).is_err());
    assert!(get_ints::<2>(&mut Reader::new(&[1_u8, 0])).is_err());
    assert!(get_option_u32(&mut Reader::new(&[1_u8])).is_err());
    assert!(get_option_u64(&mut Reader::new(&[1_u8, 0, 0, 0])).is_err());
    let mut writer = Writer::new();
    writer.u32(100);
    writer.bytes(&[1, 2, 3]);
    let payload = writer.finish();
    let mut reader = Reader::new(&payload);
    assert!(get_bytes(&mut reader).is_err());
    let mut writer = Writer::new();
    writer.u32(2);
    writer.bytes(&[1, 2, 3]);
    let payload = writer.finish();
    let mut reader = Reader::new(&payload);
    assert!(get_vec(&mut reader, |reader| Ok(reader.u32()?)).is_err());
    let mut writer = Writer::new();
    writer.u32(1);
    writer.bytes(&[1, 2, 3]);
    let payload = writer.finish();
    let mut reader = Reader::new(&payload);
    assert!(get_strings(&mut reader).is_err());
}
