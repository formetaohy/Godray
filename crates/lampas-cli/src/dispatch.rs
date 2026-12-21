use std::collections::BTreeSet;

use lampas_frame::{Capture, Frame};
use lampas_model::vulkan::ContentStage;

use crate::args::*;
use crate::{
    Error, android, annotations, buffer, content, diff, direct3d, direct3d11, init, metal, note,
    replay_compare, replay_image, replay_target, report, search, select_frame, session, shader,
    shader_source, target, texel, views, vulkan,
};
fn replay_minimize_oracle(
    property: lampas_minimize::Property,
    validate: bool,
    frame: Option<u32>,
) -> Result<lampas_minimize::OracleKind, Error> {
    #[cfg(target_os = "android")]
    {
        Ok(lampas_minimize::OracleKind::InProcess {
            property,
            validate,
            frame,
            runner: Box::new(move |candidate, validate, frame| {
                let mut argv = vec!["lampas".to_owned(), "replay".to_owned()];
                if validate {
                    argv.push("--validate".to_owned());
                }
                if let Some(frame) = frame {
                    argv.push("--frame".to_owned());
                    argv.push(frame.to_string());
                }
                argv.push(candidate.display().to_string());
                let outcome = crate::embed::run_embedded(&argv);
                (!outcome.crashed).then(|| lampas_minimize::ReplayRun {
                    code: Some(outcome.code),
                    stdout: outcome.stdout,
                    stderr: outcome.stderr,
                })
            }),
        })
    }
    #[cfg(not(target_os = "android"))]
    {
        Ok(lampas_minimize::OracleKind::Replay {
            property,
            lampas: lampas_minimize::lampas_executable().map_err(Error::Minimize)?,
            validate,
            frame,
        })
    }
}

