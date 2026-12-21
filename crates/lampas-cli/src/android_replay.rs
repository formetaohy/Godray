use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use lampas_core::{CaptureEnvironment, DeviceIdentity};

use crate::Error;
use crate::adb::{AdbTransport, checked, shell_quote, text};

const ANDROID_REPLAY_ENV: &str = "LAMPAS_ANDROID_REPLAY_APK";
const HELPER_PACKAGE: &str = "dev.lampas.replay";
const HELPER_COMPONENT: &str = "dev.lampas.replay/android.app.NativeActivity";
const HELPER_FILES: &str = "/storage/emulated/0/Android/data/dev.lampas.replay/files";
const REMOTE_PROPERTY_SEPARATOR: &str = "@@lampas-property@@";
const ERROR_MARKER: &str = ".lampas-error";
const INIT_WAIT_TENTHS: u32 = 300;
const JOB_WAIT_TENTHS: u32 = 36000;

static SEQUENCE: AtomicU64 = AtomicU64::new(0);

struct Upload {
    host: PathBuf,
    remote: String,
}

struct Pull {
    host: PathBuf,
    remote: String,
    force: bool,
}

struct DirectoryPull {
    host: PathBuf,
    remote: String,
    force: bool,
}

struct Plan {
    arguments: Vec<String>,
    uploads: Vec<Upload>,
    pulls: Vec<Pull>,
    directories: Vec<DirectoryPull>,
    replacements: Vec<(String, String)>,
}

struct Builder {
    token: String,
    capture_remote: String,
    arguments: Vec<String>,
    uploads: Vec<Upload>,
    pulls: Vec<Pull>,
    directories: Vec<DirectoryPull>,
    replacements: Vec<(String, String)>,
}

impl Builder {
    fn new(token: &str, capture: &Path) -> Self {
        let capture_remote = remote_path(token, "-capture.lcap");
        Self {
            token: token.to_owned(),
            capture_remote: capture_remote.clone(),
            arguments: Vec::new(),
            uploads: vec![Upload {
                host: capture.to_path_buf(),
                remote: capture_remote.clone(),
            }],
            pulls: Vec::new(),
            directories: Vec::new(),
            replacements: vec![(capture_remote, capture.display().to_string())],
        }
    }

    fn arg(&mut self, value: impl Into<String>) {
        self.arguments.push(value.into());
    }

    fn frame(&mut self, frame: Option<u32>) {
        if let Some(frame) = frame {
            self.arg("--frame");
            self.arg(frame.to_string());
        }
    }

    fn flag(&mut self, enabled: bool, flag: &str) {
        if enabled {
            self.arg(flag);
        }
    }

    fn value<T: ToString>(&mut self, flag: &str, value: Option<T>) {
        if let Some(value) = value {
            self.arg(flag);
            self.arg(value.to_string());
        }
    }

    fn input(&mut self, path: &Path) -> String {
        let remote = remote_path(&self.token, &format!("-input-{}", self.uploads.len()));
        self.replacements
            .push((remote.clone(), path.display().to_string()));
        self.uploads.push(Upload {
            host: path.to_path_buf(),
            remote: remote.clone(),
        });
        remote
    }

    fn output(&mut self, path: &Path, force: bool) -> String {
        let extension = path
            .extension()
            .and_then(|extension| extension.to_str())
            .filter(|extension| {
                !extension.is_empty() && extension.bytes().all(|byte| byte.is_ascii_alphanumeric())
            })
            .map(|extension| format!(".{extension}"))
            .unwrap_or_default();
        let remote = remote_path(
            &self.token,
            &format!("-output-{}{extension}", self.pulls.len()),
        );
        self.replacements
            .push((remote.clone(), path.display().to_string()));
        self.pulls.push(Pull {
            host: path.to_path_buf(),
            remote: remote.clone(),
            force,
        });
        remote
    }

    fn directory(&mut self, path: &Path, force: bool) -> String {
        let remote = remote_path(
            &self.token,
            &format!("-output-dir-{}", self.directories.len()),
        );
        self.replacements
            .push((remote.clone(), path.display().to_string()));
        self.directories.push(DirectoryPull {
            host: path.to_path_buf(),
            remote: remote.clone(),
            force,
        });
        remote
    }

    fn build(mut self) -> Plan {
        self.replacements
            .sort_by_key(|entry| std::cmp::Reverse(entry.0.len()));
        Plan {
            arguments: self.arguments,
            uploads: self.uploads,
            pulls: self.pulls,
            directories: self.directories,
            replacements: self.replacements,
        }
    }
}

fn remote_path(token: &str, suffix: &str) -> String {
    format!("{HELPER_FILES}/{token}{suffix}")
}

fn shader_trace_arg_name(arg: crate::ShaderTraceArg) -> &'static str {
    use crate::ShaderTraceArg;
    match arg {
        ShaderTraceArg::Vertex => "vertex",
        ShaderTraceArg::TessellationControl => "tessellation-control",
        ShaderTraceArg::TessellationEvaluation => "tessellation-evaluation",
        ShaderTraceArg::Geometry => "geometry",
        ShaderTraceArg::Fragment => "fragment",
        ShaderTraceArg::Compute => "compute",
        ShaderTraceArg::Task => "task",
        ShaderTraceArg::Mesh => "mesh",
        ShaderTraceArg::Object => "object",
        ShaderTraceArg::Tile => "tile",
        ShaderTraceArg::RayGeneration => "ray-generation",
        ShaderTraceArg::Intersection => "intersection",
        ShaderTraceArg::AnyHit => "any-hit",
        ShaderTraceArg::ClosestHit => "closest-hit",
        ShaderTraceArg::Miss => "miss",
        ShaderTraceArg::Callable => "callable",
    }
}

fn image_aspect_arg_name(arg: crate::ImageAspectArg) -> &'static str {
    use crate::ImageAspectArg;
    match arg {
        ImageAspectArg::Color => "color",
        ImageAspectArg::Depth => "depth",
        ImageAspectArg::Stencil => "stencil",
        ImageAspectArg::Plane0 => "plane0",
        ImageAspectArg::Plane1 => "plane1",
        ImageAspectArg::Plane2 => "plane2",
    }
}

fn property_arg_name(arg: crate::PropertyArg) -> &'static str {
    use crate::PropertyArg;
    match arg {
        PropertyArg::Differs => "differs",
        PropertyArg::Fails => "fails",
        PropertyArg::Identical => "identical",
        PropertyArg::Validation => "validation",
    }
}

fn aspect_arg_name(arg: crate::AspectArg) -> &'static str {
    use crate::AspectArg;
    match arg {
        AspectArg::Color => "color",
        AspectArg::Depth => "depth",
        AspectArg::Stencil => "stencil",
        AspectArg::Plane0 => "plane0",
        AspectArg::Plane1 => "plane1",
        AspectArg::Plane2 => "plane2",
        AspectArg::Planes => "planes",
    }
}

fn content_stage_arg_name(arg: crate::ContentStageArg) -> &'static str {
    use crate::ContentStageArg;
    match arg {
        ContentStageArg::Start => "start",
        ContentStageArg::End => "end",
    }
}

fn push_numbers<T: ToString>(builder: &mut Builder, flag: &str, values: &[T]) {
    builder.arg(flag);
    for value in values {
        builder.arg(value.to_string());
    }
}

