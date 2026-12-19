use lampas_shader::Error;
use lampas_shader::counts::Plan;
use lampas_shader::msl::counts::{Config, instrument};
use lampas_shader::trace::TraceStage;

const SOURCE: &str = r#"
#include <metal_stdlib>
using namespace metal;
fragment float4 shade(float4 p [[position]], constant float4 &params [[buffer(1)]]) {
    float d = p.x;
    if (d > 0.5) {
        d = d + params.x;
    } else if (d < 0.0) {
        d = 0.0;
    } else {
        d = d * 2.0;
    }
    for (int i = 0; i < 4; ++i) {
        d += float(i);
    }
    switch (int(d)) {
    case 0:
        d = 1.0;
        break;
    default:
        d = 2.0;
        break;
    }
    return float4(d);
}
"#;

#[test]
fn instruments_control_flow_into_counted_blocks() {
    let result = instrument(
        SOURCE,
        &Config {
            function: "shade".to_owned(),
            stage: TraceStage::Fragment,
            reserved_buffers: vec![0],
        },
        &lampas_shader::msl::CompileOptions::default(),
    )
    .unwrap();
    assert_eq!(result.buffer_index, 2);
    assert!(result.source.contains(
        "constant float4 &params [[buffer(1)]], device metal::uint* __lampas_count_buffer [[buffer(2)]]"
    ));
    assert!(result.source.contains(
        "device metal::atomic_uint* __lampas_count_atomic = reinterpret_cast<device metal::atomic_uint*>(__lampas_count_buffer);"
    ));
    assert!(
        result
            .source
            .contains("metal::atomic_fetch_add_explicit(&__lampas_count_atomic[0u], 1u, metal::memory_order_relaxed);")
    );
    assert!(result.plan.blocks.len() >= 8);
    assert!(result.plan.blocks.iter().any(|block| {
        result.plan.instructions[block.first_instruction as usize].text == "if (d > 0.5)"
    }));
    assert!(result.plan.blocks.iter().any(|block| {
        result.plan.instructions[block.first_instruction as usize].text
            == "for (int i = 0; i < 4; ++i)"
    }));
    assert!(
        result
            .plan
            .instructions
            .iter()
            .any(|instruction| { instruction.text == "d = d + params.x;" })
    );
    assert!(
        result
            .plan
            .instructions
            .iter()
            .any(|instruction| { instruction.text == "d = 0.0;" })
    );
    assert!(
        result
            .plan
            .instructions
            .iter()
            .any(|instruction| { instruction.text == "d = 1.0;" })
    );
    assert!(
        result
            .plan
            .instructions
            .iter()
            .any(|instruction| { instruction.text == "d = 2.0;" })
    );
    for index in 0..result.plan.blocks.len() as u32 {
        assert!(result.source.contains(&format!(
            "metal::atomic_fetch_add_explicit(&__lampas_count_atomic[{index}u], 1u, metal::memory_order_relaxed);"
        )));
    }
    let bytes = vec![0u8; result.plan.blocks.len() * 4];
    let counters = lampas_shader::counts::decode(&result.plan, &bytes).unwrap();
    assert_eq!(counters.blocks.len(), result.plan.blocks.len());
    assert_eq!(counters.instructions.len(), result.plan.instructions.len());
}

#[test]
fn counts_empty_bodies_and_handles_void_params() {
    let error = instrument(
        "fragment float4 shade() { }",
        &Config {
            function: "shade".to_owned(),
            stage: TraceStage::Fragment,
            reserved_buffers: Vec::new(),
        },
        &lampas_shader::msl::CompileOptions::default(),
    )
    .unwrap_err();
    assert!(matches!(
        error,
        Error::MslUnsupported(message) if message.contains("no executable statements")
    ));
    let result = instrument(
        "fragment float4 shade() { return float4(1.0); }",
        &Config {
            function: "shade".to_owned(),
            stage: TraceStage::Fragment,
            reserved_buffers: Vec::new(),
        },
        &lampas_shader::msl::CompileOptions::default(),
    )
    .unwrap();
    assert_eq!(result.plan.instructions[0].text, "return float4(1.0);");
    assert!(result.source.contains(
        "fragment float4 shade(device metal::uint* __lampas_count_buffer [[buffer(0)]])"
    ));
}

