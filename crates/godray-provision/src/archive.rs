use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Component as PathComponent, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use sha1::{Digest, Sha1};
use sha2::Sha256;
use zip::ZipArchive;
use zip::read::ZipFile;

use crate::Error;
use crate::spec::{Checksum, Layout, Spec};

static SEQUENCE: AtomicU64 = AtomicU64::new(0);

pub fn download(url: &str, destination: &Path) -> Result<(), Error> {
    let agent = ureq::AgentBuilder::new()
        .user_agent(&format!("godray/{}", env!("CARGO_PKG_VERSION")))
        .timeout_connect(Duration::from_secs(30))
        .timeout_read(Duration::from_secs(300))
        .build();
    let response = agent.get(url).call().map_err(|error| Error::Http {
        url: url.to_owned(),
        message: error.to_string(),
    })?;
    let mut reader = response.into_reader();
    let mut file = File::create(destination)?;
    io::copy(&mut reader, &mut file)?;
    Ok(())
}

pub fn verify(path: &Path, component: &'static str, spec: &Spec) -> Result<(), Error> {
    let actual_size = fs::metadata(path)?.len();
    if actual_size != spec.size {
        return Err(Error::Size {
            component,
            url: spec.url.to_owned(),
            expected: spec.size,
            actual: actual_size,
        });
    }
    let actual = match spec.checksum {
        Checksum::Sha1(_) => digest::<Sha1>(path)?,
        Checksum::Sha256(_) => digest::<Sha256>(path)?,
    };
    let expected = spec.checksum.expected();
    if !actual.eq_ignore_ascii_case(expected) {
        return Err(Error::Checksum {
            component,
            expected: expected.to_owned(),
            actual,
        });
    }
    Ok(())
}

fn digest<D: Digest>(path: &Path) -> Result<String, Error> {
    let mut file = File::open(path)?;
    let mut digest = D::new();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        digest.update(&buffer[..read]);
    }
    let bytes = digest.finalize();
    let mut encoded = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        use std::fmt::Write as _;
        write!(&mut encoded, "{byte:02x}").expect("writing to a string cannot fail");
    }
    Ok(encoded)
}

pub fn extract(archive_path: &Path, destination: &Path, layout: Layout) -> Result<(), Error> {
    let file = File::open(archive_path)?;
    let mut archive = ZipArchive::new(file)?;
    fs::create_dir_all(destination)?;
    match layout {
        Layout::StripRoot => extract_stripped(&mut archive, destination)?,
        Layout::Selected(selections) => extract_selected(&mut archive, destination, selections)?,
    }
    Ok(())
}

fn extract_stripped(archive: &mut ZipArchive<File>, destination: &Path) -> Result<(), Error> {
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index)?;
        let Some(path) = entry.enclosed_name() else {
            return Err(Error::InvalidArchiveEntry(entry.name()?.into_owned()));
        };
        let mut components = path.components();
        if !matches!(components.next(), Some(PathComponent::Normal(_))) {
            continue;
        }
        let relative: PathBuf = components.collect();
        if relative.as_os_str().is_empty() {
            continue;
        }
        extract_entry(&mut entry, destination, &relative)?;
    }
    Ok(())
}

fn extract_selected(
    archive: &mut ZipArchive<File>,
    destination: &Path,
    selections: &[crate::spec::Selection],
) -> Result<(), Error> {
    let mut found = vec![false; selections.len()];
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index)?;
        let name = entry.name()?.replace('\\', "/");
        let Some(selection_index) = selections
            .iter()
            .position(|selection| selection.source == name)
        else {
            continue;
        };
        if entry.is_dir() {
            continue;
        }
        if entry.enclosed_name().is_none() {
            return Err(Error::InvalidArchiveEntry(name));
        }
        if entry.is_symlink() {
            return Err(Error::UnsupportedSymlink(name));
        }
        extract_entry(
            &mut entry,
            destination,
            Path::new(selections[selection_index].target),
        )?;
        found[selection_index] = true;
    }
    for (selection, present) in selections.iter().zip(found) {
        if !present {
            return Err(Error::MissingArchiveEntry(selection.source.to_owned()));
        }
    }
    Ok(())
}

fn extract_entry(
    entry: &mut ZipFile<'_, File>,
    destination: &Path,
    relative: &Path,
) -> Result<(), Error> {
    let target = destination.join(relative);
    if entry.is_symlink() {
        return extract_symlink(entry, &target);
    }
    if entry.is_dir() {
        fs::create_dir_all(&target)?;
        return Ok(());
    }
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent)?;
    }
    let mode = entry.unix_mode();
    let mut output = File::create(&target)?;
    io::copy(entry, &mut output)?;
    output.flush()?;
    set_permissions(&target, mode)?;
    Ok(())
}

fn extract_symlink(entry: &mut ZipFile<'_, File>, target: &Path) -> Result<(), Error> {
    let mut contents = String::new();
    entry.read_to_string(&mut contents)?;
    let link = Path::new(&contents);
    if link.is_absolute()
        || link
            .components()
            .any(|component| !matches!(component, PathComponent::Normal(_) | PathComponent::CurDir))
    {
        return Err(Error::InvalidArchiveEntry(contents));
    }
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent)?;
    }
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(link, target)?;
        Ok(())
    }
    #[cfg(not(unix))]
    {
        let _ = link;
        Err(Error::UnsupportedSymlink(target.display().to_string()))
    }
}

#[cfg(unix)]
fn set_permissions(path: &Path, mode: Option<u32>) -> Result<(), Error> {
    use std::os::unix::fs::PermissionsExt;
    if let Some(mode) = mode {
        fs::set_permissions(path, fs::Permissions::from_mode(mode & 0o777))?;
    }
    Ok(())
}

#[cfg(not(unix))]
fn set_permissions(_path: &Path, _mode: Option<u32>) -> Result<(), Error> {
    Ok(())
}

pub fn replace_directory(source: &Path, target: &Path) -> Result<(), Error> {
    let parent = target
        .parent()
        .ok_or_else(|| Error::MissingInstallParent(target.to_path_buf()))?;
    fs::create_dir_all(parent)?;
    let name = target
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "component".to_owned());
    let backup = parent.join(format!(
        ".{name}.old-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    ));
    match fs::remove_dir_all(&backup) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    let replaced = target.exists();
    if replaced {
        fs::rename(target, &backup)?;
    }
    if let Err(error) = fs::rename(source, target) {
        if replaced {
            let _ = fs::rename(&backup, target);
        }
        return Err(error.into());
    }
    if replaced {
        let _ = fs::remove_dir_all(&backup);
    }
    Ok(())
}