impl Plan {
    fn of(
        command: &crate::Command,
        frame: Option<u32>,
        token: &str,
        emit_json: bool,
    ) -> Result<Self, Error> {
        let capture =
            crate::replay_target::capture_path(command).expect("replay command carries a capture");
        let mut builder = Builder::new(token, capture);
        let capture_remote = builder.capture_remote.clone();
        match command {
            crate::Command::Replay {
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
                builder.arg("replay");
                builder.arg(capture_remote);
                builder.frame(frame);
                builder.flag(*no_compare, "--no-compare");
                builder.flag(*validate, "--validate");
                builder.flag(emit_json, "--json");
                builder.value("--event", *event);
                builder.value("--image", *image);
                if image_compare.image_tolerance != 0.0 {
                    builder.arg("--image-tolerance");
                    builder.arg(image_compare.image_tolerance.to_string());
                }
                if image_compare.relative_tolerance != 0.0 {
                    builder.arg("--relative-tolerance");
                    builder.arg(image_compare.relative_tolerance.to_string());
                }
                builder.flag(image_compare.ignore_alpha, "--ignore-alpha");
                builder.flag(image_compare.nan_equal, "--nan-equal");
                if let Some(directory) = &image_compare.diff_out {
                    let remote = builder.directory(directory, *force);
                    builder.arg("--diff-out");
                    builder.arg(remote);
                }
                for value in state {
                    builder.arg("--state");
                    builder.arg(value.clone());
                }
                if let Some(out) = out {
                    let remote = builder.output(out, *force);
                    builder.arg("--out");
                    builder.arg(remote);
                    builder.flag(*force, "--force");
                } else {
                    builder.flag(*force, "--force");
                }
                for spec in shader {
                    let (id, path) = crate::parse_override_spec("--shader", spec)?;
                    let remote = builder.input(&path);
                    builder.arg("--shader");
                    builder.arg(format!("{}={remote}", id.raw()));
                }
                for spec in shader_source {
                    let parsed = crate::shader_source::parse_spec("--shader-source", spec)
                        .map_err(|message| crate::Error::ShaderSource {
                            target: spec.clone(),
                            message,
                        })?;
                    let remote = builder.input(&parsed.path);
                    builder.arg("--shader-source");
                    builder.arg(format!("{}={remote}", parsed.target_spec()));
                }
                for spec in content {
                    let (id, path) = crate::parse_override_spec("--content", spec)?;
                    let remote = builder.input(&path);
                    builder.arg("--content");
                    builder.arg(format!("{}={remote}", id.raw()));
                }
                for spec in edit {
                    let (event, id, path) = crate::parse_edit_spec(spec)?;
                    let remote = builder.input(&path);
                    builder.arg("--edit");
                    builder.arg(format!("{event}:{}={remote}", id.raw()));
                }
            }
            crate::Command::Profile {
                validate, counters, ..
            } => {
                builder.arg("profile");
                builder.arg(capture_remote);
                builder.frame(frame);
                builder.flag(*validate, "--validate");
                builder.flag(*counters, "--counters");
                builder.flag(emit_json, "--json");
            }
            crate::Command::Geometry {
                event,
                validate,
                instance,
                sub,
                first,
                count,
                out,
                cage,
                stage,
                force,
                ..
            } => {
                builder.arg("geometry");
                builder.arg(capture_remote);
                builder.arg(event.to_string());
                builder.frame(frame);
                builder.flag(*validate, "--validate");
                builder.arg("--instance");
                builder.arg(instance.to_string());
                builder.value("--sub", *sub);
                builder.arg("--first");
                builder.arg(first.to_string());
                builder.value("--count", *count);
                builder.flag(*cage, "--cage");
                let export_stage: lampas_query::geometry::ExportStage = stage
                    .unwrap_or(crate::GeometryStageArg::PreRasterization)
                    .into();
                if export_stage != lampas_query::geometry::ExportStage::PreRasterization {
                    builder.arg("--stage");
                    builder.arg(export_stage.name());
                }
                if let Some(out) = out {
                    let remote = builder.output(out, *force);
                    builder.arg("--out");
                    builder.arg(remote);
                    builder.flag(*force, "--force");
                } else {
                    builder.flag(*force, "--force");
                }
                builder.flag(emit_json, "--json");
            }
            crate::Command::Acceleration {
                event,
                resource,
                out,
                force,
                ..
            } => {
                builder.arg("acceleration");
                builder.arg(capture_remote);
                builder.frame(frame);
                builder.value("--event", *event);
                builder.value("--resource", *resource);
                if let Some(out) = out {
                    let remote = builder.output(out, *force);
                    builder.arg("--out");
                    builder.arg(remote);
                    builder.flag(*force, "--force");
                } else {
                    builder.flag(*force, "--force");
                }
                builder.flag(emit_json, "--json");
            }
            crate::Command::History {
                x,
                y,
                resource,
                aspect,
                mip,
                layer,
                events,
                validate,
                dynamic,
                ..
            } => {
                builder.arg("history");
                builder.arg(capture_remote);
                builder.arg(x.to_string());
                builder.arg(y.to_string());
                builder.frame(frame);
                builder.value("--resource", *resource);
                builder.arg("--aspect");
                builder.arg(image_aspect_arg_name(*aspect));
                builder.arg("--mip");
                builder.arg(mip.to_string());
                builder.arg("--layer");
                builder.arg(layer.to_string());
                builder.arg("--events");
                builder.arg(events.to_string());
                builder.flag(*dynamic, "--dynamic");
                builder.flag(*validate, "--validate");
                builder.flag(emit_json, "--json");
            }
            crate::Command::Trace {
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
                builder.arg("trace");
                builder.arg(capture_remote);
                builder.arg(event.to_string());
                builder.frame(frame);
                builder.arg("--stage");
                builder.arg(shader_trace_arg_name(*stage));
                if let Some(group) = group {
                    builder.arg("--group");
                    builder.arg(group.to_string());
                }
                if let Some(pixel) = pixel {
                    push_numbers(&mut builder, "--pixel", pixel);
                }
                builder.value("--vertex", *vertex);
                builder.arg("--instance");
                builder.arg(instance.to_string());
                if let Some(invocation) = invocation {
                    push_numbers(&mut builder, "--invocation", invocation);
                }
                if let Some(workgroup) = workgroup {
                    push_numbers(&mut builder, "--workgroup", workgroup);
                }
                builder.value("--primitive", *primitive);
                builder.value("--invocation-index", *invocation_index);
                if let Some(tess_coord) = tess_coord {
                    push_numbers(&mut builder, "--tess-coord", tess_coord);
                }
                if let Some(export) = export {
                    builder.arg("--export");
                    builder.arg(export.clone());
                }
                builder.arg("--records");
                builder.arg(records.to_string());
                for value in source {
                    builder.arg("--source");
                    builder.arg(value.clone());
                }
                builder.flag(*validate, "--validate");
                builder.flag(emit_json, "--json");
                if let Some(out) = out {
                    let remote = builder.output(out, *force);
                    builder.arg("--out");
                    builder.arg(remote);
                    builder.flag(*force, "--force");
                }
            }
            crate::Command::Messages {
                event,
                stage,
                group,
                export,
                limit,
                validate,
                ..
            } => {
                builder.arg("messages");
                builder.arg(capture_remote);
                builder.arg(event.to_string());
                builder.frame(frame);
                if let Some(stage) = stage {
                    builder.arg("--stage");
                    builder.arg(shader_trace_arg_name(*stage));
                }
                if let Some(group) = group {
                    builder.arg("--group");
                    builder.arg(group.to_string());
                }
                if let Some(export) = export {
                    builder.arg("--export");
                    builder.arg(export.clone());
                }
                builder.arg("--limit");
                builder.arg(limit.to_string());
                builder.flag(*validate, "--validate");
                builder.flag(emit_json, "--json");
            }
            crate::Command::Usage {
                resource, dynamic, ..
            } => {
                builder.arg("usage");
                builder.arg(capture_remote);
                builder.frame(frame);
                builder.arg("--resource");
                builder.arg(resource.to_string());
                builder.flag(*dynamic, "--dynamic");
                builder.flag(emit_json, "--json");
            }
            crate::Command::Flow {
                event,
                resource,
                depth,
                dynamic,
                ..
            } => {
                builder.arg("flow");
                builder.arg(capture_remote);
                builder.frame(frame);
                builder.value("--event", *event);
                builder.value("--resource", *resource);
                builder.arg("--depth");
                builder.arg(depth.to_string());
                builder.flag(*dynamic, "--dynamic");
                builder.flag(emit_json, "--json");
            }
            crate::Command::Constants {
                event,
                stage,
                dynamic,
                ..
            } => {
                builder.arg("constants");
                builder.arg(capture_remote);
                builder.arg(event.to_string());
                builder.frame(frame);
                if let Some(stage) = stage {
                    builder.arg("--stage");
                    builder.arg(shader_trace_arg_name(*stage));
                }
                builder.flag(*dynamic, "--dynamic");
                builder.flag(emit_json, "--json");
            }
            crate::Command::Content {
                resource,
                stage,
                event,
                validate,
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
                builder.arg("content");
                builder.arg(capture_remote);
                builder.frame(frame);
                builder.value("--resource", *resource);
                builder.value("--event", *event);
                builder.arg("--stage");
                builder.arg(content_stage_arg_name(*stage));
                builder.flag(*validate, "--validate");
                builder.arg("--mip");
                builder.arg(mip.to_string());
                builder.arg("--layer");
                builder.arg(layer.to_string());
                builder.arg("--sample");
                builder.arg(sample.to_string());
                builder.value("--aspect", aspect.map(aspect_arg_name));
                builder.value("--slice", *slice);
                if let Some(directory) = dir {
                    let remote = builder.directory(directory, *force);
                    builder.arg("--dir");
                    builder.arg(remote);
                    builder.flag(*force, "--force");
                } else if let Some(out) = out {
                    let remote = builder.output(out, *force);
                    builder.arg("--out");
                    builder.arg(remote);
                    builder.flag(*force, "--force");
                } else {
                    builder.flag(*force, "--force");
                }
                builder.flag(emit_json, "--json");
            }
            crate::Command::Buffer(arguments) => {
                builder.arg("buffer");
                builder.arg(capture_remote);
                builder.frame(frame);
                builder.arg("--resource");
                builder.arg(arguments.resource.to_string());
                builder.arg("--stage");
                builder.arg(content_stage_arg_name(arguments.stage));
                builder.value("--event", arguments.event);
                builder.flag(arguments.validate, "--validate");
                builder.value("--shader", arguments.shader.as_deref());
                builder.value("--binding", arguments.binding.as_deref());
                builder.value("--format", arguments.format.as_deref());
                builder.flag(arguments.row_major, "--row-major");
                builder.arg("--offset");
                builder.arg(arguments.offset.to_string());
                builder.value("--stride", arguments.stride);
                builder.value("--count", arguments.count);
                builder.value("--first", arguments.first);
                builder.value("--limit", arguments.limit);
                builder.value("--page", arguments.page);
                builder.value("--page-size", arguments.page_size);
                if let Some(out) = &arguments.out {
                    let remote = builder.output(out, arguments.force);
                    builder.arg("--out");
                    builder.arg(remote);
                    builder.flag(arguments.force, "--force");
                } else {
                    builder.flag(arguments.force, "--force");
                }
                builder.flag(emit_json, "--json");
            }
            crate::Command::Stats {
                resource,
                stage,
                event,
                validate,
                mip,
                layer,
                sample,
                aspect,
                slice,
                ..
            } => {
                builder.arg("stats");
                builder.arg(capture_remote);
                builder.frame(frame);
                builder.value("--resource", *resource);
                builder.value("--event", *event);
                builder.arg("--stage");
                builder.arg(content_stage_arg_name(*stage));
                builder.flag(*validate, "--validate");
                builder.arg("--mip");
                builder.arg(mip.to_string());
                builder.arg("--layer");
                builder.arg(layer.to_string());
                builder.arg("--sample");
                builder.arg(sample.to_string());
                builder.value("--aspect", aspect.map(image_aspect_arg_name));
                builder.value("--slice", *slice);
                builder.flag(emit_json, "--json");
            }
            crate::Command::Texel {
                resource,
                stage,
                event,
                mip,
                layer,
                sample,
                aspect,
                slice,
                x,
                y,
                region,
                validate,
                ..
            } => {
                builder.arg("texel");
                builder.arg(capture_remote);
                builder.frame(frame);
                builder.value("--resource", *resource);
                builder.value("--event", *event);
                builder.arg("--stage");
                builder.arg(content_stage_arg_name(*stage));
                builder.flag(*validate, "--validate");
                builder.arg("--mip");
                builder.arg(mip.to_string());
                builder.arg("--layer");
                builder.arg(layer.to_string());
                builder.arg("--sample");
                builder.arg(sample.to_string());
                builder.value("--aspect", aspect.map(image_aspect_arg_name));
                builder.value("--slice", *slice);
                if let Some(x) = x {
                    builder.arg("--x");
                    builder.arg(x.to_string());
                }
                if let Some(y) = y {
                    builder.arg("--y");
                    builder.arg(y.to_string());
                }
                if let Some(region) = region {
                    builder.arg("--region");
                    for value in region {
                        builder.arg(value.to_string());
                    }
                }
                builder.flag(emit_json, "--json");
            }
            crate::Command::Instrumentation {
                event: Some(event),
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
                validate,
                ..
            } => {
                builder.arg("instrumentation");
                builder.arg(capture_remote);
                builder.frame(frame);
                builder.arg("--event");
                builder.arg(event.to_string());
                if let Some(stage) = stage {
                    builder.arg("--stage");
                    builder.arg(shader_trace_arg_name(*stage));
                }
                builder.value("--group", *group);
                if let Some(pixel) = pixel {
                    push_numbers(&mut builder, "--pixel", pixel);
                }
                builder.value("--vertex", *vertex);
                builder.arg("--instance");
                builder.arg(instance.to_string());
                if let Some(invocation) = invocation {
                    push_numbers(&mut builder, "--invocation", invocation);
                }
                if let Some(workgroup) = workgroup {
                    push_numbers(&mut builder, "--workgroup", workgroup);
                }
                builder.value("--primitive", *primitive);
                builder.value("--invocation-index", *invocation_index);
                if let Some(tess_coord) = tess_coord {
                    push_numbers(&mut builder, "--tess-coord", tess_coord);
                }
                if let Some(export) = export {
                    builder.arg("--export");
                    builder.arg(export.clone());
                }
                builder.arg("--records");
                builder.arg(records.to_string());
                builder.flag(*validate, "--validate");
                builder.flag(emit_json, "--json");
            }
            crate::Command::Minimize {
                out,
                max_bytes,
                property,
                oracle,
                no_validate,
                ..
            } => {
                if !oracle.is_empty() {
                    return Err(Error::Android(
                        "custom minimize oracles run on the host and cannot replay an Android capture on its device; use the built-in replay oracle"
                            .to_owned(),
                    ));
                }
                builder.arg("minimize");
                builder.arg(capture_remote);
                builder.frame(frame);
                let remote = builder.output(out, false);
                builder.arg("--out");
                builder.arg(remote);
                builder.value("--max-bytes", *max_bytes);
                builder.arg("--property");
                builder.arg(property_arg_name(*property));
                builder.flag(*no_validate, "--no-validate");
                builder.flag(emit_json, "--json");
            }
            _ => unreachable!("replay target dispatch reached a non replay command"),
        }
        Ok(builder.build())
    }
}

