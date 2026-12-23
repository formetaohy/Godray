use std::io::Cursor;

const MAX_PDB_STREAM: u16 = 4096;

pub fn debug_path(container: &[u8]) -> Option<String> {
    let chunk = super::reflect::container_chunk(container, b"ILDN")?;
    let body = chunk.get(4..)?;
    let end = body
        .iter()
        .position(|byte| *byte == 0)
        .unwrap_or(body.len());
    if end == 0 {
        return None;
    }
    Some(String::from_utf8_lossy(&body[..end]).into_owned())
}

pub fn debug_container(pdb: &[u8]) -> Option<Vec<u8>> {
    let mut pdb = pdb::PDB::open(Cursor::new(pdb)).ok()?;
    for index in 0..MAX_PDB_STREAM {
        let Ok(Some(stream)) = pdb.raw_stream(pdb::StreamIndex(index)) else {
            break;
        };
        let bytes = stream.as_ref();
        if bytes.starts_with(b"DXBC") && super::reflect::container_chunk(bytes, b"ILDB").is_some() {
            return Some(bytes.to_vec());
        }
    }
    None
}
