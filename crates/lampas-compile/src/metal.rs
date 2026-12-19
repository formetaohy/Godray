use std::path::Path;

use crate::Error;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MetalOptions {
    pub language_version: Option<u32>,
    pub macros: Vec<(String, String)>,
}

pub fn compile_metallib(
    source: &str,
    source_path: Option<&Path>,
    options: &MetalOptions,
) -> Result<Vec<u8>, Error> {
    #[cfg(target_os = "macos")]
    {
        compile_macos(source, source_path, options)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (source, source_path, options);
        Err(Error::Unsupported(
            "Metal shader source compilation requires macOS with the Metal toolchain".to_owned(),
        ))
    }
}

impl MetalOptions {
    pub fn shader_compile_options(&self) -> lampas_shader::msl::CompileOptions {
        lampas_shader::msl::CompileOptions {
            language_version: self.language_version.map(|raw| {
                let major = raw >> 16;
                let minor = raw & 0xffff;
                major * 100 + minor * 10
            }),
            macros: self.macros.clone(),
        }
    }

    pub fn metal_version(&self) -> Option<(u32, u32)> {
        let raw = self.language_version?;
        Some((raw >> 16, raw & 0xffff))
    }
}

#[cfg(target_os = "macos")]
pub(crate) fn metal_arguments(
    options: &MetalOptions,
    source: &Path,
    output: &Path,
    include_dir: Option<&Path>,
) -> Vec<String> {
    let mut arguments = vec!["-sdk".to_owned(), "macosx".to_owned(), "metal".to_owned()];
    if let Some((major, minor)) = options.metal_version() {
        arguments.push(format!("-std=metal{major}.{minor}"));
    }
    for (name, value) in &options.macros {
        arguments.push(format!("-D{name}={value}"));
    }
    if let Some(directory) = include_dir {
        arguments.push("-I".to_owned());
        arguments.push(directory.display().to_string());
    }
    arguments.push("-c".to_owned());
    arguments.push(source.display().to_string());
    arguments.push("-o".to_owned());
    arguments.push(output.display().to_string());
    arguments
}

#[cfg(target_os = "macos")]
pub(crate) fn metallib_arguments(input: &Path, output: &Path) -> Vec<String> {
    vec![
        "-sdk".to_owned(),
        "macosx".to_owned(),
        "metallib".to_owned(),
        input.display().to_string(),
        "-o".to_owned(),
        output.display().to_string(),
    ]
}

#[cfg(target_os = "macos")]
fn compile_macos(
    source: &str,
    original_source: Option<&Path>,
    options: &MetalOptions,
) -> Result<Vec<u8>, Error> {
    let xcrun = crate::tool::find_tool("xcrun")
        .or_else(|| {
            let path = std::path::PathBuf::from("/usr/bin/xcrun");
            path.is_file().then_some(path)
        })
        .ok_or_else(|| {
            Error::CompilerMissing(
                "Metal shader compilation requires xcrun from the Xcode command line tools"
                    .to_owned(),
            )
        })?;
    let scratch = crate::tool::Scratch::new("metal")?;
    let metal_source = scratch.path().join("shader.metal");
    let air_path = scratch.path().join("shader.air");
    let library_path = scratch.path().join("shader.metallib");
    std::fs::write(&metal_source, source.as_bytes())?;
    let include_dir = original_source
        .and_then(Path::parent)
        .filter(|path| !path.as_os_str().is_empty());
    let compile = std::process::Command::new(&xcrun)
        .args(metal_arguments(
            options,
            &metal_source,
            &air_path,
            include_dir,
        ))
        .output()
        .map_err(|error| Error::Compile(format!("xcrun metal launch failed: {error}")))?;
    if !compile.status.success() {
        return Err(Error::Compile(format!(
            "Metal source compilation failed: {}{}",
            String::from_utf8_lossy(&compile.stdout),
            String::from_utf8_lossy(&compile.stderr)
        )));
    }
    let link = std::process::Command::new(&xcrun)
        .args(metallib_arguments(&air_path, &library_path))
        .output()
        .map_err(|error| Error::Compile(format!("xcrun metallib launch failed: {error}")))?;
    if !link.status.success() {
        return Err(Error::Compile(format!(
            "Metal library link failed: {}{}",
            String::from_utf8_lossy(&link.stdout),
            String::from_utf8_lossy(&link.stderr)
        )));
    }
    let bytes = std::fs::read(&library_path)?;
    if !bytes.starts_with(b"MTLB") {
        return Err(Error::Compile(
            "Metal compiler produced no metallib container".to_owned(),
        ));
    }
    Ok(bytes)
}
