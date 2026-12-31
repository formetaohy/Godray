use std::collections::{BTreeMap, BTreeSet, VecDeque};

use godray_core::ObjectId;
use godray_model::direct3d as md;

const PICTURE_PARAMETERS_ARGUMENT: i32 = 0;
const H264_PICTURE_PARAMETERS_SIZE: usize = 1040;
const HEVC_PICTURE_PARAMETERS_SIZE: usize = 232;
const VP9_PICTURE_PARAMETERS_SIZE: usize = 209;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct DecoderStream {
    pub queue: ObjectId,
    pub decoder: ObjectId,
}

#[derive(Clone, Debug)]
struct StreamActivity {
    stream: DecoderStream,
    keyframe: bool,
}

struct Entry {
    id: u64,
    bytes: u64,
    streams: Vec<StreamActivity>,
    prestate: md::VideoPrestate,
}

pub struct VideoPrestateJournal {
    entries: VecDeque<Entry>,
    bytes: u64,
    next_id: u64,
    max_entries: usize,
    max_bytes: u64,
    dropped_entries: u64,
    dropped_bytes: u64,
    broken_streams: BTreeSet<DecoderStream>,
}

impl VideoPrestateJournal {
    pub fn new(max_entries: usize, max_bytes: u64) -> Self {
        Self {
            entries: VecDeque::new(),
            bytes: 0,
            next_id: 1,
            max_entries,
            max_bytes,
            dropped_entries: 0,
            dropped_bytes: 0,
            broken_streams: BTreeSet::new(),
        }
    }

    pub fn clear(&mut self) {
        let max_entries = self.max_entries;
        let max_bytes = self.max_bytes;
        *self = Self::new(max_entries, max_bytes);
    }

    pub fn push(&mut self, queue: ObjectId, prestate: md::VideoPrestate) {
        let bytes = prestate
            .contents
            .iter()
            .map(|content| content.data.len() as u64)
            .sum::<u64>()
            .saturating_add(64);
        if bytes > self.max_bytes || self.max_entries == 0 {
            self.dropped_entries = self.dropped_entries.saturating_add(1);
            self.dropped_bytes = self.dropped_bytes.saturating_add(bytes);
            return;
        }
        let streams = stream_activity(queue, &prestate);
        let id = self.next_id;
        self.next_id = self.next_id.saturating_add(1);
        self.bytes = self.bytes.saturating_add(bytes);
        self.entries.push_back(Entry {
            id,
            bytes,
            streams,
            prestate,
        });
        self.prune_safe();
        self.enforce_budget();
    }

    pub fn drain(&mut self) -> Vec<md::VideoPrestate> {
        let mut entries = VecDeque::new();
        std::mem::swap(&mut self.entries, &mut entries);
        self.bytes = 0;
        entries.into_iter().map(|entry| entry.prestate).collect()
    }

    pub fn take_warning(&mut self) -> Option<String> {
        if self.dropped_entries == 0 {
            return None;
        }
        let entries = std::mem::take(&mut self.dropped_entries);
        let bytes = std::mem::take(&mut self.dropped_bytes);
        let broken = self.broken_streams.len();
        self.broken_streams.clear();
        let streams = self
            .entries
            .iter()
            .flat_map(|entry| entry.streams.iter().map(|activity| activity.stream))
            .collect::<BTreeSet<_>>()
            .len();
        let mut message = format!(
            "Direct3D 12 video prestate journal dropped {entries} oldest pre-window submission(s) ({bytes} byte(s)) to stay within its {}-entry {}-byte budget",
            self.max_entries, self.max_bytes
        );
        if broken != 0 {
            message.push_str(&format!(
                ", breaking the retained keyframe chain of {broken} video decoder stream(s)"
            ));
        } else if streams != 0 {
            message.push_str(&format!(
                "; the retained window still holds {streams} video decoder stream(s)"
            ));
        }
        message.push_str(
            ", so replay of frames whose decoder chain began before the retained window may be incomplete",
        );
        Some(message)
    }

