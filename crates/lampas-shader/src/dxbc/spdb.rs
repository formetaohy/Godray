use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io::Cursor;

use pdb::FallibleIterator;

use crate::binding::BindingKind;
use crate::debug::{ShaderDebugInfo, ShaderLine, SourceLocation};
use crate::error::Result;
use crate::interface::{ScalarKind, ScalarType};
use crate::layout::{LayoutMember, LayoutOrigin, LayoutType};
use crate::reflect::ShaderStage;

use super::reflect::{ConstantBuffer, Reflection, ResourceBinding, matrix_stride};

const TPI_STREAM: u16 = 2;
const DBI_STREAM: u16 = 3;
const MAX_TYPE_DEPTH: u32 = 32;

const T_CHAR: u32 = 0x0010;
const T_SHORT: u32 = 0x0011;
const T_LONG: u32 = 0x0012;
const T_QUAD: u32 = 0x0013;
const T_UCHAR: u32 = 0x0020;
const T_USHORT: u32 = 0x0021;
const T_ULONG: u32 = 0x0022;
const T_UQUAD: u32 = 0x0023;
const T_REAL16: u32 = 0x0046;
const T_REAL32: u32 = 0x0040;
const T_REAL32PP: u32 = 0x0045;
const T_REAL64: u32 = 0x0041;
const T_BOOL32FF: u32 = 0x0062;
const T_INT1: u32 = 0x0068;
const T_UINT1: u32 = 0x0069;
const T_RCHAR: u32 = 0x0070;
const T_INT2: u32 = 0x0072;
const T_UINT2: u32 = 0x0073;
const T_INT4: u32 = 0x0074;
const T_UINT4: u32 = 0x0075;
const T_INT8: u32 = 0x0076;
const T_UINT8: u32 = 0x0077;

const LF_MODIFIER: u16 = 0x1001;
const LF_FIELDLIST: u16 = 0x1203;
const LF_BCLASS: u16 = 0x1400;
const LF_INDEX: u16 = 0x1404;
const LF_VFUNCTAB: u16 = 0x1409;
const LF_ENUMERATE: u16 = 0x1502;
const LF_ARRAY: u16 = 0x1503;
const LF_CLASS: u16 = 0x1504;
const LF_STRUCTURE: u16 = 0x1505;
const LF_ALIAS: u16 = 0x150a;
const LF_MEMBER: u16 = 0x150d;
const LF_STMEMBER: u16 = 0x150e;
const LF_METHOD: u16 = 0x150f;
const LF_NESTTYPE: u16 = 0x1510;
const LF_ONEMETHOD: u16 = 0x1511;
const LF_STRIDED_ARRAY: u16 = 0x1516;
const LF_HLSL: u16 = 0x1517;
const LF_MODIFIER_EX: u16 = 0x1518;
const LF_INTERFACE: u16 = 0x1519;
const LF_BINTERFACE: u16 = 0x151a;
const LF_VECTOR: u16 = 0x151b;
const LF_MATRIX: u16 = 0x151c;

const LF_CHAR: u16 = 0x8000;
const LF_SHORT: u16 = 0x8001;
const LF_USHORT: u16 = 0x8002;
const LF_LONG: u16 = 0x8003;
const LF_ULONG: u16 = 0x8004;
const LF_QUADWORD: u16 = 0x8009;
const LF_UQUADWORD: u16 = 0x800a;

const S_GDATA_HLSL: u16 = 0x1151;
const S_GDATA_HLSL32: u16 = 0x1162;
const S_GDATA_HLSL32_EX: u16 = 0x1164;

const REG_SAMPLER: u16 = 6;
const REG_RESOURCE: u16 = 7;
const REG_CONSTANT_BUFFER: u16 = 8;
const REG_UAV: u16 = 30;

const BI_HLSL_TEXTURE1D: u16 = 0x0201;
const BI_HLSL_TEXTURE1D_ARRAY: u16 = 0x0202;
const BI_HLSL_TEXTURE2D_ARRAY: u16 = 0x0204;
const BI_HLSL_TEXTURECUBE_ARRAY: u16 = 0x0207;
const BI_HLSL_TEXTURE2DMS: u16 = 0x0208;
const BI_HLSL_TEXTURE2DMS_ARRAY: u16 = 0x0209;
const BI_HLSL_SAMPLER: u16 = 0x020a;
const BI_HLSL_SAMPLERCOMPARISON: u16 = 0x020b;
const BI_HLSL_BUFFER: u16 = 0x020c;
const BI_HLSL_RWTEXTURE1D: u16 = 0x0212;
const BI_HLSL_RWTEXTURE3D: u16 = 0x0216;
const BI_HLSL_RWBUFFER: u16 = 0x0217;
const BI_HLSL_BYTEADDRESS_BUFFER: u16 = 0x0218;
const BI_HLSL_RWBYTEADDRESS_BUFFER: u16 = 0x0219;
const BI_HLSL_STRUCTURED_BUFFER: u16 = 0x021a;
const BI_HLSL_RWSTRUCTURED_BUFFER: u16 = 0x021b;
const BI_HLSL_APPEND_STRUCTURED_BUFFER: u16 = 0x021c;
const BI_HLSL_CONSUME_STRUCTURED_BUFFER: u16 = 0x021d;
const BI_HLSL_MIN8FLOAT: u16 = 0x021e;
const BI_HLSL_MIN16FLOAT: u16 = 0x0220;
const BI_HLSL_MIN12INT: u16 = 0x0221;
const BI_HLSL_MIN16INT: u16 = 0x0222;
const BI_HLSL_MIN16UINT: u16 = 0x0223;
const BI_HLSL_CONSTANT_BUFFER: u16 = 0x0224;

