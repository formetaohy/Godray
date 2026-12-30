use std::collections::BTreeSet;

use godray_frame::{Capture, Frame};
use godray_model::vulkan::ContentStage;

use crate::args::*;
use crate::{
    Error, android, annotations, buffer, content, diff, direct3d, direct3d11, init, metal, note,
    overdraw, replay_image, replay_target, report, search, select_frame, session, shader,
    shader_source, target, texel, views, vulkan,
};
fn replay_minimize_oracle(
    property: godray_minimize::Property,
    validate: bool,
    frame: Option<u32>,
) -> Result<godray_minimize::OracleKind, Error> {
    #[cfg(target_os = "android")]
    {
        Ok(godray_minimize::OracleKind::InProcess {
            property,
            validate,
            frame,
            runner: Box::new(move |candidate, validate, frame| {
                let mut argv = vec!["godray".to_owned(), "replay".to_owned()];
                if validate {
                    argv.push("--validate".to_owned());
                }
                if let Some(frame) = frame {
                    argv.push("--frame".to_owned());
                    argv.push(frame.to_string());
                }
                argv.push(candidate.display().to_string());
                let outcome = crate::embed::run_embedded(&argv);
                (!outcome.crashed).then(|| godray_minimize::ReplayRun {
                    code: Some(outcome.code),
                    stdout: outcome.stdout,
                    stderr: outcome.stderr,
                })
            }),
        })
    }
    #[cfg(not(target_os = "android"))]
    {
        Ok(godray_minimize::OracleKind::Replay {
            property,
            godray: godray_minimize::godray_executable().map_err(Error::Minimize)?,
            validate,
            frame,
        })
    }
}

