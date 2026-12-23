use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn find_fxc() -> Option<PathBuf> {
    if let Some(path) = env::var_os("GODRAY_FXC") {
        let path = PathBuf::from(path);
        if path.is_file() {
            return Some(path);
        }
    }
    if let Some(paths) = env::var_os("PATH") {
        for directory in env::split_paths(&paths) {
            let candidate = directory.join("fxc.exe");
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    let kits = env::var_os("WindowsSdkDir")
        .map(PathBuf::from)
        .or_else(|| {
            env::var_os("ProgramFiles(x86)")
                .map(PathBuf::from)
                .map(|path| path.join("Windows Kits").join("10"))
        })?;
    let mut versions = fs::read_dir(kits.join("bin"))
        .ok()?
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path())
        .collect::<Vec<_>>();
    versions.sort();
    for version in versions.into_iter().rev() {
        let candidate = version.join("x64").join("fxc.exe");
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

fn compile(
    fxc: &Path,
    shaders: &Path,
    out: &Path,
    source: &str,
    profile: &str,
    output: &str,
    array: bool,
) {
    let mut command = Command::new(fxc);
    command
        .arg("/nologo")
        .arg("/WX")
        .arg("/T")
        .arg(profile)
        .arg("/E")
        .arg("main")
        .arg("/I")
        .arg(shaders);
    if array {
        command.arg("/DARRAY_MS=1");
    }
    command
        .arg("/Fo")
        .arg(out.join(output))
        .arg(shaders.join(source));
    let result = command
        .output()
        .unwrap_or_else(|error| panic!("failed to launch fxc {:?}: {error}", command));
    if !result.status.success() {
        let stdout = String::from_utf8_lossy(&result.stdout);
        let stderr = String::from_utf8_lossy(&result.stderr);
        panic!("fxc failed for {source} ({profile}):\n{stdout}\n{stderr}");
    }
}

fn main() {
    let shaders =
        PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("manifest dir")).join("shaders");
    println!("cargo:rerun-if-changed={}", shaders.display());
    if let Ok(entries) = fs::read_dir(&shaders) {
        for entry in entries.flatten() {
            println!("cargo:rerun-if-changed={}", entry.path().display());
        }
    }
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let fxc = find_fxc().expect("Windows SDK fxc.exe is required to build godray-direct3d shaders");
    let out = PathBuf::from(env::var("OUT_DIR").expect("out dir"));
    let shaders = &shaders;
    let out = &out;
    let fxc = fxc.as_path();
    compile(
        fxc,
        shaders,
        out,
        "fullscreen.vs.hlsl",
        "vs_5_0",
        "fullscreen.dxbc",
        false,
    );
    for (source, base, profile) in [
        ("extract_color_f4.cs.hlsl", "extract_color_f4", "cs_5_0"),
        ("extract_color_u32.cs.hlsl", "extract_color_u32", "cs_5_0"),
        ("extract_color_i32.cs.hlsl", "extract_color_i32", "cs_5_0"),
        ("extract_depth.cs.hlsl", "extract_depth", "cs_5_0"),
        ("extract_stencil.cs.hlsl", "extract_stencil", "cs_5_0"),
    ] {
        compile(
            fxc,
            shaders,
            out,
            source,
            profile,
            &format!("{base}.dxbc"),
            false,
        );
        compile(
            fxc,
            shaders,
            out,
            source,
            profile,
            &format!("{base}_array.dxbc"),
            true,
        );
    }
    for (source, base) in [
        ("restore_color_f4.ps.hlsl", "restore_color_f4"),
        ("restore_color_u32.ps.hlsl", "restore_color_u32"),
        ("restore_color_i32.ps.hlsl", "restore_color_i32"),
        ("restore_depth.ps.hlsl", "restore_depth"),
        ("restore_stencil.ps.hlsl", "restore_stencil"),
    ] {
        compile(
            fxc,
            shaders,
            out,
            source,
            "ps_5_0",
            &format!("{base}.dxbc"),
            false,
        );
    }
}
