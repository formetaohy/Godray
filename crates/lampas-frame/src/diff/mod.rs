use std::collections::BTreeMap;

use lampas_core::ObjectId;
use lampas_image::{ImageAspect, ImageCompareOptions, ImageDifference, ImageView, PixelFormat};
use lampas_model::ContentStage;
use xxhash_rust::xxh3::xxh3_64;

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

pub trait ContentSource {
    fn segment_bytes(
        &self,
        resource: ObjectId,
        frame: u32,
        stage: ContentStage,
        slot: ContentSlot,
    ) -> Option<&[u8]>;

    fn segment_image(
        &self,
        _resource: ObjectId,
        _frame: u32,
        _stage: ContentStage,
        _slot: ContentSlot,
    ) -> Option<ImageShape> {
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
    pub left: String,
    pub right: String,
    pub fields: Vec<FieldDifference>,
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
    for (index, (left_event, right_event)) in
        left.events.iter().zip(right.events.iter()).enumerate()
    {
        let fields = field_differences(&left_event.fields, &right_event.fields);
        if fields.is_empty() {
            continue;
        }
        difference.event_count += 1;
        if difference.first_event.is_none() {
            difference.first_event = Some(EventDivergence {
                index,
                left: left_event.label.clone(),
                right: right_event.label.clone(),
                fields: fields.into_iter().take(limits.divergences).collect(),
            });
        }
    }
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
        && difference.resource_count == 0
        && difference.content_count == 0
        && difference.only_left.is_empty()
        && difference.only_right.is_empty();
    difference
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
    let (Some(left_bytes), Some(right_bytes)) = (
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
        ) -> Option<&[u8]> {
            self.segments
                .get(&(resource.raw(), frame, stage.code(), slot))
                .map(Vec::as_slice)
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
