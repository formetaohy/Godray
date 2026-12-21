#[cfg(windows)]
mod probe;
#[cfg(windows)]
#[path = "../shared/shader.rs"]
mod shader;

#[cfg(windows)]
fn main() -> std::process::ExitCode {
    probe::main()
}

#[cfg(not(windows))]
fn main() -> std::process::ExitCode {
    eprintln!("probe error: Windows only");
    std::process::ExitCode::FAILURE
}
