use super::ir::*;

pub struct Printer<'a> {
    module: &'a Module,
    out: String,
    block_labels: Vec<Option<String>>,
    block_slots: Vec<Option<u32>>,
    value_slots: std::collections::HashMap<u32, String>,
    value_names: std::collections::HashMap<u32, String>,
}

fn escape_name(name: &str) -> String {
    let simple = !name.is_empty()
        && name.chars().all(|ch| {
            ch.is_ascii_alphanumeric() || ch == '_' || ch == '.' || ch == '-' || ch == '$'
        })
        && !name.chars().next().is_some_and(|ch| ch.is_ascii_digit());
    if simple {
        name.to_owned()
    } else {
        let mut out = String::from("\"");
        for ch in name.chars() {
            if ch == '"' || ch == '\\' {
                out.push('\\');
            }
            out.push(ch);
        }
        out.push('"');
        out
    }
}

pub fn type_name(types: &[Type], ty: u32) -> String {
    match types.get(ty as usize) {
        None | Some(Type::Other(_)) => "void?".to_owned(),
        Some(Type::Void) => "void".to_owned(),
        Some(Type::Half) => "half".to_owned(),
        Some(Type::BFloat) => "bfloat".to_owned(),
        Some(Type::Float) => "float".to_owned(),
        Some(Type::Double) => "double".to_owned(),
        Some(Type::X86Fp80) => "x86_fp80".to_owned(),
        Some(Type::Fp128) => "fp128".to_owned(),
        Some(Type::PpcFp128) => "ppc_fp128".to_owned(),
        Some(Type::Label) => "label".to_owned(),
        Some(Type::Metadata) => "metadata".to_owned(),
        Some(Type::Token) => "token".to_owned(),
        Some(Type::Integer(width)) => format!("i{width}"),
        Some(Type::Pointer { address_space }) => {
            if *address_space == 0 {
                "ptr".to_owned()
            } else {
                format!("ptr addrspace({address_space})")
            }
        }
        Some(Type::TypedPointer {
            pointee,
            address_space,
        }) => {
            let inner = type_name(types, *pointee);
            if *address_space == 0 {
                format!("{inner}*")
            } else {
                format!("{inner} addrspace({address_space})*")
            }
        }
        Some(Type::Vector {
            count,
            element,
            scalable,
        }) => {
            let prefix = if *scalable { "vscale x " } else { "" };
            format!("<{prefix}{count} x {}>", type_name(types, *element))
        }
        Some(Type::Array { count, element }) => {
            format!("[{count} x {}]", type_name(types, *element))
        }
        Some(Type::Struct {
            name,
            packed,
            elements,
            opaque,
        }) => {
            if !name.is_empty() {
                return format!("%{}", escape_name(name));
            }
            if *opaque {
                return "%opaque".to_owned();
            }
            let inner: Vec<String> = elements
                .iter()
                .map(|element| type_name(types, *element))
                .collect();
            if *packed {
                format!("<{{{}}}>", inner.join(", "))
            } else {
                format!("{{{}}}", inner.join(", "))
            }
        }
        Some(Type::Function {
            vararg,
            result,
            params,
        }) => {
            let mut parts: Vec<String> = params
                .iter()
                .map(|param| type_name(types, *param))
                .collect();
            if *vararg {
                parts.push("...".to_owned());
            }
            format!("{} ({})", type_name(types, *result), parts.join(", "))
        }
        Some(Type::Target { name, .. }) => format!("target(\"{name}\")"),
    }
}

fn float_text(bits: u64, width: u32) -> String {
    match width {
        16 => {
            let value = f16_to_f32(bits as u16);
            format!("0x{:016X}", (value as f64).to_bits())
        }
        32 => format!("0x{:016X}", (f32::from_bits(bits as u32) as f64).to_bits()),
        _ => format!("0x{:016X}", bits),
    }
}

fn f16_to_f32(bits: u16) -> f32 {
    let sign = u32::from(bits >> 15) << 31;
    let exponent = (bits >> 10) & 0x1f;
    let mantissa = u32::from(bits & 0x3ff);
    let out = if exponent == 0 {
        if mantissa == 0 {
            sign
        } else {
            let mut e = -1i32;
            let mut m = mantissa;
            while m & 0x400 == 0 {
                m <<= 1;
                e += 1;
            }
            m &= 0x3ff;
            sign | ((127 - 15 - e) as u32) << 23 | m << 13
        }
    } else if exponent == 0x1f {
        sign | 0xff << 23 | mantissa << 13
    } else {
        sign | ((exponent as u32) + 127 - 15) << 23 | mantissa << 13
    };
    f32::from_bits(out)
}

impl<'a> Printer<'a> {
    pub fn new(module: &'a Module) -> Self {
        Printer {
            module,
            out: String::new(),
            block_labels: Vec::new(),
            block_slots: Vec::new(),
            value_slots: std::collections::HashMap::new(),
            value_names: std::collections::HashMap::new(),
        }
    }

    fn label(&self, index: u32) -> String {
        if let Some(Some(label)) = self.block_labels.get(index as usize) {
            return label.clone();
        }
        if let Some(Some(slot)) = self.block_slots.get(index as usize) {
            return slot.to_string();
        }
        format!("bb{index}")
    }

    fn global_ref(&self, id: u32) -> Option<&GlobalValue> {
        match self.module.value_kinds.get(id as usize) {
            Some(ValueKind::Global(index)) => self.module.globals.get(*index),
            _ => None,
        }
    }

