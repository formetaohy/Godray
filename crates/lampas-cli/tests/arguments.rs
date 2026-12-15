use clap::Parser;
use clap::error::ErrorKind;
use lampas_cli::Arguments;

fn accepted(argument: &[&str]) {
    match Arguments::try_parse_from(argument.iter().copied()) {
        Ok(_) => {}
        Err(error) => panic!("{argument:?} must parse: {error}"),
    }
}

fn rejected(argument: &[&str]) -> clap::Error {
    match Arguments::try_parse_from(argument.iter().copied()) {
        Err(error) => error,
        Ok(_) => panic!("{argument:?} must be rejected"),
    }
}

#[test]
fn accepts_each_command_with_key_option_combinations() {
    let cases: &[&[&str]] = &[
        &["lampas", "summary", "capture.lcap", "--frame", "2"],
        &[
            "lampas",
            "events",
            "capture.lcap",
            "--draws",
            "--limit",
            "5",
        ],
        &["lampas", "calls", "capture.lcap"],
        &["lampas", "draw", "capture.lcap", "12", "--frame", "1"],
        &[
            "lampas",
            "resources",
            "capture.lcap",
            "--kind",
            "image",
            "--used-by",
            "3",
        ],
        &["lampas", "usage", "capture.lcap", "4"],
        &[
            "lampas",
            "content",
            "capture.lcap",
            "--id",
            "2",
            "--stage",
            "start",
            "--out",
            "x.png",
        ],
        &[
            "lampas",
            "content",
            "capture.lcap",
            "--aspect",
            "planes",
            "--out",
            "x.raw",
        ],
        &[
            "lampas",
            "content",
            "capture.lcap",
            "--dir",
            "out_dir",
            "--slice",
            "1",
        ],
        &[
            "lampas",
            "screenshot",
            "capture.lcap",
            "--out",
            "x.png",
            "--force",
            "--frame",
            "2",
        ],
        &[
            "lampas",
            "replay",
            "capture.lcap",
            "--out",
            "x.exr",
            "--force",
            "--skip-compare",
            "--validate",
            "--event",
            "3",
            "--image",
            "4",
            "--frame",
            "2",
        ],
        &[
            "lampas",
            "replay",
            "capture.lcap",
            "--shader",
            "5=shader.spv",
            "--content",
            "7=content.raw",
        ],
        &[
            "lampas",
            "profile",
            "capture.lcap",
            "--validate",
            "--frame",
            "1",
        ],
        &[
            "lampas",
            "geometry",
            "capture.lcap",
            "9",
            "--validate",
            "--instance",
            "1",
            "--sub",
            "0",
            "--first",
            "2",
            "--count",
            "3",
            "--frame",
            "1",
        ],
        &[
            "lampas",
            "shader-trace",
            "capture.lcap",
            "8",
            "--stage",
            "fragment",
            "--pixel",
            "3",
            "4",
            "--records",
            "64",
            "--validate",
            "--frame",
            "2",
        ],
        &[
            "lampas",
            "shader-trace",
            "capture.lcap",
            "9",
            "--stage",
            "vertex",
            "--vertex",
            "1",
            "--instance",
            "2",
        ],
        &[
            "lampas",
            "shader-trace",
            "capture.lcap",
            "10",
            "--stage",
            "compute",
            "--invocation",
            "1",
            "2",
            "3",
        ],
        &[
            "lampas",
            "shader-trace",
            "capture.lcap",
            "11",
            "--stage",
            "geometry",
            "--primitive",
            "2",
            "--invocation-index",
            "1",
        ],
        &[
            "lampas",
            "shader-trace",
            "capture.lcap",
            "12",
            "--stage",
            "tessellation-control",
            "--primitive",
            "3",
            "--invocation-index",
            "0",
        ],
        &[
            "lampas",
            "shader-trace",
            "capture.lcap",
            "13",
            "--stage",
            "tessellation-evaluation",
            "--primitive",
            "4",
            "--tess-coord",
            "0.25",
            "0.5",
            "0.25",
        ],
        &[
            "lampas",
            "shader-trace",
            "capture.lcap",
            "14",
            "--stage",
            "mesh",
            "--invocation",
            "1",
            "2",
            "3",
        ],
        &[
            "lampas",
            "shader-trace",
            "capture.lcap",
            "15",
            "--stage",
            "task",
            "--invocation",
            "1",
            "2",
            "3",
        ],
        &[
            "lampas",
            "history",
            "capture.lcap",
            "--x",
            "1",
            "--y",
            "2",
            "--id",
            "3",
            "--aspect",
            "depth",
            "--mip",
            "1",
            "--layer",
            "2",
            "--events",
            "10",
            "--validate",
            "--frame",
            "1",
        ],
        &[
            "lampas",
            "shaders",
            "capture.lcap",
            "--dump",
            "spirv_dir",
            "--disassemble",
            "asm_dir",
            "--force",
        ],
        &["lampas", "pipelines", "capture.lcap"],
        &["lampas", "submissions", "capture.lcap", "--frame", "1"],
        &["lampas", "validate", "capture.lcap"],
        &["lampas", "timing", "capture.lcap", "--frame", "1"],
        &["lampas", "minimize", "capture.lcap", "--out", "small.lcap"],
        &[
            "lampas",
            "minimize",
            "capture.lcap",
            "--out",
            "small.lcap",
            "--property",
            "differs",
            "--frame",
            "2",
            "--max-output-bytes",
            "100",
            "--validate",
        ],
        &[
            "lampas",
            "minimize",
            "capture.lcap",
            "--out",
            "small.lcap",
            "--no-validate",
        ],
        &[
            "lampas",
            "diff",
            "left.lcap",
            "right.lcap",
            "--content",
            "--limit",
            "5",
            "--fail-on-difference",
            "--frame",
            "2",
        ],
        &["lampas", "layer", "path"],
        &["lampas", "layer", "manifest", "--output", "layer_dir"],
        &["lampas", "session"],
        &["lampas", "update"],
        &[
            "lampas",
            "capture",
            "program",
            "--flag",
            "-x",
            "--timeout",
            "5",
        ],
        &[
            "lampas",
            "capture",
            "--out",
            "capture.lcap",
            "--frames",
            "3..5",
            "--timeout",
            "30",
            "--exit-after-capture",
            "--max-output-bytes",
            "100",
            "--",
            "program",
            "-x",
        ],
        &[
            "lampas",
            "minimize",
            "capture.lcap",
            "--out",
            "small.lcap",
            "--oracle",
            "runner",
            "--flag",
            "{capture}",
        ],
    ];
    for case in cases {
        accepted(case);
    }
}