    fn active_streams(&self) -> BTreeMap<DecoderStream, (u64, Option<u64>)> {
        let mut streams: BTreeMap<DecoderStream, (u64, Option<u64>)> = BTreeMap::new();
        for entry in &self.entries {
            for activity in &entry.streams {
                let state = streams.entry(activity.stream).or_insert((entry.id, None));
                state.0 = state.0.min(entry.id);
                if activity.keyframe {
                    state.1 = Some(entry.id);
                }
            }
        }
        streams
    }

    fn prune_safe(&mut self) {
        let streams = self.active_streams();
        let required: BTreeMap<DecoderStream, u64> = streams
            .into_iter()
            .map(|(stream, (first, keyframe))| (stream, keyframe.unwrap_or(first)))
            .collect();
        let mut removed_bytes = 0u64;
        self.entries.retain(|entry| {
            let obsolete = !entry.streams.is_empty()
                && entry
                    .streams
                    .iter()
                    .all(|activity| entry.id < required[&activity.stream]);
            if obsolete {
                removed_bytes = removed_bytes.saturating_add(entry.bytes);
            }
            !obsolete
        });
        self.bytes = self.bytes.saturating_sub(removed_bytes);
    }

    fn enforce_budget(&mut self) {
        while !self.entries.is_empty()
            && (self.entries.len() > self.max_entries || self.bytes > self.max_bytes)
        {
            self.drop_front(true);
        }
    }

    fn drop_front(&mut self, truncated: bool) {
        let Some(entry) = self.entries.pop_front() else {
            return;
        };
        self.bytes = self.bytes.saturating_sub(entry.bytes);
        if !truncated {
            return;
        }
        self.dropped_entries = self.dropped_entries.saturating_add(1);
        self.dropped_bytes = self.dropped_bytes.saturating_add(entry.bytes);
        for activity in &entry.streams {
            if activity.keyframe {
                self.broken_streams.insert(activity.stream);
            }
        }
    }
}

fn stream_activity(queue: ObjectId, prestate: &md::VideoPrestate) -> Vec<StreamActivity> {
    let contents: BTreeMap<ObjectId, &[u8]> = prestate
        .contents
        .iter()
        .map(|content| (content.resource, content.data.as_slice()))
        .collect();
    let mut streams: BTreeMap<DecoderStream, bool> = BTreeMap::new();
    for command in prestate.submission.commands() {
        let md::Command::VideoDecodeFrame { decoder, input, .. } = command else {
            continue;
        };
        if decoder.is_none() {
            continue;
        }
        let keyframe = decode_keyframe(input, &contents).unwrap_or(false);
        let stream = DecoderStream {
            queue,
            decoder: *decoder,
        };
        streams
            .entry(stream)
            .and_modify(|existing| *existing |= keyframe)
            .or_insert(keyframe);
    }
    streams
        .into_iter()
        .map(|(stream, keyframe)| StreamActivity { stream, keyframe })
        .collect()
}

fn decode_keyframe(
    input: &md::VideoDecodeInputArguments,
    contents: &BTreeMap<ObjectId, &[u8]>,
) -> Option<bool> {
    if let Some(keyframe) = picture_parameter_keyframe(&input.frame_arguments) {
        return Some(keyframe);
    }
    if let Some(buffer) = input.compressed_bitstream.buffer
        && let Some(content) = contents.get(&buffer)
        && let Ok(start) = usize::try_from(input.compressed_bitstream.offset)
        && let Ok(size) = usize::try_from(input.compressed_bitstream.size)
        && let Some(end) = start.checked_add(size)
        && let Some(bytes) = content.get(start..end)
    {
        return bitstream_keyframe(bytes);
    }
    None
}

