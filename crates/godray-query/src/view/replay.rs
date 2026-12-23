use serde::Serialize;

use crate::view::ValidationView;
use crate::view::image::ImageDifferenceView;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum ReplayCompareState {
    Identical,
    Equivalent,
    Differs,
    Unproven,
    Skipped,
    NotApplicable,
    Unavailable,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ReplayImageView {
    pub resource: u32,
    pub width: u32,
    pub height: u32,
    pub format: String,
    pub aspect: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ReplayFirstDifferenceView {
    pub resource: u32,
    pub offset: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ReplayImageDifferenceView {
    pub resource: u32,
    pub slot: String,
    #[serde(flatten)]
    pub image: ImageDifferenceView,
}

impl ReplayImageDifferenceView {
    pub fn new(record: &godray_image::ImageDifferenceRecord) -> Self {
        Self {
            resource: record.resource,
            slot: format!(
                "{} mip={} layer={} sample={}",
                record.aspect.name(),
                record.mip_level,
                record.array_layer,
                record.sample
            ),
            image: ImageDifferenceView::from(&record.difference),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ReplayDifferenceView {
    pub resource: u32,
    pub differing: u64,
    pub compared: u64,
    pub max_difference: u8,
    pub first_difference: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct ReplayCoverageView {
    pub uncovered_resources: usize,
    pub uncovered_bytes: u64,
    pub uncaptured_resources: usize,
    pub uncaptured_bytes: u64,
    pub end_only_resources: usize,
    pub end_only_bytes: u64,
    pub unreadable_bytes: u64,
    pub unverified_bytes: u64,
    pub unproven_bytes: u64,
    pub discarded_bytes: u64,
    pub relocated_bytes: u64,
    pub nondeterministic_bytes: u64,
    pub unordered_bytes: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ReplayCompareView {
    pub state: ReplayCompareState,
    pub resources: usize,
    pub bytes: u64,
    pub differing_bytes: u64,
    pub tolerated_bytes: u64,
    pub differing_resources: usize,
    pub max_difference: u8,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub first_difference: Option<ReplayFirstDifferenceView>,
    pub differences: Vec<ReplayDifferenceView>,
    pub images: Vec<ReplayImageDifferenceView>,
    pub coverage: ReplayCoverageView,
}

impl ReplayCompareView {
    pub fn new(state: ReplayCompareState, resources: usize, bytes: u64) -> Self {
        Self {
            state,
            resources,
            bytes,
            differing_bytes: 0,
            tolerated_bytes: 0,
            differing_resources: 0,
            max_difference: 0,
            first_difference: None,
            differences: Vec::new(),
            images: Vec::new(),
            coverage: ReplayCoverageView::default(),
        }
    }

    pub fn with_differing(
        mut self,
        differing_bytes: u64,
        differences: Vec<ReplayDifferenceView>,
    ) -> Self {
        self.differing_bytes = differing_bytes;
        self.differing_resources = differences.len();
        self.max_difference = differences
            .iter()
            .map(|difference| difference.max_difference)
            .max()
            .unwrap_or(0);
        self.first_difference = differences
            .first()
            .map(|difference| ReplayFirstDifferenceView {
                resource: difference.resource,
                offset: difference.first_difference,
            });
        self.differences = differences;
        self
    }

    pub fn with_first_difference(
        mut self,
        first_difference: Option<ReplayFirstDifferenceView>,
    ) -> Self {
        self.first_difference = first_difference;
        self
    }

    pub fn with_coverage(mut self, coverage: ReplayCoverageView) -> Self {
        self.coverage = coverage;
        self
    }

    pub fn with_tolerated(mut self, tolerated_bytes: u64) -> Self {
        self.tolerated_bytes = tolerated_bytes;
        self
    }

    pub fn with_images(mut self, images: Vec<ReplayImageDifferenceView>) -> Self {
        self.images = images;
        self
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct ReplayQueryView {
    pub verified: usize,
    pub mismatched: usize,
    pub unavailable: usize,
    pub superseded: usize,
    pub not_reproducible: usize,
    pub skipped_commands: usize,
}

impl ReplayQueryView {
    pub fn is_empty(&self) -> bool {
        self.verified == 0
            && self.mismatched == 0
            && self.unavailable == 0
            && self.superseded == 0
            && self.not_reproducible == 0
            && self.skipped_commands == 0
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ReplayCapabilityView {
    pub api: &'static str,
    pub code: &'static str,
    pub capability: &'static str,
    pub subject: String,
    pub requirement: &'static str,
    pub action: &'static str,
    pub severity: &'static str,
    pub message: String,
}

impl From<&godray_model::capability::CapabilityDiagnostic> for ReplayCapabilityView {
    fn from(diagnostic: &godray_model::capability::CapabilityDiagnostic) -> Self {
        Self {
            api: diagnostic.api.name(),
            code: diagnostic.code,
            capability: diagnostic.capability,
            subject: diagnostic.subject.clone(),
            requirement: diagnostic.requirement.name(),
            action: diagnostic.action.name(),
            severity: diagnostic.severity.name(),
            message: diagnostic.message.clone(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ReplayView {
    pub path: String,
    pub api: &'static str,
    pub frame: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub boundary: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image: Option<ReplayImageView>,
    pub compare: ReplayCompareView,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub queries: Option<ReplayQueryView>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub validation: Option<ValidationView>,
    pub warnings: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub capabilities: Vec<ReplayCapabilityView>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub overrides: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output: Option<String>,
}

impl ReplayView {
    pub fn new(
        path: impl Into<String>,
        api: &'static str,
        frame: u32,
        compare: ReplayCompareView,
    ) -> Self {
        Self {
            path: path.into(),
            api,
            frame,
            boundary: None,
            image: None,
            compare,
            queries: None,
            validation: None,
            warnings: Vec::new(),
            capabilities: Vec::new(),
            overrides: Vec::new(),
            output: None,
        }
    }

    pub fn with_boundary(mut self, boundary: Option<u32>) -> Self {
        self.boundary = boundary;
        self
    }

    pub fn with_image(mut self, image: Option<ReplayImageView>) -> Self {
        self.image = image;
        self
    }

    pub fn with_queries(mut self, queries: Option<ReplayQueryView>) -> Self {
        self.queries = queries;
        self
    }

    pub fn with_validation(mut self, validation: Option<ValidationView>) -> Self {
        self.validation = validation;
        self
    }

    pub fn with_warnings(mut self, warnings: Vec<String>) -> Self {
        self.warnings = warnings;
        self
    }

    pub fn with_capabilities(mut self, capabilities: Vec<ReplayCapabilityView>) -> Self {
        self.capabilities = capabilities;
        self
    }

    pub fn with_overrides(mut self, overrides: Vec<String>) -> Self {
        self.overrides = overrides;
        self
    }

    pub fn with_output(mut self, output: Option<String>) -> Self {
        self.output = output;
        self
    }
}
