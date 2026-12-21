use std::collections::BTreeSet;
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use flate2::read::GzDecoder;
use semver::Version;
use sha2::{Digest, Sha256};
use thiserror::Error;

mod notify;
pub use notify::notification;

const RELEASE_LATEST: &str = "https://github.com/formetaohy/Lampas/releases/latest";
const RELEASE_DOWNLOAD: &str = "https://github.com/formetaohy/Lampas/releases/download";

#[derive(Debug, Error)]
pub enum Error {
    #[error("io: {0}")]
    Io(#[from] io::Error),
    #[error("request {url} failed: {message}")]
    Http { url: String, message: String },
    #[error("latest release URL carries no tag")]
    MissingTag,
    #[error("release tag {0:?} is not a semantic version")]
    InvalidTag(String),
    #[error("{os}/{arch} has no release archive")]
    UnsupportedPlatform {
        os: &'static str,
        arch: &'static str,
    },
    #[error("executable has no parent directory")]
    MissingExecutableDirectory,
    #[error("installed directory is missing {0}")]
    MissingInstalledFile(PathBuf),
    #[error("{archive} is missing from SHA256SUMS")]
    MissingChecksum { archive: String },
    #[error("{archive} checksum mismatch: expected {expected}, got {actual}")]
    ChecksumMismatch {
        archive: String,
        expected: String,
        actual: String,
    },
    #[error("archive has no file {0}")]
    MissingArchiveEntry(String),
    #[error("archive repeats file {0}")]
    DuplicateArchiveEntry(String),
    #[error("archive carries unexpected entry {0}")]
    UnexpectedArchiveEntry(String),
}

struct Release {
    tag: String,
    version: Version,
}

pub struct UpdateReport {
    pub current: String,
    pub latest: String,
    pub updated: bool,
}

pub fn run() -> Result<UpdateReport, Error> {
    let current =
        Version::parse(env!("CARGO_PKG_VERSION")).expect("package version must be semantic");
    let platform = platform()?;
    let install_dir = executable_directory()?;
    for name in installed_files() {
        let path = install_dir.join(name);
        if !path.is_file() {
            return Err(Error::MissingInstalledFile(path));
        }
    }
    let files = installation_files();
    let agent = ureq::AgentBuilder::new()
        .user_agent(&format!("lampas/{}", env!("CARGO_PKG_VERSION")))
        .timeout_connect(Duration::from_secs(30))
        .timeout_read(Duration::from_secs(300))
        .build();
    let release = latest_release(&agent)?;
    if release.version <= current {
        return Ok(UpdateReport {
            current: current.to_string(),
            latest: release.version.to_string(),
            updated: false,
        });
    }
    let archive_name = format!("lampas-{}-{platform}.tar.gz", release.version);
    let base = format!("{RELEASE_DOWNLOAD}/{}", release.tag);
    let temporary = TempDirectory::create()?;
    let archive = temporary.path().join(&archive_name);
    download(&agent, &format!("{base}/{archive_name}"), &archive)?;
    let sums_path = temporary.path().join("SHA256SUMS");
    download(&agent, &format!("{base}/SHA256SUMS"), &sums_path)?;
    let sums = fs::read_to_string(&sums_path)?;
    verify_checksum(&sums, &archive_name, &archive)?;
    let staging = temporary.path().join("unpack");
    fs::create_dir(&staging)?;
    extract(&archive, &staging, &files)?;
    replace_installation(&install_dir, &staging, &files)?;
    Ok(UpdateReport {
        current: current.to_string(),
        latest: release.version.to_string(),
        updated: true,
    })
}

fn platform() -> Result<&'static str, Error> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("windows", "x86_64") => Ok("windows-x64"),
        ("macos", "aarch64") => Ok("macos-arm64"),
        ("linux", "x86_64") => Ok("linux-x64"),
        _ => Err(Error::UnsupportedPlatform {
            os: std::env::consts::OS,
            arch: std::env::consts::ARCH,
        }),
    }
}

fn installed_files() -> [String; 4] {
    [
        lampas_capture::library_file_name().to_owned(),
        lampas_direct3d::library_file_name().to_owned(),
        lampas_metal::library_file_name().to_owned(),
        format!("lampas{}", std::env::consts::EXE_SUFFIX),
    ]
}