#[derive(Clone)]
struct Field {
    name: String,
    offset: u32,
    ty: u32,
}

#[derive(Clone)]
enum TypeInfo {
    Scalar(ScalarType),
    Vector {
        element: u32,
        count: u32,
    },
    Matrix {
        element: u32,
        rows: u32,
        columns: u32,
        row_major: bool,
    },
    Array {
        element: u32,
        byte_size: u32,
    },
    Struct {
        name: String,
        byte_size: u32,
        field_list: u32,
    },
    Fields(Vec<Field>),
    Alias {
        inner: u32,
        name: String,
    },
    Modifier {
        inner: u32,
    },
    Hlsl {
        subtype: u32,
        kind: u16,
    },
    Unknown,
}

struct Variable {
    name: String,
    offset: u32,
    ty: u32,
}

fn float32() -> ScalarType {
    ScalarType {
        kind: ScalarKind::Float,
        width: 32,
    }
}

fn signed32() -> ScalarType {
    ScalarType {
        kind: ScalarKind::SignedInt,
        width: 32,
    }
}

fn unsigned32() -> ScalarType {
    ScalarType {
        kind: ScalarKind::UnsignedInt,
        width: 32,
    }
}

fn scalar(kind: ScalarKind, width: u32) -> ScalarType {
    ScalarType { kind, width }
}

fn align16(value: u32) -> u32 {
    value.saturating_add(15) & !15
}

fn u16_at(data: &[u8], offset: usize) -> Option<u16> {
    let end = offset.checked_add(2)?;
    let bytes: [u8; 2] = data.get(offset..end)?.try_into().ok()?;
    Some(u16::from_le_bytes(bytes))
}

fn u32_at(data: &[u8], offset: usize) -> Option<u32> {
    let end = offset.checked_add(4)?;
    let bytes: [u8; 4] = data.get(offset..end)?.try_into().ok()?;
    Some(u32::from_le_bytes(bytes))
}

fn i8_at(data: &[u8], offset: usize) -> Option<i8> {
    data.get(offset).map(|value| *value as i8)
}

fn i16_at(data: &[u8], offset: usize) -> Option<i16> {
    u16_at(data, offset).map(|value| value as i16)
}

fn cstr_at(data: &[u8], offset: usize) -> Option<(String, usize)> {
    let rest = data.get(offset..)?;
    let end = rest.iter().position(|byte| *byte == 0)?;
    Some((
        String::from_utf8_lossy(&rest[..end]).into_owned(),
        offset + end + 1,
    ))
}

fn read_numeric(data: &[u8], offset: usize) -> Option<(u32, usize)> {
    let tag = u16_at(data, offset)?;
    if tag < 0x8000 {
        return Some((u32::from(tag), 2));
    }
    match tag {
        LF_CHAR => Some(((i8_at(data, offset.checked_add(2)?)? as i32) as u32, 3)),
        LF_SHORT => Some(((i16_at(data, offset.checked_add(2)?)? as i32) as u32, 4)),
        LF_USHORT => Some((u32::from(u16_at(data, offset.checked_add(2)?)?), 4)),
        LF_LONG | LF_ULONG => Some((u32_at(data, offset.checked_add(2)?)?, 6)),
        LF_QUADWORD | LF_UQUADWORD => Some((u32_at(data, offset.checked_add(2)?)?, 10)),
        _ => None,
    }
}

fn primitive_types() -> HashMap<u32, TypeInfo> {
    let mut types = HashMap::new();
    let entries = [
        (T_CHAR, scalar(ScalarKind::SignedInt, 8)),
        (T_RCHAR, scalar(ScalarKind::SignedInt, 8)),
        (T_SHORT, scalar(ScalarKind::SignedInt, 16)),
        (T_LONG, scalar(ScalarKind::SignedInt, 32)),
        (T_QUAD, scalar(ScalarKind::SignedInt, 64)),
        (T_UCHAR, scalar(ScalarKind::UnsignedInt, 8)),
        (T_USHORT, scalar(ScalarKind::UnsignedInt, 16)),
        (T_ULONG, scalar(ScalarKind::UnsignedInt, 32)),
        (T_UQUAD, scalar(ScalarKind::UnsignedInt, 64)),
        (T_INT1, scalar(ScalarKind::SignedInt, 8)),
        (T_INT2, scalar(ScalarKind::SignedInt, 16)),
        (T_INT4, scalar(ScalarKind::SignedInt, 32)),
        (T_INT8, scalar(ScalarKind::SignedInt, 64)),
        (T_UINT1, scalar(ScalarKind::UnsignedInt, 8)),
        (T_UINT2, scalar(ScalarKind::UnsignedInt, 16)),
        (T_UINT4, scalar(ScalarKind::UnsignedInt, 32)),
        (T_UINT8, scalar(ScalarKind::UnsignedInt, 64)),
        (T_REAL16, scalar(ScalarKind::Float, 16)),
        (T_REAL32, scalar(ScalarKind::Float, 32)),
        (T_REAL32PP, scalar(ScalarKind::Float, 32)),
        (T_REAL64, scalar(ScalarKind::Float, 64)),
        (T_BOOL32FF, scalar(ScalarKind::Bool, 32)),
    ];
    for (id, ty) in entries {
        types.insert(id, TypeInfo::Scalar(ty));
    }
    types
}

