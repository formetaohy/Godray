use lampas_core::binary::Writer;
use lampas_model::record::CommandRun;
use lampas_model::vulkan::Command;
use lampas_model::vulkan::command::tag;
use lampas_model::{CommandBlockDecoder, CommandBlockEncoder, CommandBlockScanner, Error};

fn encoded_block() -> Vec<u8> {
    let mut encoder = CommandBlockEncoder::new(7);
    encoder.emit(|writer| {
        writer.u8(tag::DRAW);
        writer.u32(3);
        writer.u32(1);
        writer.u32(0);
        writer.u32(2);
    });
    encoder.emit(|writer| {
        writer.u8(tag::DISPATCH);
        writer.u32(8);
        writer.u32(4);
        writer.u32(2);
    });
    encoder.emit(|writer| {
        writer.u8(tag::END_RENDER_PASS);
        writer.count(0).unwrap();
    });
    encoder.finish()
}

#[test]
fn encoder_and_decoder_round_trip_commands_with_counts_and_progress() {
    let mut encoder = CommandBlockEncoder::with_capacity(1, 64);
    assert_eq!(encoder.commands(), 0);
    assert_eq!(encoder.bytes(), 0);
    let returned = encoder.emit(|writer| {
        writer.u8(tag::MARKER_END);
        41_u32
    });
    assert_eq!(returned, 41);
    assert_eq!(encoder.commands(), 1);
    assert_eq!(encoder.bytes(), 1);
    let bytes = encoder.finish();
    assert_eq!(bytes.len(), 8 + 4 + 1);
    assert_eq!(u32::from_le_bytes(bytes[0..4].try_into().unwrap()), 1);
    assert_eq!(u32::from_le_bytes(bytes[4..8].try_into().unwrap()), 1);
    assert_eq!(u32::from_le_bytes(bytes[8..12].try_into().unwrap()), 1);

    let bytes = encoded_block();
    assert_eq!(u32::from_le_bytes(bytes[0..4].try_into().unwrap()), 7);
    assert_eq!(u32::from_le_bytes(bytes[4..8].try_into().unwrap()), 3);
    let mut decoder = CommandBlockDecoder::new(bytes).unwrap();
    assert_eq!(decoder.recording(), 7);
    assert_eq!(decoder.remaining(), 3);
    assert_eq!(decoder.len(), 3);
    match decoder.next().unwrap().unwrap() {
        Command::Draw {
            vertex_count,
            instance_count,
            first_vertex,
            first_instance,
        } => {
            assert_eq!(
                (vertex_count, instance_count, first_vertex, first_instance),
                (3, 1, 0, 2)
            );
        }
        command => panic!("unexpected command {command:?}"),
    }
    assert_eq!(decoder.remaining(), 2);
    assert_eq!(decoder.size_hint(), (2, Some(2)));
    assert!(matches!(
        decoder.next().unwrap().unwrap(),
        Command::Dispatch { x: 8, y: 4, z: 2 }
    ));
    assert_eq!(decoder.remaining(), 1);
    assert!(matches!(
        decoder.next().unwrap().unwrap(),
        Command::EndRenderPass {
            ref fragment_density_offsets
        } if fragment_density_offsets.is_empty()
    ));
    assert_eq!(decoder.remaining(), 0);
    assert!(decoder.next().is_none());

    let mut encoder = CommandBlockEncoder::new(2);
    encoder.emit(|writer| {
        writer.u8(tag::MARKER_BEGIN);
        writer.string("pass one").unwrap();
        writer.f32(1.0);
        writer.f32(0.5);
        writer.f32(0.25);
        writer.f32(0.0);
    });
    encoder.emit(|writer| {
        writer.u8(tag::INSERT_LABEL);
        writer.string("checkpoint").unwrap();
    });
    encoder.emit(|writer| {
        writer.u8(tag::MARKER_END);
    });
    let bytes = encoder.finish();
    let commands: Vec<Command> = CommandBlockDecoder::new(bytes)
        .unwrap()
        .map(|item| item.unwrap())
        .collect();
    assert!(matches!(
        commands[0],
        Command::MarkerBegin { ref name, color } if name == "pass one" && color == [1.0, 0.5, 0.25, 0.0]
    ));
    assert!(matches!(
        commands[1],
        Command::InsertLabel { ref name } if name == "checkpoint"
    ));
    assert!(matches!(commands[2], Command::MarkerEnd));

    let empty = CommandBlockDecoder::new(CommandBlockEncoder::new(3).finish()).unwrap();
    assert_eq!(empty.recording(), 3);
    assert_eq!(empty.remaining(), 0);
    assert_eq!(empty.count(), 0);
}

#[test]
fn scanner_reports_recording_and_yields_raw_entries() {
    let bytes = encoded_block();
    let (mut scanner, recording) = CommandBlockScanner::new(&bytes).unwrap();
    assert_eq!(recording, 7);
    assert_eq!(scanner.entries(), 3);
    assert_eq!(scanner.len(), 3);
    let mut joined = Vec::new();
    for entry in scanner.by_ref() {
        joined.extend_from_slice(entry.unwrap());
    }
    assert_eq!(joined.as_slice(), &bytes[8..]);
    assert_eq!(scanner.entries(), 0);

    let empty = CommandBlockEncoder::new(5).finish();
    let (mut scanner, recording) = CommandBlockScanner::new(&empty).unwrap();
    assert_eq!(recording, 5);
    assert_eq!(scanner.entries(), 0);
    assert_eq!(scanner.len(), 0);
    assert!(scanner.next().is_none());

    let mut truncated = encoded_block();
    truncated.truncate(truncated.len() - 3);
    let (mut scanner, _) = CommandBlockScanner::new(&truncated).unwrap();
    let results: Vec<_> = scanner.by_ref().collect();
    assert!(results.iter().any(|item| item.is_err()));
    assert_eq!(scanner.entries(), 0);
}

#[test]
fn decoder_and_scanner_reject_invalid_headers_tags_and_bodies() {
    assert!(CommandBlockDecoder::new(Vec::new()).is_err());
    assert!(CommandBlockDecoder::new(vec![1_u8, 2, 3]).is_err());
    assert!(CommandBlockDecoder::new(vec![1_u8; 7]).is_err());
    assert!(CommandBlockScanner::new(&[]).is_err());
    assert!(CommandBlockScanner::new(&[1_u8, 2, 3]).is_err());

    let mut encoder = CommandBlockEncoder::new(1);
    encoder.emit(|writer| {
        writer.u8(250);
    });
    let mut decoder = CommandBlockDecoder::new(encoder.finish()).unwrap();
    assert!(matches!(
        decoder.next().unwrap().unwrap_err(),
        Error::UnknownTag {
            kind: "command",
            value: 250
        }
    ));

    let mut encoder = CommandBlockEncoder::new(1);
    encoder.emit(|writer| {
        writer.u8(tag::DRAW);
        writer.u32(3);
    });
    let mut decoder = CommandBlockDecoder::new(encoder.finish()).unwrap();
    assert!(decoder.next().unwrap().is_err());

    let run = CommandRun {
        recording: 12,
        offset: 65_536,
        commands: 900,
    };
    let mut writer = Writer::new();
    run.encode(&mut writer);
    let bytes = writer.finish();
    let decoded = CommandRun::decode(&mut lampas_core::binary::Reader::new(&bytes)).unwrap();
    assert_eq!(
        (decoded.recording, decoded.offset, decoded.commands),
        (12, 65_536, 900)
    );
    assert!(CommandRun::decode(&mut lampas_core::binary::Reader::new(&[1_u8, 0, 0])).is_err());
}
