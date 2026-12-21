use crate::error::{Error, Result};

pub const MODULE_BLOCK: u32 = 8;
pub const PARAMATTR_BLOCK: u32 = 9;
pub const PARAMATTR_GROUP_BLOCK: u32 = 10;
pub const CONSTANTS_BLOCK: u32 = 11;
pub const FUNCTION_BLOCK: u32 = 12;
pub const VALUE_SYMTAB_BLOCK: u32 = 14;
pub const METADATA_BLOCK: u32 = 15;
pub const METADATA_ATTACHMENT_BLOCK: u32 = 16;
pub const TYPE_BLOCK: u32 = 17;
pub const USELIST_BLOCK: u32 = 18;

pub const TYPE_NUMENTRY: u32 = 1;
pub const TYPE_VOID: u32 = 2;
pub const TYPE_FLOAT: u32 = 3;
pub const TYPE_DOUBLE: u32 = 4;
pub const TYPE_LABEL: u32 = 5;
pub const TYPE_OPAQUE: u32 = 6;
pub const TYPE_INTEGER: u32 = 7;
pub const TYPE_POINTER: u32 = 8;
pub const TYPE_FUNCTION_OLD: u32 = 9;
pub const TYPE_HALF: u32 = 10;
pub const TYPE_BFLOAT: u32 = 23;
pub const TYPE_ARRAY: u32 = 11;
pub const TYPE_VECTOR: u32 = 12;
pub const TYPE_METADATA: u32 = 16;
pub const TYPE_STRUCT_ANON: u32 = 18;
pub const TYPE_STRUCT_NAME: u32 = 19;
pub const TYPE_STRUCT_NAMED: u32 = 20;
pub const TYPE_FUNCTION: u32 = 21;

pub const CST_SETTYPE: u32 = 1;
pub const CST_NULL: u32 = 2;
pub const CST_UNDEF: u32 = 3;
pub const CST_INTEGER: u32 = 4;
pub const CST_WIDE_INTEGER: u32 = 5;
pub const CST_FLOAT: u32 = 6;
pub const CST_AGGREGATE: u32 = 7;
pub const CST_CE_CAST: u32 = 11;

pub const METADATA_STRING: u32 = 1;
pub const METADATA_VALUE: u32 = 2;
pub const METADATA_NODE: u32 = 3;
pub const METADATA_NAME: u32 = 4;
pub const METADATA_DISTINCT_NODE: u32 = 5;
pub const METADATA_KIND: u32 = 6;
pub const METADATA_LOCATION: u32 = 7;
pub const METADATA_OLD_NODE: u32 = 8;
pub const METADATA_OLD_FN_NODE: u32 = 9;
pub const METADATA_NAMED_NODE: u32 = 10;
pub const METADATA_ATTACHMENT: u32 = 11;

pub const MODULE_FUNCTION: u32 = 8;
pub const MODULE_GLOBALVAR: u32 = 7;
pub const MODULE_ALIAS: u32 = 9;

const BLOCKINFO_BLOCK: u32 = 0;
const BLOCKINFO_SETBID: u32 = 1;

const END_BLOCK: u64 = 0;
const ENTER_SUBBLOCK: u64 = 1;
const DEFINE_ABBREV: u64 = 2;
const UNABBREV_RECORD: u64 = 3;