fn parse_fields(payload: &[u8]) -> Option<Vec<Field>> {
    let mut fields = Vec::new();
    let mut cursor = 0usize;
    while cursor < payload.len() {
        let first = payload[cursor];
        if first >= 0xf0 {
            let skip = usize::from(first - 0xf0).max(1);
            cursor = cursor.checked_add(skip)?;
            continue;
        }
        let leaf = u16_at(payload, cursor)?;
        match leaf {
            LF_MEMBER => {
                let ty = u32_at(payload, cursor.checked_add(4)?)?;
                let (offset, used) = read_numeric(payload, cursor.checked_add(8)?)?;
                let (name, next) = cstr_at(payload, cursor.checked_add(8 + used)?)?;
                fields.push(Field { name, offset, ty });
                cursor = next;
            }
            LF_BCLASS | LF_BINTERFACE => {
                let (_, used) = read_numeric(payload, cursor.checked_add(8)?)?;
                cursor = cursor.checked_add(8 + used)?;
            }
            LF_ONEMETHOD => {
                let attr = u16_at(payload, cursor.checked_add(2)?)?;
                let method_property = (attr >> 2) & 7;
                let mut name_offset = cursor.checked_add(8)?;
                if matches!(method_property, 4 | 6) {
                    name_offset = name_offset.checked_add(4)?;
                }
                let (_, next) = cstr_at(payload, name_offset)?;
                cursor = next;
            }
            LF_METHOD | LF_STMEMBER => {
                let (_, next) = cstr_at(payload, cursor.checked_add(8)?)?;
                cursor = next;
            }
            LF_NESTTYPE => {
                let (_, next) = cstr_at(payload, cursor.checked_add(6)?)?;
                cursor = next;
            }
            LF_INDEX | LF_VFUNCTAB => {
                cursor = cursor.checked_add(8)?;
            }
            LF_ENUMERATE => {
                let (_, used) = read_numeric(payload, cursor.checked_add(4)?)?;
                let (_, next) = cstr_at(payload, cursor.checked_add(4 + used)?)?;
                cursor = next;
            }
            _ => break,
        }
    }
    Some(fields)
}

fn parse_type(leaf: u16, payload: &[u8]) -> Option<TypeInfo> {
    Some(match leaf {
        LF_VECTOR => TypeInfo::Vector {
            element: u32_at(payload, 0)?,
            count: u32_at(payload, 4)?,
        },
        LF_MATRIX => TypeInfo::Matrix {
            element: u32_at(payload, 0)?,
            rows: u32_at(payload, 4)?,
            columns: u32_at(payload, 8)?,
            row_major: *payload.get(16)? & 1 != 0,
        },
        LF_CLASS | LF_STRUCTURE | LF_INTERFACE => {
            let field_list = u32_at(payload, 4)?;
            let (byte_size, used) = read_numeric(payload, 16)?;
            let (name, _) = cstr_at(payload, 16usize.checked_add(used)?)?;
            TypeInfo::Struct {
                name,
                byte_size,
                field_list,
            }
        }
        LF_FIELDLIST => TypeInfo::Fields(parse_fields(payload)?),
        LF_STRIDED_ARRAY => {
            let element = u32_at(payload, 0)?;
            let (byte_size, used) = read_numeric(payload, 12)?;
            let _ = cstr_at(payload, 12usize.checked_add(used)?)?;
            TypeInfo::Array { element, byte_size }
        }
        LF_ARRAY => {
            let element = u32_at(payload, 0)?;
            let (byte_size, used) = read_numeric(payload, 8)?;
            let _ = cstr_at(payload, 8usize.checked_add(used)?)?;
            TypeInfo::Array { element, byte_size }
        }
        LF_ALIAS => TypeInfo::Alias {
            inner: u32_at(payload, 0)?,
            name: cstr_at(payload, 4)?.0,
        },
        LF_MODIFIER | LF_MODIFIER_EX => TypeInfo::Modifier {
            inner: u32_at(payload, 0)?,
        },
        LF_HLSL => TypeInfo::Hlsl {
            subtype: u32_at(payload, 0)?,
            kind: u16_at(payload, 4)?,
        },
        _ => TypeInfo::Unknown,
    })
}

fn parse_types(tpi: &[u8]) -> Option<HashMap<u32, TypeInfo>> {
    let header_size = u32_at(tpi, 4)? as usize;
    let type_min = u32_at(tpi, 8)?;
    let data_size = u32_at(tpi, 16)? as usize;
    let end = header_size.checked_add(data_size)?.min(tpi.len());
    let mut cursor = header_size;
    let mut id = type_min;
    let mut types = primitive_types();
    while cursor.checked_add(4)? <= end {
        let length = usize::from(u16_at(tpi, cursor)?);
        if length < 2 {
            return None;
        }
        let leaf = u16_at(tpi, cursor.checked_add(2)?)?;
        let record_end = cursor.checked_add(2 + length)?;
        if record_end > end {
            return None;
        }
        let payload = tpi.get(cursor.checked_add(4)?..record_end)?;
        types.insert(id, parse_type(leaf, payload)?);
        id = id.checked_add(1)?;
        cursor = record_end;
    }
    Some(types)
}

fn resolve_scalar(types: &HashMap<u32, TypeInfo>, id: u32, depth: u32) -> Option<ScalarType> {
    if depth >= MAX_TYPE_DEPTH {
        return None;
    }
    match types.get(&id)? {
        TypeInfo::Scalar(scalar) => Some(*scalar),
        TypeInfo::Modifier { inner } | TypeInfo::Alias { inner, .. } => {
            resolve_scalar(types, *inner, depth + 1)
        }
        TypeInfo::Hlsl { subtype, kind } => match *kind {
            BI_HLSL_CONSTANT_BUFFER => resolve_scalar(types, *subtype, depth + 1),
            BI_HLSL_MIN8FLOAT..=BI_HLSL_MIN16FLOAT => Some(float32()),
            BI_HLSL_MIN12INT | BI_HLSL_MIN16INT => Some(signed32()),
            BI_HLSL_MIN16UINT => Some(unsigned32()),
            _ => None,
        },
        _ => None,
    }
}

