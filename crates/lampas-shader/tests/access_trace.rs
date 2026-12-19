use lampas_shader::access::{Binding, BindingAccess, BindingClass};
use lampas_shader::access_trace::{
    self, AddressAccess, DynamicAccess, HEADER_BYTES, MAX_CAPACITY, RECORD_BYTES, decode_records,
    encode_records, instrument,
};
use lampas_shader::reflect::ShaderStage;
use lampas_shader::rewrite::load_module;
use rspirv::dr::Operand;
use rspirv::spirv::{Capability, Decoration, ExecutionMode, ExecutionModel, Op, StorageClass};

const HEADER: [u32; 5] = [0x0723_0203, 0x0001_0000, 0, 100, 0];

fn inst(op: Op, operands: &[u32]) -> Vec<u32> {
    let mut words = vec![((operands.len() as u32 + 1) << 16) | op as u32];
    words.extend_from_slice(operands);
    words
}

fn pack_name(name: &str) -> Vec<u32> {
    let mut bytes = name.as_bytes().to_vec();
    bytes.push(0);
    bytes.resize(bytes.len().div_ceil(4) * 4, 0);
    bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|chunk| u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]))
        .collect()
}

fn descriptor_array_module() -> Vec<u32> {
    let mut words = HEADER.to_vec();
    words.extend(inst(Op::Capability, &[Capability::Shader as u32]));
    words.extend(inst(
        Op::Capability,
        &[Capability::PhysicalStorageBufferAddresses as u32],
    ));
    words.extend(inst(
        Op::MemoryModel,
        &[
            rspirv::spirv::AddressingModel::Logical as u32,
            rspirv::spirv::MemoryModel::GLSL450 as u32,
        ],
    ));
    let mut entry = vec![ExecutionModel::GLCompute as u32, 1];
    entry.extend(pack_name("main"));
    entry.push(3);
    words.extend(inst(Op::EntryPoint, &entry));
    words.extend(inst(
        Op::ExecutionMode,
        &[1, ExecutionMode::LocalSize as u32, 1, 1, 1],
    ));
    words.extend(inst(
        Op::Decorate,
        &[10, Decoration::DescriptorSet as u32, 0],
    ));
    words.extend(inst(Op::Decorate, &[10, Decoration::Binding as u32, 3]));
    // types: 2 void, 4 uint, 5 function, 6 struct, 7 constant 4, 8 array, 9 pointer storage, 10 variable
    words.extend(inst(Op::TypeVoid, &[2]));
    words.extend(inst(Op::TypeInt, &[4, 32, 0]));
    words.extend(inst(Op::TypeFunction, &[5, 2]));
    words.extend(inst(Op::TypeStruct, &[6, 4]));
    words.extend(inst(Op::Constant, &[4, 7, 4]));
    words.extend(inst(Op::TypeArray, &[8, 6, 7]));
    words.extend(inst(
        Op::TypePointer,
        &[9, StorageClass::StorageBuffer as u32, 8],
    ));
    words.extend(inst(
        Op::Variable,
        &[9, 10, StorageClass::StorageBuffer as u32],
    ));
    // pointer to uint in storage buffer for access chain result
    words.extend(inst(
        Op::TypePointer,
        &[11, StorageClass::StorageBuffer as u32, 4],
    ));
    words.extend(inst(Op::Constant, &[4, 12, 0]));
    words.extend(inst(Op::Constant, &[4, 13, 1]));
    // BDA pointer: 14 u64, 15 constant address, 16 physical pointer to uint, 17 constant false
    words.extend(inst(Op::TypeInt, &[14, 64, 0]));
    words.extend(inst(Op::Constant, &[14, 15, 0x1000, 0]));
    words.extend(inst(
        Op::TypePointer,
        &[16, StorageClass::PhysicalStorageBuffer as u32, 4],
    ));
    words.extend(inst(Op::Function, &[2, 1, 0, 5]));
    words.extend(inst(Op::Label, &[20]));
    // dynamic index = 1 + 1 = 2
    words.extend(inst(Op::IAdd, &[4, 21, 13, 13]));
    words.extend(inst(Op::AccessChain, &[11, 22, 10, 21, 12]));
    words.extend(inst(Op::Load, &[4, 23, 22]));
    words.extend(inst(Op::Store, &[22, 23]));
    // BDA read and write at constant address
    words.extend(inst(Op::ConvertUToPtr, &[16, 24, 15]));
    words.extend(inst(Op::Load, &[4, 25, 24]));
    words.extend(inst(Op::Store, &[24, 25]));
    words.extend(inst(Op::Return, &[]));
    words.extend(inst(Op::FunctionEnd, &[]));
    words
}

#[test]
fn instrument_rejects_out_of_range_capacity() {
    let words = descriptor_array_module();
    for capacity in [0, MAX_CAPACITY + 1] {
        let error = instrument(&words, ShaderStage::Compute, None, capacity).unwrap_err();
        assert!(
            matches!(
                error,
                lampas_shader::Error::AccessTraceCapacity {
                    capacity: value,
                    max: MAX_CAPACITY,
                } if value == capacity
            ),
            "{error}"
        );
    }
}

