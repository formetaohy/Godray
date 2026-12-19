use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hasher};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::{self, JoinHandle};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

mod path;
mod process;
mod protocol;

pub use process::{alive as process_alive, terminate as terminate_process};
pub use protocol::{
    Error, METADATA_FILE, REQUEST_FILE, STATUS_FILE, TargetRecord, TargetState, Trigger,
    decode_result, encode_result,
};

pub const CONTROL_DIRECTORY_ENV: &str = "LAMPAS_CONTROL_DIR";
pub const TARGET_DIRECTORY_ENV: &str = "LAMPAS_TARGET_DIR";
const WATCH_INTERVAL: Duration = Duration::from_millis(5);

pub fn control_directory() -> Option<PathBuf> {
    let value = std::env::var_os(CONTROL_DIRECTORY_ENV)?;
    if value.is_empty() {
        None
    } else {
        Some(PathBuf::from(value))
    }
}

pub fn registry_directory() -> PathBuf {
    if let Some(value) = std::env::var_os(TARGET_DIRECTORY_ENV)
        && !value.is_empty()
    {
        return PathBuf::from(value);
    }
    std::env::temp_dir().join("lampas-targets")
}

pub fn validate_name(name: &str) -> Result<(), String> {
    if name.is_empty() || name.len() > 64 {
        return Err("target name must be 1 to 64 characters".to_owned());
    }
    if !name
        .chars()
        .all(|character| character.is_ascii_alphanumeric() || matches!(character, '-' | '_'))
    {
        return Err(format!(
            "target name {name:?} may contain only ASCII letters, digits, '-' and '_'"
        ));
    }
    Ok(())
}

pub fn generate_name() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos() as u64)
        .unwrap_or(0);
    format!("target-{}-{:x}", std::process::id(), nanos & 0xffff_ffff)
}

pub fn fresh_id() -> u64 {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let first = RandomState::new().build_hasher().finish();
    let second = RandomState::new().build_hasher().finish();
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos() as u64)
        .unwrap_or(0);
    let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
    first ^ second.rotate_left(17) ^ nanos ^ ((std::process::id() as u64) << 32) ^ sequence
}

pub fn target_directory(registry: &Path, name: &str) -> PathBuf {
    registry.join(name)
}

pub fn target_metadata_path(directory: &Path) -> PathBuf {
    directory.join(METADATA_FILE)
}

fn status_path(directory: &Path) -> PathBuf {
    directory.join(STATUS_FILE)
}

fn request_path(directory: &Path) -> PathBuf {
    directory.join(REQUEST_FILE)
}

fn result_path(directory: &Path, id: u64) -> PathBuf {
    directory.join(format!("result-{id:016x}.bin"))
}

fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), Error> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let temporary = path.with_extension(format!("part-{}-{sequence}", std::process::id()));
    std::fs::write(&temporary, bytes)?;
    if std::fs::rename(&temporary, path).is_err() {
        let _ = std::fs::remove_file(path);
        if let Err(error) = std::fs::rename(&temporary, path) {
            let _ = std::fs::remove_file(&temporary);
            return Err(error.into());
        }
    }
    Ok(())
}

pub fn write_target(directory: &Path, record: &TargetRecord) -> Result<(), Error> {
    std::fs::create_dir_all(directory)?;
    write_atomic(&target_metadata_path(directory), &record.encode())
}

pub fn read_target(directory: &Path) -> Result<TargetRecord, Error> {
    let bytes = std::fs::read(target_metadata_path(directory))?;
    TargetRecord::decode(&bytes)
}

pub fn list_targets(registry: &Path) -> Result<Vec<TargetRecord>, Error> {
    let mut targets = Vec::new();
    let entries = match std::fs::read_dir(registry) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(targets),
        Err(error) => return Err(error.into()),
    };
    for entry in entries.flatten() {
        let directory = entry.path();
        if !directory.is_dir() {
            continue;
        }
        match read_target(&directory) {
            Ok(record) => targets.push(record),
            Err(Error::Io(error)) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => {}
        }
    }
    targets.sort_by(|left, right| left.name.cmp(&right.name));
    Ok(targets)
}

pub fn write_status(directory: &Path, state: &TargetState) -> Result<(), Error> {
    write_atomic(&status_path(directory), &state.encode())
}

pub fn read_status(directory: &Path) -> TargetState {
    match std::fs::read(status_path(directory)) {
        Ok(bytes) => TargetState::decode(&bytes)
            .unwrap_or_else(|error| TargetState::Failed(format!("invalid target state: {error}"))),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => TargetState::Armed,
        Err(error) => TargetState::Failed(format!("cannot read target state: {error}")),
    }
}