pub(crate) fn execute(
    command: Command,
    output: crate::OutputFormat,
    session: &mut session::Session,
) -> Result<String, Error> {
    let emit_json = output.json();
    if let Some(text) = annotations::dispatch(&command, output, session)? {
        return Ok(text);
    }
    let frame = command.frame();
    if let Some(text) = replay_target::dispatch(&command, frame, output)? {
        return Ok(text);
    }
    if let Some(text) = views::dispatch(&command, frame, output, session)? {
        return Ok(text);
    }
    if let Some(text) = texel::dispatch(&command, frame, output, session)? {
        return Ok(text);
    }
    if let Some(text) = buffer::dispatch(&command, frame, output, session)? {
        return Ok(text);
    }
    if let Some(text) = direct3d::dispatch(&command, frame, output, session)? {
        return Ok(text);
    }
    if let Some(text) = direct3d11::dispatch(&command, frame, output, session)? {
        return Ok(text);
    }
    if let Some(text) = metal::dispatch(&command, frame, output, session)? {
        return Ok(text);
    }
    if let Some(text) = vulkan::dispatch(&command, frame, output, session)? {
        return Ok(text);
    }
    let output = match command {
        Command::Launch {
            name,
            apis,
            log,
            validate,
            program,
        } => target::launch(
            target::LaunchArgs {
                name,
                apis: apis
                    .map(|apis| {
                        apis.into_iter()
                            .map(|api| match api {
                                CaptureApi::Vulkan => target::Api::Vulkan,
                                CaptureApi::Direct3d => target::Api::Direct3d,
                                CaptureApi::Metal => target::Api::Metal,
                            })
                            .collect()
                    })
                    .unwrap_or_else(|| {
                        vec![
                            target::Api::Vulkan,
                            target::Api::Direct3d,
                            target::Api::Metal,
                        ]
                    }),
                log,
                program,
                validation: validate,
            },
            output,
        )?,
        Command::Capture {
            target,
            out,
            skip,
            frames,
            timeout,
            max_bytes,
            debug,
        } => target::capture(
            target::CaptureArgs {
                target,
                out,
                skip,
                frames,
                timeout,
                max_bytes,
                pdb_dir: debug.pdb_dir,
            },
            output,
        )?,
        Command::Targets => target::targets(output)?,
        Command::Stop { target, timeout } => {
            target::stop(target::StopArgs { target, timeout }, output)?
        }
        Command::Android {
            options,
            device,
            package,
            process,
            activity,
            layer,
            adb,
        } => {
            let outcome = android::run(android::AndroidCaptureArgs {
                device,
                package,
                process,
                activity,
                out: options.out,
                frames: options.frames,
                timeout: options.timeout,
                exit_after_capture: options.exit,
                max_output_bytes: options.max_bytes,
                layer,
                adb,
                validate: options.validate,
            })?;
            match output {
                crate::OutputFormat::Text => format!("capture {}\n", outcome.path.display()),
                crate::OutputFormat::Json => crate::output::json(&serde_json::json!({
                    "path": outcome.path.display().to_string(),
                    "exit_code": outcome.exit_code,
                }))?,
            }
        }
        Command::Summary { capture, .. } => {
            let entry = session.load(&capture)?;
            let index = select_frame(&entry.borrow(), &capture, frame)?;
            let frame = session.frame(&capture, index)?;
            let data = entry.borrow();
            report::issues(&frame);
            format!(
                "{}{}",
                report::summary(&data, &capture, &frame),
                lampas_query::adapter::vulkan::memory_report(&data, index)
                    .totals
                    .summary_line()
            )
        }
        Command::Events {
            capture,
            draws,
            calls,
            filter,
            limit,
            ..
        } => {
            let entry = session.load(&capture)?;
            let index = select_frame(&entry.borrow(), &capture, frame)?;
            if calls {
                let data = entry.borrow();
                crate::calls::text(&data, index)?
            } else {
                let filter = filter.build()?;
                let frame = session.frame(&capture, index)?;
                let data = entry.borrow();
                report::issues(&frame);
                report::events(&data, &frame, &filter, draws, limit)
            }
        }
        Command::Resources {
            capture,
            kind,
            event,
            ..
        } => {
            let entry = session.load(&capture)?;
            let index = select_frame(&entry.borrow(), &capture, frame)?;
            let filter = match event {
                Some(event) => {
                    let frame = session.frame(&capture, index)?;
                    report::issues(&frame);
                    let entry = frame
                        .events
                        .iter()
                        .find(|candidate| candidate.id.raw() == event)
                        .ok_or(Error::MissingEvent {
                            path: capture.clone(),
                            event,
                        })?;
                    Some(
                        entry
                            .edges
                            .iter()
                            .map(|edge| edge.resource)
                            .chain(entry.syncs.iter().map(|point| point.resource))
                            .collect::<BTreeSet<_>>(),
                    )
                }
                None => None,
            };
            let data = entry.borrow();
            report::resources(&data, index, kind.as_deref(), filter.as_ref())
        }
        Command::Content {
            capture,
            resource,
            stage,
            mip,
            layer,
            sample,
            aspect,
            dir,
            slice,
            out,
            force,
            ..
        } => {
            let entry = session.load(&capture)?;
            let index = select_frame(&entry.borrow(), &capture, frame)?;
            let mut data = entry.borrow_mut();
            let target = content::target(&data, &capture, index, resource)?;
            data.attach_content(&capture, |frame, candidate, _stage| {
                frame == index && candidate == target
            })?;
            if let Some(directory) = dir {
                let exported = content::export_all(
                    &data,
                    &capture,
                    index,
                    Some(target.raw()),
                    stage.into(),
                    aspect.map(Into::into),
                    slice,
                    &directory,
                    force,
                )?;
                crate::content::written_directory(
                    &directory,
                    exported.files.len(),
                    exported.bytes,
                    output,
                )?
            } else {
                let out = out.ok_or(Error::MissingDestination)?;
                let exported = content::export(
                    &data,
                    &capture,
                    index,
                    Some(target.raw()),
                    stage.into(),
                    content::Selection {
                        mip_level: mip,
                        array_layer: layer,
                        sample,
                        aspect: aspect.map(Into::into),
                        depth_slice: slice,
                    },
                    &out,
                    force,
                )?;
                crate::content::written_path(&out, exported.bytes, exported.format, output)?
            }
        }
        Command::Stats {
            capture,
            resource,
            stage,
            mip,
            layer,
            sample,
            aspect,
            slice,
            ..
        } => {
            let entry = session.load(&capture)?;
            let index = select_frame(&entry.borrow(), &capture, frame)?;
            let mut data = entry.borrow_mut();
            let target = content::target(&data, &capture, index, resource)?;
            data.attach_content(&capture, |frame_id, candidate, _stage| {
                frame_id == index && candidate == target
            })?;
            let statistics = content::statistics(
                &data,
                index,
                target,
                stage.into(),
                content::Selection {
                    mip_level: mip,
                    array_layer: layer,
                    sample,
                    aspect: aspect.map(|value| {
                        content::AspectChoice::Aspect(lampas_image::ImageAspect::from(value))
                    }),
                    depth_slice: slice,
                },
            )?;
            if emit_json {
                crate::output::json(&lampas_query::statistics::StatisticsView::new(
                    index,
                    &statistics,
                ))?
            } else {
                lampas_query::adapter::query_report::statistics_text(&statistics)
            }
        }
        Command::Replay {
            capture,
            out,
            force,
            no_compare,
            validate,
            event,
            image,
            shader,
            shader_source,
            content,
            edit,
            state,
            image_compare,
            ..
        } => {
            let image_compare_options = image_compare.resolved()?;
            let mut overrides = parse_overrides(&shader, &content, &edit)?;
            let state_override = parse_state_overrides(&state)
                .map_err(|message| Error::Replay(lampas_replay::Error::InvalidOverride(message)))?;
            let entry = session.load(&capture)?;
            let index = select_frame(&entry.borrow(), &capture, frame)?;
            let frame = session.frame(&capture, index)?;
            let mut data = entry.borrow_mut();
            shader_source::apply_vulkan_overrides(&data, &shader_source, &mut overrides)?;
            let boundary = match event {
                Some(event) => {
                    let entry = frame
                        .events
                        .iter()
                        .find(|candidate| candidate.id.raw() == event)
                        .ok_or(Error::MissingEvent {
                            path: capture.clone(),
                            event,
                        })?;
                    let resource = image
                        .map(lampas_core::ObjectId::from_raw)
                        .or_else(|| entry.targets.first().copied().or(entry.depth_target))
                        .filter(|id| !id.is_none());
                    Some(lampas_replay::Boundary {
                        event,
                        depth: entry.depth,
                        resource,
                        probe: None,
                    })
                }
                None => None,
            };
            let readback = match image
                .map(lampas_core::ObjectId::from_raw)
                .or_else(|| boundary.and_then(|boundary| boundary.resource))
                .or_else(|| data.presented_image(index))
            {
                Some(target) => target,
                None => match event {
                    Some(event) => return Err(Error::MissingEventTarget { event }),
                    None => return Err(Error::NoPresentedImage(capture.clone())),
                },
            };
            let plans: Vec<lampas_replay::DevicePlan> = (0..data.devices.len())
                .map(|device_index| lampas_replay::DevicePlan::of(&data, device_index))
                .collect::<Result<_, _>>()?;
            let options = lampas_replay::Options {
                compare: !no_compare,
                validate,
                profile: false,
                profile_counters: false,
                boundary,
                target: Some(readback),
                frame: Some(index),
                variant: None,
                overrides,
                state: state_override,
                image_compare: image_compare_options,
            };
            let federation =
                std::thread::scope(|scope| -> Result<lampas_replay::Federation, Error> {
                    let plans_ref = &plans;
                    let federation_thread = scope.spawn(|| {
                        lampas_replay::Federation::create_planned(
                            plans_ref,
                            validate,
                            Default::default(),
                        )
                    });
                    let attach_result = data.attach_content(&capture, |frame, id, stage| {
                        frame == index
                            && match stage {
                                ContentStage::Start => true,
                                ContentStage::End => !no_compare || id == readback,
                            }
                    });
                    let federation_result = federation_thread
                        .join()
                        .expect("lampas federation creation thread must not panic");
                    attach_result?;
                    Ok(federation_result?)
                })?;
            let report = lampas_replay::replay_with_federation(&data, &options, federation)?;
            if let Some(directory) = image_compare.diff_out.as_deref() {
                let images = report
                    .comparison
                    .as_ref()
                    .map_or(&[][..], |comparison| comparison.images.as_slice());
                let written = replay_image::export_heatmaps(directory, images, force)?;
                note(format!("heatmaps {} files={written}", directory.display()));
            }
            if let Some(path) = out.as_ref() {
                content::write_image(
                    report.width,
                    report.height,
                    1,
                    report.format,
                    report.aspect,
                    &report.pixels,
                    path,
                    force,
                )?;
            }
            let text = if emit_json {
                let state = if report.boundary.is_some() {
                    lampas_query::view::ReplayCompareState::NotApplicable
                } else if let Some(comparison) = &report.comparison {
                    replay_compare::state(
                        false,
                        false,
                        comparison.unresolved_differing(),
                        comparison.proven,
                        comparison.identical,
                    )
                } else if no_compare || !report.overrides.is_empty() {
                    lampas_query::view::ReplayCompareState::Skipped
                } else {
                    lampas_query::view::ReplayCompareState::Unavailable
                };
                let compare = match &report.comparison {
                    Some(comparison) => {
                        let view = lampas_query::view::ReplayCompareView::new(
                            state,
                            comparison.compared_resources,
                            comparison.total_bytes,
                        )
                        .with_differing(
                            comparison.differing_bytes,
                            comparison
                                .differences
                                .iter()
                                .map(|difference| lampas_query::view::ReplayDifferenceView {
                                    resource: difference.resource.raw(),
                                    differing: difference.differing,
                                    compared: difference.compared,
                                    max_difference: difference.max_difference,
                                    first_difference: difference.first_difference,
                                })
                                .collect(),
                        )
                        .with_tolerated(comparison.tolerated_bytes)
                        .with_images(crate::replay_image::views(&comparison.images))
                        .with_coverage(
                            lampas_query::view::ReplayCoverageView {
                                uncovered_resources: comparison.uncovered_resources,
                                uncovered_bytes: comparison.uncovered_bytes,
                                uncaptured_resources: comparison.uncaptured_resources,
                                uncaptured_bytes: comparison.uncaptured_bytes,
                                end_only_resources: comparison.end_only_resources,
                                end_only_bytes: comparison.end_only_bytes,
                                unreadable_bytes: comparison.unreadable_bytes,
                                unverified_bytes: comparison.unverified_bytes,
                                unproven_bytes: comparison.unproven_bytes,
                                discarded_bytes: comparison.discarded_bytes,
                                relocated_bytes: comparison.relocated_bytes,
                                nondeterministic_bytes: comparison.nondeterministic_bytes,
                                unordered_bytes: comparison.unordered_bytes,
                            },
                        );
                        match comparison.first_difference {
                            Some((resource, offset)) => view.with_first_difference(Some(
                                lampas_query::view::ReplayFirstDifferenceView {
                                    resource: resource.raw(),
                                    offset,
                                },
                            )),
                            None => view,
                        }
                    }
                    None => lampas_query::view::ReplayCompareView::new(state, 0, 0),
                };
                let queries = lampas_query::view::ReplayQueryView {
                    verified: report.queries.verified,
                    mismatched: report.queries.mismatched,
                    unavailable: report.queries.unavailable,
                    superseded: report.queries.superseded,
                    not_reproducible: report.queries.not_reproducible,
                    skipped_commands: report.queries.skipped_commands,
                };
                let view = lampas_query::view::ReplayView::new(
                    capture.display().to_string(),
                    data.api.name(),
                    index,
                    compare,
                )
                .with_boundary(report.boundary)
                .with_image(Some(lampas_query::view::ReplayImageView {
                    resource: report.image.raw(),
                    width: report.width,
                    height: report.height,
                    format: report.format.name().to_owned(),
                    aspect: report.aspect.name().to_owned(),
                }))
                .with_queries((!queries.is_empty()).then_some(queries))
                .with_validation(report.validation.as_ref().map(|validation| {
                    lampas_query::view::ValidationView {
                        errors: validation.errors(),
                        messages: validation.messages.clone(),
                    }
                }))
                .with_warnings(report.warnings.clone())
                .with_capabilities(
                    report
                        .capabilities
                        .iter()
                        .map(lampas_query::view::ReplayCapabilityView::from)
                        .collect(),
                )
                .with_overrides(report.overrides.clone())
                .with_output(out.as_ref().map(|path| path.display().to_string()));
                crate::output::json(&view)?
            } else {
                report::replay(&report, &data, out.as_deref())
            };
            if let Some(validation) = &report.validation {
                let count = validation
                    .messages
                    .iter()
                    .filter(|message| message.starts_with("error"))
                    .count();
                if count > 0 {
                    return Err(Error::ReplayValidation { count }.with_output(text));
                }
            }
            if let Some(comparison) = &report.comparison
                && !comparison.equivalent()
            {
                if comparison.unresolved_differing() > 0 {
                    return Err(Error::ReplayMismatch {
                        differing: comparison.unresolved_differing(),
                        total: comparison.total_bytes,
                    }
                    .with_output(text));
                }
                if comparison.unreadable_bytes > 0 {
                    return Err(Error::ReplayUnreadable {
                        bytes: comparison.unreadable_bytes,
                    }
                    .with_output(text));
                }
                if !comparison.unordered.is_empty() {
                    return Err(Error::ReplayUnproven {
                        spans: comparison.unordered.len(),
                        resources: comparison
                            .unordered
                            .iter()
                            .map(|span| span.resource)
                            .collect::<BTreeSet<_>>()
                            .len(),
                    }
                    .with_output(text));
                }
                if comparison.uncovered_resources > 0 {
                    return Err(Error::ReplayUncovered {
                        resources: comparison.uncovered_resources,
                        bytes: comparison.uncovered_bytes,
                    }
                    .with_output(text));
                }
                if comparison.uncaptured_resources > 0 {
                    return Err(Error::ReplayUncaptured {
                        resources: comparison.uncaptured_resources,
                    }
                    .with_output(text));
                }
                if comparison.total_bytes == 0 {
                    return Err(Error::ReplayNoBytes.with_output(text));
                }
                return Err(Error::ReplayUnverified {
                    bytes: comparison
                        .unverified_bytes
                        .saturating_add(comparison.unproven_bytes),
                }
                .with_output(text));
            }
            if report.queries.mismatched > 0 {
                return Err(Error::QueryMismatch {
                    count: report.queries.mismatched,
                }
                .with_output(text));
            }
            text
        }
        Command::Profile {
            capture,
            validate,
            counters,
            ..
        } => {
            let entry = session.load(&capture)?;
            let index = select_frame(&entry.borrow(), &capture, frame)?;
            let mut data = entry.borrow_mut();
            data.attach_content(&capture, |frame, _, stage| {
                frame == index && stage == ContentStage::Start
            })?;
            let (profile, validation) = lampas_replay::profile_frame(
                &data,
                &lampas_replay::Options {
                    compare: false,
                    validate,
                    profile: true,
                    profile_counters: counters,
                    boundary: None,
                    target: None,
                    frame: Some(index),
                    variant: None,
                    overrides: Default::default(),
                    state: Default::default(),
                    image_compare: None,
                },
            )?;
            if emit_json {
                let view = lampas_query::view::ProfileView::gpu_only(index, &profile)
                    .with_validation(validation.as_ref().map(lampas_query::view::validation_view));
                let text = crate::output::json(&view)?;
                return crate::finish_probe_json(text, validation.as_ref());
            }
            let mut out = report::profile(&profile);
            let errors = report::validation(&mut out, validation.as_ref());
            if errors > 0 {
                return Err(Error::ReplayValidation { count: errors }.with_output(out));
            }
            out
        }
        Command::Draw { .. }
        | Command::StateDiff { .. }
        | Command::Buffer(_)
        | Command::Usage { .. }
        | Command::Flow { .. }
        | Command::Sync { .. }
        | Command::Fault { .. }
        | Command::Diagnostics { .. }
        | Command::Audit { .. }
        | Command::Texel { .. }
        | Command::Stack { .. }
        | Command::Messages { .. }
        | Command::Geometry { .. }
        | Command::Acceleration { .. }
        | Command::History { .. }
        | Command::Pipelines { .. }
        | Command::Instrumentation { .. }
        | Command::Constants { .. }
        | Command::Submissions { .. }
        | Command::Timing { .. }
        | Command::Frames { .. }
        | Command::Passes { .. }
        | Command::Unused { .. } => {
            unreachable!("query commands dispatch through their API adapter")
        }
        Command::Trace {
            capture,
            event,
            stage,
            group,
            pixel,
            vertex,
            instance,
            invocation,
            workgroup,
            primitive,
            invocation_index,
            tess_coord,
            export,
            records,
            source,
            validate,
            out,
            force,
            ..
        } => {
            if export.is_some() {
                return Err(Error::ShaderTraceSelection(
                    "--export is only supported for Direct3D 12 ray tracing and state object shader traces",
                ));
            }
            let filters = parse_source_filters(&source)?;
            let scope = trace_scope(
                stage,
                workgroup.as_deref(),
                pixel.as_deref(),
                vertex,
                instance,
                invocation.as_deref(),
                primitive,
                invocation_index,
                tess_coord.as_deref(),
            )?;
            if records == 0 || records > lampas_shader::trace::MAX_CAPACITY {
                return Err(Error::ShaderTraceRecords {
                    max: lampas_shader::trace::MAX_CAPACITY,
                });
            }
            let entry = session.load(&capture)?;
            let index = select_frame(&entry.borrow(), &capture, frame)?;
            let mut data = entry.borrow_mut();
            data.attach_content(&capture, |frame_id, _, _| frame_id == index)?;
            let trace =
                lampas_replay::trace::trace(&data, index, event, scope, group, validate, records)?;
            let view =
                lampas_query::view::ShaderTraceView::new(&trace.value, trace.validation.as_ref())
                    .with_source_filter(&filters);
            if let Some(out) = out {
                let text = crate::output::json(&view)?;
                crate::content::write_file(&out, text.as_bytes(), force)?;
                if emit_json {
                    return crate::finish_probe_json(text, trace.validation.as_ref());
                }
                return crate::finish_probe(
                    format!(
                        "wrote {} records={} bytes={}\n",
                        out.display(),
                        trace.value.records.len(),
                        text.len()
                    ),
                    trace.validation.as_ref(),
                );
            }
            if emit_json {
                let text = crate::output::json(&view)?;
                return crate::finish_probe_json(text, trace.validation.as_ref());
            }
            crate::finish_probe(
                report::shader_trace_filtered(&trace.value, &filters),
                trace.validation.as_ref(),
            )?
        }
        Command::Shaders {
            capture,
            dump,
            disassemble,
            force,
            find,
            stage,
            limit,
        } => {
            let entry = session.load(&capture)?;
            let data = entry.borrow();
            if let Some(pattern) = find {
                let shaders = report::vulkan_shader_disassembly(&data)?;
                if emit_json {
                    search::json(&pattern, limit, stage.map(search::trace_stage), &shaders)?
                } else {
                    search::text(&pattern, limit, stage.map(search::trace_stage), &shaders)
                }
            } else {
                let view = report::shaders_view(&data);
                let text = if emit_json {
                    crate::output::json(&view)?
                } else {
                    report::shaders(&data)
                };
                if let Some(directory) = dump {
                    let written = report::dump_shaders(&data, &directory, force)?;
                    note(format!("spirv {} files={written}", directory.display()));
                }
                if let Some(directory) = disassemble {
                    let written = shader::disassemble_all(&data, &directory, force)?;
                    note(format!("spvasm {} files={written}", directory.display()));
                }
                text
            }
        }
        Command::Reflection {
            capture,
            shader,
            debug: _,
        } => {
            let entry = session.load(&capture)?;
            let data = entry.borrow();
            if emit_json {
                let shaders = lampas_query::reflection::filtered(
                    lampas_query::adapter::vulkan::reflection::reflection(&data),
                    shader.as_deref(),
                );
                crate::output::json(&lampas_query::view::ReflectionView::new(&shaders))?
            } else {
                lampas_query::adapter::vulkan::vulkan_reflection_text(&data, shader.as_deref())
            }
        }
        Command::Validate { capture, .. } => {
            let data = Capture::load_verified(&capture)?;
            let index = data.frame_index().ok_or_else(|| Error::NoFrames {
                path: capture.clone(),
            })?;
            let frame = Frame::build(&data, index)?;
            report::issues(&frame);
            let validation = report::Validation::of(&data, &frame);
            format!(
                "{}{}",
                report::validate(&validation, &capture),
                lampas_query::adapter::vulkan::memory_report(&data, index)
                    .totals
                    .summary_line()
            )
        }
        Command::Minimize {
            capture,
            out,
            max_bytes,
            property,
            oracle,
            no_validate,
            ..
        } => {
            let plan = lampas_minimize::load_plan(&capture, frame).map_err(Error::Minimize)?;
            let kind = if oracle.is_empty() {
                replay_minimize_oracle(property.into(), !no_validate, frame)?
            } else {
                let mut arguments = oracle;
                let program = arguments.remove(0);
                lampas_minimize::OracleKind::Shell { program, arguments }
            };
            let mut tester = lampas_minimize::ProcessOracle::new(kind);
            let outcome = lampas_minimize::minimize_limited(
                plan.as_ref(),
                &capture,
                &out,
                &mut tester,
                max_bytes,
            )
            .map_err(Error::Minimize)?;
            if output.json() {
                let notes: Vec<_> = tester
                    .notes()
                    .iter()
                    .chain(outcome.progress.log.iter())
                    .cloned()
                    .collect();
                crate::output::json(&serde_json::json!({
                    "path": outcome.path.display().to_string(),
                    "recordings": {
                        "kept": outcome.progress.kept,
                        "total": outcome.progress.total,
                    },
                    "commands": {
                        "kept": outcome.progress.units_kept,
                        "total": outcome.progress.units_total,
                    },
                    "bytes": {
                        "kept": outcome.progress.bytes,
                        "original": outcome.progress.original_bytes,
                    },
                    "iterations": outcome.progress.iterations,
                    "notes": notes,
                }))?
            } else {
                report::minimize(&outcome, tester.notes())
            }
        }
        Command::Diff {
            left,
            right,
            content,
            limit,
            image_compare,
            force,
            fail_on_difference,
            left_frame,
            right_frame,
            ..
        } => {
            if !content && image_compare.requested() {
                return Err(Error::ImageOptionsNeedContent);
            }
            let image_options = image_compare.options();
            image_compare.resolved()?;
            diff::run(
                &left,
                &right,
                left_frame.or(frame),
                right_frame.or(frame),
                content,
                limit,
                fail_on_difference,
                image_options,
                image_compare.diff_out.as_deref(),
                force,
                emit_json,
            )?
        }
        Command::Annotations { .. } | Command::Annotate { .. } => {
            unreachable!("annotations dispatch before backend adapters")
        }
        Command::Memory { .. } => {
            unreachable!("memory dispatch before backend adapters")
        }
        Command::Databases { capture, .. } => {
            let api = lampas_format::RawFile::open(&capture)?.api;
            return Err(Error::UnsupportedCommand {
                command: "databases",
                api: api.name(),
            });
        }
        Command::Layer { manifest } => {
            let executable = std::env::current_exe()?;
            let directory = executable
                .parent()
                .ok_or(Error::MissingExecutableDirectory)?;
            let library = lampas_capture::resolve_library(directory)?;
            let path = match manifest {
                None => library,
                Some(directory) => lampas_capture::write_manifest(&directory, &library)?,
            };
            match output {
                crate::OutputFormat::Text => format!("{}\n", path.display()),
                crate::OutputFormat::Json => crate::output::json(&serde_json::json!({
                    "path": path.display().to_string(),
                }))?,
            }
        }
        Command::Session { .. } => unreachable!("lampas session dispatches before execute"),
        Command::Init { component } => init::run(component.as_deref(), output)?,
        Command::Update => {
            let update = lampas_update::run()?;
            if output.json() {
                crate::output::json(&serde_json::json!({
                    "current": update.current,
                    "latest": update.latest,
                    "updated": update.updated,
                }))?
            } else if update.updated {
                format!("updated lampas {} -> {}\n", update.current, update.latest)
            } else {
                format!("lampas {} is up to date\n", update.current)
            }
        }
    };
    Ok(output)
}

