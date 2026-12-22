#![cfg(target_os = "windows")]

mod support;

use std::fs;

struct CapabilityCase {
    mode: &'static str,
    features: &'static [&'static str],
    components: &'static [&'static str],
    output: Option<u32>,
    risk: Option<&'static str>,
    trace: bool,
}

const CAPABILITY_CASES: &[CapabilityCase] = &[
    CapabilityCase {
        mode: "extensions",
        features: &["SplitBarrierEXT", "ConstantDataKHR"],
        components: &[],
        output: None,
        risk: None,
        trace: false,
    },
    CapabilityCase {
        mode: "spirv-types",
        features: &[
            "BFloat16TypeKHR",
            "Float8EXT",
            "Float4EXT",
            "Float6EXT",
            "Float8UnsignedE8M0EXT",
            "MXInt8EXT",
            "BitcastExtractEXT",
            "ReplicatedCompositesEXT",
            "FMAKHR",
            "Shader64BitIndexingEXT",
            "RawAccessChainsNV",
        ],
        components: &[
            "bfloat16",
            "float8_e4m3",
            "float8_e5m2",
            "float6_e2m3",
            "float6_e3m2",
            "float4_e2m1",
            "float8_e8m0",
            "mxint8",
        ],
        output: None,
        risk: None,
        trace: false,
    },
    CapabilityCase {
        mode: "cooperative",
        features: &[
            "CooperativeMatrixKHR",
            "CooperativeMatrixReductionsEXT",
            "CooperativeMatrixConversionsEXT",
            "CooperativeMatrixPerElementOperationsEXT",
            "CooperativeMatrixGetCoordinateEXT",
            "CooperativeMatrixTensorAddressingNV",
            "CooperativeMatrixBlockLoadsNV",
            "TensorAddressingNV",
            "CooperativeMatrixDecodeVectorNV",
        ],
        components: &[],
        output: None,
        risk: None,
        trace: false,
    },
    CapabilityCase {
        mode: "cooperative-layouts",
        features: &["CooperativeMatrixKHR", "CooperativeMatrixLayoutsARM"],
        components: &[],
        output: None,
        risk: None,
        trace: false,
    },
    CapabilityCase {
        mode: "shader-clock",
        features: &["ShaderClockKHR"],
        components: &[],
        output: Some(1),
        risk: Some("replay-capability-risk.shader-clock"),
        trace: true,
    },
    CapabilityCase {
        mode: "cooperative-vector",
        features: &["CooperativeVectorNV"],
        components: &[],
        output: Some(3),
        risk: Some("replay-capability-risk.cooperative-vector-nv"),
        trace: true,
    },
    CapabilityCase {
        mode: "robustness2",
        features: &[],
        components: &[],
        output: Some(1),
        risk: Some("replay-capability-risk.robustness2"),
        trace: true,
    },
    CapabilityCase {
        mode: "untyped-pointers",
        features: &["UntypedPointersKHR"],
        components: &[],
        output: Some(7),
        risk: Some("replay-capability-risk.shader-untyped-pointers"),
        trace: true,
    },
    CapabilityCase {
        mode: "long-vector",
        features: &["LongVectorEXT"],
        components: &[],
        output: Some(7),
        risk: Some("replay-capability-risk.shader-long-vector"),
        trace: true,
    },
    CapabilityCase {
        mode: "push-bank",
        features: &["PushConstantBanksNV"],
        components: &[],
        output: Some(7),
        risk: Some("replay-capability-risk.push-constant-bank"),
        trace: false,
    },
    CapabilityCase {
        mode: "trace-16bit",
        features: &[],
        components: &[],
        output: Some(18),
        risk: None,
        trace: true,
    },
];

fn assert_reflection(reflection: &str, features: &[&str], components: &[&str]) {
    for feature in features {
        assert!(
            reflection.lines().any(|line| {
                line.starts_with("feature ") && line.contains(&format!("name={feature}"))
            }),
            "reflection omits feature {feature}:\n{reflection}"
        );
    }
    for component in components {
        assert!(
            reflection.lines().any(|line| {
                line.starts_with("type ") && line.contains(&format!("component={component}"))
            }),
            "reflection omits component {component}:\n{reflection}"
        );
    }
}

