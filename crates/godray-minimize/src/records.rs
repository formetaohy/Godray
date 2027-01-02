use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::Path;

use godray_core::{GraphicsApi, ObjectId};
use godray_format::{
    Category, ChunkId, ChunkSpool, OwnedSection, RawFile, SectionKind, SpoolTarget, ids,
    write_owned_limited,
};
use godray_model::{
    AnnotationRecord, AnnotationTarget, ContentPartReuse, ContentReuse, ContentSource, ContentStage,
};

use crate::oracle::Error;
use crate::transform::Rewrite;

pub(super) struct Spools {
    pub objects: ChunkSpool,
    pub contents: ChunkSpool,
    pub recordings: ChunkSpool,
    pub frames: ChunkSpool,
}

impl Spools {
    pub fn new(output: &Path) -> Self {
        let target = SpoolTarget::beside(output);
        Self {
            objects: ChunkSpool::new(&target),
            contents: ChunkSpool::new(&target),
            recordings: ChunkSpool::new(&target),
            frames: ChunkSpool::new(&target),
        }
    }

    pub fn finish(
        self,
        output: &Path,
        api: GraphicsApi,
        original: u64,
        recordings_kept: usize,
        recordings_total: usize,
        max_bytes: Option<u64>,
    ) -> Result<Rewrite, Error> {
        let sections = vec![
            OwnedSection {
                kind: SectionKind::Objects,
                spool: self.objects,
            },
            OwnedSection {
                kind: SectionKind::Contents,
                spool: self.contents,
            },
            OwnedSection {
                kind: SectionKind::Recordings,
                spool: self.recordings,
            },
            OwnedSection {
                kind: SectionKind::Frames,
                spool: self.frames,
            },
        ];
        write_owned_limited(output, api, sections, max_bytes)?;
        let written = std::fs::metadata(output)?.len();
        Ok(Rewrite {
            written,
            original,
            recordings_kept,
            recordings_total,
        })
    }
}

pub(super) fn remap_event_stacks(
    first: u32,
    stacks: Vec<u32>,
    event_map: &BTreeMap<u32, u32>,
) -> Option<(u32, Vec<u32>)> {
    let mut entries = Vec::new();
    for (offset, stack) in stacks.into_iter().enumerate() {
        if stack == 0 {
            continue;
        }
        let old = first.checked_add(u32::try_from(offset).ok()?)?;
        if let Some(new) = event_map.get(&old) {
            entries.push((*new, stack));
        }
    }
    entries.sort_by_key(|(event, _)| *event);
    let first = entries.first()?.0;
    let last = entries.last()?.0;
    let length = usize::try_from(last.checked_sub(first)?.checked_add(1)?).ok()?;
    let mut remapped = vec![0u32; length];
    for (event, stack) in entries {
        remapped[usize::try_from(event - first).ok()?] = stack;
    }
    Some((first, remapped))
}

pub(super) fn remap_annotation(
    payload: Vec<u8>,
    frame: u32,
    event_map: &BTreeMap<u32, u32>,
) -> Result<Option<(ChunkId, Category, Vec<u8>)>, Error> {
    let mut record = AnnotationRecord::decode(&payload)?;
    match &mut record {
        AnnotationRecord::Bookmark { target, .. } | AnnotationRecord::Note { target, .. } => {
            match target {
                AnnotationTarget::Capture | AnnotationTarget::Object(_) => {}
                AnnotationTarget::Frame(target_frame) => {
                    if *target_frame != frame {
                        return Ok(None);
                    }
                }
                AnnotationTarget::Event {
                    frame: target_frame,
                    event,
                } => {
                    if *target_frame != frame {
                        return Ok(None);
                    }
                    let Some(mapped) = event_map.get(event) else {
                        return Ok(None);
                    };
                    *event = *mapped;
                }
            }
        }
        AnnotationRecord::Rename { .. } => {}
    }
    let payload = record.encode()?;
    Ok(Some((ids::ANNOTATION, Category::Metadata, payload)))
}

pub(super) enum Transform {
    Verbatim,
    Drop,
    Replace(ChunkId, Category, Vec<u8>),
}

impl From<Option<(ChunkId, Category, Vec<u8>)>> for Transform {
    fn from(value: Option<(ChunkId, Category, Vec<u8>)>) -> Self {
        match value {
            Some((id, category, payload)) => Self::Replace(id, category, payload),
            None => Self::Drop,
        }
    }
}

