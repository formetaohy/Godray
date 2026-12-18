use lampas_model::direct3d as md;

const METADATA_UNICODE: u32 = 0;
const METADATA_ANSI: u32 = 1;
const METADATA_PIX3: u32 = 2;
const METADATA_PIX3_V2: u32 = 6_345_127;

const LEGACY_EVENT_END: u64 = 0x000;
const LEGACY_EVENT_BEGIN_VARARGS: u64 = 0x001;
const LEGACY_EVENT_BEGIN_NOARGS: u64 = 0x002;
const LEGACY_EVENT_SETMARKER_VARARGS: u64 = 0x007;
const LEGACY_EVENT_SETMARKER_NOARGS: u64 = 0x008;
const LEGACY_EVENT_END_ON_CONTEXT: u64 = 0x010;
const LEGACY_EVENT_BEGIN_ON_CONTEXT_VARARGS: u64 = 0x011;
const LEGACY_EVENT_BEGIN_ON_CONTEXT_NOARGS: u64 = 0x012;
const LEGACY_EVENT_SETMARKER_ON_CONTEXT_VARARGS: u64 = 0x017;
const LEGACY_EVENT_SETMARKER_ON_CONTEXT_NOARGS: u64 = 0x018;

const V2_EVENT_END: u64 = 0;
const V2_EVENT_BEGIN: u64 = 1;
const V2_EVENT_SETMARKER: u64 = 2;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MarkerText {
    pub label: String,
    pub color: Option<u32>,
}

fn read_qword(data: &[u8], index: usize) -> Option<u64> {
    let offset = index.checked_mul(8)?;
    let bytes = data.get(offset..offset.checked_add(8)?)?;
    Some(u64::from_le_bytes(bytes.try_into().ok()?))
}

fn strip_marker_text(mut text: String) -> String {
    while text.ends_with(['\0', ' ']) {
        text.pop();
    }
    text
}

fn decode_utf16(bytes: &[u8]) -> String {
    let units: Vec<u16> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|chunk| u16::from_le_bytes(*chunk))
        .take_while(|unit| *unit != 0)
        .collect();
    String::from_utf16_lossy(&units)
}

fn decode_ansi(bytes: &[u8]) -> String {
    let end = bytes
        .iter()
        .position(|byte| *byte == 0)
        .unwrap_or(bytes.len());
    String::from_utf8_lossy(&bytes[..end]).into_owned()
}

fn decode_string_info(data: &[u8], mut index: usize) -> Option<(String, usize)> {
    let info = read_qword(data, index)?;
    index += 1;
    if info == 0 {
        return Some((String::new(), index));
    }
    let ansi = (info >> 54) & 1 != 0;
    decode_qword_string(data, index, ansi)
}

fn decode_qword_string(data: &[u8], mut index: usize, ansi: bool) -> Option<(String, usize)> {
    let mut bytes = Vec::new();
    let mut text = None;
    while let Some(word) = read_qword(data, index) {
        let chunk = word.to_le_bytes();
        if ansi {
            if let Some(end) = chunk.iter().position(|byte| *byte == 0) {
                bytes.extend_from_slice(&chunk[..end]);
                text = Some(decode_ansi(&bytes));
                index += 1;
                break;
            }
            bytes.extend_from_slice(&chunk);
        } else {
            let mut found = false;
            for pair in chunk.as_chunks::<2>().0 {
                let unit = u16::from_le_bytes(*pair);
                if unit == 0 {
                    found = true;
                    break;
                }
                bytes.extend_from_slice(pair);
            }
            if found {
                text = Some(decode_utf16(&bytes));
                index += 1;
                break;
            }
        }
        index += 1;
    }
    let text = match text {
        Some(text) => text,
        None => {
            if ansi {
                decode_ansi(&bytes)
            } else {
                decode_utf16(&bytes)
            }
        }
    };
    Some((text, index))
}

