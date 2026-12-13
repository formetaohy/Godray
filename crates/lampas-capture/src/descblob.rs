use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::{OnceLock, RwLock};

use lampas_core::ObjectId;
use lampas_model::vulkan::{DescriptorContent, DescriptorKind};

use crate::state::{self, DescriptorWrite, DescriptorWriteTable};

const MAX_FIELD_SCAN: u64 = 64;
const MAX_PROBE_BYTES: u64 = 4 * 1024 * 1024;
const FINGERPRINT_WORDS: usize = 3;
type FingerprintKey = [u64; FINGERPRINT_WORDS * 2];

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum FieldRole {
    Address,
    Range,
    Format,
}

#[derive(Clone, Copy, Debug)]
struct Field {
    offset: u64,
    role: FieldRole,
    width: u64,
}

#[derive(Default)]
struct KindLayout {
    fields: BTreeMap<(u64, FieldRole), u64>,
    conflicts: BTreeSet<(u64, FieldRole)>,
}

impl KindLayout {
    fn observe(&mut self, observations: &[(u64, FieldRole, u64)]) {
        for &(offset, role, width) in observations {
            if self.conflicts.iter().any(|(known, _)| *known == offset) {
                continue;
            }
            let key = (offset, role);
            if let Some(existing) = self.fields.get(&key).copied() {
                if existing != width {
                    self.fields.remove(&key);
                    self.conflicts.insert(key);
                }
                continue;
            }
            if let Some(other_role) = self.fields.keys().find_map(|(other, other_role)| {
                (*other == offset && *other_role != role).then_some(*other_role)
            }) {
                let other_key = (offset, other_role);
                self.fields.remove(&other_key);
                self.conflicts.insert(other_key);
                self.conflicts.insert(key);
                continue;
            }
            self.fields.insert(key, width);
        }
    }

    fn fields(&self) -> Vec<Field> {
        self.fields
            .iter()
            .filter(|((offset, _), _)| !self.conflicts.iter().any(|(known, _)| known == offset))
            .map(|((offset, role), width)| Field {
                offset: *offset,
                role: *role,
                width: *width,
            })
            .collect()
    }
}

fn layouts() -> &'static RwLock<BTreeMap<u8, KindLayout>> {
    static LAYOUTS: OnceLock<RwLock<BTreeMap<u8, KindLayout>>> = OnceLock::new();
    LAYOUTS.get_or_init(|| RwLock::new(BTreeMap::new()))
}

fn read_u64(bytes: &[u8], offset: u64) -> Option<u64> {
    let start = usize::try_from(offset).ok()?;
    let end = start.checked_add(8)?;
    let slice = bytes.get(start..end)?;
    Some(u64::from_le_bytes(slice.try_into().ok()?))
}

fn read_u32(bytes: &[u8], offset: u64) -> Option<u32> {
    let start = usize::try_from(offset).ok()?;
    let end = start.checked_add(4)?;
    let slice = bytes.get(start..end)?;
    Some(u32::from_le_bytes(slice.try_into().ok()?))
}

fn fingerprint(bytes: &[u8]) -> Option<([u64; FINGERPRINT_WORDS], FingerprintKey)> {
    let mut words: Vec<(u64, u64)> = Vec::new();
    let mut offset = 0usize;
    while offset + 8 <= bytes.len() {
        let value = u64::from_le_bytes(
            bytes[offset..offset + 8]
                .try_into()
                .expect("an eight byte word is present"),
        );
        if value != 0 {
            words.push((offset as u64, value));
        }
        offset += 8;
    }
    if words.is_empty() {
        return None;
    }
    let picks: [usize; FINGERPRINT_WORDS] = match words.len() {
        1 => [0, usize::MAX, usize::MAX],
        2 => [0, 1, usize::MAX],
        count => [0, count / 2, count - 1],
    };
    let mut offsets = [0u64; FINGERPRINT_WORDS];
    let mut key = [0u64; FINGERPRINT_WORDS * 2];
    for (slot, pick) in picks.into_iter().enumerate() {
        if pick == usize::MAX {
            break;
        }
        let (word_offset, value) = words[pick];
        offsets[slot] = word_offset;
        key[slot * 2] = word_offset;
        key[slot * 2 + 1] = value;
    }
    Some((offsets, key))
}

fn read_field(bytes: &[u8], field: Field) -> Option<u64> {
    match field.width {
        8 => read_u64(bytes, field.offset),
        _ => read_u32(bytes, field.offset).map(u64::from),
    }
}