#[test]
fn braces_control_bodies_before_inserting_counters() {
    let result = instrument(
        r#"
fragment float4 shade(float4 p [[position]]) {
    float d = p.x;
    if (d > 0.5)
        d = 1.0;
    else
        d = 2.0;
    for (int i = 0; i < 2; ++i)
        d += float(i);
    if (d > 1.0) {
        d = 0.0;
    } else if (d < 0.0)
        d = 0.5;
    return float4(d);
}
"#,
        &Config {
            function: "shade".to_owned(),
            stage: TraceStage::Fragment,
            reserved_buffers: Vec::new(),
        },
        &lampas_shader::msl::CompileOptions::default(),
    )
    .unwrap();
    let source = &result.source;
    assert_eq!(
        source.matches("metal::atomic_fetch_add_explicit").count(),
        result.plan.blocks.len()
    );
    for snippet in [
        "d = 1.0;\n}\n",
        "d = 2.0;\n}\n",
        "d += float(i);\n}\n",
        "d = 0.5;\n}\n",
        "} else {\nmetal::atomic_fetch_add_explicit",
    ] {
        assert!(source.contains(snippet), "missing {snippet:?} in {source}");
    }
    for count in ["1u", "2u", "3u", "4u", "5u"] {
        let marker = format!(
            "metal::atomic_fetch_add_explicit(&__lampas_count_atomic[{count}], 1u, metal::memory_order_relaxed);"
        );
        assert!(source.contains(&marker), "missing {marker} in {source}");
    }
    let block_count = result.plan.blocks.len();
    assert!(block_count >= 9);
    let bytes = vec![0u8; block_count * 4];
    lampas_shader::counts::decode(&result.plan, &bytes).unwrap();
}

#[test]
fn counts_rejects_stage_mismatch_and_unsupported_stages() {
    let error = instrument(
        "vertex float4 vs() { return float4(0.0); }",
        &Config {
            function: "vs".to_owned(),
            stage: TraceStage::Fragment,
            reserved_buffers: Vec::new(),
        },
        &lampas_shader::msl::CompileOptions::default(),
    )
    .unwrap_err();
    assert!(matches!(
        error,
        Error::MslUnsupported(message) if message.contains("is a vertex shader")
    ));
    let error = instrument(
        SOURCE,
        &Config {
            function: "shade".to_owned(),
            stage: TraceStage::Geometry,
            reserved_buffers: Vec::new(),
        },
        &lampas_shader::msl::CompileOptions::default(),
    )
    .unwrap_err();
    assert!(matches!(
        error,
        Error::MslUnsupported(message) if message.contains("does not support geometry")
    ));
}

#[test]
fn counts_plan_records_source_lines() {
    let result = instrument(
        SOURCE,
        &Config {
            function: "shade".to_owned(),
            stage: TraceStage::Fragment,
            reserved_buffers: vec![0],
        },
        &lampas_shader::msl::CompileOptions::default(),
    )
    .unwrap();
    let instruction = result
        .plan
        .instructions
        .iter()
        .find(|instruction| instruction.text == "d = d + params.x;")
        .expect("conditional assignment");
    let source = instruction.source.as_ref().expect("source line");
    assert_eq!(source.file, None);
    assert_eq!(source.line, 7);
    assert!(source.column > 0);
}

#[test]
fn counts_plan_records_all_statements_including_loop_header_condition() {
    let result = instrument(
        r#"
kernel void cs(uint3 gid [[thread_position_in_grid]], device float* out [[buffer(0)]]) {
    float v = out[gid.x];
    while (v > 0.0) {
        v -= 1.0;
    }
    out[gid.x] = v;
}
"#,
        &Config {
            function: "cs".to_owned(),
            stage: TraceStage::Compute,
            reserved_buffers: Vec::new(),
        },
        &lampas_shader::msl::CompileOptions::default(),
    )
    .unwrap();
    let plan: &Plan = &result.plan;
    let texts: Vec<&str> = plan
        .instructions
        .iter()
        .map(|instruction| instruction.text.as_str())
        .collect();
    assert_eq!(
        texts,
        vec![
            "float v = out[gid.x];",
            "while (v > 0.0)",
            "v -= 1.0;",
            "out[gid.x] = v;",
        ]
    );
    assert_eq!(result.buffer_index, 1);
}
