#[derive(Clone, Debug, PartialEq)]
pub enum Type {
    Void,
    Half,
    BFloat,
    Float,
    Double,
    X86Fp80,
    Fp128,
    PpcFp128,
    Label,
    Metadata,
    Token,
    Integer(u32),
    Pointer {
        address_space: u32,
    },
    TypedPointer {
        pointee: u32,
        address_space: u32,
    },
    Vector {
        count: u64,
        element: u32,
        scalable: bool,
    },
    Array {
        count: u64,
        element: u32,
    },
    Struct {
        name: String,
        packed: bool,
        elements: Vec<u32>,
        opaque: bool,
    },
    Function {
        vararg: bool,
        result: u32,
        params: Vec<u32>,
    },
    Target {
        name: String,
        type_params: Vec<u32>,
        int_params: Vec<u32>,
    },
    Other(u32),
}

impl Type {
    pub fn is_void(&self) -> bool {
        matches!(self, Type::Void)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Constant {
    Undef,
    Poison,
    Null,
    Integer {
        value: i64,
        width: u32,
    },
    WideInteger {
        limbs: Vec<u64>,
        width: u32,
    },
    Float {
        bits: u64,
        width: u32,
    },
    Aggregate {
        elements: Vec<u64>,
    },
    Data {
        elements: Vec<u64>,
        element_type: u32,
    },
    ZeroString {
        bytes: Vec<u8>,
        nul: bool,
    },
    Binop {
        opcode: u64,
        flags: u64,
        operands: [u64; 2],
    },
    Unop {
        opcode: u64,
        operand: u64,
    },
    Cast {
        opcode: u64,
        operand: u64,
    },
    Gep {
        flags: u64,
        pointee_type: u32,
        operands: Vec<u64>,
    },
    Select {
        operands: [u64; 3],
    },
    ExtractElement {
        vector: u64,
        index: u64,
    },
    InsertElement {
        operands: [u64; 3],
    },
    ShuffleVector {
        operands: [u64; 3],
    },
    Cmp {
        predicate: u64,
        operands: [u64; 2],
    },
    BlockAddress {
        function: u64,
        block: u64,
    },
    DsoLocalEquivalent {
        value: u64,
    },
    NoCfi {
        value: u64,
    },
    InlineAsm {
        flags: u64,
        asm: String,
        constraints: String,
    },
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GlobalKind {
    Function,
    Variable,
    Alias,
    IFunc,
}

#[derive(Clone, Debug, PartialEq)]
pub struct GlobalValue {
    pub kind: GlobalKind,
    pub name: String,
    pub type_id: u32,
    pub constant: bool,
    pub initializer: Option<u64>,
    pub linkage: u64,
    pub visibility: u64,
    pub unnamed_addr: u64,
    pub thread_local: u64,
    pub alignment: u64,
    pub section: Option<usize>,
    pub dll_storage: u64,
    pub comdat: Option<usize>,
    pub attributes: u64,
    pub dso_local: u64,
    pub is_proto: bool,
    pub calling_convention: u64,
    pub aliasee: u64,
    pub address_space: u32,
    pub metadata: Vec<(u32, u32)>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ValueKind {
    Global(usize),
    Constant(Constant),
    Argument,
    Instruction,
    Forward,
}

#[derive(Clone, Debug, PartialEq)]
pub enum BinopKind {
    Add,
    Sub,
    Mul,
    Udiv,
    Sdiv,
    Urem,
    Srem,
    Shl,
    Lshr,
    Ashr,
    And,
    Or,
    Xor,
    FAdd,
    FSub,
    FMul,
    FDiv,
    FRem,
    Unknown(u64),
}

pub fn decode_binop(encoded: u64, floating: bool) -> BinopKind {
    if floating {
        return match encoded {
            0 => BinopKind::FAdd,
            1 => BinopKind::FSub,
            2 => BinopKind::FMul,
            4 => BinopKind::FDiv,
            6 => BinopKind::FRem,
            other => BinopKind::Unknown(other),
        };
    }
    match encoded {
        0 => BinopKind::Add,
        1 => BinopKind::Sub,
        2 => BinopKind::Mul,
        3 => BinopKind::Udiv,
        4 => BinopKind::Sdiv,
        5 => BinopKind::Urem,
        6 => BinopKind::Srem,
        7 => BinopKind::Shl,
        8 => BinopKind::Lshr,
        9 => BinopKind::Ashr,
        10 => BinopKind::And,
        11 => BinopKind::Or,
        12 => BinopKind::Xor,
        other => BinopKind::Unknown(other),
    }
}

pub fn binop_name(kind: &BinopKind) -> &'static str {
    match kind {
        BinopKind::Add => "add",
        BinopKind::Sub => "sub",
        BinopKind::Mul => "mul",
        BinopKind::Udiv => "udiv",
        BinopKind::Sdiv => "sdiv",
        BinopKind::Urem => "urem",
        BinopKind::Srem => "srem",
        BinopKind::Shl => "shl",
        BinopKind::Lshr => "lshr",
        BinopKind::Ashr => "ashr",
        BinopKind::And => "and",
        BinopKind::Or => "or",
        BinopKind::Xor => "xor",
        BinopKind::FAdd => "fadd",
        BinopKind::FSub => "fsub",
        BinopKind::FMul => "fmul",
        BinopKind::FDiv => "fdiv",
        BinopKind::FRem => "frem",
        BinopKind::Unknown(_) => "binop?",
    }
}

pub fn cast_name(opcode: u64) -> &'static str {
    match opcode {
        0 => "trunc",
        1 => "zext",
        2 => "sext",
        3 => "fptoui",
        4 => "fptosi",
        5 => "uitofp",
        6 => "sitofp",
        7 => "fptrunc",
        8 => "fpext",
        9 => "ptrtoint",
        10 => "inttoptr",
        11 => "bitcast",
        12 => "addrspacecast",
        _ => "cast?",
    }
}

pub fn predicate_name(encoded: u64, floating: bool) -> &'static str {
    if floating {
        return match encoded {
            0 => "false",
            1 => "oeq",
            2 => "ogt",
            3 => "oge",
            4 => "olt",
            5 => "ole",
            6 => "one",
            7 => "ord",
            8 => "uno",
            9 => "ueq",
            10 => "ugt",
            11 => "uge",
            12 => "ult",
            13 => "ule",
            14 => "une",
            _ => "true",
        };
    }
    match encoded {
        32 => "eq",
        33 => "ne",
        34 => "ugt",
        35 => "uge",
        36 => "ult",
        37 => "ule",
        38 => "sgt",
        39 => "sge",
        40 => "slt",
        41 => "sle",
        _ => "pred?",
    }
}

pub fn ordering_name(encoded: u64) -> &'static str {
    match encoded {
        1 => "unordered",
        2 => "monotonic",
        3 => "acquire",
        4 => "release",
        5 => "acq_rel",
        6 => "seq_cst",
        _ => "notatomic",
    }
}