fn fix_array_length(ty: &mut LayoutType, span: u32) {
    if let LayoutType::Array { length, stride, .. } = ty
        && length.is_none()
        && *stride > 0
        && span > 0
    {
        *length = Some(span.div_ceil(*stride).max(1));
    }
}

fn opaque_type(id: u32, size: u32) -> LayoutType {
    LayoutType::Opaque {
        name: format!("type{id:x}"),
        size,
    }
}

fn resolve_struct(
    types: &HashMap<u32, TypeInfo>,
    name: &str,
    byte_size: u32,
    fields: &[Field],
    depth: u32,
) -> Option<LayoutType> {
    let mut resolved: Vec<(String, u32, LayoutType)> = Vec::with_capacity(fields.len());
    for field in fields {
        let ty =
            resolve_layout(types, field.ty, depth + 1).unwrap_or_else(|| opaque_type(field.ty, 0));
        resolved.push((field.name.clone(), field.offset, ty));
    }
    resolved.sort_by(|left, right| left.1.cmp(&right.1).then_with(|| left.0.cmp(&right.0)));
    let computed_end = resolved
        .iter()
        .map(|(_, offset, ty)| offset.saturating_add(ty.size()))
        .max()
        .unwrap_or(0);
    let mut members = Vec::with_capacity(resolved.len());
    for index in 0..resolved.len() {
        let next = resolved.get(index + 1).map(|(_, offset, _)| *offset);
        let (field_name, offset, ty) = &mut resolved[index];
        let offset = *offset;
        let end_hint = next.unwrap_or(if byte_size > offset {
            byte_size
        } else {
            computed_end
        });
        let span = end_hint.saturating_sub(offset);
        fix_array_length(ty, span);
        if let LayoutType::Opaque { size, .. } = ty
            && *size == 0
        {
            *size = span;
        }
        members.push(LayoutMember {
            name: if field_name.is_empty() {
                format!("member{index}")
            } else {
                field_name.clone()
            },
            offset,
            ty: ty.clone(),
            origin: LayoutOrigin::Declared,
        });
    }
    let size = members
        .iter()
        .map(|member| member.offset.saturating_add(member.ty.size()))
        .max()
        .unwrap_or(byte_size);
    Some(LayoutType::Struct {
        name: if name.is_empty() {
            "struct".to_owned()
        } else {
            name.to_owned()
        },
        members,
        size,
    })
}

fn resolve_layout(types: &HashMap<u32, TypeInfo>, id: u32, depth: u32) -> Option<LayoutType> {
    if depth >= MAX_TYPE_DEPTH {
        return None;
    }
    match types.get(&id)? {
        TypeInfo::Scalar(scalar) => Some(LayoutType::Scalar(*scalar)),
        TypeInfo::Modifier { inner } => resolve_layout(types, *inner, depth + 1),
        TypeInfo::Alias { inner, name } => {
            let layout = resolve_layout(types, *inner, depth + 1)?;
            match layout {
                LayoutType::Struct { members, size, .. } if !name.is_empty() => {
                    Some(LayoutType::Struct {
                        name: name.clone(),
                        members,
                        size,
                    })
                }
                other => Some(other),
            }
        }
        TypeInfo::Hlsl { subtype, kind } => match *kind {
            BI_HLSL_CONSTANT_BUFFER => resolve_layout(types, *subtype, depth + 1),
            BI_HLSL_MIN8FLOAT..=BI_HLSL_MIN16FLOAT => Some(LayoutType::Scalar(float32())),
            BI_HLSL_MIN12INT | BI_HLSL_MIN16INT => Some(LayoutType::Scalar(signed32())),
            BI_HLSL_MIN16UINT => Some(LayoutType::Scalar(unsigned32())),
            _ => None,
        },
        TypeInfo::Vector { element, count } => {
            let scalar = resolve_scalar(types, *element, depth + 1)?;
            if *count == 0 || *count > 4 {
                return None;
            }
            if *count == 1 {
                Some(LayoutType::Scalar(scalar))
            } else {
                Some(LayoutType::Vector {
                    scalar,
                    count: *count,
                })
            }
        }
        TypeInfo::Matrix {
            element,
            rows,
            columns,
            row_major,
        } => {
            let scalar = resolve_scalar(types, *element, depth + 1)?;
            let rows = (*rows).max(1);
            let columns = (*columns).max(1);
            let stride = matrix_stride(scalar, rows, columns, *row_major);
            Some(LayoutType::Matrix {
                scalar,
                rows,
                columns,
                stride,
                row_major: *row_major,
            })
        }
        TypeInfo::Array { element, byte_size } => {
            let element = resolve_layout(types, *element, depth + 1)?;
            let stride = align16(element.size().max(1));
            let length = if *byte_size > 0 {
                Some((*byte_size).div_ceil(stride).max(1))
            } else {
                None
            };
            Some(LayoutType::Array {
                element: Box::new(element),
                length,
                stride,
            })
        }
        TypeInfo::Struct {
            name,
            byte_size,
            field_list,
        } => {
            let fields = match types.get(field_list)? {
                TypeInfo::Fields(fields) => fields.clone(),
                _ => return None,
            };
            resolve_struct(types, name, *byte_size, &fields, depth + 1)
        }
        TypeInfo::Fields(_) | TypeInfo::Unknown => None,
    }
}

