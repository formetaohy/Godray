use lampas_shader::dxil::message;
use lampas_shader::error::Error;
use lampas_shader::message::{HEADER_BYTES, RECORD_BYTES};
use lampas_shader::trace::{ScalarKind, TraceStage};

const PROBE_IR: &str = include_str!("fixtures/dxil_message_probe.ll");

#[test]
fn instruments_dxil_message_probe_sites() {
    let instrumented = message::instrument(PROBE_IR, TraceStage::Compute, 3, 8, 0)
        .expect("instrumented")
        .expect("probe carries messages");
    assert_eq!(instrumented.uav_slot, 7);
    assert_eq!(instrumented.sites.len(), 2);
    assert_eq!(instrumented.sites[0].site, 3);
    assert_eq!(instrumented.sites[0].stage.name(), "compute");
    assert_eq!(instrumented.sites[0].format, "dxil compute %d,%d,%d");
    assert_eq!(
        instrumented.sites[0]
            .arguments
            .iter()
            .map(|argument| (argument.kind, argument.components))
            .collect::<Vec<_>>(),
        vec![
            (ScalarKind::Int32, 1),
            (ScalarKind::Int32, 1),
            (ScalarKind::Int32, 1)
        ]
    );
    assert_eq!(instrumented.sites[1].site, 4);
    assert_eq!(instrumented.sites[1].format, "dxil literal %%");
    assert!(instrumented.sites[1].arguments.is_empty());
    assert_eq!(
        instrumented.buffer_bytes,
        u64::from(HEADER_BYTES) + 9 * u64::from(RECORD_BYTES)
    );
    assert!(
        instrumented
            .ir
            .contains("icmp ult i32 %lampas.msg.3.slot, 8")
    );
    assert!(instrumented.ir.contains("select i1 %lampas.msg.3.cmp"));
    assert!(instrumented.ir.contains("atomicBinOp.i32(i32 78"));
    assert!(instrumented.ir.contains("bufferStore.i32(i32 69"));
    assert!(
        !instrumented
            .ir
            .contains("call i32 @dx.op.waveReadLaneFirst")
    );
    assert!(
        !instrumented
            .ir
            .contains("declare i32 @dx.op.waveReadLaneFirst")
    );
    assert!(instrumented.ir.contains("i64 16"));
}

#[test]
fn dxil_message_sites_carry_debug_locations() {
    let located = PROBE_IR
        .replace(
            "  %4 = call i32 @dx.op.waveReadLaneFirst.i32(i32 118, i32 1280136007)  ; WaveReadLaneFirst(value)",
            "  %4 = call i32 @dx.op.waveReadLaneFirst.i32(i32 118, i32 1280136007), !dbg !20  ; WaveReadLaneFirst(value)",
        )
        .replace(
            "!6 = !{i32 4, i32 1, i32 1}",
            "!6 = !{i32 4, i32 1, i32 1}\n\
             !8 = !DIFile(filename: \"probe.hlsl\", directory: \"shaders\")\n\
             !9 = !DISubprogram(name: \"cs_main\", file: !8, line: 1)\n\
             !20 = !DILocation(line: 9, column: 2, scope: !9)",
        );
    let instrumented = message::instrument(&located, TraceStage::Compute, 0, 4, 0)
        .expect("instrumented")
        .expect("probe carries messages");
    assert_eq!(
        instrumented.sites[0].source,
        Some(lampas_shader::debug::SourceLocation::new(
            Some("shaders/probe.hlsl".to_owned()),
            9,
            2
        ))
    );
    assert_eq!(instrumented.sites[1].source, None);
}

#[test]
fn dxil_counts_plan_carries_debug_locations() {
    let located = PROBE_IR
        .replace(
            "  %4 = call i32 @dx.op.waveReadLaneFirst.i32(i32 118, i32 1280136007)  ; WaveReadLaneFirst(value)",
            "  %4 = call i32 @dx.op.waveReadLaneFirst.i32(i32 118, i32 1280136007), !dbg !20  ; WaveReadLaneFirst(value)",
        )
        .replace(
            "!6 = !{i32 4, i32 1, i32 1}",
            "!6 = !{i32 4, i32 1, i32 1}\n\
             !8 = !DIFile(filename: \"probe.hlsl\", directory: \"shaders\")\n\
             !9 = !DISubprogram(name: \"cs_main\", file: !8, line: 1)\n\
             !20 = !DILocation(line: 9, column: 2, scope: !9)",
        );
    let instrumented =
        lampas_shader::dxil::counts::instrument(&located, 0).expect("count instrumentation");
    let located: Vec<_> = instrumented
        .plan
        .instructions
        .iter()
        .filter_map(|instruction| instruction.source.as_ref())
        .collect();
    assert!(!located.is_empty());
    assert!(located.iter().any(|source| {
        source.file.as_deref() == Some("shaders/probe.hlsl")
            && source.line == 9
            && source.column == 2
    }));
}