fn buffer_device_address(buffer: ObjectId) -> Option<u64> {
    let handle = state::tables().handles().handle(buffer)?;
    state::tables()
        .addresses_read()
        .buffer_address_of_handle
        .get(&handle)
        .copied()
}

fn structure_device_address(structure: ObjectId) -> Option<u64> {
    state::tables()
        .addresses_read()
        .acceleration_structures
        .iter()
        .find(|(_, candidate)| **candidate == structure)
        .map(|(address, _)| *address)
}

fn expected_values(content: &DescriptorContent) -> Vec<(u64, FieldRole)> {
    match content {
        DescriptorContent::Buffer {
            buffer,
            offset,
            size,
        } => {
            let mut expected = Vec::new();
            if let Some(address) = buffer_device_address(*buffer) {
                expected.push((address.saturating_add(*offset), FieldRole::Address));
            }
            if *size != 0 && *size != u64::MAX {
                expected.push((*size, FieldRole::Range));
            }
            expected
        }
        DescriptorContent::TexelBufferRange {
            buffer,
            offset,
            size,
            format,
        } => {
            let mut expected = Vec::new();
            if let Some(address) = buffer_device_address(*buffer) {
                expected.push((address.saturating_add(*offset), FieldRole::Address));
            }
            if *size != 0 && *size != u64::MAX {
                expected.push((*size, FieldRole::Range));
            }
            if *format != 0 {
                expected.push((u64::from(*format), FieldRole::Format));
            }
            expected
        }
        DescriptorContent::AccelerationStructure {
            acceleration_structure,
        } => structure_device_address(*acceleration_structure)
            .filter(|address| *address != 0)
            .map(|address| vec![(address, FieldRole::Address)])
            .unwrap_or_default(),
        _ => Vec::new(),
    }
}

fn learn(kind: DescriptorKind, content: &DescriptorContent, bytes: &[u8]) {
    let expected = expected_values(content);
    if expected.is_empty() {
        return;
    }
    let scan_len = (bytes.len() as u64).min(MAX_FIELD_SCAN);
    let mut observations: Vec<(u64, FieldRole, u64)> = Vec::new();
    for (value, role) in expected {
        if value == 0 {
            continue;
        }
        let width = match role {
            FieldRole::Format => 4,
            _ => 8,
        };
        let mut hits = Vec::new();
        let mut position = 0u64;
        while position.saturating_add(width) <= scan_len {
            let field = Field {
                offset: position,
                role,
                width,
            };
            if read_field(bytes, field) == Some(value) {
                hits.push(position);
            }
            position += 1;
        }
        if hits.len() == 1 {
            observations.push((hits[0], role, width));
        }
    }
    if observations.is_empty() {
        return;
    }
    let mut table = layouts()
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    table.entry(kind.code()).or_default().observe(&observations);
}

pub fn observe_write(kind: DescriptorKind, content: &DescriptorContent, bytes: &[u8]) {
    learn(kind, content, bytes);
}

fn fields_of(kind: DescriptorKind) -> Vec<Field> {
    let table = layouts()
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    table
        .get(&kind.code())
        .map(KindLayout::fields)
        .unwrap_or_default()
}

enum Verdict {
    Exact,
    Repurposed(DescriptorContent),
    Foreign,
}

fn partial_field(blob: &[u8], candidate: &[u8], fields: &[Field]) -> bool {
    fields.iter().any(|field| {
        let Ok(start) = usize::try_from(field.offset) else {
            return true;
        };
        let Some(end) = start.checked_add(usize::try_from(field.width).unwrap_or(usize::MAX))
        else {
            return true;
        };
        if end > blob.len() || end > candidate.len() {
            return true;
        }
        let mut changed = false;
        let mut unchanged = false;
        for position in start..end {
            if blob[position] == candidate[position] {
                unchanged = true;
            } else {
                changed = true;
            }
        }
        changed && unchanged
    })
}

fn classify(
    kind: DescriptorKind,
    content: &DescriptorContent,
    blob: &[u8],
    candidate: &[u8],
) -> Verdict {
    if blob == candidate {
        return Verdict::Exact;
    }
    if blob.len() != candidate.len() {
        return Verdict::Foreign;
    }
    let fields = fields_of(kind);
    if fields.is_empty() {
        return Verdict::Foreign;
    }
    let covered = |position: u64| {
        fields
            .iter()
            .any(|field| position >= field.offset && position < field.offset + field.width)
    };
    for position in 0..blob.len() {
        if blob[position] != candidate[position] && !covered(position as u64) {
            return Verdict::Foreign;
        }
    }
    if partial_field(blob, candidate, &fields) {
        return Verdict::Foreign;
    }
    match re_resolve(content, candidate, &fields) {
        Some(content) => Verdict::Repurposed(content),
        None => Verdict::Foreign,
    }
}