#[test]
fn vulkan_shader_capability_probes_capture_replay_validate_hardware() {
    let directory = support::TempDir::new("vulkan-shader-capabilities");
    let registry = directory.path().join("registry");
    fs::create_dir_all(&registry).unwrap();
    let mut tested = 0usize;
    for case in CAPABILITY_CASES {
        let name = format!("capabilities-{}", case.mode);
        let environment = [("LAMPAS_PROBE_MODE", case.mode)];
        let target =
            match support::launch_env(&registry, "vulkan", &name, "vk_trace", &[], &environment) {
                Ok(target) => target,
                Err(support::LaunchFailure::Unsupported(reason)) => {
                    eprintln!("skipping Vulkan {} capability probe: {reason}", case.mode);
                    continue;
                }
                Err(support::LaunchFailure::Failed(reason)) => {
                    panic!("{} capability probe launch failed: {reason}", case.mode);
                }
            };
        let capture_path = directory.path().join(format!("{}.lcap", case.mode));
        let capture_arg = capture_path.to_string_lossy().into_owned();
        if let Err(failure) = target.try_capture(&capture_path, 1, 30) {
            match failure {
                support::LaunchFailure::Unsupported(reason) => {
                    eprintln!("skipping Vulkan {} capability probe: {reason}", case.mode);
                    continue;
                }
                support::LaunchFailure::Failed(message) => {
                    panic!("{} capability capture failed: {message}", case.mode);
                }
            }
        }
        drop(target);

        support::run_ok(
            &registry,
            &["validate", &capture_arg],
            &format!("{} capture validation", case.mode),
        );
        let reflection = support::run_ok(
            &registry,
            &["reflection", &capture_arg],
            &format!("{} shader reflection", case.mode),
        );
        assert_reflection(&reflection, case.features, case.components);

        if let Some(code) = case.risk {
            let audit = support::run_ok(
                &registry,
                &["audit", &capture_arg],
                &format!("{} capture audit", case.mode),
            );
            assert!(
                audit.contains(code),
                "{} audit omits capability risk {code}:\n{audit}",
                case.mode
            );
        }

        let replay = support::run_ok(
            &registry,
            &["replay", &capture_arg, "--frame", "1", "--validate"],
            &format!("{} replay", case.mode),
        );
        assert!(
            replay.contains("compare identical") && replay.contains("validate active messages=0"),
            "{} replay is not clean:\n{replay}",
            case.mode
        );

        if let Some(expected) = case.output {
            let resources = support::run_ok(
                &registry,
                &["resources", &capture_arg],
                &format!("{} resources", case.mode),
            );
            let buffer = resources
                .lines()
                .find_map(|line| {
                    let mut fields = line.split_whitespace();
                    let id = fields.next()?;
                    id.parse::<u32>().ok()?;
                    (fields.next()? == "buffer").then(|| id.to_owned())
                })
                .unwrap_or_else(|| panic!("{} capture omits the output buffer", case.mode));
            let rows = support::run_ok(
                &registry,
                &[
                    "buffer",
                    &capture_arg,
                    "--resource",
                    &buffer,
                    "--format",
                    "u32",
                ],
                &format!("{} output buffer", case.mode),
            );
            let row = format!("\n0 0 {expected}\n");
            assert!(
                rows.contains(&row),
                "{} output buffer does not hold {expected}:\n{rows}",
                case.mode
            );
        }

        if case.trace {
            let events = support::run_ok(
                &registry,
                &["events", &capture_arg],
                &format!("{} events", case.mode),
            );
            let event = events
                .lines()
                .find_map(|line| {
                    let mut fields = line.split_whitespace();
                    let id = fields.next()?;
                    fields.next()?;
                    (fields.next()? == "dispatch").then_some(id)
                })
                .unwrap_or_else(|| panic!("{} capture omits the dispatch event", case.mode));
            let trace = support::run_ok(
                &registry,
                &[
                    "trace",
                    &capture_arg,
                    event,
                    "--stage",
                    "compute",
                    "--invocation",
                    "0",
                    "0",
                    "0",
                    "--validate",
                ],
                &format!("{} shader trace", case.mode),
            );
            assert!(
                trace.contains("trace pipeline ") && trace.contains("validate active messages=0"),
                "{} shader trace is not clean:\n{trace}",
                case.mode
            );
        }
        tested += 1;
    }
    if tested == 0 {
        eprintln!("skipping Vulkan shader capability hardware test: no probe supported");
    }
}

