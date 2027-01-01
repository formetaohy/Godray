use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::oracle::{Error, Oracle, Verdict};

const ORACLE_TIMEOUT: Duration = Duration::from_secs(300);
const ORACLE_OUTPUT_LIMIT: usize = 1 << 20;
const ORACLE_POLL: Duration = Duration::from_millis(10);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Property {
    Differs,
    Fails,
    Identical,
    Validation,
}

impl Property {
    pub fn name(self) -> &'static str {
        match self {
            Self::Differs => "differs",
            Self::Fails => "fails",
            Self::Identical => "identical",
            Self::Validation => "validation",
        }
    }
}

pub struct ReplayRun {
    pub code: Option<i32>,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

pub type ReplayCallback = Box<dyn Fn(&Path, bool, Option<u32>) -> Option<ReplayRun> + Send + Sync>;

pub enum OracleKind {
    Replay {
        property: Property,
        godray: PathBuf,
        validate: bool,
        frame: Option<u32>,
    },
    InProcess {
        property: Property,
        runner: ReplayCallback,
        validate: bool,
        frame: Option<u32>,
    },
    Shell {
        program: String,
        arguments: Vec<String>,
    },
}

enum OracleImpl {
    Replay(ReplayOracle),
    Shell {
        program: String,
        arguments: Vec<String>,
    },
}

pub struct ProcessOracle {
    oracle: OracleImpl,
    timeout: Duration,
    output_limit: usize,
}

impl ProcessOracle {
    pub fn new(kind: OracleKind) -> Self {
        let oracle = match kind {
            OracleKind::Replay {
                property,
                godray,
                validate,
                frame,
            } => OracleImpl::Replay(ReplayOracle {
                property,
                runner: ReplayRunner::Process(godray),
                validate,
                frame,
                baseline: None,
                notes: Vec::new(),
            }),
            OracleKind::InProcess {
                property,
                runner,
                validate,
                frame,
            } => OracleImpl::Replay(ReplayOracle {
                property,
                runner: ReplayRunner::Callback(runner),
                validate,
                frame,
                baseline: None,
                notes: Vec::new(),
            }),
            OracleKind::Shell { program, arguments } => OracleImpl::Shell { program, arguments },
        };
        Self {
            oracle,
            timeout: ORACLE_TIMEOUT,
            output_limit: ORACLE_OUTPUT_LIMIT,
        }
    }

    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    pub fn with_output_limit(mut self, output_limit: usize) -> Self {
        self.output_limit = output_limit;
        self
    }

    pub fn notes(&self) -> &[String] {
        match &self.oracle {
            OracleImpl::Replay(oracle) => oracle.notes.as_slice(),
            OracleImpl::Shell { .. } => &[],
        }
    }

    fn limits(&self) -> Limits {
        Limits {
            timeout: self.timeout,
            output: self.output_limit,
        }
    }
}

impl Oracle for ProcessOracle {
    fn test(&mut self, candidate: &Path) -> Verdict {
        let limits = self.limits();
        match &mut self.oracle {
            OracleImpl::Replay(oracle) => oracle.test(candidate, limits),
            OracleImpl::Shell { program, arguments } => {
                shell_verdict(program, arguments, candidate, limits)
            }
        }
    }

    fn test_batch(&mut self, candidates: &[PathBuf]) -> Vec<Verdict> {
        let limits = self.limits();
        match &mut self.oracle {
            OracleImpl::Replay(oracle) => oracle.test_batch(candidates, limits),
            OracleImpl::Shell { program, arguments } => {
                let mut verdicts = Vec::with_capacity(candidates.len());
                std::thread::scope(|scope| {
                    let handles: Vec<_> = candidates
                        .iter()
                        .map(|candidate| {
                            let program = program.as_str();
                            let arguments = arguments.as_slice();
                            scope
                                .spawn(move || shell_verdict(program, arguments, candidate, limits))
                        })
                        .collect();
                    for handle in handles {
                        verdicts.push(handle.join().expect("shell oracle probe panics"));
                    }
                });
                verdicts
            }
        }
    }

