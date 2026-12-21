use crate::interface::{ScalarKind, ScalarType};
use crate::layout::LayoutType;

const MAX_PACKED_NUMERIC: u32 = 32;

fn scalar(kind: ScalarKind, width: u32) -> ScalarType {
    ScalarType { kind, width }
}

pub(crate) fn scalar_from_name(name: &str) -> Option<ScalarType> {
    let name = name.strip_prefix("metal::").unwrap_or(name);
    Some(match name {
        "bool" => scalar(ScalarKind::Bool, 8),
        "char" | "int8_t" => scalar(ScalarKind::SignedInt, 8),
        "uchar" | "uint8_t" => scalar(ScalarKind::UnsignedInt, 8),
        "short" | "int16_t" => scalar(ScalarKind::SignedInt, 16),
        "ushort" | "uint16_t" => scalar(ScalarKind::UnsignedInt, 16),
        "int" | "int32_t" => scalar(ScalarKind::SignedInt, 32),
        "uint" | "uint32_t" => scalar(ScalarKind::UnsignedInt, 32),
        "long" | "int64_t" => scalar(ScalarKind::SignedInt, 64),
        "ulong" | "uint64_t" | "size_t" => scalar(ScalarKind::UnsignedInt, 64),
        "half" => scalar(ScalarKind::Float, 16),
        "bfloat" | "bfloat16" | "bfloat16_t" | "bf16" => scalar(ScalarKind::BFloat16, 16),
        "float" => scalar(ScalarKind::Float, 32),
        "double" => scalar(ScalarKind::Float, 64),
        "int2b_format" => scalar(ScalarKind::SignedInt, 2),
        "uint2b_format" => scalar(ScalarKind::UnsignedInt, 2),
        "int4b_format" => scalar(ScalarKind::SignedInt, 4),
        "uint4b_format" => scalar(ScalarKind::UnsignedInt, 4),
        "metal_fp4_e2m1_format" => scalar(ScalarKind::Float4E2M1, 4),
        "metal_fp8_e4m3_format" => scalar(ScalarKind::Float8E4M3, 8),
        "metal_fp8_e5m2_format" => scalar(ScalarKind::Float8E5M2, 8),
        "metal_fp8_ue8m0_format" => scalar(ScalarKind::Float8E8M0, 8),
        "metal_fp6_e2m3_format" => scalar(ScalarKind::Float6E2M3, 6),
        "metal_fp6_e3m2_format" => scalar(ScalarKind::Float6E3M2, 6),
        _ => return None,
    })
}

fn scalar_layout(scalar: ScalarType) -> LayoutType {
    if scalar.kind == ScalarKind::Bool {
        return LayoutType::Padded {
            inner: Box::new(LayoutType::Scalar(scalar)),
            size: 1,
            align: 1,
        };
    }
    LayoutType::Scalar(scalar)
}

fn vector_layout(scalar: ScalarType, count: u32) -> Option<LayoutType> {
    if !(2..=4).contains(&count) {
        return None;
    }
    if scalar.kind == ScalarKind::Bool {
        let (size, align) = match count {
            2 => (2, 2),
            3 => (4, 4),
            _ => (4, 4),
        };
        return Some(LayoutType::Padded {
            inner: Box::new(LayoutType::Vector { scalar, count }),
            size,
            align,
        });
    }
    let bytes = scalar.size();
    if scalar.is_sub_byte() {
        let size = crate::layout::packed_bytes(scalar, count);
        return Some(LayoutType::Padded {
            inner: Box::new(LayoutType::Vector { scalar, count }),
            size,
            align: 1,
        });
    }
    if count == 3 {
        let aligned = bytes.checked_mul(4)?;
        return Some(LayoutType::Padded {
            inner: Box::new(LayoutType::Vector { scalar, count }),
            size: aligned,
            align: aligned,
        });
    }
    Some(LayoutType::Vector { scalar, count })
}