#[test]
fn dxil_debug_info_exposes_source_language_and_line_table() {
    let located = PROBE_IR
        .replace(
            "  %4 = call i32 @dx.op.waveReadLaneFirst.i32(i32 118, i32 1280136007)  ; WaveReadLaneFirst(value)",
            "  %4 = call i32 @dx.op.waveReadLaneFirst.i32(i32 118, i32 1280136007), !dbg !20  ; WaveReadLaneFirst(value)",
        )
        .replace(
            "!6 = !{i32 4, i32 1, i32 1}",
            "!6 = !{i32 4, i32 1, i32 1}\n\
             !8 = !DIFile(filename: \"probe.hlsl\", directory: \"shaders\")\n\
             !9 = !DISubprogram(name: \"cs_main\", file: !8, line: 1)\n\
             !20 = !DILocation(line: 9, column: 2, scope: !9)",
        );
    let info = lampas_shader::dxil::debug_info(&located);
    assert_eq!(info.language.as_deref(), Some("hlsl"));
    assert!(
        info.line_table.iter().any(|line| {
            line.file.as_deref() == Some("shaders/probe.hlsl") && line.line == 9 && line.column == 2
        }),
        "{:?}",
        info.line_table
    );
}

#[test]
fn reserved_slots_and_empty_markers() {
    let instrumented = message::instrument(PROBE_IR, TraceStage::Compute, 0, 4, 1 << 7)
        .expect("instrumented")
        .expect("probe carries messages");
    assert_eq!(instrumented.uav_slot, 6);
    let without_magic = PROBE_IR.replace("1280136007", "1280136008");
    assert!(
        message::instrument(&without_magic, TraceStage::Compute, 0, 4, 0)
            .expect("no markers is not an error")
            .is_none()
    );
}

fn synthetic_marker_ir(format: &str, value_lines: &[String]) -> String {
    let mut bytes = format.as_bytes().to_vec();
    bytes.truncate(59);
    bytes.resize(60, 0);
    let mut words = vec![0x4C4D_5347u32];
    for chunk in bytes.as_chunks::<4>().0 {
        words.push(u32::from_le_bytes(*chunk));
    }
    let mut lines = vec![
        "target datalayout = \"e-m:e-p:32:32-i1:32-i8:32-i16:32-i32:32-i64:64-f16:32-f32:32-f64:64-n8:16:32:64\""
            .to_owned(),
        "target triple = \"dxil-ms-dx\"".to_owned(),
        String::new(),
        "define void @main() {".to_owned(),
    ];
    for (id, word) in (1u32..).zip(words) {
        lines.push(format!(
            "  %{id} = call i32 @dx.op.waveReadLaneFirst.i32(i32 118, i32 {})",
            word as i32
        ));
    }
    for value in value_lines {
        lines.push(value.clone());
    }
    lines.push("  ret void".to_owned());
    lines.push("}".to_owned());
    lines.push(String::new());
    lines.push("declare i32 @dx.op.waveReadLaneFirst.i32(i32, i32)".to_owned());
    lines.push(String::new());
    lines.push("!dx.shaderModel = !{!0}".to_owned());
    lines.push("!0 = !{\"cs\", i32 6, i32 0}".to_owned());
    lines.push("!dx.entryPoints = !{!1}".to_owned());
    lines.push("!1 = !{void ()* @main, !\"main\", null, null, !2}".to_owned());
    lines.push("!2 = !{i32 0, i64 0}".to_owned());
    lines.join("\n")
}

#[test]
fn rejects_invalid_capacity_and_malformed_markers() {
    assert!(matches!(
        message::instrument(PROBE_IR, TraceStage::Compute, 0, 0, 0),
        Err(Error::MessageCapacity { capacity: 0, .. })
    ));
    assert!(matches!(
        message::instrument(
            PROBE_IR,
            TraceStage::Compute,
            0,
            lampas_shader::message::MAX_CAPACITY + 1,
            0
        ),
        Err(Error::MessageCapacity { .. })
    ));
    let wrong_stage = message::instrument(PROBE_IR, TraceStage::Fragment, 0, 4, 0);
    assert!(matches!(wrong_stage, Err(Error::DxilUnsupported(_))));
    let marker = |id: &mut u32, word: i32| {
        let line = format!("  %{id} = call i32 @dx.op.waveReadLaneFirst.i32(i32 118, i32 {word})");
        *id += 1;
        line
    };
    let mut next = 17u32;
    let valid_args = vec![marker(&mut next, 7)];
    let ok = synthetic_marker_ir("x=%d", &valid_args);
    let instrumented = message::instrument(&ok, TraceStage::Compute, 0, 4, 0)
        .expect("synthetic marker instruments")
        .expect("marker exists");
    assert_eq!(instrumented.sites.len(), 1);
    assert_eq!(instrumented.sites[0].format, "x=%d");
    assert!(!instrumented.ir.contains("waveReadLaneFirst.i32(i32 118"));
    let bad_format = message::instrument(
        &synthetic_marker_ir("bad %q", &[]),
        TraceStage::Compute,
        0,
        4,
        0,
    );
    assert!(matches!(bad_format, Err(Error::MessageFormat(_))));
    let missing_argument = message::instrument(
        &synthetic_marker_ir("x=%d", &[]),
        TraceStage::Compute,
        0,
        4,
        0,
    );
    assert!(matches!(missing_argument, Err(Error::MessageFormat(_))));
}