    fn constant(&self, id: u32, depth: u32) -> String {
        let Some(ValueKind::Constant(constant)) = self.module.value_kinds.get(id as usize) else {
            return "zeroinitializer".to_owned();
        };
        if depth > 24 {
            return "zeroinitializer".to_owned();
        }
        match constant {
            Constant::Undef => "undef".to_owned(),
            Constant::Poison => "poison".to_owned(),
            Constant::Null => "zeroinitializer".to_owned(),
            Constant::Integer { value, width } => {
                if *width == 1 {
                    if *value != 0 {
                        "true".to_owned()
                    } else {
                        "false".to_owned()
                    }
                } else if *width < 64 {
                    let mask = if *width >= 64 {
                        u64::MAX
                    } else {
                        (1u64 << width) - 1
                    };
                    let raw = (*value as u64) & mask;
                    let signbit = 1u64 << (width - 1);
                    if raw & signbit != 0 {
                        format!("{}", (raw as i64) - (1i64 << width))
                    } else {
                        format!("{raw}")
                    }
                } else {
                    format!("{value}")
                }
            }
            Constant::WideInteger { limbs, width } => {
                if *width <= 64 {
                    format!("{}", limbs.first().copied().unwrap_or(0) as i64)
                } else {
                    let mut value: u128 = 0;
                    for (index, limb) in limbs.iter().take(2).enumerate() {
                        value |= (*limb as u128) << (index * 64);
                    }
                    format!("{}", value as i128)
                }
            }
            Constant::Float { bits, width } => float_text(*bits, *width),
            Constant::Aggregate { elements } => {
                let parts: Vec<String> = elements
                    .iter()
                    .map(|element| self.typed_operand(*element as u32, depth + 1))
                    .collect();
                let ty = self
                    .module
                    .value_types
                    .get(id as usize)
                    .copied()
                    .unwrap_or(0);
                match self.module.types.get(ty as usize) {
                    Some(Type::Vector { .. }) => format!("<{}>", parts.join(", ")),
                    Some(Type::Array { .. }) => format!("[{}]", parts.join(", ")),
                    _ => format!("{{{}}}", parts.join(", ")),
                }
            }
            Constant::Data {
                elements,
                element_type,
            } => {
                let width = integer_bits(&self.module.types, *element_type);
                let parts: Vec<String> = elements
                    .iter()
                    .map(|element| {
                        format!(
                            "{} {}",
                            type_name(&self.module.types, *element_type),
                            truncate_int(*element, width)
                        )
                    })
                    .collect();
                format!("[{}]", parts.join(", "))
            }
            Constant::ZeroString { bytes, nul } => {
                if bytes.iter().all(|byte| *byte == 0) {
                    return "zeroinitializer".to_owned();
                }
                let mut out = String::from("c\"");
                for byte in bytes {
                    if (0x20..0x7f).contains(byte) && *byte != b'"' && *byte != b'\\' {
                        out.push(*byte as char);
                    } else {
                        out.push_str(&format!("\\{byte:02X}"));
                    }
                }
                out.push('"');
                let _ = nul;
                out
            }
            Constant::Cast { opcode, operand } => format!(
                "{} ({} to {})",
                cast_name(*opcode),
                self.typed_operand(*operand as u32, depth + 1),
                type_name(
                    &self.module.types,
                    self.module
                        .value_types
                        .get(id as usize)
                        .copied()
                        .unwrap_or(0)
                ),
            ),
            Constant::Gep {
                flags,
                pointee_type,
                operands,
            } => {
                let inbounds = if *flags & 1 != 0 { "inbounds " } else { "" };
                let parts: Vec<String> = operands
                    .iter()
                    .map(|operand| self.typed_operand(*operand as u32, depth + 1))
                    .collect();
                format!(
                    "getelementptr {inbounds}({}, {})",
                    type_name(&self.module.types, *pointee_type),
                    parts.join(", ")
                )
            }
            Constant::Binop {
                opcode, operands, ..
            } => {
                let kind = decode_binop(*opcode, false);
                format!(
                    "{} ({}, {})",
                    binop_name(&kind),
                    self.typed_operand(operands[0] as u32, depth + 1),
                    self.trimmed_operand(operands[1] as u32, depth + 1),
                )
            }
            Constant::Select { operands } => format!(
                "select ({}, {}, {})",
                self.typed_operand(operands[2] as u32, depth + 1),
                self.typed_operand(operands[0] as u32, depth + 1),
                self.typed_operand(operands[1] as u32, depth + 1),
            ),
            Constant::Cmp {
                predicate,
                operands,
            } => format!(
                "icmp {} ({}, {})",
                predicate_name(*predicate, false),
                self.typed_operand(operands[0] as u32, depth + 1),
                self.trimmed_operand(operands[1] as u32, depth + 1),
            ),
            Constant::InlineAsm {
                asm, constraints, ..
            } => format!("asm \"{asm}\", \"{constraints}\""),
            Constant::BlockAddress { function, block } => {
                let name = self
                    .global_ref(*function as u32)
                    .map(|global| global.name.clone())
                    .unwrap_or_default();
                format!("blockaddress(@{}, %bb{block})", escape_name(&name))
            }
            Constant::DsoLocalEquivalent { value } | Constant::NoCfi { value } => {
                self.typed_operand(*value as u32, depth + 1)
            }
            _ => "zeroinitializer".to_owned(),
        }
    }

    fn trimmed_operand(&self, id: u32, depth: u32) -> String {
        if let Some(ValueKind::Constant(constant)) = self.module.value_kinds.get(id as usize) {
            match constant {
                Constant::Integer { value, width } => {
                    let _ = width;
                    return format!("{value}");
                }
                Constant::Float { bits, width } => return float_text(*bits, *width),
                _ => {}
            }
        }
        self.operand_ref(id, depth)
    }

    fn typed_operand(&self, id: u32, depth: u32) -> String {
        let ty = self
            .module
            .value_types
            .get(id as usize)
            .copied()
            .unwrap_or(0);
        format!(
            "{} {}",
            type_name(&self.module.types, ty),
            self.operand_ref(id, depth)
        )
    }

    fn operand_ref(&self, id: u32, depth: u32) -> String {
        if let Some(global) = self.global_ref(id) {
            return format!("@{}", escape_name(&global.name));
        }
        if matches!(
            self.module.value_kinds.get(id as usize),
            Some(ValueKind::Constant(_))
        ) {
            return self.constant(id, depth + 1);
        }
        if let Some(named) = self.value_names.get(&id) {
            return format!("%{}", escape_name(named));
        }
        if let Some(slotted) = self.value_slots.get(&id) {
            return format!("%{slotted}");
        }
        format!("%{id}")
    }

    fn flags_text(&self, kind: &BinopKind, flags: u64) -> String {
        match kind {
            BinopKind::FAdd
            | BinopKind::FSub
            | BinopKind::FMul
            | BinopKind::FDiv
            | BinopKind::FRem => fastmath_text(flags).trim_end().to_owned(),
            BinopKind::Udiv | BinopKind::Sdiv | BinopKind::Lshr | BinopKind::Ashr => {
                if flags & 1 != 0 {
                    "exact".to_owned()
                } else {
                    String::new()
                }
            }
            BinopKind::Or => {
                if flags & 1 != 0 {
                    "disjoint".to_owned()
                } else {
                    String::new()
                }
            }
            _ => {
                let mut parts = Vec::new();
                if flags & 1 != 0 {
                    parts.push("nuw");
                }
                if flags & 2 != 0 {
                    parts.push("nsw");
                }
                parts.join(" ")
            }
        }
    }

