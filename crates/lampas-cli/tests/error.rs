use std::path::PathBuf;

use lampas_cli::Error;

#[test]
fn exit_codes_classify_replay_divergence_as_three_and_other_errors_as_one() {
    let divergent = [
        Error::ReplayMismatch {
            differing: 1,
            total: 2,
        },
        Error::ReplayUnreadable { bytes: 1 },
        Error::ReplayUnproven {
            spans: 1,
            resources: 1,
        },
        Error::ReplayUncovered {
            resources: 1,
            bytes: 2,
        },
        Error::ReplayUncaptured { resources: 1 },
        Error::ReplayUnverified { bytes: 1 },
        Error::ReplayNoBytes,
        Error::QueryMismatch { count: 1 },
        Error::CapturesDiffer,
    ];
    for error in divergent {
        assert_eq!(error.exit_code(), 3, "{error} must exit with code 3");
    }
    let failures = [
        Error::MissingProgram,
        Error::MissingDestination,
        Error::DestinationExists {
            path: PathBuf::from("capture.lcap"),
        },
        Error::NoFrames {
            path: PathBuf::from("capture.lcap"),
        },
        Error::MissingEvent {
            path: PathBuf::from("capture.lcap"),
            event: 5,
        },
        Error::MissingResource {
            path: PathBuf::from("capture.lcap"),
            resource: 8,
        },
        Error::ReplayValidation { count: 2 },
        Error::Direct3DUnsupported { command: "calls" },
        Error::Spawn {
            program: "program".to_owned(),
            source: std::io::Error::other("boom"),
        },
        Error::Minimize(lampas_minimize::Error::NoFrame),
        Error::ShaderTraceRecords { max: 1 },
        Error::ShaderTraceSelection("missing"),
        Error::MessageLimit { max: 1 },
        Error::MessageStage("object"),
    ];
    for error in failures {
        assert_eq!(error.exit_code(), 1, "{error} must exit with code 1");
    }
}