fn decode_legacy_blob(data: &[u8]) -> Option<MarkerText> {
    let header = read_qword(data, 0)?;
    let event_type = (header >> 10) & 0x3ff;
    match event_type {
        LEGACY_EVENT_END | LEGACY_EVENT_END_ON_CONTEXT => {
            return Some(MarkerText {
                label: String::new(),
                color: None,
            });
        }
        LEGACY_EVENT_BEGIN_VARARGS
        | LEGACY_EVENT_BEGIN_NOARGS
        | LEGACY_EVENT_SETMARKER_VARARGS
        | LEGACY_EVENT_SETMARKER_NOARGS
        | LEGACY_EVENT_BEGIN_ON_CONTEXT_VARARGS
        | LEGACY_EVENT_BEGIN_ON_CONTEXT_NOARGS
        | LEGACY_EVENT_SETMARKER_ON_CONTEXT_VARARGS
        | LEGACY_EVENT_SETMARKER_ON_CONTEXT_NOARGS => {}
        _ => return None,
    }
    let color = read_qword(data, 1).map(|value| value as u32);
    let (format, mut next) = decode_string_info(data, 2)?;
    let label = format_marker(&format, data, &mut next);
    Some(MarkerText { label, color })
}

fn decode_v2_blob(data: &[u8]) -> Option<MarkerText> {
    let header = read_qword(data, 0)?;
    let event_size = (header & 0x7f) as usize;
    let event_type = (header >> 7) & 0x1f;
    let metadata = ((header >> 12) & 0xff) as u32;
    if event_type == V2_EVENT_END {
        return Some(MarkerText {
            label: String::new(),
            color: None,
        });
    }
    if !matches!(event_type, V2_EVENT_BEGIN | V2_EVENT_SETMARKER) {
        return None;
    }
    let mut cursor = 1usize;
    let color = if (metadata & 0xf0) == 0xf0 {
        let value = read_qword(data, cursor)? as u32;
        cursor += 1;
        Some(value)
    } else {
        None
    };
    if event_size == 0 {
        return None;
    }
    let limit = (event_size + 1).min(data.len() / 8);
    if cursor >= limit {
        return None;
    }
    let ansi = (metadata & 0x2) != 0;
    let on_context = (metadata & 0x1) != 0;
    if on_context {
        cursor += 1;
    }
    if cursor >= limit {
        return None;
    }
    let (format, mut next) = decode_qword_string(data, cursor, ansi)?;
    let label = format_marker(&format, data, &mut next);
    Some(MarkerText { label, color })
}

fn format_marker(format: &str, data: &[u8], next: &mut usize) -> String {
    if !format.contains('%') {
        return format.to_owned();
    }
    match format_arguments(format, data, *next) {
        Some((text, end)) => {
            *next = end;
            text
        }
        None => format.to_owned(),
    }
}