#[test]
fn vulkan_ycbcr_image_mipmaps_replay_degrades_with_validation_hardware() {
    let directory = support::TempDir::new("vulkan-ycbcr-mipmaps");
    let registry = directory.path().join("registry");
    fs::create_dir_all(&registry).unwrap();
    let target = match support::launch_env(
        &registry,
        "vulkan",
        "ycbcr-probe",
        "vk_trace",
        &[],
        &[("LAMPAS_PROBE_MODE", "ycbcr")],
    ) {
        Ok(target) => target,
        Err(support::LaunchFailure::Unsupported(reason)) => {
            eprintln!("skipping Vulkan YCbCr mipmaps hardware test: {reason}");
            return;
        }
        Err(support::LaunchFailure::Failed(reason)) => {
            panic!("YCbCr mipmaps probe launch failed: {reason}");
        }
    };
    let capture_path = directory.path().join("ycbcr.lcap");
    let capture_arg = capture_path.to_string_lossy().into_owned();
    if let Err(failure) = target.try_capture(&capture_path, 1, 30) {
        match failure {
            support::LaunchFailure::Unsupported(reason) => {
                eprintln!("skipping Vulkan YCbCr mipmaps hardware test: {reason}");
                return;
            }
            support::LaunchFailure::Failed(message) => {
                panic!("YCbCr mipmaps capture failed: {message}");
            }
        }
    }
    drop(target);

    support::run_ok(
        &registry,
        &["validate", &capture_arg],
        "YCbCr mipmaps capture validation",
    );
    let resources = support::run_ok(
        &registry,
        &["resources", &capture_arg],
        "YCbCr mipmaps resources",
    );
    assert!(
        resources.contains("mips=2") && resources.contains("mip=0+2"),
        "capture omits the multi-level YCbCr image or view:\n{resources}"
    );
    assert!(
        resources.contains("model=YCBCR_601"),
        "YCbCr conversion model is not named:\n{resources}"
    );
    let replay = support::run_ok(
        &registry,
        &["replay", &capture_arg, "--frame", "1", "--validate"],
        "YCbCr mipmaps replay",
    );
    assert!(
        replay.contains("compare identical") && replay.contains("validate active messages=0"),
        "YCbCr mipmaps replay is not clean:\n{replay}"
    );
    assert!(
        replay.contains("recreates it with mipLevels 1 instead of 2")
            && replay.contains("recreates it with levelCount 1 instead of 2"),
        "YCbCr mipmaps replay did not report both clamps:\n{replay}"
    );
}