fn resource_kind(types: &HashMap<u32, TypeInfo>, id: u32, depth: u32) -> Option<BindingKind> {
    if depth >= MAX_TYPE_DEPTH {
        return None;
    }
    match types.get(&id)? {
        TypeInfo::Modifier { inner } | TypeInfo::Alias { inner, .. } => {
            resource_kind(types, *inner, depth + 1)
        }
        TypeInfo::Array { element, .. } => resource_kind(types, *element, depth + 1),
        TypeInfo::Hlsl { kind, .. } => match *kind {
            BI_HLSL_SAMPLER | BI_HLSL_SAMPLERCOMPARISON => {
                Some(BindingKind::Sampler { comparison: false })
            }
            BI_HLSL_TEXTURE1D..=BI_HLSL_TEXTURE2DMS_ARRAY => Some(BindingKind::SampledImage {
                depth: false,
                arrayed: matches!(
                    *kind,
                    BI_HLSL_TEXTURE1D_ARRAY
                        | BI_HLSL_TEXTURE2D_ARRAY
                        | BI_HLSL_TEXTURECUBE_ARRAY
                        | BI_HLSL_TEXTURE2DMS_ARRAY
                ),
                multisampled: matches!(*kind, BI_HLSL_TEXTURE2DMS | BI_HLSL_TEXTURE2DMS_ARRAY),
                combined: false,
            }),
            BI_HLSL_BUFFER | BI_HLSL_BYTEADDRESS_BUFFER | BI_HLSL_STRUCTURED_BUFFER => {
                Some(BindingKind::StorageBuffer { read_only: true })
            }
            BI_HLSL_RWTEXTURE1D..=BI_HLSL_RWTEXTURE3D => {
                Some(BindingKind::StorageImage { read_only: false })
            }
            BI_HLSL_RWBUFFER
            | BI_HLSL_RWBYTEADDRESS_BUFFER
            | BI_HLSL_RWSTRUCTURED_BUFFER
            | BI_HLSL_APPEND_STRUCTURED_BUFFER
            | BI_HLSL_CONSUME_STRUCTURED_BUFFER => {
                Some(BindingKind::StorageBuffer { read_only: false })
            }
            _ => None,
        },
        _ => None,
    }
}

struct Symbol {
    ty: u32,
    register_type: u16,
    register: u32,
    space: u32,
    offset: u32,
    name: String,
}

fn parse_symbol(kind: u16, body: &[u8]) -> Option<Symbol> {
    let (ty, register_type, register, space, offset, name_offset) = match kind {
        S_GDATA_HLSL => {
            let ty = u32_at(body, 0)?;
            let register_type = u16_at(body, 4)?;
            let dataslot = u32::from(u16_at(body, 6)?);
            let offset = u32::from(u16_at(body, 8)?);
            let texslot = u32::from(u16_at(body, 10)?);
            let sampslot = u32::from(u16_at(body, 12)?);
            let uavslot = u32::from(u16_at(body, 14)?);
            let register = match register_type {
                REG_RESOURCE => texslot,
                REG_SAMPLER => sampslot,
                REG_UAV => uavslot,
                _ => dataslot,
            };
            (ty, register_type, register, 0, offset, 16)
        }
        S_GDATA_HLSL32 => {
            let ty = u32_at(body, 0)?;
            let dataslot = u32_at(body, 4)?;
            let offset = u32_at(body, 8)?;
            let texslot = u32_at(body, 12)?;
            let sampslot = u32_at(body, 16)?;
            let uavslot = u32_at(body, 20)?;
            let register_type = u16_at(body, 24)?;
            let register = match register_type {
                REG_RESOURCE => texslot,
                REG_SAMPLER => sampslot,
                REG_UAV => uavslot,
                _ => dataslot,
            };
            (ty, register_type, register, 0, offset, 26)
        }
        S_GDATA_HLSL32_EX => {
            let ty = u32_at(body, 0)?;
            let offset = u32_at(body, 8)?;
            let space = u32_at(body, 12)?;
            let register = u32_at(body, 16)?;
            let register_type = u16_at(body, 20)?;
            (ty, register_type, register, space, offset, 22)
        }
        _ => return None,
    };
    let (name, _) = cstr_at(body, name_offset)?;
    Some(Symbol {
        ty,
        register_type,
        register,
        space,
        offset,
        name,
    })
}

pub(crate) fn fit_cbuffer_layout(layout: &mut LayoutType, extent: u32) {
    let LayoutType::Struct { members, size, .. } = layout else {
        return;
    };
    members.sort_by(|left, right| {
        left.offset
            .cmp(&right.offset)
            .then_with(|| left.name.cmp(&right.name))
    });
    let computed = members
        .iter()
        .map(|member| member.offset.saturating_add(member.ty.size()))
        .max()
        .unwrap_or(0);
    let limit = extent.max(computed);
    for index in 0..members.len() {
        let end = members.get(index + 1).map_or(limit, |member| member.offset);
        let span = end.saturating_sub(members[index].offset);
        if span > 0 {
            fix_array_length(&mut members[index].ty, span);
        }
    }
    let computed = members
        .iter()
        .map(|member| member.offset.saturating_add(member.ty.size()))
        .max()
        .unwrap_or(0);
    *size = extent.max(computed);
}

