use lampas_cli::Error;
use lampas_cli::capture::{CaptureArgs, run};

fn empty_program_args(frames: &str) -> CaptureArgs {
    CaptureArgs {
        out: None,
        frames: frames.to_owned(),
        timeout: None,
        exit_after_capture: false,
        max_output_bytes: None,
        program: Vec::new(),
    }
}

#[test]
fn capture_without_program_fails_before_frame_validation() {
    for frames in ["1", "not-a-frame"] {
        let error = match run(empty_program_args(frames)) {
            Err(error) => error,
            Ok(_) => panic!("capture without program must fail"),
        };
        assert!(matches!(error, Error::MissingProgram));
        assert_eq!(error.exit_code(), 1);
    }
}
