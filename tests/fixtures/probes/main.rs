#[cfg(windows)]
mod d3d12_support;
#[cfg(windows)]
mod scenarios;
#[cfg(windows)]
mod shader;
#[cfg(windows)]
mod spirv;
#[cfg(windows)]
mod support;
#[cfg(windows)]
mod vk_raw;
#[cfg(windows)]
mod vk_support;

#[cfg(windows)]
fn main() -> std::process::ExitCode {
    scenarios::run()
}

#[cfg(not(windows))]
fn main() -> std::process::ExitCode {
    eprintln!("probe error: Windows only");
    std::process::ExitCode::FAILURE
}
