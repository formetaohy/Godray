use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use lampas_environment::{Component, Configuration, Entry};
use lampas_provision::NDK_VERSION;

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "lampas-init-cli-{name}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let _ = std::fs::remove_dir_all(&path);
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

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

fn run(root: &Path, arguments: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_lampas"))
        .args(arguments)
        .env("LAMPAS_ENV_DIR", root)
        .output()
        .unwrap()
}

fn write_file(path: &Path, bytes: &[u8]) {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).unwrap();
    }
    std::fs::write(path, bytes).unwrap();
}

fn fake_ndk(root: &Path) -> PathBuf {
    let ndk = root.join("system-ndk");
    let prefix = if cfg!(windows) {
        "windows"
    } else if cfg!(target_os = "macos") {
        "darwin"
    } else {
        "linux"
    };
    let bin = ndk
        .join("toolchains/llvm/prebuilt")
        .join(format!("{prefix}-x86_64"))
        .join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let clang_suffix = if cfg!(windows) { ".cmd" } else { "" };
    let ar_suffix = if cfg!(windows) { ".exe" } else { "" };
    write_file(&bin.join(format!("llvm-ar{ar_suffix}")), b"ar");
    for triple in ["aarch64-linux-android", "x86_64-linux-android"] {
        write_file(
            &bin.join(format!("{triple}26-clang{clang_suffix}")),
            b"clang",
        );
    }
    write_file(
        &ndk.join("source.properties"),
        format!("Pkg.Revision = {NDK_VERSION}\n").as_bytes(),
    );
    ndk
}

fn complete_configuration(root: &Path) -> Configuration {
    let adb = root.join("system").join("adb");
    write_file(&adb, b"adb");
    let ndk = fake_ndk(root);
    let mut configuration = Configuration::default();
    configuration.set(
        Component::Adb,
        Entry {
            path: adb,
            version: None,
        },
    );
    configuration.set(
        Component::Ndk,
        Entry {
            path: ndk,
            version: Some(NDK_VERSION.to_owned()),
        },
    );
    if cfg!(windows) {
        let d3d12 = root.join("system").join("D3D12Core.dll");
        write_file(&d3d12, b"core");
        configuration.set(
            Component::D3d12,
            Entry {
                path: d3d12,
                version: None,
            },
        );
        let dxc = root.join("system").join("dxcompiler.dll");
        write_file(&dxc, b"compiler");
        configuration.set(
            Component::Dxc,
            Entry {
                path: dxc,
                version: None,
            },
        );
    }
    configuration.save(root).unwrap();
    configuration
}

#[test]
fn init_reports_current_configuration_without_downloading() {
    let directory = TempDir::new("current");
    let root = directory.path();
    let configuration = complete_configuration(root);
    let output = run(root, &["init"]);
    assert!(output.status.success(), "{}", text(&output.stderr));
    let stdout = text(&output.stdout);
    assert!(
        stdout.starts_with(&format!("env {}\n", root.display())),
        "{stdout}"
    );
    for component in lampas_provision::supported_components() {
        let entry = configuration
            .entry(component)
            .expect("fixture configures every component");
        assert!(
            stdout.contains(&format!(
                "{} current {}\n",
                component.name(),
                entry.path.display()
            )),
            "{stdout}"
        );
    }
    assert!(!stdout.contains("download"), "{stdout}");
}

#[test]
fn init_selects_components_and_repairs_missing_configuration() {
    let directory = TempDir::new("repair");
    let root = directory.path();
    complete_configuration(root);
    let managed = lampas_environment::component_path(root, Component::Adb);
    write_file(&managed, b"adb");
    let mut configuration = Configuration::load(root).unwrap();
    configuration.adb = Some(Entry {
        path: root.join("missing").join("adb"),
        version: None,
    });
    configuration.save(root).unwrap();
    let output = run(root, &["init", "--component", "adb"]);
    assert!(output.status.success(), "{}", text(&output.stderr));
    let stdout = text(&output.stdout);
    assert_eq!(
        stdout,
        format!(
            "env {}\nadb configured {}\n",
            root.display(),
            managed.display()
        )
    );
    let configuration = Configuration::load(root).unwrap();
    assert_eq!(
        configuration.adb.as_ref().map(|entry| &entry.path),
        Some(&managed)
    );
}
