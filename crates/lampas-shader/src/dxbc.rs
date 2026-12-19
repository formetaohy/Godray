pub mod access_trace;
pub mod counts;
pub mod meshout;
pub mod meshstage;
pub mod message;
pub mod reflect;
pub mod signature;
pub mod spdb;
pub mod trace;

mod access;
mod checksum;
mod mnemonics;
mod operand;
mod recover;

pub(crate) use access::access;
pub use checksum::dxbc_checksum;

const OPCODE_DCL_GS_OUTPUT_PRIMITIVE_TOPOLOGY: u32 = 92;
const OPCODE_DCL_GS_INPUT_PRIMITIVE: u32 = 93;
const OPCODE_DCL_GS_MAX_OUTPUT_VERTEX_COUNT: u32 = 94;
const OPCODE_CUSTOM_DATA: u32 = 53;

const TOPOLOGY_POINT_LIST: u32 = 1;
const TOPOLOGY_LINE_LIST: u32 = 2;
const TOPOLOGY_LINE_STRIP: u32 = 3;
const TOPOLOGY_TRIANGLE_LIST: u32 = 4;
const TOPOLOGY_TRIANGLE_STRIP: u32 = 5;
const TOPOLOGY_LINE_LIST_ADJ: u32 = 10;
const TOPOLOGY_LINE_STRIP_ADJ: u32 = 11;
const TOPOLOGY_TRIANGLE_LIST_ADJ: u32 = 12;
const TOPOLOGY_TRIANGLE_STRIP_ADJ: u32 = 13;

pub fn is_container(code: &[u8]) -> bool {
    code.len() >= 32 && &code[..4] == b"DXBC"
}

pub fn shader_model(code: &[u8]) -> Option<(u8, u8)> {
    let chunk = shader_chunk(code)?;
    let token = read_u32(chunk, 0)?;
    Some((((token >> 4) & 0xf) as u8, (token & 0xf) as u8))
}

fn read_u32(data: &[u8], offset: usize) -> Option<u32> {
    let bytes = data.get(offset..offset.checked_add(4)?)?;
    Some(u32::from_le_bytes(bytes.try_into().ok()?))
}

fn shader_chunk(code: &[u8]) -> Option<&[u8]> {
    if code.len() < 32 || &code[..4] != b"DXBC" {
        return None;
    }
    let chunk_count = read_u32(code, 28)? as usize;
    for index in 0..chunk_count {
        let offset = read_u32(code, 32usize.checked_add(index.checked_mul(4)?)?)? as usize;
        let fourcc = code.get(offset..offset.checked_add(4)?)?;
        if fourcc != b"SHEX" && fourcc != b"SHDR" {
            continue;
        }
        let size = read_u32(code, offset.checked_add(4)?)? as usize;
        let start = offset.checked_add(8)?;
        let end = start.checked_add(size)?;
        return code.get(start..end);
    }
    None
}

pub fn geometry_output_topology(code: &[u8]) -> Option<u32> {
    let chunk = shader_chunk(code)?;
    let (chunks, remainder) = chunk.as_chunks::<4>();
    if !remainder.is_empty() {
        return None;
    }
    let tokens: Vec<u32> = chunks
        .iter()
        .map(|word| u32::from_le_bytes(*word))
        .collect();
    if tokens.len() < 2 {
        return None;
    }
    let program_type = tokens[0] >> 16;
    if program_type != 2 {
        return None;
    }
    let mut cursor = 2usize;
    while cursor < tokens.len() {
        let token = tokens[cursor];
        let opcode = token & 0x7ff;
        if opcode == OPCODE_DCL_GS_OUTPUT_PRIMITIVE_TOPOLOGY {
            return Some((token >> 11) & 0x1f);
        }
        let length = ((token >> 24) & 0x7f) as usize;
        if length == 0 {
            return None;
        }
        if opcode == OPCODE_CUSTOM_DATA {
            let custom_length = *tokens.get(cursor + 1)? as usize;
            cursor = cursor.checked_add(custom_length.max(2))?;
            continue;
        }
        cursor = cursor.checked_add(length)?;
    }
    None
}

pub fn geometry_output_vertices_per_primitive(code: &[u8]) -> Option<u32> {
    match geometry_output_topology(code)? {
        TOPOLOGY_POINT_LIST => Some(1),
        TOPOLOGY_LINE_LIST
        | TOPOLOGY_LINE_STRIP
        | TOPOLOGY_LINE_LIST_ADJ
        | TOPOLOGY_LINE_STRIP_ADJ => Some(2),
        TOPOLOGY_TRIANGLE_LIST
        | TOPOLOGY_TRIANGLE_STRIP
        | TOPOLOGY_TRIANGLE_LIST_ADJ
        | TOPOLOGY_TRIANGLE_STRIP_ADJ => Some(3),
        _ => None,
    }
}