fn format_arguments(format: &str, data: &[u8], mut index: usize) -> Option<(String, usize)> {
    let chars: Vec<char> = format.chars().collect();
    let mut out = String::new();
    let mut cursor = 0usize;
    while cursor < chars.len() {
        if chars[cursor] != '%' {
            out.push(chars[cursor]);
            cursor += 1;
            continue;
        }
        cursor += 1;
        if cursor >= chars.len() {
            out.push('%');
            break;
        }
        if chars[cursor] == '%' {
            out.push('%');
            cursor += 1;
            continue;
        }
        let mut flags = String::new();
        while cursor < chars.len() && matches!(chars[cursor], '-' | '+' | ' ' | '#' | '0') {
            flags.push(chars[cursor]);
            cursor += 1;
        }
        let mut width: Option<usize> = None;
        if cursor < chars.len() && chars[cursor] == '*' {
            let value = read_qword(data, index)? as i32;
            index += 1;
            width = Some(value.unsigned_abs() as usize);
            cursor += 1;
        } else {
            let start = cursor;
            while cursor < chars.len() && chars[cursor].is_ascii_digit() {
                cursor += 1;
            }
            if cursor > start {
                width = chars[start..cursor].iter().collect::<String>().parse().ok();
            }
        }
        let mut precision: Option<usize> = None;
        if cursor < chars.len() && chars[cursor] == '.' {
            cursor += 1;
            if cursor < chars.len() && chars[cursor] == '*' {
                precision = Some(read_qword(data, index)? as i32 as usize);
                index += 1;
                cursor += 1;
            } else {
                let start = cursor;
                while cursor < chars.len() && chars[cursor].is_ascii_digit() {
                    cursor += 1;
                }
                precision = Some(
                    chars[start..cursor]
                        .iter()
                        .collect::<String>()
                        .parse()
                        .unwrap_or(0),
                );
            }
        }
        while cursor < chars.len() && matches!(chars[cursor], 'h' | 'l' | 'z' | 'j' | 't' | 'L') {
            cursor += 1;
        }
        if cursor < chars.len() && chars[cursor] == 'I' {
            cursor += 1;
            if cursor + 1 < chars.len() && chars[cursor] == '6' && chars[cursor + 1] == '4' {
                cursor += 2;
            }
        }
        let spec = *chars.get(cursor)?;
        cursor += 1;
        let text = match spec {
            'd' | 'i' => {
                let value = read_qword(data, index)? as i64;
                index += 1;
                format_integer(value.to_string(), &flags, width)
            }
            'u' => {
                let value = read_qword(data, index)?;
                index += 1;
                format_integer(value.to_string(), &flags, width)
            }
            'x' => {
                let value = read_qword(data, index)?;
                index += 1;
                format_integer(format!("{value:x}"), &flags, width)
            }
            'X' => {
                let value = read_qword(data, index)?;
                index += 1;
                format_integer(format!("{value:X}"), &flags, width)
            }
            'o' => {
                let value = read_qword(data, index)?;
                index += 1;
                format_integer(format!("{value:o}"), &flags, width)
            }
            'c' => {
                let value = read_qword(data, index)? as u8 as char;
                index += 1;
                value.to_string()
            }
            'f' | 'F' => {
                let value = f64::from_bits(read_qword(data, index)?);
                index += 1;
                format!("{:.*}", precision.unwrap_or(6), value)
            }
            'e' => {
                let value = f64::from_bits(read_qword(data, index)?);
                index += 1;
                format!("{:.*e}", precision.unwrap_or(6), value)
            }
            'E' => {
                let value = f64::from_bits(read_qword(data, index)?);
                index += 1;
                format!("{:.*E}", precision.unwrap_or(6), value)
            }
            'g' | 'G' => {
                let value = f64::from_bits(read_qword(data, index)?);
                index += 1;
                let precision = precision.unwrap_or(6);
                let text = format!("{value:.precision$}");
                if spec == 'G' {
                    text.to_uppercase()
                } else {
                    text
                }
            }
            's' => {
                let word = read_qword(data, index)?;
                index += 1;
                if word == 0 {
                    "(null)".to_owned()
                } else {
                    let ansi = (word >> 54) & 1 != 0;
                    let (text, end) = decode_qword_string(data, index, ansi)?;
                    index = end;
                    text
                }
            }
            'p' => {
                let value = read_qword(data, index)?;
                index += 1;
                format!("0x{value:x}")
            }
            _ => return None,
        };
        out.push_str(&text);
    }
    Some((out, index))
}

fn format_integer(text: String, flags: &str, width: Option<usize>) -> String {
    let Some(width) = width else {
        return text;
    };
    let left = flags.contains('-');
    let zero = flags.contains('0') && !left;
    let pad = width.saturating_sub(text.len());
    if left {
        format!("{text}{}", " ".repeat(pad))
    } else if zero {
        format!("{}{text}", "0".repeat(pad))
    } else {
        format!("{}{text}", " ".repeat(pad))
    }
}

fn quote_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for ch in text.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            other => out.push(other),
        }
    }
    out.push('"');
    out
}

pub fn decode_marker(marker: &md::Marker) -> Option<MarkerText> {
    if marker.kind == md::MarkerKind::End {
        return Some(MarkerText {
            label: String::new(),
            color: None,
        });
    }
    match marker.metadata {
        METADATA_UNICODE => Some(MarkerText {
            label: strip_marker_text(decode_utf16(&marker.data)),
            color: None,
        }),
        METADATA_ANSI => Some(MarkerText {
            label: strip_marker_text(decode_ansi(&marker.data)),
            color: None,
        }),
        METADATA_PIX3 => decode_legacy_blob(&marker.data),
        METADATA_PIX3_V2 => decode_v2_blob(&marker.data),
        _ => None,
    }
}

pub fn marker_description(marker: &md::Marker) -> String {
    let kind = match marker.kind {
        md::MarkerKind::Set => "marker",
        md::MarkerKind::Begin => "marker-begin",
        md::MarkerKind::End => "marker-end",
    };
    if marker.kind == md::MarkerKind::End {
        return kind.to_owned();
    }
    let Some(decoded) = decode_marker(marker) else {
        return format!(
            "{kind} metadata {} bytes {}",
            marker.metadata,
            marker.data.len()
        );
    };
    let mut out = format!("{kind} {}", quote_text(&decoded.label));
    if let Some(color) = decoded.color {
        out.push_str(&format!(" color {color:#010x}"));
    }
    out
}

