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
    pub fn new(profile: &lampas_model::profile::GpuProfile) -> Self {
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

    pub fn gpu_only(frame: u32, profile: &lampas_model::profile::GpuProfile) -> Self {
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

#[cfg(test)]
mod tests {
    use super::*;
    use lampas_model::profile::{CounterValue, GpuProfile, ProfileKind, ProfileSpan};

    #[test]
    fn profile_view_reports_phases_spans_and_validation() {
        let gpu = GpuProfile::new(vec![
            ProfileSpan {
                event: 1,
                kind: ProfileKind::Pass,
                depth: 0,
                pass: None,
                label: "pass".to_owned(),
                nanos: Some(100.0),
                counters: Vec::new(),
            },
            ProfileSpan {
                event: 2,
                kind: ProfileKind::Draw,
                depth: 1,
                pass: Some(1),
                label: "draw".to_owned(),
                nanos: Some(60.0),
                counters: vec![CounterValue::new(
                    lampas_model::profile::PipelineCounter::FragmentShaderInvocations,
                    128,
                )],
            },
            ProfileSpan {
                event: 3,
                kind: ProfileKind::Copy,
                depth: 0,
                pass: None,
                label: "copy".to_owned(),
                nanos: None,
                counters: Vec::new(),
            },
        ]);
        let view = ProfileView::new(
            4,
            [("submit", 20u64), ("execute", 80u64)],
            100,
            3,
            2,
            1,
            Some(ValidationView {
                errors: 0,
                messages: vec!["warning".to_owned()],
            }),
            Some(GpuProfileView::new(&gpu)),
        );
        let json = serde_json::to_value(&view).unwrap();
        assert_eq!(json["frame"], 4);
        assert_eq!(json["phases"][0]["name"], "submit");
        assert_eq!(json["phases"][1]["nanos"], 80);
        assert_eq!(json["total_nanos"], 100);
        assert_eq!(json["commands"], 3);
        assert_eq!(json["validation"]["messages"][0], "warning");
        assert_eq!(json["gpu"]["total_nanos"], 100.0);
        assert_eq!(json["gpu"]["measured"], 2);
        assert_eq!(json["gpu"]["spans"][0]["kind"], "pass");
        assert_eq!(json["gpu"]["spans"][1]["pass"], 1);
        assert_eq!(json["gpu"]["spans"][1]["nanos"], 60.0);
        assert_eq!(
            json["gpu"]["spans"][1]["counters"]["fragment shader invocations"],
            128
        );
        assert_eq!(
            json["gpu"]["spans"][0]["counters"]["fragment shader invocations"],
            128
        );
        assert!(json["gpu"]["spans"][2].get("counters").is_none());
        assert!(json["gpu"]["spans"][2]["nanos"].is_null());
        let gpu_only = ProfileView::gpu_only(7, &gpu);
        let json = serde_json::to_value(&gpu_only).unwrap();
        assert_eq!(json["frame"], 7);
        assert_eq!(json["gpu"]["spans"].as_array().unwrap().len(), 3);
        assert!(json["validation"].is_null());
    }
}
