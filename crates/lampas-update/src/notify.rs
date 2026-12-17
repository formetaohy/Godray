use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use semver::Version;
use serde::{Deserialize, Serialize};

pub const DISABLED_ENV: &str = "LAMPAS_NO_UPDATE_NOTIFIER";
pub const STATE_ENV: &str = "LAMPAS_UPDATE_STATE";
const CHECK_INTERVAL_SECONDS: u64 = 24 * 60 * 60;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(2);
const READ_TIMEOUT: Duration = Duration::from_secs(2);

#[derive(Default, Serialize, Deserialize)]
struct State {
    #[serde(default)]
    last_checked: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    latest: Option<String>,
}

pub fn notification() -> Option<String> {
    if cfg!(debug_assertions) || disabled() {
        return None;
    }
    let path = state_path()?;
    let current = Version::parse(env!("CARGO_PKG_VERSION")).ok()?;
    let agent = ureq::AgentBuilder::new()
        .user_agent(&format!("lampas/{}", env!("CARGO_PKG_VERSION")))
        .timeout_connect(CONNECT_TIMEOUT)
        .timeout_read(READ_TIMEOUT)
        .build();
    check_and_notify(&path, unix_seconds(), &current, || {
        crate::fetch_latest_version(&agent).ok()
    })
}

fn check_and_notify(
    path: &Path,
    now: u64,
    current: &Version,
    fetch: impl FnOnce() -> Option<Version>,
) -> Option<String> {
    let state = load_state(path);
    if recently_checked(&state, now) {
        return None;
    }
    save_state(
        path,
        &State {
            last_checked: now,
            latest: state.latest,
        },
    )
    .ok()?;
    let latest = fetch()?;
    let _ = save_state(
        path,
        &State {
            last_checked: now,
            latest: Some(latest.to_string()),
        },
    );
    update_notice(current, &latest)
}

fn update_notice(current: &Version, latest: &Version) -> Option<String> {
    (latest > current).then(|| format!("update available {current} -> {latest}; run lampas update"))
}

fn recently_checked(state: &State, now: u64) -> bool {
    state.last_checked != 0
        && state.last_checked <= now
        && now - state.last_checked < CHECK_INTERVAL_SECONDS
}

fn unix_seconds() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

fn disabled() -> bool {
    environment_set(DISABLED_ENV)
        || [
            "CI",
            "CONTINUOUS_INTEGRATION",
            "BUILD_NUMBER",
            "RUN_ID",
            "GITHUB_ACTIONS",
            "GITLAB_CI",
            "CIRCLECI",
            "JENKINS_URL",
            "TF_BUILD",
            "TEAMCITY_VERSION",
        ]
        .into_iter()
        .any(environment_set)
}

fn environment_set(name: &str) -> bool {
    std::env::var_os(name).is_some_and(|value| !value.is_empty())
}

fn state_path() -> Option<PathBuf> {
    if let Some(value) = std::env::var_os(STATE_ENV).filter(|value| !value.is_empty()) {
        return Some(PathBuf::from(value));
    }
    #[cfg(windows)]
    {
        if let Some(value) = std::env::var_os("LOCALAPPDATA").filter(|value| !value.is_empty()) {
            let mut path = PathBuf::from(value);
            path.push("Lampas");
            path.push("update.toml");
            return Some(path);
        }
        if let Some(value) = std::env::var_os("USERPROFILE").filter(|value| !value.is_empty()) {
            let mut path = PathBuf::from(value);
            for part in ["AppData", "Local", "Lampas", "update.toml"] {
                path.push(part);
            }
            return Some(path);
        }
        None
    }
    #[cfg(not(windows))]
    {
        if let Some(value) = std::env::var_os("XDG_STATE_HOME").filter(|value| !value.is_empty()) {
            let mut path = PathBuf::from(value);
            path.push("lampas");
            path.push("update.toml");
            return Some(path);
        }
        if let Some(value) = std::env::var_os("HOME").filter(|value| !value.is_empty()) {
            let mut path = PathBuf::from(value);
            for part in [".local", "state", "lampas", "update.toml"] {
                path.push(part);
            }
            return Some(path);
        }
        None
    }
}

fn load_state(path: &Path) -> State {
    fs::read_to_string(path)
        .ok()
        .and_then(|text| toml::from_str(&text).ok())
        .unwrap_or_default()
}

fn save_state(path: &Path, state: &State) -> Result<(), ()> {
    let parent = path.parent().ok_or(())?;
    fs::create_dir_all(parent).map_err(|_| ())?;
    let text = toml::to_string(state).map_err(|_| ())?;
    let temporary = path.with_extension(format!("toml.{}.part", std::process::id()));
    fs::write(&temporary, text).map_err(|_| ())?;
    if fs::rename(&temporary, path).is_err() {
        let _ = fs::remove_file(path);
        if fs::rename(&temporary, path).is_err() {
            let _ = fs::remove_file(&temporary);
            return Err(());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "lampas-update-notify-{name}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        path
    }

    #[test]
    fn notice_is_emitted_only_for_newer_versions() {
        let current = Version::parse("0.2.0").unwrap();
        assert_eq!(
            update_notice(&current, &Version::parse("0.3.0").unwrap()).as_deref(),
            Some("update available 0.2.0 -> 0.3.0; run lampas update")
        );
        assert_eq!(
            update_notice(&current, &Version::parse("0.2.0").unwrap()),
            None
        );
        assert_eq!(
            update_notice(&current, &Version::parse("0.1.9").unwrap()),
            None
        );
    }

    #[test]
    fn check_runs_at_most_daily_and_persists_toml_state() {
        let root = scratch("cadence");
        let path = root.join("update.toml");
        let current = Version::parse("0.2.0").unwrap();
        let now = 100_000;
        let notice = check_and_notify(&path, now, &current, || {
            Some(Version::parse("0.3.0").unwrap())
        });
        assert!(notice.is_some());
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains(&format!("last_checked = {now}")));
        assert!(text.contains("latest = \"0.3.0\""));
        let again = check_and_notify(&path, now + 1, &current, || {
            panic!("recent state must suppress the network check")
        });
        assert_eq!(again, None);
        let next_day = now + CHECK_INTERVAL_SECONDS;
        let current_again = check_and_notify(&path, next_day, &current, || {
            Some(Version::parse("0.2.0").unwrap())
        });
        assert_eq!(current_again, None);
        assert_eq!(load_state(&path).last_checked, next_day);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn failed_check_records_attempt_and_clock_rollback_retries() {
        let root = scratch("failure");
        let path = root.join("update.toml");
        let current = Version::parse("0.2.0").unwrap();
        assert_eq!(check_and_notify(&path, 200_000, &current, || None), None);
        assert_eq!(load_state(&path).last_checked, 200_000);
        assert_eq!(
            check_and_notify(&path, 200_001, &current, || {
                panic!("failed check must still suppress retries for the day")
            }),
            None
        );
        assert_eq!(
            check_and_notify(&path, 150_000, &current, || {
                Some(Version::parse("0.4.0").unwrap())
            }),
            Some("update available 0.2.0 -> 0.4.0; run lampas update".to_owned())
        );
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn malformed_state_is_ignored() {
        let root = scratch("malformed");
        let path = root.join("update.toml");
        fs::write(&path, "last_checked = \"bad\"").unwrap();
        let state = load_state(&path);
        assert_eq!(state.last_checked, 0);
        assert_eq!(state.latest, None);
        let _ = fs::remove_dir_all(root);
    }
}
