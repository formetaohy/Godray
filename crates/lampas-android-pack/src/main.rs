use std::env;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use apk::prelude::*;
use apk::sign::{Signer, SigningIdentity, verify};
use clap::Parser;

const MANIFEST: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<manifest xmlns:android="http://schemas.android.com/apk/res/android" package="dev.lampas.replay">
    <uses-sdk android:minSdkVersion="26" android:targetSdkVersion="34" />
    <application android:hasCode="false" android:allowBackup="false" android:extractNativeLibs="true">
        <activity
            android:name="android.app.NativeActivity"
            android:exported="true"
            android:theme="@android:style/Theme.Translucent.NoTitleBar"
            android:configChanges="orientation|keyboardHidden|keyboard|screenSize|smallestScreenSize|screenLayout|uiMode|density">
            <meta-data android:name="android.app.lib_name" android:value="lampas_replay" />
        </activity>
    </application>
</manifest>
"#;

#[derive(Parser)]
struct Arguments {
    #[arg(long, default_value = "dist/android")]
    output: PathBuf,
    #[arg(long)]
    ndk: Option<PathBuf>,
}

struct Target {
    abi: Abi,
    abi_dir: &'static str,
    triple: &'static str,
    clang_prefix: &'static str,
}

const TARGETS: [Target; 2] = [
    Target {
        abi: Abi::Arm64V8a,
        abi_dir: "arm64-v8a",
        triple: "aarch64-linux-android",
        clang_prefix: "aarch64-linux-android",
    },
    Target {
        abi: Abi::X86_64,
        abi_dir: "x86_64",
        triple: "x86_64-linux-android",
        clang_prefix: "x86_64-linux-android",
    },
];

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let arguments = Arguments::parse();
    let repo = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("packager lives inside the workspace")
        .to_path_buf();
    let output = if arguments.output.is_absolute() {
        arguments.output.clone()
    } else {
        env::current_dir()?.join(&arguments.output)
    };
    let ndk = resolve_ndk(arguments.ndk.as_deref())?;
    let prebuilt = find_prebuilt(&ndk)?;
    let clang_suffix = if cfg!(target_os = "windows") {
        ".cmd"
    } else {
        ""
    };
    let ar_suffix = if cfg!(target_os = "windows") {
        ".exe"
    } else {
        ""
    };
    let ar = prebuilt.join(format!("llvm-ar{ar_suffix}"));
    if !ar.is_file() {
        return Err(format!("missing NDK archiver {}", ar.display()).into());
    }
    let cargo = env::var_os("CARGO")
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| OsString::from("cargo"));
    for target in &TARGETS {
        let clang = prebuilt.join(format!(
            "{}{}-clang{}",
            target.clang_prefix, 26, clang_suffix
        ));
        if !clang.is_file() {
            return Err(format!("missing NDK compiler {}", clang.display()).into());
        }
        build_target(&repo, &cargo, &ndk, &clang, &ar, target.triple)?;
        let release = repo.join("target").join(target.triple).join("release");
        let layer = release.join("liblampas_capture.so");
        let native = release.join("liblampas_replay.so");
        let abi_output = output.join(target.abi_dir);
        fs::create_dir_all(&abi_output)?;
        fs::copy(&layer, abi_output.join("libVkLayer_LAMPAS_capture.so"))?;
        package_apk(&native, target.abi, &abi_output.join("lampas-replay.apk"))?;
        println!(
            "packaged {}",
            abi_output.join("lampas-replay.apk").display()
        );
    }
    Ok(())
}

fn resolve_ndk(explicit: Option<&Path>) -> Result<PathBuf, Box<dyn std::error::Error>> {
    if let Some(path) = explicit {
        return require_ndk(path);
    }
    if let Some(root) = lampas_environment::directory() {
        let configuration = lampas_environment::Configuration::load(&root)?;
        if let Some(entry) = configuration.ndk
            && entry.path.is_dir()
        {
            return require_ndk(&entry.path);
        }
    }
    for key in ["ANDROID_NDK_HOME", "ANDROID_NDK_ROOT"] {
        if let Some(value) = env::var_os(key).filter(|value| !value.is_empty()) {
            return require_ndk(Path::new(&value));
        }
    }
    if let Some(root) = lampas_environment::directory() {
        let managed = lampas_environment::component_path(&root, lampas_environment::Component::Ndk);
        if managed.is_dir() {
            return require_ndk(&managed);
        }
    }
    for key in ["ANDROID_HOME", "ANDROID_SDK_ROOT"] {
        if let Some(value) = env::var_os(key).filter(|value| !value.is_empty()) {
            let root = Path::new(&value).join("ndk");
            if root.is_dir() {
                let mut versions = fs::read_dir(&root)?
                    .filter_map(|entry| entry.ok().map(|entry| entry.path()))
                    .filter(|path| path.is_dir())
                    .collect::<Vec<_>>();
                versions.sort_by_key(|path| version_key(path));
                if let Some(path) = versions.last() {
                    return require_ndk(path);
                }
            }
        }
    }
    let root = lampas_environment::required_directory()?;
    let outcome =
        lampas_provision::initialize_component(&root, lampas_environment::Component::Ndk)?;
    require_ndk(&outcome.path)
}