    fn render_instruction(&self, instruction: &Instruction, value: Option<u32>) -> String {
        let mut out = String::new();
        if let Some(id) = value {
            let rendered = self
                .value_names
                .get(&id)
                .map(|name| escape_name(name))
                .or_else(|| self.value_slots.get(&id).cloned())
                .unwrap_or_else(|| id.to_string());
            out.push_str(&format!("%{rendered} = "));
        }
        let types = &self.module.types;
        match instruction {
            Instruction::Binop {
                kind,
                flags,
                result_type,
                operands,
            } => {
                let flag_text = self.flags_text(kind, *flags);
                out.push_str(binop_name(kind));
                if !flag_text.is_empty() {
                    out.push(' ');
                    out.push_str(&flag_text);
                }
                out.push_str(&format!(
                    " {} {}",
                    type_name(types, *result_type),
                    self.trimmed_operand(operands[0], 0),
                ));
                out.push_str(&format!(", {}", self.trimmed_operand(operands[1], 0)));
            }
            Instruction::Unop {
                opcode,
                result_type,
                operand,
                ..
            } => {
                let name = if *opcode == 0 { "fneg" } else { "unop?" };
                out.push_str(&format!(
                    "{name} {} {}",
                    type_name(types, *result_type),
                    self.operand_ref(*operand, 0)
                ));
            }
            Instruction::Cast {
                opcode,
                source_ty,
                operand,
                result_ty,
                ..
            } => {
                out.push_str(&format!(
                    "{} {} {} to {}",
                    cast_name(*opcode),
                    type_name(types, *source_ty),
                    self.operand_ref(*operand, 0),
                    type_name(types, *result_ty),
                ));
            }
            Instruction::Gep {
                flags,
                pointee_ty,
                operands,
                ..
            } => {
                let inbounds = if *flags & 1 != 0 { "inbounds " } else { "" };
                let parts: Vec<String> = operands
                    .iter()
                    .map(|operand| self.typed_operand(*operand, 0))
                    .collect();
                out.push_str(&format!(
                    "getelementptr {inbounds}{}, {}",
                    type_name(types, *pointee_ty),
                    parts.join(", ")
                ));
            }
            Instruction::ExtractValue {
                aggregate, indices, ..
            } => {
                let index_text: Vec<String> = indices.iter().map(u64::to_string).collect();
                out.push_str(&format!(
                    "extractvalue {}, {}",
                    self.typed_operand(*aggregate, 0),
                    index_text.join(", ")
                ));
            }
            Instruction::InsertValue {
                aggregate,
                inserted,
                indices,
                ..
            } => {
                let index_text: Vec<String> = indices.iter().map(u64::to_string).collect();
                out.push_str(&format!(
                    "insertvalue {}, {}, {}",
                    self.typed_operand(*aggregate, 0),
                    self.typed_operand(*inserted, 0),
                    index_text.join(", ")
                ));
            }
            Instruction::Select {
                cond,
                true_value,
                false_value,
                ..
            } => {
                out.push_str(&format!(
                    "select {}, {}, {}",
                    self.typed_operand(*cond, 0),
                    self.typed_operand(*true_value, 0),
                    self.typed_operand(*false_value, 0),
                ));
            }
            Instruction::ExtractElement { vector, index, .. } => {
                out.push_str(&format!(
                    "extractelement {}, {}",
                    self.typed_operand(*vector, 0),
                    self.typed_operand(*index, 0),
                ));
            }
            Instruction::InsertElement {
                vector,
                element,
                index,
                ..
            } => {
                out.push_str(&format!(
                    "insertelement {}, {}, {}",
                    self.typed_operand(*vector, 0),
                    self.typed_operand(*element, 0),
                    self.typed_operand(*index, 0),
                ));
            }
            Instruction::ShuffleVector {
                first,
                second,
                mask,
                ..
            } => {
                out.push_str(&format!(
                    "shufflevector {}, {}, {}",
                    self.typed_operand(*first, 0),
                    self.typed_operand(*second, 0),
                    self.typed_operand(*mask, 0),
                ));
            }
            Instruction::Cmp {
                predicate,
                operands,
                operand_ty,
                floating,
                ..
            } => {
                let family = if *floating { "fcmp" } else { "icmp" };
                out.push_str(&format!(
                    "{family} {} {} {}, {}",
                    predicate_name(*predicate, *floating),
                    type_name(types, *operand_ty),
                    self.operand_ref(operands[0], 0),
                    self.trimmed_operand(operands[1], 0),
                ));
            }
            Instruction::Ret { operand } => match operand {
                None => out.push_str("ret void"),
                Some(id) => {
                    out.push_str(&format!("ret {}", self.typed_operand(*id, 0)));
                }
            },
            Instruction::Br { targets, condition } => match condition {
                None => out.push_str(&format!(
                    "br label %{}",
                    self.label(targets.first().copied().unwrap_or(0))
                )),
                Some(cond) => out.push_str(&format!(
                    "br i1 {}, label %{}, label %{}",
                    self.operand_ref(*cond, 0),
                    self.label(targets.first().copied().unwrap_or(0)),
                    self.label(targets.get(1).copied().unwrap_or(0)),
                )),
            },
            Instruction::Switch {
                condition,
                default,
                cases,
            } => {
                out.push_str(&format!(
                    "switch {}, label %{} [",
                    self.typed_operand(*condition, 0),
                    self.label(*default)
                ));
                for (case, target) in cases {
                    out.push_str(&format!(
                        "\n    {} label %{}",
                        self.typed_operand(*case, 0),
                        self.label(*target)
                    ));
                }
                out.push_str("\n  ]");
            }
            Instruction::IndirectBr { address, targets } => {
                let labels: Vec<String> = targets
                    .iter()
                    .map(|target| format!("label %{}", self.label(*target)))
                    .collect();
                out.push_str(&format!(
                    "indirectbr {}, [{}]",
                    self.typed_operand(*address, 0),
                    labels.join(", ")
                ));
            }
            Instruction::Invoke {
                normal,
                unwind,
                callee,
                args,
                function_ty,
                attributes,
                calling_convention,
                ..
            } => {
                out.push_str("invoke ");
                out.push_str(calling_convention_text(*calling_convention));
                self.render_call(&mut out, *function_ty, *callee, args, *attributes);
                out.push_str(&format!(
                    "\n          to label %{} unwind label %{}",
                    self.label(*normal),
                    self.label(*unwind)
                ));
            }
            Instruction::Resume { operand } => {
                out.push_str(&format!("resume {}", self.typed_operand(*operand, 0)));
            }
            Instruction::Unreachable => out.push_str("unreachable"),
            Instruction::Phi {
                result_ty,
                incoming,
                ..
            } => {
                out.push_str(&format!("phi {} ", type_name(types, *result_ty)));
                let parts: Vec<String> = incoming
                    .iter()
                    .map(|(value, block)| {
                        format!(
                            "[ {}, %{} ]",
                            self.operand_ref(*value, 0),
                            self.label(*block)
                        )
                    })
                    .collect();
                out.push_str(&parts.join(", "));
            }
            Instruction::LandingPad {
                result_ty,
                cleanup,
                clauses,
            } => {
                out.push_str(&format!(
                    "landingpad {}{}",
                    type_name(types, *result_ty),
                    if *cleanup { " cleanup" } else { "" }
                ));
                for (kind, value) in clauses {
                    let name = if *kind == 0 { "catch" } else { "filter" };
                    out.push_str(&format!(
                        "\n          {name} {}",
                        self.typed_operand(*value, 0)
                    ));
                }
            }
            Instruction::Alloca {
                ty,
                size_ty,
                size,
                alignment,
                ..
            } => {
                let size_text = format!("{} {}", type_name(types, *size_ty), size);
                out.push_str(&format!("alloca {}, {}", type_name(types, *ty), size_text));
                if *alignment > 0 {
                    out.push_str(&format!(", align {}", align_decode(*alignment)));
                }
            }
            Instruction::Load {
                result_ty,
                pointer,
                alignment,
                volatile,
                ordering,
                ..
            } => {
                let vol = if *volatile { "volatile " } else { "" };
                let atomic = if *ordering >= 2 {
                    format!("{} ", ordering_name(*ordering))
                } else {
                    String::new()
                };
                out.push_str(&format!(
                    "load {vol}{atomic}{}, {}",
                    type_name(types, *result_ty),
                    self.typed_operand(*pointer, 0),
                ));
                if *alignment > 0 {
                    out.push_str(&format!(", align {}", align_decode(*alignment)));
                }
            }
            Instruction::Store {
                value,
                pointer,
                alignment,
                volatile,
                ordering,
                ..
            } => {
                let vol = if *volatile { "volatile " } else { "" };
                let atomic = if *ordering >= 2 {
                    format!("{} ", ordering_name(*ordering))
                } else {
                    String::new()
                };
                out.push_str(&format!(
                    "store {vol}{atomic}{}, {}",
                    self.typed_operand(*value, 0),
                    self.typed_operand(*pointer, 0),
                ));
                if *alignment > 0 {
                    out.push_str(&format!(", align {}", align_decode(*alignment)));
                }
            }
            Instruction::CmpXchg {
                pointer,
                comparison,
                value,
                success_ordering,
                failure_ordering,
                weak,
                ..
            } => {
                let weak_text = if *weak { " weak" } else { "" };
                out.push_str(&format!(
                    "cmpxchg{weak_text} {}, {}, {} {} {}",
                    self.typed_operand(*pointer, 0),
                    self.typed_operand(*comparison, 0),
                    self.trimmed_operand(*value, 0),
                    ordering_name(*success_ordering),
                    ordering_name(*failure_ordering),
                ));
            }
            Instruction::AtomicRmw {
                operation,
                pointer,
                value,
                ordering,
                ..
            } => {
                out.push_str(&format!(
                    "atomicrmw {} {}, {} {}",
                    rmw_name(*operation),
                    self.typed_operand(*pointer, 0),
                    self.trimmed_operand(*value, 0),
                    ordering_name(*ordering),
                ));
            }
            Instruction::Fence { ordering, .. } => {
                out.push_str(&format!("fence {}", ordering_name(*ordering)));
            }
            Instruction::Call {
                tail_kind,
                fast_math,
                callee,
                args,
                function_ty,
                attributes,
                calling_convention,
                ..
            } => {
                let tail = match tail_kind {
                    1 => "tail ",
                    2 => "musttail ",
                    3 => "notail ",
                    _ => "",
                };
                let cc = calling_convention_text(*calling_convention);
                let fmf = fastmath_text(*fast_math);
                out.push_str(&format!("{tail}call {cc}{fmf}"));
                self.render_call(&mut out, *function_ty, *callee, args, *attributes);
            }
            Instruction::CallBr {
                default_dest,
                indirect,
                callee,
                args,
                function_ty,
                calling_convention,
                ..
            } => {
                out.push_str(&format!(
                    "callbr {}",
                    calling_convention_text(*calling_convention)
                ));
                self.render_call(&mut out, *function_ty, *callee, args, 0);
                let labels: Vec<String> = indirect
                    .iter()
                    .map(|bb| format!("label %{}", self.label(*bb)))
                    .collect();
                out.push_str(&format!(
                    "\n          to label %{} [{}]",
                    self.label(*default_dest),
                    labels.join(", ")
                ));
            }
            Instruction::VaArg { list, result_ty } => {
                out.push_str(&format!(
                    "va_arg {}, {}",
                    self.typed_operand(*list, 0),
                    type_name(types, *result_ty),
                ));
            }
            Instruction::Freeze { operand, .. } => {
                out.push_str(&format!("freeze {}", self.typed_operand(*operand, 0)));
            }
            Instruction::CatchPad {
                catch,
                parent,
                args,
            } => {
                let name = if *catch { "catchpad" } else { "cleanuppad" };
                let parts: Vec<String> =
                    args.iter().map(|arg| self.typed_operand(*arg, 0)).collect();
                out.push_str(&format!(
                    "{name} within {} [{}]",
                    self.operand_ref(*parent, 0),
                    parts.join(", ")
                ));
            }
            Instruction::CleanupRet { pad, unwind } => {
                out.push_str(&format!("cleanupret from {}", self.operand_ref(*pad, 0)));
                match unwind {
                    Some(target) => {
                        out.push_str(&format!(" unwind label %{}", self.label(*target)));
                    }
                    None => out.push_str(" unwind to caller"),
                }
            }
            Instruction::CatchRet { pad, target } => {
                out.push_str(&format!(
                    "catchret from {} to label %{}",
                    self.operand_ref(*pad, 0),
                    self.label(*target)
                ));
            }
            Instruction::CatchSwitch {
                parent,
                handlers,
                unwind,
            } => {
                let labels: Vec<String> = handlers
                    .iter()
                    .map(|bb| format!("label %{}", self.label(*bb)))
                    .collect();
                out.push_str(&format!(
                    "catchswitch within {} [{}]",
                    self.operand_ref(*parent, 0),
                    labels.join(", ")
                ));
                match unwind {
                    Some(target) => {
                        out.push_str(&format!(" unwind label %{}", self.label(*target)));
                    }
                    None => out.push_str(" unwind to caller"),
                }
            }
            Instruction::BitInsert {
                operands,
                result_ty,
            } => {
                out.push_str(&format!(
                    "llvm.experimental.bitinsert {} {}, {}, {}",
                    type_name(types, *result_ty),
                    self.operand_ref(operands[0], 0),
                    self.trimmed_operand(operands[1], 0),
                    self.trimmed_operand(operands[2], 0),
                ));
            }
            Instruction::BitExtract {
                operands,
                result_ty,
            } => {
                out.push_str(&format!(
                    "llvm.experimental.bitextract {}, {}",
                    self.typed_operand(operands[0], 0),
                    self.trimmed_operand(operands[1], 0),
                ));
                let _ = result_ty;
            }
            Instruction::Unknown { code } => {
                out.push_str(&format!("; unknown instruction {code}"));
            }
        }
        out
    }