fn packed_vector_layout(scalar: ScalarType, count: u32) -> Option<LayoutType> {
    if scalar.kind == ScalarKind::Bool || !(2..=4).contains(&count) {
        return None;
    }
    let size = crate::layout::packed_bytes(scalar, count);
    let align = scalar.size().max(1);
    Some(LayoutType::Padded {
        inner: Box::new(LayoutType::Vector { scalar, count }),
        size,
        align,
    })
}

fn supported_packed_numeric(format: ScalarType) -> bool {
    match format.kind {
        ScalarKind::SignedInt | ScalarKind::UnsignedInt => {
            matches!(format.width, 2 | 4 | 8)
        }
        ScalarKind::Float4E2M1
        | ScalarKind::Float6E2M3
        | ScalarKind::Float6E3M2
        | ScalarKind::Float8E4M3
        | ScalarKind::Float8E5M2
        | ScalarKind::Float8E8M0 => true,
        _ => false,
    }
}

fn packed_numeric_layout(format: ScalarType, count: u32) -> Option<LayoutType> {
    if !(1..=MAX_PACKED_NUMERIC).contains(&count) || !supported_packed_numeric(format) {
        return None;
    }
    let bits = format.bits();
    match (format.kind, format.width) {
        (ScalarKind::SignedInt | ScalarKind::UnsignedInt, 2 | 4) | (ScalarKind::Float4E2M1, _)
            if !count.is_multiple_of(2) =>
        {
            return None;
        }
        _ => {}
    }
    let total_bits = bits.checked_mul(count)?;
    if !total_bits.is_multiple_of(8) {
        return None;
    }
    let size = total_bits / 8;
    let inner = if count == 1 {
        LayoutType::Scalar(format)
    } else {
        LayoutType::Vector {
            scalar: format,
            count,
        }
    };
    Some(LayoutType::Padded {
        inner: Box::new(inner),
        size,
        align: 1,
    })
}

fn matrix_layout(scalar: ScalarType, columns: u32, rows: u32) -> Option<LayoutType> {
    if scalar.kind != ScalarKind::Float
        || !matches!(scalar.width, 16 | 32 | 64)
        || !(2..=4).contains(&columns)
        || !(2..=4).contains(&rows)
    {
        return None;
    }
    let stride = crate::layout::packed_bytes(scalar, rows.next_power_of_two());
    Some(LayoutType::Matrix {
        scalar,
        rows,
        columns,
        stride,
        row_major: false,
    })
}

#[derive(Clone, Copy)]
struct Cursor<'a> {
    tokens: &'a [String],
    position: usize,
}

impl<'a> Cursor<'a> {
    fn peek(&self) -> Option<&'a str> {
        self.tokens.get(self.position).map(String::as_str)
    }

    fn next(&mut self) -> Option<&'a str> {
        let token = self.peek()?;
        self.position += 1;
        Some(token)
    }

    fn skip_noise(&mut self) {
        while let Some(token) = self.peek() {
            if matches!(
                token,
                "const"
                    | "constexpr"
                    | "static"
                    | "thread"
                    | "device"
                    | "constant"
                    | "threadgroup"
                    | "volatile"
                    | "restrict"
                    | "register"
                    | "inline"
                    | "typename"
                    | "struct"
                    | "class"
                    | "metal"
                    | "::"
                    | "*"
                    | "&"
                    | "&&"
            ) {
                self.position += 1;
            } else {
                break;
            }
        }
    }
}

fn identifier_prefixes() -> &'static [&'static str] {
    &[
        "metal_fp8_ue8m0_format",
        "metal_fp8_e4m3_format",
        "metal_fp8_e5m2_format",
        "metal_fp6_e2m3_format",
        "metal_fp6_e3m2_format",
        "metal_fp4_e2m1_format",
        "bfloat16_t",
        "int4b_format",
        "uint4b_format",
        "int2b_format",
        "uint2b_format",
        "unsigned",
        "bfloat16",
        "bfloat",
        "int64_t",
        "uint64_t",
        "int32_t",
        "uint32_t",
        "int16_t",
        "uint16_t",
        "int8_t",
        "uint8_t",
        "double",
        "float",
        "half",
        "short",
        "ushort",
        "long",
        "ulong",
        "char",
        "uchar",
        "bool",
        "int",
        "uint",
        "bf16",
    ]
}

