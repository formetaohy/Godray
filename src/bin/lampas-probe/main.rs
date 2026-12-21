#[cfg(windows)]
mod probes;
#[cfg(windows)]
#[path = "../shared/shader.rs"]
mod shader;
#[cfg(windows)]
#[path = "../shared/spirv.rs"]
mod spirv;
#[cfg(windows)]
mod support;
#[cfg(windows)]
#[path = "../shared/vk_raw.rs"]
mod vk_raw;

#[cfg(windows)]
fn main() -> std::process::ExitCode {
    probes::run()
}

#[cfg(not(windows))]
fn main() -> std::process::ExitCode {
    eprintln!("probe error: Windows only");
    std::process::ExitCode::FAILURE
}
