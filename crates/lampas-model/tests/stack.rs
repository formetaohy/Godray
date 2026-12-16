use lampas_core::{CallStack, ObjectId, StackFrame};
use lampas_model::Record as VulkanRecord;
use lampas_model::direct3d as md;
use lampas_model::direct3d11 as md11;
use lampas_model::metal as mm;

fn stack(module: &str, offset: u64) -> CallStack {
    CallStack {
        frames: vec![
            StackFrame {
                module: module.to_owned(),
                offset,
            },
            StackFrame {
                module: "renderer.dll".to_owned(),
                offset: 0x4a2,
            },
        ],
    }
}

fn round_trip<T: std::fmt::Debug>(
    record: T,
    chunk: lampas_format::ChunkId,
    encode: impl Fn(&T) -> Vec<u8>,
    decode: impl FnOnce(lampas_format::ChunkId, &[u8]) -> T,
) {
    let encoded = encode(&record);
    let decoded = decode(chunk, &encoded);
    assert_eq!(encode(&decoded), encoded);
}

#[test]
fn stack_records_round_trip_for_every_graphics_api() {
    let resource = ObjectId::from_raw(7);
    let vulkan = VulkanRecord::CallStack {
        id: 1,
        stack: stack("game.exe", 0x1200),
    };
    round_trip(
        vulkan,
        lampas_format::ids::CALL_STACK,
        |record| record.encode().unwrap(),
        |chunk, data| VulkanRecord::decode(chunk, data).unwrap(),
    );
    let vulkan = VulkanRecord::ResourceStack { resource, stack: 1 };
    round_trip(
        vulkan,
        lampas_format::ids::RESOURCE_STACK,
        |record| record.encode().unwrap(),
        |chunk, data| VulkanRecord::decode(chunk, data).unwrap(),
    );
    let vulkan = VulkanRecord::CommandStack {
        recording: 3,
        command: 5,
        stack: 2,
    };
    round_trip(
        vulkan,
        lampas_format::ids::COMMAND_STACK,
        |record| record.encode().unwrap(),
        |chunk, data| VulkanRecord::decode(chunk, data).unwrap(),
    );

    let d3d12 = md::Record::CallStack {
        id: 2,
        stack: stack("probe.exe", 0x99),
    };
    round_trip(
        d3d12,
        lampas_format::ids::CALL_STACK,
        |record| record.encode().unwrap(),
        |chunk, data| md::Record::decode(chunk, data).unwrap(),
    );
    let d3d12 = md::Record::EventStacks {
        frame: 4,
        first: 3,
        stacks: vec![1, 0, 2],
    };
    round_trip(
        d3d12,
        lampas_format::ids::EVENT_STACKS,
        |record| record.encode().unwrap(),
        |chunk, data| md::Record::decode(chunk, data).unwrap(),
    );
    let d3d11 = md11::Record::ResourceStack { resource, stack: 9 };
    round_trip(
        d3d11,
        lampas_format::ids::RESOURCE_STACK,
        |record| record.encode().unwrap(),
        |chunk, data| md11::Record::decode(chunk, data).unwrap(),
    );
    let d3d11 = md11::Record::EventStacks {
        frame: 1,
        first: 1,
        stacks: vec![0, 4],
    };
    round_trip(
        d3d11,
        lampas_format::ids::EVENT_STACKS,
        |record| record.encode().unwrap(),
        |chunk, data| md11::Record::decode(chunk, data).unwrap(),
    );
    let metal = mm::Record::CallStack {
        id: 3,
        stack: stack("metal-app", 0x10),
    };
    round_trip(
        metal,
        lampas_format::ids::CALL_STACK,
        |record| record.encode().unwrap(),
        |chunk, data| mm::Record::decode(chunk, data).unwrap(),
    );
    let metal = mm::Record::ResourceStack { resource, stack: 3 };
    round_trip(
        metal,
        lampas_format::ids::RESOURCE_STACK,
        |record| record.encode().unwrap(),
        |chunk, data| mm::Record::decode(chunk, data).unwrap(),
    );
}
