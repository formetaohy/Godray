use crate::interface::{ScalarKind, ScalarType};

const MAX_LAYOUT_DEPTH: u32 = 32;
const MAX_DECODE_ARRAY: u32 = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum LayoutOrigin {
    #[default]
    Declared,
    Inferred,
}

impl LayoutOrigin {
    pub fn is_inferred(self) -> bool {
        self == Self::Inferred
    }

    pub fn combine(self, other: Self) -> Self {
        if self.is_inferred() || other.is_inferred() {
            Self::Inferred
        } else {
            Self::Declared
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LayoutMember {
    pub name: String,
    pub offset: u32,
    pub ty: LayoutType,
    pub origin: LayoutOrigin,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LayoutType {
    Scalar(ScalarType),
    Vector {
        scalar: ScalarType,
        count: u32,
    },
    Matrix {
        scalar: ScalarType,
        rows: u32,
        columns: u32,
        stride: u32,
        row_major: bool,
    },
    Array {
        element: Box<LayoutType>,
        length: Option<u32>,
        stride: u32,
    },
    Struct {
        name: String,
        members: Vec<LayoutMember>,
        size: u32,
    },
    Opaque {
        name: String,
        size: u32,
    },
    Padded {
        inner: Box<LayoutType>,
        size: u32,
        align: u32,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LayoutEntry {
    pub path: String,
    pub offset: u32,
    pub size: u32,
    pub type_name: String,
    pub stride: Option<u32>,
    pub row_major: Option<bool>,
    pub origin: LayoutOrigin,
}

impl ScalarType {
    pub fn name(self) -> &'static str {
        match self.kind {
            ScalarKind::Bool => "bool",
            ScalarKind::Float => match self.width {
                16 => "half",
                32 => "float",
                64 => "double",
                _ => "float",
            },
            ScalarKind::BFloat16 => "bfloat16",
            ScalarKind::Float8E4M3 => "float8_e4m3",
            ScalarKind::Float8E5M2 => "float8_e5m2",
            ScalarKind::Float6E2M3 => "float6_e2m3",
            ScalarKind::Float6E3M2 => "float6_e3m2",
            ScalarKind::Float4E2M1 => "float4_e2m1",
            ScalarKind::Float8E8M0 => "float8_e8m0",
            ScalarKind::MxInt8 => "mxint8",
            ScalarKind::SignedInt => match self.width {
                8 => "int8",
                16 => "int16",
                32 => "int",
                64 => "int64",
                _ => "int",
            },
            ScalarKind::UnsignedInt => match self.width {
                8 => "uint8",
                16 => "uint16",
                32 => "uint",
                64 => "uint64",
                _ => "uint",
            },
        }
    }
}

impl LayoutType {
    pub fn size(&self) -> u32 {
        match self {
            Self::Scalar(scalar) => scalar.size(),
            Self::Vector { scalar, count } => scalar.size().saturating_mul(*count),
            Self::Matrix {
                rows,
                columns,
                stride,
                row_major,
                ..
            } => {
                let count = if *row_major { *rows } else { *columns };
                stride.saturating_mul(count)
            }
            Self::Array {
                element: _,
                length,
                stride,
            } => match length {
                Some(length) => stride.saturating_mul(*length),
                None => 0,
            },
            Self::Struct { size, .. } => *size,
            Self::Opaque { size, .. } => *size,
            Self::Padded { size, .. } => *size,
        }
    }

    pub fn align(&self) -> u32 {
        match self {
            Self::Scalar(scalar) => scalar.size().max(1),
            Self::Vector { scalar, count } => {
                scalar.size().saturating_mul(count.next_power_of_two())
            }
            Self::Matrix {
                scalar,
                rows,
                columns,
                row_major,
                ..
            } => {
                let count = if *row_major { *columns } else { *rows };
                scalar.size().saturating_mul(count.next_power_of_two())
            }
            Self::Array { element, .. } => element.align(),
            Self::Struct { members, .. } => members
                .iter()
                .map(|member| member.ty.align())
                .max()
                .unwrap_or(1),
            Self::Opaque { .. } => 1,
            Self::Padded { align, .. } => *align,
        }
    }

    pub fn type_name(&self) -> String {
        match self {
            Self::Scalar(scalar) => scalar.name().to_owned(),
            Self::Vector { scalar, count } => format!("{}x{count}", scalar.name()),
            Self::Matrix {
                scalar,
                rows,
                columns,
                ..
            } => format!("{}x{}x{columns}", scalar.name(), rows),
            Self::Array {
                element, length, ..
            } => match length {
                Some(length) => format!("{}[{length}]", element.type_name()),
                None => format!("{}[]", element.type_name()),
            },
            Self::Struct { name, .. } | Self::Opaque { name, .. } => name.clone(),
            Self::Padded { inner, .. } => inner.type_name(),
        }
    }

    pub fn entries(&self, path: &str, base: u32) -> Vec<LayoutEntry> {
        let mut entries = Vec::new();
        self.collect_entries(path, base, LayoutOrigin::Declared, &mut entries);
        entries
    }

    fn collect_entries(
        &self,
        path: &str,
        base: u32,
        origin: LayoutOrigin,
        out: &mut Vec<LayoutEntry>,
    ) {
        let mut push = |stride, row_major, origin| {
            out.push(LayoutEntry {
                path: path.to_owned(),
                offset: base,
                size: self.size(),
                type_name: self.type_name(),
                stride,
                row_major,
                origin,
            });
        };
        match self {
            Self::Struct { members, .. } => {
                push(None, None, origin);
                for member in members {
                    let child = if path.is_empty() {
                        member.name.clone()
                    } else {
                        format!("{path}.{}", member.name)
                    };
                    member.ty.collect_entries(
                        &child,
                        base.saturating_add(member.offset),
                        origin.combine(member.origin),
                        out,
                    );
                }
            }
            Self::Opaque { name: _, size: _ } => push(None, None, origin),
            Self::Padded { .. } => push(None, None, origin),
            Self::Array { stride, .. } => push(Some(*stride), None, origin),
            Self::Matrix {
                stride, row_major, ..
            } => push(Some(*stride), Some(*row_major), origin),
            _ => push(None, None, origin),
        }
    }

    pub fn has_runtime_array(&self) -> bool {
        match self {
            Self::Array {
                element: _,
                length: None,
                ..
            } => true,
            Self::Array { element, .. } => element.has_runtime_array(),
            Self::Struct { members, .. } => {
                members.iter().any(|member| member.ty.has_runtime_array())
            }
            Self::Padded { inner, .. } => inner.has_runtime_array(),
            Self::Scalar(_) | Self::Vector { .. } | Self::Matrix { .. } | Self::Opaque { .. } => {
                false
            }
        }
    }

    pub fn decode(&self, bytes: &[u8]) -> LayoutValue {
        let end = u32::try_from(bytes.len()).unwrap_or(u32::MAX);
        self.decode_rec(bytes, 0, 0, end)
    }

    pub fn decode_at(&self, bytes: &[u8], offset: u32) -> LayoutValue {
        let end = u32::try_from(bytes.len()).unwrap_or(u32::MAX);
        self.decode_rec(bytes, offset, 0, end)
    }

    pub fn members(&self) -> &[LayoutMember] {
        match self {
            Self::Struct { members, .. } => members,
            _ => &[],
        }
    }

    fn decode_rec(&self, bytes: &[u8], offset: u32, depth: u32, end: u32) -> LayoutValue {
        if depth > MAX_LAYOUT_DEPTH {
            return LayoutValue::Unavailable;
        }
        match self {
            Self::Scalar(scalar) => decode_scalar(*scalar, bytes, offset),
            Self::Vector { scalar, count } => LayoutValue::Vector(
                (0..*count)
                    .map(|index| {
                        decode_scalar(
                            *scalar,
                            bytes,
                            offset.saturating_add(index.saturating_mul(scalar.size())),
                        )
                    })
                    .collect(),
            ),
            Self::Matrix {
                scalar,
                rows,
                columns,
                stride,
                row_major,
            } => {
                let mut values = Vec::new();
                for row in 0..*rows {
                    let mut columns_values = Vec::new();
                    for column in 0..*columns {
                        let element_offset = if *row_major {
                            offset
                                .saturating_add(row.saturating_mul(*stride))
                                .saturating_add(column.saturating_mul(scalar.size()))
                        } else {
                            offset
                                .saturating_add(column.saturating_mul(*stride))
                                .saturating_add(row.saturating_mul(scalar.size()))
                        };
                        columns_values.push(decode_scalar(*scalar, bytes, element_offset));
                    }
                    values.push(LayoutValue::Vector(columns_values));
                }
                LayoutValue::Matrix(values)
            }
            Self::Array {
                element,
                length,
                stride,
            } => {
                let total = match length {
                    Some(length) => *length,
                    None => runtime_array_count(element, *stride, offset, end),
                };
                let shown = total.min(MAX_DECODE_ARRAY);
                let values = (0..shown)
                    .map(|index| {
                        element.decode_rec(
                            bytes,
                            offset.saturating_add(index.saturating_mul(*stride)),
                            depth + 1,
                            end,
                        )
                    })
                    .collect();
                LayoutValue::Array { values, total }
            }
            Self::Opaque { .. } => LayoutValue::Unavailable,
            Self::Padded { inner, .. } => inner.decode_rec(bytes, offset, depth + 1, end),
            Self::Struct {
                name: _,
                members,
                size: _,
            } => LayoutValue::Struct(
                members
                    .iter()
                    .map(|member| {
                        (
                            member.name.clone(),
                            member.ty.decode_rec(
                                bytes,
                                offset.saturating_add(member.offset),
                                depth + 1,
                                end,
                            ),
                        )
                    })
                    .collect(),
            ),
        }
    }
}

fn runtime_array_count(element: &LayoutType, stride: u32, offset: u32, end: u32) -> u32 {
    if stride == 0 || offset >= end {
        return 0;
    }
    let available = end - offset;
    let element_size = element.size().max(1);
    if available < element_size {
        return 0;
    }
    1 + (available - element_size) / stride
}

#[derive(Clone, Debug, PartialEq)]
pub enum LayoutValue {
    Bool(bool),
    Signed(i64),
    Unsigned(u64),
    Float(f64),
    Vector(Vec<LayoutValue>),
    Matrix(Vec<LayoutValue>),
    Array {
        values: Vec<LayoutValue>,
        total: u32,
    },
    Struct(Vec<(String, LayoutValue)>),
    Unavailable,
}

fn read_bytes<const N: usize>(bytes: &[u8], offset: u32) -> Option<[u8; N]> {
    let start = usize::try_from(offset).ok()?;
    let end = start.checked_add(N)?;
    bytes.get(start..end)?.try_into().ok()
}

fn decode_scalar(scalar: ScalarType, bytes: &[u8], offset: u32) -> LayoutValue {
    match scalar.kind {
        ScalarKind::Bool => match scalar.width {
            8 => match read_bytes::<1>(bytes, offset) {
                Some([value]) => LayoutValue::Bool(value != 0),
                None => LayoutValue::Unavailable,
            },
            16 => match read_bytes::<2>(bytes, offset) {
                Some(value) => LayoutValue::Bool(u16::from_le_bytes(value) != 0),
                None => LayoutValue::Unavailable,
            },
            32 => match read_bytes::<4>(bytes, offset) {
                Some(bytes) => LayoutValue::Bool(u32::from_le_bytes(bytes) != 0),
                None => LayoutValue::Unavailable,
            },
            64 => match read_bytes::<8>(bytes, offset) {
                Some(bytes) => LayoutValue::Bool(u64::from_le_bytes(bytes) != 0),
                None => LayoutValue::Unavailable,
            },
            _ => LayoutValue::Unavailable,
        },
        ScalarKind::SignedInt => match scalar.width {
            8 => match read_bytes::<1>(bytes, offset) {
                Some([value]) => LayoutValue::Signed(i64::from(value as i8)),
                None => LayoutValue::Unavailable,
            },
            16 => match read_bytes::<2>(bytes, offset) {
                Some(bytes) => LayoutValue::Signed(i64::from(i16::from_le_bytes(bytes))),
                None => LayoutValue::Unavailable,
            },
            32 => match read_bytes::<4>(bytes, offset) {
                Some(bytes) => LayoutValue::Signed(i64::from(i32::from_le_bytes(bytes))),
                None => LayoutValue::Unavailable,
            },
            64 => match read_bytes::<8>(bytes, offset) {
                Some(bytes) => LayoutValue::Signed(i64::from_le_bytes(bytes)),
                None => LayoutValue::Unavailable,
            },
            _ => LayoutValue::Unavailable,
        },
        ScalarKind::UnsignedInt => match scalar.width {
            8 => match read_bytes::<1>(bytes, offset) {
                Some([value]) => LayoutValue::Unsigned(u64::from(value)),
                None => LayoutValue::Unavailable,
            },
            16 => match read_bytes::<2>(bytes, offset) {
                Some(bytes) => LayoutValue::Unsigned(u64::from(u16::from_le_bytes(bytes))),
                None => LayoutValue::Unavailable,
            },
            32 => match read_bytes::<4>(bytes, offset) {
                Some(bytes) => LayoutValue::Unsigned(u64::from(u32::from_le_bytes(bytes))),
                None => LayoutValue::Unavailable,
            },
            64 => match read_bytes::<8>(bytes, offset) {
                Some(bytes) => LayoutValue::Unsigned(u64::from_le_bytes(bytes)),
                None => LayoutValue::Unavailable,
            },
            _ => LayoutValue::Unavailable,
        },
        ScalarKind::Float => match scalar.width {
            16 => match read_bytes::<2>(bytes, offset) {
                Some(bytes) => LayoutValue::Float(f64::from(crate::printf::half_to_float(
                    u16::from_le_bytes(bytes),
                ))),
                None => LayoutValue::Unavailable,
            },
            32 => match read_bytes::<4>(bytes, offset) {
                Some(bytes) => LayoutValue::Float(f64::from(f32::from_le_bytes(bytes))),
                None => LayoutValue::Unavailable,
            },
            64 => match read_bytes::<8>(bytes, offset) {
                Some(bytes) => LayoutValue::Float(f64::from_le_bytes(bytes)),
                None => LayoutValue::Unavailable,
            },
            _ => LayoutValue::Unavailable,
        },
        ScalarKind::BFloat16 => match read_bytes::<2>(bytes, offset) {
            Some(bytes) => {
                let bits = u32::from(u16::from_le_bytes(bytes)) << 16;
                LayoutValue::Float(f64::from(f32::from_bits(bits)))
            }
            None => LayoutValue::Unavailable,
        },
        ScalarKind::Float8E4M3
        | ScalarKind::Float8E5M2
        | ScalarKind::Float6E2M3
        | ScalarKind::Float6E3M2
        | ScalarKind::Float4E2M1
        | ScalarKind::Float8E8M0
        | ScalarKind::MxInt8 => match read_bytes::<1>(bytes, offset) {
            Some([byte]) => LayoutValue::Float(decode_encoded_float(scalar.kind, byte)),
            None => LayoutValue::Unavailable,
        },
    }
}

pub fn decode_encoded_float(kind: ScalarKind, byte: u8) -> f64 {
    let bits = u32::from(byte);
    match kind {
        ScalarKind::BFloat16 => unreachable!("bfloat16 is decoded from two bytes"),
        ScalarKind::Float8E4M3 => decode_float_bits(bits, 4, 3, 7, false, false, true),
        ScalarKind::Float8E5M2 => decode_float_bits(bits, 5, 2, 15, true, true, false),
        ScalarKind::Float6E2M3 => decode_float_bits(bits & 0x3f, 2, 3, 1, false, false, false),
        ScalarKind::Float6E3M2 => decode_float_bits(bits & 0x3f, 3, 2, 3, false, false, false),
        ScalarKind::Float4E2M1 => decode_float_bits(bits & 0x0f, 2, 1, 1, false, false, false),
        ScalarKind::Float8E8M0 => {
            if byte == 0xff {
                f64::NAN
            } else {
                2f64.powi(i32::from(byte) - 127)
            }
        }
        ScalarKind::MxInt8 => f64::from(byte as i8) / 64.0,
        _ => f64::NAN,
    }
}

fn decode_float_bits(
    bits: u32,
    exponent_bits: u32,
    mantissa_bits: u32,
    bias: i32,
    has_infinity: bool,
    has_nan: bool,
    only_max_mantissa_nan: bool,
) -> f64 {
    let width = 1 + exponent_bits + mantissa_bits;
    let sign = (bits >> (width - 1)) & 1;
    let exponent_mask = (1 << exponent_bits) - 1;
    let mantissa_mask = (1 << mantissa_bits) - 1;
    let exponent = (bits >> mantissa_bits) & exponent_mask;
    let mantissa = bits & mantissa_mask;
    let sign_factor = if sign != 0 { -1.0 } else { 1.0 };
    if exponent == exponent_mask {
        if only_max_mantissa_nan {
            if mantissa == mantissa_mask {
                return f64::NAN;
            }
        } else if has_nan && mantissa != 0 {
            return f64::NAN;
        } else if has_infinity && mantissa == 0 {
            return sign_factor * f64::INFINITY;
        }
    }
    let value = if exponent == 0 {
        if mantissa == 0 {
            0.0
        } else {
            let scale = 2f64.powi(1 - bias);
            scale * (f64::from(mantissa) / f64::from(1 << mantissa_bits))
        }
    } else {
        let scale = 2f64.powi(exponent as i32 - bias);
        scale * (1.0 + f64::from(mantissa) / f64::from(1 << mantissa_bits))
    };
    sign_factor * value
}

fn format_float(value: f64) -> String {
    if value.is_nan() {
        return "nan".to_owned();
    }
    if value.is_infinite() {
        return if value.is_sign_negative() {
            "-inf".to_owned()
        } else {
            "inf".to_owned()
        };
    }
    if value == 0.0 {
        return if value.is_sign_negative() {
            "-0".to_owned()
        } else {
            "0".to_owned()
        };
    }
    let text = format!("{value}");
    if text.contains(['.', 'e', 'E']) {
        text
    } else {
        format!("{text}.0")
    }
}

impl LayoutValue {
    pub fn render(&self) -> String {
        match self {
            Self::Bool(value) => value.to_string(),
            Self::Signed(value) => value.to_string(),
            Self::Unsigned(value) => value.to_string(),
            Self::Float(value) => format_float(*value),
            Self::Vector(values) => {
                let parts: Vec<String> = values.iter().map(Self::render).collect();
                format!("({})", parts.join(","))
            }
            Self::Matrix(rows) => {
                let parts: Vec<String> = rows.iter().map(Self::render).collect();
                format!("[{}]", parts.join(","))
            }
            Self::Array { values, total } => {
                let mut parts: Vec<String> = values.iter().map(Self::render).collect();
                if values.len() < *total as usize {
                    parts.push(format!("...{}", total));
                }
                format!("[{}]", parts.join(","))
            }
            Self::Struct(members) => {
                let parts: Vec<String> = members
                    .iter()
                    .map(|(name, value)| format!("{name}={}", value.render()))
                    .collect();
                format!("{{{}}}", parts.join(","))
            }
            Self::Unavailable => "?".to_owned(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::FloatEncoding;
    use crate::interface::{ScalarKind, ScalarType};

    fn u32_scalar() -> ScalarType {
        ScalarType {
            kind: ScalarKind::UnsignedInt,
            width: 32,
        }
    }

    #[test]
    fn decodes_runtime_array_tail_from_available_bytes() {
        let layout = LayoutType::Struct {
            name: "Block".to_owned(),
            members: vec![
                LayoutMember {
                    name: "count".to_owned(),
                    offset: 0,
                    ty: LayoutType::Scalar(u32_scalar()),
                    origin: LayoutOrigin::Declared,
                },
                LayoutMember {
                    name: "data".to_owned(),
                    offset: 4,
                    ty: LayoutType::Array {
                        element: Box::new(LayoutType::Scalar(u32_scalar())),
                        length: None,
                        stride: 4,
                    },
                    origin: LayoutOrigin::Declared,
                },
            ],
            size: 4,
        };
        assert_eq!(layout.size(), 4);
        assert!(layout.has_runtime_array());
        let mut bytes = Vec::new();
        for value in [7u32, 10, 20, 30, 40] {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        let decoded = layout.decode(&bytes);
        let LayoutValue::Struct(members) = decoded else {
            panic!("expected struct");
        };
        assert_eq!(members[0].1, LayoutValue::Unsigned(7));
        let LayoutValue::Array { values, total } = &members[1].1 else {
            panic!("expected runtime array");
        };
        assert_eq!(*total, 4);
        assert_eq!(
            values,
            &vec![
                LayoutValue::Unsigned(10),
                LayoutValue::Unsigned(20),
                LayoutValue::Unsigned(30),
                LayoutValue::Unsigned(40)
            ]
        );
        let shorter = layout.decode(&bytes[..8]);
        let LayoutValue::Struct(members) = shorter else {
            panic!("expected struct");
        };
        let LayoutValue::Array { values, total } = &members[1].1 else {
            panic!("expected runtime array");
        };
        assert_eq!(*total, 1);
        assert_eq!(values, &vec![LayoutValue::Unsigned(10)]);
    }
    #[test]
    fn decodes_encoded_float_scalars() {
        let decode = |kind: ScalarKind, bytes: &[u8]| {
            LayoutType::Scalar(ScalarType { kind, width: 8 }).decode(bytes)
        };
        for (kind, bytes, expected) in [
            (ScalarKind::Float8E4M3, 0x38u8, 1.0f64),
            (ScalarKind::Float8E5M2, 0x3c, 1.0),
            (ScalarKind::Float6E2M3, 0x08, 1.0),
            (ScalarKind::Float6E3M2, 0x0c, 1.0),
            (ScalarKind::Float4E2M1, 0x02, 1.0),
            (ScalarKind::Float8E8M0, 127, 1.0),
            (ScalarKind::MxInt8, 0x40, 1.0),
            (ScalarKind::MxInt8, 0xff, -0.015625),
        ] {
            assert_eq!(
                decode(kind, &[bytes]),
                LayoutValue::Float(expected),
                "{kind:?} {bytes:#x}"
            );
        }
        let bf16 = ScalarType::from_float(FloatEncoding::BFloat16, 16);
        assert_eq!(
            LayoutType::Scalar(bf16).decode(&0x3f80u16.to_le_bytes()),
            LayoutValue::Float(1.0)
        );
        assert!(matches!(
            decode(ScalarKind::Float8E4M3, &[0x7f]),
            LayoutValue::Float(value) if value.is_nan()
        ));
        assert_eq!(
            decode(ScalarKind::Float8E5M2, &[0x7c]),
            LayoutValue::Float(f64::INFINITY)
        );
        assert!(matches!(
            decode(ScalarKind::Float8E8M0, &[0xff]),
            LayoutValue::Float(value) if value.is_nan()
        ));
        assert_eq!(
            ScalarType::from_float(FloatEncoding::BFloat16, 16).name(),
            "bfloat16"
        );
    }
}