pub(crate) fn execute(command: Command, session: &mut session::Session) -> Result<String, Error> {
    if let Some(capture) = command.validation_capture()
        && crate::capture_api(capture)? == godray_core::GraphicsApi::Metal
    {
        godray_metal::prepare_validation()?;
    }
    if let Some(text) = annotations::dispatch(&command, session)? {
        return Ok(text);
    }
    if let Some(text) = crate::remote::dispatch_target(&command)? {
        return Ok(text);
    }
    let frame = command.frame();
    if let Some(text) = replay_target::dispatch(&command, frame)? {
        return Ok(text);
    }
    if let Some(text) = views::dispatch(&command, frame, session)? {
        return Ok(text);
    }
    if let Some(text) = overdraw::dispatch(&command, frame, session)? {
        return Ok(text);
    }
    if let Some(text) = texel::dispatch(&command, frame, session)? {
        return Ok(text);
    }
    if let Some(text) = buffer::dispatch(&command, frame, session)? {
        return Ok(text);
    }
    if let Some(text) = direct3d::dispatch(&command, frame, session)? {
        return Ok(text);
    }
    if let Some(text) = direct3d11::dispatch(&command, frame, session)? {
        return Ok(text);
    }
    if let Some(text) = metal::dispatch(&command, frame, session)? {
        return Ok(text);
    }
    if let Some(text) = vulkan::dispatch(&command, frame, session)? {
        return Ok(text);
    }
    let output = match command {
        Command::Launch {
            name,
            apis,
            log,
            validate,
            program,
            ..
        } => target::launch(target::LaunchArgs {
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
        })?,
        Command::Arm { target, .. } => target::arm(target::ArmArgs { target })?,
        Command::Capture {
            target,
            out,
            api,
            skip,
            frames,
            timeout,
            max_bytes,
            debug,
            ..
        } => target::capture(target::CaptureArgs {
            target,
            out,
            api: api.map(|api| match api {
                CaptureApi::Vulkan => target::Api::Vulkan,
                CaptureApi::Direct3d => target::Api::Direct3d,
                CaptureApi::Metal => target::Api::Metal,
            }),
            skip,
            frames,
            timeout,
            max_bytes,
            pdb_dir: debug.pdb_dir,
        })?,
        Command::Targets { .. } => target::targets()?,
        Command::Stop {
            target, timeout, ..
        } => target::stop(target::StopArgs { target, timeout })?,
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
            format!("capture {}\n", outcome.path.display())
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
                godray_query::adapter::vulkan::memory_report(&data, index)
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
                crate::calls::text(&data, index, limit)?
            } else {
                let filter = filter.build()?;
                let frame = session.frame(&capture, index)?;
                let data = entry.borrow();
                crate::filter::validate_event_filter(
                    &capture,
                    &filter,
                    |resource| {
                        data.objects
                            .get(godray_core::ObjectId::from_raw(resource))
                            .is_some()
                    },
                    |pipeline| {
                        data.objects
                            .get(godray_core::ObjectId::from_raw(pipeline))
                            .is_some()
                    },
                )?;
                report::issues(&frame);
                let query = godray_query::adapter::vulkan::query_frame(&data, &frame);
                godray_query::view::events_text(
                    &query,
                    &filter,
                    draws,
                    limit,
                    |queue| godray_query::adapter::vulkan::queue_text(&data, queue),
                    |event| report::event_dependency(&frame, event.id),
                )
            }
        }
        Command::Resources {
            capture,
            kind,
            event,
            limit,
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
                            .all_edges()
                            .map(|edge| edge.resource)
                            .chain(entry.all_syncs().map(|point| point.resource))
                            .collect::<BTreeSet<_>>(),
                    )
                }
                None => None,
            };
            let data = entry.borrow();
            report::resources(&data, index, &kind, filter.as_ref(), limit)?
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
                crate::content::written_directory(&directory, exported.files.len(), exported.bytes)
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
                crate::content::written_path(&out, exported.bytes, exported.format)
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
            out,
            force,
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
                    aspect: aspect.map(Into::into),
                    depth_slice: slice,
                },
                out.is_some(),
            )?;
            content::finish_statistics(&statistics, out.as_deref(), force)?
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
            let content_inputs = crate::content_override::parse_content_inputs(&content)
                .map_err(|message| Error::Replay(godray_replay::Error::InvalidOverride(message)))?;
            let edit_inputs = crate::content_override::parse_edit_inputs(&edit)
                .map_err(|message| Error::Replay(godray_replay::Error::InvalidOverride(message)))?;
            let has_override_inputs = !content_inputs.is_empty() || !edit_inputs.is_empty();
            let mut overrides = parse_shader_overrides(&shader)?;
            let state_override = parse_state_overrides(&state)
                .map_err(|message| Error::Replay(godray_replay::Error::InvalidOverride(message)))?;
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
                        .map(godray_core::ObjectId::from_raw)
                        .or_else(|| entry.targets.first().copied().or(entry.depth_target))
                        .filter(|id| !id.is_none());
                    Some(godray_replay::Boundary {
                        event,
                        depth: entry.depth,
                        resource,
                        probe: None,
                    })
                }
                None => None,
            };
            let readback = image
                .map(godray_core::ObjectId::from_raw)
                .or_else(|| boundary.and_then(|boundary| boundary.resource))
                .or_else(|| data.presented_image(index));
            if out.is_some() && readback.is_none() {
                return Err(match event {
                    Some(event) => Error::MissingEventTarget { event },
                    None => Error::NoPresentedImage(capture.clone()),
                });
            }
            if has_override_inputs {
                data.attach_content(&capture, |frame, id, stage| {
                    frame == index
                        && match stage {
                            ContentStage::Start => true,
                            ContentStage::End => !no_compare || Some(id) == readback,
                        }
                })?;
                for input in &content_inputs {
                    let bytes = if input.needs_shape() {
                        let (shape, base) =
                            crate::content_override::vulkan_shape(&data, index, input.id, false)
                                .map_err(|message| {
                                    Error::Replay(godray_replay::Error::InvalidOverride(message))
                                })?;
                        crate::content_override::resolve_content(
                            input,
                            base.as_deref(),
                            &shape,
                            &format!("--content {}", input.id.raw()),
                        )
                        .map_err(|message| {
                            Error::Replay(godray_replay::Error::InvalidOverride(message))
                        })?
                    } else {
                        input.bytes.clone()
                    };
                    overrides.insert_content(input.id, bytes)?;
                }
                for input in &edit_inputs {
                    let bytes = if input.needs_shape() {
                        let (shape, base) =
                            crate::content_override::vulkan_shape(&data, index, input.id, true)
                                .map_err(|message| {
                                    Error::Replay(godray_replay::Error::InvalidOverride(message))
                                })?;
                        crate::content_override::resolve_edit(
                            input,
                            base.as_deref(),
                            &shape,
                            &format!("--edit event {} resource {}", input.event, input.id.raw()),
                        )
                        .map_err(|message| {
                            Error::Replay(godray_replay::Error::InvalidOverride(message))
                        })?
                    } else {
                        input.bytes.clone()
                    };
                    overrides.insert_edit(input.event, input.id, bytes)?;
                }
            }
            let plans: Vec<godray_replay::DevicePlan> = (0..data.devices.len())
                .map(|device_index| godray_replay::DevicePlan::of(&data, device_index))
                .collect::<Result<_, _>>()?;
            let requirements = godray_replay::Requirements {
                logic_op: state_override.logic_op.is_some(),
                depth_bounds: state_override.depth_bounds.is_some()
                    && state_override.depth_test != Some(false),
                rasterizer_discard: state_override.rasterizer_discard.is_some(),
                ..Default::default()
            };
            let options = godray_replay::Options {
                compare: !no_compare,
                validate,
                profile: false,
                profile_counters: false,
                boundary,
                target: readback,
                frame: Some(index),
                variant: None,
                overrides,
                state: state_override,
                image_compare: image_compare_options,
            };
            let active = godray_replay::used_devices(&data, frame.as_ref());
            let federation =
                std::thread::scope(|scope| -> Result<godray_replay::Federation, Error> {
                    let plans_ref = &plans;
                    let active_ref = &active;
                    let federation_thread = scope.spawn(|| {
                        godray_replay::Federation::create_planned(
                            plans_ref,
                            validate,
                            requirements,
                            active_ref,
                        )
                    });
                    let attach_result = if has_override_inputs {
                        Ok(())
                    } else {
                        data.attach_content(&capture, |frame, id, stage| {
                            frame == index
                                && match stage {
                                    ContentStage::Start => true,
                                    ContentStage::End => !no_compare || Some(id) == readback,
                                }
                        })
                    };
                    let federation_result = federation_thread
                        .join()
                        .expect("godray federation creation thread must not panic");
                    attach_result?;
                    Ok(federation_result?)
                })?;
            let mut report = godray_replay::replay_with_federation(&data, &options, federation)?;
            if let Some(comparison) = report.comparison.as_mut() {
                let candidates: BTreeSet<_> = comparison
                    .differences
                    .iter()
                    .map(|difference| difference.resource)
                    .collect();
                let atomic = godray_query::adapter::vulkan::atomic_written_resources(
                    &data,
                    &frame,
                    &candidates,
                );
                let mut protected: BTreeSet<_> = readback.into_iter().collect();
                protected.extend(data.presented_image(index));
                let derived = if candidates
                    .iter()
                    .any(|candidate| !atomic.contains(candidate))
                {
                    godray_query::adapter::vulkan::atomic_derived_resources(&data, &frame)
                } else {
                    BTreeSet::new()
                };
                let mut excluded_direct = 0u64;
                let mut excluded_derived = 0u64;
                let mut tolerated_derived = 0u64;
                let mut direct_resources = Vec::new();
                let mut derived_resources = Vec::new();
                let presented = data.presented_image(index);
                comparison.differences.retain(|difference| {
                    let resource = difference.resource;
                    if atomic.contains(&resource) {
                        excluded_direct += difference.differing;
                        direct_resources.push(resource);
                        return false;
                    }
                    if derived.contains(&resource) {
                        if protected.contains(&resource) {
                            if image.is_none()
                                && boundary.is_none()
                                && Some(resource) == presented
                                && difference.max_difference <= 16
                                && difference.differing.saturating_mul(100) <= difference.compared
                            {
                                tolerated_derived += difference.differing;
                            }
                            return true;
                        }
                        excluded_derived += difference.differing;
                        derived_resources.push(resource);
                        return false;
                    }
                    true
                });
                let excluded = excluded_direct + excluded_derived;
                if tolerated_derived > 0 {
                    comparison.tolerated_bytes =
                        comparison.tolerated_bytes.saturating_add(tolerated_derived);
                    report.warnings.push(format!(
                        "tolerated {tolerated_derived} differing byte(s) in the presented image because it depends on data written using atomic operations whose ordering can change between capture and replay, and the difference stays within 16 levels and 1% of compared bytes"
                    ));
                }
                if excluded > 0 {
                    comparison.differing_bytes =
                        comparison.differing_bytes.saturating_sub(excluded);
                    comparison.max_difference = comparison
                        .differences
                        .iter()
                        .map(|difference| difference.max_difference)
                        .max()
                        .unwrap_or(0);
                    comparison.first_difference = comparison
                        .differences
                        .first()
                        .map(|difference| (difference.resource, difference.first_difference));
                    if comparison.differing_bytes == 0 && comparison.proven {
                        comparison.identical = true;
                    }
                    if excluded_direct > 0 {
                        direct_resources.sort_unstable();
                        report.warnings.push(format!(
                            "excluded {} byte(s) in resource(s) {} from content comparison because their writing shader performs atomic operations that can change memory ordering between capture and replay",
                            excluded_direct,
                            direct_resources
                                .iter()
                                .map(|id| format!("#{}", id.raw()))
                                .collect::<Vec<_>>()
                                .join(", ")
                        ));
                    }
                    if excluded_derived > 0 {
                        derived_resources.sort_unstable();
                        report.warnings.push(format!(
                            "excluded {} byte(s) in resource(s) {} from content comparison because they depend on data written using atomic operations whose ordering can change between capture and replay",
                            excluded_derived,
                            derived_resources
                                .iter()
                                .map(|id| format!("#{}", id.raw()))
                                .collect::<Vec<_>>()
                                .join(", ")
                        ));
                    }
                }
            }
            if let Some(directory) = image_compare.diff_out.as_deref() {
                let images = report
                    .comparison
                    .as_ref()
                    .map_or(&[][..], |comparison| comparison.images.as_slice());
                let written = replay_image::export_heatmaps(directory, images, force)?;
                note(format!("heatmaps {} files={written}", directory.display()));
            }
            if let Some(path) = out.as_ref() {
                let image = report
                    .image
                    .as_ref()
                    .ok_or(Error::Replay(godray_replay::Error::NoPresentedImage))?;
                content::write_image(
                    image.width,
                    image.height,
                    1,
                    image.format,
                    image.aspect,
                    &image.pixels,
                    path,
                    force,
                )?;
            }
            let text = report::replay(&report, &data, out.as_deref());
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
            data.attach_content(&capture, |frame, _, _| frame == index)?;
            let (profile, validation) = godray_replay::profile_frame(
                &data,
                &godray_replay::Options {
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
        | Command::Overlap { .. }
        | Command::Sbt { .. }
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
            if records == 0 || records > godray_shader::trace::MAX_CAPACITY {
                return Err(Error::ShaderTraceRecords {
                    max: godray_shader::trace::MAX_CAPACITY,
                });
            }
            let entry = session.load(&capture)?;
            let index = select_frame(&entry.borrow(), &capture, frame)?;
            let mut data = entry.borrow_mut();
            data.attach_content(&capture, |frame_id, _, _| frame_id == index)?;
            let trace =
                godray_replay::trace::trace(&data, index, event, scope, group, validate, records)?;
            let view =
                godray_query::view::ShaderTraceView::new(&trace.value, trace.validation.as_ref())
                    .with_source_filter(&filters);
            if let Some(out) = out {
                let text = crate::output::json(&view)?;
                crate::content::write_file(&out, text.as_bytes(), force)?;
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
            modules,
        } => {
            let entry = session.load(&capture)?;
            let data = entry.borrow();
            if let Some(pattern) = find {
                let shaders = report::vulkan_shader_disassembly(&data)?;
                search::text(&pattern, limit, stage.map(search::trace_stage), &shaders)
            } else {
                let text = report::shaders(&data, modules);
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
            limit,
            debug: _,
        } => {
            let entry = session.load(&capture)?;
            let data = entry.borrow();
            godray_query::adapter::vulkan::vulkan_reflection_text(
                &data,
                shader.as_deref(),
                Some(limit),
            )
            .map_err(|error| Error::ResourceKind(error.to_string()))?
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
                godray_query::adapter::vulkan::memory_report(&data, index)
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
            let api = godray_format::RawFile::open(&capture)?.api;
            let plan = godray_minimize::load_plan(&capture, frame).map_err(Error::Minimize)?;
            let kind = if oracle.is_empty() {
                replay_minimize_oracle(property.into(), !no_validate, frame)?
            } else {
                let mut arguments = oracle;
                let program = arguments.remove(0);
                godray_minimize::OracleKind::Shell { program, arguments }
            };
            let mut tester = godray_minimize::ProcessOracle::new(kind)
                .with_replay_batch_parallel(api != godray_core::GraphicsApi::Vulkan);
            let outcome = godray_minimize::minimize_limited(
                plan.as_ref(),
                &capture,
                &out,
                &mut tester,
                max_bytes,
            )
            .map_err(Error::Minimize)?;
            report::minimize(&outcome, tester.notes())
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
            )?
        }
        Command::Annotations { .. } | Command::Annotate { .. } => {
            unreachable!("annotations dispatch before backend adapters")
        }
        Command::Memory { .. } => {
            unreachable!("memory dispatch before backend adapters")
        }
        Command::Overdraw { .. } => {
            unreachable!("overdraw dispatch before backend adapters")
        }
        Command::Databases { capture, .. } => {
            let api = godray_format::RawFile::open(&capture)?.api;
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
            let library = godray_capture::resolve_library(directory)?;
            let path = match manifest {
                None => library,
                Some(directory) => godray_capture::write_manifest(&directory, &library)?,
            };
            format!("{}\n", path.display())
        }
        Command::Session { .. } => unreachable!("godray session dispatches before execute"),
        Command::Relay => unreachable!("relay serves its protocol before execute"),
        Command::Init { component } => init::run(component.as_deref())?,
        Command::Update => godray_update::run()?,
        Command::Uninstall { dry_run, yes } => {
            godray_uninstall::run(godray_uninstall::Options { dry_run, yes })?
        }
        Command::UninstallCleanup { directory, parent } => {
            godray_uninstall::cleanup(&directory, parent)?;
            String::new()
        }
    };
    Ok(output)
}

