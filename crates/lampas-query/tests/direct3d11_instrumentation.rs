use lampas_core::ObjectId;
use lampas_direct3d::windows::D3D11ShaderInstrumentationReport;
use lampas_query::adapter::direct3d11::{shader_instrumentation_text, shader_instrumentation_view};
use lampas_shader::counts::{Block, Counters, Instruction, Plan};
use lampas_shader::trace::TraceStage;

#[test]
fn direct3d11_shader_instrumentation_text_lists_blocks_and_instruction_counts() {
    let report = D3D11ShaderInstrumentationReport {
        shader: ObjectId::from_raw(5),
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
    assert!(
        text.contains(
            "instrumentation frame 1 event 9 stage vertex shader 5 blocks 2 instructions 3"
        )
    );
    assert!(text.contains("block index=0 count=18 firstInstruction=0 instructions=1"));
    assert!(text.contains("block index=1 count=9 firstInstruction=1 instructions=2"));
    assert!(text.contains("instruction index=0 block=0 count=18 text=\"if @4\""));
    assert!(text.contains("instruction index=1 block=1 count=9 text=\"mov r0.x\""));
    assert!(text.contains("instruction index=2 block=1 count=9 text=\"ret @12\""));
    let view = serde_json::to_value(shader_instrumentation_view(1, 9, &report)).unwrap();
    assert_eq!(view["frame"], 1);
    assert_eq!(view["event"], 9);
    assert_eq!(view["stage"], "vertex");
    assert!(view["pipeline"].is_null());
    assert_eq!(view["shader"], 5);
    assert_eq!(view["shader_object"], false);
    assert_eq!(view["blocks"][0]["count"], 18);
    assert_eq!(view["instructions"][0]["text"], "if @4");
}
