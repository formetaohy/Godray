use crate::error::{Error, Result};
use crate::interface::{ScalarKind, ScalarType};

pub const SYSTEM_VALUE_POSITION: u32 = 1;
pub const SYSTEM_VALUE_CLIP_DISTANCE: u32 = 2;
pub const SYSTEM_VALUE_CULL_DISTANCE: u32 = 3;
pub const SYSTEM_VALUE_RENDER_TARGET_ARRAY_INDEX: u32 = 4;
pub const SYSTEM_VALUE_VIEWPORT_ARRAY_INDEX: u32 = 5;
pub const SYSTEM_VALUE_VERTEX_ID: u32 = 6;
pub const SYSTEM_VALUE_PRIMITIVE_ID: u32 = 7;
pub const SYSTEM_VALUE_INSTANCE_ID: u32 = 8;
pub const SYSTEM_VALUE_DEPTH: u32 = 9;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ComponentKind {
    UnsignedInt,
    SignedInt,
    Float,
}

impl ComponentKind {
    pub fn scalar(self) -> ScalarType {
        let kind = match self {
            ComponentKind::UnsignedInt => ScalarKind::UnsignedInt,
            ComponentKind::SignedInt => ScalarKind::SignedInt,
            ComponentKind::Float => ScalarKind::Float,
        };
        ScalarType { kind, width: 32 }
    }
}

#[derive(Clone, PartialEq, Debug)]
pub struct SignatureParameter {
    pub semantic: String,
    pub index: u32,
    pub system_value: u32,
    pub component: ComponentKind,
    pub register: u32,
    pub mask: u8,
    pub written_mask: u8,
    pub stream: u32,
}

impl SignatureParameter {
    pub fn is_position(&self) -> bool {
        self.system_value == SYSTEM_VALUE_POSITION
    }

    pub fn semantic_key(&self) -> (String, u32) {
        (self.semantic.to_uppercase(), self.index)
    }
}

#[derive(Clone, PartialEq, Debug)]
pub struct Signature {
    pub parameter: Vec<SignatureParameter>,
}

fn read_u32(data: &[u8], offset: usize) -> Result<u32> {
    let end = offset
        .checked_add(4)
        .ok_or(Error::DxbcMalformed("signature word offset"))?;
    let bytes = data
        .get(offset..end)
        .ok_or(Error::DxbcMalformed("truncated signature"))?;
    Ok(u32::from_le_bytes(bytes.try_into().expect("four bytes")))
}

fn read_string(data: &[u8], offset: u32) -> Result<String> {
    let start =
        usize::try_from(offset).map_err(|_| Error::DxbcMalformed("signature name offset"))?;
    let rest = data
        .get(start..)
        .ok_or(Error::DxbcMalformed("signature name is outside the chunk"))?;
    let end = rest
        .iter()
        .position(|byte| *byte == 0)
        .ok_or(Error::DxbcMalformed("signature name is unterminated"))?;
    std::str::from_utf8(&rest[..end])
        .map(str::to_owned)
        .map_err(|_| Error::DxbcMalformed("signature name is not UTF-8"))
}

fn component_kind(value: u32) -> Result<ComponentKind> {
    match value {
        1 => Ok(ComponentKind::UnsignedInt),
        2 => Ok(ComponentKind::SignedInt),
        3 => Ok(ComponentKind::Float),
        0 => Ok(ComponentKind::Float),
        other => Err(Error::DxbcUnsupported(format!(
            "signature component type {other}"
        ))),
    }
}

