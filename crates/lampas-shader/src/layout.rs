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
    BlockScaled {
        scalar: ScalarType,
        block: u32,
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

    pub fn is_sub_byte(self) -> bool {
        self.kind != ScalarKind::Bool && !self.width.is_multiple_of(8)
    }
}

impl LayoutType {
    pub fn size(&self) -> u32 {
        match self {
            Self::Scalar(scalar) => scalar.size(),
            Self::Vector { scalar, count } => packed_bytes(*scalar, *count),
            Self::BlockScaled { scalar, block } => packed_bytes(*scalar, *block).saturating_add(1),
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
                if scalar.is_sub_byte() {
                    scalar.size().max(1)
                } else {
                    scalar.size().saturating_mul(count.next_power_of_two())
                }
            }
            Self::BlockScaled { .. } => 1,
            Self::Matrix {
                scalar,
                rows,
                columns,
                row_major,
                ..
            } => {
                let count = if *row_major { *columns } else { *rows };
                if scalar.is_sub_byte() {
                    scalar.size().max(1)
                } else {
                    scalar.size().saturating_mul(count.next_power_of_two())
                }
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
            Self::BlockScaled { scalar, block } => {
                format!("{}[{block}]", block_scaled_name(*scalar))
            }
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
            Self::Scalar(_)
            | Self::Vector { .. }
            | Self::BlockScaled { .. }
            | Self::Matrix { .. }
            | Self::Opaque { .. } => false,
        }
    }

    pub fn decode(&self, bytes: &[u8]) -> LayoutValue {
        let end = (bytes.len() as u64).saturating_mul(8);
        self.decode_rec(bytes, 0, 0, end)
    }

    pub fn decode_at(&self, bytes: &[u8], offset: u32) -> LayoutValue {
        let end = (bytes.len() as u64).saturating_mul(8);
        self.decode_rec(bytes, u64::from(offset).saturating_mul(8), 0, end)
    }

    pub fn members(&self) -> &[LayoutMember] {
        match self {
            Self::Struct { members, .. } => members,
            _ => &[],
        }
    }

