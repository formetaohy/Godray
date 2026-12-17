use lampas_core::ObjectId;
use lampas_direct3d::windows::{
    InstrumentationEvent, InstrumentationReport, ShaderInstrumentationReport, ValidationReport,
};
use lampas_query::adapter::direct3d::{instrumentation_text, shader_instrumentation_text};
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
                },
                Instruction {
                    index: 1,
                    block: 1,
                    text: "mov r0.x".to_owned(),
                },
                Instruction {
                    index: 2,
                    block: 1,
                    text: "ret @12".to_owned(),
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
}