    fn calibrate(&mut self, input: &Path) -> Verdict {
        let limits = self.limits();
        match &mut self.oracle {
            OracleImpl::Replay(oracle) => oracle.calibrate(input, limits),
            OracleImpl::Shell { .. } => self.test(input),
        }
    }
}

#[derive(Clone, Copy)]
struct Limits {
    timeout: Duration,
    output: usize,
}

struct Output {
    status: std::process::ExitStatus,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
}

fn run_capped(mut command: Command, limits: Limits) -> Option<Output> {
    command.stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = command.spawn().ok()?;
    let stdout = child.stdout.take()?;
    let stderr = child.stderr.take()?;
    let limit = limits.output;
    let out_reader = std::thread::spawn(move || read_capped(stdout, limit));
    let err_reader = std::thread::spawn(move || read_capped(stderr, limit));
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if started.elapsed() < limits.timeout => std::thread::sleep(ORACLE_POLL),
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    };
    let stdout = out_reader.join().ok()?;
    let stderr = err_reader.join().ok()?;
    Some(Output {
        status,
        stdout,
        stderr,
    })
}

fn read_capped(mut reader: impl Read, limit: usize) -> Vec<u8> {
    let mut kept = Vec::new();
    let mut buffer = [0u8; 8192];
    while let Ok(read) = reader.read(&mut buffer) {
        if read == 0 {
            break;
        }
        let room = limit.saturating_sub(kept.len());
        kept.extend_from_slice(&buffer[..read.min(room)]);
    }
    kept
}

enum ReplayRunner {
    Process(PathBuf),
    Callback(ReplayCallback),
}

struct ReplayOracle {
    property: Property,
    runner: ReplayRunner,
    validate: bool,
    frame: Option<u32>,
    baseline: Option<Baseline>,
    notes: Vec<String>,
}

#[derive(Clone, Default)]
struct Baseline {
    validation_errors: Vec<String>,
    crashed: bool,
    structural: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Compare {
    Identical,
    Differs,
    Unproven,
    Unseen,
}

struct Outcome {
    compare: Compare,
    failed: bool,
    crashed: bool,
    structural: bool,
    validation_active: bool,
    validation_errors: Vec<String>,
    validation_missing: bool,
}

impl ReplayOracle {
    fn verdict(&self, outcome: &Outcome) -> Verdict {
        let Some(baseline) = &self.baseline else {
            return Verdict::Unknown;
        };
        if outcome.crashed && !baseline.crashed {
            return Verdict::Fails;
        }
        if outcome.structural && !baseline.structural {
            return Verdict::Fails;
        }
        if outcome
            .validation_errors
            .iter()
            .any(|error| !baseline.validation_errors.contains(error))
        {
            return Verdict::Fails;
        }
        evaluate(self.property, outcome)
    }

    fn test(&mut self, candidate: &Path, limits: Limits) -> Verdict {
        let outcome = self.execute(candidate, limits);
        self.verdict(&outcome)
    }

    fn test_batch(&mut self, candidates: &[PathBuf], limits: Limits) -> Vec<Verdict> {
        if candidates.len() <= 1 {
            return candidates
                .iter()
                .map(|candidate| self.test(candidate, limits))
                .collect();
        }
        let frame = self.frame;
        let validate = self.validate;
        let mut outcomes = match &self.runner {
            ReplayRunner::Process(godray) => {
                run_replay_batch(godray, frame, validate, candidates, limits)
            }
            ReplayRunner::Callback(runner) => {
                run_callback_batch(runner, frame, validate, candidates)
            }
        };
        if validate && outcomes.iter().any(|outcome| outcome.validation_missing) {
            self.validate = false;
            self.notes.push(
                "the validation layer is missing, so the replay oracle disabled it for the remaining probes"
                    .to_owned(),
            );
            outcomes = match &self.runner {
                ReplayRunner::Process(godray) => {
                    run_replay_batch(godray, frame, false, candidates, limits)
                }
                ReplayRunner::Callback(runner) => {
                    run_callback_batch(runner, frame, false, candidates)
                }
            };
        }
        outcomes
            .iter()
            .map(|outcome| self.verdict(outcome))
            .collect()
    }

