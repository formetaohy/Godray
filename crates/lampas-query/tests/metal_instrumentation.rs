use lampas_core::ObjectId;
use lampas_metal::instrumentation::InstrumentationReport;
use lampas_query::adapter::metal::{shader_instrumentation_text, shader_instrumentation_view};
use lampas_shader::counts::{Block, Counters, Instruction, Plan};
use lampas_shader::trace::TraceStage;

#[test]
fn metal_shader_instrumentation_text_lists_blocks_and_counts() {
    let report = InstrumentationReport {
        pipeline: ObjectId::from_raw(7),
        shader: ObjectId::from_raw(3),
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
                    text: "float x = p.x;".to_owned(),
                    source: None,
                },
                Instruction {
                    index: 1,
                    block: 0,
                    text: "if (x > 0.5)".to_owned(),
                    source: None,
                },
                Instruction {
                    index: 2,
                    block: 1,
                    text: "x = 1.0;".to_owned(),
                    source: None,
                },
            ],
        },
        counters: Counters {
            blocks: vec![12, 3],
            instructions: vec![12, 12, 3],
        },
    };
    let text = shader_instrumentation_text(1, 5, &report);
    assert!(text.contains(
        "instrumentation frame 1 event 5 stage fragment pipeline 7 shader 3 blocks 2 instructions 3"
    ));
    assert!(text.contains("block index=0 count=12 firstInstruction=0 instructions=2"));
    assert!(text.contains("block index=1 count=3 firstInstruction=2 instructions=1"));
    assert!(text.contains("instruction index=2 block=1 count=3 text=\"x = 1.0;\""));
    let view = serde_json::to_value(shader_instrumentation_view(1, 5, &report)).unwrap();
    assert_eq!(view["frame"], 1);
    assert_eq!(view["event"], 5);
    assert_eq!(view["stage"], "fragment");
    assert_eq!(view["pipeline"], 7);
    assert_eq!(view["shader"], 3);
    assert_eq!(view["shader_object"], false);
    assert_eq!(view["blocks"][1]["count"], 3);
    assert_eq!(view["instructions"][2]["block"], 1);
}
