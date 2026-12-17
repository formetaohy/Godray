use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use lampas_core::{CaptureEnvironment, DeviceIdentity};

use crate::Error;
use crate::adb::{AdbTransport, checked, shell_quote, text};

const ANDROID_REPLAY_ENV: &str = "LAMPAS_ANDROID_REPLAY";
const REMOTE_STATUS: &str = "@@lampas-remote-status";
const REMOTE_PROPERTY_SEPARATOR: &str = "@@lampas-property@@";
const LOCAL_TMP: &str = "/data/local/tmp";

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

struct Plan {
    arguments: Vec<String>,
    uploads: Vec<Upload>,
    pulls: Vec<Pull>,
    replacements: Vec<(String, String)>,
}

struct Builder {
    stage: String,
    capture_remote: String,
    arguments: Vec<String>,
    uploads: Vec<Upload>,
    pulls: Vec<Pull>,
    replacements: Vec<(String, String)>,
}

impl Builder {
    fn new(stage: &str, capture: &Path) -> Self {
        let capture_remote = format!("{stage}/capture.lcap");
        Self {
            stage: stage.to_owned(),
            capture_remote: capture_remote.clone(),
            arguments: Vec::new(),
            uploads: vec![Upload {
                host: capture.to_path_buf(),
                remote: capture_remote.clone(),
            }],
            pulls: Vec::new(),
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
        let remote = format!("{}/input-{}", self.stage, self.uploads.len());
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
        let remote = format!("{}/output-{}{extension}", self.stage, self.pulls.len());
        self.replacements
            .push((remote.clone(), path.display().to_string()));
        self.pulls.push(Pull {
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

fn push_numbers<T: ToString>(builder: &mut Builder, flag: &str, values: &[T]) {
    builder.arg(flag);
    for value in values {
        builder.arg(value.to_string());
    }
}

impl Plan {
    fn of(command: &crate::Command, frame: Option<u32>, stage: &str) -> Result<Self, Error> {
        let capture =
            crate::replay_target::capture_path(command).expect("replay command carries a capture");
        let mut builder = Builder::new(stage, capture);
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
                content,
                edit,
                ..
            } => {
                builder.arg("replay");
                builder.arg(capture_remote);
                builder.frame(frame);
                builder.flag(*no_compare, "--no-compare");
                builder.flag(*validate, "--validate");
                builder.value("--event", *event);
                builder.value("--image", *image);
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
            crate::Command::Profile { validate, .. } => {
                builder.arg("profile");
                builder.arg(capture_remote);
                builder.frame(frame);
                builder.flag(*validate, "--validate");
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
                builder.flag(*validate, "--validate");
            }
            crate::Command::Trace {
                event,
                stage,
                pixel,
                vertex,
                instance,
                invocation,
                primitive,
                invocation_index,
                tess_coord,
                export,
                records,
                validate,
                ..
            } => {
                builder.arg("trace");
                builder.arg(capture_remote);
                builder.arg(event.to_string());
                builder.frame(frame);
                builder.arg("--stage");
                builder.arg(shader_trace_arg_name(*stage));
                if let Some(pixel) = pixel {
                    push_numbers(&mut builder, "--pixel", pixel);
                }
                builder.value("--vertex", *vertex);
                builder.arg("--instance");
                builder.arg(instance.to_string());
                if let Some(invocation) = invocation {
                    push_numbers(&mut builder, "--invocation", invocation);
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
            crate::Command::Messages {
                event,
                stage,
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
                builder.arg("--limit");
                builder.arg(limit.to_string());
                builder.flag(*validate, "--validate");
            }
            crate::Command::Constants { event, stage, .. } => {
                builder.arg("constants");
                builder.arg(capture_remote);
                builder.arg(event.to_string());
                builder.frame(frame);
                if let Some(stage) = stage {
                    builder.arg("--stage");
                    builder.arg(shader_trace_arg_name(*stage));
                }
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
) -> Result<String, Error> {
    execute_inner(transport, recorded, command, frame, requested, None)
}

#[cfg(test)]
fn execute_with_worker<T: AdbTransport + ?Sized>(
    transport: &mut T,
    recorded: &CaptureEnvironment,
    command: &crate::Command,
    frame: Option<u32>,
    requested: Option<&str>,
    worker: &Path,
) -> Result<String, Error> {
    execute_inner(transport, recorded, command, frame, requested, Some(worker))
}

fn execute_inner<T: AdbTransport + ?Sized>(
    transport: &mut T,
    recorded: &CaptureEnvironment,
    command: &crate::Command,
    frame: Option<u32>,
    requested: Option<&str>,
    worker: Option<&Path>,
) -> Result<String, Error> {
    let serial = resolve_device(transport, requested, recorded)?;
    let abi = device_abi(transport, &serial)?;
    let host_worker = match worker {
        Some(path) => path.to_path_buf(),
        None => resolve_worker(&abi)?,
    };
    let worker = ensure_worker(transport, &serial, &host_worker, &abi)?;
    let stage = format!(
        "{LOCAL_TMP}/lampas-replay-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    );
    let plan = Plan::of(command, frame, &stage)?;
    for pull in &plan.pulls {
        if !pull.force && pull.host.exists() {
            return Err(Error::DestinationExists {
                path: pull.host.clone(),
            });
        }
    }
    shell_checked(
        transport,
        &serial,
        &format!("mkdir -p {}", shell_quote(&stage)),
        "create Android replay staging directory",
    )?;
    let staged = stage_and_run(transport, &serial, &stage, &worker, &plan)
        .and_then(|outcome| finish(transport, &serial, &outcome, &plan));
    let cleanup = shell_checked(
        transport,
        &serial,
        &format!("rm -rf {}", shell_quote(&stage)),
        "remove Android replay staging directory",
    );
    match (staged, cleanup) {
        (Err(error), _) => Err(error),
        (Ok(_), Err(error)) => Err(error),
        (Ok(output), Ok(_)) => Ok(output),
    }
}

struct Outcome {
    status: i32,
    stdout: String,
    stderr: String,
}

fn stage_and_run<T: AdbTransport + ?Sized>(
    transport: &mut T,
    serial: &str,
    stage: &str,
    worker: &str,
    plan: &Plan,
) -> Result<Outcome, Error> {
    for upload in &plan.uploads {
        let args = vec![
            OsString::from("-s"),
            OsString::from(serial),
            OsString::from("push"),
            upload.host.as_os_str().to_owned(),
            OsString::from(&upload.remote),
        ];
        checked(transport.run(&args)?, "push Android replay input")?;
    }
    let mut line = format!(
        "HOME={} TMPDIR={} {}",
        shell_quote(stage),
        shell_quote(stage),
        shell_quote(worker)
    );
    for argument in &plan.arguments {
        line.push(' ');
        line.push_str(&shell_quote(argument));
    }
    line.push_str(&format!(
        "; status=$?; printf '\\n{REMOTE_STATUS} %d\\n' \"$status\""
    ));
    let output = transport.run(&shell_args(serial, &line))?;
    let stdout = text(&output.stdout);
    let stderr = text(&output.stderr);
    let marker = format!("\n{REMOTE_STATUS} ");
    let Some(position) = stdout.rfind(&marker) else {
        let detail = if stderr.trim().is_empty() {
            format!("exit status {}", output.status)
        } else {
            stderr.trim().to_owned()
        };
        return Err(Error::Android(format!(
            "Android replay worker produced no status line: {detail}"
        )));
    };
    let code = stdout[position + marker.len()..]
        .lines()
        .next()
        .unwrap_or("")
        .trim();
    let status = code.parse::<i32>().map_err(|_| {
        Error::Android(format!(
            "Android replay worker reported an invalid exit status {code:?}"
        ))
    })?;
    Ok(Outcome {
        status,
        stdout: stdout[..position].to_owned(),
        stderr,
    })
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
    let stdout = substitute(&outcome.stdout, &plan.replacements);
    let stderr = substitute(&outcome.stderr, &plan.replacements);
    if outcome.status == 0 {
        if !stderr.is_empty() {
            eprint!("{stderr}");
        }
        return Ok(stdout);
    }
    if !stdout.is_empty() {
        print!("{stdout}");
    }
    let mut message = stderr.trim().to_owned();
    if let Some(rest) = message.strip_prefix("error ") {
        message = rest.to_owned();
    }
    if message.is_empty() {
        message = format!(
            "Android replay worker exited with status {}",
            outcome.status
        );
    }
    Err(Error::Remote {
        message,
        code: outcome.status,
    })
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

fn remote_executable<T: AdbTransport + ?Sized>(
    transport: &mut T,
    serial: &str,
    remote: &str,
) -> Result<bool, Error> {
    let output = transport.run(&shell_args(
        serial,
        &format!("test -x {}", shell_quote(remote)),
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
            "Android ABI {other} has no lampas replay worker; supported ABIs are arm64-v8a and x86_64"
        ))),
    }
}

fn resolve_worker(abi: &str) -> Result<PathBuf, Error> {
    if let Some(configured) = std::env::var_os(ANDROID_REPLAY_ENV) {
        let path = PathBuf::from(configured);
        if path.is_file() {
            return Ok(path);
        }
        return Err(Error::Android(format!(
            "Android replay worker override {ANDROID_REPLAY_ENV} points at {} which does not exist",
            path.display()
        )));
    }
    let directory = crate::launcher::executable_directory()?;
    let path = directory.join("android").join(abi).join("lampas");
    if path.is_file() {
        Ok(path)
    } else {
        Err(Error::Android(format!(
            "packaged Android replay worker {} does not exist; build android/{abi}/lampas or set {ANDROID_REPLAY_ENV}",
            path.display()
        )))
    }
}

fn ensure_worker<T: AdbTransport + ?Sized>(
    transport: &mut T,
    serial: &str,
    host: &Path,
    abi: &str,
) -> Result<String, Error> {
    let bytes = std::fs::read(host)?;
    let hash = xxhash_rust::xxh3::xxh3_64(&bytes);
    let directory = format!("{LOCAL_TMP}/lampas/bin/{abi}/{hash:016x}");
    let remote = format!("{directory}/lampas");
    if remote_executable(transport, serial, &remote)? {
        return Ok(remote);
    }
    let part = format!("{remote}.part");
    shell_checked(
        transport,
        serial,
        &format!("mkdir -p {}", shell_quote(&directory)),
        "create Android replay worker directory",
    )?;
    let args = vec![
        OsString::from("-s"),
        OsString::from(serial),
        OsString::from("push"),
        host.as_os_str().to_owned(),
        OsString::from(&part),
    ];
    checked(transport.run(&args)?, "push Android replay worker")?;
    shell_checked(
        transport,
        serial,
        &format!(
            "chmod 755 {} && mv -f {} {}",
            shell_quote(&part),
            shell_quote(&part),
            shell_quote(&remote)
        ),
        "install Android replay worker",
    )?;
    Ok(remote)
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::collections::{BTreeMap, BTreeSet};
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
        executables: BTreeSet<String>,
        run_stdout: String,
        run_stderr: String,
        run_code: i32,
        output_payload: Option<Vec<u8>>,
        commands: Vec<String>,
        pushed_worker: usize,
        executed: RefCell<Option<String>>,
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
                executables: BTreeSet::new(),
                run_stdout: String::new(),
                run_stderr: String::new(),
                run_code: 0,
                output_payload: None,
                commands: Vec::new(),
                pushed_worker: 0,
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

        fn worker_output_path(command: &str) -> Option<String> {
            let marker = "'--out' '";
            let start = command.find(marker)? + marker.len();
            let end = command[start..].find('\'')?;
            Some(command[start..start + end].to_owned())
        }
    }

    impl AdbTransport for FakeAdb {
        fn run(&mut self, args: &[OsString]) -> Result<AdbOutput, Error> {
            let joined = args
                .iter()
                .map(|argument| argument.to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join(" ");
            self.commands.push(joined.clone());
            let parts: Vec<&str> = joined.split(' ').collect();
            if parts.first() == Some(&"devices") {
                return Ok(AdbOutput {
                    status: 0,
                    stdout: format!("List of devices attached\n{}\tdevice\n", self.serial)
                        .into_bytes(),
                    stderr: Vec::new(),
                });
            }
            if args.len() == 5 && args[2] == "push" {
                let local = PathBuf::from(&args[3]);
                let remote = args[4].to_string_lossy().into_owned();
                let bytes = std::fs::read(&local)?;
                if remote.contains("/lampas/bin/") {
                    self.pushed_worker += 1;
                }
                self.files.insert(remote, bytes);
                return Ok(AdbOutput::ok());
            }
            if args.len() == 5 && args[2] == "exec-out" && args[3] == "cat" {
                let remote = args[4].to_string_lossy().into_owned();
                return Ok(AdbOutput {
                    status: 0,
                    stdout: self.files.get(&remote).cloned().unwrap_or_default(),
                    stderr: Vec::new(),
                });
            }
            if args.len() < 4 || args[2] != "shell" {
                return Ok(AdbOutput::ok());
            }
            let command = args[3].to_string_lossy().into_owned();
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
                .strip_prefix("test -x '")
                .and_then(|rest| rest.strip_suffix('\''))
            {
                return Ok(AdbOutput {
                    status: i32::from(!self.executables.contains(path)),
                    stdout: Vec::new(),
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
            if command.starts_with("mkdir -p ") {
                return Ok(AdbOutput::ok());
            }
            if let Some(rest) = command.strip_prefix("chmod 755 ") {
                let paths = Self::quoted_paths(rest);
                if let (Some(first), Some(last)) = (paths.first(), paths.last())
                    && let Some(bytes) = self.files.remove(first)
                {
                    self.files.insert(last.clone(), bytes);
                    self.executables.insert(last.clone());
                }
                return Ok(AdbOutput::ok());
            }
            if let Some(rest) = command.strip_prefix("rm -rf ") {
                let paths = Self::quoted_paths(rest);
                if let Some(prefix) = paths.first() {
                    self.files.retain(|path, _| !path.starts_with(prefix));
                    self.executables.retain(|path| !path.starts_with(prefix));
                }
                return Ok(AdbOutput::ok());
            }
            if command.contains(REMOTE_STATUS) {
                *self.executed.borrow_mut() = Some(command.clone());
                if let (Some(payload), Some(output)) = (
                    self.output_payload.clone(),
                    Self::worker_output_path(&command),
                ) {
                    self.files.insert(output, payload);
                }
                return Ok(AdbOutput {
                    status: 0,
                    stdout: format!("{}\n{REMOTE_STATUS} {}\n", self.run_stdout, self.run_code)
                        .into_bytes(),
                    stderr: self.run_stderr.clone().into_bytes(),
                });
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

    fn worker_fixture(directory: &Path) -> PathBuf {
        let path = directory.join("lampas-worker");
        std::fs::write(&path, b"worker").unwrap();
        path
    }

    #[test]
    fn replay_runs_on_the_captured_android_device_and_pulls_outputs() {
        let directory = scratch("success");
        let capture = capture_fixture(&directory);
        let worker = worker_fixture(&directory);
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
        let result =
            execute_with_worker(&mut fake, &environment(), &parsed, Some(2), None, &worker)
                .expect("remote replay succeeds");
        assert_eq!(result, "replay device\n");
        assert_eq!(std::fs::read(&output).unwrap(), b"png-bytes");
        let executed = fake.executed.borrow().clone().expect("worker executed");
        assert!(executed.contains("'replay'"), "{executed}");
        assert!(executed.contains("capture.lcap"), "{executed}");
        assert!(executed.contains("'--frame' '2'"), "{executed}");
        assert!(executed.contains("--shader"), "{executed}");
        assert!(executed.contains("'5="), "{executed}");
        assert!(executed.contains("--out"), "{executed}");
        assert_eq!(fake.pushed_worker, 1);
        assert!(
            fake.executables
                .iter()
                .any(|path| path.contains("/lampas/bin/arm64-v8a/"))
        );
        assert!(fake.commands.iter().any(|entry| entry.contains("rm -rf")));
        assert!(
            fake.files
                .keys()
                .all(|path| !path.contains("/lampas-replay-")),
            "staging and inputs are cleaned up"
        );
        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn replay_propagates_remote_exit_status_and_message_while_pulling_outputs() {
        let directory = scratch("failure");
        let capture = capture_fixture(&directory);
        let worker = worker_fixture(&directory);
        let output = directory.join("image.raw");
        let mut fake = FakeAdb::new();
        fake.run_code = 3;
        fake.run_stderr = "error replay differs in 3/10 bytes\n".to_owned();
        fake.output_payload = Some(b"partial".to_vec());
        let capture_text = capture.display().to_string();
        let output_text = output.display().to_string();
        let parsed = command(&["lampas", "replay", &capture_text, "--out", &output_text]);
        let error = execute_with_worker(
            &mut fake,
            &environment(),
            &parsed,
            None,
            Some("emulator-5554"),
            &worker,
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
        assert!(fake.commands.iter().any(|entry| entry.contains("rm -rf")));
        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn replay_matches_the_captured_device_identity_when_no_device_is_requested() {
        let directory = scratch("identity");
        let capture = capture_fixture(&directory);
        let worker = worker_fixture(&directory);
        let capture_text = capture.display().to_string();
        let parsed = command(&["lampas", "profile", &capture_text]);
        let mut fake = FakeAdb::new();
        fake.run_stdout = "gpu total=1us\n".to_owned();
        let result = execute_with_worker(&mut fake, &environment(), &parsed, None, None, &worker)
            .expect("matching device is selected");
        assert_eq!(result, "gpu total=1us\n");
        let executed = fake.executed.borrow().clone().expect("worker executed");
        assert!(executed.contains("'profile'"), "{executed}");
        assert!(executed.contains("capture.lcap"), "{executed}");

        let mut other = FakeAdb::new();
        other.properties.model = "Different_Device".to_owned();
        let error = execute_with_worker(&mut other, &environment(), &parsed, None, None, &worker)
            .expect_err("mismatched device must not replay");
        assert!(
            error
                .to_string()
                .contains("no connected Android device matches the captured device"),
            "{error}"
        );
        assert!(other.executed.borrow().is_none());
        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn replay_reuses_the_cached_worker_binary() {
        let directory = scratch("cache");
        let capture = capture_fixture(&directory);
        let worker = worker_fixture(&directory);
        let capture_text = capture.display().to_string();
        let parsed = command(&["lampas", "profile", &capture_text]);
        let mut fake = FakeAdb::new();
        let first =
            execute_with_worker(&mut fake, &environment(), &parsed, None, None, &worker).unwrap();
        let second =
            execute_with_worker(&mut fake, &environment(), &parsed, None, None, &worker).unwrap();
        assert_eq!(first, second);
        assert_eq!(fake.pushed_worker, 1);
        assert!(
            fake.commands
                .iter()
                .any(|command| command.contains("test -x"))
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
                ],
                "history",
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
                ],
                "constants",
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
        ];
        for (arguments, name) in cases {
            let parsed = command(&arguments);
            let frame = match &parsed {
                crate::Command::Geometry { frame, .. }
                | crate::Command::History { frame, .. }
                | crate::Command::Trace { frame, .. }
                | crate::Command::Messages { frame, .. }
                | crate::Command::Constants { frame, .. }
                | crate::Command::Acceleration { frame, .. }
                | crate::Command::Minimize { frame, .. } => frame.frame,
                _ => None,
            };
            let plan = Plan::of(&parsed, frame, "/data/local/tmp/stage").expect("plan builds");
            assert_eq!(plan.arguments[0], name);
            assert_eq!(plan.arguments[1], "/data/local/tmp/stage/capture.lcap");
            assert_eq!(plan.uploads.len(), 1);
            assert_eq!(plan.uploads[0].host, capture);
        }
        let parsed = command(&[
            "lampas",
            "minimize",
            &capture_text,
            "--out",
            "small.lcap",
            "--oracle",
            "runner",
        ]);
        let error = match Plan::of(&parsed, None, "/data/local/tmp/stage") {
            Ok(_) => panic!("custom oracle must be rejected"),
            Err(error) => error,
        };
        assert!(error.to_string().contains("custom minimize oracles"));
        let _ = std::fs::remove_dir_all(directory);
    }
}
