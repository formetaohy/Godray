mod access;
pub mod access_trace;
pub mod bitcode;
pub mod counts;
pub mod meshout;
pub mod message;
pub mod metadata;
pub mod module;
pub mod msout;
pub mod pdb;
pub mod psv;
pub mod rdat;
pub mod reflect;
pub mod signature;
pub mod state;
pub mod text;
pub mod trace;

pub(crate) use access::access;

pub fn is_dxil_container(code: &[u8]) -> bool {
    if code.len() < 32 || &code[..4] != b"DXBC" {
        return false;
    }
    let count = u32::from_le_bytes([code[28], code[29], code[30], code[31]]) as usize;
    if count == 0 || count > 64 {
        return false;
    }
    for index in 0..count {
        let Some(offset) = code
            .get(32 + index * 4..36 + index * 4)
            .map(|bytes| u32::from_le_bytes(bytes.try_into().expect("four bytes")) as usize)
        else {
            return false;
        };
        if code.get(offset..offset + 4) == Some(b"DXIL") {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::is_dxil_container;

    fn container(chunk: &[u8; 4]) -> Vec<u8> {
        let mut code = vec![0u8; 36];
        code[..4].copy_from_slice(b"DXBC");
        code[28..32].copy_from_slice(&1u32.to_le_bytes());
        code[32..36].copy_from_slice(&36u32.to_le_bytes());
        code.extend_from_slice(chunk);
        code.extend_from_slice(&0u32.to_le_bytes());
        code
    }

    #[test]
    fn detects_dxil_containers_by_chunk_directory() {
        assert!(is_dxil_container(&container(b"DXIL")));
        assert!(!is_dxil_container(&container(b"SHEX")));
        assert!(!is_dxil_container(b"DXBC"));
    }

    #[test]
    fn recognizes_dxbc_containers() {
        assert!(crate::dxbc::is_container(&container(b"SHEX")));
        assert!(!crate::dxbc::is_container(b"DXBC"));
        assert!(!crate::dxbc::is_container(b"SPIR"));
    }
}