    fn calibrate(&mut self, input: &Path, limits: Limits) -> Verdict {
        let outcome = self.execute(input, limits);
        if outcome.validation_missing {
            self.notes.push(
                "the validation layer is not installed on this machine, so the replay oracle runs without it"
                    .to_owned(),
            );
        }
        self.baseline = Some(Baseline {
            validation_errors: outcome.validation_errors.clone(),
            crashed: outcome.crashed,
            structural: outcome.structural,
        });
        evaluate(self.property, &outcome)
    }

    fn execute(&mut self, candidate: &Path, limits: Limits) -> Outcome {
        self.execute_with(candidate, self.validate, limits)
    }

    fn execute_with(&mut self, candidate: &Path, validate: bool, limits: Limits) -> Outcome {
        let run = match &mut self.runner {
            ReplayRunner::Process(godray) => {
                let mut command = Command::new(godray);
                command.arg("replay");
                if validate {
                    command.arg("--validate");
                }
                if let Some(frame) = self.frame {
                    command.arg("--frame").arg(frame.to_string());
                }
                command.arg(candidate);
                run_capped(command, limits).map(|output| ReplayRun {
                    code: output.status.code(),
                    stdout: output.stdout,
                    stderr: output.stderr,
                })
            }
            ReplayRunner::Callback(runner) => runner(candidate, validate, self.frame),
        };
        let Some(output) = run else {
            return Outcome::unknown();
        };
        let parsed = parse_replay_output(output.code, &output.stdout, &output.stderr);
        if validate && parsed.validation_missing {
            self.validate = false;
            self.notes.push(
                "the validation layer is missing, so the replay oracle disabled it for the remaining probes"
                    .to_owned(),
            );
            return self.execute_with(candidate, false, limits);
        }
        parsed
    }
}

fn run_replay_process(
    godray: &Path,
    frame: Option<u32>,
    validate: bool,
    candidate: &Path,
    limits: Limits,
) -> Outcome {
    let mut command = Command::new(godray);
    command.arg("replay");
    if validate {
        command.arg("--validate");
    }
    if let Some(frame) = frame {
        command.arg("--frame").arg(frame.to_string());
    }
    command.arg(candidate);
    let Some(output) = run_capped(command, limits) else {
        return Outcome::unknown();
    };
    parse_replay_output(output.status.code(), &output.stdout, &output.stderr)
}

const MAX_CONCURRENT_REPLAYS: usize = 4;
const MAX_CONCURRENT_CALLBACKS: usize = 8;

fn run_replay_batch(
    godray: &Path,
    frame: Option<u32>,
    validate: bool,
    candidates: &[PathBuf],
    limits: Limits,
) -> Vec<Outcome> {
    if candidates.len() <= 1 {
        return candidates
            .iter()
            .map(|candidate| run_replay_process(godray, frame, validate, candidate, limits))
            .collect();
    }
    let workers = candidates.len().min(MAX_CONCURRENT_REPLAYS);
    let next = std::sync::atomic::AtomicUsize::new(0);
    let outcomes = std::sync::Mutex::new(Vec::with_capacity(candidates.len()));
    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| {
                loop {
                    let index = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let Some(candidate) = candidates.get(index) else {
                        break;
                    };
                    let outcome = run_replay_process(godray, frame, validate, candidate, limits);
                    outcomes
                        .lock()
                        .expect("replay outcome lock must not be poisoned")
                        .push((index, outcome));
                }
            });
        }
    });
    let mut ordered: Vec<Option<Outcome>> = (0..candidates.len()).map(|_| None).collect();
    for (index, outcome) in outcomes
        .into_inner()
        .expect("replay outcome lock must not be poisoned")
    {
        ordered[index] = Some(outcome);
    }
    ordered
        .into_iter()
        .map(|outcome| outcome.expect("every replay candidate has an outcome"))
        .collect()
}