const MAX_FIELDS: usize = 1 << 20;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Record {
    pub code: u32,
    pub fields: Vec<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Entry {
    Record(Record),
    Block(Block),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Block {
    pub id: u32,
    pub entries: Vec<Entry>,
}

impl Block {
    pub fn records(&self) -> impl Iterator<Item = &Record> {
        self.entries.iter().filter_map(|entry| match entry {
            Entry::Record(record) => Some(record),
            Entry::Block(_) => None,
        })
    }

    pub fn blocks(&self) -> impl Iterator<Item = &Block> {
        self.entries.iter().filter_map(|entry| match entry {
            Entry::Block(block) => Some(block),
            Entry::Record(_) => None,
        })
    }

    pub fn first_block(&self, id: u32) -> Option<&Block> {
        self.blocks().find(|block| block.id == id)
    }
}

struct Bits<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Bits<'a> {
    fn read(&mut self, width: u32) -> Result<u64> {
        if width > 64 {
            return Err(Error::BitcodeMalformed("bit width exceeds 64"));
        }
        let mut value = 0u64;
        for bit in 0..width {
            let index = self.pos + bit as usize;
            let byte = *self
                .data
                .get(index >> 3)
                .ok_or(Error::BitcodeMalformed("bitstream is truncated"))?;
            if (byte >> (index & 7)) & 1 == 1 {
                value |= 1u64 << bit;
            }
        }
        self.pos += width as usize;
        Ok(value)
    }

    fn vbr(&mut self, width: u32) -> Result<u64> {
        if width < 2 {
            return Err(Error::BitcodeMalformed("vbr width is too small"));
        }
        let mut value = 0u64;
        let mut shift = 0u32;
        loop {
            let chunk = self.read(width)?;
            value |= (chunk & !(1u64 << (width - 1))) << shift;
            if chunk & (1u64 << (width - 1)) == 0 {
                return Ok(value);
            }
            shift += width - 1;
            if shift > 63 {
                return Err(Error::BitcodeMalformed("vbr value exceeds 64 bits"));
            }
        }
    }

    fn align32(&mut self) {
        if !self.pos.is_multiple_of(32) {
            self.pos += 32 - (self.pos % 32);
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Operand {
    Literal(u64),
    Fixed(u32),
    Vbr(u32),
    Array(Box<Operand>),
    Char6,
    Blob,
}

fn parse_abbrev(bits: &mut Bits) -> Result<Vec<Operand>> {
    let count = bits.vbr(5)? as usize;
    let mut operands = Vec::with_capacity(count);
    let mut index = 0;
    while index < count {
        let literal = bits.read(1)?;
        if literal == 1 {
            operands.push(Operand::Literal(bits.vbr(8)?));
        } else {
            match bits.read(3)? {
                1 => operands.push(Operand::Fixed(bits.vbr(5)? as u32)),
                2 => operands.push(Operand::Vbr(bits.vbr(5)? as u32)),
                3 => {
                    if index + 1 >= count {
                        return Err(Error::BitcodeMalformed(
                            "array abbrev operand has no element type",
                        ));
                    }
                    operands.push(Operand::Array(Box::new(parse_element(bits)?)));
                    index += 1;
                }
                4 => operands.push(Operand::Char6),
                5 => operands.push(Operand::Blob),
                _ => {
                    return Err(Error::BitcodeMalformed("unknown abbrev encoding"));
                }
            }
        }
        index += 1;
    }
    Ok(operands)
}

fn parse_element(bits: &mut Bits) -> Result<Operand> {
    let literal = bits.read(1)?;
    if literal == 1 {
        return Ok(Operand::Literal(bits.vbr(8)?));
    }
    match bits.read(3)? {
        1 => Ok(Operand::Fixed(bits.vbr(5)? as u32)),
        2 => Ok(Operand::Vbr(bits.vbr(5)? as u32)),
        4 => Ok(Operand::Char6),
        _ => Err(Error::BitcodeMalformed("invalid array element encoding")),
    }
}

fn read_operand(bits: &mut Bits, operand: &Operand) -> Result<Vec<u64>> {
    match operand {
        Operand::Literal(value) => Ok(vec![*value]),
        Operand::Fixed(width) => Ok(vec![bits.read(*width)?]),
        Operand::Vbr(width) => Ok(vec![bits.vbr(*width)?]),
        Operand::Char6 => {
            let value = bits.read(6)? as u32;
            let ascii = match value {
                0..=25 => u64::from(b'a' + value as u8),
                26..=51 => u64::from(b'A' + (value - 26) as u8),
                52..=61 => u64::from(b'0' + (value - 52) as u8),
                62 => u64::from(b'.'),
                _ => u64::from(b'_'),
            };
            Ok(vec![ascii])
        }
        Operand::Array(element) => {
            let count = bits.vbr(6)? as usize;
            if count > MAX_FIELDS {
                return Err(Error::BitcodeMalformed("abbrev array is implausibly long"));
            }
            let mut values = Vec::with_capacity(count);
            for _ in 0..count {
                values.extend(read_operand(bits, element)?);
            }
            Ok(values)
        }
        Operand::Blob => {
            let count = bits.vbr(6)? as usize;
            if count > MAX_FIELDS {
                return Err(Error::BitcodeMalformed("abbrev blob is implausibly long"));
            }
            bits.align32();
            let mut values = Vec::with_capacity(count);
            for _ in 0..count {
                values.push(bits.read(8)?);
            }
            bits.align32();
            Ok(values)
        }
    }
}

fn read_record(bits: &mut Bits, operands: &[Operand]) -> Result<Vec<u64>> {
    let mut fields = Vec::new();
    for operand in operands {
        if fields.len() > MAX_FIELDS {
            return Err(Error::BitcodeMalformed("record is implausibly long"));
        }
        fields.extend(read_operand(bits, operand)?);
    }
    Ok(fields)
}

struct Scope {
    width: u32,
    abbrevs: Vec<Vec<Operand>>,
}

fn parse_block(
    bits: &mut Bits,
    block_id: u32,
    width: u32,
    end: usize,
    inherited: &[Vec<Operand>],
    blockinfo: &mut Vec<(u32, Vec<Vec<Operand>>)>,
) -> Result<Block> {
    let mut scope = Scope {
        width,
        abbrevs: inherited.to_vec(),
    };
    let mut entries = Vec::new();
    while bits.pos < end {
        let id = bits.read(scope.width)?;
        match id {
            END_BLOCK => {
                bits.align32();
                bits.pos = end;
                break;
            }
            ENTER_SUBBLOCK => {
                let sub_id = bits.vbr(8)? as u32;
                let sub_width = bits.vbr(4)? as u32;
                if sub_width == 0 || sub_width > 32 {
                    return Err(Error::BitcodeMalformed("subblock abbrev width is invalid"));
                }
                bits.align32();
                let length = bits.read(32)? as usize;
                if length > bits.data.len() {
                    return Err(Error::BitcodeMalformed("subblock length is implausible"));
                }
                let sub_end = bits
                    .pos
                    .checked_add(
                        length
                            .checked_mul(32)
                            .ok_or(Error::BitcodeMalformed("subblock end overflow"))?,
                    )
                    .ok_or(Error::BitcodeMalformed("subblock end overflow"))?;
                if sub_end > bits.data.len() * 8 {
                    return Err(Error::BitcodeMalformed("subblock extends past the stream"));
                }
                if sub_id == BLOCKINFO_BLOCK {
                    parse_blockinfo(bits, sub_end, blockinfo)?;
                } else {
                    let info = blockinfo
                        .iter()
                        .filter(|(bid, _)| *bid == sub_id)
                        .flat_map(|(_, abbrevs)| abbrevs.clone())
                        .collect::<Vec<_>>();
                    entries.push(Entry::Block(parse_block(
                        bits, sub_id, sub_width, sub_end, &info, blockinfo,
                    )?));
                }
                if bits.pos < sub_end {
                    bits.pos = sub_end;
                }
            }
            DEFINE_ABBREV => {
                scope.abbrevs.push(parse_abbrev(bits)?);
            }
            UNABBREV_RECORD => {
                let code = bits.vbr(6)? as u32;
                let count = bits.vbr(6)? as usize;
                if count > MAX_FIELDS {
                    return Err(Error::BitcodeMalformed("record is implausibly long"));
                }
                let mut fields = Vec::with_capacity(count);
                for _ in 0..count {
                    fields.push(bits.vbr(6)?);
                }
                entries.push(Entry::Record(Record { code, fields }));
            }
            _ => {
                let index = (id - 4) as usize;
                let Some(operands) = scope.abbrevs.get(index).cloned() else {
                    return Err(Error::BitcodeMalformed(
                        "record uses undefined abbreviation",
                    ));
                };
                let mut fields = read_record(bits, &operands)?;
                if fields.is_empty() {
                    return Err(Error::BitcodeMalformed("abbreviated record is empty"));
                }
                let code = fields.remove(0) as u32;
                entries.push(Entry::Record(Record { code, fields }));
            }
        }
    }
    Ok(Block {
        id: block_id,
        entries,
    })
}

fn parse_blockinfo(
    bits: &mut Bits,
    end: usize,
    blockinfo: &mut Vec<(u32, Vec<Vec<Operand>>)>,
) -> Result<()> {
    let width = 2u32;
    let mut current: Option<u32> = None;
    let mut local: Vec<Vec<Operand>> = Vec::new();
    while bits.pos < end {
        let id = bits.read(width)?;
        match id {
            END_BLOCK => {
                bits.pos = end;
                break;
            }
            ENTER_SUBBLOCK => {
                let _ = bits.vbr(8)?;
                let _ = bits.vbr(4)?;
                bits.align32();
                let length = bits.read(32)? as usize;
                bits.pos = bits.pos.saturating_add(length.saturating_mul(32));
            }
            DEFINE_ABBREV => {
                let operands = parse_abbrev(bits)?;
                if let Some(bid) = current {
                    match blockinfo.iter_mut().find(|(entry, _)| *entry == bid) {
                        Some((_, abbrevs)) => abbrevs.push(operands),
                        None => blockinfo.push((bid, vec![operands])),
                    }
                } else {
                    local.push(operands);
                }
            }
            UNABBREV_RECORD => {
                let code = bits.vbr(6)? as u32;
                let count = bits.vbr(6)? as usize;
                if count > MAX_FIELDS {
                    return Err(Error::BitcodeMalformed("blockinfo record is too long"));
                }
                let mut fields = Vec::with_capacity(count);
                for _ in 0..count {
                    fields.push(bits.vbr(6)?);
                }
                if code == BLOCKINFO_SETBID {
                    current = fields.first().map(|value| *value as u32);
                }
            }
            _ => {
                return Err(Error::BitcodeMalformed(
                    "blockinfo uses abbreviations unexpectedly",
                ));
            }
        }
    }
    Ok(())
}

pub fn parse(data: &[u8]) -> Result<Block> {
    if data.len() < 4 || &data[..4] != b"BC\xc0\xde" {
        return Err(Error::BitcodeMalformed("missing LLVM bitcode magic"));
    }
    let mut bits = Bits { data, pos: 32 };
    let mut blockinfo = Vec::new();
    let end = data.len() * 8;
    let mut top = Block {
        id: u32::MAX,
        entries: Vec::new(),
    };
    while bits.pos + 2 <= end {
        let id = bits.read(2)?;
        match id {
            ENTER_SUBBLOCK => {
                let block_id = bits.vbr(8)? as u32;
                let width = bits.vbr(4)? as u32;
                if width == 0 || width > 32 {
                    return Err(Error::BitcodeMalformed("block abbrev width is invalid"));
                }
                bits.align32();
                let length = bits.read(32)? as usize;
                let sub_end = bits
                    .pos
                    .checked_add(
                        length
                            .checked_mul(32)
                            .ok_or(Error::BitcodeMalformed("block end overflow"))?,
                    )
                    .ok_or(Error::BitcodeMalformed("block end overflow"))?;
                if sub_end > end {
                    return Err(Error::BitcodeMalformed("block extends past the stream"));
                }
                if block_id == BLOCKINFO_BLOCK {
                    parse_blockinfo(&mut bits, sub_end, &mut blockinfo)?;
                } else {
                    let info = blockinfo
                        .iter()
                        .filter(|(bid, _)| *bid == block_id)
                        .flat_map(|(_, abbrevs)| abbrevs.clone())
                        .collect::<Vec<_>>();
                    top.entries.push(Entry::Block(parse_block(
                        &mut bits,
                        block_id,
                        width,
                        sub_end,
                        &info,
                        &mut blockinfo,
                    )?));
                }
                if bits.pos < sub_end {
                    bits.pos = sub_end;
                }
            }
            END_BLOCK => break,
            _ => {
                return Err(Error::BitcodeMalformed("unexpected top level record"));
            }
        }
    }
    Ok(top)
}

pub fn signed_decode(value: u64) -> i64 {
    if value & 1 == 0 {
        (value >> 1) as i64
    } else if value != 1 {
        (!(value >> 1)).wrapping_add(1) as i64
    } else {
        i64::MIN
    }
}