#[test]
fn vulkan_gpa_probe_captures_profile_counters_and_replays_hardware() {
    let directory = support::TempDir::new("vulkan-gpa");
    let registry = directory.path().join("registry");
    fs::create_dir_all(&registry).unwrap();
    let target = match support::launch_env(
        &registry,
        "vulkan",
        "gpa-probe",
        "vk_trace",
        &[],
        &[("LAMPAS_PROBE_MODE", "gpa")],
    ) {
        Ok(target) => target,
        Err(support::LaunchFailure::Unsupported(reason)) => {
            eprintln!("skipping Vulkan GPA hardware test: {reason}");
            return;
        }
        Err(support::LaunchFailure::Failed(reason)) => {
            panic!("GPA probe launch failed: {reason}");
        }
    };
    let capture_path = directory.path().join("gpa.lcap");
    let capture_arg = capture_path.to_string_lossy().into_owned();
    if let Err(failure) = target.try_capture(&capture_path, 1, 30) {
        match failure {
            support::LaunchFailure::Unsupported(reason) => {
                eprintln!("skipping Vulkan GPA hardware test: {reason}");
                return;
            }
            support::LaunchFailure::Failed(message) => {
                panic!("GPA capture failed: {message}");
            }
        }
    }
    drop(target);

    support::run_ok(&registry, &["validate", &capture_arg], "GPA validation");
    let replay = support::run_ok(
        &registry,
        &["replay", &capture_arg, "--frame", "1", "--validate"],
        "GPA replay",
    );
    assert!(
        replay.contains("compare identical") && replay.contains("validate active messages=0"),
        "GPA replay is not clean:\n{replay}"
    );
    let profile = support::run_ok(
        &registry,
        &["profile", &capture_arg, "--counters", "--validate"],
        "GPA profile counters",
    );
    let needle = "gpa 22:0:0=";
    let value = profile
        .split(needle)
        .nth(1)
        .map(|rest| {
            rest.chars()
                .take_while(char::is_ascii_digit)
                .collect::<String>()
        })
        .and_then(|digits| digits.parse::<u64>().ok())
        .unwrap_or_else(|| panic!("profile omits the captured GPA counter:\n{profile}"));
    assert!(value > 0, "captured GPA counter is zero:\n{profile}");
    assert!(
        !profile.contains("capture holds none"),
        "profile misreports the GPA size query as missing results:\n{profile}"
    );
}

#[test]
fn vulkan_performance_query_probe_captures_profile_counters_and_replays_hardware() {
    let directory = support::TempDir::new("vulkan-performance-query");
    let registry = directory.path().join("registry");
    fs::create_dir_all(&registry).unwrap();
    let target = match support::launch_env(
        &registry,
        "vulkan",
        "performance-query-probe",
        "vk_trace",
        &[],
        &[("LAMPAS_PROBE_MODE", "performance-query")],
    ) {
        Ok(target) => target,
        Err(support::LaunchFailure::Unsupported(reason)) => {
            eprintln!("skipping Vulkan performance query hardware test: {reason}");
            return;
        }
        Err(support::LaunchFailure::Failed(reason)) => {
            panic!("performance query probe launch failed: {reason}");
        }
    };
    let capture_path = directory.path().join("performance-query.lcap");
    let capture_arg = capture_path.to_string_lossy().into_owned();
    if let Err(failure) = target.try_capture(&capture_path, 1, 30) {
        match failure {
            support::LaunchFailure::Unsupported(reason) => {
                eprintln!("skipping Vulkan performance query hardware test: {reason}");
                return;
            }
            support::LaunchFailure::Failed(message) => {
                panic!("performance query capture failed: {message}");
            }
        }
    }
    drop(target);

    support::run_ok(
        &registry,
        &["validate", &capture_arg],
        "performance query validation",
    );
    let replay = support::run_ok(
        &registry,
        &["replay", &capture_arg, "--frame", "1", "--validate"],
        "performance query replay",
    );
    assert!(
        replay.contains("compare identical") && replay.contains("validate active messages=0"),
        "performance query replay is not clean:\n{replay}"
    );
    let profile = support::run_ok(
        &registry,
        &["profile", &capture_arg, "--counters", "--validate"],
        "performance query profile counters",
    );
    assert!(
        !profile.contains("found no counters") && !profile.contains("captured performance query"),
        "profile omits the captured performance query counters:\n{profile}"
    );
    assert!(
        profile.lines().any(|line| {
            !line.starts_with("event ")
                && !line.starts_with("gpu ")
                && line.split_whitespace().count() >= 6
                && line.contains('=')
        }),
        "profile has no span with performance query counter values:\n{profile}"
    );
}

