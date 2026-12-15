use lampas_shader::bda::{BdaUse, classify};
use rspirv::spirv::{Capability, ExecutionModel, Op, StorageClass};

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

fn module(capabilities: &[Capability]) -> Vec<u32> {
    let mut words = vec![0x0723_0203, 0x0001_0000, 0, 100, 0];
    for capability in capabilities {
        words.extend(inst(Op::Capability, &[*capability as u32]));
    }
    words.extend(inst(Op::MemoryModel, &[0, 1]));
    let mut entry = vec![ExecutionModel::GLCompute as u32, 1];
    entry.extend(pack_name("main"));
    words.extend(inst(Op::EntryPoint, &entry));
    words
}

fn module_with_store(storage: StorageClass) -> Vec<u32> {
    let mut words = module(&[
        Capability::Shader,
        Capability::PhysicalStorageBufferAddresses,
    ]);
    words.extend(inst(Op::TypeVoid, &[2]));
    words.extend(inst(Op::TypeInt, &[3, 32, 0]));
    words.extend(inst(Op::TypeFunction, &[4, 2]));
    words.extend(inst(Op::Constant, &[3, 6, 7]));
    words.extend(inst(Op::TypePointer, &[5, storage as u32, 3]));
    words.extend(inst(Op::Variable, &[5, 7, storage as u32]));
    words.extend(inst(Op::Function, &[2, 1, 0, 4]));
    words.extend(inst(Op::Label, &[8]));
    words.extend(inst(Op::Store, &[7, 6]));
    words.extend(inst(Op::Return, &[]));
    words.extend(inst(Op::FunctionEnd, &[]));
    words
}

#[test]
fn bda_classify_tracks_physical_pointer_writes_and_fails_safe_on_invalid_modules() {
    assert_eq!(classify(&[]), BdaUse::Writes);
    assert_eq!(classify(&[0xDEAD_BEEF]), BdaUse::Writes);
    assert_eq!(classify(&[0x0723_0203, 0x0001_0000]), BdaUse::Writes);
    assert_eq!(classify(&module(&[Capability::Shader])), BdaUse::Never);
    assert_eq!(
        classify(&module(&[
            Capability::Shader,
            Capability::PhysicalStorageBufferAddresses
        ])),
        BdaUse::Never
    );
    assert_eq!(
        classify(&module_with_store(StorageClass::Uniform)),
        BdaUse::Never
    );
    assert_eq!(
        classify(&module_with_store(StorageClass::PhysicalStorageBuffer)),
        BdaUse::Writes
    );
}
