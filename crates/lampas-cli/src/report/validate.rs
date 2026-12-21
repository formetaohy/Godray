use super::*;

pub struct Validation {
    pub api: &'static str,
    pub chunks: u64,
    pub raw_bytes: u64,
    pub stored_bytes: u64,
    pub compressed_chunks: u64,
    pub ratio: f64,
    pub resources: usize,
    pub content_bytes: u64,
    pub content_resources: usize,
    pub content_capture: lampas_model::ContentCaptureStats,
    pub dedup_blocks: u64,
    pub dedup_raw_bytes: u64,
    pub dedup_stored_bytes: u64,
    pub dedup_references: u64,
    pub dedup_reused_blocks: u64,
    pub dedup_reused_bytes: u64,
    pub events: usize,
    pub submissions: usize,
    pub presents: usize,
    pub warnings: usize,
    pub frame_warnings: usize,
    pub categories: Vec<(&'static str, u64)>,
    pub blockers: Vec<String>,
    pub warning_text: Vec<String>,
    pub unverifiable_features: usize,
}

impl Validation {
    pub fn of(capture: &Capture, frame: &Frame) -> Self {
        let stats = capture.stats;
        Self {
            api: stats.api.name(),
            chunks: stats.chunks,
            raw_bytes: stats.stream.raw_bytes,
            stored_bytes: stats.stream.stored_bytes,
            compressed_chunks: stats.stream.compressed_chunks,
            ratio: stats.ratio(),
            resources: capture.objects.len(),
            content_bytes: capture.content_bytes(),
            content_resources: capture.content_count(),
            content_capture: capture.content_capture_stats(),
            dedup_blocks: stats.stream.dedup_blocks,
            dedup_raw_bytes: stats.stream.dedup_raw_bytes,
            dedup_stored_bytes: stats.stream.dedup_stored_bytes,
            dedup_references: stats.stream.dedup_references,
            dedup_reused_blocks: stats.stream.dedup_reused_blocks,
            dedup_reused_bytes: stats.stream.dedup_reused_bytes,
            events: frame.events.len(),
            submissions: capture
                .frame_ops
                .iter()
                .filter(|operation| matches!(operation, FrameOp::Submit(_)))
                .count(),
            presents: capture
                .frame_ops
                .iter()
                .filter(|operation| matches!(operation, FrameOp::Present(_)))
                .count(),
            warnings: capture.warnings.len(),
            frame_warnings: frame.warnings.len(),
            categories: lampas_format::Category::ALL
                .into_iter()
                .map(|category| (category.name(), stats.category(category)))
                .collect(),
            blockers: capture.blockers.clone(),
            warning_text: capture.warnings.clone(),
            unverifiable_features: capture.unknown_features().len(),
        }
    }
}

pub fn validate(validation: &Validation, path: &Path) -> String {
    let mut out = String::new();
    out.push_str(&format!("valid {}\n", path.display()));
    out.push_str(&format!("api {}\n", validation.api));
    out.push_str(&format!("chunks {}\n", validation.chunks));
    out.push_str(&format!(
        "raw {} stored {} ratio {}%\n",
        bytes(validation.raw_bytes),
        bytes(validation.stored_bytes),
        decimal(validation.ratio * 100.0, 1)
    ));
    if validation.compressed_chunks > 0 {
        out.push_str(&format!("compressed {}\n", validation.compressed_chunks));
    }
    out.push_str(&format!("resources {}\n", validation.resources));
    if validation.content_resources > 0 || validation.content_bytes > 0 {
        out.push_str(&format!(
            "content {} {}\n",
            validation.content_resources,
            bytes(validation.content_bytes)
        ));
    }
    if validation.content_capture != lampas_model::ContentCaptureStats::default() {
        out.push_str(&format!(
            "contentCapture {}\n",
            validation.content_capture.summary()
        ));
    }
    if validation.dedup_blocks > 0
        || validation.dedup_references > 0
        || validation.dedup_raw_bytes > 0
        || validation.dedup_stored_bytes > 0
        || validation.dedup_reused_blocks > 0
    {
        out.push_str(&format!(
            "contentDedup blocks={} references={} reusedBlocks={} rawBytes={} storedBytes={} savedBytes={}\n",
            validation.dedup_blocks,
            validation.dedup_references,
            validation.dedup_reused_blocks,
            validation.dedup_raw_bytes,
            validation.dedup_stored_bytes,
            if validation.dedup_references > 0 {
                validation.dedup_reused_bytes
            } else {
                validation
                    .content_bytes
                    .saturating_sub(validation.dedup_raw_bytes)
            }
        ));
    }
    if validation.events > 0 {
        out.push_str(&format!("events {}\n", validation.events));
    }
    if validation.submissions > 0 || validation.presents > 0 {
        out.push_str(&format!(
            "submits {} presents {}\n",
            validation.submissions, validation.presents
        ));
    }
    if validation.warnings > 0 {
        out.push_str(&format!("warnings {}\n", validation.warnings));
    }
    if validation.frame_warnings > 0 {
        out.push_str(&format!("frameWarnings {}\n", validation.frame_warnings));
    }
    if validation.unverifiable_features > 0 {
        out.push_str(&format!(
            "unverifiableFeatures {}\n",
            validation.unverifiable_features
        ));
    }
    let categories = validation
        .categories
        .iter()
        .filter(|(_, chunks)| *chunks > 0)
        .map(|(category, chunks)| format!("{category}={chunks}"))
        .collect::<Vec<_>>();
    if !categories.is_empty() {
        out.push_str(&format!("categories {}\n", categories.join(" ")));
    }
    for blocker in &validation.blockers {
        out.push_str(&format!("blocker {}\n", quote(blocker)));
    }
    for warning in &validation.warning_text {
        out.push_str(&format!("warning {}\n", quote(warning)));
    }
    out
}