fn require_ndk(path: &Path) -> Result<PathBuf, Box<dyn std::error::Error>> {
    if path.is_dir() {
        Ok(path.to_path_buf())
    } else {
        Err(format!("Android NDK {} does not exist", path.display()).into())
    }
}

fn version_key(path: &Path) -> Vec<u64> {
    path.file_name()
        .and_then(|name| name.to_str())
        .map(|name| {
            name.split('.')
                .filter_map(|part| part.parse::<u64>().ok())
                .collect()
        })
        .unwrap_or_default()
}

fn find_prebuilt(ndk: &Path) -> Result<PathBuf, Box<dyn std::error::Error>> {
    let root = ndk.join("toolchains").join("llvm").join("prebuilt");
    let prefix = if cfg!(target_os = "windows") {
        "windows"
    } else if cfg!(target_os = "macos") {
        "darwin"
    } else {
        "linux"
    };
    let entries = fs::read_dir(&root)?;
    let mut matches = entries
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| {
            path.is_dir()
                && path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| name.starts_with(prefix))
        })
        .collect::<Vec<_>>();
    matches.sort();
    matches
        .pop()
        .map(|prebuilt| prebuilt.join("bin"))
        .ok_or_else(|| format!("no NDK LLVM toolchain found under {}", root.display()).into())
}

fn build_target(
    repo: &Path,
    cargo: &OsString,
    ndk: &Path,
    clang: &Path,
    ar: &Path,
    triple: &str,
) -> Result<(), Box<dyn std::error::Error>> {
    let upper = triple.replace('-', "_").to_ascii_uppercase();
    let lower = triple.replace('-', "_");
    let status = Command::new(cargo)
        .current_dir(repo)
        .arg("build")
        .arg("--locked")
        .arg("--release")
        .arg("--target")
        .arg(triple)
        .arg("-p")
        .arg("lampas-capture")
        .arg("-p")
        .arg("lampas-android")
        .env(format!("CARGO_TARGET_{upper}_LINKER"), clang)
        .env(format!("CC_{lower}"), clang)
        .env(format!("AR_{lower}"), ar)
        .env("ANDROID_NDK_HOME", ndk)
        .status()?;
    if !status.success() {
        return Err(format!("cargo build for {triple} failed with {status}").into());
    }
    Ok(())
}

fn package_apk(native: &Path, abi: Abi, output: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let manifest = Manifest::parse(MANIFEST)?;
    let mut builder = ApkBuilder::new(manifest);
    builder
        .label("Lampas Replay")
        .version(VersionCode::try_new(1)?, env!("CARGO_PKG_VERSION"))
        .min_sdk(ApiLevel::try_new(26)?)
        .target_sdk(ApiLevel::try_new(34)?)
        .debuggable(false)
        .native_policy(NativePolicy {
            page_size: PageSize::FourKiB,
            storage: LibraryStorage::Extracted,
            ..NativePolicy::default()
        })
        .native_library(abi, native)?
        .sign_with(Signer::new(signing_identity()?));
    builder.write(output)?;
    verify(output)?;
    Ok(())
}

fn signing_identity() -> Result<SigningIdentity, Box<dyn std::error::Error>> {
    let certified = rcgen::generate_simple_self_signed(vec!["Lampas Replay".to_owned()])?;
    let pem = format!(
        "{}\n{}",
        certified.signing_key.serialize_pem(),
        certified.cert.pem()
    );
    Ok(SigningIdentity::from_pem(&pem)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manifest_and_signing_identity_parse() {
        let manifest = Manifest::parse(MANIFEST).unwrap();
        assert_eq!(manifest.package(), Some("dev.lampas.replay"));
        assert_eq!(manifest.min_sdk().api_level().unwrap().get(), 26);
        assert_eq!(manifest.effective_target_sdk().unwrap().get(), 34);
        assert!(!manifest.has_code());
        assert!(signing_identity().is_ok());
    }
}
