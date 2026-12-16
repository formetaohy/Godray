fn main() {
    let executed = std::thread::Builder::new()
        .name("lampas".to_owned())
        .stack_size(16 << 20)
        .spawn(lampas_cli::run)
        .expect("lampas command thread must start")
        .join()
        .expect("lampas command thread must not panic");
    if let Err(error) = executed {
        eprintln!("error {error}");
        std::process::exit(error.exit_code());
    }
}