pub fn write_trigger(directory: &Path, trigger: &Trigger) -> Result<(), Error> {
    Trigger::decode(&trigger.encode())?;
    let destination = request_path(directory);
    if destination.exists() {
        return Err(Error::Format(
            "another capture request is pending for this target".to_owned(),
        ));
    }
    let temporary = directory.join(format!(
        "request-{:016x}-{}.part",
        trigger.id,
        std::process::id()
    ));
    std::fs::write(&temporary, trigger.encode())?;
    if let Err(error) = std::fs::rename(&temporary, &destination) {
        let _ = std::fs::remove_file(&temporary);
        return Err(error.into());
    }
    Ok(())
}

pub fn cancel_trigger(directory: &Path, id: u64) {
    let path = request_path(directory);
    if let Ok(bytes) = std::fs::read(&path)
        && let Ok(trigger) = Trigger::decode(&bytes)
        && trigger.id == id
    {
        let _ = std::fs::remove_file(path);
    }
    let _ = std::fs::remove_file(result_path(directory, id));
}

pub fn write_result(
    directory: &Path,
    id: u64,
    outcome: &Result<PathBuf, String>,
) -> Result<(), Error> {
    write_atomic(&result_path(directory, id), &encode_result(outcome))
}

pub fn read_result(directory: &Path, id: u64) -> Result<Option<Result<PathBuf, String>>, Error> {
    match std::fs::read(result_path(directory, id)) {
        Ok(bytes) => decode_result(&bytes).map(Some),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.into()),
    }
}

pub fn remove_result(directory: &Path, id: u64) {
    let _ = std::fs::remove_file(result_path(directory, id));
}

pub struct Controller {
    directory: PathBuf,
    pending: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    state: Mutex<ClaimState>,
    claim_sequence: AtomicU64,
    watch: Mutex<Option<JoinHandle<()>>>,
}

#[derive(Default)]
struct ClaimState {
    active: Option<u64>,
    completed: bool,
}

impl Controller {
    pub fn start(directory: PathBuf) -> Result<Self, Error> {
        std::fs::create_dir_all(&directory)?;
        let pending = Arc::new(AtomicBool::new(request_path(&directory).is_file()));
        let stop = Arc::new(AtomicBool::new(false));
        let watch_pending = Arc::clone(&pending);
        let watch_stop = Arc::clone(&stop);
        let watch_directory = directory.clone();
        let watch = thread::Builder::new()
            .name("lampas-control".to_owned())
            .spawn(move || {
                while !watch_stop.load(Ordering::Relaxed) {
                    watch_pending
                        .store(request_path(&watch_directory).is_file(), Ordering::Release);
                    thread::sleep(WATCH_INTERVAL);
                }
            })
            .map_err(Error::Io)?;
        Ok(Self {
            directory,
            pending,
            stop,
            state: Mutex::new(ClaimState::default()),
            claim_sequence: AtomicU64::new(0),
            watch: Mutex::new(Some(watch)),
        })
    }

    pub fn directory(&self) -> &Path {
        &self.directory
    }

    pub fn has_pending(&self) -> bool {
        self.pending.load(Ordering::Acquire)
    }

    pub fn try_claim(&self) -> Option<Trigger> {
        if !self.has_pending() {
            return None;
        }
        let sequence = self.claim_sequence.fetch_add(1, Ordering::Relaxed);
        let claim = self
            .directory
            .join(format!("claim-{}-{sequence}.tmp", std::process::id()));
        match std::fs::rename(request_path(&self.directory), &claim) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                self.pending.store(false, Ordering::Release);
                return None;
            }
            Err(_) => return None,
        }
        let bytes = std::fs::read(&claim);
        let _ = std::fs::remove_file(&claim);
        self.pending.store(false, Ordering::Release);
        let Ok(bytes) = bytes else {
            let _ = write_status(
                &self.directory,
                &TargetState::Failed("cannot read capture request".to_owned()),
            );
            return None;
        };
        let trigger = match Trigger::decode(&bytes) {
            Ok(trigger) => trigger,
            Err(error) => {
                let _ = write_status(
                    &self.directory,
                    &TargetState::Failed(format!("invalid capture request: {error}")),
                );
                return None;
            }
        };
        let rejection = {
            let state = read_status(&self.directory);
            let mut guard = self
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if guard.completed {
                Some("target already captured; launch a new target".to_owned())
            } else if guard.active.is_some() {
                Some("target is already capturing".to_owned())
            } else {
                match state {
                    TargetState::Armed => {
                        guard.active = Some(trigger.id);
                        None
                    }
                    TargetState::Capturing => Some("target is already capturing".to_owned()),
                    TargetState::Captured => {
                        Some("target already captured; launch a new target".to_owned())
                    }
                    TargetState::Failed(message) => Some(message),
                }
            }
        };
        if let Some(message) = rejection {
            let _ = write_result(&self.directory, trigger.id, &Err(message));
            return None;
        }
        let _ = write_status(&self.directory, &TargetState::Capturing);
        Some(trigger)
    }

    pub fn finish(&self, id: u64, outcome: Result<PathBuf, String>) {
        {
            let mut guard = self
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            guard.active = None;
            guard.completed = true;
        }
        let state = match &outcome {
            Ok(_) => TargetState::Captured,
            Err(message) => TargetState::Failed(message.clone()),
        };
        if let Err(error) = write_result(&self.directory, id, &outcome) {
            eprintln!("w lampas control result: {error}");
        }
        if let Err(error) = write_status(&self.directory, &state) {
            eprintln!("w lampas control state: {error}");
        }
    }

    pub fn fail(&self, message: impl Into<String>) {
        let message = message.into();
        let active = {
            let mut guard = self
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            guard.completed = true;
            guard.active.take()
        };
        if let Some(id) = active {
            let _ = write_result(&self.directory, id, &Err(message.clone()));
        }
        let _ = write_status(&self.directory, &TargetState::Failed(message));
    }
}