pub(crate) fn execute_with_transport<T: AdbTransport + ?Sized>(
    transport: &mut T,
    recorded: &CaptureEnvironment,
    command: &crate::Command,
    frame: Option<u32>,
    requested: Option<&str>,
    emit_json: bool,
) -> Result<String, Error> {
    execute_inner(
        transport, recorded, command, frame, requested, None, emit_json,
    )
}

#[cfg(test)]
fn execute_with_apk<T: AdbTransport + ?Sized>(
    transport: &mut T,
    recorded: &CaptureEnvironment,
    command: &crate::Command,
    frame: Option<u32>,
    requested: Option<&str>,
    apk: &Path,
    emit_json: bool,
) -> Result<String, Error> {
    execute_inner(
        transport,
        recorded,
        command,
        frame,
        requested,
        Some(apk),
        emit_json,
    )
}

fn execute_inner<T: AdbTransport + ?Sized>(
    transport: &mut T,
    recorded: &CaptureEnvironment,
    command: &crate::Command,
    frame: Option<u32>,
    requested: Option<&str>,
    apk: Option<&Path>,
    emit_json: bool,
) -> Result<String, Error> {
    let serial = resolve_device(transport, requested, recorded)?;
    let abi = device_abi(transport, &serial)?;
    let host_apk = match apk {
        Some(path) => path.to_path_buf(),
        None => resolve_apk(&abi)?,
    };
    ensure_helper(transport, &serial, &host_apk)?;
    let token = format!(
        "r{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    );
    let plan = Plan::of(command, frame, &token, emit_json)?;
    for pull in &plan.pulls {
        if !pull.force && pull.host.exists() {
            return Err(Error::DestinationExists {
                path: pull.host.clone(),
            });
        }
    }
    let args_remote = remote_path(&token, ".args");
    let temp_args = TempArgs::create(&token, &plan.arguments)?;
    let outcome = stage_and_run(
        transport,
        &serial,
        &token,
        &plan,
        &temp_args.path,
        &args_remote,
    )
    .and_then(|outcome| finish(transport, &serial, &outcome, &plan));
    drop(temp_args);
    let cleanup = cleanup_remote(transport, &serial, &token, &plan, &args_remote);
    match (outcome, cleanup) {
        (Err(error), _) => Err(error),
        (Ok(_), Err(error)) => Err(error),
        (Ok(output), Ok(_)) => Ok(output),
    }
}

struct TempArgs {
    path: PathBuf,
}

impl TempArgs {
    fn create(token: &str, arguments: &[String]) -> Result<Self, Error> {
        let path = std::env::temp_dir().join(format!("lampas-android-args-{token}.txt"));
        let mut text = String::new();
        for argument in arguments {
            text.push_str(argument);
            text.push('\n');
        }
        std::fs::write(&path, text)?;
        Ok(Self { path })
    }
}

impl Drop for TempArgs {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

struct Outcome {
    status: i32,
    stdout: String,
    stderr: String,
}

fn launch_activity<T: AdbTransport + ?Sized>(
    transport: &mut T,
    serial: &str,
    arguments: &str,
) -> Result<(), Error> {
    let command = format!("am start -n {HELPER_COMPONENT} {arguments}");
    let started = shell_checked(transport, serial, &command, "launch Android replay helper")?;
    if started
        .lines()
        .any(|line| line.trim_start().starts_with("Error"))
    {
        return Err(Error::Android(format!(
            "launching Android replay helper failed: {}",
            started.trim()
        )));
    }
    Ok(())
}

fn wait_for_status<T: AdbTransport + ?Sized>(
    transport: &mut T,
    serial: &str,
    token: &str,
    timeout_tenths: u32,
) -> Result<i32, Error> {
    let status = remote_path(token, ".status");
    let started = remote_path(token, ".started");
    let error_marker = remote_path("", ERROR_MARKER);
    let script = format!(
        "i=0; while [ ! -f {status} ]; do if [ -f {error_marker} ]; then echo @@lampas-error; exit 0; fi; if command -v pidof >/dev/null 2>&1 && ! pidof {HELPER_PACKAGE} >/dev/null 2>&1 && {{ [ -f {started} ] || [ $i -ge 100 ]; }}; then echo @@lampas-crashed; exit 0; fi; i=$((i+1)); if [ $i -ge {timeout_tenths} ]; then echo @@lampas-timeout; exit 0; fi; sleep 0.1; done; cat {status}",
        status = shell_quote(&status),
        started = shell_quote(&started),
        error_marker = shell_quote(&error_marker),
    );
    let output = transport.run(&shell_args(serial, &script))?;
    let stdout = text(&output.stdout);
    let trimmed = stdout.trim();
    match trimmed {
        "@@lampas-error" => {
            let message = read_remote_text(transport, serial, &error_marker)?;
            let message = message.trim();
            return Err(Error::Android(if message.is_empty() {
                "Android replay helper reported an error".to_owned()
            } else {
                format!("Android replay helper failed: {message}")
            }));
        }
        "@@lampas-crashed" => {
            let stderr = read_remote_text(transport, serial, &remote_path(token, ".stderr"))?;
            let detail = stderr.trim();
            return Err(Error::Android(if detail.is_empty() {
                "Android replay helper crashed".to_owned()
            } else {
                format!("Android replay helper crashed: {detail}")
            }));
        }
        "@@lampas-timeout" => {
            return Err(Error::Android("Android replay helper timed out".to_owned()));
        }
        _ => {}
    }
    if trimmed.is_empty() || output.status != 0 {
        let stderr = text(&output.stderr);
        let detail = if !stderr.trim().is_empty() {
            stderr.trim().to_owned()
        } else if trimmed.is_empty() {
            format!("exit status {}", output.status)
        } else {
            trimmed.to_owned()
        };
        return Err(Error::Android(format!(
            "Android replay helper wait failed: {detail}"
        )));
    }
    trimmed.parse::<i32>().map_err(|_| {
        Error::Android(format!(
            "Android replay helper returned an invalid status {trimmed:?}"
        ))
    })
}

fn stage_and_run<T: AdbTransport + ?Sized>(
    transport: &mut T,
    serial: &str,
    token: &str,
    plan: &Plan,
    args_local: &Path,
    args_remote: &str,
) -> Result<Outcome, Error> {
    let mut uploads = Vec::with_capacity(plan.uploads.len() + 1);
    uploads.push(Upload {
        host: args_local.to_path_buf(),
        remote: args_remote.to_owned(),
    });
    uploads.extend(plan.uploads.iter().map(|upload| Upload {
        host: upload.host.clone(),
        remote: upload.remote.clone(),
    }));
    for upload in &uploads {
        let args = vec![
            OsString::from("-s"),
            OsString::from(serial),
            OsString::from("push"),
            upload.host.as_os_str().to_owned(),
            OsString::from(&upload.remote),
        ];
        checked(transport.run(&args)?, "push Android replay input")?;
    }
    let paths = uploads
        .iter()
        .map(|upload| shell_quote(&upload.remote))
        .collect::<Vec<_>>()
        .join(" ");
    shell_checked(
        transport,
        serial,
        &format!("chmod 644 {paths}"),
        "make Android replay inputs readable by the helper",
    )?;
    launch_activity(
        transport,
        serial,
        &format!("--es token {}", shell_quote(token)),
    )?;
    let status = wait_for_status(transport, serial, token, JOB_WAIT_TENTHS)?;
    let job_stdout = read_remote_text(transport, serial, &remote_path(token, ".stdout"))?;
    let job_stderr = read_remote_text(transport, serial, &remote_path(token, ".stderr"))?;
    Ok(Outcome {
        status,
        stdout: job_stdout,
        stderr: job_stderr,
    })
}

fn read_remote_text<T: AdbTransport + ?Sized>(
    transport: &mut T,
    serial: &str,
    remote: &str,
) -> Result<String, Error> {
    let args = vec![
        OsString::from("-s"),
        OsString::from(serial),
        OsString::from("exec-out"),
        OsString::from("cat"),
        OsString::from(remote),
    ];
    let output = transport.run(&args)?;
    Ok(if output.status == 0 {
        text(&output.stdout)
    } else {
        String::new()
    })
}

fn remove_remote_paths<T: AdbTransport + ?Sized>(
    transport: &mut T,
    serial: &str,
    paths: &[String],
    context: &str,
) -> Result<(), Error> {
    if paths.is_empty() {
        return Ok(());
    }
    let quoted = paths
        .iter()
        .map(|path| shell_quote(path))
        .collect::<Vec<_>>()
        .join(" ");
    shell_checked(transport, serial, &format!("rm -f {quoted}"), context)?;
    Ok(())
}

fn remove_remote_directories<T: AdbTransport + ?Sized>(
    transport: &mut T,
    serial: &str,
    paths: &[String],
    context: &str,
) -> Result<(), Error> {
    if paths.is_empty() {
        return Ok(());
    }
    let quoted = paths
        .iter()
        .map(|path| shell_quote(path))
        .collect::<Vec<_>>()
        .join(" ");
    shell_checked(transport, serial, &format!("rm -rf {quoted}"), context)?;
    Ok(())
}

fn token_files(token: &str) -> Vec<String> {
    vec![
        remote_path(token, ".started"),
        remote_path(token, ".status"),
        remote_path(token, ".status.tmp"),
        remote_path(token, ".stdout"),
        remote_path(token, ".stderr"),
        remote_path("", ERROR_MARKER),
    ]
}

fn cleanup_remote<T: AdbTransport + ?Sized>(
    transport: &mut T,
    serial: &str,
    token: &str,
    plan: &Plan,
    args_remote: &str,
) -> Result<(), Error> {
    let mut paths = token_files(token);
    paths.push(args_remote.to_owned());
    for upload in &plan.uploads {
        paths.push(upload.remote.clone());
    }
    for pull in &plan.pulls {
        paths.push(pull.remote.clone());
    }
    let mut directories = Vec::with_capacity(plan.directories.len());
    for directory in &plan.directories {
        directories.push(directory.remote.clone());
    }
    let files = remove_remote_paths(
        transport,
        serial,
        &paths,
        "remove Android replay staging files",
    );
    let directories = remove_remote_directories(
        transport,
        serial,
        &directories,
        "remove Android replay output directories",
    );
    match (files, directories) {
        (Err(error), _) => Err(error),
        (Ok(()), Err(error)) => Err(error),
        (Ok(()), Ok(())) => Ok(()),
    }
}

fn finish<T: AdbTransport + ?Sized>(
    transport: &mut T,
    serial: &str,
    outcome: &Outcome,
    plan: &Plan,
) -> Result<String, Error> {
    for pull in &plan.pulls {
        if !remote_exists(transport, serial, &pull.remote)? {
            continue;
        }
        let mut temporary = pull.host.as_os_str().to_owned();
        temporary.push(format!(".{}.part", std::process::id()));
        let temporary = PathBuf::from(temporary);
        let _ = std::fs::remove_file(&temporary);
        let args = vec![
            OsString::from("-s"),
            OsString::from(serial),
            OsString::from("exec-out"),
            OsString::from("cat"),
            OsString::from(&pull.remote),
        ];
        if let Err(error) = transport.copy_out(&args, &temporary) {
            let _ = std::fs::remove_file(&temporary);
            return Err(error);
        }
        if pull.force {
            let _ = std::fs::remove_file(&pull.host);
        } else if pull.host.exists() {
            let _ = std::fs::remove_file(&temporary);
            return Err(Error::DestinationExists {
                path: pull.host.clone(),
            });
        }
        if let Err(error) = std::fs::rename(&temporary, &pull.host) {
            let _ = std::fs::remove_file(&temporary);
            return Err(error.into());
        }
    }
    for pull in &plan.directories {
        pull_directory(transport, serial, pull)?;
    }
    let stdout = substitute(&outcome.stdout, &plan.replacements);
    let stderr = substitute(&outcome.stderr, &plan.replacements);
    if outcome.status == 0 {
        if !stderr.is_empty() {
            crate::note(stderr.trim_end_matches('\n'));
        }
        return Ok(stdout);
    }
    let mut message = stderr.trim().to_owned();
    if let Some(rest) = message.strip_prefix("error ") {
        message = rest.to_owned();
    }
    if message.is_empty() {
        message = format!(
            "Android replay helper exited with status {}",
            outcome.status
        );
    }
    let error = Error::Remote {
        message,
        code: outcome.status,
    };
    Err(error.with_output(stdout))
}

fn pull_directory<T: AdbTransport + ?Sized>(
    transport: &mut T,
    serial: &str,
    pull: &DirectoryPull,
) -> Result<(), Error> {
    let output = transport.run(&shell_args(
        serial,
        &format!("ls -1 {}", shell_quote(&pull.remote)),
    ))?;
    if output.status != 0 {
        return Ok(());
    }
    let listing = text(&output.stdout);
    let names = listing
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>();
    if names.is_empty() {
        return Ok(());
    }
    for name in &names {
        if name.contains('/')
            || name.contains('\\')
            || *name == "."
            || *name == ".."
            || name.contains('\0')
        {
            return Err(Error::Android(format!(
                "Android replay output directory returned an invalid file name {name:?}"
            )));
        }
    }
    std::fs::create_dir_all(&pull.host)?;
    for name in names {
        let remote = format!("{}/{name}", pull.remote);
        let destination = pull.host.join(name);
        let mut temporary_path = destination.as_os_str().to_owned();
        temporary_path.push(format!(".{}.part", std::process::id()));
        let temporary = PathBuf::from(temporary_path);
        let _ = std::fs::remove_file(&temporary);
        let args = vec![
            OsString::from("-s"),
            OsString::from(serial),
            OsString::from("exec-out"),
            OsString::from("cat"),
            OsString::from(&remote),
        ];
        if let Err(error) = transport.copy_out(&args, &temporary) {
            let _ = std::fs::remove_file(&temporary);
            return Err(error);
        }
        if pull.force {
            let _ = std::fs::remove_file(&destination);
        } else if destination.exists() {
            let _ = std::fs::remove_file(&temporary);
            return Err(Error::DestinationExists { path: destination });
        }
        if let Err(error) = std::fs::rename(&temporary, &destination) {
            let _ = std::fs::remove_file(&temporary);
            return Err(error.into());
        }
    }
    Ok(())
}

fn substitute(input: &str, replacements: &[(String, String)]) -> String {
    let mut output = input.to_owned();
    for (from, to) in replacements {
        output = output.replace(from, to);
    }
    output
}

fn shell_args(serial: &str, command: &str) -> Vec<OsString> {
    vec![
        OsString::from("-s"),
        OsString::from(serial),
        OsString::from("shell"),
        OsString::from(command),
    ]
}

fn shell_checked<T: AdbTransport + ?Sized>(
    transport: &mut T,
    serial: &str,
    command: &str,
    context: &str,
) -> Result<String, Error> {
    checked(transport.run(&shell_args(serial, command))?, context)
}

fn remote_exists<T: AdbTransport + ?Sized>(
    transport: &mut T,
    serial: &str,
    remote: &str,
) -> Result<bool, Error> {
    let output = transport.run(&shell_args(
        serial,
        &format!("test -f {}", shell_quote(remote)),
    ))?;
    Ok(output.status == 0)
}

fn resolve_device<T: AdbTransport + ?Sized>(
    transport: &mut T,
    requested: Option<&str>,
    recorded: &CaptureEnvironment,
) -> Result<String, Error> {
    let output = checked(
        transport.run(&[OsString::from("devices")])?,
        "list Android devices",
    )?;
    let mut ready = Vec::new();
    for line in output.lines() {
        let mut parts = line.split_whitespace();
        let (Some(serial), Some(state)) = (parts.next(), parts.next()) else {
            continue;
        };
        if state == "device" {
            ready.push(serial.to_owned());
        }
    }
    if let Some(serial) = requested {
        if serial.trim().is_empty() {
            return Err(Error::Android(
                "Android device serial must not be empty".to_owned(),
            ));
        }
        if !ready.iter().any(|candidate| candidate == serial) {
            return Err(Error::Android(format!(
                "Android device {serial} is not connected"
            )));
        }
        return Ok(serial.to_owned());
    }
    if ready.is_empty() {
        return Err(Error::Android(
            "no ready Android device is connected".to_owned(),
        ));
    }
    let Some(captured) = &recorded.device else {
        if ready.len() == 1 {
            return Ok(ready.remove(0));
        }
        return Err(Error::Android(format!(
            "multiple Android devices are connected ({}); pass --device",
            ready.join(", ")
        )));
    };
    let mut matching = Vec::new();
    for serial in &ready {
        let candidate = device_identity(transport, serial)?;
        if device_matches(captured, &candidate) {
            matching.push(serial.clone());
        }
    }
    match matching.len() {
        1 => Ok(matching.remove(0)),
        0 => Err(Error::Android(format!(
            "no connected Android device matches the captured device {}; connected: {}",
            recorded.describe(),
            ready.join(", ")
        ))),
        _ => Err(Error::Android(format!(
            "multiple Android devices match the captured device ({}); pass --device",
            matching.join(", ")
        ))),
    }
}

fn device_identity<T: AdbTransport + ?Sized>(
    transport: &mut T,
    serial: &str,
) -> Result<DeviceIdentity, Error> {
    let command = format!(
        "getprop ro.product.model; echo '{REMOTE_PROPERTY_SEPARATOR}'; getprop ro.build.fingerprint; echo '{REMOTE_PROPERTY_SEPARATOR}'; getprop ro.soc.model; echo '{REMOTE_PROPERTY_SEPARATOR}'; getprop ro.serialno"
    );
    let output = shell_checked(
        transport,
        serial,
        &command,
        "read Android device properties",
    )?;
    let mut parts = output.split(REMOTE_PROPERTY_SEPARATOR);
    let model = parts.next().unwrap_or("").trim().to_owned();
    let build = parts.next().unwrap_or("").trim().to_owned();
    let soc = parts.next().unwrap_or("").trim().to_owned();
    let serial = parts
        .next()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned);
    Ok(DeviceIdentity {
        serial,
        model,
        build,
        soc,
    })
}

fn device_matches(recorded: &DeviceIdentity, candidate: &DeviceIdentity) -> bool {
    if let (Some(left), Some(right)) = (&recorded.serial, &candidate.serial)
        && left != right
    {
        return false;
    }
    if !recorded.model.is_empty() && recorded.model != candidate.model {
        return false;
    }
    if !recorded.build.is_empty()
        && candidate.build != recorded.build
        && !candidate.build.starts_with(&recorded.build)
    {
        return false;
    }
    if !recorded.soc.is_empty() && !candidate.soc.is_empty() && recorded.soc != candidate.soc {
        return false;
    }
    true
}

fn device_abi<T: AdbTransport + ?Sized>(transport: &mut T, serial: &str) -> Result<String, Error> {
    let abi = shell_checked(
        transport,
        serial,
        "getprop ro.product.cpu.abi",
        "read the Android device ABI",
    )?;
    let abi = abi.trim();
    if abi.is_empty() {
        return Err(Error::Android(
            "the Android device did not report ro.product.cpu.abi".to_owned(),
        ));
    }
    if !abi
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
    {
        return Err(Error::Android(format!(
            "invalid Android device ABI {abi:?}"
        )));
    }
    match abi {
        "arm64-v8a" | "x86_64" => Ok(abi.to_owned()),
        other => Err(Error::Android(format!(
            "Android ABI {other} has no lampas replay helper; supported ABIs are arm64-v8a and x86_64"
        ))),
    }
}

fn resolve_apk(abi: &str) -> Result<PathBuf, Error> {
    if let Some(configured) = std::env::var_os(ANDROID_REPLAY_ENV) {
        let path = PathBuf::from(configured);
        if path.is_file() {
            return Ok(path);
        }
        return Err(Error::Android(format!(
            "Android replay helper override {ANDROID_REPLAY_ENV} points at {} which does not exist",
            path.display()
        )));
    }
    let directory = crate::launcher::executable_directory()?;
    let path = directory
        .join("android")
        .join(abi)
        .join("lampas-replay.apk");
    if path.is_file() {
        Ok(path)
    } else {
        Err(Error::Android(format!(
            "packaged Android replay helper {} does not exist; build android/{abi}/lampas-replay.apk or set {ANDROID_REPLAY_ENV}",
            path.display()
        )))
    }
}

fn install_apk<T: AdbTransport + ?Sized>(
    transport: &mut T,
    serial: &str,
    apk: &Path,
) -> Result<(), Error> {
    let args = vec![
        OsString::from("-s"),
        OsString::from(serial),
        OsString::from("install"),
        OsString::from("-r"),
        apk.as_os_str().to_owned(),
    ];
    let output = transport.run(&args)?;
    let stdout = text(&output.stdout);
    let stderr = text(&output.stderr);
    let combined = format!("{stdout}\n{stderr}");
    if output.status == 0 && stdout.contains("Success") && !combined.contains("Failure") {
        return Ok(());
    }
    if combined.contains("INSTALL_FAILED_UPDATE_INCOMPATIBLE")
        || combined.contains("INSTALL_PARSE_FAILED_INCONSISTENT_CERTIFICATES")
    {
        let uninstall_args = vec![
            OsString::from("-s"),
            OsString::from(serial),
            OsString::from("uninstall"),
            OsString::from(HELPER_PACKAGE),
        ];
        transport.run(&uninstall_args)?;
        let retry = transport.run(&args)?;
        let retry_stdout = text(&retry.stdout);
        let retry_stderr = text(&retry.stderr);
        let retry_combined = format!("{retry_stdout}\n{retry_stderr}");
        if retry.status == 0
            && retry_stdout.contains("Success")
            && !retry_combined.contains("Failure")
        {
            return Ok(());
        }
        return Err(Error::Android(format!(
            "cannot install Android replay helper {}: {}",
            apk.display(),
            retry_combined.trim()
        )));
    }
    Err(Error::Android(format!(
        "cannot install Android replay helper {}: {}",
        apk.display(),
        combined.trim()
    )))
}

fn ensure_helper<T: AdbTransport + ?Sized>(
    transport: &mut T,
    serial: &str,
    apk: &Path,
) -> Result<(), Error> {
    let bytes = std::fs::read(apk)?;
    let hash = xxhash_rust::xxh3::xxh3_64(&bytes);
    let marker = remote_path("", &format!(".lampas-replay-{hash:016x}"));
    if remote_exists(transport, serial, &marker)? {
        return Ok(());
    }
    install_apk(transport, serial, apk)?;
    let token = format!(
        "init-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    );
    let error_marker = remote_path("", ERROR_MARKER);
    shell_checked(
        transport,
        serial,
        &format!("rm -f {}", shell_quote(&error_marker)),
        "clear previous Android replay helper error",
    )?;
    launch_activity(
        transport,
        serial,
        &format!("--es action init --es token {}", shell_quote(&token)),
    )?;
    let status = wait_for_status(transport, serial, &token, INIT_WAIT_TENTHS);
    let cleanup = remove_remote_paths(
        transport,
        serial,
        &token_files(&token),
        "remove Android replay helper initialization files",
    );
    let status = status?;
    cleanup?;
    if status != 0 {
        return Err(Error::Android(format!(
            "Android replay helper initialization failed with status {status}"
        )));
    }
    shell_checked(
        transport,
        serial,
        &format!("touch {}", shell_quote(&marker)),
        "record the installed Android replay helper",
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::collections::BTreeMap;
    use std::ffi::OsString;
    use std::sync::atomic::{AtomicU64, Ordering};

    use clap::Parser;
    use lampas_core::binary::Writer;
    use lampas_core::{Architecture, CaptureEnvironment, DeviceIdentity, OperatingSystem};
    use lampas_format::{Category, ChunkSpool, Section, SectionKind, SpoolTarget, ids};

    use super::*;
    use crate::adb::{AdbOutput, AdbTransport};

    struct FakeAdb {
        serial: String,
        abi: String,
        properties: DeviceIdentity,
        files: BTreeMap<String, Vec<u8>>,
        run_stdout: String,
        run_stderr: String,
        run_code: i32,
        output_payload: Option<Vec<u8>>,
        directory_files: Option<Vec<(String, Vec<u8>)>>,
        commands: Vec<String>,
        installs: usize,
        uninstalls: usize,
        first_install_fails: bool,
        instrumentation_failure: bool,
        error_marker_failure: bool,
        last_token: Option<String>,
        executed: RefCell<Option<Vec<String>>>,
    }

    impl FakeAdb {
        fn new() -> Self {
            Self {
                serial: "emulator-5554".to_owned(),
                abi: "arm64-v8a".to_owned(),
                properties: DeviceIdentity {
                    serial: None,
                    model: "ASUS_AI2205_B".to_owned(),
                    build: "asus/CN_AI2205/build:user/release-keys".to_owned(),
                    soc: "SM8550".to_owned(),
                },
                files: BTreeMap::new(),
                run_stdout: String::new(),
                run_stderr: String::new(),
                run_code: 0,
                output_payload: None,
                directory_files: None,
                commands: Vec::new(),
                installs: 0,
                uninstalls: 0,
                first_install_fails: false,
                instrumentation_failure: false,
                error_marker_failure: false,
                last_token: None,
                executed: RefCell::new(None),
            }
        }

        fn quoted_paths(command: &str) -> Vec<String> {
            let mut values = Vec::new();
            let mut rest = command;
            while let Some(start) = rest.find('\'') {
                rest = &rest[start + 1..];
                let Some(end) = rest.find('\'') else {
                    break;
                };
                values.push(rest[..end].to_owned());
                rest = &rest[end + 1..];
            }
            values
        }

        fn install_response(fails: bool) -> AdbOutput {
            if fails {
                AdbOutput {
                    status: 1,
                    stdout: b"Performing Streamed Install\n".to_vec(),
                    stderr:
                        b"adb: failed to install: Failure [INSTALL_FAILED_UPDATE_INCOMPATIBLE]\n"
                            .to_vec(),
                }
            } else {
                AdbOutput {
                    status: 0,
                    stdout: b"Performing Streamed Install\nSuccess\n".to_vec(),
                    stderr: Vec::new(),
                }
            }
        }

        fn run_job(&mut self, token: &str) {
            self.files
                .insert(remote_path(token, ".started"), Vec::new());
            if self.error_marker_failure {
                self.files.insert(
                    remote_path("", ERROR_MARKER),
                    b"missing or invalid replay token\n".to_vec(),
                );
                return;
            }
            if self.instrumentation_failure {
                return;
            }
            let args_remote = remote_path(token, ".args");
            let args_text = self
                .files
                .get(&args_remote)
                .map(|bytes| text(bytes))
                .unwrap_or_default();
            let arguments = args_text.lines().map(str::to_owned).collect::<Vec<_>>();
            self.files.insert(
                remote_path(token, ".stdout"),
                self.run_stdout.as_bytes().to_vec(),
            );
            self.files.insert(
                remote_path(token, ".stderr"),
                self.run_stderr.as_bytes().to_vec(),
            );
            if let (Some(payload), Some(position)) = (
                self.output_payload.clone(),
                arguments.iter().position(|argument| argument == "--out"),
            ) && let Some(output) = arguments.get(position + 1)
            {
                self.files.insert(output.clone(), payload);
            }
            let directory_flag = arguments
                .iter()
                .position(|argument| argument == "--dir" || argument == "--diff-out");
            if let (Some(files), Some(position)) = (self.directory_files.clone(), directory_flag)
                && let Some(directory) = arguments.get(position + 1)
            {
                for (name, payload) in files {
                    self.files.insert(format!("{directory}/{name}"), payload);
                }
            }
            self.files.insert(
                remote_path(token, ".status"),
                format!("{}\n", self.run_code).into_bytes(),
            );
            *self.executed.borrow_mut() = Some(arguments);
        }

        fn start_activity(&mut self, command: &str) -> AdbOutput {
            let token = Self::quoted_paths(command)
                .last()
                .cloned()
                .unwrap_or_default();
            self.last_token = Some(token.clone());
            if command.contains("--es action init") {
                self.files
                    .insert(remote_path(&token, ".started"), Vec::new());
                self.files
                    .insert(remote_path(&token, ".status"), b"0\n".to_vec());
            } else {
                self.run_job(&token);
            }
            AdbOutput {
                status: 0,
                stdout: b"Starting: Intent\n".to_vec(),
                stderr: Vec::new(),
            }
        }

        fn wait_status(&self) -> AdbOutput {
            let output = if let Some(token) = &self.last_token {
                if let Some(status) = self.files.get(&remote_path(token, ".status")) {
                    status.clone()
                } else if self.files.contains_key(&remote_path("", ERROR_MARKER)) {
                    b"@@lampas-error\n".to_vec()
                } else if self.files.contains_key(&remote_path(token, ".started")) {
                    b"@@lampas-crashed\n".to_vec()
                } else {
                    b"@@lampas-timeout\n".to_vec()
                }
            } else {
                b"@@lampas-timeout\n".to_vec()
            };
            AdbOutput {
                status: 0,
                stdout: output,
                stderr: Vec::new(),
            }
        }
    }

    impl AdbTransport for FakeAdb {
        fn run(&mut self, args: &[OsString]) -> Result<AdbOutput, Error> {
            let joined = args
                .iter()
                .map(|argument| argument.to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join(" ");
            self.commands.push(joined);
            let parts: Vec<String> = args
                .iter()
                .map(|argument| argument.to_string_lossy().into_owned())
                .collect();
            if parts.first().map(String::as_str) == Some("devices") {
                return Ok(AdbOutput {
                    status: 0,
                    stdout: format!("List of devices attached\n{}\tdevice\n", self.serial)
                        .into_bytes(),
                    stderr: Vec::new(),
                });
            }
            if parts.len() == 5 && parts[2] == "install" {
                if self.first_install_fails && self.installs == 0 {
                    self.installs += 1;
                    return Ok(Self::install_response(true));
                }
                self.installs += 1;
                return Ok(Self::install_response(false));
            }
            if parts.len() == 4 && parts[2] == "uninstall" {
                self.uninstalls += 1;
                return Ok(AdbOutput::ok());
            }
            if parts.len() == 5 && parts[2] == "push" {
                let local = PathBuf::from(&parts[3]);
                let remote = parts[4].clone();
                let bytes = std::fs::read(&local)?;
                self.files.insert(remote, bytes);
                return Ok(AdbOutput::ok());
            }
            if parts.len() == 5 && parts[2] == "exec-out" && parts[3] == "cat" {
                let remote = &parts[4];
                return Ok(match self.files.get(remote) {
                    Some(bytes) => AdbOutput {
                        status: 0,
                        stdout: bytes.clone(),
                        stderr: Vec::new(),
                    },
                    None => AdbOutput {
                        status: 1,
                        stdout: Vec::new(),
                        stderr: b"cat: missing\n".to_vec(),
                    },
                });
            }
            if parts.len() < 4 || parts[2] != "shell" {
                return Ok(AdbOutput::ok());
            }
            let command = parts[3].clone();
            if command == "getprop ro.product.cpu.abi" {
                return Ok(AdbOutput {
                    status: 0,
                    stdout: format!("{}\n", self.abi).into_bytes(),
                    stderr: Vec::new(),
                });
            }
            if command.contains(REMOTE_PROPERTY_SEPARATOR) {
                let serial = self.properties.serial.as_deref().unwrap_or("");
                let text = format!(
                    "{}\n{REMOTE_PROPERTY_SEPARATOR}\n{}\n{REMOTE_PROPERTY_SEPARATOR}\n{}\n{REMOTE_PROPERTY_SEPARATOR}\n{serial}\n",
                    self.properties.model, self.properties.build, self.properties.soc
                );
                return Ok(AdbOutput {
                    status: 0,
                    stdout: text.into_bytes(),
                    stderr: Vec::new(),
                });
            }
            if let Some(path) = command
                .strip_prefix("test -f '")
                .and_then(|rest| rest.strip_suffix('\''))
            {
                return Ok(AdbOutput {
                    status: i32::from(!self.files.contains_key(path)),
                    stdout: Vec::new(),
                    stderr: Vec::new(),
                });
            }
            if command.starts_with("chmod 644 ") {
                return Ok(AdbOutput::ok());
            }
            if let Some(rest) = command.strip_prefix("touch ") {
                let paths = Self::quoted_paths(rest);
                for path in paths {
                    self.files.insert(path, Vec::new());
                }
                return Ok(AdbOutput::ok());
            }
            if let Some(rest) = command.strip_prefix("rm -f ") {
                let paths = Self::quoted_paths(rest);
                for path in paths {
                    self.files.remove(&path);
                }
                return Ok(AdbOutput::ok());
            }
            if command.starts_with("am start -n ") {
                return Ok(self.start_activity(&command));
            }
            if command.starts_with("i=0; while [ ! -f ") {
                return Ok(self.wait_status());
            }
            if let Some(rest) = command.strip_prefix("ls -1 ") {
                let directory = rest.trim().trim_matches('\'');
                let prefix = format!("{directory}/");
                let mut names = self
                    .files
                    .keys()
                    .filter_map(|path| path.strip_prefix(&prefix))
                    .filter(|name| !name.contains('/'))
                    .map(str::to_owned)
                    .collect::<Vec<_>>();
                names.sort();
                if names.is_empty() {
                    return Ok(AdbOutput {
                        status: 1,
                        stdout: Vec::new(),
                        stderr: b"ls: no such directory\n".to_vec(),
                    });
                }
                return Ok(AdbOutput {
                    status: 0,
                    stdout: format!("{}\n", names.join("\n")).into_bytes(),
                    stderr: Vec::new(),
                });
            }
            if let Some(rest) = command.strip_prefix("rm -rf ") {
                for path in Self::quoted_paths(rest) {
                    let prefix = format!("{path}/");
                    self.files
                        .retain(|entry, _| entry != &path && !entry.starts_with(&prefix));
                }
                return Ok(AdbOutput::ok());
            }
            Ok(AdbOutput::ok())
        }

        fn copy_out(&mut self, args: &[OsString], destination: &Path) -> Result<(), Error> {
            let remote = args.last().unwrap().to_string_lossy().into_owned();
            let bytes = self.files.get(&remote).cloned().ok_or_else(|| {
                Error::Android(format!("remote replay output {remote} does not exist"))
            })?;
            std::fs::write(destination, bytes)?;
            Ok(())
        }
    }

    fn environment() -> CaptureEnvironment {
        CaptureEnvironment {
            os: OperatingSystem::Android,
            architecture: Architecture::AArch64,
            machine: None,
            device: Some(DeviceIdentity {
                serial: None,
                model: "ASUS_AI2205_B".to_owned(),
                build: "asus/CN_AI2205/build:user/release-keys".to_owned(),
                soc: "SM8550".to_owned(),
            }),
        }
    }

    fn scratch(name: &str) -> PathBuf {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "lampas-android-replay-{name}-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        path
    }

    fn capture_fixture(directory: &Path) -> PathBuf {
        let path = directory.join("capture.lcap");
        let target = SpoolTarget::beside(&path);
        let mut objects = ChunkSpool::new(&target);
        let mut writer = Writer::new();
        environment().encode(&mut writer).unwrap();
        objects
            .push(
                ids::CAPTURE_ENVIRONMENT,
                Category::Metadata,
                &writer.finish(),
            )
            .unwrap();
        let contents = ChunkSpool::new(&target);
        let recordings = ChunkSpool::new(&target);
        let frames = ChunkSpool::new(&target);
        lampas_format::write(
            &path,
            lampas_core::GraphicsApi::Vulkan,
            &[
                Section {
                    kind: SectionKind::Objects,
                    spool: &objects,
                },
                Section {
                    kind: SectionKind::Contents,
                    spool: &contents,
                },
                Section {
                    kind: SectionKind::Recordings,
                    spool: &recordings,
                },
                Section {
                    kind: SectionKind::Frames,
                    spool: &frames,
                },
            ],
        )
        .unwrap();
        path
    }

    fn command(arguments: &[&str]) -> crate::Command {
        <crate::Arguments as Parser>::try_parse_from(arguments)
            .expect("test command parses")
            .into_command()
    }

    fn apk_fixture(directory: &Path) -> PathBuf {
        let path = directory.join("lampas-replay.apk");
        std::fs::write(&path, b"replay-helper-apk").unwrap();
        path
    }

    #[test]
    fn replay_runs_inside_the_helper_apk_and_pulls_outputs() {
        let directory = scratch("success");
        let capture = capture_fixture(&directory);
        let apk = apk_fixture(&directory);
        let shader = directory.join("shader.spv");
        std::fs::write(&shader, [1u8, 2, 3, 4]).unwrap();
        let output = directory.join("image.png");
        let mut fake = FakeAdb::new();
        fake.run_stdout = "replay device\n".to_owned();
        fake.output_payload = Some(b"png-bytes".to_vec());
        let capture_text = capture.display().to_string();
        let shader_spec = format!("5={}", shader.display());
        let output_text = output.display().to_string();
        let parsed = command(&[
            "lampas",
            "replay",
            &capture_text,
            "--out",
            &output_text,
            "--shader",
            &shader_spec,
            "--frame",
            "2",
        ]);
        let result = execute_with_apk(
            &mut fake,
            &environment(),
            &parsed,
            Some(2),
            None,
            &apk,
            false,
        )
        .expect("remote replay succeeds");
        assert_eq!(result, "replay device\n");
        assert_eq!(std::fs::read(&output).unwrap(), b"png-bytes");
        let executed = fake.executed.borrow().clone().expect("helper executed");
        assert_eq!(executed[0], "replay");
        assert!(
            executed[1].starts_with(HELPER_FILES) && executed[1].ends_with("-capture.lcap"),
            "{executed:?}"
        );
        assert!(
            executed.windows(2).any(|pair| pair == ["--frame", "2"]),
            "{executed:?}"
        );
        assert!(executed.iter().any(|argument| argument == "--shader"));
        assert!(
            executed
                .iter()
                .any(|argument| argument.starts_with("5=") && argument.contains(HELPER_FILES)),
            "{executed:?}"
        );
        assert!(executed.iter().any(|argument| argument == "--out"));
        assert_eq!(fake.installs, 1);
        assert!(fake.commands.iter().any(|entry| {
            entry.contains("am start -n dev.lampas.replay/android.app.NativeActivity --es token")
        }));
        assert!(fake.commands.iter().any(|entry| entry.contains("rm -f ")));
        assert!(
            fake.commands
                .iter()
                .all(|entry| !entry.contains("/data/local/tmp")),
            "{:?}",
            fake.commands
        );
        assert!(
            fake.files
                .keys()
                .all(|path| !path.starts_with(HELPER_FILES) || path.contains(".lampas-replay-")),
            "staging files are cleaned up: {:?}",
            fake.files.keys().collect::<Vec<_>>()
        );
        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn replay_forwards_image_comparison_options_and_pulls_heatmaps() {
        let directory = scratch("image-compare");
        let capture = capture_fixture(&directory);
        let apk = apk_fixture(&directory);
        let heatmaps = directory.join("heatmaps");
        let mut fake = FakeAdb::new();
        fake.run_stdout = "heatmaps remote files=1\n".to_owned();
        fake.directory_files = Some(vec![(
            "000-7-color_mip_0_layer_0_sample_0.png".to_owned(),
            b"heatmap-png".to_vec(),
        )]);
        let capture_text = capture.display().to_string();
        let heatmaps_text = heatmaps.display().to_string();
        let parsed = command(&[
            "lampas",
            "replay",
            &capture_text,
            "--image-tolerance",
            "0.01",
            "--relative-tolerance",
            "0.02",
            "--ignore-alpha",
            "--nan-equal",
            "--diff-out",
            &heatmaps_text,
            "--force",
        ]);
        let result = execute_with_apk(&mut fake, &environment(), &parsed, None, None, &apk, false)
            .expect("remote replay succeeds");
        assert_eq!(result, "heatmaps remote files=1\n");
        assert_eq!(
            std::fs::read(heatmaps.join("000-7-color_mip_0_layer_0_sample_0.png")).unwrap(),
            b"heatmap-png"
        );
        let executed = fake.executed.borrow().clone().expect("helper executed");
        assert!(
            executed
                .iter()
                .any(|argument| argument == "--image-tolerance")
        );
        assert!(
            executed
                .windows(2)
                .any(|pair| pair == ["--relative-tolerance", "0.02"])
        );
        assert!(executed.iter().any(|argument| argument == "--ignore-alpha"));
        assert!(executed.iter().any(|argument| argument == "--nan-equal"));
        assert!(executed.iter().any(|argument| argument == "--diff-out"));
        assert!(
            executed
                .iter()
                .any(|argument| argument.contains(HELPER_FILES)
                    && argument.ends_with("-output-dir-0")),
            "{executed:?}"
        );
        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn replay_propagates_remote_exit_status_and_message_while_pulling_outputs() {
        let directory = scratch("failure");
        let capture = capture_fixture(&directory);
        let apk = apk_fixture(&directory);
        let output = directory.join("image.raw");
        let mut fake = FakeAdb::new();
        fake.run_code = 3;
        fake.run_stderr = "error replay differs in 3/10 bytes\n".to_owned();
        fake.output_payload = Some(b"partial".to_vec());
        let capture_text = capture.display().to_string();
        let output_text = output.display().to_string();
        let parsed = command(&["lampas", "replay", &capture_text, "--out", &output_text]);
        let error = execute_with_apk(
            &mut fake,
            &environment(),
            &parsed,
            None,
            Some("emulator-5554"),
            &apk,
            false,
        )
        .expect_err("remote failure must fail");
        match error {
            Error::Remote { message, code } => {
                assert_eq!(code, 3);
                assert_eq!(message, "replay differs in 3/10 bytes");
            }
            other => panic!("expected remote error, got {other}"),
        }
        assert_eq!(std::fs::read(&output).unwrap(), b"partial");
        assert!(fake.commands.iter().any(|entry| entry.contains("rm -f ")));
        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn replay_matches_the_captured_device_identity_when_no_device_is_requested() {
        let directory = scratch("identity");
        let capture = capture_fixture(&directory);
        let apk = apk_fixture(&directory);
        let capture_text = capture.display().to_string();
        let parsed = command(&["lampas", "profile", &capture_text, "--counters"]);
        let mut fake = FakeAdb::new();
        fake.run_stdout = "gpu total=1us\n".to_owned();
        let result = execute_with_apk(&mut fake, &environment(), &parsed, None, None, &apk, false)
            .expect("matching device is selected");
        assert_eq!(result, "gpu total=1us\n");
        let executed = fake.executed.borrow().clone().expect("helper executed");
        assert_eq!(executed[0], "profile");
        assert!(
            executed.iter().any(|argument| argument == "--counters"),
            "{executed:?}"
        );
        assert!(
            executed[1].starts_with(HELPER_FILES) && executed[1].ends_with("-capture.lcap"),
            "{executed:?}"
        );

        let mut other = FakeAdb::new();
        other.properties.model = "Different_Device".to_owned();
        let error = execute_with_apk(&mut other, &environment(), &parsed, None, None, &apk, false)
            .expect_err("mismatched device must not replay");
        assert!(
            error
                .to_string()
                .contains("no connected Android device matches the captured device"),
            "{error}"
        );
        assert!(other.executed.borrow().is_none());
        assert_eq!(other.installs, 0);
        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn replay_reuses_the_installed_helper_apk() {
        let directory = scratch("cache");
        let capture = capture_fixture(&directory);
        let apk = apk_fixture(&directory);
        let capture_text = capture.display().to_string();
        let parsed = command(&["lampas", "profile", &capture_text]);
        let mut fake = FakeAdb::new();
        let first =
            execute_with_apk(&mut fake, &environment(), &parsed, None, None, &apk, false).unwrap();
        let second =
            execute_with_apk(&mut fake, &environment(), &parsed, None, None, &apk, false).unwrap();
        assert_eq!(first, second);
        assert_eq!(fake.installs, 1);
        let init = fake
            .commands
            .iter()
            .filter(|command| command.contains("--es action init"))
            .count();
        assert_eq!(init, 1);
        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn replay_reinstalls_the_helper_apk_after_a_signature_conflict() {
        let directory = scratch("signature");
        let capture = capture_fixture(&directory);
        let apk = apk_fixture(&directory);
        let capture_text = capture.display().to_string();
        let parsed = command(&["lampas", "profile", &capture_text]);
        let mut fake = FakeAdb::new();
        fake.first_install_fails = true;
        execute_with_apk(&mut fake, &environment(), &parsed, None, None, &apk, false)
            .expect("signature conflict uninstalls and installs again");
        assert_eq!(fake.installs, 2);
        assert_eq!(fake.uninstalls, 1);
        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn replay_reports_helper_failures_and_cleans_staging_files() {
        let directory = scratch("helper-failure");
        let capture = capture_fixture(&directory);
        let apk = apk_fixture(&directory);
        let capture_text = capture.display().to_string();
        let parsed = command(&["lampas", "profile", &capture_text]);
        let mut fake = FakeAdb::new();
        fake.instrumentation_failure = true;
        let error = execute_with_apk(&mut fake, &environment(), &parsed, None, None, &apk, false)
            .expect_err("crashed helper must fail");
        assert!(
            error.to_string().contains("Android replay helper crashed"),
            "{error}"
        );
        assert!(fake.commands.iter().any(|entry| entry.contains("rm -f ")));
        assert!(
            fake.files
                .keys()
                .all(|path| !path.starts_with(HELPER_FILES) || path.contains(".lampas-replay-")),
            "{:?}",
            fake.files.keys().collect::<Vec<_>>()
        );
        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn replay_reports_helper_error_markers() {
        let directory = scratch("helper-error-marker");
        let capture = capture_fixture(&directory);
        let apk = apk_fixture(&directory);
        let capture_text = capture.display().to_string();
        let parsed = command(&["lampas", "profile", &capture_text]);
        let mut fake = FakeAdb::new();
        fake.error_marker_failure = true;
        let error = execute_with_apk(&mut fake, &environment(), &parsed, None, None, &apk, false)
            .expect_err("helper error marker must fail");
        assert!(
            error
                .to_string()
                .contains("Android replay helper failed: missing or invalid replay token"),
            "{error}"
        );
        assert!(
            fake.files
                .keys()
                .all(|path| !path.starts_with(HELPER_FILES) || path.contains(".lampas-replay-")),
            "{:?}",
            fake.files.keys().collect::<Vec<_>>()
        );
        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn replay_plan_serializes_every_replay_command() {
        let directory = scratch("plan");
        let capture = capture_fixture(&directory);
        let capture_text = capture.display().to_string();
        let cases: Vec<(Vec<&str>, &str)> = vec![
            (
                vec![
                    "lampas",
                    "geometry",
                    &capture_text,
                    "9",
                    "--validate",
                    "--instance",
                    "1",
                    "--sub",
                    "0",
                    "--first",
                    "2",
                    "--count",
                    "3",
                    "--cage",
                ],
                "geometry",
            ),
            (
                vec![
                    "lampas",
                    "geometry",
                    &capture_text,
                    "9",
                    "--out",
                    "stage.obj",
                    "--stage",
                    "tessellation-evaluation",
                    "--force",
                    "--json",
                ],
                "geometry",
            ),
            (
                vec![
                    "lampas",
                    "history",
                    &capture_text,
                    "10",
                    "11",
                    "--aspect",
                    "depth",
                    "--mip",
                    "1",
                    "--layer",
                    "2",
                    "--events",
                    "7",
                    "--validate",
                    "--json",
                ],
                "history",
            ),
            (
                vec![
                    "lampas",
                    "usage",
                    &capture_text,
                    "4",
                    "--dynamic",
                    "--device",
                    "serial",
                    "--json",
                ],
                "usage",
            ),
            (
                vec![
                    "lampas",
                    "flow",
                    &capture_text,
                    "--resource",
                    "4",
                    "--depth",
                    "3",
                    "--dynamic",
                    "--json",
                ],
                "flow",
            ),
            (
                vec![
                    "lampas",
                    "trace",
                    &capture_text,
                    "8",
                    "--stage",
                    "fragment",
                    "--pixel",
                    "3",
                    "4",
                    "--source",
                    "probe.glsl:12",
                    "--records",
                    "16",
                    "--validate",
                ],
                "trace",
            ),
            (
                vec![
                    "lampas",
                    "messages",
                    &capture_text,
                    "8",
                    "--stage",
                    "compute",
                    "--limit",
                    "32",
                    "--validate",
                ],
                "messages",
            ),
            (
                vec![
                    "lampas",
                    "constants",
                    &capture_text,
                    "8",
                    "--stage",
                    "vertex",
                    "--json",
                ],
                "constants",
            ),
            (
                vec![
                    "lampas",
                    "content",
                    &capture_text,
                    "--event",
                    "9",
                    "--resource",
                    "5",
                    "--stage",
                    "start",
                    "--validate",
                    "--mip",
                    "1",
                    "--layer",
                    "2",
                    "--sample",
                    "1",
                    "--aspect",
                    "depth",
                    "--slice",
                    "3",
                    "--out",
                    "image.png",
                    "--force",
                ],
                "content",
            ),
            (
                vec![
                    "lampas",
                    "stats",
                    &capture_text,
                    "--event",
                    "9",
                    "--resource",
                    "5",
                    "--stage",
                    "end",
                    "--validate",
                    "--mip",
                    "1",
                    "--layer",
                    "2",
                    "--sample",
                    "1",
                    "--aspect",
                    "plane1",
                    "--slice",
                    "3",
                ],
                "stats",
            ),
            (
                vec![
                    "lampas",
                    "instrumentation",
                    &capture_text,
                    "--event",
                    "9",
                    "--stage",
                    "fragment",
                    "--pixel",
                    "3",
                    "4",
                    "--records",
                    "16",
                    "--validate",
                    "--json",
                ],
                "instrumentation",
            ),
            (
                vec![
                    "lampas",
                    "acceleration",
                    &capture_text,
                    "--event",
                    "3",
                    "--resource",
                    "5",
                    "--out",
                    "scene.obj",
                    "--force",
                ],
                "acceleration",
            ),
            (
                vec![
                    "lampas",
                    "minimize",
                    &capture_text,
                    "--out",
                    "small.lcap",
                    "--property",
                    "identical",
                    "--no-validate",
                ],
                "minimize",
            ),
            (
                vec![
                    "lampas",
                    "buffer",
                    &capture_text,
                    "--resource",
                    "4",
                    "--shader",
                    "shader:7",
                    "--binding",
                    "Params",
                    "--stage",
                    "start",
                    "--event",
                    "3",
                    "--offset",
                    "16",
                    "--stride",
                    "32",
                    "--count",
                    "2",
                    "--page",
                    "1",
                    "--page-size",
                    "1",
                    "--out",
                    "rows.csv",
                    "--force",
                ],
                "buffer",
            ),
        ];
        for (arguments, name) in cases {
            let parsed = command(&arguments);
            let frame = match &parsed {
                crate::Command::Geometry { frame, .. }
                | crate::Command::History { frame, .. }
                | crate::Command::Trace { frame, .. }
                | crate::Command::Messages { frame, .. }
                | crate::Command::Constants { frame, .. }
                | crate::Command::Content { frame, .. }
                | crate::Command::Stats { frame, .. }
                | crate::Command::Texel { frame, .. }
                | crate::Command::Instrumentation { frame, .. }
                | crate::Command::Acceleration { frame, .. }
                | crate::Command::Minimize { frame, .. }
                | crate::Command::Usage { frame, .. }
                | crate::Command::Flow { frame, .. } => frame.frame,
                crate::Command::Buffer(arguments) => arguments.frame.frame,
                _ => None,
            };
            let plan = Plan::of(&parsed, frame, "r123-1", arguments.contains(&"--json"))
                .expect("plan builds");
            assert_eq!(plan.arguments[0], name);
            assert_eq!(
                plan.arguments[1],
                format!("{HELPER_FILES}/r123-1-capture.lcap")
            );
            assert_eq!(plan.uploads.len(), 1);
            assert_eq!(plan.uploads[0].host, capture);
            let wants_json = arguments.contains(&"--json");
            assert_eq!(
                plan.arguments.iter().any(|argument| argument == "--json"),
                wants_json,
                "{name}: {:?}",
                plan.arguments
            );
        }
        let parsed = command(&[
            "lampas",
            "replay",
            &capture_text,
            "--state",
            "cull=back",
            "--json",
        ]);
        let plan = Plan::of(&parsed, None, "r123-1", true).expect("replay plan builds");
        assert!(
            plan.arguments
                .windows(2)
                .any(|pair| pair == ["--state", "cull=back"]),
            "{:?}",
            plan.arguments
        );
        assert!(plan.arguments.iter().any(|argument| argument == "--json"));
        let parsed = command(&[
            "lampas",
            "trace",
            &capture_text,
            "8",
            "--stage",
            "fragment",
            "--pixel",
            "3",
            "4",
            "--source",
            "probe.glsl:12",
        ]);
        let plan = Plan::of(&parsed, None, "r123-1", false).expect("trace plan builds");
        assert!(
            plan.arguments
                .windows(2)
                .any(|pair| pair == ["--source", "probe.glsl:12"]),
            "{:?}",
            plan.arguments
        );
        let parsed = command(&[
            "lampas",
            "minimize",
            &capture_text,
            "--out",
            "small.lcap",
            "--oracle",
            "runner",
        ]);
        let error = match Plan::of(&parsed, None, "r123-1", false) {
            Ok(_) => panic!("custom oracle must be rejected"),
            Err(error) => error,
        };
        assert!(error.to_string().contains("custom minimize oracles"));
        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn content_event_forwards_directory_export_and_pulls_files() {
        let directory = scratch("content-dir");
        let capture = capture_fixture(&directory);
        let apk = apk_fixture(&directory);
        let output = directory.join("exported-content");
        let mut fake = FakeAdb::new();
        fake.run_stdout = "wrote remote-dir files=2 size=8\n".to_owned();
        fake.directory_files = Some(vec![
            ("5-mip0-layer0-color.raw".to_owned(), vec![1, 2, 3, 4]),
            ("5-mip0-layer0-depth.raw".to_owned(), vec![5, 6, 7, 8]),
        ]);
        let capture_text = capture.display().to_string();
        let output_text = output.display().to_string();
        let parsed = command(&[
            "lampas",
            "content",
            &capture_text,
            "--event",
            "9",
            "--resource",
            "5",
            "--validate",
            "--aspect",
            "planes",
            "--dir",
            &output_text,
            "--force",
            "--device",
            "emulator-5554",
        ]);
        execute_with_apk(
            &mut fake,
            &environment(),
            &parsed,
            Some(2),
            Some("emulator-5554"),
            &apk,
            false,
        )
        .expect("remote directory export succeeds");
        assert_eq!(
            std::fs::read(output.join("5-mip0-layer0-color.raw")).unwrap(),
            [1, 2, 3, 4]
        );
        assert_eq!(
            std::fs::read(output.join("5-mip0-layer0-depth.raw")).unwrap(),
            [5, 6, 7, 8]
        );
        let executed = fake.executed.borrow().clone().expect("helper executed");
        assert_eq!(executed[0], "content");
        assert!(
            executed.windows(2).any(|pair| pair == ["--event", "9"]),
            "{executed:?}"
        );
        assert!(
            executed.windows(2).any(|pair| pair == ["--resource", "5"]),
            "{executed:?}"
        );
        assert!(
            executed
                .windows(2)
                .any(|pair| pair == ["--aspect", "planes"]),
            "{executed:?}"
        );
        assert!(executed.windows(2).any(|pair| pair == ["--frame", "2"]));
        assert!(executed.iter().any(|argument| argument == "--validate"));
        assert!(executed.iter().any(|argument| argument == "--force"));
        let dir_position = executed
            .iter()
            .position(|argument| argument == "--dir")
            .expect("--dir forwarded");
        let remote_dir = &executed[dir_position + 1];
        assert!(
            remote_dir.starts_with(HELPER_FILES) && remote_dir.ends_with("-output-dir-0"),
            "{executed:?}"
        );
        assert!(
            fake.commands
                .iter()
                .any(|entry| entry.contains("rm -rf ") && entry.contains("-output-dir-0")),
            "{:?}",
            fake.commands
        );
        assert!(
            fake.files
                .keys()
                .all(|path| !path.starts_with(HELPER_FILES) || path.contains(".lampas-replay-")),
            "staging files are cleaned up: {:?}",
            fake.files.keys().collect::<Vec<_>>()
        );
        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn stats_event_forwards_selection_and_returns_remote_output() {
        let directory = scratch("stats-event");
        let capture = capture_fixture(&directory);
        let apk = apk_fixture(&directory);
        let mut fake = FakeAdb::new();
        fake.run_stdout = "event 9 resource 5 buffer bytes=16\n".to_owned();
        let capture_text = capture.display().to_string();
        let parsed = command(&[
            "lampas",
            "stats",
            &capture_text,
            "--event",
            "9",
            "--resource",
            "5",
            "--stage",
            "start",
            "--validate",
            "--mip",
            "1",
            "--layer",
            "2",
            "--sample",
            "3",
            "--aspect",
            "stencil",
            "--slice",
            "4",
        ]);
        let output = execute_with_apk(&mut fake, &environment(), &parsed, None, None, &apk, false)
            .expect("remote stats succeeds");
        assert_eq!(output, "event 9 resource 5 buffer bytes=16\n");
        let executed = fake.executed.borrow().clone().expect("helper executed");
        assert_eq!(executed[0], "stats");
        for pair in [
            ["--event", "9"],
            ["--resource", "5"],
            ["--stage", "start"],
            ["--mip", "1"],
            ["--layer", "2"],
            ["--sample", "3"],
            ["--aspect", "stencil"],
            ["--slice", "4"],
        ] {
            assert!(
                executed.windows(2).any(|candidate| candidate == pair),
                "{executed:?}"
            );
        }
        assert!(executed.iter().any(|argument| argument == "--validate"));
        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn texel_event_forwards_region_selection_and_json_to_remote_helper() {
        let directory = scratch("texel-event");
        let capture = capture_fixture(&directory);
        let apk = apk_fixture(&directory);
        let mut fake = FakeAdb::new();
        fake.run_stdout = "texel frame=1 resource=5 texture2d\n".to_owned();
        let capture_text = capture.display().to_string();
        let parsed = command(&[
            "lampas",
            "texel",
            &capture_text,
            "--event",
            "9",
            "--resource",
            "5",
            "--stage",
            "start",
            "--region",
            "0",
            "1",
            "2",
            "3",
            "--mip",
            "1",
            "--layer",
            "2",
            "--sample",
            "3",
            "--aspect",
            "plane1",
            "--slice",
            "4",
            "--validate",
            "--json",
        ]);
        let output = execute_with_apk(&mut fake, &environment(), &parsed, None, None, &apk, true)
            .expect("remote texel succeeds");
        assert_eq!(output, "texel frame=1 resource=5 texture2d\n");
        let executed = fake.executed.borrow().clone().expect("helper executed");
        assert_eq!(executed[0], "texel");
        for pair in [
            ["--event", "9"],
            ["--resource", "5"],
            ["--stage", "start"],
            ["--mip", "1"],
            ["--layer", "2"],
            ["--sample", "3"],
            ["--aspect", "plane1"],
            ["--slice", "4"],
        ] {
            assert!(
                executed.windows(2).any(|candidate| candidate == pair),
                "{executed:?}"
            );
        }
        assert!(
            executed
                .windows(5)
                .any(|candidate| candidate == ["--region", "0", "1", "2", "3"]),
            "{executed:?}"
        );
        assert!(executed.iter().any(|argument| argument == "--validate"));
        assert!(executed.iter().any(|argument| argument == "--json"));
        let _ = std::fs::remove_dir_all(directory);
    }
}
