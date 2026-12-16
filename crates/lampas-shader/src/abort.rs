use crate::printf;

const MAX_FIELD: usize = 100;

pub fn messages(data: &[u8]) -> Vec<&[u8]> {
    let mut messages = Vec::new();
    let mut offset = 0usize;
    while offset
        .checked_add(8)
        .is_some_and(|header_end| header_end <= data.len())
    {
        let size = u64::from_le_bytes(
            data[offset..offset + 8]
                .try_into()
                .expect("abort message header is eight bytes"),
        );
        let start = offset + 8;
        let Ok(size) = usize::try_from(size) else {
            break;
        };
        let Some(end) = start.checked_add(size) else {
            break;
        };
        let Some(payload) = data.get(start..end) else {
            break;
        };
        messages.push(payload);
        let Some(next) = end.checked_add(7) else {
            break;
        };
        offset = next & !7;
    }
    messages
}

pub fn format(payload: &[u8]) -> String {
    let Some(end) = payload.iter().position(|byte| *byte == 0) else {
        return String::from_utf8_lossy(payload).into_owned();
    };
    let format = &payload[..end];
    let mut arguments = Arguments {
        payload,
        offset: align_up(end + 1, 4),
    };
    let mut text = String::new();
    let mut index = 0usize;
    while index < format.len() {
        let percent = format[index..]
            .iter()
            .position(|byte| *byte == b'%')
            .map(|relative| index + relative)
            .unwrap_or(format.len());
        if percent > index {
            text.push_str(&String::from_utf8_lossy(&format[index..percent]));
        }
        if percent == format.len() {
            break;
        }
        if format.get(percent + 1) == Some(&b'%') {
            text.push('%');
            index = percent + 2;
            continue;
        }
        match printf::parse_specifier(format, percent + 1, MAX_FIELD) {
            printf::ParsedSpecifier::Valid { end, spec, .. } => {
                index = end;
                write_specifier(&spec, &mut arguments, &mut text);
            }
            printf::ParsedSpecifier::Incomplete { end }
            | printf::ParsedSpecifier::Unsupported { end } => {
                text.push_str(&String::from_utf8_lossy(&format[percent..end]));
                index = end;
            }
        }
    }
    text
}

fn align_up(value: usize, alignment: usize) -> usize {
    let mask = alignment - 1;
    value.saturating_add(mask) & !mask
}

struct Arguments<'a> {
    payload: &'a [u8],
    offset: usize,
}

impl Arguments<'_> {
    fn read_scalar(&mut self, size: usize) -> Option<u64> {
        let offset = align_up(self.offset, size);
        let end = offset.checked_add(size)?;
        let bytes = self.payload.get(offset..end)?;
        let mut bits = 0u64;
        for (index, byte) in bytes.iter().enumerate() {
            bits |= u64::from(*byte) << (index * 8);
        }
        self.offset = end;
        Some(bits)
    }
}

fn write_specifier(spec: &printf::Specifier, arguments: &mut Arguments<'_>, text: &mut String) {
    for component in 0..spec.components {
        if component != 0 {
            text.push_str(", ");
        }
        let Some(bits) = arguments.read_scalar(spec.size) else {
            text.push_str("<missing arg>");
            break;
        };
        text.push_str(&format_value(spec, bits));
    }
}

fn format_value(spec: &printf::Specifier, bits: u64) -> String {
    if spec.conversion.is_float() {
        let value = match spec.size {
            8 => f64::from_bits(bits),
            4 => f64::from(f32::from_bits(bits as u32)),
            2 => f64::from(printf::half_to_float(bits as u16)),
            _ => 0.0,
        };
        printf::format_float(spec, value)
    } else if spec.conversion.is_signed() {
        printf::format_signed(spec, printf::sign_extend(bits, spec.size))
    } else {
        printf::format_unsigned(spec, bits)
    }
}
