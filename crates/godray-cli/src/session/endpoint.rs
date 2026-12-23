use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hasher};
use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub const SESSION_DIRECTORY_ENV: &str = "GODRAY_SESSION_DIR";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Endpoint {
    pub name: String,
    pub pid: u32,
    pub port: u16,
    pub token: String,
}

pub fn directory() -> PathBuf {
    if let Some(value) = std::env::var_os(SESSION_DIRECTORY_ENV)
        && !value.is_empty()
    {
        return PathBuf::from(value);
    }
    std::env::temp_dir().join("godray-session")
}

pub fn validate_name(name: &str) -> Result<(), String> {
    if name.is_empty() || name.len() > 64 {
        return Err("session name must be 1 to 64 characters".to_owned());
    }
    if !name
        .chars()
        .all(|character| character.is_ascii_alphanumeric() || matches!(character, '-' | '_'))
    {
        return Err(format!(
            "session name {name:?} may contain only ASCII letters, digits, '-' and '_'"
        ));
    }
    Ok(())
}

pub fn generate_token() -> String {
    let first = RandomState::new().build_hasher().finish();
    let second = RandomState::new().build_hasher().finish();
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos() as u64)
        .unwrap_or(0);
    let seed = nanos ^ ((std::process::id() as u64) << 32);
    format!("{:016x}{:016x}{:016x}", first, second, seed.rotate_left(17))
}

pub fn generate_name() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos() as u64)
        .unwrap_or(0);
    format!("session-{}-{}", std::process::id(), nanos & 0xffff_ffff)
}

pub fn path(directory: &Path, name: &str) -> PathBuf {
    directory.join(format!("{name}.toml"))
}

impl Endpoint {
    pub fn write(&self, directory: &Path) -> io::Result<()> {
        std::fs::create_dir_all(directory)?;
        let destination = path(directory, &self.name);
        let temporary = destination.with_extension("toml.part");
        let text = format!(
            "name = \"{}\"\npid = {}\nport = {}\ntoken = \"{}\"\n",
            self.name, self.pid, self.port, self.token
        );
        std::fs::write(&temporary, text)?;
        std::fs::rename(&temporary, &destination)
    }

    pub fn read(destination: &Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(destination)
            .map_err(|error| format!("cannot read {}: {error}", destination.display()))?;
        let mut name = None;
        let mut pid = None;
        let mut port = None;
        let mut token = None;
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            let Some((key, value)) = line.split_once('=') else {
                return Err(format!(
                    "{}: malformed endpoint line {line:?}",
                    destination.display()
                ));
            };
            let key = key.trim();
            let value = value.trim();
            match key {
                "name" | "token" => {
                    let value = value
                        .strip_prefix('"')
                        .and_then(|value| value.strip_suffix('"'))
                        .ok_or_else(|| {
                            format!("{}: {key} must be a quoted string", destination.display())
                        })?
                        .to_owned();
                    if key == "name" {
                        name = Some(value);
                    } else {
                        token = Some(value);
                    }
                }
                "pid" => {
                    pid = Some(value.parse::<u32>().map_err(|_| {
                        format!("{}: pid {value:?} is not a number", destination.display())
                    })?);
                }
                "port" => {
                    port = Some(value.parse::<u16>().map_err(|_| {
                        format!("{}: port {value:?} is not a number", destination.display())
                    })?);
                }
                _ => {}
            }
        }
        let name = name.ok_or_else(|| format!("{}: missing name", destination.display()))?;
        let pid = pid.ok_or_else(|| format!("{}: missing pid", destination.display()))?;
        let port = port.ok_or_else(|| format!("{}: missing port", destination.display()))?;
        let token = token.ok_or_else(|| format!("{}: missing token", destination.display()))?;
        Ok(Self {
            name,
            pid,
            port,
            token,
        })
    }

    pub fn load(directory: &Path, name: &str) -> Result<Self, String> {
        validate_name(name)?;
        Self::read(&path(directory, name))
    }

    pub fn remove(directory: &Path, name: &str) {
        let _ = std::fs::remove_file(path(directory, name));
    }
}
