use std::collections::BTreeSet;
use std::path::Path;

use godray_core::ObjectId;
use godray_format::{
    Category, ChunkSpool, OwnedSection, RawChunk, RawFile, SectionKind, SpoolTarget, ids,
    write_owned_limited,
};
use godray_model::Record;

use crate::backend::Plan;
use crate::oracle::Error;
use crate::scan::{CapturePlan, Selection};
use crate::splice::{BlockWriter, ordinal_remap, splice_block};

pub struct Rewrite {
    pub written: u64,
    pub original: u64,
    pub recordings_kept: usize,
    pub recordings_total: usize,
}

pub fn rewrite<P: Plan + ?Sized>(
    input: &Path,
    output: &Path,
    plan: &P,
    selection: &Selection,
    prune_dead: bool,
    max_bytes: Option<u64>,
) -> Result<Rewrite, Error> {
    plan.rewrite(input, output, selection, prune_dead, max_bytes, false)
}

pub(crate) fn rewrite_capture(
    input: &Path,
    output: &Path,
    plan: &CapturePlan,
    selection: &Selection,
    prune_dead: bool,
    max_bytes: Option<u64>,
) -> Result<Rewrite, Error> {
    let recordings_kept = plan.kept_recordings(&selection.roots);
    let live = prune_dead.then(|| plan.live_resources(selection));
    let mut source = RawFile::open(input)?;
    let original = source.file_len;
    let api = source.api;
    let target = SpoolTarget::beside(output);
    let mut objects = ChunkSpool::new(&target);
    let mut contents = ChunkSpool::new(&target);
    let mut recordings = ChunkSpool::new(&target);
    let mut frames = ChunkSpool::new(&target);

    copy_verbatim(&mut source, SectionKind::Objects, &mut objects)?;
    copy_contents(&mut source, &mut contents, plan.frame, live.as_ref())?;
    copy_frames(&mut source, &mut frames, plan, selection, &recordings_kept)?;
    let count = copy_recordings(
        &mut source,
        &mut recordings,
        plan,
        selection,
        &recordings_kept,
    )?;

    let sections = vec![
        OwnedSection {
            kind: SectionKind::Objects,
            spool: objects,
        },
        OwnedSection {
            kind: SectionKind::Contents,
            spool: contents,
        },
        OwnedSection {
            kind: SectionKind::Recordings,
            spool: recordings,
        },
        OwnedSection {
            kind: SectionKind::Frames,
            spool: frames,
        },
    ];
    write_owned_limited(output, api, sections, max_bytes)?;
    let written = std::fs::metadata(output)?.len();
    Ok(Rewrite {
        written,
        original,
        recordings_kept: count.0,
        recordings_total: count.1,
    })
}

