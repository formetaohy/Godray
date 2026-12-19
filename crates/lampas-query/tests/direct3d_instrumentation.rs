use lampas_core::ObjectId;
use lampas_direct3d::windows::{
    InstrumentationEvent, InstrumentationReport, ShaderInstrumentationReport, ValidationReport,
};
use lampas_query::adapter::direct3d::{
    instrumentation_text, instrumentation_view, shader_instrumentation_text,
    shader_instrumentation_view,
};
use lampas_shader::counts::{Block, Counters, Instruction, Plan};
use lampas_shader::trace::TraceStage;

#[test]
fn instrumentation_text_lists_metrics_and_event_values() {
    let report = InstrumentationReport {
        frame: 12,
        events: vec![InstrumentationEvent {
            event: 34,
            kind: "draw-indexed",
            metrics: [6, 2, 4, 0, 0, 2, 2, 128, 0, 0, 0],
        }],
        validation: Some(ValidationReport::default()),
    };
    let text = instrumentation_text(12, &report);
    assert!(text.contains("instrumentation frame 12 metrics=11 events=1"));
    assert!(
        text.contains("metric index=0 name=iaVertices description=\"Input assembler vertices\"")
    );
    assert!(text.contains(
        "value event=34 kind=draw-indexed iaVertices=6 iaPrimitives=2 vsInvocations=4 gsInvocations=0 gsPrimitives=0 cInvocations=2 cPrimitives=2 psInvocations=128 hsInvocations=0 dsInvocations=0 csInvocations=0"
    ));
    assert!(text.contains("validation errors 0"));
    let view = serde_json::to_value(instrumentation_view(12, &report)).unwrap();
    assert_eq!(view["frame"], 12);
    assert_eq!(view["metrics"].as_array().unwrap().len(), 11);
    assert_eq!(view["metrics"][0]["name"], "iaVertices");
    assert_eq!(view["events"][0]["event"], 34);
    assert_eq!(view["events"][0]["kind"], "draw-indexed");
    assert_eq!(view["events"][0]["metrics"]["psInvocations"], 128);
    assert_eq!(view["validation"]["errors"], 0);
    assert_eq!(view["objects"].as_array().unwrap().len(), 0);
    assert_eq!(view["values"].as_array().unwrap().len(), 0);
}

#[test]
fn shader_instrumentation_text_lists_blocks_and_instruction_counts() {
    let report = ShaderInstrumentationReport {
        pipeline: ObjectId::from_raw(7),
        stage: TraceStage::Vertex,
        layout: Plan {
            blocks: vec![
                Block {
                    index: 0,
                    first_instruction: 0,
                    instruction_count: 1,
                },
                Block {
                    index: 1,
                    first_instruction: 1,
                    instruction_count: 2,
                },
            ],
            instructions: vec![
                Instruction {
                    index: 0,
                    block: 0,
                    text: "if @4".to_owned(),
                    source: None,
                },
                Instruction {
                    index: 1,
                    block: 1,
                    text: "mov r0.x".to_owned(),
                    source: None,
                },
                Instruction {
                    index: 2,
                    block: 1,
                    text: "ret @12".to_owned(),
                    source: None,
                },
            ],
        },
        counters: Counters {
            blocks: vec![18, 9],
            instructions: vec![18, 9, 9],
        },
    };
    let text = shader_instrumentation_text(1, 9, &report);
    assert!(text.contains(
        "instrumentation frame 1 event 9 stage vertex pipeline 7 blocks 2 instructions 3"
    ));
    assert!(text.contains("block index=0 count=18 firstInstruction=0 instructions=1"));
    assert!(text.contains("block index=1 count=9 firstInstruction=1 instructions=2"));
    assert!(text.contains("instruction index=0 block=0 count=18 text=\"if @4\""));
    assert!(text.contains("instruction index=1 block=1 count=9 text=\"mov r0.x\""));
    assert!(text.contains("instruction index=2 block=1 count=9 text=\"ret @12\""));
    let view = serde_json::to_value(shader_instrumentation_view(1, 9, &report)).unwrap();
    assert_eq!(view["frame"], 1);
    assert_eq!(view["event"], 9);
    assert_eq!(view["stage"], "vertex");
    assert_eq!(view["pipeline"], 7);
    assert!(view["shader"].is_null());
    assert_eq!(view["shader_object"], false);
    assert_eq!(view["blocks"][1]["count"], 9);
    assert_eq!(view["instructions"][2]["text"], "ret @12");
    assert!(view["validation"].is_null());
    assert!(view.get("source_lines").is_none());
}

#[test]
fn shader_instrumentation_aggregates_source_line_executions() {
    let file = "shaders/probe.hlsl";
    let report = ShaderInstrumentationReport {
        pipeline: ObjectId::from_raw(7),
        stage: TraceStage::Fragment,
        layout: Plan {
            blocks: vec![
                Block {
                    index: 0,
                    first_instruction: 0,
                    instruction_count: 2,
                },
                Block {
                    index: 1,
                    first_instruction: 2,
                    instruction_count: 1,
                },
            ],
            instructions: vec![
                Instruction {
                    index: 0,
                    block: 0,
                    text: "mul r0.x".to_owned(),
                    source: Some(lampas_shader::debug::SourceLocation::new(
                        Some(file.to_owned()),
                        12,
                        3,
                    )),
                },
                Instruction {
                    index: 1,
                    block: 0,
                    text: "add r0.x".to_owned(),
                    source: Some(lampas_shader::debug::SourceLocation::new(
                        Some(file.to_owned()),
                        12,
                        9,
                    )),
                },
                Instruction {
                    index: 2,
                    block: 1,
                    text: "mov r0.y".to_owned(),
                    source: Some(lampas_shader::debug::SourceLocation::new(
                        Some(file.to_owned()),
                        14,
                        2,
                    )),
                },
            ],
        },
        counters: Counters {
            blocks: vec![8, 3],
            instructions: vec![8, 8, 3],
        },
    };
    let text = shader_instrumentation_text(1, 9, &report);
    assert!(text.contains(
        "instruction index=0 block=0 count=8 text=\"mul r0.x\" source=shaders/probe.hlsl:12:3"
    ));
    assert!(text.contains("source file=shaders/probe.hlsl line=12 executions=8 instructions=16"));
    assert!(text.contains("source file=shaders/probe.hlsl line=14 executions=3 instructions=3"));
    let view = serde_json::to_value(shader_instrumentation_view(1, 9, &report)).unwrap();
    assert_eq!(view["instructions"][0]["source"]["file"], file);
    assert_eq!(view["instructions"][0]["source"]["line"], 12);
    assert_eq!(view["source_lines"][0]["file"], file);
    assert_eq!(view["source_lines"][0]["line"], 12);
    assert_eq!(view["source_lines"][0]["executions"], 8);
    assert_eq!(view["source_lines"][0]["instructions"], 16);
    assert_eq!(view["source_lines"][1]["line"], 14);
    assert_eq!(view["source_lines"][1]["executions"], 3);
}
