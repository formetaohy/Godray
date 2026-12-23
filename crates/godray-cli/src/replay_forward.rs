use std::path::{Path, PathBuf};

use crate::Error;
pub(crate) struct Upload {
    pub(crate) host: PathBuf,
    pub(crate) remote: String,
}

pub(crate) struct Pull {
    pub(crate) host: PathBuf,
    pub(crate) remote: String,
    pub(crate) force: bool,
}

pub(crate) struct DirectoryPull {
    pub(crate) host: PathBuf,
    pub(crate) remote: String,
    pub(crate) force: bool,
}

pub(crate) struct Plan {
    pub(crate) arguments: Vec<String>,
    pub(crate) uploads: Vec<Upload>,
    pub(crate) pulls: Vec<Pull>,
    pub(crate) directories: Vec<DirectoryPull>,
    pub(crate) replacements: Vec<(String, String)>,
}

#[derive(Clone, Copy)]
pub(crate) enum RemoteLayout {
    Android,
    Relay,
}

impl RemoteLayout {
    fn path(self, token: &str, suffix: &str) -> String {
        match self {
            Self::Android => format!("{}{token}{suffix}", super::android_replay::HELPER_FILES),
            Self::Relay => format!("{token}{suffix}"),
        }
    }

    fn custom_oracle_error(self) -> Error {
        match self {
            Self::Android => Error::Android(
                "custom minimize oracles run on the host and cannot replay an Android capture on its device; use the built-in replay oracle"
                    .to_owned(),
            ),
            Self::Relay => Error::Forward(
                "custom minimize oracles run on the host and cannot replay a remote capture; use the built-in replay oracle"
                    .to_owned(),
            ),
        }
    }
}

struct Builder {
    token: String,
    layout: RemoteLayout,
    capture_remote: String,
    pub(crate) arguments: Vec<String>,
    pub(crate) uploads: Vec<Upload>,
    pub(crate) pulls: Vec<Pull>,
    pub(crate) directories: Vec<DirectoryPull>,
    pub(crate) replacements: Vec<(String, String)>,
}

impl Builder {
    fn new(token: &str, capture: &Path, layout: RemoteLayout) -> Self {
        let capture_remote = layout.path(token, "-capture.dray");
        Self {
            token: token.to_owned(),
            layout,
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
        let remote = self
            .layout
            .path(&self.token, &format!("-input-{}", self.uploads.len()));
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
        let remote = self.layout.path(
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
        let remote = self.layout.path(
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
    pub(crate) fn of(
        command: &crate::Command,
        frame: Option<u32>,
        token: &str,
        layout: RemoteLayout,
    ) -> Result<Self, Error> {
        let capture =
            crate::replay_target::capture_path(command).expect("replay command carries a capture");
        let mut builder = Builder::new(token, capture, layout);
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
                    let (id, path, patch) = crate::content_override::parse_content_spec(spec)
                        .map_err(|message| {
                            crate::Error::Replay(godray_replay::Error::InvalidOverride(message))
                        })?;
                    let remote = builder.input(&path);
                    let suffix = patch.map_or_else(String::new, |patch| patch.suffix());
                    builder.arg("--content");
                    builder.arg(format!("{}={remote}{suffix}", id.raw()));
                }
                for spec in edit {
                    let (event, id, path, patch) =
                        crate::content_override::parse_edit_spec_text(spec).map_err(|message| {
                            crate::Error::Replay(godray_replay::Error::InvalidOverride(message))
                        })?;
                    let remote = builder.input(&path);
                    let suffix = patch.map_or_else(String::new, |patch| patch.suffix());
                    builder.arg("--edit");
                    builder.arg(format!("{event}:{}={remote}{suffix}", id.raw()));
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
            }
            crate::Command::Overdraw {
                event,
                validate,
                out,
                dir,
                screenshot,
                force,
                ..
            } => {
                builder.arg("overdraw");
                builder.arg(capture_remote);
                builder.frame(frame);
                for id in event {
                    builder.value("--event", Some(*id));
                }
                builder.flag(*validate, "--validate");
                builder.flag(*force, "--force");
                if let Some(screenshot) = screenshot {
                    let remote = builder.input(screenshot);
                    builder.arg("--screenshot");
                    builder.arg(remote);
                }
                if let Some(out) = out {
                    let remote = builder.output(out, *force);
                    builder.arg("--out");
                    builder.arg(remote);
                }
                if let Some(directory) = dir {
                    let remote = builder.directory(directory, *force);
                    builder.arg("--dir");
                    builder.arg(remote);
                }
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
                let export_stage: godray_query::geometry::ExportStage = stage
                    .unwrap_or(crate::GeometryStageArg::PreRasterization)
                    .into();
                if export_stage != godray_query::geometry::ExportStage::PreRasterization {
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
            }
            crate::Command::Constants {
                event,
                stage,
                dynamic,
                debug,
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
                for directory in &debug.pdb_dir {
                    builder.arg("--pdb-dir");
                    builder.arg(directory.display().to_string());
                }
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
                for directory in &arguments.debug.pdb_dir {
                    builder.arg("--pdb-dir");
                    builder.arg(directory.display().to_string());
                }
                if let Some(out) = &arguments.out {
                    let remote = builder.output(out, arguments.force);
                    builder.arg("--out");
                    builder.arg(remote);
                    builder.flag(arguments.force, "--force");
                } else {
                    builder.flag(arguments.force, "--force");
                }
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
                out,
                force,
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
                if let Some(out) = out {
                    let remote = builder.output(out, *force);
                    builder.arg("--out");
                    builder.arg(remote);
                    builder.flag(*force, "--force");
                } else {
                    builder.flag(*force, "--force");
                }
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
                    return Err(layout.custom_oracle_error());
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
            }
            _ => unreachable!("replay target dispatch reached a non replay command"),
        }
        Ok(builder.build())
    }
}
