use std::collections::{BTreeMap, BTreeSet};

use crate::debug::SourceLocation;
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
    pub source: Option<SourceLocation>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceExecution {
    pub file: Option<String>,
    pub line: u32,
    pub executions: u64,
    pub instructions: u64,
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
        self.append_located_block(block_instructions.into_iter().map(|text| (text, None)))
    }

    pub fn append_located_block(
        &mut self,
        block_instructions: impl IntoIterator<Item = (String, Option<SourceLocation>)>,
    ) -> u32 {
        let index = self.blocks.len() as u32;
        let first_instruction = self.instructions.len() as u32;
        let mut count = 0u32;
        for (text, source) in block_instructions {
            self.instructions.push(Instruction {
                index: first_instruction + count,
                block: index,
                text,
                source,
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

pub fn source_executions(plan: &Plan, counters: &Counters) -> Vec<SourceExecution> {
    let mut entries: BTreeMap<(Option<String>, u32), (u64, u64)> = BTreeMap::new();
    let mut block_lines: BTreeMap<u32, BTreeSet<(Option<String>, u32)>> = BTreeMap::new();
    for instruction in &plan.instructions {
        let Some(source) = &instruction.source else {
            continue;
        };
        let key = (source.file.clone(), source.line);
        let entry = entries.entry(key.clone()).or_default();
        let count = counters
            .instructions
            .get(instruction.index as usize)
            .copied()
            .unwrap_or(0);
        entry.1 = entry.1.saturating_add(count);
        if block_lines
            .entry(instruction.block)
            .or_default()
            .insert(key)
        {
            let block_count = counters
                .blocks
                .get(instruction.block as usize)
                .copied()
                .unwrap_or(0);
            entry.0 = entry.0.saturating_add(block_count);
        }
    }
    entries
        .into_iter()
        .map(
            |((file, line), (executions, instructions))| SourceExecution {
                file,
                line,
                executions,
                instructions,
            },
        )
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_executions_count_each_line_once_per_block() {
        let source = |line| Some(SourceLocation::new(Some("shader.hlsl".to_owned()), line, 0));
        let mut plan = Plan::default();
        plan.append_located_block([
            ("a".to_owned(), source(4)),
            ("b".to_owned(), source(4)),
            ("c".to_owned(), source(5)),
            ("d".to_owned(), None),
        ]);
        plan.append_located_block([("e".to_owned(), source(4))]);
        let counters = Counters {
            blocks: vec![10, 3],
            instructions: vec![10, 10, 10, 10, 3],
        };
        let rows = source_executions(&plan, &counters);
        assert_eq!(
            rows,
            vec![
                SourceExecution {
                    file: Some("shader.hlsl".to_owned()),
                    line: 4,
                    executions: 13,
                    instructions: 23,
                },
                SourceExecution {
                    file: Some("shader.hlsl".to_owned()),
                    line: 5,
                    executions: 10,
                    instructions: 10,
                },
            ]
        );
    }
}