pub(crate) fn parse_override_spec(
    option: &'static str,
    spec: &str,
) -> Result<(lampas_core::ObjectId, std::path::PathBuf), Error> {
    parse_id_file(option, spec)
        .map_err(|message| Error::Replay(lampas_replay::Error::InvalidOverride(message)))
}

pub(crate) fn parse_id_file(
    option: &str,
    spec: &str,
) -> Result<(lampas_core::ObjectId, std::path::PathBuf), String> {
    let (id, path) = spec
        .split_once('=')
        .ok_or_else(|| format!("{option} expects ID=FILE, got {spec:?}"))?;
    let id = id
        .parse::<u32>()
        .map_err(|_| format!("{option} object id {id:?} is not a number"))?;
    if path.is_empty() {
        return Err(format!(
            "{option} override for object {id} has no file path"
        ));
    }
    Ok((
        lampas_core::ObjectId::from_raw(id),
        std::path::PathBuf::from(path),
    ))
}

pub(crate) fn parse_target_file(
    option: &str,
    spec: &str,
) -> Result<(String, std::path::PathBuf), String> {
    let (target, path) = spec
        .split_once('=')
        .ok_or_else(|| format!("{option} expects TARGET=FILE, got {spec:?}"))?;
    if target.is_empty() {
        return Err(format!("{option} override has no target before '='"));
    }
    if path.is_empty() {
        return Err(format!("{option} override for {target} has no file path"));
    }
    Ok((target.to_owned(), std::path::PathBuf::from(path)))
}