    fn render_call(
        &self,
        out: &mut String,
        function_ty: u32,
        callee: u32,
        args: &[u32],
        attributes: u64,
    ) {
        let (function_parts, return_parts, param_attrs) = if attributes > 0 {
            self.split_attributes(attributes - 1)
        } else {
            (Vec::new(), Vec::new(), Vec::new())
        };
        if !return_parts.is_empty() {
            out.push_str(&return_parts.join(" "));
            out.push(' ');
        }
        let result_ty = match self.module.types.get(function_ty as usize) {
            Some(Type::Function { result, .. }) => *result,
            _ => 0,
        };
        out.push_str(&format!(
            "{} {}",
            type_name(&self.module.types, result_ty),
            self.operand_ref(callee, 0)
        ));
        let parts: Vec<String> = args
            .iter()
            .enumerate()
            .map(|(index, arg)| {
                let base = self.typed_operand(*arg, 0);
                let ty = self
                    .module
                    .value_types
                    .get(*arg as usize)
                    .copied()
                    .unwrap_or(0);
                let value = self.operand_ref(*arg, 0);
                match param_attrs.get(index) {
                    Some(parts) if !parts.is_empty() => {
                        format!(
                            "{} {} {}",
                            type_name(&self.module.types, ty),
                            parts.join(" "),
                            value
                        )
                    }
                    _ => base,
                }
            })
            .collect();
        out.push_str(&format!("({})", parts.join(", ")));
        if attributes > 0 && !function_parts.is_empty() {
            out.push_str(&format!(" #{}", attributes - 1));
        }
    }

