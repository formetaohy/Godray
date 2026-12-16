use lampas_shader::dxbc::dxbc_checksum;

const HEADER_BYTES: usize = 32;
const PART_HEADER_BYTES: usize = 8;

struct Part<'a> {
    fourcc: [u8; 4],
    data: &'a [u8],
}

fn read_u32(bytes: &[u8], offset: usize) -> Result<u32, String> {
    let slice = bytes
        .get(offset..offset.checked_add(4).ok_or("container offset overflow")?)
        .ok_or("container is truncated")?;
    Ok(u32::from_le_bytes(
        slice.try_into().expect("four byte slice"),
    ))
}

fn container_parts(container: &[u8]) -> Result<Vec<Part<'_>>, String> {
    if container.len() < HEADER_BYTES || &container[..4] != b"DXBC" {
        return Err("blob is not a DXBC container".to_owned());
    }
    let total = read_u32(container, 24)? as usize;
    if total != container.len() {
        return Err(format!(
            "DXBC container declares {total} bytes but carries {}",
            container.len()
        ));
    }
    let count = read_u32(container, 28)? as usize;
    let table_end = HEADER_BYTES
        .checked_add(count.checked_mul(4).ok_or("part table overflow")?)
        .ok_or("part table overflow")?;
    if table_end > container.len() {
        return Err("DXBC container part table is truncated".to_owned());
    }
    let mut parts = Vec::with_capacity(count.min(1 << 16));
    for index in 0..count {
        let offset = read_u32(container, HEADER_BYTES + index * 4)? as usize;
        if offset < table_end {
            return Err("DXBC part overlaps the container header".to_owned());
        }
        let header_end = offset
            .checked_add(PART_HEADER_BYTES)
            .ok_or("DXBC part offset overflow")?;
        let header = container
            .get(offset..header_end)
            .ok_or("DXBC part header is truncated")?;
        let fourcc = header[..4].try_into().expect("four byte fourcc");
        let size = u32::from_le_bytes(header[4..8].try_into().expect("four byte size")) as usize;
        let data_start = header_end;
        let data_end = data_start
            .checked_add(size)
            .ok_or("DXBC part size overflow")?;
        let data = container
            .get(data_start..data_end)
            .ok_or("DXBC part data is truncated")?;
        parts.push(Part { fourcc, data });
    }
    Ok(parts)
}

fn encode_container(header: &[u8], parts: &[Part<'_>]) -> Result<Vec<u8>, String> {
    let table_end = HEADER_BYTES
        .checked_add(parts.len().checked_mul(4).ok_or("part table overflow")?)
        .ok_or("part table overflow")?;
    let mut total = table_end;
    for part in parts {
        total = total
            .checked_add(PART_HEADER_BYTES)
            .and_then(|value| value.checked_add(part.data.len()))
            .and_then(|value| value.checked_add(3))
            .map(|value| value & !3)
            .ok_or("DXBC container size overflow")?;
    }
    let total_u32 = u32::try_from(total).map_err(|_| "DXBC container exceeds four gigabytes")?;
    let count_u32 = u32::try_from(parts.len()).map_err(|_| "DXBC container has too many parts")?;
    let mut output = vec![0u8; total];
    output[..4].copy_from_slice(b"DXBC");
    output[20..24].copy_from_slice(&header[20..24]);
    output[24..28].copy_from_slice(&total_u32.to_le_bytes());
    output[28..32].copy_from_slice(&count_u32.to_le_bytes());
    let mut offset = table_end;
    for (index, part) in parts.iter().enumerate() {
        let offset_u32 = u32::try_from(offset).map_err(|_| "DXBC part offset overflow")?;
        output[HEADER_BYTES + index * 4..HEADER_BYTES + (index + 1) * 4]
            .copy_from_slice(&offset_u32.to_le_bytes());
        output[offset..offset + 4].copy_from_slice(&part.fourcc);
        let size =
            u32::try_from(part.data.len()).map_err(|_| "DXBC part exceeds four gigabytes")?;
        output[offset + 4..offset + 8].copy_from_slice(&size.to_le_bytes());
        output[offset + 8..offset + 8 + part.data.len()].copy_from_slice(part.data);
        offset = (offset + 8 + part.data.len()).next_multiple_of(4);
    }
    let digest = dxbc_checksum(&output[20..]);
    output[4..20].copy_from_slice(&digest);
    Ok(output)
}

pub fn root_signature_part(container: &[u8]) -> Option<&[u8]> {
    container_parts(container)
        .ok()?
        .into_iter()
        .find(|part| &part.fourcc == b"RTS0")
        .map(|part| part.data)
}

pub fn contains_root_signature(container: &[u8]) -> bool {
    root_signature_part(container).is_some()
}

pub fn strip_root_signature(container: &[u8]) -> Result<Vec<u8>, String> {
    let parts = container_parts(container)?;
    let filtered: Vec<Part<'_>> = parts
        .into_iter()
        .filter(|part| &part.fourcc != b"RTS0")
        .collect();
    encode_container(container, &filtered)
}

pub fn embedded_root_signature_blob(bytecode: &[u8]) -> Option<Vec<u8>> {
    contains_root_signature(bytecode).then(|| bytecode.to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn container(parts: &[(&[u8; 4], &[u8])]) -> Vec<u8> {
        let header = [0u8; 32];
        let owned: Vec<Part<'_>> = parts
            .iter()
            .map(|(fourcc, data)| Part {
                fourcc: **fourcc,
                data,
            })
            .collect();
        encode_container(&header, &owned).expect("container encoded")
    }

    #[test]
    fn parses_and_strips_embedded_root_signature() {
        let shader = container(&[
            (b"SFI0", &[9, 8, 7, 6]),
            (b"RTS0", &[1, 2, 3, 4]),
            (b"STAT", &[5, 4, 3, 2, 1]),
            (b"DXIL", &[7, 7, 7, 7]),
        ]);
        assert!(contains_root_signature(&shader));
        assert_eq!(root_signature_part(&shader), Some(&[1, 2, 3, 4][..]));
        assert_eq!(embedded_root_signature_blob(&shader), Some(shader.clone()));
        let stripped = strip_root_signature(&shader).expect("root stripped");
        assert!(!contains_root_signature(&stripped));
        assert_eq!(embedded_root_signature_blob(&stripped), None);
        let parts = container_parts(&stripped).expect("parts parse");
        let order: Vec<&[u8; 4]> = parts.iter().map(|part| &part.fourcc).collect();
        assert_eq!(order, vec![b"SFI0", b"STAT", b"DXIL"]);
    }

    #[test]
    fn rejects_malformed_containers() {
        let shader = container(&[(b"SFI0", &[1, 2, 3, 4])]);
        assert!(!contains_root_signature(b"DXBC"));
        assert!(!contains_root_signature(&shader));
        let mut truncated = shader.clone();
        truncated.pop();
        assert!(container_parts(&truncated).is_err());
        assert!(strip_root_signature(&truncated).is_err());
        let mut wrong_total = shader.clone();
        wrong_total[24] = 0xff;
        assert!(container_parts(&wrong_total).is_err());
    }
}
