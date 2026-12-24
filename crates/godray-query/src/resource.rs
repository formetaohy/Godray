use std::collections::BTreeSet;

use godray_core::ObjectId;

use crate::adapter::format::quote;
use crate::listing::{Listing, vocabulary};

const FAMILIES: &[&str] = &[
    "buffer",
    "texture",
    "view",
    "sampler",
    "shader",
    "pipeline",
    "pass",
    "framebuffer",
    "descriptor",
    "layout",
    "memory",
    "command",
    "query",
    "acceleration",
    "tensor",
    "video",
    "semaphore",
    "fence",
    "event",
    "swapchain",
    "state",
    "device",
];

const ALIASES: &[(&str, &str)] = &[
    ("image", "texture"),
    ("image-view", "texture-view"),
    ("rtas", "acceleration"),
    ("icb", "indirect-command-buffer"),
    ("heap", "memory"),
];

pub fn normalize_kind(kind: &str) -> String {
    kind.trim().to_ascii_lowercase().replace([' ', '_'], "-")
}

fn resolve_filter(filter: &str) -> String {
    let normalized = normalize_kind(filter);
    ALIASES
        .iter()
        .find(|(alias, _)| *alias == normalized)
        .map_or(normalized, |(_, canonical)| (*canonical).to_owned())
}

pub fn family(kind: &str) -> &str {
    let kind = kind.strip_prefix("vk-").unwrap_or(kind);
    if kind == "texture-view" || kind == "image-view" || kind == "buffer-view" {
        return "view";
    }
    if FAMILIES.contains(&kind) {
        return kind;
    }
    if kind == "render-pass" {
        return "pass";
    }
    if kind.starts_with("texture") {
        return "texture";
    }
    if kind.starts_with("buffer") {
        return "buffer";
    }
    if kind.starts_with("image") {
        return "texture";
    }
    if kind.starts_with("command") || kind.starts_with("indirect") || kind == "meta-command" {
        return "command";
    }
    if kind.starts_with("descriptor") {
        return "descriptor";
    }
    if kind.ends_with("pipeline") || kind == "state-object" {
        return "pipeline";
    }
    if kind.starts_with("pipeline")
        || kind.ends_with("-layout")
        || kind == "root-signature"
        || kind == "input-layout"
    {
        return "layout";
    }
    if kind.ends_with("function-table") || kind == "library" || kind == "function" {
        return "shader";
    }
    if kind.starts_with("video") {
        return "video";
    }
    if kind.starts_with("acceleration") || kind == "micromap" {
        return "acceleration";
    }
    if kind.starts_with("tensor") {
        return "tensor";
    }
    if kind.starts_with("query") {
        return "query";
    }
    if kind.starts_with("sampler") {
        return "sampler";
    }
    if kind.ends_with("-view") {
        return "view";
    }
    kind
}