fn installation_files() -> Vec<String> {
    let mut files = installed_files().to_vec();
    files.push("android/arm64-v8a/libVkLayer_LAMPAS_capture.so".to_owned());
    files.push("android/arm64-v8a/lampas-replay.apk".to_owned());
    files.push("android/x86_64/libVkLayer_LAMPAS_capture.so".to_owned());
    files.push("android/x86_64/lampas-replay.apk".to_owned());
    if cfg!(windows) {
        files.push("D3D12/D3D12Core.dll".to_owned());
        files.push("D3D12/d3d12SDKLayers.dll".to_owned());
    }
    files
}

fn executable_directory() -> Result<PathBuf, Error> {
    let executable = std::env::current_exe()?;
    executable
        .parent()
        .map(Path::to_path_buf)
        .ok_or(Error::MissingExecutableDirectory)
}

fn latest_release(agent: &ureq::Agent) -> Result<Release, Error> {
    let response = request(agent, RELEASE_LATEST)?;
    parse_release(response.get_url())
}

pub(crate) fn fetch_latest_version(agent: &ureq::Agent) -> Result<Version, Error> {
    Ok(latest_release(agent)?.version)
}

fn parse_release(url: &str) -> Result<Release, Error> {
    let (_, tail) = url.rsplit_once("/tag/").ok_or(Error::MissingTag)?;
    let tag = tail.split('/').next().ok_or(Error::MissingTag)?;
    if tag.is_empty() {
        return Err(Error::MissingTag);
    }
    let version = Version::parse(tag.strip_prefix('v').unwrap_or(tag))
        .map_err(|_| Error::InvalidTag(tag.to_owned()))?;
    Ok(Release {
        tag: tag.to_owned(),
        version,
    })
}

fn request(agent: &ureq::Agent, url: &str) -> Result<ureq::Response, Error> {
    agent.get(url).call().map_err(|error| Error::Http {
        url: url.to_owned(),
        message: error.to_string(),
    })
}

fn download(agent: &ureq::Agent, url: &str, destination: &Path) -> Result<(), Error> {
    let response = request(agent, url)?;
    let mut reader = response.into_reader();
    let mut file = File::create(destination)?;
    io::copy(&mut reader, &mut file)?;
    Ok(())
}

fn verify_checksum(sums: &str, archive: &str, path: &Path) -> Result<(), Error> {
    let expected = parse_checksum(sums, archive).ok_or_else(|| Error::MissingChecksum {
        archive: archive.to_owned(),
    })?;
    let actual = sha256_file(path)?;
    if expected != actual {
        return Err(Error::ChecksumMismatch {
            archive: archive.to_owned(),
            expected,
            actual,
        });
    }
    Ok(())
}

fn parse_checksum(sums: &str, archive: &str) -> Option<String> {
    sums.lines().find_map(|line| {
        let mut fields = line.split_whitespace();
        let hash = fields.next()?.to_ascii_lowercase();
        let name = fields.next()?.trim_start_matches('*');
        (name == archive && is_sha256(&hash)).then_some(hash)
    })
}

fn is_sha256(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn sha256_file(path: &Path) -> Result<String, Error> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(format!("{:x}", hasher.finalize()))
}

fn extract(archive_path: &Path, destination: &Path, expected: &[String]) -> Result<(), Error> {
    let archive_file = File::open(archive_path)?;
    let mut archive = tar::Archive::new(GzDecoder::new(archive_file));
    let mut found = BTreeSet::new();
    for entry in archive.entries()? {
        let mut entry = entry?;
        let path = entry.path()?;
        let name = path
            .to_str()
            .ok_or_else(|| Error::UnexpectedArchiveEntry(path.display().to_string()))?
            .trim_start_matches("./")
            .to_owned();
        if entry.header().entry_type().is_dir() {
            let prefix = format!("{}/", name.trim_end_matches('/'));
            if expected
                .iter()
                .any(|candidate| candidate.starts_with(&prefix))
            {
                continue;
            }
            return Err(Error::UnexpectedArchiveEntry(name));
        }
        if !expected.iter().any(|candidate| candidate == &name)
            || !entry.header().entry_type().is_file()
        {
            return Err(Error::UnexpectedArchiveEntry(name));
        }
        if !found.insert(name.clone()) {
            return Err(Error::DuplicateArchiveEntry(name));
        }
        if !entry.unpack_in(destination)? {
            return Err(Error::UnexpectedArchiveEntry(name));
        }
    }
    for name in expected {
        if !found.contains(name) {
            return Err(Error::MissingArchiveEntry(name.clone()));
        }
    }
    Ok(())
}