fn hlsl_tokens(source: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut chars = source.chars().peekable();
    while let Some(&ch) = chars.peek() {
        if ch.is_whitespace() {
            chars.next();
        } else if ch == '/' && chars.clone().nth(1) == Some('/') {
            for next in chars.by_ref() {
                if next == '\n' {
                    break;
                }
            }
        } else if ch == '/' && chars.clone().nth(1) == Some('*') {
            chars.next();
            chars.next();
            let mut previous = '\0';
            for next in chars.by_ref() {
                if previous == '*' && next == '/' {
                    break;
                }
                previous = next;
            }
        } else if ch == '"' {
            chars.next();
            while let Some(next) = chars.next() {
                if next == '\\' {
                    chars.next();
                } else if next == '"' {
                    break;
                }
            }
        } else if ch == '#' {
            for next in chars.by_ref() {
                if next == '\n' {
                    break;
                }
            }
        } else if ch.is_ascii_alphabetic() || ch == '_' {
            let mut ident = String::new();
            while let Some(&next) = chars.peek() {
                if next.is_ascii_alphanumeric() || next == '_' {
                    ident.push(next);
                    chars.next();
                } else {
                    break;
                }
            }
            tokens.push(ident);
        } else if ch.is_ascii_digit() {
            let mut number = String::new();
            while let Some(&next) = chars.peek() {
                if next.is_ascii_alphanumeric() || next == '.' {
                    number.push(next);
                    chars.next();
                } else {
                    break;
                }
            }
            tokens.push(number);
        } else {
            tokens.push(ch.to_string());
            chars.next();
        }
    }
    tokens
}

fn trailing_number(token: &str) -> Option<u32> {
    let digits: String = token
        .chars()
        .skip_while(|character| !character.is_ascii_digit())
        .collect();
    digits.parse().ok()
}

fn parse_binding_register(tokens: &[String]) -> Option<(u32, u32)> {
    let start = tokens.iter().position(|token| token == "register")?;
    if tokens.get(start + 1).map(String::as_str) != Some("(") {
        return None;
    }
    let mut register = None;
    let mut space = 0u32;
    let mut depth = 0usize;
    let mut index = start + 2;
    while let Some(token) = tokens.get(index) {
        match token.as_str() {
            "(" => depth += 1,
            ")" if depth == 0 => break,
            ")" => depth -= 1,
            "," if depth == 0 => {}
            "space" => {
                let next = tokens.get(index + 1)?;
                if next == "(" {
                    space = tokens.get(index + 2)?.parse().ok()?;
                    index += 3;
                } else {
                    space = trailing_number(next)?;
                    index += 1;
                }
            }
            token if depth == 0 => {
                if register.is_none()
                    && (token.starts_with('b') || token.starts_with('t'))
                    && let Some(value) = trailing_number(token)
                {
                    register = Some(value);
                } else if let Some(value) = token.strip_prefix("space").and_then(trailing_number) {
                    space = value;
                }
            }
            _ => {}
        }
        index += 1;
    }
    register.map(|register| (space, register))
}

struct SourceCbuffer {
    name: String,
    identifiers: BTreeSet<String>,
    register: Option<(u32, u32)>,
}

fn parse_source_cbuffers(source: &str) -> Vec<SourceCbuffer> {
    let tokens = hlsl_tokens(source);
    let mut out = Vec::new();
    let mut cursor = 0usize;
    while cursor < tokens.len() {
        let keyword = tokens[cursor].as_str();
        if keyword != "cbuffer" && keyword != "tbuffer" {
            cursor += 1;
            continue;
        }
        let Some(name) = tokens.get(cursor + 1).cloned() else {
            break;
        };
        let mut header = Vec::new();
        let mut index = cursor + 2;
        while let Some(token) = tokens.get(index) {
            if token == "{" {
                break;
            }
            header.push(token.clone());
            index += 1;
        }
        if tokens.get(index).map(String::as_str) != Some("{") {
            cursor = index.saturating_add(1);
            continue;
        }
        let register = parse_binding_register(&header);
        index += 1;
        let mut depth = 1usize;
        let mut identifiers = BTreeSet::new();
        while let Some(token) = tokens.get(index) {
            match token.as_str() {
                "{" => depth += 1,
                "}" => {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                }
                token => {
                    if token.chars().next().is_some_and(|character| {
                        character.is_ascii_alphabetic() || character == '_'
                    }) && token
                        .chars()
                        .all(|character| character.is_ascii_alphanumeric() || character == '_')
                    {
                        identifiers.insert(token.to_owned());
                    }
                }
            }
            index += 1;
        }
        if !name.is_empty() {
            out.push(SourceCbuffer {
                name,
                identifiers,
                register,
            });
        }
        cursor = index.saturating_add(1);
    }
    out
}

fn pdb_sources<'s, S: pdb::Source<'s> + 's>(pdb: &mut pdb::PDB<'s, S>) -> Vec<String> {
    let names: Vec<pdb::StreamIndex> = match pdb.pdb_information() {
        Ok(info) => match info.stream_names() {
            Ok(streams) => streams
                .iter()
                .filter(|stream| {
                    let name = stream.name.as_bytes();
                    name.starts_with(b"/src/files/")
                        || (!name.starts_with(b"/") && !name.starts_with(b"\\") && !name.is_empty())
                })
                .map(|stream| stream.stream_id)
                .collect(),
            Err(_) => Vec::new(),
        },
        Err(_) => Vec::new(),
    };
    let mut sources = Vec::new();
    for index in names {
        if let Ok(Some(stream)) = pdb.raw_stream(index) {
            let text = String::from_utf8_lossy(stream.as_ref()).into_owned();
            if text.contains("cbuffer") || text.contains("tbuffer") {
                sources.push(text);
            }
        }
    }
    sources
}