fn copy_runs(
    source: &mut RawFile,
    spool: &mut ChunkSpool,
    chunks: &[RawChunk],
    copy: &[bool],
) -> Result<(), Error> {
    const BATCH_BYTES: u64 = 4 << 20;
    let mut index = 0usize;
    while index < chunks.len() {
        if !copy.get(index).copied().unwrap_or(false) {
            index += 1;
            continue;
        }
        let start = index;
        let offset = chunks[index].offset;
        let mut end = index + 1;
        while end < chunks.len()
            && copy.get(end).copied().unwrap_or(false)
            && chunks[end].offset == chunks[end - 1].end()
            && chunks[end].end() - offset <= BATCH_BYTES
        {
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
    }
    Ok(())
}

fn copy_verbatim(
    source: &mut RawFile,
    kind: SectionKind,
    spool: &mut ChunkSpool,
) -> Result<(), Error> {
    let Some(section) = source.directory.find(kind) else {
        return Ok(());
    };
    let chunks = source.scan(section)?;
    let copy: Vec<bool> = chunks
        .iter()
        .map(|chunk| !(kind == SectionKind::Objects && chunk.id == ids::CONTENT_STATS))
        .collect();
    copy_runs(source, spool, &chunks, &copy)
}

fn decoded_record(source: &mut RawFile, chunk: &RawChunk) -> Result<Option<Record>, Error> {
    if chunk.fragmented {
        return Ok(None);
    }
    let data = source.chunk_payload(chunk)?;
    let record = Record::decode(chunk.id, &data)?;
    Ok(Some(record))
}

fn copy_chunk(source: &mut RawFile, spool: &mut ChunkSpool, chunk: &RawChunk) -> Result<(), Error> {
    let bytes = source.read_range(chunk.offset, chunk.end() - chunk.offset)?;
    spool.append_verbatim(chunk, &bytes)?;
    Ok(())
}

fn copy_contents(
    source: &mut RawFile,
    spool: &mut ChunkSpool,
    frame: u32,
    live: Option<&BTreeSet<ObjectId>>,
) -> Result<(), Error> {
    let Some(section) = source.directory.find(SectionKind::Contents) else {
        return Ok(());
    };
    let chunks = source.scan(section)?;
    let mut keeps: Vec<bool> = Vec::with_capacity(chunks.len());
    let mut keep_current = true;
    let mut needed_keys: std::collections::HashSet<[u8; 16]> = std::collections::HashSet::new();
    let mut header_position: Option<usize> = None;
    let mut header_stage = godray_model::ContentStage::End;
    let mut layout_headers: std::collections::BTreeSet<usize> = std::collections::BTreeSet::new();
    let mut layout_manifests: std::collections::BTreeMap<usize, Vec<u8>> =
        std::collections::BTreeMap::new();
    let mut index = 0usize;
    while index < chunks.len() {
        let chunk = &chunks[index];
        let mut consumed = 1usize;
        let keep = match chunk.id {
            ids::CONTENT_HEADER => {
                header_position = Some(index);
                keep_current = match decoded_record(source, chunk)? {
                    Some(Record::ContentHeader {
                        resource,
                        frame: snapshot_frame,
                        stage,
                    }) => {
                        header_stage = stage;
                        snapshot_frame == frame && live.is_none_or(|live| live.contains(&resource))
                    }
                    _ => true,
                };
                keep_current
            }
            ids::CONTENT | ids::CONTENT_SUMMARY => keep_current,
            _ => true,
        };
        if chunk.id == ids::CONTENT {
            let (payload, used) = source.assembled_payload(&chunks, index)?;
            consumed = used;
            if keep {
                for step in godray_model::vulkan::manifest::parse_manifest(&payload)? {
                    if let godray_model::vulkan::manifest::ManifestStep::Blocks { keys, .. } = step
                    {
                        needed_keys.extend(keys);
                    }
                }
            } else if header_stage == godray_model::ContentStage::Start
                && let Some(stripped) = layout_only_image_manifest(&payload)
            {
                if let Some(position) = header_position {
                    layout_headers.insert(position);
                }
                layout_manifests.insert(index, stripped);
            }
        }
        for offset in 0..consumed {
            if index + offset < keeps.len() {
                keeps[index + offset] = keep;
            } else {
                keeps.push(keep);
            }
        }
        index += consumed;
    }
    let mut copied_keys: std::collections::HashSet<[u8; 16]> = std::collections::HashSet::new();
    let mut copy = vec![false; chunks.len()];
    for position in &layout_headers {
        if let Some(flag) = copy.get_mut(*position) {
            *flag = true;
        }
    }
    for (position, chunk) in chunks.iter().enumerate() {
        if layout_manifests.contains_key(&position) {
            continue;
        }
        let keep = keeps.get(position).copied().unwrap_or(true);
        match chunk.id {
            ids::DEDUP_INDEX => {}
            ids::DEDUP_BLOCK => {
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
                if needed_keys.contains(&key) && copied_keys.insert(key) {
                    copy[position] = true;
                }
            }
            _ => {
                if keep {
                    copy[position] = true;
                }
            }
        }
    }
    let mut cursor = 0usize;
    for (position, payload) in layout_manifests {
        copy_runs(
            source,
            spool,
            &chunks[cursor..position],
            &copy[cursor..position],
        )?;
        let chunk = &chunks[position];
        spool.push(chunk.id, chunk.category, &payload)?;
        cursor = position + 1;
    }
    copy_runs(source, spool, &chunks[cursor..], &copy[cursor..])
}

fn layout_only_image_manifest(payload: &[u8]) -> Option<Vec<u8>> {
    use godray_model::vulkan::manifest::{ManifestStep, parse_manifest};
    let steps = parse_manifest(payload).ok()?;
    let Some(ManifestStep::Bytes {
        start: prefix_start,
        len: prefix_len,
    }) = steps.first()
    else {
        return None;
    };
    let prefix = &payload[*prefix_start..*prefix_start + *prefix_len];
    let mut reader = godray_core::binary::Reader::new(prefix);
    godray_model::ContentStage::decode(&mut reader).ok()?;
    let layouts = reader.count().ok()?;
    if layouts == 0 {
        return None;
    }
    let tag = *payload.get(prefix.len())?;
    if tag != 1 {
        return None;
    }
    let Some(ManifestStep::Bytes {
        start: header_start,
        len: header_len,
    }) = steps.get(1)
    else {
        return None;
    };
    if *header_start != prefix.len() || *header_len < 4 {
        return None;
    }
    let header = &payload[*header_start..*header_start + *header_len];
    let mut stripped = Vec::with_capacity(prefix.len() + header.len());
    stripped.extend_from_slice(prefix);
    stripped.extend_from_slice(header);
    let length = stripped.len();
    stripped[length - 4..].copy_from_slice(&0u32.to_le_bytes());
    Some(stripped)
}

fn copy_frames(
    source: &mut RawFile,
    spool: &mut ChunkSpool,
    plan: &CapturePlan,
    selection: &Selection,
    recordings_kept: &BTreeSet<u32>,
) -> Result<(), Error> {
    let Some(section) = source.directory.find(SectionKind::Frames) else {
        return Ok(());
    };
    for chunk in source.scan(section)? {
        if chunk.fragmented {
            copy_chunk(source, spool, &chunk)?;
            continue;
        }
        let record = decoded_record(source, &chunk)?;
        match record {
            Some(Record::FrameBegin(index)) | Some(Record::FrameEnd(index)) => {
                if index == plan.frame {
                    copy_chunk(source, spool, &chunk)?;
                }
            }
            Some(Record::FrameSemaphores { frame, .. })
            | Some(Record::FrameTimeline { frame, .. }) => {
                if frame == plan.frame {
                    copy_chunk(source, spool, &chunk)?;
                }
            }
            Some(Record::Submit(mut submission)) => {
                if plan.frame_sequences.contains(&submission.sequence) {
                    submission
                        .command_buffers
                        .retain(|recording| recordings_kept.contains(&recording.recording));
                    let payload = Record::Submit(submission)
                        .encode()
                        .expect("godray minimize record encoding must succeed");
                    spool.push(ids::SUBMIT, Category::Metadata, &payload)?;
                }
            }
            Some(Record::Acquire(operation)) => {
                if plan.frame_sequences.contains(&operation.sequence) {
                    copy_chunk(source, spool, &chunk)?;
                }
            }
            Some(Record::Present(operation)) => {
                if plan.frame_sequences.contains(&operation.sequence) {
                    copy_chunk(source, spool, &chunk)?;
                }
            }
            Some(Record::HostEvent(operation)) => {
                if plan.frame_sequences.contains(&operation.sequence) {
                    copy_chunk(source, spool, &chunk)?;
                }
            }
            Some(Record::HostImage(operation)) => {
                if plan.frame_sequences.contains(&operation.sequence) {
                    copy_chunk(source, spool, &chunk)?;
                }
            }
            Some(Record::HostWrite(operation)) => {
                if plan.frame_sequences.contains(&operation.sequence) {
                    copy_chunk(source, spool, &chunk)?;
                }
            }
            Some(Record::QueryPoolReset(operation)) => {
                if plan.frame_sequences.contains(&operation.sequence) {
                    copy_chunk(source, spool, &chunk)?;
                }
            }
            Some(Record::SparseBind(operation)) => {
                if plan.frame_sequences.contains(&operation.sequence) {
                    copy_chunk(source, spool, &chunk)?;
                }
            }
            Some(Record::Indirect2Layout {
                recording,
                command,
                dispatch,
            }) => {
                if !recordings_kept.contains(&recording) {
                    continue;
                }
                let total = action_ordinals(plan, recording);
                let kept: BTreeSet<u32> = total
                    .iter()
                    .copied()
                    .filter(|ordinal| selection.actions.contains(&(recording, *ordinal)))
                    .collect();
                if let Some(remapped) = ordinal_remap(&total, &kept, command) {
                    let payload = Record::Indirect2Layout {
                        recording,
                        command: remapped,
                        dispatch,
                    }
                    .encode()
                    .expect("godray minimize record encoding must succeed");
                    spool.push(ids::INDIRECT2_LAYOUT, Category::Metadata, &payload)?;
                }
            }
            Some(Record::IndirectAccelerationLayout {
                recording,
                command,
                layout,
            }) => {
                if !recordings_kept.contains(&recording) {
                    continue;
                }
                let total = action_ordinals(plan, recording);
                let kept: BTreeSet<u32> = total
                    .iter()
                    .copied()
                    .filter(|ordinal| selection.actions.contains(&(recording, *ordinal)))
                    .collect();
                if let Some(remapped) = ordinal_remap(&total, &kept, command) {
                    let payload = Record::IndirectAccelerationLayout {
                        recording,
                        command: remapped,
                        layout,
                    }
                    .encode()
                    .expect("godray minimize record encoding must succeed");
                    spool.push(
                        ids::INDIRECT_ACCELERATION_LAYOUT,
                        Category::Metadata,
                        &payload,
                    )?;
                }
            }
            _ => copy_chunk(source, spool, &chunk)?,
        }
    }
    Ok(())
}

fn action_ordinals(plan: &CapturePlan, recording: u32) -> BTreeSet<u32> {
    plan.units
        .iter()
        .filter(|unit| unit.key.0 == recording)
        .map(|unit| unit.key.1)
        .collect()
}

fn copy_recordings(
    source: &mut RawFile,
    spool: &mut ChunkSpool,
    plan: &CapturePlan,
    selection: &Selection,
    recordings_kept: &BTreeSet<u32>,
) -> Result<(usize, usize), Error> {
    let Some(section) = source.directory.find(SectionKind::Recordings) else {
        return Ok((0, 0));
    };
    let chunks = source.scan(section)?;
    let mut runs: Vec<godray_model::CommandRun> = Vec::new();
    let mut index_chunk = None;
    for (position, chunk) in chunks.iter().enumerate() {
        if chunk.id == ids::COMMAND_INDEX {
            let (payload, _) = source.assembled_payload(&chunks, position)?;
            if let Record::CommandIndex { runs: indexed } = Record::decode(chunk.id, &payload)? {
                runs = indexed;
                index_chunk = Some(chunk);
            }
        }
    }
    if index_chunk.is_none() && !chunks.is_empty() {
        return Err(Error::MissingCommandIndex);
    }
    let total = runs.len();
    let section_base = section.offset;
    let mut indexed: Vec<(u32, u64, u64, u32)> = Vec::new();
    for (index, run) in runs.iter().enumerate() {
        if !recordings_kept.contains(&run.recording) {
            continue;
        }
        let start = section_base.checked_add(run.offset).ok_or(
            godray_format::Error::OffsetBeyondSection {
                section: "recordings",
                offset: run.offset,
                end: section.end(),
            },
        )?;
        let end = if index + 1 < runs.len() {
            let next = runs[index + 1].offset;
            section_base
                .checked_add(next)
                .ok_or(godray_format::Error::OffsetBeyondSection {
                    section: "recordings",
                    offset: next,
                    end: section.end(),
                })?
        } else {
            index_chunk
                .map(|chunk| chunk.offset)
                .unwrap_or(section.end())
        };
        if start < section.offset || start > end || end > section.end() {
            return Err(godray_format::Error::OffsetBeyondSection {
                section: "recordings",
                offset: start,
                end: section.end(),
            }
            .into());
        }
        indexed.push((run.recording, start, end, run.commands));
    }
    let mut boundaries: Vec<(u64, &RawChunk)> = chunks
        .iter()
        .filter(|chunk| chunk.id != ids::COMMAND_INDEX)
        .map(|chunk| (chunk.offset, chunk))
        .collect();
    boundaries.sort_by_key(|(offset, _)| *offset);
    let mut new_runs = Vec::with_capacity(indexed.len());
    for (recording, start, end, _commands) in &indexed {
        let offset = spool.len();
        let total_actions = action_ordinals(plan, *recording);
        let deletions: BTreeSet<u32> = total_actions
            .iter()
            .copied()
            .filter(|ordinal| !selection.actions.contains(&(*recording, *ordinal)))
            .collect();
        if deletions.is_empty() {
            for (_, chunk) in boundaries
                .iter()
                .filter(|(position, _)| *position >= *start && *position < *end)
            {
                copy_chunk(source, spool, chunk)?;
            }
            new_runs.push(godray_model::CommandRun {
                recording: *recording,
                offset,
                commands: *_commands,
            });
            continue;
        }
        let mut writer = BlockWriter::new(*recording);
        let mut fragments: Vec<u8> = Vec::new();
        let mut base = 0u32;
        for (_, chunk) in boundaries
            .iter()
            .filter(|(position, _)| *position >= *start && *position < *end)
        {
            match chunk.id {
                id if id == ids::COMMAND_BUFFER => {
                    copy_chunk(source, spool, chunk)?;
                }
                id if id == ids::COMMAND => {
                    let payload = source.chunk_payload(chunk)?;
                    fragments.extend_from_slice(&payload);
                    if !chunk.fragmented || chunk.last {
                        let payload = std::mem::take(&mut fragments);
                        base = base.saturating_add(splice_block(
                            &payload,
                            spool,
                            *recording,
                            base,
                            &deletions,
                            &mut writer,
                        )?);
                    }
                }
                _ => copy_chunk(source, spool, chunk)?,
            }
        }
        writer.seal(spool)?;
        new_runs.push(godray_model::CommandRun {
            recording: *recording,
            offset,
            commands: writer.commands,
        });
    }
    let payload = Record::CommandIndex { runs: new_runs }
        .encode()
        .expect("godray minimize record encoding must succeed");
    spool.push(ids::COMMAND_INDEX, Category::Command, &payload)?;
    Ok((indexed.len(), total))
}