fn copy_fragments(
    source: &mut RawFile,
    spool: &mut ChunkSpool,
    chunks: &[godray_format::RawChunk],
    start: usize,
    consumed: usize,
) -> Result<(), Error> {
    for offset in 0..consumed {
        let part = &chunks[start + offset];
        let bytes = source.read_range(part.offset, part.end() - part.offset)?;
        spool.append_verbatim(part, &bytes)?;
    }
    Ok(())
}

fn emit_transform(
    source: &mut RawFile,
    spool: &mut ChunkSpool,
    chunks: &[godray_format::RawChunk],
    index: usize,
    consumed: usize,
    raw: Option<Vec<u8>>,
    action: Transform,
) -> Result<(), Error> {
    match action {
        Transform::Verbatim => {
            if let Some(raw) = raw {
                spool.append_verbatim(&chunks[index], &raw)?;
            } else {
                copy_fragments(source, spool, chunks, index, consumed)?;
            }
        }
        Transform::Drop => {}
        Transform::Replace(id, category, payload) => spool.push(id, category, &payload)?,
    }
    Ok(())
}

fn read_chunk_payload(
    source: &mut RawFile,
    chunk: &godray_format::RawChunk,
) -> Result<(Vec<u8>, Vec<u8>), Error> {
    let raw = source.read_range(chunk.offset, chunk.end() - chunk.offset)?;
    let stored = raw[godray_format::CHUNK_HEADER_LEN..].to_vec();
    let payload = godray_format::reader::decode_payload(&chunk.header(), stored)?;
    Ok((raw, payload))
}

pub(super) fn transform_section<F>(
    source: &mut RawFile,
    kind: SectionKind,
    spool: &mut ChunkSpool,
    mut transform: F,
) -> Result<(), Error>
where
    F: FnMut(ChunkId, Vec<u8>) -> Result<Transform, Error>,
{
    let Some(section) = source.directory.find(kind) else {
        return Ok(());
    };
    let chunks = source.scan(section)?;
    let mut index = 0usize;
    while index < chunks.len() {
        let chunk = &chunks[index];
        if !chunk.fragmented {
            let (raw, payload) = read_chunk_payload(source, chunk)?;
            let action = transform(chunk.id, payload)?;
            emit_transform(source, spool, &chunks, index, 1, Some(raw), action)?;
            index += 1;
            continue;
        }
        let (payload, consumed) = source.assembled_payload(&chunks, index)?;
        let action = transform(chunk.id, payload)?;
        emit_transform(source, spool, &chunks, index, consumed, None, action)?;
        index += consumed;
    }
    Ok(())
}

pub(super) fn transform_section_selective<F, G>(
    source: &mut RawFile,
    kind: SectionKind,
    spool: &mut ChunkSpool,
    mut selected: F,
    mut transform: G,
) -> Result<(), Error>
where
    F: FnMut(ChunkId) -> bool,
    G: FnMut(ChunkId, Vec<u8>) -> Result<Transform, Error>,
{
    let Some(section) = source.directory.find(kind) else {
        return Ok(());
    };
    let chunks = source.scan(section)?;
    let mut index = 0usize;
    const VERBATIM_BATCH_BYTES: u64 = 4 << 20;
    while index < chunks.len() {
        let chunk = &chunks[index];
        if !chunk.fragmented && !selected(chunk.id) {
            let start = index;
            let offset = chunk.offset;
            let mut end = index + 1;
            while end < chunks.len() {
                let next = &chunks[end];
                if next.fragmented
                    || selected(next.id)
                    || next.end() - offset > VERBATIM_BATCH_BYTES
                {
                    break;
                }
                end += 1;
            }
            let length = chunks[end - 1].end() - offset;
            let bytes = source.read_range(offset, length)?;
            let mut cursor = 0usize;
            for chunk in &chunks[start..end] {
                let size = usize::try_from(chunk.end() - chunk.offset).map_err(|_| {
                    Error::Model(godray_model::Error::Binary(
                        godray_core::binary::Error::LengthOverflow(usize::MAX),
                    ))
                })?;
                spool.append_verbatim(chunk, &bytes[cursor..cursor + size])?;
                cursor += size;
            }
            index = end;
            continue;
        }
        if !chunk.fragmented {
            let (raw, payload) = read_chunk_payload(source, chunk)?;
            let action = transform(chunk.id, payload)?;
            emit_transform(source, spool, &chunks, index, 1, Some(raw), action)?;
            index += 1;
            continue;
        }
        let (payload, consumed) = source.assembled_payload(&chunks, index)?;
        let action = transform(chunk.id, payload)?;
        emit_transform(source, spool, &chunks, index, consumed, None, action)?;
        index += consumed;
    }
    Ok(())
}