pub(crate) fn parse_edit_spec(
    spec: &str,
) -> Result<(u32, lampas_core::ObjectId, std::path::PathBuf), Error> {
    parse_edit_file(spec)
        .map_err(|message| Error::Replay(lampas_replay::Error::InvalidOverride(message)))
}

pub(crate) fn parse_edit_file(
    spec: &str,
) -> Result<(u32, lampas_core::ObjectId, std::path::PathBuf), String> {
    let (prefix, path) = spec
        .split_once('=')
        .ok_or_else(|| format!("--edit expects EVENT:ID=FILE, got {spec:?}"))?;
    let (event, id) = prefix
        .split_once(':')
        .ok_or_else(|| format!("--edit expects EVENT:ID=FILE, got {spec:?}"))?;
    let event = event
        .parse::<u32>()
        .map_err(|_| format!("--edit event {event:?} is not a number"))?;
    let id = id
        .parse::<u32>()
        .map_err(|_| format!("--edit object id {id:?} is not a number"))?;
    if path.is_empty() {
        return Err(format!(
            "--edit override for event {event} resource {id} has no file path"
        ));
    }
    Ok((
        event,
        lampas_core::ObjectId::from_raw(id),
        std::path::PathBuf::from(path),
    ))
}

pub(crate) fn parse_content_files(
    contents: &[String],
) -> Result<Vec<(lampas_core::ObjectId, Vec<u8>)>, Error> {
    let mut parsed = std::collections::BTreeMap::new();
    for spec in contents {
        let (id, path) = parse_override_spec("--content", spec)?;
        let bytes = std::fs::read(&path)?;
        if parsed.insert(id, bytes).is_some() {
            return Err(Error::Replay(lampas_replay::Error::InvalidOverride(
                format!("resource {} content is replaced more than once", id.raw()),
            )));
        }
    }
    Ok(parsed.into_iter().collect())
}

