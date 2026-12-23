use std::collections::BTreeMap;

use serde::Serialize;

use crate::view::ValidationView;

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ProfilePhaseView {
    pub name: String,
    pub nanos: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ProfileSpanView {
    pub event: u32,
    pub kind: String,
    pub depth: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pass: Option<u32>,
    pub label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub nanos: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub share: Option<f64>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub counters: BTreeMap<String, u64>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct GpuProfileView {
    pub total_nanos: f64,
    pub measured: usize,
    pub spans: Vec<ProfileSpanView>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub diagnostics: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub capabilities: Vec<crate::view::ReplayCapabilityView>,
}

impl GpuProfileView {
    pub fn new(profile: &godray_model::profile::GpuProfile) -> Self {
        let spans = profile
            .spans
            .iter()
            .map(|span| ProfileSpanView {
                event: span.event,
                kind: span.kind.name().to_owned(),
                depth: span.depth,
                pass: span.pass,
                label: span.label.clone(),
                nanos: span.nanos,
                share: span
                    .nanos
                    .filter(|_| profile.total_nanos > 0.0)
                    .map(|nanos| nanos / profile.total_nanos * 100.0),
                counters: span
                    .counters
                    .iter()
                    .map(|counter| (counter.name().to_owned(), counter.value))
                    .collect(),
            })
            .collect();
        Self {
            total_nanos: profile.total_nanos,
            measured: profile.measured,
            spans,
            diagnostics: profile.diagnostics.clone(),
            capabilities: Vec::new(),
        }
    }

    pub fn with_capabilities(
        mut self,
        capabilities: Vec<crate::view::ReplayCapabilityView>,
    ) -> Self {
        self.capabilities = capabilities;
        self
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ProfileView {
    pub frame: u32,
    pub phases: Vec<ProfilePhaseView>,
    pub total_nanos: u64,
    pub commands: usize,
    pub resources: usize,
    pub submissions: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub validation: Option<ValidationView>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gpu: Option<GpuProfileView>,
}

impl ProfileView {
    pub fn new(
        frame: u32,
        phases: impl IntoIterator<Item = (&'static str, u64)>,
        total_nanos: u64,
        commands: usize,
        resources: usize,
        submissions: usize,
        validation: Option<ValidationView>,
        gpu: Option<GpuProfileView>,
    ) -> Self {
        Self {
            frame,
            phases: phases
                .into_iter()
                .map(|(name, nanos)| ProfilePhaseView {
                    name: name.to_owned(),
                    nanos,
                })
                .collect(),
            total_nanos,
            commands,
            resources,
            submissions,
            validation,
            gpu,
        }
    }

    pub fn gpu_only(frame: u32, profile: &godray_model::profile::GpuProfile) -> Self {
        Self {
            frame,
            phases: Vec::new(),
            total_nanos: 0,
            commands: 0,
            resources: 0,
            submissions: 0,
            validation: None,
            gpu: Some(GpuProfileView::new(profile)),
        }
    }

    pub fn with_validation(mut self, validation: Option<ValidationView>) -> Self {
        self.validation = validation;
        self
    }
}