pub fn rmw_name(encoded: u64) -> &'static str {
    match encoded & 0x1f {
        0 => "xchg",
        1 => "add",
        2 => "sub",
        3 => "and",
        4 => "nand",
        5 => "or",
        6 => "xor",
        7 => "max",
        8 => "min",
        9 => "umax",
        10 => "umin",
        11 => "fadd",
        12 => "fsub",
        13 => "fmax",
        14 => "fmin",
        15 => "uinc_wrap",
        16 => "udec_wrap",
        17 => "usub_cond",
        18 => "usub_sat",
        _ => "rmw?",
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Instruction {
    Binop {
        kind: BinopKind,
        flags: u64,
        result_type: u32,
        operands: [u32; 2],
    },
    Unop {
        opcode: u64,
        flags: u64,
        result_type: u32,
        operand: u32,
    },
    Cast {
        opcode: u64,
        flags: u64,
        source_ty: u32,
        operand: u32,
        result_ty: u32,
    },
    Gep {
        flags: u64,
        pointee_ty: u32,
        result_type: u32,
        operands: Vec<u32>,
    },
    ExtractValue {
        aggregate: u32,
        indices: Vec<u64>,
        result_ty: u32,
    },
    InsertValue {
        aggregate: u32,
        inserted: u32,
        indices: Vec<u64>,
        result_ty: u32,
    },
    Select {
        cond: u32,
        true_value: u32,
        false_value: u32,
        result_ty: u32,
        flags: u64,
    },
    ExtractElement {
        vector: u32,
        index: u32,
        result_ty: u32,
    },
    InsertElement {
        vector: u32,
        element: u32,
        index: u32,
        result_ty: u32,
    },
    ShuffleVector {
        first: u32,
        second: u32,
        mask: u32,
        result_ty: u32,
    },
    Cmp {
        predicate: u64,
        flags: u64,
        operands: [u32; 2],
        operand_ty: u32,
        result_ty: u32,
        floating: bool,
    },
    Ret {
        operand: Option<u32>,
    },
    Br {
        targets: Vec<u32>,
        condition: Option<u32>,
    },
    Switch {
        condition: u32,
        default: u32,
        cases: Vec<(u32, u32)>,
    },
    IndirectBr {
        address: u32,
        targets: Vec<u32>,
    },
    Invoke {
        calling_convention: u64,
        normal: u32,
        unwind: u32,
        function_ty: u32,
        callee: u32,
        args: Vec<u32>,
        varargs: Vec<u32>,
    },
    Resume {
        operand: u32,
    },
    Unreachable,
    Phi {
        result_ty: u32,
        flags: u64,
        incoming: Vec<(u32, u32)>,
    },
    LandingPad {
        result_ty: u32,
        cleanup: bool,
        clauses: Vec<(u64, u32)>,
    },
    Alloca {
        ty: u32,
        size_ty: u32,
        size: u64,
        alignment: u64,
        in_alloca: bool,
        swift_error: bool,
        address_space: u64,
        result_ty: u32,
    },
    Load {
        result_ty: u32,
        pointer: u32,
        alignment: u64,
        volatile: bool,
        ordering: u64,
        syncscope: u64,
    },
    Store {
        value: u32,
        pointer: u32,
        alignment: u64,
        volatile: bool,
        ordering: u64,
        syncscope: u64,
    },
    CmpXchg {
        pointer: u32,
        comparison: u32,
        value: u32,
        value_ty: u32,
        volatile: bool,
        success_ordering: u64,
        syncscope: u64,
        failure_ordering: u64,
        weak: bool,
        alignment: u64,
    },
    AtomicRmw {
        operation: u64,
        pointer: u32,
        value: u32,
        value_ty: u32,
        volatile: bool,
        ordering: u64,
        syncscope: u64,
        alignment: u64,
    },
    Fence {
        ordering: u64,
        syncscope: u64,
    },
    Call {
        calling_convention: u64,
        tail_kind: u64,
        fast_math: u64,
        function_ty: u32,
        callee: u32,
        args: Vec<u32>,
        varargs: Vec<u32>,
    },
    CallBr {
        calling_convention: u64,
        default_dest: u32,
        indirect: Vec<u32>,
        function_ty: u32,
        callee: u32,
        args: Vec<u32>,
    },
    VaArg {
        list: u32,
        result_ty: u32,
    },
    Freeze {
        operand: u32,
        result_ty: u32,
    },
    CatchPad {
        catch: bool,
        parent: u32,
        args: Vec<u32>,
    },
    CleanupRet {
        pad: u32,
        unwind: Option<u32>,
    },
    CatchRet {
        pad: u32,
        target: u32,
    },
    CatchSwitch {
        parent: u32,
        handlers: Vec<u32>,
        unwind: Option<u32>,
    },
    BitInsert {
        operands: [u32; 3],
        result_ty: u32,
    },
    BitExtract {
        operands: [u32; 2],
        result_ty: u32,
    },
    Unknown {
        code: u32,
    },
}

impl Instruction {
    pub fn is_terminator(&self) -> bool {
        matches!(
            self,
            Instruction::Ret { .. }
                | Instruction::Br { .. }
                | Instruction::Switch { .. }
                | Instruction::IndirectBr { .. }
                | Instruction::Invoke { .. }
                | Instruction::Resume { .. }
                | Instruction::Unreachable
                | Instruction::CleanupRet { .. }
                | Instruction::CatchRet { .. }
                | Instruction::CatchSwitch { .. }
                | Instruction::CallBr { .. }
        )
    }
}

#[derive(Clone, Debug, Default)]
pub struct Module {
    pub types: Vec<Type>,
    pub value_kinds: Vec<ValueKind>,
    pub value_types: Vec<u32>,
    pub globals: Vec<GlobalValue>,
    pub constants: Vec<ConstantEntry>,
    pub triple: String,
    pub datalayout: String,
    pub source_filename: String,
    pub module_asm: String,
    pub sections: Vec<String>,
    pub comdats: Vec<Comdat>,
    pub metadata: Metadata,
    pub functions: Vec<FunctionBody>,
    pub attribute_lists: Vec<Vec<u64>>,
    pub attribute_groups: Vec<Vec<u64>>,
    pub version: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ConstantEntry {
    pub ty: u32,
    pub constant: Constant,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Comdat {
    pub name: String,
    pub kind: u64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Metadata {
    pub strings: Vec<String>,
    pub items: Vec<MetadataItem>,
    pub named: Vec<(String, Vec<MdRef>)>,
    pub refs: Vec<MdRef>,
}

impl Metadata {
    pub fn string_id(&mut self, text: &str) -> u32 {
        if let Some(index) = self.strings.iter().position(|entry| entry == text) {
            return index as u32;
        }
        self.strings.push(text.to_owned());
        self.strings.len() as u32 - 1
    }

    pub fn node(&mut self, operands: Vec<MdRef>) -> u32 {
        self.items.push(MetadataItem::Node {
            distinct: false,
            operands,
        });
        self.items.len() as u32 - 1
    }

    pub fn distinct_node(&mut self, operands: Vec<MdRef>) -> u32 {
        self.items.push(MetadataItem::Node {
            distinct: true,
            operands,
        });
        self.items.len() as u32 - 1
    }

    pub fn value(&mut self, ty: u32, value: u32) -> u32 {
        self.items.push(MetadataItem::Value { ty, value });
        self.items.len() as u32 - 1
    }

    pub fn resolve(&self, reference: MdRef) -> Option<&MetadataItem> {
        match reference {
            MdRef::Item(index) => self.items.get(index as usize),
            MdRef::String(_) => None,
            MdRef::Null => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MdRef {
    Null,
    String(u32),
    Item(u32),
}

#[derive(Clone, Debug, PartialEq)]
pub enum MetadataItem {
    Value {
        ty: u32,
        value: u32,
    },
    Node {
        distinct: bool,
        operands: Vec<MdRef>,
    },
    Other {
        code: u32,
        fields: Vec<u64>,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct FunctionBody {
    pub slot: u32,
    pub first_local: u32,
    pub block_count: u32,
    pub local_constants: Vec<ConstantEntry>,
    pub local_kinds: Vec<ValueKind>,
    pub local_types: Vec<u32>,
    pub instructions: Vec<Instruction>,
    pub instruction_values: Vec<Option<u32>>,
    pub instruction_sources: Vec<Option<crate::debug::SourceLocation>>,
    pub value_names: Vec<(u32, String)>,
    pub block_names: Vec<(u32, String)>,
}

impl Module {
    pub fn module_value_count(&self) -> u32 {
        (self.globals.len() + self.constants.len()) as u32
    }

    pub fn global(&self, id: u32) -> Option<&GlobalValue> {
        if (id as usize) < self.globals.len() {
            self.globals.get(id as usize)
        } else {
            None
        }
    }

    pub fn module_constant(&self, id: u32) -> Option<&Constant> {
        let index = (id as usize).checked_sub(self.globals.len())?;
        self.constants.get(index).map(|entry| &entry.constant)
    }

    pub fn integer_value(&self, id: u32) -> Option<i64> {
        if let Some(Constant::Integer { value, .. }) = self.module_constant(id) {
            return Some(*value);
        }
        if let Some(global) = self.global(id)
            && global.kind == GlobalKind::Variable
            && let Some(init) = global.initializer
            && let Ok(init) = u32::try_from(init)
        {
            return self.integer_value(init);
        }
        None
    }

    pub fn value_type(&self, body: Option<&FunctionBody>, id: u32) -> Option<u32> {
        let count = self.module_value_count();
        if id < count {
            return self.value_types.get(id as usize).copied();
        }
        body.and_then(|body| body.local_types.get((id - count) as usize).copied())
    }

    pub fn function_type(&self, global: &GlobalValue) -> Option<&Type> {
        self.types.get(global.type_id as usize)
    }

    pub fn function_body(&self, global_index: usize) -> Option<&FunctionBody> {
        self.functions
            .iter()
            .find(|body| body.slot as usize == global_index)
    }

    pub fn function_body_mut(&mut self, global_index: usize) -> Option<&mut FunctionBody> {
        self.functions
            .iter_mut()
            .find(|body| body.slot as usize == global_index)
    }

    pub fn type_index(&self, ty: &Type) -> Option<u32> {
        self.types
            .iter()
            .position(|candidate| candidate == ty)
            .map(|index| index as u32)
    }

    pub fn ensure_type(&mut self, ty: Type) -> u32 {
        if let Some(index) = self.type_index(&ty) {
            return index;
        }
        self.types.push(ty);
        self.types.len() as u32 - 1
    }
}