    pub fn module_text(mut self) -> String {
        let module = self.module;
        if !module.source_filename.is_empty() {
            self.out.push_str(&format!(
                "source_filename = \"{}\"\n\n",
                module.source_filename
            ));
        }
        if !module.datalayout.is_empty() {
            self.out
                .push_str(&format!("target datalayout = \"{}\"\n", module.datalayout));
        }
        if !module.triple.is_empty() {
            self.out
                .push_str(&format!("target triple = \"{}\"\n\n", module.triple));
        }
        for (index, global) in module.globals.iter().enumerate() {
            let slot = module.global_slots.get(index).copied().unwrap_or(0);
            match global.kind {
                GlobalKind::Variable => {
                    self.render_global_variable(global, slot);
                }
                GlobalKind::Function => {
                    if global.is_proto {
                        self.render_function_declare(global);
                    }
                }
                GlobalKind::Alias => {
                    self.out.push_str(&format!(
                        "@{} = alias {}, {}\n",
                        escape_name(&global.name),
                        type_name(&module.types, global.type_id),
                        self.typed_operand(global.aliasee as u32, 0),
                    ));
                }
                GlobalKind::IFunc => {
                    self.out.push_str(&format!(
                        "@{} = ifunc {}, {}\n",
                        escape_name(&global.name),
                        type_name(&module.types, global.type_id),
                        self.typed_operand(global.aliasee as u32, 0),
                    ));
                }
            }
        }
        for (index, global) in module.globals.iter().enumerate() {
            if global.kind != GlobalKind::Function || global.is_proto {
                continue;
            }
            if let Some(body) = module
                .functions
                .iter()
                .find(|body| module.global_slots.get(index).copied() == Some(body.slot))
            {
                self.render_function(global, body);
            } else {
                self.render_function_declare(global);
            }
        }
        self.render_attribute_lists();
        self.render_metadata();
        self.out
    }

    fn render_global_variable(&mut self, global: &GlobalValue, _slot: u32) {
        let module = self.module;
        let constant = if global.constant {
            " constant"
        } else {
            " global"
        };
        let mut line = format!("@{} =", escape_name(&global.name));
        line.push_str(constant);
        match global.initializer {
            Some(init) => {
                line.push_str(&format!(" {}", self.typed_operand(init as u32, 0)));
            }
            None => {
                line.push_str(&format!(
                    " {} zeroinitializer",
                    type_name(&module.types, global.type_id)
                ));
            }
        }
        if global.alignment > 0 {
            line.push_str(&format!(", align {}", align_decode(global.alignment)));
        }
        self.out.push_str(&line);
        self.out.push('\n');
    }

    fn render_function_declare(&mut self, global: &GlobalValue) {
        let module = self.module;
        let Some(Type::Function {
            vararg,
            result,
            params,
        }) = module.types.get(global.type_id as usize)
        else {
            return;
        };
        let (function_parts, return_parts, param_attrs) = if global.attributes > 0 {
            self.split_attributes(global.attributes - 1)
        } else {
            (Vec::new(), Vec::new(), Vec::new())
        };
        let mut signature: Vec<String> = params
            .iter()
            .enumerate()
            .map(|(index, param)| {
                let base = type_name(&module.types, *param);
                match param_attrs.get(index) {
                    Some(parts) if !parts.is_empty() => format!("{base} {}", parts.join(" ")),
                    _ => base,
                }
            })
            .collect();
        if *vararg {
            signature.push("...".to_owned());
        }
        let attrs = if global.attributes > 0 && !function_parts.is_empty() {
            format!(" #{}", global.attributes - 1)
        } else {
            String::new()
        };
        let ret_attrs = if return_parts.is_empty() {
            String::new()
        } else {
            format!("{} ", return_parts.join(" "))
        };
        self.out.push_str(&format!(
            "declare {}{}{} @{}({}){attrs}\n\n",
            calling_convention_text(global.calling_convention),
            ret_attrs,
            type_name(&module.types, *result),
            escape_name(&global.name),
            signature.join(", ")
        ));
    }