fn re_resolve(
    content: &DescriptorContent,
    candidate: &[u8],
    fields: &[Field],
) -> Option<DescriptorContent> {
    let value_of = |role: FieldRole| -> Option<u64> {
        let field = fields.iter().find(|field| field.role == role)?;
        read_field(candidate, *field)
    };
    match content {
        DescriptorContent::Buffer { size, .. } => {
            let address = value_of(FieldRole::Address)?;
            let (buffer, offset) = state::buffer_at_address(address)?;
            let range = value_of(FieldRole::Range).unwrap_or(*size);
            Some(DescriptorContent::Buffer {
                buffer,
                offset,
                size: range,
            })
        }
        DescriptorContent::TexelBufferRange { size, format, .. } => {
            let address = value_of(FieldRole::Address)?;
            let (buffer, offset) = state::buffer_at_address(address)?;
            let range = value_of(FieldRole::Range).unwrap_or(*size);
            let resolved_format = value_of(FieldRole::Format)
                .and_then(|value| u32::try_from(value).ok())
                .unwrap_or(*format);
            Some(DescriptorContent::TexelBufferRange {
                buffer,
                offset,
                size: range,
                format: resolved_format,
            })
        }
        DescriptorContent::AccelerationStructure { .. } => {
            let address = value_of(FieldRole::Address)?;
            let structure = state::acceleration_structure_at_address(address)?;
            Some(DescriptorContent::AccelerationStructure {
                acceleration_structure: structure,
            })
        }
        _ => None,
    }
}

fn blob_zero(bytes: &[u8]) -> bool {
    bytes.iter().all(|byte| *byte == 0)
}

struct CatalogEntry {
    size: u64,
    kind: DescriptorKind,
    content: DescriptorContent,
    bytes: Vec<u8>,
}

struct Catalog {
    entries: Vec<CatalogEntry>,
    prefixed: HashMap<u64, Vec<usize>>,
    fingerprints: HashMap<FingerprintKey, Vec<usize>>,
    patterns: Vec<[u64; FINGERPRINT_WORDS]>,
    fallback: Vec<usize>,
    shapes: BTreeMap<(u64, u8), Vec<usize>>,
}

impl Catalog {
    fn build(table: &DescriptorWriteTable) -> Self {
        let mut catalog = Catalog {
            entries: Vec::new(),
            prefixed: HashMap::new(),
            fingerprints: HashMap::new(),
            patterns: Vec::new(),
            fallback: Vec::new(),
            shapes: BTreeMap::new(),
        };
        for write in table.writes.values() {
            if write.bytes.is_empty() || blob_zero(&write.bytes) {
                continue;
            }
            let shape = (write.size, write.kind.code());
            if catalog.shapes.get(&shape).is_some_and(|indices| {
                indices
                    .iter()
                    .any(|index| catalog.entries[*index].bytes == write.bytes)
            }) {
                continue;
            }
            let position = catalog.entries.len();
            let prefix = write
                .bytes
                .get(..8)
                .and_then(|head| head.try_into().ok())
                .map(u64::from_le_bytes)
                .filter(|value| *value != 0);
            match prefix {
                Some(value) => catalog.prefixed.entry(value).or_default().push(position),
                None => match fingerprint(&write.bytes) {
                    Some((offsets, key)) => {
                        catalog.fingerprints.entry(key).or_default().push(position);
                        if !catalog.patterns.contains(&offsets) {
                            catalog.patterns.push(offsets);
                        }
                    }
                    None => catalog.fallback.push(position),
                },
            }
            catalog.entries.push(CatalogEntry {
                size: write.size,
                kind: write.kind,
                content: write.content.clone(),
                bytes: write.bytes.clone(),
            });
            catalog.shapes.entry(shape).or_default().push(position);
        }
        catalog.patterns.sort_unstable();
        catalog
    }