fn staged_key(name: &str) -> String {
    name.replace(['/', '\\'], "__")
}

fn staged_path(install_dir: &Path, name: &str) -> PathBuf {
    install_dir.join(format!(".{}.new", staged_key(name)))
}

fn backup_path(install_dir: &Path, name: &str) -> PathBuf {
    install_dir.join(format!("{}.old", staged_key(name)))
}

fn replace_installation(install_dir: &Path, staging: &Path, files: &[String]) -> Result<(), Error> {
    for name in files {
        remove_if_present(&backup_path(install_dir, name))?;
        remove_if_present(&staged_path(install_dir, name))?;
    }
    for name in files {
        if let Err(error) = fs::copy(staging.join(name), staged_path(install_dir, name)) {
            cleanup_staged(install_dir, files);
            return Err(error.into());
        }
    }
    let mut replaced: Vec<(String, bool)> = Vec::new();
    for name in files {
        let target = install_dir.join(name);
        let backup = backup_path(install_dir, name);
        let temporary = staged_path(install_dir, name);
        let moved = target.exists();
        if moved && let Err(error) = fs::rename(&target, &backup) {
            rollback(install_dir, &replaced);
            cleanup_staged(install_dir, files);
            return Err(error.into());
        }
        if let Some(parent) = target.parent()
            && let Err(error) = fs::create_dir_all(parent)
        {
            if moved {
                let _ = fs::rename(&backup, &target);
            }
            rollback(install_dir, &replaced);
            cleanup_staged(install_dir, files);
            return Err(error.into());
        }
        if let Err(error) = fs::rename(&temporary, &target) {
            if moved {
                let _ = fs::rename(&backup, &target);
            }
            rollback(install_dir, &replaced);
            cleanup_staged(install_dir, files);
            return Err(error.into());
        }
        replaced.push((name.clone(), moved));
    }
    for (name, moved) in replaced {
        if moved {
            let _ = fs::remove_file(backup_path(install_dir, &name));
        }
    }
    Ok(())
}

fn remove_if_present(path: &Path) -> Result<(), Error> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error.into()),
    }
}

fn rollback(install_dir: &Path, replaced: &[(String, bool)]) {
    for (name, moved) in replaced.iter().rev() {
        let target = install_dir.join(name);
        let _ = fs::remove_file(&target);
        if *moved {
            let _ = fs::rename(backup_path(install_dir, name), &target);
        }
    }
}

fn cleanup_staged(install_dir: &Path, files: &[String]) {
    for name in files {
        let _ = fs::remove_file(staged_path(install_dir, name));
    }
}

struct TempDirectory(PathBuf);

