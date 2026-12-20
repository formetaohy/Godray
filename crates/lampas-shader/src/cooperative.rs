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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ComponentFormat {
    pub code: u32,
    pub name: &'static str,
    pub bits: u32,
    pub packed: bool,
}

const COMPONENTS: [ComponentFormat; 15] = [
    ComponentFormat {
        code: 0,
        name: "float16",
        bits: 16,
        packed: false,
    },
    ComponentFormat {
        code: 1,
        name: "float32",
        bits: 32,
        packed: false,
    },
    ComponentFormat {
        code: 2,
        name: "float64",
        bits: 64,
        packed: false,
    },
    ComponentFormat {
        code: 3,
        name: "int8",
        bits: 8,
        packed: false,
    },
    ComponentFormat {
        code: 4,
        name: "int16",
        bits: 16,
        packed: false,
    },
    ComponentFormat {
        code: 5,
        name: "int32",
        bits: 32,
        packed: false,
    },
    ComponentFormat {
        code: 6,
        name: "int64",
        bits: 64,
        packed: false,
    },
    ComponentFormat {
        code: 7,
        name: "uint8",
        bits: 8,
        packed: false,
    },
    ComponentFormat {
        code: 8,
        name: "uint16",
        bits: 16,
        packed: false,
    },
    ComponentFormat {
        code: 9,
        name: "uint32",
        bits: 32,
        packed: false,
    },
    ComponentFormat {
        code: 10,
        name: "uint64",
        bits: 64,
        packed: false,
    },
    ComponentFormat {
        code: 1000491000,
        name: "int8_packed",
        bits: 8,
        packed: true,
    },
    ComponentFormat {
        code: 1000491001,
        name: "uint8_packed",
        bits: 8,
        packed: true,
    },
    ComponentFormat {
        code: 1000491002,
        name: "float_e4m3",
        bits: 8,
        packed: false,
    },
    ComponentFormat {
        code: 1000491003,
        name: "float_e5m2",
        bits: 8,
        packed: false,
    },
];

pub fn component_format(code: u32) -> Option<ComponentFormat> {
    COMPONENTS.iter().copied().find(|entry| entry.code == code)
}

pub const fn usage_name(usage: u32) -> &'static str {
    match usage {
        0 => "a",
        1 => "b",
        2 => "accumulator",
        _ => "unknown",
    }
}

pub const fn scope_name(scope: u32) -> &'static str {
    match scope {
        0 => "cross-device",
        1 => "device",
        2 => "workgroup",
        3 => "subgroup",
        4 => "invocation",
        5 => "queue-family",
        6 => "shader-call",
        _ => "unknown",
    }
}