pub(crate) fn parse_state_overrides(
    specs: &[String],
) -> Result<lampas_model::StateOverride, String> {
    let mut state = lampas_model::StateOverride::default();
    for spec in specs {
        state.insert_spec(spec)?;
    }
    Ok(state)
}

fn parse_overrides(
    shaders: &[String],
    contents: &[String],
    edits: &[String],
) -> Result<lampas_replay::Overrides, Error> {
    let mut overrides = lampas_replay::Overrides::default();
    for spec in shaders {
        let (id, path) = parse_override_spec("--shader", spec)?;
        let bytes = std::fs::read(&path)?;
        let length = u32::try_from(bytes.len()).map_err(|_| {
            Error::Replay(lampas_replay::Error::InvalidOverride(format!(
                "--shader {} file {} is too large",
                id.raw(),
                path.display()
            )))
        })?;
        if bytes.len() % 4 != 0 {
            return Err(Error::Replay(lampas_replay::Error::InvalidOverride(
                format!(
                    "--shader {} file {} carries {length} bytes, which is not a multiple of 4",
                    id.raw(),
                    path.display()
                ),
            )));
        }
        let words = bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|chunk| u32::from_le_bytes(*chunk))
            .collect();
        overrides.insert_shader(id, words)?;
    }
    for (id, bytes) in parse_content_files(contents)? {
        overrides.insert_content(id, bytes)?;
    }
    for spec in edits {
        let (event, id, path) = parse_edit_spec(spec)?;
        let bytes = std::fs::read(&path)?;
        overrides.insert_edit(event, id, bytes)?;
    }
    Ok(overrides)
}