#[test]
fn vulkan_maintenance_probe_captures_replays_and_reports_extended_sync_hardware() {
    let directory = support::TempDir::new("vulkan-maintenance");
    let registry = directory.path().join("registry");
    fs::create_dir_all(&registry).unwrap();
    let target = match support::launch_env(
        &registry,
        "vulkan",
        "maintenance-probe",
        "vk_maintenance",
        &[],
        &[],
    ) {
        Ok(target) => target,
        Err(support::LaunchFailure::Unsupported(reason)) => {
            eprintln!("skipping Vulkan maintenance hardware test: {reason}");
            return;
        }
        Err(support::LaunchFailure::Failed(reason)) => {
            panic!("maintenance probe launch failed: {reason}");
        }
    };
    let capture_path = directory.path().join("maintenance.lcap");
    let capture_arg = capture_path.to_string_lossy().into_owned();
    if let Err(failure) = target.try_capture(&capture_path, 1, 30) {
        match failure {
            support::LaunchFailure::Unsupported(reason) => {
                eprintln!("skipping Vulkan maintenance hardware test: {reason}");
                return;
            }
            support::LaunchFailure::Failed(message) => {
                panic!("maintenance capture failed: {message}");
            }
        }
    }
    drop(target);

    support::run_ok(
        &registry,
        &["validate", &capture_arg],
        "maintenance validation",
    );
    let replay = support::run_ok(
        &registry,
        &["replay", &capture_arg, "--frame", "1", "--validate"],
        "maintenance replay",
    );
    assert!(
        replay.contains("compare identical") && replay.contains("validate active messages=0"),
        "maintenance replay is not clean:\n{replay}"
    );
    let sync = support::run_ok(&registry, &["sync", &capture_arg], "maintenance sync");
    assert!(
        sync.contains("QUEUE_FAMILY_OWNERSHIP_TRANSFER_USE_ALL_STAGES"),
        "maintenance sync omits ownership all-stages flags:\n{sync}"
    );
    assert!(
        sync.contains("ASYMMETRIC_EVENT"),
        "maintenance sync omits asymmetric event flags:\n{sync}"
    );
}

fn capture_state_scenario(
    registry: &std::path::Path,
    scenario: &str,
    name: &str,
    capture: &std::path::Path,
) -> bool {
    let target = match support::launch_env(
        registry,
        "vulkan",
        name,
        "vk_state",
        &[],
        &[("LAMPAS_PROBE_SCENARIO", scenario)],
    ) {
        Ok(target) => target,
        Err(support::LaunchFailure::Unsupported(reason)) => {
            eprintln!("skipping Vulkan {scenario} state probe: {reason}");
            return false;
        }
        Err(support::LaunchFailure::Failed(reason)) => {
            panic!("{scenario} state probe launch failed: {reason}");
        }
    };
    if let Err(failure) = target.try_capture(capture, 1, 30) {
        match failure {
            support::LaunchFailure::Unsupported(reason) => {
                eprintln!("skipping Vulkan {scenario} state probe: {reason}");
                return false;
            }
            support::LaunchFailure::Failed(message) => {
                panic!("{scenario} state capture failed: {message}");
            }
        }
    }
    true
}