fn picture_parameter_keyframe(arguments: &[md::VideoDecodeFrameArgument]) -> Option<bool> {
    let argument = arguments
        .iter()
        .find(|argument| argument.argument_type == PICTURE_PARAMETERS_ARGUMENT)?;
    let data = argument.data.as_slice();
    match data.len() {
        H264_PICTURE_PARAMETERS_SIZE => Some(u16::from_le_bytes([data[6], data[7]]) & 0x8000 != 0),
        HEVC_PICTURE_PARAMETERS_SIZE => {
            let flags = u32::from_le_bytes([data[28], data[29], data[30], data[31]]);
            Some(flags & (1 << 18) != 0)
        }
        VP9_PICTURE_PARAMETERS_SIZE => {
            let flags = u16::from_le_bytes([data[2], data[3]]);
            Some(flags & 1 == 0)
        }
        _ => None,
    }
}

fn annex_b_nals(bytes: &[u8]) -> Vec<&[u8]> {
    let mut starts = Vec::new();
    let mut index = 0usize;
    while index + 3 <= bytes.len() {
        if bytes[index..].starts_with(&[0, 0, 0, 1]) {
            starts.push((index, 4));
            index += 4;
        } else if bytes[index..].starts_with(&[0, 0, 1]) {
            starts.push((index, 3));
            index += 3;
        } else {
            index += 1;
        }
    }
    starts
        .iter()
        .enumerate()
        .map(|(slot, &(start, prefix))| {
            let body = start + prefix;
            let end = starts.get(slot + 1).map_or(bytes.len(), |&(next, _)| next);
            &bytes[body.min(bytes.len())..end.min(bytes.len())]
        })
        .filter(|nal| !nal.is_empty())
        .collect()
}

fn remove_emulation_prevention(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len());
    let mut zeros = 0u32;
    for &byte in bytes {
        if zeros >= 2 && byte == 3 {
            zeros = 0;
            continue;
        }
        out.push(byte);
        zeros = if byte == 0 { zeros + 1 } else { 0 };
    }
    out
}

struct BitReader<'a> {
    bytes: &'a [u8],
    position: usize,
}

impl<'a> BitReader<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, position: 0 }
    }

    fn bit(&mut self) -> Option<u32> {
        let byte = *self.bytes.get(self.position >> 3)?;
        let value = u32::from((byte >> (7 - (self.position & 7))) & 1);
        self.position += 1;
        Some(value)
    }

    fn unsigned(&mut self) -> Option<u32> {
        let mut zeros = 0u32;
        while self.bit()? == 0 {
            zeros += 1;
            if zeros > 31 {
                return None;
            }
        }
        let mut suffix = 0u32;
        for _ in 0..zeros {
            suffix = (suffix << 1) | self.bit()?;
        }
        Some(((1u32 << zeros) - 1).saturating_add(suffix))
    }
}

fn h264_nal_keyframe(nal: &[u8]) -> Option<bool> {
    let header = *nal.first()?;
    if header & 0x80 != 0 {
        return None;
    }
    let nal_type = header & 0x1f;
    match nal_type {
        5 => Some(true),
        1 => {
            let rbsp = remove_emulation_prevention(&nal[1..]);
            let mut reader = BitReader::new(&rbsp);
            let _first_mb = reader.unsigned()?;
            let slice_type = reader.unsigned()?;
            Some(matches!(slice_type % 5, 2 | 4))
        }
        2..=4 => Some(false),
        _ => None,
    }
}

fn hevc_nal_keyframe(nal: &[u8]) -> Option<bool> {
    let header = *nal.first()?;
    if header & 0x80 != 0 || nal.len() < 2 {
        return None;
    }
    let layer_id = (u32::from(header & 1) << 5) | u32::from(nal[1] >> 3);
    if layer_id != 0 {
        return None;
    }
    let nal_type = (header >> 1) & 0x3f;
    if nal_type <= 31 {
        Some((16..=21).contains(&nal_type))
    } else {
        None
    }
}