fn recover_cbuffer_names<'s, S: pdb::Source<'s> + 's>(
    pdb: &mut pdb::PDB<'s, S>,
    cbuffers: &BTreeMap<(u32, u32), Vec<Variable>>,
) -> BTreeMap<(u32, u32), String> {
    let declarations: Vec<SourceCbuffer> = pdb_sources(pdb)
        .iter()
        .flat_map(|source| parse_source_cbuffers(source))
        .collect();
    let mut names = BTreeMap::new();
    for ((space, register), variables) in cbuffers {
        let names_set: BTreeSet<&str> = variables
            .iter()
            .map(|variable| variable.name.as_str())
            .collect();
        if names_set.is_empty() {
            continue;
        }
        let scored: Vec<((usize, bool), &str)> = declarations
            .iter()
            .filter_map(|declaration| {
                let matched = names_set
                    .iter()
                    .filter(|name| declaration.identifiers.contains(**name))
                    .count();
                (matched > 0).then_some((
                    (matched, declaration.register == Some((*space, *register))),
                    declaration.name.as_str(),
                ))
            })
            .collect();
        let Some(best_key) = scored.iter().map(|(key, _)| *key).max() else {
            continue;
        };
        let best_names: BTreeSet<&str> = scored
            .iter()
            .filter(|(key, _)| *key == best_key)
            .map(|(_, name)| *name)
            .collect();
        if best_names.len() == 1
            && (best_key.0 == names_set.len() || declarations.len() == 1)
            && let Some(name) = best_names.first()
        {
            names.insert((*space, *register), (*name).to_owned());
        }
    }
    names
}

fn build_reflection(pdb_bytes: &[u8], stage: ShaderStage) -> Option<Reflection> {
    let mut pdb = pdb::PDB::open(Cursor::new(pdb_bytes)).ok()?;
    let tpi = {
        let stream = pdb
            .raw_stream(pdb::StreamIndex(TPI_STREAM))
            .ok()
            .flatten()?;
        stream.as_ref().to_vec()
    };
    let dbi = {
        let stream = pdb
            .raw_stream(pdb::StreamIndex(DBI_STREAM))
            .ok()
            .flatten()?;
        stream.as_ref().to_vec()
    };
    let types = parse_types(&tpi)?;
    let symbol_stream_index = i16::from_le_bytes(dbi.get(20..22)?.try_into().ok()?);
    if symbol_stream_index < 0 {
        return None;
    }
    let symbols = {
        let index = u16::try_from(symbol_stream_index).ok()?;
        let stream = pdb.raw_stream(pdb::StreamIndex(index)).ok().flatten()?;
        stream.as_ref().to_vec()
    };
    let mut cbuffers: BTreeMap<(u32, u32), Vec<Variable>> = BTreeMap::new();
    let mut bindings: Vec<ResourceBinding> = Vec::new();
    let mut cursor = 0usize;
    while cursor.checked_add(4)? <= symbols.len() {
        let length = usize::from(u16_at(&symbols, cursor)?);
        if length < 2 {
            break;
        }
        let kind = u16_at(&symbols, cursor.checked_add(2)?)?;
        let record_end = cursor.checked_add(2 + length)?;
        if record_end > symbols.len() {
            break;
        }
        let body = symbols.get(cursor.checked_add(4)?..record_end)?;
        cursor = record_end;
        let Some(symbol) = parse_symbol(kind, body) else {
            continue;
        };
        if symbol.name.is_empty() {
            continue;
        }
        match symbol.register_type {
            REG_CONSTANT_BUFFER => {
                cbuffers
                    .entry((symbol.space, symbol.register))
                    .or_default()
                    .push(Variable {
                        name: symbol.name,
                        offset: symbol.offset,
                        ty: symbol.ty,
                    });
            }
            REG_RESOURCE | REG_SAMPLER | REG_UAV => {
                let Some(kind) = resource_kind(&types, symbol.ty, 0) else {
                    continue;
                };
                let duplicate = bindings.iter().any(|binding| {
                    binding.space == symbol.space
                        && binding.register == symbol.register
                        && binding.kind == kind
                });
                if !duplicate {
                    bindings.push(ResourceBinding {
                        name: symbol.name,
                        kind,
                        register: symbol.register,
                        space: symbol.space,
                        count: 1,
                        layout: None,
                    });
                }
            }
            _ => {}
        }
    }
    let cbuffer_names = recover_cbuffer_names(&mut pdb, &cbuffers);
    let mut constant_buffers = Vec::new();
    for ((space, register), variables) in cbuffers {
        let recovered = cbuffer_names
            .get(&(space, register))
            .cloned()
            .unwrap_or_default();
        let mut members = Vec::new();
        for variable in variables {
            let Some(ty) = resolve_layout(&types, variable.ty, 0) else {
                continue;
            };
            members.push(LayoutMember {
                name: variable.name,
                offset: variable.offset,
                ty,
                origin: LayoutOrigin::Declared,
            });
        }
        if members.is_empty() {
            continue;
        }
        members.sort_by(|left, right| {
            left.offset
                .cmp(&right.offset)
                .then_with(|| left.name.cmp(&right.name))
        });
        for index in 0..members.len() {
            if let Some(next) = members.get(index + 1).map(|member| member.offset) {
                let span = next.saturating_sub(members[index].offset);
                fix_array_length(&mut members[index].ty, span);
            }
        }
        let size = members
            .iter()
            .map(|member| member.offset.saturating_add(member.ty.size()))
            .max()
            .unwrap_or(0);
        if !recovered.is_empty() {
            bindings.push(ResourceBinding {
                name: recovered.clone(),
                kind: BindingKind::UniformBuffer,
                register,
                space,
                count: 1,
                layout: None,
            });
        }
        constant_buffers.push(ConstantBuffer {
            name: recovered.clone(),
            register,
            space,
            count: 1,
            layout: LayoutType::Struct {
                name: recovered,
                members,
                size,
            },
        });
    }
    if constant_buffers.is_empty() && bindings.is_empty() {
        return None;
    }
    Some(Reflection {
        stage,
        constant_buffers,
        bindings,
        linalg_matrices: Vec::new(),
        shader_model: None,
        entries: Vec::new(),
        features: Vec::new(),
    })
}