    fn render_function(&mut self, global: &GlobalValue, body: &FunctionBody) {
        let module = self.module;
        let Some(Type::Function {
            vararg,
            result,
            params,
        }) = module.types.get(global.type_id as usize)
        else {
            return;
        };
        let (function_parts, return_parts, param_attrs) = if global.attributes > 0 {
            self.split_attributes(global.attributes - 1)
        } else {
            (Vec::new(), Vec::new(), Vec::new())
        };
        let mut signature: Vec<String> = params
            .iter()
            .enumerate()
            .map(|(index, param)| {
                let arg_slot = body.first_local + index as u32;
                let name = body
                    .value_names
                    .iter()
                    .find(|(id, _)| *id == arg_slot)
                    .map(|(_, name)| escape_name(name));
                let base = type_name(&module.types, *param);
                let attrs_text = match param_attrs.get(index) {
                    Some(parts) if !parts.is_empty() => format!(" {}", parts.join(" ")),
                    _ => String::new(),
                };
                match name {
                    Some(name) => format!("{base}{attrs_text} %{name}"),
                    None => format!("{base}{attrs_text} %{arg_slot}"),
                }
            })
            .collect();
        if *vararg {
            signature.push("...".to_owned());
        }
        let attrs = if global.attributes > 0 && !function_parts.is_empty() {
            format!(" #{}", global.attributes - 1)
        } else {
            String::new()
        };
        let ret_attrs = if return_parts.is_empty() {
            String::new()
        } else {
            format!("{} ", return_parts.join(" "))
        };
        self.out.push_str(&format!(
            "define {}{}{} @{}({}){attrs} {{\n",
            calling_convention_text(global.calling_convention),
            ret_attrs,
            type_name(&module.types, *result),
            escape_name(&global.name),
            signature.join(", ")
        ));
        let mut ranges: Vec<(usize, usize)> = Vec::new();
        let mut start = 0usize;
        for (position, instruction) in body.instructions.iter().enumerate() {
            if instruction.is_terminator() {
                ranges.push((start, position + 1));
                start = position + 1;
            }
        }
        if start < body.instructions.len() {
            ranges.push((start, body.instructions.len()));
        }
        let mut counter = 0u32;
        let mut slots: std::collections::HashMap<u32, String> = std::collections::HashMap::new();
        for index in 0..params.len() {
            let slot = body.first_local + index as u32;
            if body.value_names.iter().any(|(id, _)| *id == slot) {
                continue;
            }
            slots.insert(slot, counter.to_string());
            counter += 1;
        }
        let named = |index: u32| {
            body.block_names
                .iter()
                .find(|(id, _)| *id == index)
                .map(|(_, name)| escape_name(name))
        };
        let mut labels: Vec<Option<String>> = Vec::with_capacity(ranges.len());
        let mut slots_map: Vec<Option<u32>> = Vec::with_capacity(ranges.len());
        for (index, (first, last)) in ranges.iter().enumerate() {
            match named(index as u32) {
                Some(name) => {
                    labels.push(Some(name));
                    slots_map.push(None);
                }
                None => {
                    slots_map.push(Some(counter));
                    if index == 0 {
                        labels.push(None);
                    } else {
                        labels.push(Some(counter.to_string()));
                    }
                    counter += 1;
                }
            }
            for position in *first..*last {
                let value = body.instruction_values.get(position).copied().flatten();
                if let Some(id) = value {
                    if body.value_names.iter().any(|(named_id, _)| *named_id == id) {
                        continue;
                    }
                    slots.insert(id, counter.to_string());
                    counter += 1;
                }
            }
        }
        self.value_names = body
            .value_names
            .iter()
            .map(|(id, name)| (*id, name.clone()))
            .collect();
        self.value_slots = slots;
        self.block_labels = labels;
        self.block_slots = slots_map;
        let entry_label = self.block_labels.first().cloned().flatten();
        if let Some(entry_label) = entry_label {
            self.out.push_str(&format!("{entry_label}:\n"));
        }
        let mut block_index = 0u32;
        for (position, instruction) in body.instructions.iter().enumerate() {
            let value = body.instruction_values.get(position).copied().flatten();
            let line = self.render_instruction(instruction, value);
            self.out.push_str(&format!("  {line}\n"));
            if instruction.is_terminator() && position + 1 < body.instructions.len() {
                block_index += 1;
                if let Some(label) = self
                    .block_labels
                    .get(block_index as usize)
                    .cloned()
                    .flatten()
                {
                    self.out.push_str(&format!("{label}:\n"));
                }
            }
        }
        self.block_labels = Vec::new();
        self.block_slots = Vec::new();
        self.value_slots = std::collections::HashMap::new();
        self.value_names = std::collections::HashMap::new();
        self.out.push_str("}\n\n");
    }

    fn render_attribute_lists(&mut self) {
        let mut printed = false;
        for index in 0..self.module.attribute_lists.len() {
            let mut function_parts: Vec<String> = Vec::new();
            let Some(groups) = self.module.attribute_lists.get(index).cloned() else {
                continue;
            };
            for group_id in groups {
                let Some(group) = self.module.attribute_groups.get(&group_id) else {
                    continue;
                };
                if group.param_index == 0xffff_ffff {
                    function_parts.extend(self.group_text(group, true));
                }
            }
            if function_parts.is_empty() {
                continue;
            }
            self.out.push_str(&format!(
                "attributes #{index} = {{ {} }}\n",
                function_parts.join(" ")
            ));
            printed = true;
        }
        if printed {
            self.out.push('\n');
        }
    }

    fn render_metadata(&mut self) {
        let module = self.module;
        for (index, item) in module.metadata.iter().enumerate() {
            let text = match item {
                MetadataItem::String(_) => continue,
                MetadataItem::Value { ty, value } => {
                    format!(
                        "!{index} = !{{{} {}}}",
                        type_name(&module.types, *ty),
                        self.operand_ref(*value as u32, 0)
                    )
                }
                MetadataItem::Node { distinct, operands } => {
                    let parts: Vec<String> = operands
                        .iter()
                        .map(|operand| {
                            if *operand == 0 {
                                "null".to_owned()
                            } else {
                                format!("!{}", operand - 1)
                            }
                        })
                        .collect();
                    let prefix = if *distinct { "distinct " } else { "" };
                    format!("!{index} = {prefix}!{{{}}}", parts.join(", "))
                }
            };
            self.out.push_str(&text);
            self.out.push('\n');
        }
        for (name, operands) in &module.named_metadata {
            let parts: Vec<String> = operands
                .iter()
                .map(|operand| format!("!{}", operand.saturating_sub(1)))
                .collect();
            self.out
                .push_str(&format!("!{name} = !{{{}}}\n", parts.join(", ")));
        }
    }
}

fn truncate_int(value: u64, width: u32) -> i64 {
    if width >= 64 || width == 0 {
        return value as i64;
    }
    let mask = (1u64 << width) - 1;
    let raw = value & mask;
    let signbit = 1u64 << (width - 1);
    if raw & signbit != 0 {
        (raw as i64) - (1i64 << width)
    } else {
        raw as i64
    }
}

fn integer_bits(types: &[Type], ty: u32) -> u32 {
    match types.get(ty as usize) {
        Some(Type::Integer(width)) => *width,
        _ => 32,
    }
}

pub fn align_decode(encoded: u64) -> u64 {
    if encoded == 0 {
        return 0;
    }
    1u64 << (encoded - 1)
}

fn calling_convention_text(encoded: u64) -> &'static str {
    match encoded {
        8 => "fastcc ",
        9 => "coldcc ",
        13 => "cc 13 ",
        14 => "preserve_mostcc ",
        15 => "preserve_allcc ",
        16 => "swiftcc ",
        17 => "cxx_fast_tlscc ",
        18 => "tailcc ",
        19 => "cfguard_checkcc ",
        20 => "swifttailcc ",
        64 => "x86_stdcallcc ",
        65 => "x86_fastcallcc ",
        66 => "arm_apcscc ",
        67 => "arm_aapcscc ",
        68 => "arm_aapcs_vfpcc ",
        other if other != 0 => "cc ? ",
        _ => "",
    }
}

fn fastmath_text(flags: u64) -> String {
    if flags == 0 {
        return String::new();
    }
    if flags & 0xfe == 0xfe {
        return "fast ".to_owned();
    }
    let mut parts = Vec::new();
    if flags & (1 << 1) != 0 {
        parts.push("nnan");
    }
    if flags & (1 << 2) != 0 {
        parts.push("ninf");
    }
    if flags & (1 << 3) != 0 {
        parts.push("nsz");
    }
    if flags & (1 << 4) != 0 {
        parts.push("arcp");
    }
    if flags & (1 << 5) != 0 {
        parts.push("contract");
    }
    if flags & (1 << 6) != 0 {
        parts.push("afn");
    }
    if flags & (1 << 7) != 0 {
        parts.push("reassoc");
    }
    if parts.is_empty() {
        return String::new();
    }
    format!("{} ", parts.join(" "))
}