fn av1_keyframe(bytes: &[u8]) -> Option<bool> {
    let mut offset = 0usize;
    let mut kind = None;
    let mut sequence_header = false;
    while offset + 2 <= bytes.len() {
        let header = bytes[offset];
        if header & 0x80 != 0 {
            return None;
        }
        let obu_type = (header >> 3) & 0x0f;
        let extension = header & 0x04 != 0;
        let has_size = header & 0x02 != 0;
        let mut position = offset + 1;
        if extension {
            position += 1;
        }
        if position > bytes.len() {
            return None;
        }
        let size = if has_size {
            let mut value = 0usize;
            let mut shift = 0u32;
            loop {
                let byte = *bytes.get(position)?;
                position += 1;
                value |= usize::from(byte & 0x7f) << shift;
                if byte & 0x80 == 0 {
                    break;
                }
                shift += 7;
                if shift > 28 {
                    return None;
                }
            }
            value
        } else {
            bytes.len().saturating_sub(position)
        };
        let end = position.checked_add(size)?.min(bytes.len());
        match obu_type {
            1 => sequence_header = true,
            3 => {
                if position < end {
                    let mut reader = BytesBits::new(&bytes[position..end]);
                    let show_existing = reader.bits(1)?;
                    if show_existing != 0 {
                        kind = Some(false);
                    } else {
                        let frame_type = reader.bits(2)?;
                        kind = Some(frame_type == 0);
                    }
                }
            }
            6 => {
                if position < end && kind.is_none() {
                    let mut reader = BytesBits::new(&bytes[position..end]);
                    let show_existing = reader.bits(1)?;
                    if show_existing == 0 {
                        let frame_type = reader.bits(2)?;
                        kind = Some(frame_type == 0);
                    }
                }
                break;
            }
            2 | 4 | 5 | 7 | 8 | 15 => {}
            _ => {}
        }
        offset = end;
    }
    kind.or(sequence_header.then_some(true))
}

struct BytesBits<'a> {
    bytes: &'a [u8],
    position: usize,
}

impl<'a> BytesBits<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, position: 0 }
    }

    fn bits(&mut self, count: u32) -> Option<u32> {
        let mut value = 0u32;
        for _ in 0..count {
            let byte = *self.bytes.get(self.position >> 3)?;
            let bit = u32::from((byte >> (7 - (self.position & 7))) & 1);
            self.position += 1;
            value = (value << 1) | bit;
        }
        Some(value)
    }
}

fn vp9_keyframe(bytes: &[u8]) -> Option<bool> {
    let mut reader = BytesBits::new(bytes);
    let marker = reader.bits(2)?;
    if marker != 2 {
        return None;
    }
    let profile_low = reader.bits(1)?;
    let profile_high = reader.bits(1)?;
    let profile = (profile_high << 1) | profile_low;
    if profile == 3 {
        let _reserved = reader.bits(1)?;
    }
    let show_existing = reader.bits(1)?;
    if show_existing != 0 {
        return Some(false);
    }
    let frame_type = reader.bits(1)?;
    Some(frame_type == 0)
}

