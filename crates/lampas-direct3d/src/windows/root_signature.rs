use lampas_model::direct3d as md;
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

pub fn library_root_signature_blob(library: &md::RootSignatureLibrary) -> Result<Vec<u8>, String> {
    let resolved =
        lampas_shader::dxil::state::root_signature_blob(&library.blob, &library.subobject_name)
            .map_err(|error| format!("root signature library RDAT parsing failed: {error}"))?;
    resolved.ok_or_else(|| {
        format!(
            "root signature library has no root signature subobject {:?}",
            library.subobject_name
        )
    })
}

pub fn resolve_root_signature_blob(root: &md::RootSignature) -> Result<Vec<u8>, String> {
    if !root.blob.is_empty() {
        return Ok(root.blob.clone());
    }
    let Some(library) = &root.library else {
        return Err("root signature carries no serialized blob".to_owned());
    };
    library_root_signature_blob(library)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RootDescriptorKind {
    Cbv,
    Srv,
    Uav,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DescriptorRangeDesc {
    pub range_type: u32,
    pub count: u32,
    pub base_register: u32,
    pub space: u32,
    pub offset: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RootParameterBody {
    DescriptorTable {
        ranges: Vec<DescriptorRangeDesc>,
    },
    Constants {
        register: u32,
        space: u32,
        count: u32,
    },
    Descriptor {
        kind: RootDescriptorKind,
        register: u32,
        space: u32,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RootParameterDesc {
    pub visibility: u32,
    pub body: RootParameterBody,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RootSignatureDesc {
    pub version: u32,
    pub flags: u32,
    pub parameters: Vec<RootParameterDesc>,
}

impl RootParameterDesc {
    pub fn visible_to(&self, visibility: u32) -> bool {
        self.visibility == 0 || self.visibility == visibility
    }
}

pub fn parse_root_signature(blob: &[u8]) -> Result<RootSignatureDesc, String> {
    let data = if blob.starts_with(b"DXBC") {
        root_signature_part(blob).ok_or("root signature container has no RTS0 part")?
    } else {
        blob
    };
    let word = |offset: usize| -> Result<u32, String> {
        let bytes = data
            .get(
                offset
                    ..offset
                        .checked_add(4)
                        .ok_or("root signature offset overflow")?,
            )
            .ok_or("root signature is truncated")?;
        Ok(u32::from_le_bytes(bytes.try_into().expect("four bytes")))
    };
    let version = word(0)?;
    if !(1..=3).contains(&version) {
        return Err(format!("unsupported root signature version {version}"));
    }
    let wide = version >= 2;
    let parameter_count = word(4)? as usize;
    let parameter_offset = word(8)? as usize;
    let flags = word(20)?;
    let mut parameters = Vec::with_capacity(parameter_count.min(4096));
    for index in 0..parameter_count {
        let entry = parameter_offset
            .checked_add(
                index
                    .checked_mul(12)
                    .ok_or("root parameter offset overflow")?,
            )
            .ok_or("root parameter offset overflow")?;
        let parameter_type = word(entry)?;
        let visibility = word(entry + 4)?;
        let payload = word(entry + 8)? as usize;
        let body = match parameter_type {
            0 => {
                let count = word(payload)? as usize;
                let ranges_offset = word(payload + 4)? as usize;
                let stride = if wide { 6 } else { 5 };
                let mut ranges = Vec::with_capacity(count.min(4096));
                let mut next_offset = 0u32;
                for range_index in 0..count {
                    let entry = ranges_offset
                        .checked_add(
                            range_index
                                .checked_mul(stride * 4)
                                .ok_or("root signature range offset overflow")?,
                        )
                        .ok_or("root signature range offset overflow")?;
                    let descriptor_count = word(entry + 4)?;
                    let raw_offset = word(entry + (stride - 1) * 4)?;
                    let offset = if raw_offset == u32::MAX {
                        next_offset
                    } else {
                        raw_offset
                    };
                    next_offset = offset.saturating_add(descriptor_count);
                    ranges.push(DescriptorRangeDesc {
                        range_type: word(entry)?,
                        count: descriptor_count,
                        base_register: word(entry + 8)?,
                        space: word(entry + 12)?,
                        offset,
                    });
                }
                RootParameterBody::DescriptorTable { ranges }
            }
            1 => {
                let register = word(payload)?;
                let space = word(payload + 4)?;
                let count = word(payload + 8)?;
                if count > 64 {
                    return Err("root constants exceed 64 32-bit values".to_owned());
                }
                RootParameterBody::Constants {
                    register,
                    space,
                    count,
                }
            }
            2..=4 => RootParameterBody::Descriptor {
                kind: match parameter_type {
                    2 => RootDescriptorKind::Cbv,
                    3 => RootDescriptorKind::Srv,
                    _ => RootDescriptorKind::Uav,
                },
                register: word(payload)?,
                space: word(payload + 4)?,
            },
            other => return Err(format!("unknown root parameter type {other}")),
        };
        parameters.push(RootParameterDesc { visibility, body });
    }
    Ok(RootSignatureDesc {
        version,
        flags,
        parameters,
    })
}
