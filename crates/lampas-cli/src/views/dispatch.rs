use super::dynamic::*;
use super::query::*;
use super::summary::*;
use std::collections::BTreeSet;

use crate::output::json;
use crate::{Command, Error};

pub(crate) fn dispatch(
    command: &Command,
    frame: Option<u32>,
    output: crate::OutputFormat,
    session: &mut crate::session::Session,
) -> Result<Option<String>, Error> {
    let emit_json = output.json();
    match command {
        Command::Events {
            capture,
            draws,
            calls,
            filter,
            limit,
            ..
        } if emit_json && !*calls => {
            let filter = filter.build()?;
            let view = events(capture, frame, &filter, *draws, *limit, session)?;
            Ok(Some(json(&view)?))
        }
        Command::Events {
            capture,
            calls: true,
            ..
        } if emit_json => {
            let view = calls(capture, frame, session)?;
            Ok(Some(json(&view)?))
        }
        Command::Frames { capture } => {
            let view = frames(capture, session)?;
            if emit_json {
                Ok(Some(json(&view)?))
            } else {
                Ok(Some(lampas_query::view::frames_text(&view)))
            }
        }
        Command::Passes {
            capture, deps, dot, ..
        } => {
            if *dot {
                let graph = pass_graph_view(capture, frame, session)?;
                Ok(Some(lampas_query::pass_graph_dot(&graph)))
            } else if *deps {
                let graph = pass_graph_view(capture, frame, session)?;
                if emit_json {
                    Ok(Some(json(&graph)?))
                } else {
                    Ok(Some(lampas_query::pass_graph_text(&graph)))
                }
            } else {
                let view = passes(capture, frame, session)?;
                if emit_json {
                    Ok(Some(json(&view)?))
                } else {
                    Ok(Some(lampas_query::view::passes_text(&view)))
                }
            }
        }
        Command::Unused { capture, .. } => {
            let view = unused_view(capture, frame, session)?;
            if emit_json {
                Ok(Some(json(&view)?))
            } else {
                Ok(Some(lampas_query::unused_text(&view)))
            }
        }
        Command::Summary { capture, .. } if emit_json => {
            let view = summary_view(capture, frame, session)?;
            Ok(Some(json(&view)?))
        }
        Command::Validate { capture } if emit_json => {
            let view = validate_view(capture, session)?;
            Ok(Some(json(&view)?))
        }
        Command::Resources {
            capture,
            kind,
            event,
            ..
        } if emit_json => {
            let view = resources_view(capture, frame, kind.as_deref(), *event, session)?;
            Ok(Some(json(&view)?))
        }
        Command::Memory { capture, limit, .. } => {
            let mut report = memory(capture, frame, session)?;
            if let Some(limit) = *limit {
                report = report.limited(limit);
            }
            if emit_json {
                Ok(Some(json(&report)?))
            } else {
                Ok(Some(report.text()))
            }
        }
        Command::Usage {
            capture,
            resource,
            dynamic: true,
            ..
        } => {
            let view = if emit_json {
                dynamic_usage_json(capture, frame, *resource, session)?
            } else {
                dynamic_usage_text(capture, frame, *resource, session)?
            };
            Ok(Some(view))
        }
        Command::Usage {
            capture, resource, ..
        } if emit_json => {
            let view = usage_view(capture, frame, *resource, session)?;
            Ok(Some(json(&view)?))
        }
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
            emit_json,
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
            emit_json,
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
            if emit_json {
                Ok(Some(json(&view)?))
            } else {
                Ok(Some(lampas_query::adapter::query_report::flow_text(&view)))
            }
        }
        Command::Draw { capture, event, .. } if emit_json => {
            let view = draw_view(capture, frame, *event, session)?;
            Ok(Some(json(&view)?))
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
            let categories: Option<BTreeSet<lampas_query::StateDiffCategory>> =
                if category.is_empty() {
                    None
                } else {
                    let mut parsed = BTreeSet::new();
                    for name in category {
                        let trimmed = name.trim();
                        let selected = lampas_query::StateDiffCategory::parse(trimmed)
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
                let left_api = lampas_format::RawFile::open(capture)?.api;
                let right_api = lampas_format::RawFile::open(right_path)?.api;
                if left_api != right_api {
                    return Err(Error::DiffApi {
                        left: left_api.name(),
                        right: right_api.name(),
                    });
                }
            }
            let right_report = draw_view(right_path, right_frame, *right, session)?;
            let right_catalog = object_catalog(right_path, session)?;
            let options = lampas_query::StateDiffOptions {
                left_catalog: Some(left_catalog),
                right_catalog: Some(right_catalog),
                categories,
            };
            let report = lampas_query::state_diff_with(&left_report, &right_report, &options);
            let text = if emit_json {
                json(&report)?
            } else {
                lampas_query::state_diff_text(&report)
            };
            if *fail_on_difference && !report.identical {
                return Err(Error::EventsDiffer.with_output(text));
            }
            Ok(Some(text))
        }
        Command::Timing { capture, .. } if emit_json => {
            let view = timing_view(capture, frame, session)?;
            Ok(Some(json(&view)?))
        }
        Command::Diagnostics {
            capture,
            severity,
            category,
            event,
            ..
        } => {
            let filter = crate::build_diagnostic_filter(severity, category, *event)?;
            let view = diagnostics(capture, frame, &filter, session)?;
            if emit_json {
                Ok(Some(json(&view)?))
            } else {
                Ok(Some(lampas_query::diagnostics_text(&view)))
            }
        }
        Command::Sync {
            capture, filter, ..
        } => {
            let filter = filter.build()?;
            let report = sync(capture, frame, &filter, session)?;
            if emit_json {
                Ok(Some(json(&report)?))
            } else {
                Ok(Some(report.text()))
            }
        }
        Command::Audit {
            capture,
            severity,
            fail_on,
            ..
        } => {
            let report = audit_report(capture, frame, session)?;
            let filtered = report.filtered((*severity).into());
            let text = if emit_json {
                json(&filtered)?
            } else {
                lampas_query::audit_text(&filtered)
            };
            if let Some(threshold) = fail_on {
                let threshold: lampas_query::AuditSeverity = (*threshold).into();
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
