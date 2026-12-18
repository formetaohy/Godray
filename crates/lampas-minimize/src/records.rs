use std::collections::BTreeMap;
use std::path::Path;

use lampas_core::GraphicsApi;
use lampas_format::{
    Category, ChunkId, ChunkSpool, OwnedSection, RawFile, SectionKind, SpoolTarget,
    write_owned_limited,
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
        let written = write_owned_limited(output, api, sections, max_bytes)?;
        Ok(Rewrite {
            written: written.stats.stored_bytes,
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

pub(super) fn transform_section<F>(
    source: &mut RawFile,
    kind: SectionKind,
    spool: &mut ChunkSpool,
    mut transform: F,
) -> Result<(), Error>
where
    F: FnMut(ChunkId, Vec<u8>) -> Result<Option<(ChunkId, Category, Vec<u8>)>, Error>,
{
    let Some(section) = source.directory.find(kind) else {
        return Ok(());
    };
    let chunks = source.scan(section)?;
    let mut index = 0usize;
    while index < chunks.len() {
        let chunk = &chunks[index];
        let (payload, consumed) = source.assembled_payload(&chunks, index)?;
        if let Some((id, category, payload)) = transform(chunk.id, payload)? {
            spool.push(id, category, &payload)?;
        }
        index += consumed;
    }
    Ok(())
}