impl TempDirectory {
    fn create() -> Result<Self, Error> {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        let path =
            std::env::temp_dir().join(format!("lampas-update-{}-{stamp}", std::process::id()));
        fs::create_dir(&path)?;
        Ok(Self(path))
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDirectory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::Compression;
    use flate2::write::GzEncoder;

    fn write_archive(path: &Path, source: &Path, names: &[String]) {
        let file = File::create(path).unwrap();
        let encoder = GzEncoder::new(file, Compression::default());
        let mut builder = tar::Builder::new(encoder);
        for name in names {
            builder
                .append_path_with_name(source.join(name), name)
                .unwrap();
        }
        builder.into_inner().unwrap().finish().unwrap();
    }

    fn write_files(directory: &Path, names: &[String], content: &str) {
        fs::create_dir_all(directory).unwrap();
        for name in names {
            let path = directory.join(name);
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent).unwrap();
            }
            fs::write(path, content).unwrap();
        }
    }

    fn read_files(directory: &Path, names: &[String]) -> Vec<String> {
        names
            .iter()
            .map(|name| fs::read_to_string(directory.join(name)).unwrap())
            .collect()
    }

    #[test]
    fn release_url_parses_tag_and_version() {
        let release =
            parse_release("https://github.com/formetaohy/Lampas/releases/tag/v0.2.0").unwrap();
        assert_eq!(release.tag, "v0.2.0");
        assert_eq!(release.version, Version::new(0, 2, 0));
        assert!(matches!(
            parse_release("https://github.com/formetaohy/Lampas/releases"),
            Err(Error::MissingTag)
        ));
        assert!(matches!(
            parse_release("https://github.com/formetaohy/Lampas/releases/tag/next"),
            Err(Error::InvalidTag(tag)) if tag == "next"
        ));
    }

    #[test]
    fn checksum_lookup_handles_binary_markers_and_rejects_missing_entries() {
        let hash = "a".repeat(64);
        let sums = format!(
            "{hash} *lampas-0.2.0-linux-x64.tar.gz\n{}  other.tar.gz\n",
            "b".repeat(64)
        );
        assert_eq!(
            parse_checksum(&sums, "lampas-0.2.0-linux-x64.tar.gz"),
            Some(hash.clone())
        );
        assert_eq!(parse_checksum(&sums, "absent.tar.gz"), None);
        assert_eq!(
            parse_checksum("short  archive.tar.gz\n", "archive.tar.gz"),
            None
        );
    }

    #[test]
    fn checked_archive_extracts_and_replaces_installed_files() {
        let root = TempDirectory::create().unwrap();
        let names = installation_files();
        let source = root.path().join("source");
        let unpack = root.path().join("unpack");
        let install = root.path().join("install");
        fs::create_dir_all(&unpack).unwrap();
        write_files(&source, &names, "new");
        write_files(&install, &names, "old");
        let archive_name = "lampas-0.2.0-windows-x64.tar.gz".to_owned();
        let archive = root.path().join(&archive_name);
        write_archive(&archive, &source, &names);
        let sums = format!("{}  {archive_name}\n", sha256_file(&archive).unwrap());
        verify_checksum(&sums, &archive_name, &archive).unwrap();
        extract(&archive, &unpack, &names).unwrap();
        replace_installation(&install, &unpack, &names).unwrap();
        assert!(
            read_files(&install, &names)
                .iter()
                .all(|content| content == "new")
        );
        for name in &names {
            assert!(!staged_path(&install, name).exists());
            assert!(!backup_path(&install, name).exists());
        }
    }

    #[test]
    fn tampered_archive_and_bad_entries_fail_without_touching_installation() {
        let root = TempDirectory::create().unwrap();
        let names = installation_files();
        let source = root.path().join("source");
        let unpack = root.path().join("unpack");
        let install = root.path().join("install");
        fs::create_dir_all(&unpack).unwrap();
        write_files(&source, &names, "new");
        write_files(&install, &names, "old");
        let archive = root.path().join("archive.tar.gz");
        write_archive(&archive, &source, &names);
        let sums = format!("{}  archive.tar.gz\n", "0".repeat(64));
        assert!(matches!(
            verify_checksum(&sums, "archive.tar.gz", &archive),
            Err(Error::ChecksumMismatch { .. })
        ));
        let unexpected = root.path().join("unexpected");
        write_files(&unexpected, &names, "new");
        fs::write(unexpected.join("extra"), "extra").unwrap();
        let bad_archive = root.path().join("bad.tar.gz");
        let mut bad_names = names.to_vec();
        bad_names.push("extra".to_owned());
        write_archive(&bad_archive, &unexpected, &bad_names);
        assert!(matches!(
            extract(&bad_archive, &unpack, &names),
            Err(Error::UnexpectedArchiveEntry(name)) if name == "extra"
        ));
        let incomplete = root.path().join("incomplete");
        fs::create_dir_all(&incomplete).unwrap();
        let first = incomplete.join(&names[0]);
        if let Some(parent) = first.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::copy(source.join(&names[0]), first).unwrap();
        assert!(matches!(
            replace_installation(&install, &incomplete, &names),
            Err(Error::Io(_))
        ));
        assert!(
            read_files(&install, &names)
                .iter()
                .all(|content| content == "old")
        );
        for name in &names {
            assert!(!staged_path(&install, name).exists());
            assert!(!backup_path(&install, name).exists());
        }
    }
}
