use std::collections::BTreeSet;

use super::dynamic::{dynamic_constants, dynamic_history, dynamic_usage_text, flow_view};
use super::query::{
    audit_report, diagnostics, draw_view, frame_list, frames, memory, object_catalog,
    pass_graph_view, passes, select_frame_from_list, sync, unused_view,
};
use crate::{Command, Error};

pub(crate) fn dispatch(
    command: &Command,
    frame: Option<u32>,
    session: &mut crate::session::Session,
) -> Result<Option<String>, Error> {
    match command {
        Command::Frames { capture } => {
            let view = frames(capture, session)?;
            Ok(Some(godray_query::view::frames_text(&view)))
        }
        Command::Passes {
            capture, deps, dot, ..
        } => {
            if *dot {
                let graph = pass_graph_view(capture, frame, session)?;
                Ok(Some(godray_query::pass_graph_dot(&graph)))
            } else if *deps {
                let graph = pass_graph_view(capture, frame, session)?;
                Ok(Some(godray_query::pass_graph_text(&graph)))
            } else {
                let view = passes(capture, frame, session)?;
                Ok(Some(godray_query::view::passes_text(&view)))
            }
        }
        Command::Unused { capture, .. } => {
            let view = unused_view(capture, frame, session)?;
            Ok(Some(godray_query::unused_text(&view)))
        }
        Command::Memory { capture, limit, .. } => {
            let mut report = memory(capture, frame, session)?;
            if let Some(limit) = *limit {
                report = report.limited(limit);
            }
            Ok(Some(report.text()))
        }
        Command::Usage {
            capture,
            resource,
            dynamic: true,
            ..
        } => Ok(Some(dynamic_usage_text(
            capture, frame, *resource, session,
        )?)),
        Command::Constants {
            capture,
            event,
            stage,
            dynamic: true,
            debug,
            ..
        } => Ok(Some(dynamic_constants(
            capture,
            frame,
            *event,
            stage.map(crate::search::trace_stage),
            &debug.pdb_dir,
            session,
        )?)),
        Command::History {
            capture,
            x,
            y,
            resource,
            aspect,
            mip,
            layer,
            events,
            dynamic: true,
            validate,
            ..
        } => Ok(Some(dynamic_history(
            capture,
            frame,
            *x,
            *y,
            *resource,
            (*aspect).into(),
            *mip,
            *layer,
            *events,
            *validate,
            session,
        )?)),
        Command::Flow {
            capture,
            event,
            resource,
            depth,
            dynamic,
            ..
        } => {
            let view = flow_view(capture, frame, *event, *resource, *depth, *dynamic, session)?;
            Ok(Some(godray_query::adapter::query_report::flow_text(&view)))
        }
        Command::StateDiff {
            capture,
            left,
            right,
            right_capture,
            right_frame,
            category,
            fail_on_difference,
            ..
        } => {
            let categories: Option<BTreeSet<godray_query::StateDiffCategory>> =
                if category.is_empty() {
                    None
                } else {
                    let mut parsed = BTreeSet::new();
                    for name in category {
                        let trimmed = name.trim();
                        let selected = godray_query::StateDiffCategory::parse(trimmed)
                            .ok_or_else(|| Error::StateDiffCategory(trimmed.to_owned()))?;
                        parsed.insert(selected);
                    }
                    Some(parsed)
                };
            let left_frames = frame_list(capture, session)?;
            let left_index = select_frame_from_list(capture, &left_frames, frame)?;
            let left_report = draw_view(capture, Some(left_index), *left, session)?;
            let left_catalog = object_catalog(capture, session)?;
            let right_path = right_capture.as_deref().unwrap_or(capture);
            let right_frame = match right_frame {
                Some(frame) => Some(*frame),
                None if right_path == capture => Some(left_report.frame),
                None => {
                    let right_frames = frame_list(right_path, session)?;
                    let position = left_frames
                        .iter()
                        .position(|candidate| *candidate == left_report.frame)
                        .unwrap_or(0);
                    right_frames
                        .get(position)
                        .copied()
                        .or_else(|| right_frames.last().copied())
                }
            };
            if right_path != capture {
                let left_api = godray_format::RawFile::open(capture)?.api;
                let right_api = godray_format::RawFile::open(right_path)?.api;
                if left_api != right_api {
                    return Err(Error::DiffApi {
                        left: left_api.name(),
                        right: right_api.name(),
                    });
                }
            }
            let right_report = draw_view(right_path, right_frame, *right, session)?;
            let right_catalog = object_catalog(right_path, session)?;
            let options = godray_query::StateDiffOptions {
                left_catalog: Some(left_catalog),
                right_catalog: Some(right_catalog),
                categories,
            };
            let report = godray_query::state_diff_with(&left_report, &right_report, &options);
            let text = godray_query::state_diff_text(&report);
            if *fail_on_difference && !report.identical {
                return Err(Error::EventsDiffer.with_output(text));
            }
            Ok(Some(text))
        }
        Command::Diagnostics {
            capture,
            severity,
            category,
            event,
            limit,
            ..
        } => {
            let filter = crate::build_diagnostic_filter(severity, category, *event)?;
            let mut view = diagnostics(capture, frame, &filter, session)?;
            view.keep(*limit);
            Ok(Some(godray_query::diagnostics_text(&view)))
        }
        Command::Sync {
            capture,
            filter,
            limit,
            ..
        } => {
            let selected = filter.kinds().to_vec();
            let filter = filter.build()?;
            let mut report = sync(capture, frame, &filter, session)?
                .resolve_kinds(&selected)
                .map_err(|error| Error::SyncFilter(error.to_string()))?;
            report.keep(*limit);
            Ok(Some(report.text()))
        }
        Command::Audit {
            capture,
            severity,
            fail_on,
            limit,
            ..
        } => {
            let report = audit_report(capture, frame, session)?;
            let mut filtered = report.filtered((*severity).into());
            filtered.keep(*limit);
            let text = godray_query::audit_text(&filtered);
            if let Some(threshold) = fail_on {
                let threshold: godray_query::AuditSeverity = (*threshold).into();
                let count = report.count_at_or_above(threshold);
                if count > 0 {
                    return Err(Error::AuditFailed {
                        severity: threshold.name(),
                        count,
                    }
                    .with_output(text));
                }
            }
            Ok(Some(text))
        }
        _ => Ok(None),
    }
}