pub fn reflection(pdb_bytes: &[u8], stage: ShaderStage) -> Result<Option<Reflection>> {
    Ok(build_reflection(pdb_bytes, stage))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LineTable {
    entries: Vec<ShaderLine>,
    language: Option<String>,
    source: Option<String>,
}

impl LineTable {
    pub fn from_lines(
        mut entries: Vec<ShaderLine>,
        language: Option<String>,
        source: Option<String>,
    ) -> Self {
        entries.sort_by_key(|entry| entry.offset);
        Self {
            entries,
            language,
            source,
        }
    }

    pub fn parse(pdb_bytes: &[u8]) -> Option<Self> {
        let mut pdb = pdb::PDB::open(Cursor::new(pdb_bytes)).ok()?;
        let strings = pdb.string_table().ok();
        let language = pdb_language(&mut pdb);
        let mut entries: BTreeMap<u32, (bool, ShaderLine)> = BTreeMap::new();
        let mut files: Vec<String> = Vec::new();
        {
            let dbi = pdb.debug_information().ok()?;
            let mut modules = dbi.modules().ok()?;
            while let Ok(Some(module)) = modules.next() {
                let Ok(Some(info)) = pdb.module_info(&module) else {
                    continue;
                };
                let Ok(program) = info.line_program() else {
                    continue;
                };
                let mut lines = program.lines();
                while let Ok(Some(line)) = lines.next() {
                    let offset = line.offset.offset;
                    let statement = line.kind == pdb::LineInfoKind::Statement;
                    if let Some((existing_statement, _)) = entries.get(&offset)
                        && (*existing_statement || !statement)
                    {
                        continue;
                    }
                    let file = strings.as_ref().and_then(|strings| {
                        program
                            .get_file_info(line.file_index)
                            .ok()
                            .and_then(|info| info.name.to_string_lossy(strings).ok())
                            .map(|name| name.into_owned())
                    });
                    if let Some(file) = &file
                        && !files.iter().any(|existing| existing == file)
                    {
                        files.push(file.clone());
                    }
                    entries.insert(
                        offset,
                        (
                            statement,
                            ShaderLine {
                                offset,
                                file,
                                line: line.line_start,
                                column: line.column_start.unwrap_or(0),
                            },
                        ),
                    );
                }
            }
        }
        if entries.is_empty() {
            return None;
        }
        let source = pdb_source(&mut pdb, &files);
        Some(Self {
            entries: entries.into_values().map(|(_, line)| line).collect(),
            language,
            source,
        })
    }

    pub fn lookup(&self, offset: u32) -> Option<SourceLocation> {
        let index = self.entries.partition_point(|entry| entry.offset <= offset);
        index
            .checked_sub(1)
            .and_then(|index| self.entries.get(index))
            .map(ShaderLine::location)
    }

    pub fn entries(&self) -> &[ShaderLine] {
        &self.entries
    }

    pub fn language(&self) -> Option<&str> {
        self.language.as_deref()
    }

    pub fn source(&self) -> Option<&str> {
        self.source.as_deref()
    }

    pub fn debug_info(&self) -> ShaderDebugInfo {
        ShaderDebugInfo {
            language: self.language.clone(),
            source: self.source.clone(),
            line_table: self.entries.clone(),
        }
    }
}

fn pdb_language<'a>(pdb: &mut pdb::PDB<'a, Cursor<&'a [u8]>>) -> Option<String> {
    let dbi = pdb.debug_information().ok()?;
    let mut modules = dbi.modules().ok()?;
    while let Ok(Some(module)) = modules.next() {
        let Ok(Some(info)) = pdb.module_info(&module) else {
            continue;
        };
        let mut symbols = info.symbols().ok()?;
        while let Ok(Some(symbol)) = symbols.next() {
            if let Ok(pdb::SymbolData::CompileFlags(flags)) = symbol.parse() {
                let name = format!("{:?}", flags.language).to_lowercase();
                if !name.is_empty() {
                    return Some(name);
                }
            }
        }
    }
    None
}

fn pdb_source<'a>(pdb: &mut pdb::PDB<'a, Cursor<&'a [u8]>>, files: &[String]) -> Option<String> {
    let named = {
        let info = pdb.pdb_information().ok()?;
        let names = info.stream_names().ok()?;
        names
            .iter()
            .filter_map(|stream| {
                let name = stream.name.to_string().into_owned();
                let path = name
                    .strip_prefix("/src/files/")
                    .unwrap_or(name.as_str())
                    .to_owned();
                (!path.is_empty() && !path.starts_with('/')).then_some((path, stream.stream_id))
            })
            .collect::<Vec<_>>()
    };
    let mut candidates = Vec::new();
    for (path, index) in named {
        let Ok(Some(stream)) = pdb.raw_stream(index) else {
            continue;
        };
        let data = stream.as_ref();
        if data.is_empty() {
            continue;
        }
        let text = String::from_utf8_lossy(data);
        if text.contains('\0') {
            continue;
        }
        let lower_path = path.to_lowercase();
        let matches = files.iter().any(|file| {
            let lower_file = file.to_lowercase();
            lower_file == lower_path
                || lower_file
                    .rsplit(['/', '\\'])
                    .next()
                    .is_some_and(|basename| lower_path.ends_with(basename))
        });
        candidates.push((matches, text.len(), text.into_owned()));
    }
    candidates.sort_by(|left, right| right.0.cmp(&left.0).then_with(|| right.1.cmp(&left.1)));
    candidates.into_iter().next().map(|(_, _, text)| text)
}