pub(crate) fn parse_source_filters(
    specs: &[String],
) -> Result<Vec<lampas_shader::debug::SourceFilter>, Error> {
    specs
        .iter()
        .map(|spec| {
            lampas_shader::debug::SourceFilter::parse(spec)
                .map_err(|message| Error::SourceFilter(format!("{spec}: {message}")))
        })
        .collect()
}

pub(crate) fn trace_scope(
    stage: ShaderTraceArg,
    workgroup: Option<&[u32]>,
    pixel: Option<&[u32]>,
    vertex: Option<u32>,
    instance: u32,
    invocation: Option<&[u32]>,
    primitive: Option<u32>,
    invocation_index: Option<u32>,
    tess_coord: Option<&[f32]>,
) -> Result<lampas_shader::trace::TraceScope, Error> {
    use lampas_shader::trace::TraceScope;
    if let Some(workgroup) = workgroup {
        if !matches!(stage, ShaderTraceArg::Compute) {
            return Err(Error::ShaderTraceSelection(
                "workgroup tracing requires --stage compute",
            ));
        }
        if pixel.is_some()
            || vertex.is_some()
            || invocation.is_some()
            || primitive.is_some()
            || invocation_index.is_some()
            || tess_coord.is_some()
        {
            return Err(Error::ShaderTraceSelection(
                "workgroup tracing cannot be combined with an invocation selection",
            ));
        }
        let [x, y, z] = workgroup else {
            return Err(Error::ShaderTraceSelection(
                "workgroup tracing requires three workgroup coordinates",
            ));
        };
        return Ok(TraceScope::Workgroup {
            workgroup: [*x, *y, *z],
        });
    }
    Ok(TraceScope::Invocation(trace_invocation(
        stage,
        pixel,
        vertex,
        instance,
        invocation,
        primitive,
        invocation_index,
        tess_coord,
    )?))
}

pub(crate) fn trace_export(
    out: &std::path::Path,
    view: &lampas_query::view::ShaderTraceView,
    force: bool,
) -> Result<String, Error> {
    let text = crate::output::json(view)?;
    crate::content::write_file(out, text.as_bytes(), force)?;
    Ok(format!("wrote {} bytes={}\n", out.display(), text.len()))
}

