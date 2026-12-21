#[cfg(windows)]
mod probes;
#[cfg(windows)]
mod support;

#[cfg(windows)]
fn main() -> std::process::ExitCode {
    probes::run()
}

#[cfg(not(windows))]
fn main() -> std::process::ExitCode {
    eprintln!("probe error: Windows only");
    std::process::ExitCode::FAILURE
}