fn content_block_keys(id: ChunkId, payload: &[u8]) -> Result<Vec<[u8; 16]>, Error> {
    let mut reader = godray_core::binary::Reader::new(payload);
    if matches!(id, ids::D3D_CONTENT_BLOCKS | ids::D3D11_CONTENT_BLOCKS) {
        reader.u32()?;
        reader.u8()?;
        reader.u32()?;
        let data_len = reader.u64()?;
        return Ok(godray_format::content::decode_keys(&mut reader, data_len)?);
    }
    if matches!(
        id,
        ids::D3D_CONTENT_PART_BLOCKS | ids::D3D11_CONTENT_PART_BLOCKS
    ) {
        reader.u32()?;
        reader.u8()?;
        reader.u32()?;
        reader.u64()?;
        reader.u64()?;
        let data_len = reader.u64()?;
        return Ok(godray_format::content::decode_keys(&mut reader, data_len)?);
    }
    Ok(Vec::new())
}

pub(super) fn kept_content_keys(
    source: &mut RawFile,
    frame: u32,
    live: Option<&BTreeSet<ObjectId>>,
) -> Result<BTreeSet<(u32, ObjectId, ContentStage)>, Error> {
    let mut kept = BTreeSet::new();
    let mut reuses: BTreeMap<(u32, ObjectId, ContentStage), Vec<ContentSource>> = BTreeMap::new();
    let Some(section) = source.directory.find(SectionKind::Contents) else {
        return Ok(kept);
    };
    let chunks = source.scan(section)?;
    let mut index = 0usize;
    while index < chunks.len() {
        let chunk = &chunks[index];
        if chunk.id == ids::DEDUP_INDEX {
            index += 1;
            continue;
        }
        if chunk.id == ids::DEDUP_BLOCK {
            index += 1;
            continue;
        }
        let (payload, consumed) = source.assembled_payload(&chunks, index)?;
        if chunk.id == ids::CONTENT_REUSE {
            let reuse = ContentReuse::decode(&mut godray_core::binary::Reader::new(&payload))?;
            let key = (reuse.frame, reuse.resource, reuse.stage);
            if reuse.frame == frame && live.is_none_or(|live| live.contains(&reuse.resource)) {
                kept.insert(key);
            }
            reuses.entry(key).or_default().push(reuse.source);
        } else if chunk.id == ids::CONTENT_PART_REUSE {
            let reuse = ContentPartReuse::decode(&mut godray_core::binary::Reader::new(&payload))?;
            let key = (reuse.frame, reuse.resource, reuse.stage);
            if reuse.frame == frame && live.is_none_or(|live| live.contains(&reuse.resource)) {
                kept.insert(key);
            }
            reuses.entry(key).or_default().push(reuse.source);
        } else if matches!(
            chunk.id,
            ids::D3D_CONTENT_SPARSE | ids::D3D_CONTENT_SPARSE_TEXTURE
        ) {
            let mut reader = godray_core::binary::Reader::new(&payload);
            let candidate = reader.u32()?;
            let stage = ContentStage::decode(&mut reader)?;
            let resource = ObjectId::from_raw(reader.u32()?);
            if candidate == frame && live.is_none_or(|live| live.contains(&resource)) {
                kept.insert((candidate, resource, stage));
            }
        } else if matches!(
            chunk.id,
            ids::D3D_CONTENT_BLOCKS
                | ids::D3D11_CONTENT_BLOCKS
                | ids::D3D_CONTENT_PART_BLOCKS
                | ids::D3D11_CONTENT_PART_BLOCKS
        ) {
            let mut reader = godray_core::binary::Reader::new(&payload);
            let candidate = reader.u32()?;
            let stage = ContentStage::decode(&mut reader)?;
            let resource = ObjectId::from_raw(reader.u32()?);
            if candidate == frame && live.is_none_or(|live| live.contains(&resource)) {
                kept.insert((candidate, resource, stage));
            }
        }
        index += consumed;
    }
    let mut pending: Vec<(u32, ObjectId, ContentStage)> = kept.iter().copied().collect();
    while let Some(key) = pending.pop() {
        if let Some(sources) = reuses.get(&key) {
            for source in sources {
                let next = (source.frame, key.1, source.stage);
                if kept.insert(next) {
                    pending.push(next);
                }
            }
        }
    }
    Ok(kept)
}

