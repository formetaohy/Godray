use rspirv::spirv::Op;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct MemoryOperand {
    pub index: usize,
    pub read: bool,
    pub write: bool,
}

const READ_POINTER: [MemoryOperand; 1] = [MemoryOperand {
    index: 0,
    read: true,
    write: false,
}];
const WRITE_POINTER: [MemoryOperand; 1] = [MemoryOperand {
    index: 0,
    read: false,
    write: true,
}];
const ACCUMULATE_POINTER: [MemoryOperand; 1] = [MemoryOperand {
    index: 0,
    read: true,
    write: true,
}];
const VECTOR_MATRIX_READ: [MemoryOperand; 1] = [MemoryOperand {
    index: 2,
    read: true,
    write: false,
}];
const VECTOR_MATRIX_BIAS_READ: [MemoryOperand; 2] = [
    MemoryOperand {
        index: 2,
        read: true,
        write: false,
    },
    MemoryOperand {
        index: 5,
        read: true,
        write: false,
    },
];

pub(crate) fn memory_operands(opcode: Op) -> &'static [MemoryOperand] {
    match opcode {
        Op::CooperativeMatrixLoadKHR
        | Op::CooperativeMatrixLoadNV
        | Op::CooperativeVectorLoadNV
        | Op::CooperativeMatrixLoadTensorNV => &READ_POINTER,
        Op::CooperativeMatrixStoreKHR
        | Op::CooperativeMatrixStoreNV
        | Op::CooperativeVectorStoreNV
        | Op::CooperativeMatrixStoreTensorNV => &WRITE_POINTER,
        Op::CooperativeVectorOuterProductAccumulateNV
        | Op::CooperativeVectorReduceSumAccumulateNV => &ACCUMULATE_POINTER,
        Op::CooperativeVectorMatrixMulNV => &VECTOR_MATRIX_READ,
        Op::CooperativeVectorMatrixMulAddNV => &VECTOR_MATRIX_BIAS_READ,
        _ => &[],
    }
}

pub(crate) fn is_load(opcode: Op) -> bool {
    matches!(
        opcode,
        Op::CooperativeMatrixLoadKHR
            | Op::CooperativeMatrixLoadNV
            | Op::CooperativeVectorLoadNV
            | Op::CooperativeMatrixLoadTensorNV
    )
}

pub(crate) fn is_memory_opcode(opcode: Op) -> bool {
    !memory_operands(opcode).is_empty()
}

pub(crate) fn is_accumulate(opcode: Op) -> bool {
    matches!(
        opcode,
        Op::CooperativeVectorOuterProductAccumulateNV | Op::CooperativeVectorReduceSumAccumulateNV
    )
}
