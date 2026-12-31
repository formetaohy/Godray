use crate::adapter::opengl::model::event_kind;
use godray_direct3d::opengl::Capture;

use crate::adapter::opengl::report::{Cache, GlState, apply_state_command, draw_report_with_state};
use crate::pipeline::{
    PipelineIssue, dedupe_pipeline_issues, draw_state_issues_with_depth_rule,
    unbound_binding_issues,
};

pub fn pipeline_issues(capture: &Capture, frame: u32) -> Vec<PipelineIssue> {
    let mut cache = Cache::new(capture);
    pipeline_issues_cached(capture, frame, &mut cache)
}

pub fn pipeline_issues_cached(
    capture: &Capture,
    frame: u32,
    _cache: &mut Cache,
) -> Vec<PipelineIssue> {
    let Some(entry) = capture.frames.get(&frame) else {
        return Vec::new();
    };
    let mut state = GlState::new(capture);
    let mut issues = Vec::new();
    for (index, command) in entry.commands.iter().enumerate() {
        let event_id = index as u32 + 1;
        let kind = event_kind(command);
        let draw_like = matches!(
            kind,
            crate::EventKind::Draw | crate::EventKind::ExecuteIndirect
        );
        let bound = draw_like || kind == crate::EventKind::Dispatch;
        if bound
            && let Ok(report) = draw_report_with_state(capture, frame, event_id, command, &state)
        {
            if draw_like {
                issues.extend(draw_state_issues_with_depth_rule(event_id, &report, false));
            }
            issues.extend(unbound_binding_issues(event_id, &report));
        }
        apply_state_command(capture, &mut state, command);
    }
    dedupe_pipeline_issues(issues)
}