pub(crate) fn parse_override_spec(
    option: &'static str,
    spec: &str,
) -> Result<(godray_core::ObjectId, std::path::PathBuf), Error> {
    parse_id_file(option, spec)
        .map_err(|message| Error::Replay(godray_replay::Error::InvalidOverride(message)))
}

pub(crate) fn parse_id_file(
    option: &str,
    spec: &str,
) -> Result<(godray_core::ObjectId, std::path::PathBuf), String> {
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
        godray_core::ObjectId::from_raw(id),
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

pub(crate) fn parse_state_overrides(
    specs: &[String],
) -> Result<godray_model::StateOverride, String> {
    let mut state = godray_model::StateOverride::default();
    for spec in specs {
        state.insert_spec(spec)?;
    }
    Ok(state)
}

fn parse_shader_overrides(shaders: &[String]) -> Result<godray_replay::Overrides, Error> {
    let mut overrides = godray_replay::Overrides::default();
    for spec in shaders {
        let (id, path) = parse_override_spec("--shader", spec)?;
        let bytes = std::fs::read(&path)?;
        let length = u32::try_from(bytes.len()).map_err(|_| {
            Error::Replay(godray_replay::Error::InvalidOverride(format!(
                "--shader {} file {} is too large",
                id.raw(),
                path.display()
            )))
        })?;
        if bytes.len() % 4 != 0 {
            return Err(Error::Replay(godray_replay::Error::InvalidOverride(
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
    Ok(overrides)
}

pub(crate) fn parse_source_filters(
    specs: &[String],
) -> Result<Vec<godray_shader::debug::SourceFilter>, Error> {
    specs
        .iter()
        .map(|spec| {
            godray_shader::debug::SourceFilter::parse(spec)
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
) -> Result<godray_shader::trace::TraceScope, Error> {
    use godray_shader::trace::TraceScope;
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
    view: &godray_query::view::ShaderTraceView,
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
) -> Result<godray_shader::trace::Invocation, Error> {
    use godray_shader::trace::Invocation;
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
            use godray_shader::trace::TraceStage;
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
