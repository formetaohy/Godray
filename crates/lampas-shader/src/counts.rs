use crate::error::{Error, Result};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Block {
    pub index: u32,
    pub first_instruction: u32,
    pub instruction_count: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Instruction {
    pub index: u32,
    pub block: u32,
    pub text: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Plan {
    pub blocks: Vec<Block>,
    pub instructions: Vec<Instruction>,
}

impl Plan {
    pub fn buffer_bytes(&self) -> u64 {
        (self.blocks.len() as u64).saturating_mul(4).max(16)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Counters {
    pub blocks: Vec<u64>,
    pub instructions: Vec<u64>,
}

pub fn decode(plan: &Plan, bytes: &[u8]) -> Result<Counters> {
    let needed = plan.blocks.len().saturating_mul(4);
    if bytes.len() < needed {
        return Err(Error::CounterBuffer {
            bytes: bytes.len(),
            needed,
        });
    }
    let blocks: Vec<u64> = blocks_from_bytes(bytes, plan.blocks.len());
    let instructions = plan
        .instructions
        .iter()
        .map(|instruction| blocks[instruction.block as usize])
        .collect();
    Ok(Counters {
        blocks,
        instructions,
    })
}

fn blocks_from_bytes(bytes: &[u8], count: usize) -> Vec<u64> {
    (0..count)
        .map(|index| {
            let offset = index * 4;
            u64::from(u32::from_le_bytes(
                bytes[offset..offset + 4]
                    .try_into()
                    .expect("four byte counter word"),
            ))
        })
        .collect()
}

impl Plan {
    pub fn append_block(&mut self, block_instructions: impl IntoIterator<Item = String>) -> u32 {
        let index = self.blocks.len() as u32;
        let first_instruction = self.instructions.len() as u32;
        let mut count = 0u32;
        for text in block_instructions {
            self.instructions.push(Instruction {
                index: first_instruction + count,
                block: index,
                text,
            });
            count += 1;
        }
        self.blocks.push(Block {
            index,
            first_instruction,
            instruction_count: count,
        });
        index
    }
}
