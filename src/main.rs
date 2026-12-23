fn main() {
    let executed = std::thread::Builder::new()
        .name("godray".to_owned())
        .stack_size(16 << 20)
        .spawn(godray_cli::run)
        .expect("godray command thread must start")
        .join()
        .expect("godray command thread must not panic");
    if let Err(error) = executed {
        eprintln!("error {error}");
        std::process::exit(error.exit_code());
    }
}