fn run_callback_batch(
    runner: &ReplayCallback,
    frame: Option<u32>,
    validate: bool,
    candidates: &[PathBuf],
) -> Vec<Outcome> {
    if candidates.len() <= 1 {
        return candidates
            .iter()
            .map(|candidate| match runner(candidate, validate, frame) {
                Some(run) => parse_replay_output(run.code, &run.stdout, &run.stderr),
                None => Outcome::unknown(),
            })
            .collect();
    }
    let workers = candidates.len().min(MAX_CONCURRENT_CALLBACKS);
    let next = std::sync::atomic::AtomicUsize::new(0);
    let outcomes = std::sync::Mutex::new(Vec::with_capacity(candidates.len()));
    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| {
                loop {
                    let index = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let Some(candidate) = candidates.get(index) else {
                        break;
                    };
                    let outcome =
                        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                            runner(candidate, validate, frame)
                        })) {
                            Ok(Some(run)) => {
                                parse_replay_output(run.code, &run.stdout, &run.stderr)
                            }
                            Ok(None) => Outcome::unknown(),
                            Err(_) => Outcome::panicked(),
                        };
                    outcomes
                        .lock()
                        .expect("replay outcome lock must not be poisoned")
                        .push((index, outcome));
                }
            });
        }
    });
    let mut ordered: Vec<Option<Outcome>> = (0..candidates.len()).map(|_| None).collect();
    for (index, outcome) in outcomes
        .into_inner()
        .expect("replay outcome lock must not be poisoned")
    {
        ordered[index] = Some(outcome);
    }
    ordered
        .into_iter()
        .map(|outcome| outcome.expect("every replay candidate has an outcome"))
        .collect()
}

const CRASH_CODES: [i32; 6] = [
    -1073741819, // STATUS_ACCESS_VIOLATION
    -1073740791, // STATUS_STACK_BUFFER_OVERRUN
    -1073741676, // STATUS_INTEGER_DIVIDE_BY_ZERO
    -1073740771, // STATUS_FATAL_USER_CALLBACK_EXCEPTION
    -529697949,  // STATUS_HEAP_CORRUPTION
    -1073741595, // STATUS_DLL_INIT_FAILED / abort family guard
];

impl Outcome {
    fn unknown() -> Self {
        Self {
            compare: Compare::Unseen,
            failed: true,
            crashed: false,
            structural: true,
            validation_active: false,
            validation_errors: Vec::new(),
            validation_missing: false,
        }
    }

    fn panicked() -> Self {
        Self {
            compare: Compare::Unseen,
            failed: true,
            crashed: true,
            structural: false,
            validation_active: false,
            validation_errors: Vec::new(),
            validation_missing: false,
        }
    }
}

fn evaluate(property: Property, outcome: &Outcome) -> Verdict {
    match property {
        Property::Differs => {
            if outcome.compare == Compare::Differs {
                Verdict::Holds
            } else if outcome.compare == Compare::Identical {
                Verdict::Fails
            } else {
                Verdict::Unknown
            }
        }
        Property::Fails => {
            if outcome.compare == Compare::Differs || outcome.failed {
                Verdict::Holds
            } else if outcome.compare == Compare::Identical {
                Verdict::Fails
            } else {
                Verdict::Unknown
            }
        }
        Property::Identical => {
            if outcome.compare == Compare::Identical {
                Verdict::Holds
            } else if outcome.compare == Compare::Differs || outcome.failed {
                Verdict::Fails
            } else {
                Verdict::Unknown
            }
        }
        Property::Validation => {
            if !outcome.validation_errors.is_empty() {
                Verdict::Holds
            } else if outcome.compare == Compare::Unseen
                || (outcome.failed && !outcome.validation_active)
            {
                Verdict::Unknown
            } else {
                Verdict::Fails
            }
        }
    }
}

