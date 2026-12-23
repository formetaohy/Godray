use std::collections::{BTreeMap, BTreeSet};

use godray_core::ObjectId;
use godray_core::binary::{Reader, Writer};

use crate::error::{Error, Result};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ResourceAccess {
    Read,
    Write,
    ReadWrite,
}

impl ResourceAccess {
    pub fn writes(self) -> bool {
        matches!(self, Self::Write | Self::ReadWrite)
    }

    pub fn reads(self) -> bool {
        matches!(self, Self::Read | Self::ReadWrite)
    }

    pub fn combine(self, other: Self) -> Self {
        match (
            self.reads() || other.reads(),
            self.writes() || other.writes(),
        ) {
            (true, true) => Self::ReadWrite,
            (true, false) => Self::Read,
            (false, true) => Self::Write,
            (false, false) => Self::Read,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ContentCaptureStats {
    pub captured: u32,
    pub captured_bytes: u64,
    pub skipped: u32,
    pub skipped_bytes: u64,
    pub reused: u32,
    pub reused_bytes: u64,
}

impl ContentCaptureStats {
    pub fn is_consistent(self) -> bool {
        self.reused <= self.captured && self.reused_bytes <= self.captured_bytes
    }

    pub fn summary(&self) -> String {
        format!(
            "captured={} capturedBytes={} skipped={} skippedBytes={} reused={} reusedBytes={}",
            self.captured,
            self.captured_bytes,
            self.skipped,
            self.skipped_bytes,
            self.reused,
            self.reused_bytes
        )
    }

    pub fn merge(&mut self, other: &Self) {
        self.captured = self.captured.saturating_add(other.captured);
        self.captured_bytes = self.captured_bytes.saturating_add(other.captured_bytes);
        self.skipped = self.skipped.saturating_add(other.skipped);
        self.skipped_bytes = self.skipped_bytes.saturating_add(other.skipped_bytes);
        self.reused = self.reused.saturating_add(other.reused);
        self.reused_bytes = self.reused_bytes.saturating_add(other.reused_bytes);
    }

    pub fn encode(&self, writer: &mut Writer) {
        writer.u32(self.captured);
        writer.u64(self.captured_bytes);
        writer.u32(self.skipped);
        writer.u64(self.skipped_bytes);
        writer.u32(self.reused);
        writer.u64(self.reused_bytes);
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            captured: reader.u32()?,
            captured_bytes: reader.u64()?,
            skipped: reader.u32()?,
            skipped_bytes: reader.u64()?,
            reused: reader.u32()?,
            reused_bytes: reader.u64()?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ContentSource {
    pub frame: u32,
    pub stage: ContentStage,
}

impl ContentSource {
    pub const fn new(frame: u32, stage: ContentStage) -> Self {
        Self { frame, stage }
    }

    pub fn encode(&self, writer: &mut Writer) {
        writer.u32(self.frame);
        self.stage.encode(writer);
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            frame: reader.u32()?,
            stage: ContentStage::decode(reader)?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ContentReuse {
    pub frame: u32,
    pub stage: ContentStage,
    pub resource: ObjectId,
    pub source: ContentSource,
}

impl ContentReuse {
    pub fn encode(&self, writer: &mut Writer) {
        writer.u32(self.frame);
        self.stage.encode(writer);
        writer.u32(self.resource.raw());
        self.source.encode(writer);
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            frame: reader.u32()?,
            stage: ContentStage::decode(reader)?,
            resource: ObjectId::from_raw(reader.u32()?),
            source: ContentSource::decode(reader)?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ContentRange {
    pub offset: u64,
    pub len: u64,
}

impl ContentRange {
    pub const fn new(offset: u64, len: u64) -> Self {
        Self { offset, len }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ContentSpan {
    pub offset: u64,
    pub len: u64,
    pub reused: bool,
}

pub fn content_ranges_cover(ranges: &[ContentRange], total: u64) -> bool {
    let mut cursor = 0u64;
    for range in ranges {
        if range.len == 0 || range.offset != cursor {
            return false;
        }
        let Some(next) = cursor.checked_add(range.len) else {
            return false;
        };
        cursor = next;
    }
    cursor == total
}

pub fn diff_content_spans(
    baseline: &[u8],
    current: &[u8],
    ranges: &[ContentRange],
) -> Option<Vec<ContentSpan>> {
    if baseline.len() != current.len() {
        return None;
    }
    let total = u64::try_from(current.len()).ok()?;
    if !content_ranges_cover(ranges, total) {
        return None;
    }
    let mut spans: Vec<ContentSpan> = Vec::new();
    for range in ranges {
        let start = usize::try_from(range.offset).ok()?;
        let end = start.checked_add(usize::try_from(range.len).ok()?)?;
        let reused = baseline.get(start..end)? == current.get(start..end)?;
        if let Some(last) = spans.last_mut()
            && last.reused == reused
            && last.offset.checked_add(last.len) == Some(range.offset)
        {
            last.len = last.len.checked_add(range.len)?;
            continue;
        }
        spans.push(ContentSpan {
            offset: range.offset,
            len: range.len,
            reused,
        });
    }
    Some(spans)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ContentPartReuse {
    pub frame: u32,
    pub stage: ContentStage,
    pub resource: ObjectId,
    pub offset: u64,
    pub len: u64,
    pub total: u64,
    pub source: ContentSource,
}

impl ContentPartReuse {
    pub fn encode(&self, writer: &mut Writer) {
        writer.u32(self.frame);
        self.stage.encode(writer);
        writer.u32(self.resource.raw());
        writer.u64(self.offset);
        writer.u64(self.len);
        writer.u64(self.total);
        self.source.encode(writer);
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            frame: reader.u32()?,
            stage: ContentStage::decode(reader)?,
            resource: ObjectId::from_raw(reader.u32()?),
            offset: reader.u64()?,
            len: reader.u64()?,
            total: reader.u64()?,
            source: ContentSource::decode(reader)?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ContentFragmentSource {
    Data(Vec<u8>),
    Reuse(ContentSource),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContentFragment {
    pub offset: u64,
    pub len: u64,
    pub total: u64,
    pub source: ContentFragmentSource,
}

impl ContentFragment {
    pub fn data(offset: u64, total: u64, data: Vec<u8>) -> Self {
        Self {
            offset,
            len: data.len() as u64,
            total,
            source: ContentFragmentSource::Data(data),
        }
    }

    pub fn reuse(reuse: ContentPartReuse) -> Self {
        Self {
            offset: reuse.offset,
            len: reuse.len,
            total: reuse.total,
            source: ContentFragmentSource::Reuse(reuse.source),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContentFragmentError {
    pub frame: u32,
    pub resource: ObjectId,
    pub stage: ContentStage,
    pub message: &'static str,
}

impl std::fmt::Display for ContentFragmentError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            formatter,
            "frame {} content fragments for resource {} at {} are invalid: {}",
            self.frame,
            self.resource.raw(),
            self.stage,
            self.message
        )
    }
}

pub fn resolve_content_fragments(
    fragments: BTreeMap<(u32, ObjectId, ContentStage), Vec<ContentFragment>>,
    contents: &mut ContentContents,
    reuses: &ContentReuseMap,
) -> std::result::Result<ContentPartReuseMap, ContentFragmentError> {
    let mut pending = fragments;
    let mut resolved_reuses = BTreeMap::new();
    for (&(frame, resource, stage), pieces) in &pending {
        let error = |message| ContentFragmentError {
            frame,
            resource,
            stage,
            message,
        };
        if contents.contains_key(&(frame, resource, stage))
            || reuses.contains_key(&(frame, resource, stage))
        {
            return Err(error("whole content and content fragments both exist"));
        }
        let Some(first) = pieces.first() else {
            return Err(error("content fragments are empty"));
        };
        let total = first.total;
        if total == 0 {
            return Err(error("content fragments have an empty total length"));
        }
        let mut sorted: Vec<&ContentFragment> = pieces.iter().collect();
        sorted.sort_by_key(|piece| piece.offset);
        let mut cursor = 0u64;
        for piece in &sorted {
            if piece.total != total {
                return Err(error("content fragments disagree on total length"));
            }
            if piece.len == 0 || piece.offset != cursor {
                return Err(error(
                    "content fragments do not cover the content contiguously",
                ));
            }
            if let ContentFragmentSource::Data(data) = &piece.source
                && data.len() as u64 != piece.len
            {
                return Err(error(
                    "content fragment data length does not match its length",
                ));
            }
            if let ContentFragmentSource::Reuse(source) = &piece.source {
                if source.frame > frame {
                    return Err(error(
                        "content fragment reuse source frame follows its target",
                    ));
                }
                if source.frame == frame
                    && !(stage == ContentStage::End && source.stage == ContentStage::Start)
                {
                    return Err(error(
                        "same-frame content fragment reuse must point from end to start",
                    ));
                }
            }
            cursor = cursor
                .checked_add(piece.len)
                .ok_or_else(|| error("content fragment range overflow"))?;
            if cursor > total {
                return Err(error("content fragments exceed their total length"));
            }
        }
        if cursor != total {
            return Err(error(
                "content fragments do not cover the content contiguously",
            ));
        }
    }
    loop {
        if pending.is_empty() {
            return Ok(resolved_reuses);
        }
        let mut progress = false;
        let keys: Vec<(u32, ObjectId, ContentStage)> = pending.keys().copied().collect();
        for key in keys {
            let (frame, resource, stage) = key;
            let pieces = pending.get(&key).expect("pending content fragments exist");
            let mut sorted: Vec<&ContentFragment> = pieces.iter().collect();
            sorted.sort_by_key(|piece| piece.offset);
            let total = usize::try_from(sorted[0].total).map_err(|_| ContentFragmentError {
                frame,
                resource,
                stage,
                message: "content fragment total length does not fit this host",
            })?;
            let mut data = vec![0u8; total];
            let mut ready = true;
            let mut part_reuses = Vec::new();
            for piece in sorted {
                let start = usize::try_from(piece.offset).map_err(|_| ContentFragmentError {
                    frame,
                    resource,
                    stage,
                    message: "content fragment offset does not fit this host",
                })?;
                let len = usize::try_from(piece.len).map_err(|_| ContentFragmentError {
                    frame,
                    resource,
                    stage,
                    message: "content fragment length does not fit this host",
                })?;
                match &piece.source {
                    ContentFragmentSource::Data(piece_data) => {
                        data[start..start + len].copy_from_slice(piece_data);
                    }
                    ContentFragmentSource::Reuse(source) => {
                        let source_key = (source.frame, resource, source.stage);
                        let source_data = if let Some(data) = contents.get(&source_key) {
                            Some(data.as_slice())
                        } else if reuses.contains_key(&source_key) {
                            resolve_content(contents, reuses, source.frame, resource, source.stage)
                        } else {
                            if pending.contains_key(&source_key) {
                                ready = false;
                                break;
                            }
                            return Err(ContentFragmentError {
                                frame,
                                resource,
                                stage,
                                message: "content fragment reuse source is missing",
                            });
                        };
                        let Some(source_data) = source_data else {
                            return Err(ContentFragmentError {
                                frame,
                                resource,
                                stage,
                                message: "content fragment reuse source is missing",
                            });
                        };
                        let Some(source_slice) = source_data.get(start..start + len) else {
                            return Err(ContentFragmentError {
                                frame,
                                resource,
                                stage,
                                message: "content fragment reuse range exceeds its source content",
                            });
                        };
                        data[start..start + len].copy_from_slice(source_slice);
                        part_reuses.push(ContentPartReuse {
                            frame,
                            stage,
                            resource,
                            offset: piece.offset,
                            len: piece.len,
                            total: piece.total,
                            source: *source,
                        });
                    }
                }
            }
            if !ready {
                continue;
            }
            pending.remove(&key);
            contents.insert(key, data);
            if !part_reuses.is_empty() {
                resolved_reuses.insert(key, part_reuses);
            }
            progress = true;
        }
        if !progress {
            let (&(frame, resource, stage), pieces) = pending
                .iter()
                .next()
                .expect("unresolved content fragments exist");
            let missing = pieces.iter().any(|piece| {
                let ContentFragmentSource::Reuse(source) = &piece.source else {
                    return false;
                };
                let source_key = (source.frame, resource, source.stage);
                !pending.contains_key(&source_key)
                    && !contents.contains_key(&source_key)
                    && !reuses.contains_key(&source_key)
            });
            return Err(ContentFragmentError {
                frame,
                resource,
                stage,
                message: if missing {
                    "content fragment reuse source is missing"
                } else {
                    "content fragment reuse forms a cycle"
                },
            });
        }
    }
}

pub type ContentContents = BTreeMap<(u32, ObjectId, ContentStage), Vec<u8>>;
pub type ContentReuseMap = BTreeMap<(u32, ObjectId, ContentStage), ContentSource>;
pub type ContentPartReuseMap = BTreeMap<(u32, ObjectId, ContentStage), Vec<ContentPartReuse>>;

pub fn resolve_content<'a>(
    contents: &'a ContentContents,
    reuses: &ContentReuseMap,
    frame: u32,
    resource: ObjectId,
    stage: ContentStage,
) -> Option<&'a [u8]> {
    let mut target = (frame, resource, stage);
    for _ in 0..128 {
        if let Some(data) = contents.get(&target) {
            return Some(data.as_slice());
        }
        let source = reuses.get(&target)?;
        if source.frame > target.0
            || (source.frame == target.0
                && !(target.2 == ContentStage::End && source.stage == ContentStage::Start))
        {
            return None;
        }
        target = (source.frame, target.1, source.stage);
    }
    None
}

pub fn validate_content_reuse(
    contents: &ContentContents,
    reuses: &ContentReuseMap,
    target_resource: ObjectId,
    frame: u32,
    stage: ContentStage,
    source: ContentSource,
) -> std::result::Result<(), &'static str> {
    if contents.contains_key(&(frame, target_resource, stage)) {
        return Err("target content and content reuse both exist");
    }
    if source.frame > frame {
        return Err("content reuse source frame follows its target frame");
    }
    if source.frame == frame && !(stage == ContentStage::End && source.stage == ContentStage::Start)
    {
        return Err("same-frame content reuse must point from end to start");
    }
    let mut visited = std::collections::BTreeSet::new();
    let mut current = (frame, target_resource, stage);
    loop {
        if !visited.insert(current) {
            return Err("content reuse forms a cycle");
        }
        if contents.contains_key(&current) {
            return Ok(());
        }
        let Some(next) = reuses.get(&current) else {
            return Err("content reuse source is missing");
        };
        if next.frame > current.0
            || (next.frame == current.0
                && !(current.2 == ContentStage::End && next.stage == ContentStage::Start))
        {
            return Err("content reuse source ordering is invalid");
        }
        current = (next.frame, target_resource, next.stage);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ContentStage {
    Start,
    End,
}

impl ContentStage {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Start => "start",
            Self::End => "end",
        }
    }

    pub const fn code(self) -> u8 {
        match self {
            Self::Start => 0,
            Self::End => 1,
        }
    }

    pub const fn from_code(code: u8) -> Option<Self> {
        match code {
            0 => Some(Self::Start),
            1 => Some(Self::End),
            _ => None,
        }
    }

    pub fn encode(self, writer: &mut Writer) {
        writer.u8(self.code());
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let code = reader.u8()?;
        Self::from_code(code).ok_or(Error::UnknownTag {
            kind: "content stage",
            value: u32::from(code),
        })
    }
}

impl std::fmt::Display for ContentStage {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.name())
    }
}

pub fn content_end_resources(
    contents: &ContentContents,
    reuses: &ContentReuseMap,
    frame: u32,
) -> BTreeSet<ObjectId> {
    let mut ids: BTreeSet<ObjectId> = contents
        .keys()
        .filter_map(|&(candidate, resource, stage)| {
            (candidate == frame && stage == ContentStage::End).then_some(resource)
        })
        .collect();
    ids.extend(
        reuses
            .iter()
            .filter_map(|(&(candidate, resource, stage), _)| {
                (candidate == frame && stage == ContentStage::End).then_some(resource)
            }),
    );
    ids
}

pub fn content_capture_stats(
    content_stats: &BTreeMap<u32, ContentCaptureStats>,
    contents: &ContentContents,
    reuses: &ContentReuseMap,
) -> ContentCaptureStats {
    if !content_stats.is_empty() {
        let mut stats = ContentCaptureStats::default();
        for entry in content_stats.values() {
            stats.merge(entry);
        }
        return stats;
    }
    let mut resources: BTreeSet<(u32, ObjectId)> = contents
        .keys()
        .map(|&(frame, resource, _)| (frame, resource))
        .collect();
    resources.extend(reuses.keys().map(|&(frame, resource, _)| (frame, resource)));
    let mut stats = ContentCaptureStats {
        captured: u32::try_from(resources.len()).unwrap_or(u32::MAX),
        ..ContentCaptureStats::default()
    };
    for (frame, resource) in resources {
        let bytes = resolve_content(contents, reuses, frame, resource, ContentStage::End)
            .or_else(|| resolve_content(contents, reuses, frame, resource, ContentStage::Start))
            .map_or(0, |data| data.len() as u64);
        stats.captured_bytes = stats.captured_bytes.saturating_add(bytes);
        let reused = reuses.contains_key(&(frame, resource, ContentStage::Start))
            || reuses.contains_key(&(frame, resource, ContentStage::End));
        if reused {
            stats.reused = stats.reused.saturating_add(1);
            stats.reused_bytes = stats.reused_bytes.saturating_add(bytes);
        }
    }
    stats
}
