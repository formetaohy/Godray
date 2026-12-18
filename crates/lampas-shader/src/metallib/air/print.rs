use super::ir::*;

pub struct Printer<'a> {
    module: &'a Module,
    body: Option<&'a FunctionBody>,
    out: String,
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
            body: None,
            out: String::new(),
        }
    }

    fn value_kind(&self, id: u32) -> Option<&ValueKind> {
        if let Some(body) = self.body
            && id >= body.first_local
        {
            return body.local_kinds.get((id - body.first_local) as usize);
        }
        self.module.value_kinds.get(id as usize)
    }

    fn value_type(&self, id: u32) -> Option<u32> {
        if let Some(body) = self.body
            && id >= body.first_local
        {
            return body
                .local_types
                .get((id - body.first_local) as usize)
                .copied();
        }
        self.module.value_types.get(id as usize).copied()
    }

    fn global_ref(&self, id: u32) -> Option<&GlobalValue> {
        match self.value_kind(id) {
            Some(ValueKind::Global(index)) => self.module.globals.get(*index),
            _ => None,
        }
    }

    fn constant(&self, id: u32, depth: u32) -> String {
        let Some(ValueKind::Constant(constant)) = self.value_kind(id) else {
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
                let ty = self.value_type(id).unwrap_or(0);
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
                type_name(&self.module.types, self.value_type(id).unwrap_or(0)),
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
        if let Some(ValueKind::Constant(constant)) = self.value_kind(id) {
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
        let ty = self.value_type(id).unwrap_or(0);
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
        if matches!(self.value_kind(id), Some(ValueKind::Constant(_))) {
            return self.constant(id, depth + 1);
        }
        format!("%{id}")
    }

    fn flags_text(&self, flags: u64) -> String {
        let mut parts = Vec::new();
        if flags & 0x8000 != 0 {
            parts.push("nuw");
        }
        if flags & 0x4000 != 0 {
            parts.push("nsw");
        }
        if flags & 0x2000 != 0 {
            parts.push("exact");
        }
        if flags & 0x800 != 0 {
            parts.push("fast");
        }
        parts.join(" ")
    }

    fn render_instruction(&self, instruction: &Instruction, value: Option<u32>) -> String {
        let mut out = String::new();
        if let Some(id) = value {
            out.push_str(&format!("%{id} = "));
        }
        let types = &self.module.types;
        match instruction {
            Instruction::Binop {
                kind,
                flags,
                result_type,
                operands,
            } => {
                let flag_text = self.flags_text(*flags);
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
                    "br label %bb{}",
                    targets.first().copied().unwrap_or(0)
                )),
                Some(cond) => out.push_str(&format!(
                    "br i1 {}, label %bb{}, label %bb{}",
                    self.operand_ref(*cond, 0),
                    targets.first().copied().unwrap_or(0),
                    targets.get(1).copied().unwrap_or(0),
                )),
            },
            Instruction::Switch {
                condition,
                default,
                cases,
            } => {
                out.push_str(&format!(
                    "switch {}, label %bb{} [",
                    self.typed_operand(*condition, 0),
                    default
                ));
                for (case, target) in cases {
                    out.push_str(&format!(
                        "\n    {} label %{target}",
                        self.typed_operand(*case, 0)
                    ));
                }
                out.push_str("\n  ]");
            }
            Instruction::IndirectBr { address, targets } => {
                let labels: Vec<String> = targets
                    .iter()
                    .map(|target| format!("label %bb{target}"))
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
                ..
            } => {
                out.push_str("invoke ");
                self.render_call(&mut out, *function_ty, *callee, args);
                out.push_str(&format!(
                    "\n          to label %bb{normal} unwind label %bb{unwind}"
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
                        format!("[ {}, %bb{} ]", self.operand_ref(*value, 0), block)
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
                ..
            } => {
                let tail = match tail_kind {
                    1 => "tail ",
                    2 => "musttail ",
                    3 => "notail ",
                    _ => "",
                };
                let fmf = if *fast_math != 0 { "fast " } else { "" };
                out.push_str(&format!("{tail}call {fmf}"));
                self.render_call(&mut out, *function_ty, *callee, args);
            }
            Instruction::CallBr {
                default_dest,
                indirect,
                callee,
                args,
                function_ty,
                ..
            } => {
                out.push_str("callbr ");
                self.render_call(&mut out, *function_ty, *callee, args);
                let labels: Vec<String> =
                    indirect.iter().map(|bb| format!("label %bb{bb}")).collect();
                out.push_str(&format!(
                    "\n          to label %bb{default_dest} [{}]",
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
                    Some(target) => out.push_str(&format!(" unwind label %{target}")),
                    None => out.push_str(" unwind to caller"),
                }
            }
            Instruction::CatchRet { pad, target } => {
                out.push_str(&format!(
                    "catchret from {} to label %bb{target}",
                    self.operand_ref(*pad, 0)
                ));
            }
            Instruction::CatchSwitch {
                parent,
                handlers,
                unwind,
            } => {
                let labels: Vec<String> =
                    handlers.iter().map(|bb| format!("label %bb{bb}")).collect();
                out.push_str(&format!(
                    "catchswitch within {} [{}]",
                    self.operand_ref(*parent, 0),
                    labels.join(", ")
                ));
                match unwind {
                    Some(target) => out.push_str(&format!(" unwind label %{target}")),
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

    fn render_call(&self, out: &mut String, function_ty: u32, callee: u32, args: &[u32]) {
        let result_ty = match self.module.types.get(function_ty as usize) {
            Some(Type::Function { result, .. }) => *result,
            _ => 0,
        };
        out.push_str(&format!(
            "{} {}",
            type_name(&self.module.types, result_ty),
            self.operand_ref(callee, 0)
        ));
        let parts: Vec<String> = args.iter().map(|arg| self.typed_operand(*arg, 0)).collect();
        out.push_str(&format!("({})", parts.join(", ")));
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
        for global in module.globals.iter() {
            let slot = 0u32;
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
                .find(|body| body.slot == index as u32)
            {
                self.render_function(global, body);
            } else {
                self.render_function_declare(global);
            }
        }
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
        let mut signature: Vec<String> = params
            .iter()
            .map(|param| type_name(&module.types, *param))
            .collect();
        if *vararg {
            signature.push("...".to_owned());
        }
        self.out.push_str(&format!(
            "declare {} @{}({})\n\n",
            type_name(&module.types, *result),
            escape_name(&global.name),
            signature.join(", ")
        ));
    }

    fn render_function(&mut self, global: &GlobalValue, body: &'a FunctionBody) {
        let module = self.module;
        let Some(Type::Function {
            vararg,
            result,
            params,
        }) = module.types.get(global.type_id as usize)
        else {
            return;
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
                match name {
                    Some(name) => format!("{} %{name}", type_name(&module.types, *param)),
                    None => format!("{} %{arg_slot}", type_name(&module.types, *param)),
                }
            })
            .collect();
        if *vararg {
            signature.push("...".to_owned());
        }
        self.out.push_str(&format!(
            "define {} @{}({}) {{\n",
            type_name(&module.types, *result),
            escape_name(&global.name),
            signature.join(", ")
        ));
        let previous = self.body.replace(body);
        let mut block_index = 0u32;
        let entry_label = body
            .block_names
            .iter()
            .find(|(id, _)| *id == 0)
            .map(|(_, name)| escape_name(name))
            .unwrap_or_else(|| "bb0".to_owned());
        self.out.push_str(&format!("{entry_label}:\n"));
        for (position, instruction) in body.instructions.iter().enumerate() {
            let value = body.instruction_values.get(position).copied().flatten();
            let line = self.render_instruction(instruction, value);
            self.out.push_str(&format!("  {line}\n"));
            if instruction.is_terminator() && position + 1 < body.instructions.len() {
                block_index += 1;
                let label = body
                    .block_names
                    .iter()
                    .find(|(id, _)| *id == block_index)
                    .map(|(_, name)| escape_name(name))
                    .unwrap_or_else(|| format!("bb{block_index}"));
                self.out.push_str(&format!("{label}:\n"));
            }
        }
        self.body = previous;
        self.out.push_str("}\n\n");
    }

    fn render_metadata(&mut self) {
        let strings = self.module.metadata.strings.len();
        for (index, text) in self.module.metadata.strings.iter().enumerate() {
            self.out.push_str(&format!(
                "!{} = !{{\"{}\"}}\n",
                index,
                text.replace('\\', "\\\\").replace('"', "\\\"")
            ));
        }
        for (index, item) in self.module.metadata.items.iter().enumerate() {
            let id = strings + index;
            match item {
                MetadataItem::Value { ty, value } => {
                    self.out.push_str(&format!(
                        "!{id} = !{{{} {}}}\n",
                        type_name(&self.module.types, *ty),
                        self.operand_ref(*value, 0)
                    ));
                }
                MetadataItem::Node { distinct, operands } => {
                    let parts: Vec<String> = operands
                        .iter()
                        .map(|operand| match operand {
                            MdRef::Null => "null".to_owned(),
                            MdRef::String(i) => format!("!{i}"),
                            MdRef::Item(other) => format!("!{}", strings + *other as usize),
                        })
                        .collect();
                    let prefix = if *distinct { "distinct " } else { "" };
                    self.out
                        .push_str(&format!("!{id} = {prefix}!{{{}}}\n", parts.join(", ")));
                }
                MetadataItem::Other { code, .. } => {
                    self.out.push_str(&format!("!{id} = !{{!other {code}}}\n"));
                }
            }
        }
        for (name, operands) in &self.module.metadata.named {
            let parts: Vec<String> = operands
                .iter()
                .map(|operand| match operand {
                    MdRef::Null => "null".to_owned(),
                    MdRef::String(i) => format!("!{i}"),
                    MdRef::Item(other) => format!("!{}", strings + *other as usize),
                })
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

pub fn disassemble(module: &Module) -> String {
    Printer::new(module).module_text()
}

pub fn function_instruction_lines<'a>(module: &'a Module, body: &'a FunctionBody) -> Vec<String> {
    let mut printer = Printer::new(module);
    printer.body = Some(body);
    body.instructions
        .iter()
        .enumerate()
        .map(|(position, instruction)| {
            let value = body.instruction_values.get(position).copied().flatten();
            printer.render_instruction(instruction, value)
        })
        .collect()
}
