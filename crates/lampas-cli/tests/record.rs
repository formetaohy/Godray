use lampas_cli::Error;
use lampas_cli::record::{RecordArgs, run};

fn empty_program_args(frames: &str) -> RecordArgs {
    RecordArgs {
        out: None,
        frames: frames.to_owned(),
        timeout: None,
        exit_after_capture: false,
        max_output_bytes: None,
        program: Vec::new(),
    }
}

#[test]
fn record_without_program_fails_before_frame_validation() {
    for frames in ["1", "not-a-frame"] {
        let error = match run(empty_program_args(frames)) {
            Err(error) => error,
            Ok(_) => panic!("record without program must fail"),
        };
        assert!(matches!(error, Error::MissingProgram));
        assert_eq!(error.exit_code(), 1);
    }
}