pub fn parse_signature(chunk: &[u8]) -> Result<Signature> {
    if chunk.len() < 8 {
        return Err(Error::DxbcMalformed("truncated signature header"));
    }
    let count = read_u32(chunk, 0)? as usize;
    let offset = read_u32(chunk, 4)? as usize;
    if count > 512 {
        return Err(Error::DxbcMalformed("signature parameter count is invalid"));
    }
    if offset < 8 {
        return Err(Error::DxbcMalformed("signature element offset is invalid"));
    }
    fn field_offset(stride: usize, record: usize, field: usize) -> usize {
        if stride >= 28 {
            if field == 0 {
                record + 4
            } else {
                record + 4 + field * 4
            }
        } else {
            record + field * 4
        }
    }
    fn valid_layout(chunk: &[u8], offset: usize, count: usize, stride: usize) -> bool {
        let array_end = match offset.checked_add(count.saturating_mul(stride)) {
            Some(end) => end,
            None => return false,
        };
        if array_end > chunk.len() {
            return false;
        }
        let first_name = read_u32(chunk, field_offset(stride, offset, 0)).unwrap_or(0) as usize;
        if first_name != array_end {
            return false;
        }
        for index in 0..count {
            let record = offset + index * stride;
            let name_offset = match read_u32(chunk, field_offset(stride, record, 0)) {
                Ok(value) => value as usize,
                Err(_) => return false,
            };
            if name_offset < array_end {
                return false;
            }
            if read_string(chunk, name_offset as u32).is_err() {
                return false;
            }
        }
        true
    }
    let element_size = if count == 0 {
        24usize
    } else {
        let valid: Vec<usize> = [24usize, 28, 32]
            .into_iter()
            .filter(|stride| valid_layout(chunk, offset, count, *stride))
            .collect();
        match valid.as_slice() {
            [size] => *size,
            _ => {
                return Err(Error::DxbcMalformed(
                    "signature element stride is ambiguous",
                ));
            }
        }
    };
    if !matches!(element_size, 24 | 28 | 32) {
        return Err(Error::DxbcUnsupported(format!(
            "signature element size {element_size}"
        )));
    }
    let mut parameter = Vec::with_capacity(count);
    for index in 0..count {
        let base = offset
            .checked_add(
                index
                    .checked_mul(element_size)
                    .ok_or(Error::DxbcMalformed("signature element overflow"))?,
            )
            .ok_or(Error::DxbcMalformed("signature element overflow"))?;
        let end = base
            .checked_add(24)
            .ok_or(Error::DxbcMalformed("signature element overflow"))?;
        if end > chunk.len() {
            return Err(Error::DxbcMalformed("truncated signature element"));
        }
        let (stream, name_base) = if element_size >= 28 {
            (read_u32(chunk, base)?, base + 4)
        } else {
            (0, base)
        };
        let name_offset = read_u32(chunk, name_base)?;
        let index32 = read_u32(chunk, name_base + 4)?;
        let system_value = read_u32(chunk, name_base + 8)?;
        let component = component_kind(read_u32(chunk, name_base + 12)?)?;
        let register = read_u32(chunk, name_base + 16)?;
        let packed = read_u32(chunk, name_base + 20)?;
        let mask = (packed & 0xff) as u8;
        let written_mask = ((packed >> 8) & 0xff) as u8;
        parameter.push(SignatureParameter {
            semantic: read_string(chunk, name_offset)?,
            index: index32,
            system_value,
            component,
            register,
            mask,
            written_mask,
            stream,
        });
    }
    Ok(Signature { parameter })
}

pub fn signature_chunk<'a>(code: &'a [u8], fourcc: &[u8; 4]) -> Option<&'a [u8]> {
    if code.len() < 32 || &code[..4] != b"DXBC" {
        return None;
    }
    let read = |offset: usize| -> Option<u32> {
        Some(u32::from_le_bytes(
            code.get(offset..offset.checked_add(4)?)?.try_into().ok()?,
        ))
    };
    let count = read(28)? as usize;
    for index in 0..count {
        let offset = read(32usize.checked_add(index.checked_mul(4)?)?)? as usize;
        let kind = code.get(offset..offset.checked_add(4)?)?;
        if kind != fourcc {
            continue;
        }
        let size = read(offset.checked_add(4)?)? as usize;
        let start = offset.checked_add(8)?;
        return code.get(start..start.checked_add(size)?);
    }
    None
}

pub fn output_signature(code: &[u8]) -> Result<Signature> {
    for fourcc in [b"OSG5", b"OSG1", b"OSGN"] {
        if let Some(chunk) = signature_chunk(code, fourcc) {
            return parse_signature(chunk);
        }
    }
    Err(Error::DxbcMalformed("shader has no output signature chunk"))
}

pub fn input_signature(code: &[u8]) -> Result<Signature> {
    for fourcc in [b"ISG1", b"ISGN"] {
        if let Some(chunk) = signature_chunk(code, fourcc) {
            return parse_signature(chunk);
        }
    }
    Err(Error::DxbcMalformed("shader has no input signature chunk"))
}

pub fn program_type(code: &[u8]) -> Option<u32> {
    let chunk = signature_chunk(code, b"SHEX").or(signature_chunk(code, b"SHDR"))?;
    let first = chunk.get(..4)?;
    Some(u32::from_le_bytes(first.try_into().ok()?) >> 16)
}

fn mask_runs(mask: u8) -> Vec<(u8, u8)> {
    let mut runs = Vec::new();
    let mut component = 0u8;
    while component < 4 {
        if mask & (1 << component) == 0 {
            component += 1;
            continue;
        }
        let start = component;
        while component < 4 && mask & (1 << component) != 0 {
            component += 1;
        }
        runs.push((start, component - start));
    }
    runs
}

#[derive(Clone, PartialEq, Debug)]
pub struct StreamOutputEntry {
    pub semantic: String,
    pub index: u32,
    pub start_component: u8,
    pub component_count: u8,
    pub register: u32,
}