#[test]
fn vulkan_state_capability_scenarios_capture_replay_hardware() {
    let directory = support::TempDir::new("vulkan-state-capabilities");
    let registry = directory.path().join("registry");
    fs::create_dir_all(&registry).unwrap();
    let mut tested = 0usize;

    let capture = directory.path().join("early-late.lcap");
    if capture_state_scenario(&registry, "early-late", "state-early-late", &capture) {
        let capture_arg = capture.to_string_lossy().into_owned();
        support::run_ok(
            &registry,
            &["validate", &capture_arg],
            "early-late validation",
        );
        let reflection = support::run_ok(
            &registry,
            &["reflection", &capture_arg],
            "early-late reflection",
        );
        assert!(
            reflection.contains("ShaderEarlyAndLateFragmentTestsEXT")
                || reflection.contains("ShaderEarlyAndLateFragmentTestsAMD"),
            "early-late reflection omits the execution feature:\n{reflection}"
        );
        let audit = support::run_ok(&registry, &["audit", &capture_arg], "early-late audit");
        assert!(
            audit.contains("replay-capability-risk.shader-early-and-late-fragment-tests-"),
            "early-late audit omits the replay capability risk:\n{audit}"
        );
        let replay = support::run_ok(
            &registry,
            &["replay", &capture_arg, "--validate"],
            "early-late replay",
        );
        assert!(
            replay.contains("compare identical") && replay.contains("validate active messages=0"),
            "early-late replay is not clean:\n{replay}"
        );
        tested += 1;
    }

    let capture = directory.path().join("restart-index.lcap");
    if capture_state_scenario(&registry, "restart-index", "state-restart-index", &capture) {
        let capture_arg = capture.to_string_lossy().into_owned();
        support::run_ok(
            &registry,
            &["validate", &capture_arg],
            "restart-index validation",
        );
        let replay = support::run_ok(
            &registry,
            &["replay", &capture_arg, "--validate"],
            "restart-index replay",
        );
        assert!(
            replay.contains("compare identical") && replay.contains("validate active messages=0"),
            "restart-index replay is not clean:\n{replay}"
        );
        let events = support::run_ok(&registry, &["events", &capture_arg], "restart-index events");
        let event = events
            .lines()
            .find_map(|line| {
                let mut fields = line.split_whitespace();
                let id = fields.next()?;
                fields.next()?;
                (fields.next()? == "draw").then(|| id.to_owned())
            })
            .unwrap_or_else(|| panic!("restart-index capture omits draw events:\n{events}"));
        let draw = support::run_ok(
            &registry,
            &["draw", &capture_arg, &event],
            "restart-index draw",
        );
        assert!(
            draw.contains("restartIndex=305419896"),
            "restart-index draw omits the custom primitive restart index:\n{draw}"
        );
        tested += 1;
    }

    let capture = directory.path().join("push-bank.lcap");
    if capture_state_scenario(&registry, "push-bank", "state-push-bank", &capture) {
        let capture_arg = capture.to_string_lossy().into_owned();
        support::run_ok(
            &registry,
            &["validate", &capture_arg],
            "push-bank validation",
        );
        let reflection = support::run_ok(
            &registry,
            &["reflection", &capture_arg],
            "push-bank reflection",
        );
        assert!(
            reflection.contains("bank=1") && reflection.contains("PushConstantBanksNV"),
            "push-bank reflection omits the banked push constant block:\n{reflection}"
        );
        let audit = support::run_ok(&registry, &["audit", &capture_arg], "push-bank audit");
        assert!(
            audit.contains("replay-capability-risk.push-constant-bank"),
            "push-bank audit omits the replay capability risk:\n{audit}"
        );
        let replay = support::run_ok(
            &registry,
            &["replay", &capture_arg, "--validate"],
            "push-bank replay",
        );
        assert!(
            replay.contains("compare identical") && replay.contains("validate active messages=0"),
            "push-bank replay is not clean:\n{replay}"
        );
        let events = support::run_ok(&registry, &["events", &capture_arg], "push-bank events");
        let event = events
            .lines()
            .find_map(|line| {
                let mut fields = line.split_whitespace();
                let id = fields.next()?;
                fields.next()?;
                (fields.next()? == "draw").then(|| id.to_owned())
            })
            .unwrap_or_else(|| panic!("push-bank capture omits draw events:\n{events}"));
        let constants = support::run_ok(
            &registry,
            &["constants", &capture_arg, &event, "--stage", "fragment"],
            "push-bank constants",
        );
        assert!(
            constants.contains("bank=1") && constants.contains("value=(0.25,0.5,0.75,1.0)"),
            "push-bank constants omit the banked values:\n{constants}"
        );
        tested += 1;
    }

    if tested == 0 {
        eprintln!("skipping Vulkan state capability hardware test: no probe supported");
    }
}