fn attribute_kind_name(kind: u64) -> &'static str {
    match kind {
        1 => "align",
        2 => "alwaysinline",
        3 => "byval",
        4 => "inlinehint",
        5 => "inreg",
        6 => "minsize",
        7 => "naked",
        8 => "nest",
        9 => "noalias",
        10 => "nobuiltin",
        11 => "nocapture",
        12 => "noduplicate",
        13 => "noimplicitfloat",
        14 => "noinline",
        15 => "nonlazybind",
        16 => "noredzone",
        17 => "noreturn",
        18 => "nounwind",
        19 => "optsize",
        20 => "readnone",
        21 => "readonly",
        22 => "returned",
        23 => "returns_twice",
        24 => "signext",
        25 => "alignstack",
        26 => "ssp",
        27 => "sspreq",
        28 => "sspstrong",
        29 => "sret",
        30 => "sanitize_address",
        31 => "sanitize_thread",
        32 => "sanitize_memory",
        33 => "uwtable",
        34 => "zeroext",
        35 => "builtin",
        36 => "cold",
        37 => "optnone",
        38 => "inalloca",
        39 => "nonnull",
        40 => "jumptable",
        41 => "dereferenceable",
        42 => "dereferenceable_or_null",
        43 => "convergent",
        44 => "safestack",
        45 => "argmemonly",
        46 => "swiftself",
        47 => "swifterror",
        48 => "norecurse",
        49 => "inaccessiblememonly",
        50 => "inaccessiblemem_or_argmemonly",
        51 => "allocsize",
        52 => "writeonly",
        53 => "speculatable",
        54 => "strictfp",
        55 => "sanitize_hwaddress",
        56 => "nocf_check",
        57 => "optforfuzzing",
        58 => "shadowcallstack",
        59 => "speculative_load_hardening",
        60 => "immarg",
        61 => "willreturn",
        62 => "nofree",
        63 => "nosync",
        64 => "sanitize_memtag",
        65 => "preallocated",
        66 => "nomerge",
        67 => "null_pointer_is_valid",
        68 => "noundef",
        69 => "byref",
        70 => "mustprogress",
        71 => "nocallback",
        72 => "hot",
        73 => "noprofile",
        74 => "vscale_range",
        75 => "swiftasync",
        76 => "no_sanitize_coverage",
        77 => "elementtype",
        78 => "disable_sanitizer_instrumentation",
        79 => "no_sanitize_bounds",
        80 => "allocalign",
        81 => "allocptr",
        82 => "allockind",
        83 => "presplitcoroutine",
        84 => "fn_ret_thunk_extern",
        85 => "skipprofile",
        86 => "memory",
        87 => "nofpclass",
        88 => "optimizefordebugging",
        89 => "writable",
        90 => "coro_only_destroy_when_complete",
        91 => "dead_on_unwind",
        92 => "range",
        93 => "sanitize_numerical_stability",
        94 => "initializes",
        95 => "hybrid_patchable",
        96 => "sanitize_realtime",
        97 => "sanitize_realtime_blocking",
        98 => "coro_elide_safe",
        99 => "noext",
        100 => "nodivergencesource",
        101 => "sanitize_type",
        102 => "captures",
        103 => "dead_on_return",
        104 => "sanitize_alloc_token",
        105 => "nocreateundeforpoison",
        106 => "denormal_fpenv",
        107 => "nooutline",
        108 => "flatten",
        109 => "noipa",
        110 => "nofreeobj",
        111 => "sanitize_concurrency",
        112 => "likely_module_local",
        113 => "alwaysuniform",
        _ => "attrkind?",
    }
}

fn capture_components_text(bits: u32) -> String {
    if bits == 0 {
        return "none".to_owned();
    }
    let mut parts = Vec::new();
    let address_null_only = bits & 3 == 1;
    let address = bits & 2 != 0;
    let read_provenance_only = bits & 0xc == 4;
    let full_provenance = bits & 0xc == 0xc;
    if address_null_only {
        parts.push("address_is_null");
    } else if address {
        parts.push("address");
    }
    if read_provenance_only {
        parts.push("read_provenance");
    } else if full_provenance {
        parts.push("provenance");
    }
    if parts.is_empty() {
        "none".to_owned()
    } else {
        parts.join(", ")
    }
}

fn captures_text(value: u64) -> String {
    let other = ((value >> 4) & 0xf) as u32;
    let ret = (value & 0xf) as u32;
    let other_text = capture_components_text(other);
    if other == ret {
        return other_text;
    }
    let mut parts = Vec::new();
    if other != 0 {
        parts.push(other_text);
    }
    parts.push(format!("ret: {}", capture_components_text(ret)));
    parts.join(", ")
}

fn denormal_mode_text(bits: u32) -> String {
    let output = bits & 0x3;
    let input = (bits >> 2) & 0x3;
    let name = |mode: u32| match mode {
        0 => "ieee",
        1 => "preservesign",
        2 => "positivezero",
        _ => "dynamic",
    };
    if input == output {
        name(output).to_owned()
    } else {
        format!("{}|{}", name(output), name(input))
    }
}

fn denormal_fpenv_text(value: u64) -> String {
    let default_mode = (value & 0xf) as u32;
    let f32_mode = ((value >> 4) & 0xf) as u32;
    if default_mode == f32_mode {
        return denormal_mode_text(default_mode);
    }
    let ieee = 0u32;
    if default_mode == ieee {
        format!("float: {}", denormal_mode_text(f32_mode))
    } else {
        format!(
            "{}, float: {}",
            denormal_mode_text(default_mode),
            denormal_mode_text(f32_mode)
        )
    }
}

fn nofpclass_text(value: u64) -> String {
    if value == 0 {
        return "none".to_owned();
    }
    const NAMES: [(u64, &str); 16] = [
        (0x3ff, "all"),
        (0x3, "nan"),
        (0x1, "snan"),
        (0x2, "qnan"),
        (0xc, "inf"),
        (0x4, "ninf"),
        (0x8, "pinf"),
        (0x30, "zero"),
        (0x10, "nzero"),
        (0x20, "pzero"),
        (0xc0, "sub"),
        (0x40, "nsub"),
        (0x80, "psub"),
        (0x300, "norm"),
        (0x100, "nnorm"),
        (0x200, "pnorm"),
    ];
    let mut remaining = value;
    let mut parts = Vec::new();
    for (bits, name) in NAMES {
        if remaining & bits == bits {
            parts.push(name);
            remaining &= !bits;
        }
    }
    if remaining != 0 {
        parts.push("fc?");
    }
    parts.join(" ")
}

fn modref_text(bits: u64) -> &'static str {
    match bits & 0b11 {
        0b01 => "read",
        0b10 => "write",
        0b11 => "readwrite",
        _ => "none",
    }
}

