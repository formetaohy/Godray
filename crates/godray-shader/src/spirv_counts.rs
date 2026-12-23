use rspirv::binary::Disassemble;
use rspirv::dr::{Instruction, Operand};
use rspirv::spirv::{MemorySemantics, Op, Scope, StorageClass, Word};

use crate::counts::{Block as PlanBlock, Instruction as PlanInstruction, Plan};
use crate::error::Result;
use crate::rewrite::{
    EditModule, emit_address_spec_constant, inst, prepare_physical_module,
    resolve_instrument_spec_id,
};

pub struct Instrumented {
    pub spirv: Vec<Word>,
    pub plan: Plan,
    pub spec_id: u32,
}

struct Emitter<'a> {
    edit: &'a mut EditModule,
    base: Word,
    uint: Word,
    ulong: Word,
    pointer: Word,
    scope: Word,
    semantics: Word,
    one: Word,
}

impl<'a> Emitter<'a> {
    fn new(edit: &'a mut EditModule, base: Word) -> Self {
        let uint = edit.type_int(32, false);
        let ulong = edit.type_int(64, false);
        let pointer = edit.type_pointer(StorageClass::PhysicalStorageBuffer, uint);
        let scope = edit.constant_u32(Scope::Device as u32);
        let semantics = edit.constant_u32(MemorySemantics::RELAXED.bits());
        let one = edit.constant_u32(1);
        Self {
            edit,
            base,
            uint,
            ulong,
            pointer,
            scope,
            semantics,
            one,
        }
    }

    fn append(
        &mut self,
        out: &mut Vec<Instruction>,
        opcode: Op,
        result_type: Word,
        operands: Vec<Operand>,
    ) -> Word {
        let id = self.edit.fresh_id();
        out.push(inst(opcode, Some(result_type), Some(id), operands));
        id
    }

    fn increment(&mut self, block: u32) -> Vec<Instruction> {
        let mut out = Vec::with_capacity(5);
        let offset = self.edit.constant_u64(u64::from(block) * 4);
        let address = self.append(
            &mut out,
            Op::IAdd,
            self.ulong,
            vec![Operand::IdRef(self.base), Operand::IdRef(offset)],
        );
        let pointer = self.append(
            &mut out,
            Op::ConvertUToPtr,
            self.pointer,
            vec![Operand::IdRef(address)],
        );
        self.append(
            &mut out,
            Op::AtomicIAdd,
            self.uint,
            vec![
                Operand::IdRef(pointer),
                Operand::IdScope(self.scope),
                Operand::IdMemorySemantics(self.semantics),
                Operand::IdRef(self.one),
            ],
        );
        out
    }
}

fn insertion_point(instructions: &[Instruction]) -> usize {
    let mut at = 0usize;
    for (index, instruction) in instructions.iter().enumerate() {
        match instruction.class.opcode {
            Op::Variable | Op::Phi => at = index + 1,
            Op::Line | Op::NoLine => {}
            _ => break,
        }
    }
    at
}

pub fn instrument(words: &[Word], spec_id: Option<u32>) -> Result<Instrumented> {
    let mut edit = EditModule::parse(words)?;
    let spec_id = resolve_instrument_spec_id(&edit, spec_id)?;
    prepare_physical_module(&mut edit);
    let base = emit_address_spec_constant(&mut edit, spec_id);
    let files = crate::debug::spirv_files(&edit.module);
    let mut plan = Plan::default();
    let mut block_count = 0u32;
    for function in &edit.module.functions {
        let mut location = None;
        for block in &function.blocks {
            let block_index = plan.blocks.len() as u32;
            let first_instruction = plan.instructions.len() as u32;
            let mut instruction_count = 0u32;
            for instruction in &block.instructions {
                crate::debug::update_spirv_location(instruction, &files, &mut location);
                plan.instructions.push(PlanInstruction {
                    index: first_instruction + instruction_count,
                    block: block_index,
                    text: edit
                        .raw_text(instruction)
                        .unwrap_or_else(|| instruction.disassemble()),
                    source: location.clone(),
                });
                instruction_count += 1;
            }
            plan.blocks.push(PlanBlock {
                index: block_index,
                first_instruction,
                instruction_count,
            });
            block_count += 1;
        }
    }
    if block_count == 0 {
        return Err(crate::error::Error::Parse(
            "shader has no executable blocks".to_owned(),
        ));
    }
    let mut increments = Vec::with_capacity(block_count as usize);
    {
        let mut emitter = Emitter::new(&mut edit, base);
        for block_index in 0..block_count {
            increments.push(emitter.increment(block_index));
        }
    }
    let mut block_index = 0usize;
    for function in &mut edit.module.functions {
        for block in &mut function.blocks {
            let at = insertion_point(&block.instructions);
            block
                .instructions
                .splice(at..at, increments[block_index].iter().cloned());
            block_index += 1;
        }
    }
    Ok(Instrumented {
        spirv: edit.assemble(),
        plan,
        spec_id,
    })
}
