use std::collections::{BTreeMap, VecDeque};

use lampas_core::ObjectId;
use lampas_image::{ImageAspect, ImageCompareOptions, ImageDifference, ImageView, PixelFormat};
use lampas_model::ContentStage;
use xxhash_rust::xxh3::xxh3_64;

mod align;

pub fn hash(bytes: &[u8]) -> u64 {
    xxh3_64(bytes)
}

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub struct ResourceKey {
    pub kind: String,
    pub name: String,
    pub occurrence: u32,
    pub presented: bool,
}

impl ResourceKey {
    pub fn label(&self) -> String {
        if self.presented {
            return format!("{} (presented this frame)", self.kind);
        }
        if self.name.is_empty() {
            format!("{}#{}", self.kind, self.occurrence)
        } else {
            format!("{}:\"{}\"#{}", self.kind, self.name, self.occurrence)
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Catalog {
    keys: BTreeMap<ObjectId, ResourceKey>,
}

impl Catalog {
    pub fn build(entries: Vec<(ObjectId, String, String)>, presented: Option<ObjectId>) -> Self {
        let mut keys = BTreeMap::new();
        let mut occurrences: BTreeMap<(String, String), u32> = BTreeMap::new();
        let mut presented_kind = None;
        for (id, kind, name) in entries {
            if Some(id) == presented {
                presented_kind = Some(kind);
                continue;
            }
            let occurrence = occurrences.entry((kind.clone(), name.clone())).or_insert(0);
            keys.insert(
                id,
                ResourceKey {
                    kind,
                    name,
                    occurrence: *occurrence,
                    presented: false,
                },
            );
            *occurrence = occurrence.saturating_add(1);
        }
        if let (Some(presented), Some(kind)) = (presented, presented_kind) {
            keys.insert(
                presented,
                ResourceKey {
                    kind,
                    name: String::new(),
                    occurrence: 0,
                    presented: true,
                },
            );
        }
        Self { keys }
    }

    pub fn key(&self, id: ObjectId) -> Option<&ResourceKey> {
        self.keys.get(&id)
    }

    pub fn ids(&self) -> Vec<ObjectId> {
        self.keys.keys().copied().collect()
    }

    pub fn label(&self, id: ObjectId) -> String {
        if id.is_none() {
            return "none".to_owned();
        }
        match self.keys.get(&id) {
            Some(key) => key.label(),
            None => format!("unknown#{}", id.raw()),
        }
    }

    pub fn canonical(&self, text: &str) -> String {
        let bytes = text.as_bytes();
        let mut out = String::with_capacity(text.len());
        let mut index = 0usize;
        let mut quoted = false;
        while index < bytes.len() {
            let byte = bytes[index];
            if quoted {
                if byte == b'\\' && index + 1 < bytes.len() {
                    let next = text[index + 1..]
                        .chars()
                        .next()
                        .expect("lampas text keeps a character at every boundary");
                    out.push('\\');
                    out.push(next);
                    index += 1 + next.len_utf8();
                    continue;
                }
                if byte == b'"' {
                    quoted = false;
                }
                let character = text[index..]
                    .chars()
                    .next()
                    .expect("lampas text keeps a character at every boundary");
                out.push(character);
                index += character.len_utf8();
                continue;
            }
            if byte == b'"' {
                quoted = true;
                out.push('"');
                index += 1;
                continue;
            }
            if byte == b'O' && bytes[index..].starts_with(b"ObjectId(") {
                let start = index + b"ObjectId(".len();
                let mut end = start;
                while end < bytes.len() && bytes[end].is_ascii_digit() {
                    end += 1;
                }
                if end > start
                    && end < bytes.len()
                    && bytes[end] == b')'
                    && let Ok(raw) = text[start..end].parse::<u32>()
                {
                    out.push_str(&self.label(ObjectId::from_raw(raw)));
                    index = end + 1;
                    continue;
                }
            }
            if byte == b'#'
                && index + 1 < bytes.len()
                && bytes[index + 1].is_ascii_digit()
                && reference_boundary(index, bytes)
            {
                let mut end = index + 1;
                while end < bytes.len() && bytes[end].is_ascii_digit() {
                    end += 1;
                }
                if (end == bytes.len() || !is_identifier_byte(bytes[end]))
                    && let Ok(raw) = text[index + 1..end].parse::<u32>()
                {
                    let id = ObjectId::from_raw(raw);
                    if self.keys.contains_key(&id) {
                        out.push_str(&self.label(id));
                        index = end;
                        continue;
                    }
                }
            }
            let character = text[index..]
                .chars()
                .next()
                .expect("lampas text keeps a character at every boundary");
            out.push(character);
            index += character.len_utf8();
        }
        out
    }

    pub fn bounded(&self, text: &str) -> String {
        let canonical = self.canonical(text);
        if canonical.len() <= 4096 {
            canonical
        } else {
            format!(
                "hash={:016x} len={}",
                hash(canonical.as_bytes()),
                canonical.len()
            )
        }
    }
}

fn is_identifier_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

fn reference_boundary(index: usize, bytes: &[u8]) -> bool {
    index == 0
        || (!is_identifier_byte(bytes[index - 1])
            && !matches!(bytes[index - 1], b'"' | b'.' | b'#'))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ImageShape {
    pub format: PixelFormat,
    pub aspect: ImageAspect,
    pub extent: [u32; 3],
    pub row_pitch: u32,
}

#[derive(Clone, Debug)]
pub enum ContentData<'a> {
    Borrowed(&'a [u8]),
    Owned(Vec<u8>),
}

impl ContentData<'_> {
    pub fn bytes(&self) -> &[u8] {
        match self {
            Self::Borrowed(bytes) => bytes,
            Self::Owned(bytes) => bytes,
        }
    }
}

pub trait ContentSource {
    fn segment_bytes(
        &self,
        resource: ObjectId,
        frame: u32,
        stage: ContentStage,
        slot: ContentSlot,
    ) -> Option<ContentData<'_>>;

    fn segment_image(
        &self,
        _resource: ObjectId,
        _frame: u32,
        _stage: ContentStage,
        _slot: ContentSlot,
    ) -> Option<ImageShape> {
        None
    }

    fn segment_diagnostic(
        &self,
        _resource: ObjectId,
        _frame: u32,
        _stage: ContentStage,
        _slot: ContentSlot,
    ) -> Option<String> {
        None
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum ContentSlot {
    Buffer,
    Image {
        aspect: ImageAspect,
        mip_level: u32,
        array_layer: u32,
        sample: u32,
    },
    Memory {
        offset: u64,
    },
    Resource,
}

impl ContentSlot {
    pub fn label(&self) -> String {
        match self {
            Self::Buffer => "buffer".to_owned(),
            Self::Image {
                aspect,
                mip_level,
                array_layer,
                sample,
            } => format!(
                "{} mip={mip_level} layer={array_layer} sample={sample}",
                aspect.name()
            ),
            Self::Memory { offset } => format!("memory offset={offset}"),
            Self::Resource => "resource".to_owned(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct ContentSegment {
    pub slot: ContentSlot,
    pub bytes: u64,
    pub hash: u64,
}

#[derive(Clone, Debug)]
pub struct ContentDigest {
    pub stage: ContentStage,
    pub segments: Vec<ContentSegment>,
}

#[derive(Clone, Debug)]
pub struct EventDigest {
    pub id: u32,
    pub label: String,
    pub fields: Vec<(String, String)>,
}

#[derive(Clone, Debug)]
pub struct ResourceDigest {
    pub id: ObjectId,
    pub key: ResourceKey,
    pub fields: Vec<(String, String)>,
    pub content: Vec<ContentDigest>,
}

#[derive(Clone, Debug)]
pub struct FrameDigest {
    pub frame: u32,
    pub events: Vec<EventDigest>,
    pub resources: Vec<ResourceDigest>,
    pub operations: usize,
}

#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub divergences: usize,
    pub image: ImageCompareOptions,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            divergences: 16,
            image: ImageCompareOptions::default(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct FieldDifference {
    pub field: String,
    pub left: String,
    pub right: String,
}

#[derive(Clone, Debug)]
pub struct EventDivergence {
    pub index: usize,
    pub right_index: usize,
    pub left: String,
    pub right: String,
    pub fields: Vec<FieldDifference>,
}

#[derive(Clone, Debug)]
pub struct EventMove {
    pub left_index: usize,
    pub right_index: usize,
    pub left: String,
    pub right: String,
    pub fields: Vec<FieldDifference>,
}

#[derive(Clone, Debug)]
pub struct EventPresence {
    pub index: usize,
    pub label: String,
}

#[derive(Clone, Debug)]
pub struct ResourceDivergence {
    pub key: String,
    pub fields: Vec<FieldDifference>,
}

#[derive(Clone, Debug)]
pub struct ContentDivergence {
    pub key: String,
    pub stage: &'static str,
    pub slot: Option<String>,
    pub left: String,
    pub right: String,
    pub first_difference: Option<(u64, u8, u8)>,
    pub differing_bytes: Option<u64>,
    pub image: Option<ImageDifference>,
    pub image_error: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct Difference {
    pub identical: bool,
    pub left_frame: u32,
    pub right_frame: u32,
    pub events: (usize, usize),
    pub resources: (usize, usize),
    pub operations: (usize, usize),
    pub structure: Vec<String>,
    pub first_event: Option<EventDivergence>,
    pub event_count: usize,
    pub moved_events: Vec<EventMove>,
    pub only_left_events: Vec<EventPresence>,
    pub only_right_events: Vec<EventPresence>,
    pub resource_divergences: Vec<ResourceDivergence>,
    pub resource_count: usize,
    pub content_divergences: Vec<ContentDivergence>,
    pub content_count: usize,
    pub only_left: Vec<String>,
    pub only_right: Vec<String>,
}

pub fn compare(
    left: &FrameDigest,
    right: &FrameDigest,
    left_source: &dyn ContentSource,
    right_source: &dyn ContentSource,
    limits: Limits,
) -> Difference {
    let mut difference = Difference {
        left_frame: left.frame,
        right_frame: right.frame,
        events: (left.events.len(), right.events.len()),
        resources: (left.resources.len(), right.resources.len()),
        operations: (left.operations, right.operations),
        ..Difference::default()
    };
    if left.events.len() != right.events.len() {
        difference.structure.push(format!(
            "events left={} right={}",
            left.events.len(),
            right.events.len()
        ));
    }
    if left.operations != right.operations {
        difference.structure.push(format!(
            "operations left={} right={}",
            left.operations, right.operations
        ));
    }
    let mut left_unmatched = Vec::new();
    let mut right_unmatched = Vec::new();
    for step in align_events(left, right) {
        match step {
            align::Step::Matched {
                left: left_index,
                right: right_index,
            } => {
                let fields = field_differences(
                    &left.events[left_index].fields,
                    &right.events[right_index].fields,
                );
                if fields.is_empty() {
                    continue;
                }
                difference.event_count += 1;
                if difference.first_event.is_none() {
                    difference.first_event = Some(EventDivergence {
                        index: left_index,
                        right_index,
                        left: event_display_label(&left.events[left_index]),
                        right: event_display_label(&right.events[right_index]),
                        fields: fields.into_iter().take(limits.divergences).collect(),
                    });
                }
            }
            align::Step::Removed(index) => left_unmatched.push(index),
            align::Step::Inserted(index) => right_unmatched.push(index),
        }
    }
    let mut pending_right: BTreeMap<String, VecDeque<usize>> = BTreeMap::new();
    for index in right_unmatched {
        pending_right
            .entry(event_match_key(&right.events[index]))
            .or_default()
            .push_back(index);
    }
    for left_index in left_unmatched {
        let key = event_match_key(&left.events[left_index]);
        if let Some(right_index) = pending_right.get_mut(&key).and_then(VecDeque::pop_front) {
            let fields = field_differences(
                &left.events[left_index].fields,
                &right.events[right_index].fields,
            );
            difference.moved_events.push(EventMove {
                left_index,
                right_index,
                left: event_display_label(&left.events[left_index]),
                right: event_display_label(&right.events[right_index]),
                fields: fields.into_iter().take(limits.divergences).collect(),
            });
        } else {
            difference.only_left_events.push(EventPresence {
                index: left_index,
                label: event_display_label(&left.events[left_index]),
            });
        }
    }
    let mut right_only: Vec<usize> = pending_right
        .values()
        .flat_map(|queue| queue.iter().copied())
        .collect();
    right_only.sort_unstable();
    for index in right_only {
        difference.only_right_events.push(EventPresence {
            index,
            label: event_display_label(&right.events[index]),
        });
    }
    difference.only_left_events.sort_by_key(|event| event.index);
    difference
        .only_right_events
        .sort_by_key(|event| event.index);
    difference
        .moved_events
        .sort_by_key(|event| event.left_index);
    let left_resources: BTreeMap<String, &ResourceDigest> = left
        .resources
        .iter()
        .map(|resource| (resource.key.label(), resource))
        .collect();
    let right_resources: BTreeMap<String, &ResourceDigest> = right
        .resources
        .iter()
        .map(|resource| (resource.key.label(), resource))
        .collect();
    for (label, left_resource) in &left_resources {
        let Some(right_resource) = right_resources.get(label) else {
            difference.only_left.push(label.clone());
            continue;
        };
        let fields = field_differences(&left_resource.fields, &right_resource.fields);
        if !fields.is_empty() {
            difference.resource_count += 1;
            if difference.resource_divergences.len() < limits.divergences {
                difference.resource_divergences.push(ResourceDivergence {
                    key: label.clone(),
                    fields: fields.into_iter().take(limits.divergences).collect(),
                });
            }
        }
        for stage in [ContentStage::Start, ContentStage::End] {
            let left_stage = left_resource
                .content
                .iter()
                .find(|content| content.stage == stage);
            let right_stage = right_resource
                .content
                .iter()
                .find(|content| content.stage == stage);
            let (Some(left_stage), Some(right_stage)) = (left_stage, right_stage) else {
                if left_stage.is_some() != right_stage.is_some() {
                    difference.content_count += 1;
                    difference.content_divergences.push(ContentDivergence {
                        key: label.clone(),
                        stage: stage.name(),
                        slot: None,
                        left: left_stage
                            .map(|content| content.segments.len().to_string())
                            .unwrap_or_else(|| "absent".to_owned()),
                        right: right_stage
                            .map(|content| content.segments.len().to_string())
                            .unwrap_or_else(|| "absent".to_owned()),
                        first_difference: None,
                        differing_bytes: None,
                        image: None,
                        image_error: None,
                    });
                }
                continue;
            };
            for left_segment in &left_stage.segments {
                let Some(right_segment) = right_stage
                    .segments
                    .iter()
                    .find(|segment| segment.slot == left_segment.slot)
                else {
                    difference.content_count += 1;
                    difference.content_divergences.push(ContentDivergence {
                        key: label.clone(),
                        stage: stage.name(),
                        slot: Some(left_segment.slot.label()),
                        left: format!("{:016x}", left_segment.hash),
                        right: "missing".to_owned(),
                        first_difference: None,
                        differing_bytes: None,
                        image: None,
                        image_error: None,
                    });
                    continue;
                };
                if left_segment.hash == right_segment.hash {
                    continue;
                }
                let comparison = compare_segment(
                    left_source,
                    left_resource.id,
                    left.frame,
                    right_source,
                    right_resource.id,
                    right.frame,
                    stage,
                    left_segment.slot,
                    limits.image,
                );
                if comparison
                    .image
                    .as_ref()
                    .is_some_and(|image| image.within_tolerance)
                {
                    continue;
                }
                difference.content_count += 1;
                difference.content_divergences.push(ContentDivergence {
                    key: label.clone(),
                    stage: stage.name(),
                    slot: Some(left_segment.slot.label()),
                    left: format!("{:016x}", left_segment.hash),
                    right: format!("{:016x}", right_segment.hash),
                    first_difference: comparison.first,
                    differing_bytes: comparison.differing_bytes,
                    image: comparison.image,
                    image_error: comparison.image_error,
                });
            }
            for right_segment in &right_stage.segments {
                if left_stage
                    .segments
                    .iter()
                    .any(|segment| segment.slot == right_segment.slot)
                {
                    continue;
                }
                difference.content_count += 1;
                difference.content_divergences.push(ContentDivergence {
                    key: label.clone(),
                    stage: stage.name(),
                    slot: Some(right_segment.slot.label()),
                    left: "missing".to_owned(),
                    right: format!("{:016x}", right_segment.hash),
                    first_difference: None,
                    differing_bytes: None,
                    image: None,
                    image_error: None,
                });
            }
        }
    }
    for label in right_resources.keys() {
        if !left_resources.contains_key(label) {
            difference.only_right.push(label.clone());
        }
    }
    difference.identical = difference.structure.is_empty()
        && difference.event_count == 0
        && difference.moved_events.is_empty()
        && difference.only_left_events.is_empty()
        && difference.only_right_events.is_empty()
        && difference.resource_count == 0
        && difference.content_count == 0
        && difference.only_left.is_empty()
        && difference.only_right.is_empty();
    difference
}

fn event_match_key(event: &EventDigest) -> String {
    let kind = event
        .fields
        .iter()
        .find(|(name, _)| name == "kind")
        .map_or("", |(_, value)| value.as_str());
    let opcode = event
        .label
        .split(['(', '{', ' '])
        .next()
        .unwrap_or(event.label.as_str());
    format!("{kind}\u{1f}{opcode}")
}

fn event_exact_key(event: &EventDigest) -> String {
    let mut fields: Vec<(&str, &str)> = event
        .fields
        .iter()
        .filter(|(name, _)| !matches!(name.as_str(), "depth" | "operation" | "state"))
        .map(|(name, value)| (name.as_str(), value.as_str()))
        .collect();
    fields.sort_unstable();
    let mut key = event_match_key(event);
    for (name, value) in fields {
        key.push('\u{1e}');
        key.push_str(name);
        key.push('\u{1d}');
        key.push_str(value);
    }
    key
}

fn event_display_label(event: &EventDigest) -> String {
    event
        .fields
        .iter()
        .find(|(name, _)| name == "label")
        .map_or_else(|| event.label.clone(), |(_, value)| value.clone())
}

fn align_events(left: &FrameDigest, right: &FrameDigest) -> Vec<align::Step> {
    let exact_left: Vec<String> = left.events.iter().map(event_exact_key).collect();
    let exact_right: Vec<String> = right.events.iter().map(event_exact_key).collect();
    let coarse_left: Vec<String> = left.events.iter().map(event_match_key).collect();
    let coarse_right: Vec<String> = right.events.iter().map(event_match_key).collect();
    let primary = align::align(&exact_left, &exact_right);
    let mut output = Vec::with_capacity(primary.len());
    let mut left_gap = Vec::new();
    let mut right_gap = Vec::new();
    let flush =
        |left_gap: &mut Vec<usize>, right_gap: &mut Vec<usize>, output: &mut Vec<align::Step>| {
            if left_gap.is_empty() && right_gap.is_empty() {
                return;
            }
            let gap_left: Vec<&str> = left_gap
                .iter()
                .map(|index| coarse_left[*index].as_str())
                .collect();
            let gap_right: Vec<&str> = right_gap
                .iter()
                .map(|index| coarse_right[*index].as_str())
                .collect();
            for step in align::align(&gap_left, &gap_right) {
                output.push(match step {
                    align::Step::Matched {
                        left: left_index,
                        right: right_index,
                    } => align::Step::Matched {
                        left: left_gap[left_index],
                        right: right_gap[right_index],
                    },
                    align::Step::Removed(index) => align::Step::Removed(left_gap[index]),
                    align::Step::Inserted(index) => align::Step::Inserted(right_gap[index]),
                });
            }
            left_gap.clear();
            right_gap.clear();
        };
    for step in primary {
        match step {
            align::Step::Matched { left, right } => {
                flush(&mut left_gap, &mut right_gap, &mut output);
                output.push(align::Step::Matched { left, right });
            }
            align::Step::Removed(index) => left_gap.push(index),
            align::Step::Inserted(index) => right_gap.push(index),
        }
    }
    flush(&mut left_gap, &mut right_gap, &mut output);
    output
}

fn field_differences(
    left: &[(String, String)],
    right: &[(String, String)],
) -> Vec<FieldDifference> {
    let left: BTreeMap<&str, &str> = left
        .iter()
        .map(|(name, value)| (name.as_str(), value.as_str()))
        .collect();
    let right: BTreeMap<&str, &str> = right
        .iter()
        .map(|(name, value)| (name.as_str(), value.as_str()))
        .collect();
    let mut fields: BTreeMap<&str, Option<&str>> = BTreeMap::new();
    for name in left.keys() {
        if right.get(name) != left.get(name) {
            fields.insert(name, left.get(name).copied());
        }
    }
    for name in right.keys() {
        if !left.contains_key(name) {
            fields.insert(name, None);
        }
    }
    fields
        .into_iter()
        .map(|(field, left_value)| {
            let left = left_value.unwrap_or("<absent>");
            let right = right.get(field).copied().unwrap_or("<absent>");
            let (left, right) = first_line(left, right);
            FieldDifference {
                field: field.to_owned(),
                left,
                right,
            }
        })
        .collect()
}

fn first_line<'a>(left: &'a str, right: &'a str) -> (String, String) {
    if left.contains('\n') || right.contains('\n') {
        let mut left_lines = left.lines();
        let mut right_lines = right.lines();
        loop {
            match (left_lines.next(), right_lines.next()) {
                (Some(left), Some(right)) if left == right => continue,
                (Some(left), Some(right)) => {
                    return (format!("line {left:?}"), format!("line {right:?}"));
                }
                (Some(left), None) => return (format!("line {left:?}"), "<absent>".to_owned()),
                (None, Some(right)) => return ("<absent>".to_owned(), format!("line {right:?}")),
                (None, None) => return (String::new(), String::new()),
            }
        }
    }
    (left.to_owned(), right.to_owned())
}

struct SegmentComparison {
    first: Option<(u64, u8, u8)>,
    differing_bytes: Option<u64>,
    image: Option<ImageDifference>,
    image_error: Option<String>,
}

#[allow(clippy::too_many_arguments)]
fn compare_segment(
    left_source: &dyn ContentSource,
    left_id: ObjectId,
    left_frame: u32,
    right_source: &dyn ContentSource,
    right_id: ObjectId,
    right_frame: u32,
    stage: ContentStage,
    slot: ContentSlot,
    options: ImageCompareOptions,
) -> SegmentComparison {
    let (Some(left_data), Some(right_data)) = (
        left_source.segment_bytes(left_id, left_frame, stage, slot),
        right_source.segment_bytes(right_id, right_frame, stage, slot),
    ) else {
        return SegmentComparison {
            first: None,
            differing_bytes: None,
            image: None,
            image_error: None,
        };
    };
    let left_bytes = left_data.bytes();
    let right_bytes = right_data.bytes();
    let mut first = None;
    let mut differing = 0u64;
    let shared = left_bytes.len().min(right_bytes.len());
    for index in 0..shared {
        if left_bytes[index] != right_bytes[index] {
            differing += 1;
            if first.is_none() {
                first = Some((index as u64, left_bytes[index], right_bytes[index]));
            }
        }
    }
    differing += left_bytes.len().abs_diff(right_bytes.len()) as u64;
    let mut image = None;
    let mut image_error = None;
    if matches!(slot, ContentSlot::Image { .. })
        && let (Some(left_shape), Some(right_shape)) = (
            left_source.segment_image(left_id, left_frame, stage, slot),
            right_source.segment_image(right_id, right_frame, stage, slot),
        )
    {
        let left_view = ImageView::new(
            left_shape.format,
            left_shape.aspect,
            left_shape.extent,
            left_shape.row_pitch,
            left_bytes,
        );
        let right_view = ImageView::new(
            right_shape.format,
            right_shape.aspect,
            right_shape.extent,
            right_shape.row_pitch,
            right_bytes,
        );
        match (left_view, right_view) {
            (Ok(left_view), Ok(right_view)) => {
                match lampas_image::compare_images(&left_view, &right_view, options) {
                    Ok(difference) => image = Some(difference),
                    Err(error) => image_error = Some(error.to_string()),
                }
            }
            (Err(error), _) | (_, Err(error)) => image_error = Some(error.to_string()),
        }
    }
    if image_error.is_none() {
        image_error = left_source
            .segment_diagnostic(left_id, left_frame, stage, slot)
            .or_else(|| right_source.segment_diagnostic(right_id, right_frame, stage, slot))
            .map(|reason| format!("content slicing failed: {reason}"));
    }
    SegmentComparison {
        first,
        differing_bytes: Some(differing),
        image,
        image_error,
    }
}

pub fn content_digest(stage: ContentStage, slot: ContentSlot, bytes: &[u8]) -> ContentDigest {
    ContentDigest {
        stage,
        segments: vec![ContentSegment {
            slot,
            bytes: bytes.len() as u64,
            hash: hash(bytes),
        }],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    #[derive(Default)]
    struct Source {
        segments: BTreeMap<(u32, u32, u8, ContentSlot), Vec<u8>>,
    }

    impl ContentSource for Source {
        fn segment_bytes(
            &self,
            resource: ObjectId,
            frame: u32,
            stage: ContentStage,
            slot: ContentSlot,
        ) -> Option<ContentData<'_>> {
            self.segments
                .get(&(resource.raw(), frame, stage.code(), slot))
                .map(|bytes| ContentData::Borrowed(bytes.as_slice()))
        }
    }

    fn resource_digest(
        id: u32,
        kind: &str,
        value: &str,
        content: Option<Vec<u8>>,
    ) -> ResourceDigest {
        named_resource(id, kind, "", value, content)
    }

    fn named_resource(
        id: u32,
        kind: &str,
        name: &str,
        value: &str,
        content: Option<Vec<u8>>,
    ) -> ResourceDigest {
        let content = content
            .map(|bytes| {
                vec![content_digest(
                    ContentStage::End,
                    ContentSlot::Resource,
                    &bytes,
                )]
            })
            .unwrap_or_default();
        ResourceDigest {
            id: ObjectId::from_raw(id),
            key: ResourceKey {
                kind: kind.to_owned(),
                name: name.to_owned(),
                occurrence: 0,
                presented: false,
            },
            fields: vec![("value".to_owned(), value.to_owned())],
            content,
        }
    }

    fn digest(resources: Vec<ResourceDigest>, events: Vec<EventDigest>) -> FrameDigest {
        FrameDigest {
            frame: 1,
            events,
            resources,
            operations: 1,
        }
    }

    fn event(field: &str, value: &str) -> EventDigest {
        EventDigest {
            id: 1,
            label: "draw".to_owned(),
            fields: vec![(field.to_owned(), value.to_owned())],
        }
    }

    fn labeled_event(kind: &str, label: &str, value: &str) -> EventDigest {
        EventDigest {
            id: 1,
            label: label.to_owned(),
            fields: vec![
                ("kind".to_owned(), kind.to_owned()),
                ("value".to_owned(), value.to_owned()),
            ],
        }
    }

    #[test]
    fn compare_aligns_inserted_and_removed_events_without_cascading_field_differences() {
        let source = Source::default();
        let left = digest(
            Vec::new(),
            vec![
                labeled_event("draw", "Draw", "vertices(3)"),
                labeled_event("clear", "Clear", "color(0,0,0,1)"),
            ],
        );
        let right = digest(
            Vec::new(),
            vec![
                labeled_event("draw", "Draw", "vertices(3)"),
                labeled_event("dispatch", "Dispatch", "groups(1,1,1)"),
                labeled_event("clear", "Clear", "color(0,0,0,1)"),
            ],
        );
        let difference = compare(&left, &right, &source, &source, Limits::default());
        assert!(!difference.identical);
        assert_eq!(difference.event_count, 0);
        assert!(difference.moved_events.is_empty());
        assert!(difference.only_left_events.is_empty());
        assert_eq!(difference.only_right_events.len(), 1);
        assert_eq!(difference.only_right_events[0].index, 1);
        assert_eq!(difference.only_right_events[0].label, "Dispatch");
        let reverse = compare(&right, &left, &source, &source, Limits::default());
        assert_eq!(reverse.only_left_events.len(), 1);
        assert_eq!(reverse.only_left_events[0].index, 1);
        assert!(reverse.only_right_events.is_empty());
    }

    #[test]
    fn compare_matches_shifted_events_and_reports_their_field_differences() {
        let source = Source::default();
        let left = digest(
            Vec::new(),
            vec![labeled_event("draw", "Draw", "vertices(3)")],
        );
        let right = digest(
            Vec::new(),
            vec![
                labeled_event("marker", "Marker", "begin"),
                labeled_event("draw", "Draw", "vertices(6)"),
            ],
        );
        let difference = compare(&left, &right, &source, &source, Limits::default());
        assert_eq!(difference.event_count, 1);
        let first = difference.first_event.expect("shifted draw divergence");
        assert_eq!(first.index, 0);
        assert_eq!(first.right_index, 1);
        assert_eq!(first.fields[0].field, "value");
        assert_eq!(first.fields[0].left, "vertices(3)");
        assert_eq!(first.fields[0].right, "vertices(6)");
        assert_eq!(difference.only_right_events.len(), 1);
        assert_eq!(difference.only_right_events[0].label, "Marker");
    }

    #[test]
    fn compare_reports_moved_events_without_insert_remove_noise() {
        let source = Source::default();
        let left = digest(
            Vec::new(),
            vec![
                labeled_event("draw", "Draw", "vertices(3)"),
                labeled_event("dispatch", "Dispatch", "groups(1,1,1)"),
                labeled_event("clear", "Clear", "color(0,0,0,1)"),
            ],
        );
        let right = digest(
            Vec::new(),
            vec![
                labeled_event("draw", "Draw", "vertices(3)"),
                labeled_event("clear", "Clear", "color(0,0,0,1)"),
                labeled_event("dispatch", "Dispatch", "groups(1,1,1)"),
            ],
        );
        let difference = compare(&left, &right, &source, &source, Limits::default());
        assert!(!difference.identical);
        assert!(difference.only_left_events.is_empty());
        assert!(difference.only_right_events.is_empty());
        assert_eq!(difference.moved_events.len(), 1);
        assert_eq!(difference.moved_events[0].left_index, 1);
        assert_eq!(difference.moved_events[0].right_index, 2);
        assert_eq!(difference.moved_events[0].left, "Dispatch");
        assert!(difference.moved_events[0].fields.is_empty());
    }

    #[test]
    fn compare_reports_structural_event_resource_and_content_differences() {
        let mut left_source = Source::default();
        let mut right_source = Source::default();
        let slot = ContentSlot::Resource;
        left_source
            .segments
            .insert((1, 1, ContentStage::End.code(), slot), vec![1, 2, 3, 4]);
        right_source
            .segments
            .insert((1, 1, ContentStage::End.code(), slot), vec![1, 9, 3, 4]);
        let left = digest(
            vec![resource_digest(1, "buffer", "64", Some(vec![1, 2, 3, 4]))],
            vec![event("draw", "vertices(3)")],
        );
        let right = digest(
            vec![resource_digest(1, "buffer", "128", Some(vec![1, 9, 3, 4]))],
            vec![event("draw", "vertices(4)")],
        );
        let difference = compare(
            &left,
            &right,
            &left_source,
            &right_source,
            Limits::default(),
        );
        assert!(!difference.identical);
        assert_eq!(difference.event_count, 1);
        assert_eq!(difference.resource_count, 1);
        assert_eq!(difference.content_count, 1);
        let first = difference.first_event.expect("first event");
        assert_eq!(first.left, "draw");
        assert_eq!(first.fields[0].field, "draw");
        assert_eq!(first.fields[0].left, "vertices(3)");
        assert_eq!(difference.resource_divergences[0].fields[0].field, "value");
        let content = &difference.content_divergences[0];
        assert_eq!(content.slot.as_deref(), Some("resource"));
        assert_eq!(content.first_difference, Some((1, 2, 9)));
    }

    #[test]
    fn compare_reports_only_left_and_only_right_resources() {
        let source = Source::default();
        let left = digest(
            vec![
                resource_digest(1, "buffer", "64", None),
                named_resource(2, "texture2d", "left", "4x4", None),
            ],
            Vec::new(),
        );
        let right = digest(
            vec![
                resource_digest(1, "buffer", "64", None),
                named_resource(3, "texture2d", "right", "8x8", None),
            ],
            Vec::new(),
        );
        let difference = compare(&left, &right, &source, &source, Limits::default());
        assert!(!difference.identical);
        assert_eq!(difference.only_left, vec!["texture2d:\"left\"#0"]);
        assert_eq!(difference.only_right, vec!["texture2d:\"right\"#0"]);
    }

    #[test]
    fn compare_marks_identical_digests_without_differences() {
        let source = Source::default();
        let sample = digest(
            vec![resource_digest(1, "buffer", "64", Some(vec![1, 2, 3, 4]))],
            vec![event("draw", "vertices(3)")],
        );
        let difference = compare(&sample, &sample, &source, &source, Limits::default());
        assert!(difference.identical);
        assert_eq!(difference.events, (1, 1));
        assert_eq!(difference.resources, (1, 1));
        assert_eq!(difference.operations, (1, 1));
    }

    #[test]
    fn catalog_labels_resources_by_kind_name_and_occurrence() {
        let catalog = Catalog::build(
            vec![
                (
                    ObjectId::from_raw(1),
                    "buffer".to_owned(),
                    "vertex".to_owned(),
                ),
                (
                    ObjectId::from_raw(2),
                    "buffer".to_owned(),
                    "vertex".to_owned(),
                ),
                (
                    ObjectId::from_raw(3),
                    "image".to_owned(),
                    "target".to_owned(),
                ),
            ],
            Some(ObjectId::from_raw(3)),
        );
        assert_eq!(catalog.label(ObjectId::from_raw(1)), "buffer:\"vertex\"#0");
        assert_eq!(catalog.label(ObjectId::from_raw(2)), "buffer:\"vertex\"#1");
        assert_eq!(
            catalog.label(ObjectId::from_raw(3)),
            "image (presented this frame)"
        );
        assert_eq!(catalog.label(ObjectId::NONE), "none");
        assert_eq!(
            catalog.canonical("resource ObjectId(2) target #3"),
            "resource buffer:\"vertex\"#1 target image (presented this frame)"
        );
        assert_eq!(
            catalog.canonical("buffer:\"vertex\"#0 buffer#1 target image (presented this frame)"),
            "buffer:\"vertex\"#0 buffer#1 target image (presented this frame)"
        );
        assert_eq!(
            catalog.canonical("name \"mesh#1\" mask 0x#1 #1 sampleMask=0xffffffff"),
            "name \"mesh#1\" mask 0x#1 buffer:\"vertex\"#0 sampleMask=0xffffffff"
        );
        assert_eq!(
            catalog.canonical("resource#2 masked#9 template #1x #1_2"),
            "resource#2 masked#9 template #1x #1_2"
        );
    }
}