pub(super) fn transform_contents_section<F>(
    source: &mut RawFile,
    spool: &mut ChunkSpool,
    mut transform: F,
) -> Result<(), Error>
where
    F: FnMut(ChunkId, Vec<u8>) -> Result<Transform, Error>,
{
    let Some(section) = source.directory.find(SectionKind::Contents) else {
        return Ok(());
    };
    let chunks = source.scan(section)?;
    let mut index = 0usize;
    let mut dedup_blocks: Vec<(usize, [u8; 16])> = Vec::new();
    let mut needed_keys: HashSet<[u8; 16]> = HashSet::new();
    while index < chunks.len() {
        let chunk = &chunks[index];
        if chunk.id == ids::DEDUP_INDEX {
            index += 1;
            continue;
        }
        if chunk.id == ids::DEDUP_BLOCK {
            let key_bytes = source.read_range(
                chunk
                    .offset
                    .saturating_add(godray_format::CHUNK_HEADER_LEN as u64),
                godray_format::content::DEDUP_KEY_BYTES as u64,
            )?;
            let key: [u8; 16] = key_bytes.as_slice().try_into().map_err(|_| {
                Error::Model(godray_model::Error::Binary(
                    godray_core::binary::Error::LengthOverflow(key_bytes.len()),
                ))
            })?;
            dedup_blocks.push((index, key));
            index += 1;
            continue;
        }
        if !chunk.fragmented {
            let (raw, payload) = read_chunk_payload(source, chunk)?;
            let keys = content_block_keys(chunk.id, &payload)?;
            let action = transform(chunk.id, payload)?;
            match &action {
                Transform::Verbatim => needed_keys.extend(keys),
                Transform::Replace(id, _, payload) => {
                    needed_keys.extend(content_block_keys(*id, payload)?);
                }
                Transform::Drop => {}
            }
            emit_transform(source, spool, &chunks, index, 1, Some(raw), action)?;
            index += 1;
            continue;
        }
        let (payload, consumed) = source.assembled_payload(&chunks, index)?;
        let keys = content_block_keys(chunk.id, &payload)?;
        let action = transform(chunk.id, payload)?;
        match &action {
            Transform::Verbatim => needed_keys.extend(keys),
            Transform::Replace(id, _, payload) => {
                needed_keys.extend(content_block_keys(*id, payload)?);
            }
            Transform::Drop => {}
        }
        emit_transform(source, spool, &chunks, index, consumed, None, action)?;
        index += consumed;
    }
    for (position, key) in dedup_blocks {
        if needed_keys.contains(&key) {
            let chunk = &chunks[position];
            let bytes = source.read_range(chunk.offset, chunk.end() - chunk.offset)?;
            spool.append_verbatim(chunk, &bytes)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn payload(record: &AnnotationRecord) -> Vec<u8> {
        record.encode().unwrap()
    }

    fn remap(record: &AnnotationRecord, frame: u32) -> Option<AnnotationRecord> {
        let events = BTreeMap::from([(10, 4)]);
        let result = remap_annotation(payload(record), frame, &events).expect("annotation remaps");
        result.map(|(_, _, bytes)| AnnotationRecord::decode(&bytes).unwrap())
    }

    #[test]
    fn annotations_remap_kept_events_and_drop_other_frames_and_events() {
        let event = AnnotationRecord::Note {
            target: AnnotationTarget::Event {
                frame: 7,
                event: 10,
            },
            note: "draw".to_owned(),
        };
        assert_eq!(
            remap(&event, 7),
            Some(AnnotationRecord::Note {
                target: AnnotationTarget::Event { frame: 7, event: 4 },
                note: "draw".to_owned(),
            })
        );
        let dropped_event = AnnotationRecord::Bookmark {
            target: AnnotationTarget::Event {
                frame: 7,
                event: 11,
            },
            bookmarked: true,
        };
        assert_eq!(remap(&dropped_event, 7), None);
        let other_frame = AnnotationRecord::Bookmark {
            target: AnnotationTarget::Frame(6),
            bookmarked: true,
        };
        assert_eq!(remap(&other_frame, 7), None);
        let capture = AnnotationRecord::Note {
            target: AnnotationTarget::Capture,
            note: "capture".to_owned(),
        };
        assert_eq!(remap(&capture, 7), Some(capture));
        let rename = AnnotationRecord::Rename {
            object: ObjectId::from_raw(3),
            name: "renamed".to_owned(),
        };
        assert_eq!(remap(&rename, 7), Some(rename));
    }
}