pub fn geometry_output_is_strip(code: &[u8]) -> Option<bool> {
    match geometry_output_topology(code)? {
        TOPOLOGY_LINE_STRIP
        | TOPOLOGY_LINE_STRIP_ADJ
        | TOPOLOGY_TRIANGLE_STRIP
        | TOPOLOGY_TRIANGLE_STRIP_ADJ => Some(true),
        TOPOLOGY_POINT_LIST
        | TOPOLOGY_LINE_LIST
        | TOPOLOGY_LINE_LIST_ADJ
        | TOPOLOGY_TRIANGLE_LIST
        | TOPOLOGY_TRIANGLE_LIST_ADJ => Some(false),
        _ => None,
    }
}

const OPCODE_DCL_TESSELLATOR_DOMAIN: u32 = 149;
const OPCODE_DCL_TESSELLATOR_PARTITIONING: u32 = 150;
const OPCODE_DCL_TESSELLATOR_OUTPUT_PRIMITIVE: u32 = 151;
const OPCODE_DCL_HS_MAX_TESSFACTOR: u32 = 152;
const OPCODE_DCL_INPUT_CONTROL_POINT_COUNT: u32 = 147;
const OPCODE_DCL_OUTPUT_CONTROL_POINT_COUNT: u32 = 148;

pub const TESSELLATOR_OUTPUT_POINT: u32 = 1;
pub const TESSELLATOR_OUTPUT_LINE: u32 = 2;
pub const TESSELLATOR_DOMAIN_ISOLINE: u32 = 1;

fn instruction_tokens(code: &[u8]) -> Option<Vec<u32>> {
    let chunk = shader_chunk(code)?;
    let (chunks, remainder) = chunk.as_chunks::<4>();
    if !remainder.is_empty() {
        return None;
    }
    let tokens: Vec<u32> = chunks
        .iter()
        .map(|word| u32::from_le_bytes(*word))
        .collect();
    if tokens.len() < 2 {
        return None;
    }
    Some(tokens)
}

fn scan_instructions(code: &[u8]) -> Option<Vec<(u32, u32, Vec<u32>)>> {
    let tokens = instruction_tokens(code)?;
    let mut instructions = Vec::new();
    let mut cursor = 2usize;
    while cursor < tokens.len() {
        let token = tokens[cursor];
        let opcode = token & 0x7ff;
        let length = ((token >> 24) & 0x7f) as usize;
        if opcode == OPCODE_CUSTOM_DATA {
            let custom_length = *tokens.get(cursor + 1)? as usize;
            cursor = cursor.checked_add(custom_length.max(2))?;
            continue;
        }
        if length == 0 {
            return None;
        }
        let operands = tokens.get(cursor + 1..cursor + length)?.to_vec();
        instructions.push((opcode, token, operands));
        cursor = cursor.checked_add(length)?;
    }
    Some(instructions)
}

fn declaration_control(code: &[u8], wanted: u32) -> Option<u32> {
    for (opcode, token, _) in scan_instructions(code)? {
        if opcode == wanted {
            return Some((token >> 11) & 0x3f);
        }
    }
    None
}

pub fn tessellator_domain(code: &[u8]) -> Option<u32> {
    declaration_control(code, OPCODE_DCL_TESSELLATOR_DOMAIN)
}

pub fn tessellator_output_primitive(code: &[u8]) -> Option<u32> {
    declaration_control(code, OPCODE_DCL_TESSELLATOR_OUTPUT_PRIMITIVE)
}

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct HullDeclarations {
    pub domain: Option<u32>,
    pub partitioning: Option<u32>,
    pub output_primitive: Option<u32>,
    pub max_tess_factor: Option<f32>,
    pub input_control_points: Option<u32>,
    pub output_control_points: Option<u32>,
}

impl HullDeclarations {
    pub fn output_shape(&self) -> Option<u32> {
        let output = self.output_primitive?;
        Some(match output {
            TESSELLATOR_OUTPUT_POINT => 1,
            TESSELLATOR_OUTPUT_LINE => 2,
            _ => 3,
        })
    }

    pub fn vertex_budget(&self) -> u64 {
        let factor = self.max_tess_factor.unwrap_or(64.0).clamp(1.0, 64.0) as u64;
        match self.domain {
            Some(3) => (factor * factor).max(1),
            Some(2) => ((factor + 1) * (factor + 2) / 2).max(1),
            _ => (factor + 1).max(1),
        }
    }
}

pub fn hull_declarations(code: &[u8]) -> Option<HullDeclarations> {
    let mut declarations = HullDeclarations::default();
    let mut saw_tessellator = false;
    for (opcode, token, operands) in scan_instructions(code)? {
        match opcode {
            OPCODE_DCL_TESSELLATOR_DOMAIN => {
                declarations.domain = Some((token >> 11) & 0x1f);
                saw_tessellator = true;
            }
            OPCODE_DCL_TESSELLATOR_PARTITIONING => {
                declarations.partitioning = Some((token >> 11) & 0x1f);
            }
            OPCODE_DCL_TESSELLATOR_OUTPUT_PRIMITIVE => {
                declarations.output_primitive = Some((token >> 11) & 0x1f);
            }
            OPCODE_DCL_INPUT_CONTROL_POINT_COUNT => {
                declarations.input_control_points = Some((token >> 11) & 0x3f);
            }
            OPCODE_DCL_OUTPUT_CONTROL_POINT_COUNT => {
                declarations.output_control_points = Some((token >> 11) & 0x3f);
            }
            OPCODE_DCL_HS_MAX_TESSFACTOR => {
                if let Some(bits) = operands.first() {
                    declarations.max_tess_factor = Some(f32::from_bits(*bits));
                }
            }
            _ => {}
        }
    }
    if saw_tessellator {
        Some(declarations)
    } else {
        None
    }
}