fn split_scalar_suffix(name: &str) -> Option<(ScalarType, &str)> {
    for prefix in identifier_prefixes() {
        if let Some(rest) = name.strip_prefix(prefix)
            && let Some(scalar) = scalar_from_name(prefix)
        {
            return Some((scalar, rest));
        }
    }
    None
}

fn parse_unsigned_prefix(cursor: &mut Cursor<'_>) -> Option<ScalarType> {
    cursor.skip_noise();
    let token = cursor.next()?;
    if matches!(token, "unsigned" | "signed") {
        let unsigned = token == "unsigned";
        cursor.skip_noise();
        let base = cursor.next()?;
        let scalar = match base {
            "int" => scalar(
                if unsigned {
                    ScalarKind::UnsignedInt
                } else {
                    ScalarKind::SignedInt
                },
                32,
            ),
            "short" => scalar(
                if unsigned {
                    ScalarKind::UnsignedInt
                } else {
                    ScalarKind::SignedInt
                },
                16,
            ),
            "char" => scalar(
                if unsigned {
                    ScalarKind::UnsignedInt
                } else {
                    ScalarKind::SignedInt
                },
                8,
            ),
            "long" => {
                if cursor.peek() == Some("long") {
                    cursor.next();
                }
                scalar(
                    if unsigned {
                        ScalarKind::UnsignedInt
                    } else {
                        ScalarKind::SignedInt
                    },
                    64,
                )
            }
            _ => return None,
        };
        return Some(scalar);
    }
    if token == "signed" {
        return None;
    }
    scalar_from_name(token)
}

fn parse_scalar(cursor: &mut Cursor<'_>) -> Option<ScalarType> {
    cursor.skip_noise();
    let token = cursor.next()?.to_owned();
    if matches!(token.as_str(), "unsigned" | "signed") {
        cursor.position -= 1;
        return parse_unsigned_prefix(cursor);
    }
    if let Some(scalar) = scalar_from_name(&token) {
        return Some(scalar);
    }
    None
}

fn parse_number(cursor: &mut Cursor<'_>) -> Option<u32> {
    cursor.skip_noise();
    let token = cursor.next()?;
    token.parse::<u32>().ok()
}

fn expect(cursor: &mut Cursor<'_>, expected: &str) -> bool {
    cursor.skip_noise();
    if cursor.peek() == Some(expected) {
        cursor.position += 1;
        true
    } else {
        false
    }
}

fn parse_legacy_scalar(cursor: &mut Cursor<'_>) -> Option<LayoutType> {
    cursor.skip_noise();
    let token = cursor.next()?.to_owned();
    let (packed, name) = match token.strip_prefix("packed_") {
        Some(rest) => (true, rest),
        None => (false, token.as_str()),
    };
    if let Some(scalar) = scalar_from_name(name) {
        return Some(scalar_layout(scalar));
    }
    if let Some((base, rest)) = split_scalar_suffix(name) {
        return parse_scalar_suffix(base, rest, packed);
    }
    None
}

fn parse_scalar_suffix(scalar: ScalarType, suffix: &str, packed: bool) -> Option<LayoutType> {
    if suffix.is_empty() {
        return Some(scalar_layout(scalar));
    }
    if let Some((columns, rows)) = suffix.split_once('x') {
        if packed {
            return None;
        }
        let columns = columns.parse::<u32>().ok()?;
        let rows = rows.parse::<u32>().ok()?;
        return matrix_layout(scalar, columns, rows);
    }
    let count = suffix.parse::<u32>().ok()?;
    if packed {
        packed_vector_layout(scalar, count)
    } else {
        vector_layout(scalar, count)
    }
}

