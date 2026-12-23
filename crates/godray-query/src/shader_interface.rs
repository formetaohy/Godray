use std::collections::{BTreeMap, BTreeSet};

use crate::view::{GeometryStageColumnView, GeometryStageView};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InterfaceFinding {
    pub event: u32,
    pub code: &'static str,
    pub from_stage: String,
    pub to_stage: String,
    pub key: String,
    pub message: String,
}

fn stage_rank(stage: &str) -> Option<u8> {
    Some(match stage {
        "vertex" => 0,
        "tessellation-control" => 1,
        "tessellation-evaluation" => 2,
        "geometry" => 3,
        "task" => 4,
        "mesh" => 5,
        "fragment" => 6,
        _ => return None,
    })
}

fn column_key(column: &GeometryStageColumnView) -> Option<String> {
    if column.builtin.is_some() {
        return None;
    }
    let base = if let Some(semantic) = &column.semantic {
        format!("semantic={}", semantic.trim().to_ascii_uppercase())
    } else {
        let location = column.location?;
        format!("location={location}")
    };
    let component = column.component.unwrap_or(0);
    let patch = if column.patch { ":patch" } else { "" };
    Some(format!("{base}:component={component}{patch}"))
}

fn interpolation_flags(column: &GeometryStageColumnView) -> String {
    let mut flags = Vec::new();
    for (name, value) in [
        ("flat", column.flat),
        ("noPerspective", column.no_perspective),
        ("centroid", column.centroid),
        ("sample", column.sample),
        ("patch", column.patch),
        ("perPrimitive", column.per_primitive),
    ] {
        if value {
            flags.push(format!("{name}=1"));
        } else {
            flags.push(format!("{name}=0"));
        }
    }
    flags.join(",")
}

fn arrays_match(
    from_stage: &str,
    to_stage: &str,
    output: &GeometryStageColumnView,
    input: &GeometryStageColumnView,
) -> bool {
    if output.array == input.array {
        return true;
    }
    drops_patch_array(from_stage, to_stage, output, input)
}

fn drops_patch_array(
    from_stage: &str,
    to_stage: &str,
    output: &GeometryStageColumnView,
    input: &GeometryStageColumnView,
) -> bool {
    if from_stage == "tessellation-control" && to_stage == "tessellation-evaluation" {
        return true;
    }
    from_stage == "vertex"
        && to_stage == "tessellation-control"
        && output.array.is_none()
        && input.array.is_some()
}