fn memory_text(value: u64) -> String {
    let version = value >> 56;
    let mut data = value & 0x00ff_ffff_ffff_ffff;
    if version == 0 {
        let argmem = data & 0b11;
        let inaccessiblemem = (data >> 2) & 0b11;
        let othermem = (data >> 4) & 0b11;
        data = argmem | (inaccessiblemem << 2) | (othermem << 4) | (othermem << 6);
    }
    let location_bits = |loc: u64| (data >> (loc * 2)) & 0b11;
    let mut effects = [0u64; 6];
    for loc in 0..6u64 {
        effects[loc as usize] = location_bits(loc);
    }
    let union = effects.iter().fold(0u64, |acc, bits| acc | bits);
    let total_read = union & 1 != 0;
    let total_write = union & 2 != 0;
    let combined = u64::from(total_read) | u64::from(total_write) << 1;
    let other = effects[3];
    let mut parts = Vec::new();
    if other != 0 || combined == other {
        parts.push(modref_text(other).to_owned());
    }
    let push_loc = |parts: &mut Vec<String>, prefix: &str, bits: u64| {
        if bits != other {
            parts.push(format!("{prefix}: {}", modref_text(bits)));
        }
    };
    push_loc(&mut parts, "argmem", effects[0]);
    push_loc(&mut parts, "inaccessiblemem", effects[1]);
    push_loc(&mut parts, "errnomem", effects[2]);
    let target_same = effects[4] == effects[5];
    if target_same {
        push_loc(&mut parts, "target_mem", effects[4]);
    } else {
        push_loc(&mut parts, "target_mem0", effects[4]);
        push_loc(&mut parts, "target_mem1", effects[5]);
    }
    if parts.is_empty() {
        parts.push("none".to_owned());
    }
    parts.join(", ")
}

fn attribute_int_text(kind: u64, value: u64) -> String {
    match kind {
        1 => format!("{value}"),
        25 => format!("{value}"),
        33 => {
            if value == 1 {
                "(sync)".to_owned()
            } else {
                String::new()
            }
        }
        51 => {
            let num = value & 0xffff_ffff;
            let elem = value >> 32;
            if num == u64::from(u32::MAX) {
                format!("{elem}")
            } else {
                format!("{elem},{num}")
            }
        }
        74 => {
            let max = value & 0xffff_ffff;
            let min = value >> 32;
            format!("{min},{max}")
        }
        82 => {
            let mut parts = Vec::new();
            if value & 1 != 0 {
                parts.push("alloc");
            }
            if value & 2 != 0 {
                parts.push("realloc");
            }
            if value & 4 != 0 {
                parts.push("free");
            }
            if value & 8 != 0 {
                parts.push("uninitialized");
            }
            if value & 16 != 0 {
                parts.push("zeroed");
            }
            if value & 32 != 0 {
                parts.push("aligned");
            }
            format!("\"{}\"", parts.join(","))
        }
        86 => memory_text(value),
        106 => denormal_fpenv_text(value),
        102 => captures_text(value),
        87 => nofpclass_text(value),
        103 => {
            if value == u64::MAX {
                String::new()
            } else {
                format!("{value}")
            }
        }
        _ => format!("{value}"),
    }
}

fn escape_attribute_string(value: &str) -> String {
    let mut out = String::new();
    for byte in value.bytes() {
        if (0x20..0x7f).contains(&byte) && byte != b'"' && byte != b'\\' {
            out.push(byte as char);
        } else {
            out.push_str(&format!("\\{byte:02X}"));
        }
    }
    out
}

fn attribute_text(attribute: &Attribute, types: &[Type], in_attr_group: bool) -> String {
    match attribute {
        Attribute::Known { kind } => attribute_kind_name(*kind).to_owned(),
        Attribute::KnownInt { kind, value } => {
            let inner = attribute_int_text(*kind, *value);
            let name = attribute_kind_name(*kind);
            match kind {
                1 => {
                    if in_attr_group {
                        format!("{name}={inner}")
                    } else {
                        format!("{name} {inner}")
                    }
                }
                25 => {
                    if in_attr_group {
                        format!("{name}={inner}")
                    } else {
                        format!("{name}({inner})")
                    }
                }
                41 | 42 => {
                    if in_attr_group {
                        format!("{name}={inner}")
                    } else {
                        format!("{name}({inner})")
                    }
                }
                103 => {
                    if inner.is_empty() {
                        name.to_owned()
                    } else if in_attr_group {
                        format!("{name}={inner}")
                    } else {
                        format!("{name}({inner})")
                    }
                }
                33 => {
                    if inner.is_empty() {
                        name.to_owned()
                    } else {
                        format!("{name}{inner}")
                    }
                }
                _ => {
                    if inner.is_empty() && matches!(kind, 102) {
                        name.to_owned()
                    } else {
                        format!("{name}({inner})")
                    }
                }
            }
        }
        Attribute::Typed { kind, ty } => {
            let name = attribute_kind_name(*kind);
            match ty {
                Some(ty) => format!("{name}({})", type_name(types, *ty)),
                None => name.to_owned(),
            }
        }
        Attribute::ConstantRange {
            kind,
            width,
            lower,
            upper,
        } => {
            format!(
                "{}(i{} {}, {})",
                attribute_kind_name(*kind),
                width,
                lower.signed_text(*width),
                upper.signed_text(*width)
            )
        }
        Attribute::ConstantRangeList {
            kind,
            width,
            ranges,
        } => {
            let parts: Vec<String> = ranges
                .iter()
                .map(|(lower, upper)| {
                    format!(
                        "({}, {})",
                        lower.signed_text(*width),
                        upper.signed_text(*width)
                    )
                })
                .collect();
            format!(
                "{}(i{} {})",
                attribute_kind_name(*kind),
                width,
                parts.join(", ")
            )
        }
        Attribute::Text(key) => format!("\"{}\"", escape_attribute_string(key)),
        Attribute::TextValue(key, value) => format!(
            "\"{}\"=\"{}\"",
            escape_attribute_string(key),
            escape_attribute_string(value)
        ),
    }
}

impl<'a> Printer<'a> {
    fn group_text(&self, group: &AttributeGroup, in_attr_group: bool) -> Vec<String> {
        let mut ordered: Vec<&Attribute> = group.attributes.iter().collect();
        ordered.sort_by_key(|attribute| attribute.sort_key());
        ordered
            .iter()
            .map(|attribute| attribute_text(attribute, &self.module.types, in_attr_group))
            .collect()
    }

    fn split_attributes(&self, index: u64) -> (Vec<String>, Vec<String>, Vec<Vec<String>>) {
        let mut function_parts = Vec::new();
        let mut return_parts = Vec::new();
        let mut param_parts: Vec<Vec<String>> = Vec::new();
        let Some(groups) = self.module.attribute_lists.get(index as usize).cloned() else {
            return (function_parts, return_parts, param_parts);
        };
        for group_id in groups {
            let Some(group) = self.module.attribute_groups.get(&group_id) else {
                continue;
            };
            let texts = self.group_text(group, false);
            if group.param_index == 0xffff_ffff {
                function_parts.extend(texts);
            } else if group.param_index >= 1 {
                let at = (group.param_index - 1) as usize;
                if param_parts.len() <= at {
                    param_parts.resize(at + 1, Vec::new());
                }
                param_parts[at].extend(texts);
            } else {
                return_parts.extend(texts);
            }
        }
        (function_parts, return_parts, param_parts)
    }
}

pub fn disassemble(module: &Module) -> String {
    Printer::new(module).module_text()
}