fn parse_template(cursor: &mut Cursor<'_>) -> Option<LayoutType> {
    cursor.skip_noise();
    let name = cursor.peek()?.to_owned();
    if !matches!(
        name.as_str(),
        "vec" | "packed_vec" | "matrix" | "packed_numeric_type"
    ) {
        return None;
    }
    cursor.next();
    if !expect(cursor, "<") {
        return None;
    }
    match name.as_str() {
        "vec" | "packed_vec" => {
            let scalar = parse_scalar(cursor)?;
            if !expect(cursor, ",") {
                return None;
            }
            let count = parse_number(cursor)?;
            if !expect(cursor, ">") {
                return None;
            }
            if name == "packed_vec" {
                packed_vector_layout(scalar, count)
            } else {
                vector_layout(scalar, count)
            }
        }
        "matrix" => {
            let scalar = parse_scalar(cursor)?;
            if !expect(cursor, ",") {
                return None;
            }
            let columns = parse_number(cursor)?;
            if !expect(cursor, ",") {
                return None;
            }
            let rows = parse_number(cursor)?;
            if !expect(cursor, ">") {
                return None;
            }
            matrix_layout(scalar, columns, rows)
        }
        "packed_numeric_type" => {
            let format = parse_scalar(cursor)?;
            if !expect(cursor, ",") {
                return None;
            }
            let count = parse_number(cursor)?;
            if !expect(cursor, ">") {
                return None;
            }
            packed_numeric_layout(format, count)
        }
        _ => None,
    }
}

fn parse_type(cursor: &mut Cursor<'_>) -> Option<LayoutType> {
    cursor.skip_noise();
    let next = cursor.peek()?;
    if matches!(
        next,
        "vec" | "packed_vec" | "matrix" | "packed_numeric_type"
    ) {
        let position = cursor.position;
        if let Some(layout) = parse_template(cursor) {
            return Some(layout);
        }
        cursor.position = position;
    }
    if matches!(next, "unsigned" | "signed") {
        let scalar = parse_unsigned_prefix(cursor)?;
        return Some(scalar_layout(scalar));
    }
    parse_legacy_scalar(cursor)
}

fn tokenize(text: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let bytes = text.as_bytes();
    let mut index = 0usize;
    while index < bytes.len() {
        let byte = bytes[index];
        if byte.is_ascii_whitespace() {
            index += 1;
            continue;
        }
        if byte == b':' && index + 1 < bytes.len() && bytes[index + 1] == b':' {
            tokens.push("::".to_owned());
            index += 2;
            continue;
        }
        if byte.is_ascii_alphabetic() || byte == b'_' {
            let start = index;
            index += 1;
            while index < bytes.len()
                && (bytes[index].is_ascii_alphanumeric() || bytes[index] == b'_')
            {
                index += 1;
            }
            tokens.push(text[start..index].to_owned());
            continue;
        }
        if byte.is_ascii_digit() {
            let start = index;
            index += 1;
            while index < bytes.len() && bytes[index].is_ascii_digit() {
                index += 1;
            }
            tokens.push(text[start..index].to_owned());
            continue;
        }
        if byte == b'&' && index + 1 < bytes.len() && bytes[index + 1] == b'&' {
            tokens.push("&&".to_owned());
            index += 2;
            continue;
        }
        tokens.push(char::from(byte).to_string());
        index += 1;
    }
    tokens
}

pub(crate) fn parse_layout_text(text: &str) -> Option<LayoutType> {
    let tokens = tokenize(text.trim());
    let mut cursor = Cursor {
        tokens: &tokens,
        position: 0,
    };
    let layout = parse_type(&mut cursor)?;
    cursor.skip_noise();
    while cursor.peek() == Some("]") || cursor.peek() == Some("[") {
        cursor.next();
        cursor.skip_noise();
    }
    if cursor.position != tokens.len() {
        return None;
    }
    Some(layout)
}

pub(crate) fn parse_layout_tokens(tokens: &[String]) -> Option<LayoutType> {
    let normalized: Vec<String> = tokens.iter().flat_map(|token| tokenize(token)).collect();
    if normalized.is_empty() {
        return None;
    }
    let mut cursor = Cursor {
        tokens: &normalized,
        position: 0,
    };
    let layout = parse_type(&mut cursor)?;
    cursor.skip_noise();
    if cursor.position == normalized.len() {
        Some(layout)
    } else {
        None
    }
}