    fn candidates(&self, prefix: u64, mut word: impl FnMut(u64) -> Option<u64>) -> Vec<usize> {
        let mut found: Vec<usize> = self.prefixed.get(&prefix).cloned().unwrap_or_default();
        for pattern in &self.patterns {
            let mut key = [0u64; FINGERPRINT_WORDS * 2];
            let mut complete = true;
            for (slot, offset) in pattern.iter().enumerate() {
                if *offset == 0 {
                    break;
                }
                let Some(value) = word(*offset) else {
                    complete = false;
                    break;
                };
                key[slot * 2] = *offset;
                key[slot * 2 + 1] = value;
            }
            if complete && let Some(indices) = self.fingerprints.get(&key) {
                found.extend(indices.iter().copied());
            }
        }
        found.extend(self.fallback.iter().copied());
        found
    }
}

fn subtract(ranges: &mut Vec<(u64, u64)>, start: u64, end: u64) {
    let mut kept = Vec::with_capacity(ranges.len());
    for &(lo, hi) in ranges.iter() {
        if hi <= start || lo >= end {
            kept.push((lo, hi));
            continue;
        }
        if lo < start {
            kept.push((lo, start));
        }
        if hi > end {
            kept.push((end, hi));
        }
    }
    *ranges = kept;
}

fn overlaps_existing(table: &DescriptorWriteTable, memory: ObjectId, start: u64, end: u64) -> bool {
    table
        .writes
        .range((memory, 0)..(memory, end))
        .any(|((_, offset), write)| *offset < end && offset.saturating_add(write.size) > start)
}

pub fn apply_sweep(table: &mut DescriptorWriteTable, memory: ObjectId, segments: &[(u64, u64)]) {
    let has_entries = table
        .writes
        .range((memory, 0)..=(memory, u64::MAX))
        .next()
        .is_some();
    if has_entries {
        table.descriptor_memories.insert(memory);
    }
    let gated = table.descriptor_memories.contains(&memory);
    let opaque_hit = segments
        .iter()
        .any(|&(start, end)| table.opaque_intersects(memory, start, end));
    if !has_entries && !opaque_hit && !gated {
        for &(start, end) in segments {
            table.opaque_insert(memory, start, end);
        }
        table.descriptor_memories.insert(memory);
        return;
    }
    let mut touched = false;
    for &(start, end) in segments {
        if end <= start {
            continue;
        }
        touched = true;
        let overlapped: Vec<(ObjectId, u64)> = table
            .writes
            .range((memory, 0)..(memory, end))
            .filter(|((_, offset), write)| {
                offset.saturating_add(write.size) > start && *offset < end
            })
            .map(|(key, _)| *key)
            .collect();
        let mut unexplained: Vec<(u64, u64)> = vec![(start, end)];
        for key in overlapped {
            let Some(write) = table.writes.get(&key).cloned() else {
                continue;
            };
            let entry_start = key.1;
            let entry_end = entry_start.saturating_add(write.size);
            let lower = entry_start.max(start);
            let upper = entry_end.min(end);
            if upper <= lower {
                continue;
            }
            let verdict = match crate::watch::read_shadow(memory, entry_start, write.size) {
                Some(candidate) => (
                    classify(write.kind, &write.content, &write.bytes, &candidate),
                    candidate,
                ),
                None => (Verdict::Foreign, Vec::new()),
            };
            match verdict.0 {
                Verdict::Exact => {
                    subtract(&mut unexplained, lower, upper);
                }
                Verdict::Repurposed(content) => {
                    if let Some(entry) = table.writes.get_mut(&key) {
                        entry.content = content;
                        entry.bytes = verdict.1;
                    }
                    subtract(&mut unexplained, lower, upper);
                }
                Verdict::Foreign => {
                    table.molest(memory, entry_start, entry_end);
                    table.writes.remove(&key);
                }
            }
        }
        for (lo, hi) in unexplained {
            table.opaque_insert(memory, lo, hi);
        }
    }
    if touched {
        table.generation = table.generation.saturating_add(1);
    }
}