fn parse_replay_output(code: Option<i32>, stdout: &[u8], stderr: &[u8]) -> Outcome {
    let stdout_text = String::from_utf8_lossy(stdout);
    let stderr_text = String::from_utf8_lossy(stderr);
    let text = format!("{stdout_text}{stderr_text}");
    let crashed = code.is_none() || code.is_some_and(|code| CRASH_CODES.contains(&code));
    let failed = code != Some(0) || crashed;
    let compare = if text.contains("compare identical") || text.contains("compare equivalent") {
        Compare::Identical
    } else if text.contains("compare differ=")
        || text.contains("compare differs ")
        || text.contains("replay differs in ")
    {
        Compare::Differs
    } else if text.contains("compare unproven")
        || text.contains("replay compared ")
        || text.contains("replay could not read")
        || text.contains("replay could not compare")
        || text.contains("the frame uses ")
        || text.contains("the capture holds no byte")
        || text.contains("replay never compared")
        || text.contains("replay reproduced ")
    {
        Compare::Unproven
    } else if code == Some(3) {
        Compare::Differs
    } else {
        Compare::Unseen
    };
    let validation_missing = text.contains("offers no VK_LAYER_KHRONOS_validation layer")
        || text.contains("no VK_EXT_debug_utils extension")
        || text.contains("validation layer is not installed")
        || text.contains("debug layer is unavailable")
        || text.contains("D3D12GetDebugInterface returned no debug layer");
    let mut validation_active = false;
    let mut validation_errors = Vec::new();
    let mut validation_count = 0usize;
    for line in stdout_text.lines().chain(stderr_text.lines()) {
        if line.starts_with("validate active") {
            validation_active = true;
        } else if line.starts_with("validate inactive") {
            validation_active = false;
        } else if let Some(message) = line.strip_prefix("v ")
            && let Some(message) = unquote(message)
            && message.starts_with("error")
        {
            validation_active = true;
            validation_errors.push(normalize_validation_message(&message));
        } else if let Some(count) = line.strip_prefix("validation errors ") {
            validation_active = true;
            validation_count = count.trim().parse().unwrap_or(0);
        } else if let Some(message) = line.strip_prefix("validation ") {
            validation_active = true;
            if message.starts_with("error") {
                validation_errors.push(normalize_validation_message(message));
            }
        }
    }
    if validation_count > 0 && validation_errors.is_empty() {
        validation_errors.push(format!("validation errors {validation_count}"));
    }
    let structural = failed && !crashed && code != Some(3) && validation_errors.is_empty();
    Outcome {
        compare,
        failed,
        crashed,
        structural,
        validation_active,
        validation_errors,
        validation_missing,
    }
}

fn normalize_validation_message(message: &str) -> String {
    let bytes = message.as_bytes();
    let mut out = String::with_capacity(message.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'0'
            && index + 2 < bytes.len()
            && (bytes[index + 1] == b'x' || bytes[index + 1] == b'X')
            && bytes[index + 2].is_ascii_hexdigit()
        {
            out.push_str("0x?");
            index += 3;
            while index < bytes.len() && bytes[index].is_ascii_hexdigit() {
                index += 1;
            }
        } else {
            let character = message[index..]
                .chars()
                .next()
                .expect("validation message keeps character boundaries");
            out.push(character);
            index += character.len_utf8();
        }
    }
    out
}

fn unquote(text: &str) -> Option<String> {
    let text = text.trim();
    if !text.starts_with('"') {
        return Some(text.to_owned());
    }
    let mut out = String::new();
    let mut chars = text.chars().skip(1);
    while let Some(character) = chars.next() {
        match character {
            '"' => return Some(out),
            '\\' => match chars.next() {
                Some('n') => out.push('\n'),
                Some('r') => out.push('\r'),
                Some('t') => out.push('\t'),
                Some('"') => out.push('"'),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => return None,
            },
            other => out.push(other),
        }
    }
    None
}

fn shell_verdict(program: &str, arguments: &[String], candidate: &Path, limits: Limits) -> Verdict {
    let arguments: Vec<String> = arguments
        .iter()
        .map(|argument| argument.replace("{capture}", &candidate.display().to_string()))
        .collect();
    let mut command = Command::new(program);
    command.args(&arguments);
    match run_capped(command, limits) {
        Some(output) if output.status.success() => Verdict::Holds,
        Some(output) if output.status.code().is_some() => Verdict::Fails,
        _ => Verdict::Unknown,
    }
}

pub fn godray_executable() -> Result<PathBuf, Error> {
    std::env::current_exe().map_err(|error| Error::Spawn(error.to_string()))
}