fn compare_pair(
    event: u32,
    from: &GeometryStageView,
    to: &GeometryStageView,
    findings: &mut Vec<InterfaceFinding>,
) {
    let mut outputs: BTreeMap<String, &GeometryStageColumnView> = BTreeMap::new();
    for output in &from.outputs {
        if let Some(key) = column_key(output) {
            outputs.entry(key).or_insert(output);
        }
    }
    let mut consumed = BTreeSet::new();
    for input in &to.inputs {
        let Some(key) = column_key(input) else {
            continue;
        };
        let Some(output) = outputs.get(&key) else {
            findings.push(InterfaceFinding {
                event,
                code: "missing-output",
                from_stage: from.stage.clone(),
                to_stage: to.stage.clone(),
                key: key.clone(),
                message: format!(
                    "{} input {} ({} {}) has no matching {} output",
                    to.stage,
                    key,
                    input.name,
                    input.format.as_deref().unwrap_or("-"),
                    from.stage
                ),
            });
            continue;
        };
        consumed.insert(key.clone());
        let output_format = output.format.as_deref().unwrap_or("-");
        let input_format = input.format.as_deref().unwrap_or("-");
        let mut type_matches = output_format == input_format
            && output.components == input.components
            && arrays_match(&from.stage, &to.stage, output, input);
        if type_matches && let (Some(left), Some(right)) = (&output.semantic, &input.semantic) {
            type_matches = left.eq_ignore_ascii_case(right);
        }
        if !type_matches {
            findings.push(InterfaceFinding {
                event,
                code: "type-mismatch",
                from_stage: from.stage.clone(),
                to_stage: to.stage.clone(),
                key: key.clone(),
                message: format!(
                    "{} output {} ({}) has type {} components={} array={} but {} input {} ({}) expects type {} components={} array={}",
                    from.stage,
                    key,
                    output.name,
                    output_format,
                    output.components,
                    output
                        .array
                        .map_or_else(|| "-".to_owned(), |value| value.to_string()),
                    to.stage,
                    key,
                    input.name,
                    input_format,
                    input.components,
                    input
                        .array
                        .map_or_else(|| "-".to_owned(), |value| value.to_string()),
                ),
            });
        }
        if output.interpolation_known
            && input.interpolation_known
            && (output.flat != input.flat
                || output.no_perspective != input.no_perspective
                || output.centroid != input.centroid
                || output.sample != input.sample
                || output.patch != input.patch
                || output.per_primitive != input.per_primitive)
        {
            findings.push(InterfaceFinding {
                event,
                code: "interpolation-mismatch",
                from_stage: from.stage.clone(),
                to_stage: to.stage.clone(),
                key: key.clone(),
                message: format!(
                    "{} output {} ({}) interpolation {} does not match {} input {} ({}) interpolation {}",
                    from.stage,
                    key,
                    output.name,
                    interpolation_flags(output),
                    to.stage,
                    key,
                    input.name,
                    interpolation_flags(input),
                ),
            });
        }
    }
    for (key, output) in &outputs {
        if consumed.contains(key) {
            continue;
        }
        findings.push(InterfaceFinding {
            event,
            code: "unused-output",
            from_stage: from.stage.clone(),
            to_stage: to.stage.clone(),
            key: key.clone(),
            message: format!(
                "{} output {} ({}) is not consumed by {}",
                from.stage, key, output.name, to.stage
            ),
        });
    }
}

pub fn interface_findings(event: u32, stages: &[GeometryStageView]) -> Vec<InterfaceFinding> {
    let has_mesh = stages.iter().any(|stage| stage.stage == "mesh");
    let mut ordered: Vec<(u8, &GeometryStageView)> = stages
        .iter()
        .filter_map(|stage| {
            let rank = stage_rank(&stage.stage)?;
            if has_mesh
                && matches!(
                    stage.stage.as_str(),
                    "vertex" | "tessellation-control" | "tessellation-evaluation" | "geometry"
                )
            {
                return None;
            }
            if !has_mesh && matches!(stage.stage.as_str(), "task" | "mesh") {
                return None;
            }
            Some((rank, stage))
        })
        .collect();
    ordered.sort_by_key(|(rank, _)| *rank);
    ordered.dedup_by_key(|(rank, _)| *rank);
    let mut findings = Vec::new();
    for pair in ordered.windows(2) {
        compare_pair(event, pair[0].1, pair[1].1, &mut findings);
    }
    findings
}

pub fn query_interfaces(
    query: &crate::Frame,
    stages: impl Fn(u32) -> Vec<crate::view::GeometryStageView>,
) -> Vec<InterfaceFinding> {
    dedupe_interface_findings(
        query
            .events
            .iter()
            .filter(|event| event.kind == crate::EventKind::Draw)
            .flat_map(|event| interface_findings(event.id, &stages(event.id)))
            .collect(),
    )
}