pub fn marker_detail(marker: &md::Marker) -> String {
    if marker.kind == md::MarkerKind::End {
        return String::new();
    }
    let Some(decoded) = decode_marker(marker) else {
        return format!("metadata {} bytes {}", marker.metadata, marker.data.len());
    };
    let mut out = quote_text(&decoded.label);
    if let Some(color) = decoded.color {
        out.push_str(&format!(" color {color:#010x}"));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn marker(kind: md::MarkerKind, metadata: u32, data: Vec<u8>) -> md::Marker {
        md::Marker {
            kind,
            metadata,
            data,
        }
    }

    #[test]
    fn decodes_legacy_ansi_and_unicode_markers() {
        let ascii = marker(md::MarkerKind::Begin, 1, b"Shadow pass\0".to_vec());
        assert_eq!(marker_description(&ascii), "marker-begin \"Shadow pass\"");
        let utf16: Vec<u8> = "Geometry "
            .encode_utf16()
            .chain([0])
            .flat_map(u16::to_le_bytes)
            .collect();
        let unicode = marker(md::MarkerKind::Set, 0, utf16);
        assert_eq!(marker_description(&unicode), "marker \"Geometry\"");
        assert_eq!(
            marker_description(&marker(md::MarkerKind::End, 0, Vec::new())),
            "marker-end"
        );
    }

    #[test]
    fn decodes_pix3_blob_with_format_arguments() {
        let format = b"Pass %d %.2f %s\0";
        let mut data = Vec::new();
        let header = ((LEGACY_EVENT_BEGIN_ON_CONTEXT_NOARGS) << 10) | (0x1234u64 << 20);
        data.extend_from_slice(&header.to_le_bytes());
        data.extend_from_slice(&0xff00_ff00u64.to_le_bytes());
        let info = (1u64 << 54) | (8u64 << 55);
        data.extend_from_slice(&info.to_le_bytes());
        let mut padded = format.to_vec();
        while !padded.len().is_multiple_of(8) {
            padded.push(0);
        }
        data.extend_from_slice(&padded);
        data.extend_from_slice(&42u64.to_le_bytes());
        data.extend_from_slice(&3.5f64.to_le_bytes());
        data.extend_from_slice(&((1u64 << 54) | (8u64 << 55)).to_le_bytes());
        let mut name = b"main\0".to_vec();
        while !name.len().is_multiple_of(8) {
            name.push(0);
        }
        data.extend_from_slice(&name);
        let decoded =
            decode_marker(&marker(md::MarkerKind::Begin, 2, data)).expect("PIX3 marker decoded");
        assert_eq!(
            decoded,
            MarkerText {
                label: "Pass 42 3.50 main".to_owned(),
                color: Some(0xff00_ff00),
            }
        );
    }

    #[test]
    fn decodes_pix3_v2_blob_and_falls_back_for_unknown_metadata() {
        let mut data = Vec::new();
        let header = 4u64 | (V2_EVENT_SETMARKER << 7) | ((0xf3u64) << 12);
        data.extend_from_slice(&header.to_le_bytes());
        data.extend_from_slice(&0x0012_3456u64.to_le_bytes());
        data.extend_from_slice(&0x1122_3344u64.to_le_bytes());
        let mut text = b"V2 marker\0".to_vec();
        while !text.len().is_multiple_of(8) {
            text.push(0);
        }
        data.extend_from_slice(&text);
        let decoded = decode_marker(&marker(md::MarkerKind::Set, 6_345_127, data))
            .expect("V2 marker decoded");
        assert_eq!(
            decoded,
            MarkerText {
                label: "V2 marker".to_owned(),
                color: Some(0x0012_3456),
            }
        );
        assert_eq!(
            marker_description(&marker(md::MarkerKind::Begin, 99, vec![1, 2, 3])),
            "marker-begin metadata 99 bytes 3"
        );
    }

    #[test]
    fn decodes_pix3_v2_unicode_without_context() {
        let mut data = Vec::new();
        let header = 3u64 | (V2_EVENT_BEGIN << 7);
        data.extend_from_slice(&header.to_le_bytes());
        let mut text: Vec<u8> = "Unicode"
            .encode_utf16()
            .chain([0])
            .flat_map(u16::to_le_bytes)
            .collect();
        while !text.len().is_multiple_of(8) {
            text.push(0);
        }
        data.extend_from_slice(&text);
        assert_eq!(
            decode_marker(&marker(md::MarkerKind::Begin, 6_345_127, data)),
            Some(MarkerText {
                label: "Unicode".to_owned(),
                color: None,
            })
        );
    }
}