impl Drop for Controller {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(watch) = self
            .watch
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .take()
        {
            let _ = watch.join();
        }
    }
}

static GLOBAL: OnceLock<Option<Controller>> = OnceLock::new();

pub fn global() -> Option<&'static Controller> {
    GLOBAL
        .get_or_init(|| {
            let directory = control_directory()?;
            match Controller::start(directory) {
                Ok(controller) => Some(controller),
                Err(error) => {
                    eprintln!("w lampas control: {error}");
                    None
                }
            }
        })
        .as_ref()
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(name: &str) -> Self {
            let path = std::env::temp_dir().join(format!(
                "lampas-control-{name}-{}-{}",
                std::process::id(),
                fresh_id()
            ));
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn wait_for(condition: impl Fn() -> bool) {
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        while !condition() {
            assert!(std::time::Instant::now() < deadline, "condition timed out");
            thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn controller_claims_request_once_and_rejects_later_requests() {
        let dir = TempDir::new("claim");
        write_status(dir.path(), &TargetState::Armed).unwrap();
        let controller = Controller::start(dir.path().to_path_buf()).unwrap();
        let trigger = Trigger {
            id: 7,
            path: dir.path().join("frame.lcap"),
            skip: 0,
            frames: 2,
            max_bytes: Some(1024),
        };
        write_trigger(dir.path(), &trigger).unwrap();
        wait_for(|| controller.has_pending());
        assert_eq!(controller.try_claim().unwrap(), trigger);
        assert_eq!(read_status(dir.path()), TargetState::Capturing);
        assert!(!dir.path().join(REQUEST_FILE).exists());
        assert!(write_trigger(dir.path(), &trigger).is_ok());
        wait_for(|| controller.has_pending());
        assert!(controller.try_claim().is_none());
        assert_eq!(
            read_result(dir.path(), trigger.id).unwrap(),
            Some(Err("target is already capturing".to_owned()))
        );
        controller.finish(trigger.id, Ok(trigger.path.clone()));
        assert_eq!(
            read_result(dir.path(), trigger.id).unwrap(),
            Some(Ok(trigger.path.clone()))
        );
        assert_eq!(read_status(dir.path()), TargetState::Captured);
        remove_result(dir.path(), trigger.id);
    }

    #[test]
    fn controller_rejects_requests_after_completion_and_cancel_removes_matching_request() {
        let dir = TempDir::new("complete");
        write_status(dir.path(), &TargetState::Armed).unwrap();
        let controller = Controller::start(dir.path().to_path_buf()).unwrap();
        controller.finish(1, Ok(dir.path().join("a.lcap")));
        let trigger = Trigger {
            id: 2,
            path: dir.path().join("b.lcap"),
            skip: 0,
            frames: 1,
            max_bytes: None,
        };
        write_trigger(dir.path(), &trigger).unwrap();
        wait_for(|| controller.has_pending());
        assert!(controller.try_claim().is_none());
        assert_eq!(
            read_result(dir.path(), trigger.id).unwrap(),
            Some(Err(
                "target already captured; launch a new target".to_owned()
            ))
        );
        let pending = Trigger { id: 3, ..trigger };
        let second = TempDir::new("cancel");
        let controller = Controller::start(second.path().to_path_buf()).unwrap();
        write_trigger(second.path(), &pending).unwrap();
        cancel_trigger(second.path(), pending.id);
        assert!(!second.path().join(REQUEST_FILE).exists());
        thread::sleep(Duration::from_millis(20));
        assert!(controller.try_claim().is_none());
    }

    #[test]
    fn target_records_list_and_process_probe() {
        let registry = TempDir::new("registry");
        let directory = target_directory(registry.path(), "app");
        let record = TargetRecord {
            name: "app".to_owned(),
            pid: std::process::id(),
            log: directory.join("out.log"),
        };
        write_target(&directory, &record).unwrap();
        assert_eq!(read_target(&directory).unwrap(), record);
        assert_eq!(list_targets(registry.path()).unwrap(), vec![record]);
        assert!(process_alive(std::process::id()));
        assert!(!process_alive(0));
    }
}