impl StreamOutputEntry {
    pub fn gap(register: u32, count: u8) -> Self {
        StreamOutputEntry {
            semantic: String::new(),
            index: 0,
            start_component: 0,
            component_count: count,
            register,
        }
    }

    pub fn is_gap(&self) -> bool {
        self.semantic.is_empty()
    }
}

#[derive(Clone, PartialEq, Debug)]
pub struct StreamOutputLayout {
    pub stride: u32,
    pub entry: Vec<StreamOutputEntry>,
}

pub fn stream_output_layout(signature: &Signature) -> Result<StreamOutputLayout> {
    let mut parameter: Vec<&SignatureParameter> = signature
        .parameter
        .iter()
        .filter(|parameter| parameter.stream == 0)
        .collect();
    parameter.sort_by_key(|parameter| (parameter.register, parameter.mask));
    parameter.dedup_by_key(|parameter| parameter.register);
    let mut entry = Vec::new();
    let mut stride = 0u32;
    for parameter in parameter {
        if parameter.register > 31 {
            return Err(Error::DxbcUnsupported(format!(
                "stream output register o{} exceeds the 32 register limit",
                parameter.register
            )));
        }
        let written_valid =
            parameter.written_mask != 0 && parameter.written_mask & !parameter.mask == 0;
        let mask = if written_valid {
            parameter.written_mask
        } else {
            parameter.mask
        };
        if mask == 0 {
            continue;
        }
        for (start, count) in mask_runs(mask) {
            if stride / 4 + u32::from(count) > 128 {
                return Err(Error::DxbcUnsupported(
                    "stream output vertex exceeds the 128 scalar limit".to_owned(),
                ));
            }
            entry.push(StreamOutputEntry {
                semantic: parameter.semantic.clone(),
                index: parameter.index,
                start_component: start,
                component_count: count,
                register: parameter.register,
            });
            stride = stride
                .checked_add(u32::from(count) * 4)
                .ok_or(Error::LayoutOverflow)?;
        }
    }
    if entry.is_empty() {
        return Err(Error::DxbcMalformed(
            "output signature declares no components",
        ));
    }
    Ok(StreamOutputLayout { stride, entry })
}

#[derive(Clone, PartialEq, Debug)]
pub struct VertexAttribute {
    pub semantic: String,
    pub index: u32,
    pub system_value: u32,
    pub component: ComponentKind,
    pub offset: u32,
    pub start_component: u8,
    pub component_count: u8,
}

pub fn vertex_attributes(
    signature: &Signature,
    layout: &StreamOutputLayout,
) -> Vec<VertexAttribute> {
    let mut attribute = Vec::new();
    let mut cursor = 0u32;
    for entry in &layout.entry {
        let width = u32::from(entry.component_count) * 4;
        if !entry.is_gap() {
            let parameter = signature.parameter.iter().find(|parameter| {
                parameter.register == entry.register
                    && parameter.semantic.to_uppercase() == entry.semantic.to_uppercase()
                    && parameter.index == entry.index
            });
            let (system_value, component) = match parameter {
                Some(parameter) => (parameter.system_value, parameter.component),
                None => (0, ComponentKind::Float),
            };
            attribute.push(VertexAttribute {
                semantic: entry.semantic.clone(),
                index: entry.index,
                system_value,
                component,
                offset: cursor,
                start_component: entry.start_component,
                component_count: entry.component_count,
            });
        }
        cursor += width;
    }
    attribute
}

#[cfg(test)]
mod tests {
    use super::*;

    fn signature_chunk(elements: &[(u32, u32, u32, u32, u32, u8, u8)], names: &[&str]) -> Vec<u8> {
        let count = elements.len() as u32;
        let mut chunk = Vec::new();
        chunk.extend_from_slice(&count.to_le_bytes());
        chunk.extend_from_slice(&8u32.to_le_bytes());
        let strings_base = 8 + elements.len() * 24;
        let mut strings = Vec::new();
        let mut name_offsets = Vec::new();
        for name in names {
            name_offsets.push((strings_base + strings.len()) as u32);
            strings.extend_from_slice(name.as_bytes());
            strings.push(0);
            while !strings.len().is_multiple_of(4) {
                strings.push(0);
            }
        }
        for (index, (_, semantic_index, system_value, component, register, mask, written)) in
            elements.iter().enumerate()
        {
            chunk.extend_from_slice(&name_offsets[index].to_le_bytes());
            chunk.extend_from_slice(&semantic_index.to_le_bytes());
            chunk.extend_from_slice(&system_value.to_le_bytes());
            chunk.extend_from_slice(&component.to_le_bytes());
            chunk.extend_from_slice(&register.to_le_bytes());
            let packed = u32::from(*mask) | (u32::from(*written) << 8);
            chunk.extend_from_slice(&packed.to_le_bytes());
        }
        chunk.extend_from_slice(&strings);
        chunk
    }

