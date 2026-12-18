use crate::error::{Error, Result};

const OPERAND_TYPE_IMMEDIATE32: u32 = 4;
const OPERAND_TYPE_IMMEDIATE64: u32 = 5;

#[derive(Clone, Debug)]
pub(super) struct Operand {
    pub start: usize,
    pub len: usize,
    pub header: u32,
    pub register_type: u32,
    pub index_dimension: u32,
    pub relative: bool,
    pub index: Vec<Option<u32>>,
    pub immediate: Option<u32>,
    pub immediate_count: u8,
    pub immediates: [u32; 4],
    pub relative_operand: Option<Box<Operand>>,
}

impl Operand {
    pub fn selection_mode(&self) -> u32 {
        (self.header >> 2) & 3
    }

    pub fn component_mask(&self) -> u8 {
        match self.selection_mode() {
            0 => ((self.header >> 4) & 0xf) as u8,
            1 => {
                let swizzle = (self.header >> 4) & 0xff;
                let mut mask = 0u8;
                for lane in 0..4 {
                    let component = ((swizzle >> (lane * 2)) & 3) as u8;
                    mask |= 1 << component;
                }
                mask
            }
            2 => 1 << ((self.header >> 4) & 3),
            _ => 0,
        }
    }
}

fn consume_operand(tokens: &[u32], start: usize, end: usize, depth: u32) -> Result<Operand> {
    if depth > 8 {
        return Err(Error::DxbcMalformed("operand nesting exceeds limit"));
    }
    let mut cursor = start;
    let header = *tokens
        .get(cursor)
        .filter(|_| cursor < end)
        .ok_or(Error::DxbcMalformed("truncated operand header"))?;
    cursor += 1;
    if header & 0x8000_0000 != 0 {
        let mut extra = *tokens
            .get(cursor)
            .filter(|_| cursor < end)
            .ok_or(Error::DxbcMalformed("truncated extended operand"))?;
        cursor += 1;
        while extra & 0x8000_0000 != 0 {
            extra = *tokens
                .get(cursor)
                .filter(|_| cursor < end)
                .ok_or(Error::DxbcMalformed("truncated double extended operand"))?;
            cursor += 1;
        }
    }
    let num_components = header & 3;
    let register_type = (header >> 12) & 0xff;
    let index_dimension = (header >> 20) & 3;
    let mut relative = false;
    let mut index = Vec::with_capacity(index_dimension as usize);
    let mut relative_operand = None;
    for dimension in 0..index_dimension {
        let representation = (header >> (22 + 3 * dimension)) & 7;
        let read = |cursor: usize| -> Result<u32> {
            tokens
                .get(cursor)
                .filter(|_| cursor < end)
                .copied()
                .ok_or(Error::DxbcMalformed("truncated operand index"))
        };
        let immediate = match representation {
            0 => {
                let value = read(cursor)?;
                cursor += 1;
                Some(value)
            }
            1 => {
                let low = read(cursor)?;
                let _high = read(cursor + 1)?;
                cursor += 2;
                Some(low)
            }
            2 => None,
            3 => {
                let value = read(cursor)?;
                cursor += 1;
                Some(value)
            }
            4 => {
                let low = read(cursor)?;
                let _high = read(cursor + 1)?;
                cursor += 2;
                Some(low)
            }
            _ => return Err(Error::DxbcMalformed("invalid index representation")),
        };
        if matches!(representation, 2..=4) {
            relative = true;
            let relative = consume_operand(tokens, cursor, end, depth + 1)?;
            cursor = relative.start + relative.len;
            relative_operand = Some(Box::new(relative));
        }
        index.push(immediate);
    }
    let mut immediate = None;
    let mut immediate_count = 0u8;
    let mut immediates = [0u32; 4];
    if register_type == OPERAND_TYPE_IMMEDIATE32 || register_type == OPERAND_TYPE_IMMEDIATE64 {
        let components = match num_components {
            0 => 0usize,
            1 => 1usize,
            2 => 4usize,
            other => {
                return Err(Error::DxbcUnsupported(format!(
                    "operand component count {other}"
                )));
            }
        };
        let words = if register_type == OPERAND_TYPE_IMMEDIATE64 {
            components * 2
        } else {
            components
        };
        if words > 0 {
            immediate = tokens.get(cursor).filter(|_| cursor < end).copied();
            for (index, slot) in immediates.iter_mut().take(components.min(4)).enumerate() {
                let offset = cursor
                    + index
                        * if register_type == OPERAND_TYPE_IMMEDIATE64 {
                            2
                        } else {
                            1
                        };
                if offset < end
                    && let Some(&value) = tokens.get(offset)
                {
                    *slot = value;
                }
            }
            immediate_count = components.min(4) as u8;
        }
        cursor = cursor
            .checked_add(words)
            .filter(|next| *next <= end)
            .ok_or(Error::DxbcMalformed("truncated immediate operand"))?;
    }
    if cursor > end {
        return Err(Error::DxbcMalformed("operand exceeds instruction"));
    }
    Ok(Operand {
        start,
        len: cursor - start,
        header,
        register_type,
        index_dimension,
        relative,
        index,
        immediate,
        immediate_count,
        immediates,
        relative_operand,
    })
}

pub(super) fn parse_instruction(
    tokens: &[u32],
    start: usize,
    len: usize,
    operand_start: usize,
) -> Result<Vec<Operand>> {
    let end = start
        .checked_add(len)
        .filter(|end| *end <= tokens.len())
        .ok_or(Error::DxbcMalformed("instruction exceeds program"))?;
    let mut cursor = operand_start;
    let mut operands = Vec::new();
    while cursor < end {
        let operand = consume_operand(tokens, cursor, end, 0)?;
        if operand.len == 0 {
            return Err(Error::DxbcMalformed("empty operand"));
        }
        cursor = operand.start + operand.len;
        operands.push(operand);
    }
    Ok(operands)
}

pub(super) fn parse_operands(tokens: &[u32]) -> Result<Vec<Operand>> {
    parse_instruction(tokens, 0, tokens.len(), 0)
}