#[test]
fn rejects_missing_extra_invalid_and_conflicting_arguments() {
    let rejected_plain: &[&[&str]] = &[
        &["lampas"],
        &["lampas", "bogus"],
        &["lampas", "summary"],
        &["lampas", "draw", "capture.lcap"],
        &["lampas", "usage", "capture.lcap"],
        &["lampas", "geometry", "capture.lcap"],
        &["lampas", "screenshot", "capture.lcap"],
        &["lampas", "layer"],
        &["lampas", "layer", "manifest"],
        &["lampas", "capture"],
        &["lampas", "diff", "left.lcap"],
        &["lampas", "minimize", "capture.lcap"],
        &["lampas", "summary", "capture.lcap", "extra"],
        &["lampas", "validate", "capture.lcap", "extra"],
        &["lampas", "update", "extra"],
    ];
    for case in rejected_plain {
        rejected(case);
    }
    let invalid_numeric: &[&[&str]] = &[
        &["lampas", "draw", "capture.lcap", "not-a-number"],
        &["lampas", "events", "capture.lcap", "--limit", "many"],
        &["lampas", "content", "capture.lcap", "--mip", "many"],
    ];
    for case in invalid_numeric {
        assert_eq!(
            rejected(case).kind(),
            ErrorKind::ValueValidation,
            "{case:?}"
        );
    }
    let invalid_enum: &[&[&str]] = &[
        &["lampas", "content", "capture.lcap", "--stage", "middle"],
        &[
            "lampas",
            "minimize",
            "capture.lcap",
            "--out",
            "small.lcap",
            "--property",
            "sometimes",
        ],
        &["lampas", "history", "capture.lcap", "--aspect", "middle"],
        &[
            "lampas",
            "shader-trace",
            "capture.lcap",
            "1",
            "--stage",
            "middle",
        ],
    ];
    for case in invalid_enum {
        assert_eq!(rejected(case).kind(), ErrorKind::InvalidValue, "{case:?}");
    }
    let conflicts: &[&[&str]] = &[
        &[
            "lampas",
            "content",
            "capture.lcap",
            "--out",
            "x.png",
            "--dir",
            "out_dir",
        ],
        &[
            "lampas",
            "content",
            "capture.lcap",
            "--dir",
            "out_dir",
            "--mip",
            "1",
        ],
        &[
            "lampas",
            "content",
            "capture.lcap",
            "--dir",
            "out_dir",
            "--layer",
            "1",
        ],
        &[
            "lampas",
            "content",
            "capture.lcap",
            "--dir",
            "out_dir",
            "--sample",
            "1",
        ],
        &[
            "lampas",
            "minimize",
            "capture.lcap",
            "--out",
            "small.lcap",
            "--validate",
            "--no-validate",
        ],
    ];
    for case in conflicts {
        assert_eq!(
            rejected(case).kind(),
            ErrorKind::ArgumentConflict,
            "{case:?}"
        );
    }
}

#[test]
fn reports_help_and_version_as_display_errors() {
    assert_eq!(
        rejected(&["lampas", "--help"]).kind(),
        ErrorKind::DisplayHelp
    );
    assert_eq!(
        rejected(&["lampas", "summary", "--help"]).kind(),
        ErrorKind::DisplayHelp
    );
    assert_eq!(
        rejected(&["lampas", "--version"]).kind(),
        ErrorKind::DisplayVersion
    );
}