fn bitstream_keyframe(bytes: &[u8]) -> Option<bool> {
    if bytes.is_empty() {
        return None;
    }
    let nals = annex_b_nals(bytes);
    if !nals.is_empty() {
        let mut saw_h264 = false;
        let mut h264_result = None;
        for nal in &nals {
            let header = nal[0];
            if header & 0x80 != 0 {
                continue;
            }
            let nal_type = header & 0x1f;
            if matches!(nal_type, 1..=5 | 7 | 8) && nal_type != 6 {
                saw_h264 = true;
            }
            if let Some(keyframe) = h264_nal_keyframe(nal) {
                h264_result = Some(h264_result.unwrap_or(false) || keyframe);
            }
        }
        if saw_h264 && h264_result.is_some() {
            return h264_result;
        }
        let mut result = None;
        for nal in &nals {
            if let Some(keyframe) = hevc_nal_keyframe(nal) {
                result = Some(result.unwrap_or(false) || keyframe);
            }
        }
        if result.is_some() {
            return result;
        }
    }
    let mut saw_av1 = false;
    for &byte in bytes.iter().take(8) {
        let obu_type = (byte >> 3) & 0x0f;
        if byte & 0x80 == 0 && matches!(obu_type, 1 | 2 | 3 | 4 | 5 | 6 | 7 | 8 | 15) {
            saw_av1 = true;
            break;
        }
    }
    if saw_av1 {
        return av1_keyframe(bytes);
    }
    vp9_keyframe(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn h264_argument(keyframe: bool) -> md::VideoDecodeFrameArgument {
        let mut data = vec![0u8; H264_PICTURE_PARAMETERS_SIZE];
        let flags: u16 = if keyframe { 0x8000 } else { 0 };
        data[6..8].copy_from_slice(&flags.to_le_bytes());
        md::VideoDecodeFrameArgument {
            argument_type: PICTURE_PARAMETERS_ARGUMENT,
            data,
        }
    }

    fn prestate(
        queue: u32,
        decoder: u32,
        keyframes: &[bool],
        content_bytes: usize,
    ) -> md::VideoPrestate {
        let commands = keyframes
            .iter()
            .enumerate()
            .map(|(index, &keyframe)| md::Command::VideoDecodeFrame {
                decoder: ObjectId::from_raw(decoder),
                output: md::VideoDecodeOutputArguments {
                    texture: Some(ObjectId::from_raw(100 + index as u32)),
                    subresource: 0,
                    conversion: md::VideoDecodeConversion::default(),
                    histograms: None,
                },
                input: md::VideoDecodeInputArguments {
                    frame_arguments: vec![h264_argument(keyframe)],
                    reference_frames: Vec::new(),
                    reference_heaps: None,
                    compressed_bitstream: md::VideoDecodeCompressedBitstream {
                        buffer: None,
                        offset: 0,
                        size: 0,
                    },
                    heap: None,
                },
            })
            .collect();
        md::VideoPrestate {
            submission: md::Submission::Execute {
                queue: ObjectId::from_raw(queue),
                batch: None,
                commands,
            },
            contents: vec![md::VideoPrestateContent {
                resource: ObjectId::from_raw(decoder),
                data: vec![0u8; content_bytes],
            }],
        }
    }

    #[test]
    fn keeps_latest_keyframe_chain_per_decoder_and_trims_old_gops() {
        let mut journal = VideoPrestateJournal::new(64, 1 << 20);
        let queue = ObjectId::from_raw(1);
        for keyframe in [true, false, false, false, true, false] {
            journal.push(queue, prestate(1, 7, &[keyframe], 64));
        }
        let entries = journal.drain();
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].contents[0].data.len(), 64);
        assert!(journal.take_warning().is_none());
    }

    #[test]
    fn keeps_independent_chains_for_multiple_decoders() {
        let mut journal = VideoPrestateJournal::new(64, 1 << 20);
        let queue = ObjectId::from_raw(1);
        for (decoder, keyframe) in [
            (7, true),
            (8, true),
            (7, false),
            (8, false),
            (7, true),
            (8, false),
        ] {
            journal.push(queue, prestate(1, decoder, &[keyframe], 64));
        }
        let entries = journal.drain();
        assert_eq!(entries.len(), 4);
        assert!(journal.take_warning().is_none());
    }

    #[test]
    fn reports_budget_truncation_and_broken_chain() {
        let mut journal = VideoPrestateJournal::new(2, 1 << 20);
        let queue = ObjectId::from_raw(1);
        for _ in 0..4 {
            journal.push(queue, prestate(1, 7, &[false], 64));
        }
        let warning = journal.take_warning().expect("budget truncation warns");
        assert!(warning.contains("dropped 2"), "{warning}");
        assert!(warning.contains("budget"), "{warning}");
        let entries = journal.drain();
        assert_eq!(entries.len(), 2);
    }

    #[test]
    fn classifies_h264_picture_parameters_and_annexb_slices() {
        let argument = h264_argument(true);
        assert_eq!(picture_parameter_keyframe(&[argument]), Some(true));
        let argument = h264_argument(false);
        assert_eq!(picture_parameter_keyframe(&[argument]), Some(false));
        let idr = [0u8, 0, 0, 1, 0x65, 0x88, 0x84, 0x21];
        assert_eq!(bitstream_keyframe(&idr), Some(true));
        let p_slice = [0u8, 0, 0, 1, 0x41, 0x9a, 0x02, 0x03];
        assert_eq!(bitstream_keyframe(&p_slice), Some(false));
    }
}