pub fn probe_region(table: &mut DescriptorWriteTable, memory: ObjectId, start: u64, end: u64) {
    if end <= start || end - start > MAX_PROBE_BYTES {
        return;
    }
    if !table.descriptor_memories.contains(&memory) {
        return;
    }
    let catalog = Catalog::build(table);
    if catalog.entries.is_empty() {
        return;
    }
    let mut position = start;
    let mut inserted = false;
    while position < end {
        let mut advance = 1u64;
        let prefix = crate::watch::with_shadow(memory, position, 8, |bytes| {
            bytes
                .and_then(|bytes| bytes.try_into().ok())
                .map(u64::from_le_bytes)
        });
        if let Some(prefix) = prefix {
            let candidates = catalog.candidates(prefix, |offset| {
                crate::watch::with_shadow(memory, position.saturating_add(offset), 8, |bytes| {
                    bytes
                        .and_then(|bytes| bytes.try_into().ok())
                        .map(u64::from_le_bytes)
                })
            });
            for entry_index in candidates {
                let entry = &catalog.entries[entry_index];
                if entry.size == 0 {
                    continue;
                }
                let entry_end = position.saturating_add(entry.size);
                if entry_end > end {
                    continue;
                }
                if overlaps_existing(table, memory, position, entry_end) {
                    continue;
                }
                let Some((verdict, candidate)) =
                    crate::watch::with_shadow(memory, position, entry.size, |bytes| {
                        let bytes = bytes?;
                        let verdict = classify(entry.kind, &entry.content, &entry.bytes, bytes);
                        let owned = match verdict {
                            Verdict::Exact | Verdict::Repurposed(_) => Some(bytes.to_vec()),
                            Verdict::Foreign => None,
                        };
                        Some((verdict, owned))
                    })
                else {
                    continue;
                };
                match verdict {
                    Verdict::Exact => {
                        insert_propagated(
                            table,
                            memory,
                            position,
                            entry.size,
                            entry.kind,
                            entry.content.clone(),
                            candidate.unwrap_or_default(),
                        );
                        inserted = true;
                        advance = entry.size.max(1);
                        break;
                    }
                    Verdict::Repurposed(content) => {
                        insert_propagated(
                            table,
                            memory,
                            position,
                            entry.size,
                            entry.kind,
                            content,
                            candidate.unwrap_or_default(),
                        );
                        inserted = true;
                        advance = entry.size.max(1);
                        break;
                    }
                    Verdict::Foreign => {}
                }
            }
        }
        position = position.saturating_add(advance);
    }
    if inserted {
        table.generation = table.generation.saturating_add(1);
    }
}