fn trace_invocation(
    stage: ShaderTraceArg,
    pixel: Option<&[u32]>,
    vertex: Option<u32>,
    instance: u32,
    invocation: Option<&[u32]>,
    primitive: Option<u32>,
    invocation_index: Option<u32>,
    tess_coord: Option<&[f32]>,
) -> Result<lampas_shader::trace::Invocation, Error> {
    use lampas_shader::trace::Invocation;
    let reject = |unexpected: bool, message: &'static str| -> Result<(), Error> {
        if unexpected {
            Err(Error::ShaderTraceSelection(message))
        } else {
            Ok(())
        }
    };
    let point = |invocation: Option<&[u32]>| -> Result<[u32; 3], Error> {
        let invocation = invocation.ok_or(Error::ShaderTraceSelection(
            "this stage requires --invocation X Y Z",
        ))?;
        let [x, y, z] = invocation else {
            return Err(Error::ShaderTraceSelection(
                "this stage requires three invocation coordinates",
            ));
        };
        Ok([*x, *y, *z])
    };
    match stage {
        ShaderTraceArg::Vertex => {
            reject(
                pixel.is_some()
                    || invocation.is_some()
                    || primitive.is_some()
                    || invocation_index.is_some()
                    || tess_coord.is_some(),
                "vertex tracing selects its invocation with --vertex and --instance",
            )?;
            let vertex = vertex.ok_or(Error::ShaderTraceSelection(
                "vertex tracing requires --vertex",
            ))?;
            Ok(Invocation::Vertex { vertex, instance })
        }
        ShaderTraceArg::Fragment => {
            reject(
                vertex.is_some()
                    || invocation.is_some()
                    || primitive.is_some()
                    || invocation_index.is_some()
                    || tess_coord.is_some(),
                "fragment tracing selects its invocation with --pixel",
            )?;
            let pixel = pixel.ok_or(Error::ShaderTraceSelection(
                "fragment tracing requires --pixel X Y",
            ))?;
            let [x, y] = pixel else {
                return Err(Error::ShaderTraceSelection(
                    "fragment tracing requires two pixel coordinates",
                ));
            };
            Ok(Invocation::Fragment { x: *x, y: *y })
        }
        ShaderTraceArg::Compute => {
            reject(
                pixel.is_some()
                    || vertex.is_some()
                    || primitive.is_some()
                    || invocation_index.is_some()
                    || tess_coord.is_some(),
                "compute tracing selects its invocation with --invocation X Y Z",
            )?;
            let [x, y, z] = point(invocation)?;
            Ok(Invocation::Compute { x, y, z })
        }
        ShaderTraceArg::Task => {
            reject(
                pixel.is_some()
                    || vertex.is_some()
                    || primitive.is_some()
                    || invocation_index.is_some()
                    || tess_coord.is_some(),
                "task tracing selects its invocation with --invocation X Y Z",
            )?;
            let [x, y, z] = point(invocation)?;
            Ok(Invocation::Task { x, y, z })
        }
        ShaderTraceArg::Mesh => {
            reject(
                pixel.is_some()
                    || vertex.is_some()
                    || primitive.is_some()
                    || invocation_index.is_some()
                    || tess_coord.is_some(),
                "mesh tracing selects its invocation with --invocation X Y Z",
            )?;
            let [x, y, z] = point(invocation)?;
            Ok(Invocation::Mesh { x, y, z })
        }
        ShaderTraceArg::Object => {
            reject(
                pixel.is_some()
                    || vertex.is_some()
                    || primitive.is_some()
                    || invocation_index.is_some()
                    || tess_coord.is_some(),
                "object tracing selects its invocation with --invocation X Y Z",
            )?;
            let [x, y, z] = point(invocation)?;
            Ok(Invocation::Object { x, y, z })
        }
        ShaderTraceArg::Tile => {
            reject(
                pixel.is_some()
                    || vertex.is_some()
                    || primitive.is_some()
                    || invocation_index.is_some()
                    || tess_coord.is_some(),
                "tile tracing selects its invocation with --invocation X Y Z",
            )?;
            let [x, y, z] = point(invocation)?;
            Ok(Invocation::Tile { x, y, z })
        }
        ShaderTraceArg::Geometry => {
            reject(
                pixel.is_some() || vertex.is_some() || invocation.is_some() || tess_coord.is_some(),
                "geometry tracing selects its invocation with --primitive and --invocation-index",
            )?;
            let primitive = primitive.ok_or(Error::ShaderTraceSelection(
                "geometry tracing requires --primitive",
            ))?;
            Ok(Invocation::Geometry {
                primitive,
                invocation: invocation_index.unwrap_or(0),
            })
        }
        ShaderTraceArg::TessellationControl => {
            reject(
                pixel.is_some() || vertex.is_some() || invocation.is_some() || tess_coord.is_some(),
                "tessellation control tracing selects its invocation with --primitive and --invocation-index",
            )?;
            let patch = primitive.ok_or(Error::ShaderTraceSelection(
                "tessellation control tracing requires --primitive",
            ))?;
            Ok(Invocation::TessellationControl {
                patch,
                vertex: invocation_index.unwrap_or(0),
            })
        }
        ShaderTraceArg::TessellationEvaluation => {
            reject(
                pixel.is_some()
                    || vertex.is_some()
                    || invocation.is_some()
                    || invocation_index.is_some(),
                "tessellation evaluation tracing selects its invocation with --primitive and --tess-coord U V W",
            )?;
            let patch = primitive.ok_or(Error::ShaderTraceSelection(
                "tessellation evaluation tracing requires --primitive",
            ))?;
            let coord = tess_coord.ok_or(Error::ShaderTraceSelection(
                "tessellation evaluation tracing requires --tess-coord U V W",
            ))?;
            let [u, v, w] = coord else {
                return Err(Error::ShaderTraceSelection(
                    "tessellation evaluation tracing requires three tessellation coordinates",
                ));
            };
            Ok(Invocation::TessellationEvaluation {
                patch,
                coord: [*u, *v, *w],
            })
        }
        ShaderTraceArg::RayGeneration
        | ShaderTraceArg::Intersection
        | ShaderTraceArg::AnyHit
        | ShaderTraceArg::ClosestHit
        | ShaderTraceArg::Miss
        | ShaderTraceArg::Callable => {
            use lampas_shader::trace::TraceStage;
            let stage = match stage {
                ShaderTraceArg::RayGeneration => TraceStage::RayGeneration,
                ShaderTraceArg::Intersection => TraceStage::Intersection,
                ShaderTraceArg::AnyHit => TraceStage::AnyHit,
                ShaderTraceArg::ClosestHit => TraceStage::ClosestHit,
                ShaderTraceArg::Miss => TraceStage::Miss,
                ShaderTraceArg::Callable => TraceStage::Callable,
                _ => unreachable!("ray tracing stage arm"),
            };
            reject(
                pixel.is_some()
                    || vertex.is_some()
                    || primitive.is_some()
                    || invocation_index.is_some()
                    || tess_coord.is_some(),
                "ray tracing stages select their invocation with --invocation X Y Z",
            )?;
            let [x, y, z] = point(invocation)?;
            Ok(Invocation::Ray { stage, x, y, z })
        }
    }
}

#[cfg(test)]
mod tests {
    use clap::Parser;

    use super::*;