#[test]
fn spirv_access_trace_instruments_descriptor_elements_and_device_addresses() {
    let words = descriptor_array_module();
    let instrumented = instrument(&words, ShaderStage::Compute, None, 8).unwrap();
    assert_eq!(
        instrumented.sites, 4,
        "load+store binding and BDA read+write"
    );
    assert_eq!(instrumented.spec_id, 63);
    assert!(instrumented.spirv.len() > words.len());
    let module = load_module(&instrumented.spirv).expect("instrumented module parses");
    let capabilities: Vec<Capability> = module
        .capabilities
        .iter()
        .filter_map(|instruction| match instruction.operands.as_slice() {
            [Operand::Capability(capability)] => Some(*capability),
            _ => None,
        })
        .collect();
    assert!(capabilities.contains(&Capability::PhysicalStorageBufferAddresses));
    assert!(capabilities.contains(&Capability::Int64));
    assert!(module.annotations.iter().any(|instruction| {
        matches!(
            instruction.operands.as_slice(),
            [
                Operand::IdRef(_),
                Operand::Decoration(Decoration::SpecId),
                Operand::LiteralBit32(63)
            ]
        )
    }));
    let has_atomic = module.functions.iter().any(|function| {
        function.blocks.iter().any(|block| {
            block
                .instructions
                .iter()
                .any(|instruction| instruction.class.opcode == Op::AtomicIAdd)
        })
    });
    assert!(
        has_atomic,
        "instrumented shader must count records atomically"
    );
}

#[test]
fn decode_records_merges_roles_ranges_and_reports_truncation() {
    let read = BindingAccess::from_bools(true, false);
    let write = BindingAccess::from_bools(false, true);
    let read_write = BindingAccess::from_bools(true, true);
    let key = Binding::new(BindingClass::UnorderedAccess, 0, 3);
    let records = vec![
        (ShaderStage::Compute, read, key, Some(2), None),
        (ShaderStage::Compute, write, key, Some(2), None),
        (ShaderStage::Compute, write, key, Some(1), None),
        (ShaderStage::Compute, read, key, Some(3), Some((0x1000, 4))),
        (ShaderStage::Compute, write, key, Some(3), Some((0x1004, 8))),
        (
            ShaderStage::Fragment,
            read,
            Binding::new(BindingClass::ShaderResource, 1, 4),
            Some(u32::MAX),
            None,
        ),
    ];
    let bytes = encode_records(&records, 16);
    let decoded = decode_records(&bytes, 16).unwrap();
    assert!(!decoded.truncated);
    assert_eq!(decoded.total, 6);
    assert!(
        !decoded.complete(),
        "unknown element index makes access incomplete"
    );
    let compute = decoded.stage(ShaderStage::Compute).unwrap();
    assert!(compute.complete() || compute.unresolved);
    assert_eq!(compute.binding_access(key, 2), Some(read_write));
    assert_eq!(compute.binding_access(key, 1), Some(write));
    assert_eq!(compute.binding_access(key, 0), None);
    assert_eq!(compute.binding_elements(key), vec![1, 2]);
    assert_eq!(
        compute.addresses,
        vec![AddressAccess {
            address: 0x1000,
            size: 12,
            access: read_write,
        }]
    );
    let fragment = decoded.stage(ShaderStage::Fragment).unwrap();
    assert!(fragment.unresolved);
    assert_eq!(
        fragment.binding_elements(Binding::new(BindingClass::ShaderResource, 1, 4)),
        vec![u32::MAX]
    );

    let truncated = decode_records(&bytes, 2).unwrap();
    assert!(truncated.truncated);
    assert_eq!(truncated.total, 6);
    let compute = truncated.stage(ShaderStage::Compute).unwrap();
    assert!(!compute.complete());
    assert_eq!(compute.binding_access(key, 2), Some(read_write));
    assert_eq!(compute.bindings.len(), 1);
}

#[test]
fn decode_records_validates_buffer_size_and_kind() {
    let error = decode_records(&[0u8; 8], 1).unwrap_err();
    assert!(
        matches!(
            error,
            lampas_shader::Error::AccessTraceBuffer {
                bytes: 8,
                capacity: 1,
                needed,
            } if needed == (HEADER_BYTES + RECORD_BYTES) as usize
        ),
        "{error}"
    );
    let mut bytes = encode_records(
        &[(
            ShaderStage::Compute,
            BindingAccess::from_bools(true, false),
            Binding::new(BindingClass::UnorderedAccess, 0, 0),
            Some(0),
            None,
        )],
        1,
    );
    bytes[HEADER_BYTES as usize..HEADER_BYTES as usize + 4].copy_from_slice(&99u32.to_le_bytes());
    let error = decode_records(&bytes, 1).unwrap_err();
    assert!(matches!(
        error,
        lampas_shader::Error::AccessTraceRecord { slot: 0, kind: 99 }
    ));
    let empty: DynamicAccess = access_trace::decode_records(&encode_records(&[], 4), 4).unwrap();
    assert!(empty.stages.is_empty());
    assert!(empty.complete());
}
