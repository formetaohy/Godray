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
        .user_agent(&format!("lampas/{}", env!("CARGO_PKG_VERSION")))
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::spec::{Checksum, Selection};

    fn scratch(name: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "lampas-provision-archive-{name}-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        path
    }

    fn write_zip(path: &Path, entries: &[(&str, &[u8])]) {
        let file = File::create(path).unwrap();
        let mut writer = zip::ZipWriter::new(file);
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        for (name, bytes) in entries {
            writer.start_file(*name, options).unwrap();
            writer.write_all(bytes).unwrap();
        }
        writer.finish().unwrap();
    }

    #[test]
    fn checksum_and_size_are_verified() {
        let root = scratch("checksum");
        let path = root.join("archive");
        fs::write(&path, b"abc").unwrap();
        let spec = Spec {
            version: "1",
            url: "https://example.invalid/archive",
            size: 3,
            checksum: Checksum::Sha1("a9993e364706816aba3e25717850c26c9cd0d89d"),
            layout: Layout::StripRoot,
        };
        verify(&path, "test", &spec).unwrap();
        let bad = Spec {
            checksum: Checksum::Sha1("0000000000000000000000000000000000000000"),
            ..spec
        };
        assert!(matches!(
            verify(&path, "test", &bad),
            Err(Error::Checksum { .. })
        ));
        let wrong_size = Spec { size: 4, ..spec };
        assert!(matches!(
            verify(&path, "test", &wrong_size),
            Err(Error::Size { .. })
        ));
        let sha256 = Spec {
            checksum: Checksum::Sha256(
                "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
            ),
            ..spec
        };
        verify(&path, "test", &sha256).unwrap();
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn stripped_zip_extracts_without_its_root_directory() {
        let root = scratch("strip");
        let archive = root.join("archive.zip");
        write_zip(
            &archive,
            &[("image/bin/tool", b"binary"), ("image/README", b"text")],
        );
        let destination = root.join("out");
        extract(&archive, &destination, Layout::StripRoot).unwrap();
        assert_eq!(fs::read(destination.join("bin/tool")).unwrap(), b"binary");
        assert_eq!(fs::read(destination.join("README")).unwrap(), b"text");
        assert!(!destination.join("image").exists());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn selected_entries_are_extracted_and_required() {
        let root = scratch("selected");
        let archive = root.join("archive.zip");
        write_zip(
            &archive,
            &[
                ("build/native/bin/x64/D3D12Core.dll", b"core"),
                ("build/native/bin/x64/ignored.txt", b"ignored"),
            ],
        );
        static SELECTIONS: [Selection; 1] = [Selection {
            source: "build/native/bin/x64/D3D12Core.dll",
            target: "D3D12Core.dll",
        }];
        static MISSING: [Selection; 1] = [Selection {
            source: "build/native/bin/x64/missing.dll",
            target: "missing.dll",
        }];
        let destination = root.join("out");
        extract(&archive, &destination, Layout::Selected(&SELECTIONS)).unwrap();
        assert_eq!(
            fs::read(destination.join("D3D12Core.dll")).unwrap(),
            b"core"
        );
        assert!(!destination.join("ignored.txt").exists());
        assert!(matches!(
            extract(&archive, &root.join("missing"), Layout::Selected(&MISSING),),
            Err(Error::MissingArchiveEntry(_))
        ));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn directory_replacement_swaps_content_and_removes_backups() {
        let root = scratch("replace");
        let source = root.join("staging");
        let target = root.join("component");
        fs::create_dir_all(&source).unwrap();
        fs::create_dir_all(&target).unwrap();
        fs::write(source.join("new"), b"new").unwrap();
        fs::write(target.join("old"), b"old").unwrap();
        replace_directory(&source, &target).unwrap();
        assert!(target.join("new").is_file());
        assert!(!target.join("old").exists());
        assert!(!source.exists());
        let leftovers = fs::read_dir(&root)
            .unwrap()
            .filter_map(Result::ok)
            .filter(|entry| entry.file_name().to_string_lossy().contains(".old-"))
            .count();
        assert_eq!(leftovers, 0);
        let _ = fs::remove_dir_all(root);
    }
}