    fn container(fourcc: &[u8; 4], payload: &[u8]) -> Vec<u8> {
        let mut code = vec![0u8; 36];
        code[..4].copy_from_slice(b"DXBC");
        code[28..32].copy_from_slice(&1u32.to_le_bytes());
        code[32..36].copy_from_slice(&36u32.to_le_bytes());
        code.extend_from_slice(fourcc);
        code.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        code.extend_from_slice(payload);
        code
    }

    #[test]
    fn parses_output_signature_parameters() {
        let payload = signature_chunk(
            &[
                (0, 0, SYSTEM_VALUE_POSITION, 3, 0, 0xf, 0xf),
                (0, 0, 0, 3, 1, 0x3, 0x3),
            ],
            &["SV_Position", "TEXCOORD"],
        );
        let signature = parse_signature(&payload).expect("signature parses");
        assert_eq!(signature.parameter.len(), 2);
        assert_eq!(signature.parameter[0].semantic, "SV_Position");
        assert!(signature.parameter[0].is_position());
        assert_eq!(signature.parameter[1].register, 1);
        assert_eq!(signature.parameter[1].mask, 0x3);
        assert_eq!(signature.parameter[1].component, ComponentKind::Float);
    }

    #[test]
    fn output_signature_finds_chunk_in_container() {
        let payload = signature_chunk(&[(0, 0, SYSTEM_VALUE_POSITION, 3, 0, 0xf, 0xf)], &["POS"]);
        let code = container(b"OSGN", &payload);
        let signature = output_signature(&code).expect("output signature");
        assert_eq!(signature.parameter.len(), 1);
        assert!(input_signature(&code).is_err());
    }

    #[test]
    fn stream_output_layout_packs_contiguous_runs() {
        let payload = signature_chunk(
            &[
                (0, 0, SYSTEM_VALUE_POSITION, 3, 0, 0xf, 0xf),
                (0, 0, 0, 3, 1, 0x6, 0x6),
                (0, 1, 0, 3, 2, 0x1, 0x1),
            ],
            &["SV_Position", "TEXCOORD", "TEXCOORD"],
        );
        let signature = parse_signature(&payload).expect("signature parses");
        let layout = stream_output_layout(&signature).expect("layout");
        let attribute = vertex_attributes(&signature, &layout);
        let position = attribute
            .iter()
            .find(|attribute| attribute.system_value == SYSTEM_VALUE_POSITION)
            .expect("position attribute");
        assert_eq!(position.offset, 0);
        assert_eq!(position.component_count, 4);
        let texcoord = attribute
            .iter()
            .find(|attribute| attribute.semantic == "TEXCOORD" && attribute.index == 0)
            .expect("texcoord");
        assert_eq!(texcoord.start_component, 1);
        assert_eq!(texcoord.component_count, 2);
        assert_eq!(texcoord.offset, 16);
        let second = attribute
            .iter()
            .find(|attribute| attribute.semantic == "TEXCOORD" && attribute.index == 1)
            .expect("second texcoord");
        assert_eq!(second.offset, 24);
        assert_eq!(layout.stride, 28);
    }

    #[test]
    fn stream_output_layout_uses_written_mask_and_advances_by_width() {
        let payload = signature_chunk(&[(0, 0, 0, 3, 0, 0x7, 0x6)], &["DATA"]);
        let signature = parse_signature(&payload).expect("signature parses");
        let layout = stream_output_layout(&signature).expect("layout");
        let attribute = vertex_attributes(&signature, &layout);
        assert_eq!(attribute.len(), 1);
        assert_eq!(attribute[0].component_count, 2);
        assert_eq!(layout.stride, 8);
    }

    #[test]
    fn stream_output_layout_packs_split_mask_contiguously() {
        let payload = signature_chunk(&[(0, 0, 0, 3, 0, 0x9, 0x9)], &["DATA"]);
        let signature = parse_signature(&payload).expect("signature parses");
        let layout = stream_output_layout(&signature).expect("layout");
        let attribute = vertex_attributes(&signature, &layout);
        assert_eq!(attribute.len(), 2);
        assert_eq!(attribute[0].offset, 0);
        assert_eq!(attribute[0].start_component, 0);
        assert_eq!(attribute[1].offset, 4);
        assert_eq!(attribute[1].start_component, 3);
        assert_eq!(layout.stride, 8);
    }

    #[test]
    fn stream_output_layout_rejects_empty_masks() {
        let payload = signature_chunk(&[(0, 0, 0, 3, 0, 0, 0)], &["DATA"]);
        let signature = parse_signature(&payload).expect("signature parses");
        assert!(stream_output_layout(&signature).is_err());
    }
}