pub fn dedupe_interface_findings(findings: Vec<InterfaceFinding>) -> Vec<InterfaceFinding> {
    let mut seen = BTreeSet::new();
    let mut result = Vec::new();
    for finding in findings {
        let key = (
            finding.code,
            finding.from_stage.clone(),
            finding.to_stage.clone(),
            finding.key.clone(),
            finding.message.clone(),
        );
        if seen.insert(key) {
            result.push(finding);
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn column(
        name: &str,
        location: u32,
        format: &str,
        components: u8,
        flat: bool,
        interpolation_known: bool,
    ) -> GeometryStageColumnView {
        GeometryStageColumnView {
            name: name.to_owned(),
            semantic: None,
            location: Some(location),
            component: None,
            format: Some(format.to_owned()),
            builtin: None,
            components,
            array: None,
            patch: false,
            per_primitive: false,
            flat,
            no_perspective: false,
            centroid: false,
            sample: false,
            interpolation_known,
        }
    }

    fn stage(
        stage: &str,
        inputs: Vec<GeometryStageColumnView>,
        outputs: Vec<GeometryStageColumnView>,
    ) -> GeometryStageView {
        GeometryStageView {
            stage: stage.to_owned(),
            entry: None,
            inputs,
            outputs,
        }
    }

    #[test]
    fn interface_findings_cover_contract_errors_and_skip_unknown_interpolation() {
        let vertex = stage(
            "vertex",
            Vec::new(),
            vec![
                column("color", 0, "float4", 4, false, true),
                column("uv", 1, "float2", 2, false, true),
                column("extra", 2, "float4", 4, false, true),
                column("unknown", 4, "float4", 4, false, false),
            ],
        );
        let fragment = stage(
            "fragment",
            vec![
                column("color", 0, "float4", 4, true, true),
                column("uv", 1, "float3", 3, false, true),
                column("missing", 3, "float4", 4, false, true),
                column("unknown", 4, "float4", 4, true, true),
            ],
            Vec::new(),
        );
        let findings = interface_findings(12, &[fragment.clone(), vertex]);
        assert_eq!(findings.len(), 4, "{findings:?}");
        assert!(
            findings
                .iter()
                .any(|finding| finding.code == "missing-output")
        );
        assert!(
            findings
                .iter()
                .any(|finding| finding.code == "type-mismatch")
        );
        assert!(
            findings
                .iter()
                .any(|finding| finding.code == "interpolation-mismatch"
                    && finding.key == "location=0:component=0")
        );
        assert!(
            findings
                .iter()
                .any(|finding| finding.code == "unused-output"
                    && finding.key == "location=2:component=0")
        );
        assert_eq!(findings[0].event, 12);

        let duplicated = dedupe_interface_findings([findings.clone(), findings.clone()].concat());
        assert_eq!(duplicated.len(), findings.len());
    }

    fn array_column(
        name: &str,
        format: &str,
        components: u8,
        array: Option<u32>,
    ) -> GeometryStageColumnView {
        GeometryStageColumnView {
            array,
            ..column(name, 0, format, components, false, true)
        }
    }

    #[test]
    fn tessellation_patch_arrays_match_across_stages() {
        let vertex = stage(
            "vertex",
            Vec::new(),
            vec![array_column("control_position", "float3", 3, None)],
        );
        let control = stage(
            "tessellation-control",
            vec![array_column("control_position", "float3", 3, Some(32))],
            vec![array_column("evaluation_position", "float3", 3, Some(4))],
        );
        let evaluation = stage(
            "tessellation-evaluation",
            vec![array_column("evaluation_position", "float3", 3, Some(32))],
            Vec::new(),
        );
        let findings = interface_findings(9, &[vertex, control, evaluation]);
        assert!(
            findings
                .iter()
                .all(|finding| finding.code != "type-mismatch"),
            "{findings:?}"
        );
    }

    #[test]
    fn tessellation_array_size_mismatch_still_reports_between_other_stages() {
        let vertex = stage(
            "vertex",
            Vec::new(),
            vec![array_column("color", "float4", 4, Some(2))],
        );
        let fragment = stage(
            "fragment",
            vec![array_column("color", "float4", 4, Some(4))],
            Vec::new(),
        );
        let findings = interface_findings(3, &[vertex, fragment]);
        assert!(
            findings
                .iter()
                .any(|finding| finding.code == "type-mismatch"),
            "{findings:?}"
        );
    }
}
