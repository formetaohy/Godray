use std::io::Cursor;

use exr::prelude::{FlatSamples, ReadChannels, ReadLayers};
use lampas_image::{Error, encode_exr, encode_png};

fn decode_png_pixels(encoded: &[u8]) -> (u32, u32, Vec<u8>) {
    let decoder = png::Decoder::new(Cursor::new(encoded));
    let mut reader = decoder.read_info().unwrap();
    let info = reader.info();
    assert_eq!(info.color_type, png::ColorType::Rgba);
    assert_eq!(info.bit_depth, png::BitDepth::Eight);
    let width = info.width;
    let height = info.height;
    let mut decoded = vec![0_u8; reader.output_buffer_size().unwrap()];
    let frame = reader.next_frame(&mut decoded).unwrap();
    decoded.truncate(frame.buffer_size());
    (width, height, decoded)
}

fn read_exr_channels(encoded: &[u8]) -> (u32, u32, Vec<(String, Vec<f32>)>) {
    let image: exr::prelude::Image<exr::prelude::Layer<exr::prelude::AnyChannels<FlatSamples>>> =
        exr::prelude::read()
            .no_deep_data()
            .largest_resolution_level()
            .all_channels()
            .first_valid_layer()
            .all_attributes()
            .from_buffered(Cursor::new(encoded))
            .unwrap();
    let width = image.layer_data.size.0;
    let height = image.layer_data.size.1;
    let channels = image
        .layer_data
        .channel_data
        .list
        .into_iter()
        .map(|channel| {
            let samples = match channel.sample_data {
                FlatSamples::F32(samples) => samples,
                FlatSamples::F16(samples) => {
                    samples.iter().map(|value| f32::from(*value)).collect()
                }
                FlatSamples::U32(samples) => samples.iter().map(|value| *value as f32).collect(),
            };
            (channel.name.to_string(), samples)
        })
        .collect();
    (width as u32, height as u32, channels)
}

#[test]
fn png_roundtrip_preserves_rgba8_pixels_and_ignores_trailing_bytes() {
    let small = [255_u8, 0, 0, 255, 0, 255, 0, 128];
    for (width, height, pixels) in [
        (2_u32, 1_u32, small.to_vec()),
        (
            4,
            4,
            (0_u32..16 * 4).map(|index| (index * 7) as u8).collect(),
        ),
    ] {
        let encoded = encode_png(width, height, &pixels).unwrap();
        assert_eq!(&encoded[..8], b"\x89PNG\r\n\x1a\n");
        let (decoded_width, decoded_height, decoded) = decode_png_pixels(&encoded);
        assert_eq!((decoded_width, decoded_height), (width, height));
        assert_eq!(decoded, pixels);
    }

    let with_trailing = [1_u8, 2, 3, 4, 99, 99, 99];
    let encoded = encode_png(1, 1, &with_trailing).unwrap();
    let (_, _, decoded) = decode_png_pixels(&encoded);
    assert_eq!(decoded, vec![1, 2, 3, 4]);
}

#[test]
fn exr_roundtrip_preserves_rgba32f_samples_and_magic() {
    let width = 4_u32;
    let height = 3_u32;
    let pixels: Vec<f32> = (0..width * height * 4)
        .map(|index| (index % 13) as f32 * 0.25 - 1.0)
        .collect();
    let encoded = encode_exr(width, height, &pixels).unwrap();
    assert_eq!(&encoded[0..4], &[0x76, 0x2F, 0x31, 0x01]);
    assert_eq!(&encoded[4..8], &[2, 2, 0, 0]);

    let (decoded_width, decoded_height, channels) = read_exr_channels(&encoded);
    assert_eq!((decoded_width, decoded_height), (width, height));
    assert_eq!(channels.len(), 4);
    let mut found = [false; 4];
    for (name, samples) in channels {
        let slot = match name.as_str() {
            "R" => 0,
            "G" => 1,
            "B" => 2,
            "A" => 3,
            other => panic!("unexpected exr channel {other}"),
        };
        found[slot] = true;
        assert_eq!(samples.len(), (width * height) as usize);
        for index in 0..(width * height) as usize {
            assert_eq!(samples[index], pixels[index * 4 + slot]);
        }
    }
    assert_eq!(found, [true; 4]);

    let trailing = [0.5_f32, 0.25, 1.0, -0.5, 9.0, 9.0];
    let encoded = encode_exr(1, 1, &trailing).unwrap();
    let (_, _, channels) = read_exr_channels(&encoded);
    for (name, samples) in channels {
        let expected = match name.as_str() {
            "R" => 0.5,
            "G" => 0.25,
            "B" => 1.0,
            "A" => -0.5,
            other => panic!("unexpected exr channel {other}"),
        };
        assert_eq!(samples, vec![expected]);
    }
}

#[test]
fn encoders_reject_truncated_and_empty_input_with_fail_fast_errors() {
    assert!(matches!(
        encode_png(2, 2, &[0_u8; 15]),
        Err(Error::Truncated {
            needed: 16,
            available: 15,
            ..
        })
    ));
    assert!(matches!(
        encode_png(0, 2, &[0_u8; 8]),
        Err(Error::EmptyExtent(0, 2))
    ));
    assert!(matches!(
        encode_png(2, 0, &[0_u8; 8]),
        Err(Error::EmptyExtent(2, 0))
    ));

    assert!(matches!(
        encode_exr(2, 2, &[0.0_f32; 15]),
        Err(Error::Truncated {
            needed: 64,
            available: 60,
            ..
        })
    ));
    assert!(matches!(
        encode_exr(0, 1, &[0.0_f32; 4]),
        Err(Error::EmptyExtent(0, 1))
    ));
    assert!(matches!(
        encode_exr(1, 0, &[0.0_f32; 4]),
        Err(Error::EmptyExtent(1, 0))
    ));
}