fn insert_propagated(
    table: &mut DescriptorWriteTable,
    memory: ObjectId,
    offset: u64,
    size: u64,
    kind: DescriptorKind,
    content: DescriptorContent,
    bytes: Vec<u8>,
) {
    if bytes.is_empty() {
        return;
    }
    let end = offset.saturating_add(size);
    table.opaque_clip(memory, offset, end);
    table.heal(memory, offset, end);
    table.writes.insert(
        (memory, offset),
        DescriptorWrite {
            size,
            kind,
            content,
            bytes,
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn field_set(offsets: &[(u64, FieldRole)]) -> Vec<Field> {
        offsets
            .iter()
            .map(|(offset, role)| Field {
                offset: *offset,
                role: *role,
                width: match role {
                    FieldRole::Format => 4,
                    _ => 8,
                },
            })
            .collect()
    }

    fn word_reader(bytes: &[u8]) -> impl FnMut(u64) -> Option<u64> + '_ {
        move |offset| {
            let start = usize::try_from(offset).ok()?;
            let end = start.checked_add(8)?;
            Some(u64::from_le_bytes(bytes.get(start..end)?.try_into().ok()?))
        }
    }

    fn write_table(memory: ObjectId, writes: &[(u64, Vec<u8>)]) -> DescriptorWriteTable {
        let mut table = DescriptorWriteTable {
            writes: BTreeMap::new(),
            opaque: BTreeMap::new(),
            molested: BTreeMap::new(),
            descriptor_memories: BTreeSet::new(),
            generation: 0,
        };
        for (offset, bytes) in writes {
            table.writes.insert(
                (memory, *offset),
                DescriptorWrite {
                    size: bytes.len() as u64,
                    kind: DescriptorKind::StorageBuffer,
                    content: DescriptorContent::Unused,
                    bytes: bytes.clone(),
                },
            );
        }
        table
    }

    #[test]
    fn catalog_collapses_identical_blobs() {
        let memory = ObjectId::from_raw(9);
        let mut bytes = vec![0u8; 16];
        bytes[8] = 1;
        let write = DescriptorWrite {
            size: 16,
            kind: DescriptorKind::StorageBuffer,
            content: DescriptorContent::Unused,
            bytes,
        };
        let mut table = DescriptorWriteTable {
            writes: BTreeMap::new(),
            opaque: BTreeMap::new(),
            molested: BTreeMap::new(),
            descriptor_memories: BTreeSet::new(),
            generation: 0,
        };
        table.writes.insert((memory, 0), write.clone());
        table.writes.insert((memory, 64), write);
        let catalog = Catalog::build(&table);
        assert_eq!(catalog.entries.len(), 1);
        assert_eq!(catalog.fingerprints.len(), 1);
        assert_eq!(catalog.patterns, vec![[8, 0, 0]]);
        assert!(catalog.fallback.is_empty());
        assert_eq!(catalog.shapes.len(), 1);
    }

    #[test]
    fn fingerprint_prunes_unrelated_unprefixed_blobs() {
        let memory = ObjectId::from_raw(10);
        let mut writes = Vec::new();
        for value in 1..=3u8 {
            let mut bytes = vec![0u8; 32];
            bytes[8] = 5;
            bytes[16] = value;
            bytes[24] = value;
            writes.push((u64::from(value) * 32, bytes));
        }
        let table = write_table(memory, &writes);
        let catalog = Catalog::build(&table);
        assert_eq!(catalog.entries.len(), 3);
        assert_eq!(catalog.fingerprints.len(), 3);
        assert_eq!(catalog.patterns, vec![[8, 16, 24]]);
        for (index, (_, bytes)) in writes.iter().enumerate() {
            assert_eq!(
                catalog.candidates(0, word_reader(bytes)),
                vec![index],
                "fingerprint must select only the matching blob"
            );
        }
    }

    #[test]
    fn distinct_middle_words_keep_entries_separate() {
        let memory = ObjectId::from_raw(11);
        let mut first = vec![0u8; 32];
        first[8] = 7;
        first[16] = 1;
        first[24] = 9;
        let mut second = vec![0u8; 32];
        second[8] = 7;
        second[16] = 2;
        second[24] = 9;
        let table = write_table(memory, &[(0, first.clone()), (32, second.clone())]);
        let catalog = Catalog::build(&table);
        assert_eq!(catalog.entries.len(), 2);
        assert_eq!(catalog.candidates(0, word_reader(&first)), vec![0]);
        assert_eq!(catalog.candidates(0, word_reader(&second)), vec![1]);
    }

    #[test]
    fn blob_without_a_full_aligned_word_stays_in_the_fallback() {
        let memory = ObjectId::from_raw(12);
        let bytes = vec![0u8, 0, 1, 0];
        let table = write_table(memory, &[(0, bytes)]);
        let catalog = Catalog::build(&table);
        assert_eq!(catalog.entries.len(), 1);
        assert_eq!(catalog.fallback, vec![0]);
        assert_eq!(catalog.candidates(0, |_| None), vec![0]);
    }

    #[test]
    fn conflicting_roles_drop_every_field_at_the_offset() {
        let mut layout = KindLayout::default();
        layout.observe(&[(8, FieldRole::Address, 8)]);
        layout.observe(&[(8, FieldRole::Range, 8)]);
        assert!(layout.fields().is_empty());
        layout.observe(&[(8, FieldRole::Format, 4)]);
        assert!(layout.fields().is_empty());
    }

    #[test]
    fn distinct_offsets_and_roles_survive() {
        let mut layout = KindLayout::default();
        layout.observe(&[(0, FieldRole::Address, 8), (8, FieldRole::Range, 8)]);
        let fields = layout.fields();
        assert_eq!(fields.len(), 2);
        assert!(
            fields
                .iter()
                .any(|field| field.offset == 0 && field.role == FieldRole::Address)
        );
        assert!(
            fields
                .iter()
                .any(|field| field.offset == 8 && field.role == FieldRole::Range)
        );
    }

    #[test]
    fn width_conflict_removes_the_field_and_blocks_the_offset() {
        let mut layout = KindLayout::default();
        layout.observe(&[(4, FieldRole::Format, 4)]);
        layout.observe(&[(4, FieldRole::Format, 8)]);
        assert!(layout.fields().is_empty());
        layout.observe(&[(4, FieldRole::Range, 8)]);
        assert!(layout.fields().is_empty());
    }

    #[test]
    fn partial_field_changes_are_rejected_whole_field_changes_are_not() {
        let fields = field_set(&[(0, FieldRole::Address), (8, FieldRole::Range)]);
        let blob = [0x11u8; 16];
        let mut candidate = blob;
        candidate[..4].copy_from_slice(&[0x22; 4]);
        assert!(partial_field(&blob, &candidate, &fields));
        candidate[..8].copy_from_slice(&[0x22; 8]);
        candidate[8..].copy_from_slice(&[0x33; 8]);
        assert!(!partial_field(&blob, &candidate, &fields));
        assert!(!partial_field(&blob, &blob, &fields));
        assert!(partial_field(
            &blob,
            &candidate,
            &field_set(&[(14, FieldRole::Address)])
        ));
    }
}