    fn temp_dir(name: &str) -> std::path::PathBuf {
        let path = std::env::temp_dir().join(format!(
            "lampas-cli-override-{name}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&path).unwrap();
        path
    }

    #[test]
    fn parse_overrides_reads_shader_words_and_content_bytes() {
        let directory = temp_dir("ok");
        let shader = directory.join("shader.spv");
        let content = directory.join("content.raw");
        let header: Vec<u32> = vec![0x0723_0203, 0x0001_0000, 0, 4, 0];
        let mut shader_bytes = Vec::new();
        for word in &header {
            shader_bytes.extend_from_slice(&word.to_le_bytes());
        }
        std::fs::write(&shader, &shader_bytes).unwrap();
        std::fs::write(&content, [1u8, 2, 3, 4]).unwrap();
        let overrides = parse_overrides(
            &[format!("15={}", shader.display())],
            &[format!("7={}", content.display())],
            &[],
        )
        .unwrap();
        assert_eq!(
            overrides.summary(),
            vec!["shader 15 words=5", "content 7 bytes=4"]
        );
        assert_eq!(overrides.shaders().next().unwrap().0.raw(), 15);
        assert_eq!(overrides.contents().next().unwrap().1, &[1, 2, 3, 4]);

        std::fs::write(&shader, [0u8; 5]).unwrap();
        let error = parse_overrides(&[format!("15={}", shader.display())], &[], &[]).unwrap_err();
        assert!(error.to_string().contains("not a multiple of 4"));
        let _ = std::fs::remove_dir_all(&directory);
    }

    #[test]
    fn parse_overrides_rejects_malformed_and_duplicate_specifications() {
        let directory = temp_dir("bad");
        let content = directory.join("content.raw");
        std::fs::write(&content, [9u8; 2]).unwrap();
        let error = parse_overrides(&["15".to_owned()], &[], &[]).unwrap_err();
        assert!(error.to_string().contains("expects ID=FILE"));
        let error = parse_overrides(&["x=file".to_owned()], &[], &[]).unwrap_err();
        assert!(error.to_string().contains("is not a number"));
        let error = parse_overrides(&[], &["7=".to_owned()], &[]).unwrap_err();
        assert!(error.to_string().contains("has no file path"));
        let spec = format!("7={}", content.display());
        let error = parse_overrides(&[], &[spec.clone(), spec], &[]).unwrap_err();
        assert!(error.to_string().contains("more than once"));
        let error = parse_overrides(&[], &[], &["12:7".to_owned()]).unwrap_err();
        assert!(error.to_string().contains("expects EVENT:ID=FILE"));
        let error = parse_overrides(&[], &[], &["x:7=file".to_owned()]).unwrap_err();
        assert!(error.to_string().contains("not a number"));
        let error = parse_overrides(&[], &[], &["12:x=file".to_owned()]).unwrap_err();
        assert!(error.to_string().contains("not a number"));
        let error = parse_overrides(&[], &[], &["12:7=".to_owned()]).unwrap_err();
        assert!(error.to_string().contains("has no file path"));
        let edit = format!("12:7={}", content.display());
        let overrides = parse_overrides(&[], &[], std::slice::from_ref(&edit)).unwrap();
        assert_eq!(
            overrides.summary(),
            vec!["edit event 12 resource 7 bytes=2"]
        );
        let overrides = parse_overrides(&[], &[], &[edit.clone(), edit]).unwrap_err();
        assert!(overrides.to_string().contains("more than once"));
        let _ = std::fs::remove_dir_all(&directory);
    }

    #[test]
    fn parse_state_overrides_parses_reports_and_rejects_bad_specs() {
        let state = parse_state_overrides(&[
            "cull=back".to_owned(),
            "depth-test=off".to_owned(),
            "blend[1]=on".to_owned(),
            "write-mask=0x5".to_owned(),
        ])
        .unwrap();
        assert_eq!(
            state.summary(),
            vec![
                "cull=back",
                "depth-test=off",
                "blend[1]=on",
                "write-mask=rb",
            ]
        );
        let error = parse_state_overrides(&["cull=sideways".to_owned()]).unwrap_err();
        assert!(error.contains("cull expects"));
        let error = parse_state_overrides(&["unknown=on".to_owned()]).unwrap_err();
        assert!(error.contains("unknown state override key"));
        let state = parse_state_overrides(&[
            "front-face=ccw".to_owned(),
            "fill-mode=wireframe".to_owned(),
            "depth-bias=1,0.5,0.25".to_owned(),
            "viewport=0,0,64,32".to_owned(),
            "scissor=0,0,64,32".to_owned(),
            "stencil-reference=7".to_owned(),
            "stencil-front=keep,replace,zero,less".to_owned(),
            "blend-constants=1,1,1,1".to_owned(),
            "blend-src-color=src-alpha".to_owned(),
            "blend[0]=on".to_owned(),
            "alpha-to-coverage=on".to_owned(),
            "sample-mask=0xff".to_owned(),
        ])
        .unwrap();
        assert_eq!(state.summary().len(), 12);
        let error = parse_state_overrides(&["viewport=0,0".to_owned()]).unwrap_err();
        assert!(error.contains("viewport expects"));
        let error = parse_state_overrides(&["blend-src-color=sideways".to_owned()]).unwrap_err();
        assert!(error.contains("blend factor"));
    }

    #[test]
    fn trace_invocation_selects_ray_stages_and_launch_ids() {
        let invocation = trace_invocation(
            ShaderTraceArg::ClosestHit,
            None,
            None,
            0,
            Some(&[4, 5, 6]),
            None,
            None,
            None,
        )
        .unwrap();
        assert_eq!(
            invocation,
            lampas_shader::trace::Invocation::Ray {
                stage: lampas_shader::trace::TraceStage::ClosestHit,
                x: 4,
                y: 5,
                z: 6,
            }
        );
        assert_eq!(invocation.describe(), "closest-hit launch 4,5,6");
        let error = trace_invocation(
            ShaderTraceArg::RayGeneration,
            None,
            None,
            0,
            None,
            None,
            None,
            None,
        )
        .unwrap_err();
        assert!(error.to_string().contains("--invocation X Y Z"));
        let error = trace_invocation(
            ShaderTraceArg::Miss,
            Some(&[1, 2]),
            None,
            0,
            Some(&[0, 0, 0]),
            None,
            None,
            None,
        )
        .unwrap_err();
        assert!(error.to_string().contains("ray tracing stages"));
    }

    #[test]
    fn content_override_files_parse_once_per_resource() {
        let directory = temp_dir("content");
        let content = directory.join("content.raw");
        std::fs::write(&content, [1u8, 2, 3, 4]).unwrap();
        let spec = format!("7={}", content.display());
        let parsed =
            parse_content_files(&[spec.clone(), format!("8={}", content.display())]).unwrap();
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].0.raw(), 7);
        assert_eq!(parsed[0].1, vec![1, 2, 3, 4]);
        let error = parse_content_files(&[spec.clone(), spec]).unwrap_err();
        assert!(error.to_string().contains("more than once"));
        let _ = std::fs::remove_dir_all(&directory);
    }

    #[test]
    fn source_filters_parse_and_reject_invalid_specs() {
        let filters = parse_source_filters(&["probe.hlsl:12".to_owned(), "7".to_owned()])
            .expect("valid filters");
        assert_eq!(filters.len(), 2);
        assert!(
            filters[0].matches(&lampas_shader::debug::SourceLocation::new(
                Some("work\\shaders\\probe.hlsl".to_owned()),
                12,
                1,
            ))
        );
        assert!(filters[1].matches(&lampas_shader::debug::SourceLocation::new(None, 7, 1)));
        let error = parse_source_filters(&["probe.hlsl".to_owned()]).unwrap_err();
        assert!(error.to_string().contains("FILE:LINE"));
    }

    #[test]
    fn frame_is_scoped_to_capture_inspection_commands() {
        let parsed =
            crate::Arguments::try_parse_from(["lampas", "summary", "capture.lcap", "--frame", "2"])
                .unwrap();
        assert_eq!(parsed.command.frame(), Some(2));
        let parsed =
            crate::Arguments::try_parse_from(["lampas", "events", "capture.lcap", "--frame", "3"])
                .unwrap();
        assert_eq!(parsed.command.frame(), Some(3));
        let parsed = crate::Arguments::try_parse_from(["lampas", "layer"]).unwrap();
        assert_eq!(parsed.command.frame(), None);
        assert!(crate::Arguments::try_parse_from(["lampas", "layer", "--frame", "2"]).is_err());
        assert!(
            crate::Arguments::try_parse_from([
                "lampas",
                "android",
                "--frame",
                "2",
                "--package",
                "com.example.app",
            ])
            .is_err()
        );
    }
}