pub fn geometry_input_primitive(code: &[u8]) -> Option<u32> {
    for (opcode, token, _) in scan_instructions(code)? {
        if opcode == OPCODE_DCL_GS_INPUT_PRIMITIVE {
            return Some((token >> 11) & 0x1f);
        }
    }
    None
}

pub fn geometry_max_output_vertices(code: &[u8]) -> Option<u32> {
    for (opcode, _, operands) in scan_instructions(code)? {
        if opcode == OPCODE_DCL_GS_MAX_OUTPUT_VERTEX_COUNT {
            return operands.first().copied();
        }
    }
    None
}

pub fn reads_instance_id(code: &[u8]) -> bool {
    const OPCODE_DCL_INPUT_SGV: u32 = 96;
    const NAME_INSTANCE_ID: u32 = 8;
    let Some(instructions) = scan_instructions(code) else {
        return false;
    };
    instructions.iter().any(|(opcode, _, operands)| {
        *opcode == OPCODE_DCL_INPUT_SGV
            && operands
                .last()
                .is_some_and(|name| name & 0xffff == NAME_INSTANCE_ID)
    })
}

#[cfg(test)]
mod tests {
    use super::{
        geometry_max_output_vertices, geometry_output_topology,
        geometry_output_vertices_per_primitive, hull_declarations,
    };

    fn shader_chunk(tokens: &[u32]) -> Vec<u8> {
        let mut chunk = Vec::new();
        for token in tokens {
            chunk.extend_from_slice(&token.to_le_bytes());
        }
        let mut code = vec![0u8; 36];
        code[..4].copy_from_slice(b"DXBC");
        code[28..32].copy_from_slice(&1u32.to_le_bytes());
        code[32..36].copy_from_slice(&36u32.to_le_bytes());
        code.extend_from_slice(b"SHEX");
        code.extend_from_slice(&(chunk.len() as u32).to_le_bytes());
        code.extend_from_slice(&chunk);
        code
    }

    #[test]
    fn parses_geometry_output_topology_tokens() {
        let version = 2u32 << 16 | 5 << 4;
        let length = 4u32;
        let topology = (1u32 << 24) | (5 << 11) | 92;
        let ret = (1u32 << 24) | 62;
        let code = shader_chunk(&[version, length, topology, ret]);
        assert_eq!(geometry_output_topology(&code), Some(5));
        assert_eq!(geometry_output_vertices_per_primitive(&code), Some(3));
        let point = (1u32 << 24) | (1 << 11) | 92;
        let code = shader_chunk(&[version, length, point, ret]);
        assert_eq!(geometry_output_vertices_per_primitive(&code), Some(1));
        let line = (1u32 << 24) | (3 << 11) | 92;
        let code = shader_chunk(&[version, length, line, ret]);
        assert_eq!(geometry_output_vertices_per_primitive(&code), Some(2));
        let vertex = shader_chunk(&[1u32 << 16 | 5 << 4, length, topology, ret]);
        assert_eq!(geometry_output_topology(&vertex), None);
        assert_eq!(geometry_output_topology(b"DXIL"), None);
    }

    #[test]
    fn parses_hull_declarations() {
        let tokens = [
            0x0003_0050u32,
            20,
            (1 << 24) | (3 << 11) | 151,
            (1 << 24) | (3 << 11) | 147,
            (1 << 24) | (3 << 11) | 148,
            (1 << 24) | (3 << 11) | 149,
            (2 << 24) | 152,
            32.0f32.to_bits(),
        ];
        let code = shader_chunk(&tokens);
        let hull = hull_declarations(&code).expect("hull declarations parse");
        assert_eq!(hull.domain, Some(3));
        assert_eq!(hull.output_primitive, Some(3));
        assert_eq!(hull.input_control_points, Some(3));
        assert_eq!(hull.output_control_points, Some(3));
        assert_eq!(hull.max_tess_factor, Some(32.0));
        assert_eq!(hull.output_shape(), Some(3));
        assert_eq!(hull.vertex_budget(), 1024);
    }

    #[test]
    fn scans_geometry_max_output_vertices() {
        let version = 2u32 << 16 | 5 << 4;
        let decl = (2u32 << 24) | 94;
        let code = shader_chunk(&[version, 4, decl, 128]);
        assert_eq!(geometry_max_output_vertices(&code), Some(128));
        assert_eq!(geometry_max_output_vertices(b"DXIL"), None);
    }
}