fn matches(filter: &str, kind: &str) -> bool {
    filter == kind || family(filter) == family(kind)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResourceRow {
    pub id: ObjectId,
    pub kind: String,
    pub name: String,
    pub detail: String,
}

impl ResourceRow {
    pub fn new(
        id: ObjectId,
        kind: impl AsRef<str>,
        name: impl Into<String>,
        detail: impl Into<String>,
    ) -> Self {
        Self {
            id,
            kind: normalize_kind(kind.as_ref()),
            name: name.into(),
            detail: detail.into(),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Resources {
    rows: Vec<ResourceRow>,
}

impl Resources {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(
        &mut self,
        id: ObjectId,
        kind: impl AsRef<str>,
        name: impl Into<String>,
        detail: impl Into<String>,
    ) {
        self.rows.push(ResourceRow::new(id, kind, name, detail));
    }

    pub fn text(&self, kinds: &[String], limit: Option<usize>) -> Result<String, String> {
        let filters = kinds
            .iter()
            .map(|kind| resolve_filter(kind))
            .collect::<Vec<_>>();
        let known = self
            .rows
            .iter()
            .map(|row| row.kind.clone())
            .collect::<BTreeSet<_>>();
        for filter in &filters {
            let resolvable = known.iter().any(|kind| matches(filter, kind))
                || FAMILIES.contains(&filter.as_str());
            if !resolvable {
                return Err(format!(
                    "unknown resource kind {filter:?}; this capture holds {}; families {}",
                    vocabulary(known.iter().cloned()),
                    vocabulary(known.iter().map(|kind| family(kind).to_owned()))
                ));
            }
        }
        let mut listing = Listing::new("resources", "id kind label detail")
            .limit(limit)
            .available(self.rows.len());
        for row in &self.rows {
            if !filters.is_empty() && !filters.iter().any(|filter| matches(filter, &row.kind)) {
                continue;
            }
            listing.row(|| {
                format!(
                    "{} {} {} {}",
                    row.id.raw(),
                    row.kind,
                    if row.name.is_empty() {
                        "-".to_owned()
                    } else {
                        quote(&row.name)
                    },
                    row.detail
                )
            });
        }
        Ok(listing.text())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Resources {
        let mut resources = Resources::new();
        resources.push(ObjectId::from_raw(2), "command buffer", "", "level=0");
        resources.push(ObjectId::from_raw(7), "buffer", "", "size=1KiB");
        resources.push(ObjectId::from_raw(29), "image", "", "size=500x500");
        resources
    }

    fn listed(resources: &Resources, kind: &str) -> String {
        resources.text(&[kind.to_owned()], None).unwrap()
    }

    #[test]
    fn views_never_join_the_texture_family() {
        let mut resources = Resources::new();
        resources.push(ObjectId::from_raw(29), "image", "", "size=500x500");
        resources.push(ObjectId::from_raw(32), "image view", "", "image=#29");
        let views = listed(&resources, "texture-view");
        assert!(views.contains("32 image-view"), "{views}");
        assert!(!views.contains("29 image "), "{views}");
        let textures = listed(&resources, "texture");
        assert!(textures.contains("29 image"), "{textures}");
        assert!(!textures.contains("32 image-view"), "{textures}");
    }

    #[test]
    fn kinds_are_families_not_substrings() {
        let resources = sample();
        let buffer = listed(&resources, "buffer");
        assert!(buffer.contains("7 buffer"), "{buffer}");
        assert!(!buffer.contains("command-buffer"), "{buffer}");
        let command = listed(&resources, "command");
        assert!(command.contains("2 command-buffer"), "{command}");
        assert!(!command.contains("7 buffer"), "{command}");
    }

    #[test]
    fn texture_family_covers_every_backend_spelling() {
        let resources = sample();
        for kind in [
            "image",
            "texture",
            "texture2d",
            "texture2d-array",
            "texturecube",
        ] {
            let text = listed(&resources, kind);
            assert!(text.contains("29 image"), "{kind}: {text}");
        }
    }

    #[test]
    fn unknown_kind_fails_fast_and_names_the_vocabulary() {
        let error = sample().text(&["bogus".to_owned()], None).unwrap_err();
        assert!(error.contains("unknown resource kind \"bogus\""), "{error}");
        assert!(error.contains("buffer"), "{error}");
    }

    #[test]
    fn filtered_text_reports_the_summary_count() {
        let text = listed(&sample(), "texture");
        assert!(text.contains("resources 1 of 3"), "{text}");
    }

    #[test]
    fn limit_truncates_rows_and_keeps_the_total_visible() {
        let text = sample().text(&["buffer".to_owned()], Some(1)).unwrap();
        assert!(!text.contains("more "), "{text}");
        let text = sample().text(&[], Some(2)).unwrap();
        assert!(text.contains("more 1\n"), "{text}");
        assert!(text.contains("resources 3\n"), "{text}");
    }

    #[test]
    fn empty_listing_reports_zero_without_a_header() {
        let text = Resources::new().text(&[], None).unwrap();
        assert_eq!(text, "resources 0\n");
    }
}
