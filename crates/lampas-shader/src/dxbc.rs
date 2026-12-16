pub mod reflect;
pub mod signature;
pub mod trace;

mod checksum;
mod mnemonics;

pub use checksum::dxbc_checksum;

const OPCODE_DCL_GS_OUTPUT_PRIMITIVE_TOPOLOGY: u32 = 92;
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

#[cfg(test)]
mod tests {
    use super::{geometry_output_topology, geometry_output_vertices_per_primitive};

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
}