    fn decode_rec(&self, bytes: &[u8], offset: u64, depth: u32, end: u64) -> LayoutValue {
        if depth > MAX_LAYOUT_DEPTH {
            return LayoutValue::Unavailable;
        }
        match self {
            Self::Scalar(scalar) => decode_scalar(*scalar, bytes, offset),
            Self::Vector { scalar, count } => {
                let component_bits = u64::from(scalar.bits());
                LayoutValue::Vector(
                    (0..*count)
                        .map(|index| {
                            decode_scalar(
                                *scalar,
                                bytes,
                                offset.saturating_add(index as u64 * component_bits),
                            )
                        })
                        .collect(),
                )
            }
            Self::BlockScaled { scalar, block } => {
                let element_bits = u64::from(scalar.bits());
                let Some(scale_bits) = read_bits(bytes, offset, 8) else {
                    return LayoutValue::Vector(vec![LayoutValue::Unavailable; *block as usize]);
                };
                let scale = decode_encoded_float_bits(ScalarKind::Float8E8M0, scale_bits as u32);
                let values = (0..*block)
                    .map(|index| {
                        let value_offset = offset
                            .saturating_add(8)
                            .saturating_add(u64::from(index) * element_bits);
                        match decode_scalar(*scalar, bytes, value_offset) {
                            LayoutValue::Float(value) => LayoutValue::Float(value * scale),
                            _ => LayoutValue::Unavailable,
                        }
                    })
                    .collect();
                LayoutValue::Vector(values)
            }
            Self::Matrix {
                scalar,
                rows,
                columns,
                stride,
                row_major,
            } => {
                let component_bits = u64::from(scalar.bits());
                let stride_bits = u64::from(*stride).saturating_mul(8);
                let mut values = Vec::new();
                for row in 0..*rows {
                    let mut columns_values = Vec::new();
                    for column in 0..*columns {
                        let element_offset = if *row_major {
                            offset
                                .saturating_add(u64::from(row).saturating_mul(stride_bits))
                                .saturating_add(u64::from(column).saturating_mul(component_bits))
                        } else {
                            offset
                                .saturating_add(u64::from(column).saturating_mul(stride_bits))
                                .saturating_add(u64::from(row).saturating_mul(component_bits))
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
                let byte_offset = u32::try_from(offset / 8).unwrap_or(u32::MAX);
                let byte_end = u32::try_from(end / 8).unwrap_or(u32::MAX);
                let total = match length {
                    Some(length) => *length,
                    None => runtime_array_count(element, *stride, byte_offset, byte_end),
                };
                let shown = total.min(MAX_DECODE_ARRAY);
                let stride_bits = u64::from(*stride).saturating_mul(8);
                let values = (0..shown)
                    .map(|index| {
                        element.decode_rec(
                            bytes,
                            offset.saturating_add(u64::from(index) * stride_bits),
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
                                offset.saturating_add(u64::from(member.offset) * 8),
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

pub fn packed_bytes(scalar: ScalarType, count: u32) -> u32 {
    u64::from(scalar.bits())
        .saturating_mul(u64::from(count))
        .div_ceil(8)
        .min(u64::from(u32::MAX)) as u32
}

fn block_scaled_name(scalar: ScalarType) -> &'static str {
    match scalar.kind {
        ScalarKind::Float4E2M1 => "mxfp4",
        ScalarKind::Float6E2M3 => "mxfp6e2m3",
        ScalarKind::Float6E3M2 => "mxfp6e3m2",
        ScalarKind::Float8E4M3 => "mxfp8e4m3",
        ScalarKind::Float8E5M2 => "mxfp8e5m2",
        ScalarKind::MxInt8 => "mxint8",
        _ => "mxblock",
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

fn read_bits(bytes: &[u8], bit_offset: u64, width: u32) -> Option<u64> {
    if width == 0 || width > 64 {
        return None;
    }
    let start = usize::try_from(bit_offset / 8).ok()?;
    let shift = (bit_offset % 8) as u32;
    let byte_count = usize::try_from((u64::from(shift) + u64::from(width)).div_ceil(8)).ok()?;
    let slice = bytes.get(start..start.checked_add(byte_count)?)?;
    let mut raw = 0u128;
    for (index, byte) in slice.iter().enumerate() {
        raw |= u128::from(*byte) << (index * 8);
    }
    let mask = if width == 64 {
        u128::from(u64::MAX)
    } else {
        (1u128 << width) - 1
    };
    Some(((raw >> shift) & mask) as u64)
}

fn decode_scalar(scalar: ScalarType, bytes: &[u8], bit_offset: u64) -> LayoutValue {
    match scalar.kind {
        ScalarKind::Bool => match scalar.width {
            8 | 16 | 32 | 64 => match read_bits(bytes, bit_offset, scalar.width) {
                Some(value) => LayoutValue::Bool(value != 0),
                None => LayoutValue::Unavailable,
            },
            _ => LayoutValue::Unavailable,
        },
        ScalarKind::SignedInt => {
            if !matches!(scalar.width, 8 | 16 | 32 | 64) {
                return LayoutValue::Unavailable;
            }
            match read_bits(bytes, bit_offset, scalar.width) {
                Some(bits) => {
                    let shift = 64 - scalar.width;
                    let value = ((bits << shift) as i64) >> shift;
                    LayoutValue::Signed(value)
                }
                None => LayoutValue::Unavailable,
            }
        }
        ScalarKind::UnsignedInt => {
            if !matches!(scalar.width, 8 | 16 | 32 | 64) {
                return LayoutValue::Unavailable;
            }
            match read_bits(bytes, bit_offset, scalar.width) {
                Some(bits) => LayoutValue::Unsigned(bits),
                None => LayoutValue::Unavailable,
            }
        }
        ScalarKind::Float => match scalar.width {
            16 => match read_bits(bytes, bit_offset, 16) {
                Some(bits) => {
                    LayoutValue::Float(f64::from(crate::printf::half_to_float(bits as u16)))
                }
                None => LayoutValue::Unavailable,
            },
            32 => match read_bits(bytes, bit_offset, 32) {
                Some(bits) => LayoutValue::Float(f64::from(f32::from_bits(bits as u32))),
                None => LayoutValue::Unavailable,
            },
            64 => match read_bits(bytes, bit_offset, 64) {
                Some(bits) => LayoutValue::Float(f64::from_bits(bits)),
                None => LayoutValue::Unavailable,
            },
            _ => LayoutValue::Unavailable,
        },
        ScalarKind::BFloat16 => match read_bits(bytes, bit_offset, 16) {
            Some(bits) => {
                let bits = (bits as u32) << 16;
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
        | ScalarKind::MxInt8 => match read_bits(bytes, bit_offset, scalar.width) {
            Some(bits) => LayoutValue::Float(decode_encoded_float_bits(scalar.kind, bits as u32)),
            None => LayoutValue::Unavailable,
        },
    }
}

pub fn decode_encoded_float(kind: ScalarKind, byte: u8) -> f64 {
    decode_encoded_float_bits(kind, u32::from(byte))
}

fn decode_encoded_float_bits(kind: ScalarKind, bits: u32) -> f64 {
    match kind {
        ScalarKind::BFloat16 => f64::from(f32::from_bits((bits & 0xffff) << 16)),
        ScalarKind::Float8E4M3 => decode_float_bits(bits & 0xff, 4, 3, 7, false, false, true),
        ScalarKind::Float8E5M2 => decode_float_bits(bits & 0xff, 5, 2, 15, true, true, false),
        ScalarKind::Float6E2M3 => decode_float_bits(bits & 0x3f, 2, 3, 1, false, false, false),
        ScalarKind::Float6E3M2 => decode_float_bits(bits & 0x3f, 3, 2, 3, false, false, false),
        ScalarKind::Float4E2M1 => decode_float_bits(bits & 0x0f, 2, 1, 1, false, false, false),
        ScalarKind::Float8E8M0 => {
            let byte = bits & 0xff;
            if byte == 0xff {
                f64::NAN
            } else {
                2f64.powi(byte as i32 - 127)
            }
        }
        ScalarKind::MxInt8 => f64::from((bits & 0xff) as u8 as i8) / 64.0,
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

    fn packed_codes(codes: &[(u32, u32)]) -> Vec<u8> {
        let total_bits: u32 = codes.iter().map(|(_, width)| *width).sum();
        let mut bytes = vec![0u8; total_bits.div_ceil(8) as usize];
        let mut bit = 0u32;
        for &(value, width) in codes {
            for offset in 0..width {
                if (value >> offset) & 1 != 0 {
                    let position = bit + offset;
                    bytes[(position / 8) as usize] |= 1 << (position % 8);
                }
            }
            bit += width;
        }
        bytes
    }

    #[test]
    fn packs_and_decodes_sub_byte_vectors_and_arrays() {
        let f4 = ScalarType {
            kind: ScalarKind::Float4E2M1,
            width: 4,
        };
        let vector = LayoutType::Vector {
            scalar: f4,
            count: 4,
        };
        assert_eq!(vector.size(), 2);
        let bytes = [0x42u8, 0x67];
        assert_eq!(
            vector.decode(&bytes),
            LayoutValue::Vector(vec![
                LayoutValue::Float(1.0),
                LayoutValue::Float(2.0),
                LayoutValue::Float(6.0),
                LayoutValue::Float(4.0),
            ])
        );
        assert_eq!(vector.type_name(), "float4_e2m1x4");

        let f6 = ScalarType {
            kind: ScalarKind::Float6E2M3,
            width: 6,
        };
        let vector6 = LayoutType::Vector {
            scalar: f6,
            count: 4,
        };
        assert_eq!(vector6.size(), 3);
        let packed = packed_codes(&[(0x08, 6), (0x0c, 6), (0x10, 6), (0x0f, 6)]);
        assert_eq!(packed.len(), 3);
        let LayoutValue::Vector(values) = vector6.decode(&packed) else {
            panic!("expected vector");
        };
        assert_eq!(values[0], LayoutValue::Float(1.0));
        assert_eq!(values[1], LayoutValue::Float(1.5));
        assert_eq!(values[2], LayoutValue::Float(2.0));
        assert_eq!(values[3], LayoutValue::Float(1.875));

        let array = LayoutType::Array {
            element: Box::new(LayoutType::Vector {
                scalar: f4,
                count: 2,
            }),
            length: Some(2),
            stride: 1,
        };
        assert_eq!(array.size(), 2);
        assert_eq!(
            array.decode(&[0x42, 0x64]),
            LayoutValue::Array {
                values: vec![
                    LayoutValue::Vector(vec![LayoutValue::Float(1.0), LayoutValue::Float(2.0)]),
                    LayoutValue::Vector(vec![LayoutValue::Float(2.0), LayoutValue::Float(4.0)]),
                ],
                total: 2,
            }
        );
    }

    #[test]
    fn decodes_block_scaled_mx_formats() {
        let block = LayoutType::BlockScaled {
            scalar: ScalarType {
                kind: ScalarKind::Float4E2M1,
                width: 4,
            },
            block: 32,
        };
        assert_eq!(block.size(), 17);
        assert_eq!(block.type_name(), "mxfp4[32]");
        let mut bytes = vec![128u8];
        bytes.extend(std::iter::repeat_n(0x42u8, 16));
        let LayoutValue::Vector(values) = block.decode(&bytes) else {
            panic!("expected block values");
        };
        assert_eq!(values.len(), 32);
        for pair in values.chunks(2) {
            assert_eq!(pair[0], LayoutValue::Float(2.0));
            assert_eq!(pair[1], LayoutValue::Float(4.0));
        }
        let mut nan_scale = vec![0xffu8];
        nan_scale.extend(std::iter::repeat_n(0x00u8, 16));
        let LayoutValue::Vector(values) = block.decode(&nan_scale) else {
            panic!("expected nan block values");
        };
        assert!(
            values
                .iter()
                .all(|value| matches!(value, LayoutValue::Float(v) if v.is_nan()))
        );

        let mxint8 = LayoutType::BlockScaled {
            scalar: ScalarType {
                kind: ScalarKind::MxInt8,
                width: 8,
            },
            block: 32,
        };
        assert_eq!(mxint8.size(), 33);
        let mut bytes = vec![128u8];
        bytes.extend(std::iter::repeat_n(0x40u8, 32));
        let LayoutValue::Vector(values) = mxint8.decode(&bytes) else {
            panic!("expected mxint8 block values");
        };
        assert!(values.iter().all(|value| *value == LayoutValue::Float(2.0)));
        let mut f6 = vec![127u8];
        f6.extend(std::iter::repeat_n(0x08u8, 24));
        let block6 = LayoutType::BlockScaled {
            scalar: ScalarType {
                kind: ScalarKind::Float6E2M3,
                width: 6,
            },
            block: 32,
        };
        assert_eq!(block6.size(), 25);
        let LayoutValue::Vector(values) = block6.decode(&f6) else {
            panic!("expected fp6 block values");
        };
        assert_eq!(values.len(), 32);
        assert_eq!(values[0], LayoutValue::Float(1.0));
    }
}
