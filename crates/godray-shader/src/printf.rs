#[derive(Clone, Copy, Default)]
pub struct Flags {
    pub left: bool,
    pub plus: bool,
    pub space: bool,
    pub alternate: bool,
    pub zero: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Conversion {
    Signed,
    Unsigned,
    Octal,
    HexLower,
    HexUpper,
    FixedLower,
    FixedUpper,
    ExpLower,
    ExpUpper,
    GeneralLower,
    GeneralUpper,
    HexFloatLower,
    HexFloatUpper,
    Pointer,
}

impl Conversion {
    fn from_byte(byte: u8) -> Option<Self> {
        Some(match byte {
            b'd' | b'i' => Self::Signed,
            b'u' => Self::Unsigned,
            b'o' => Self::Octal,
            b'x' => Self::HexLower,
            b'X' => Self::HexUpper,
            b'f' => Self::FixedLower,
            b'F' => Self::FixedUpper,
            b'e' => Self::ExpLower,
            b'E' => Self::ExpUpper,
            b'g' => Self::GeneralLower,
            b'G' => Self::GeneralUpper,
            b'a' => Self::HexFloatLower,
            b'A' => Self::HexFloatUpper,
            b'p' => Self::Pointer,
            _ => return None,
        })
    }

    pub fn is_float(self) -> bool {
        matches!(
            self,
            Self::FixedLower
                | Self::FixedUpper
                | Self::ExpLower
                | Self::ExpUpper
                | Self::GeneralLower
                | Self::GeneralUpper
                | Self::HexFloatLower
                | Self::HexFloatUpper
        )
    }

    pub fn is_signed(self) -> bool {
        matches!(self, Self::Signed)
    }
}

#[derive(Clone, Copy)]
pub struct Specifier {
    pub flags: Flags,
    pub width: usize,
    pub precision: Option<usize>,
    pub components: usize,
    pub size: usize,
    pub conversion: Conversion,
}

pub enum ParsedSpecifier {
    Valid {
        end: usize,
        spec: Specifier,
        exceeded_limit: bool,
    },
    Incomplete {
        end: usize,
    },
    Unsupported {
        end: usize,
    },
}

fn parse_number(input: &[u8], index: &mut usize, max_field: usize) -> (usize, bool) {
    let mut value = 0usize;
    let mut exceeded = false;
    while let Some(digit) = input
        .get(*index)
        .and_then(|byte| byte.checked_sub(b'0'))
        .filter(|digit| *digit < 10)
    {
        if value <= max_field {
            value = value.saturating_mul(10).saturating_add(usize::from(digit));
        }
        if value > max_field {
            value = max_field;
            exceeded = true;
        }
        *index += 1;
    }
    (value, exceeded)
}

pub fn parse_specifier(input: &[u8], mut index: usize, max_field: usize) -> ParsedSpecifier {
    let mut flags = Flags::default();
    loop {
        let Some(byte) = input.get(index) else {
            return ParsedSpecifier::Incomplete { end: input.len() };
        };
        match byte {
            b'-' => flags.left = true,
            b'+' => flags.plus = true,
            b' ' => flags.space = true,
            b'#' => flags.alternate = true,
            b'0' => flags.zero = true,
            _ => break,
        }
        index += 1;
    }
    let (width, width_exceeded) = parse_number(input, &mut index, max_field);
    let (precision, precision_exceeded) = if input.get(index) == Some(&b'.') {
        index += 1;
        let (precision, exceeded) = parse_number(input, &mut index, max_field);
        (Some(precision), exceeded)
    } else {
        (None, false)
    };
    let exceeded_limit = width_exceeded || precision_exceeded;
    let components = if input.get(index) == Some(&b'v')
        && input
            .get(index + 1)
            .is_some_and(|byte| (b'2'..=b'4').contains(byte))
    {
        let components = usize::from(input[index + 1] - b'0');
        index += 2;
        components
    } else {
        1
    };
    if input.get(index) == Some(&b'u') && input.get(index + 1) == Some(&b'l') {
        return ParsedSpecifier::Valid {
            end: index + 2,
            spec: Specifier {
                flags,
                width,
                precision,
                components,
                size: 8,
                conversion: Conversion::Unsigned,
            },
            exceeded_limit,
        };
    }
    let mut size = 4usize;
    if input.get(index) == Some(&b'h') && input.get(index + 1) == Some(&b'l') {
        index += 2;
    } else if input.get(index) == Some(&b'l') {
        size = 8;
        index += 1;
        if input.get(index) == Some(&b'l') {
            index += 1;
        }
    } else if input.get(index) == Some(&b'h') {
        index += 1;
        size = if input.get(index) == Some(&b'h') {
            index += 1;
            1
        } else {
            2
        };
    }
    let Some(byte) = input.get(index).copied() else {
        return ParsedSpecifier::Incomplete { end: input.len() };
    };
    index += 1;
    let Some(conversion) = Conversion::from_byte(byte) else {
        return ParsedSpecifier::Unsupported { end: index };
    };
    if conversion.is_float() && size == 1 {
        return ParsedSpecifier::Unsupported { end: index };
    }
    if conversion == Conversion::Pointer {
        size = 8;
    }
    ParsedSpecifier::Valid {
        end: index,
        spec: Specifier {
            flags,
            width,
            precision,
            components,
            size,
            conversion,
        },
        exceeded_limit,
    }
}

pub fn format_signed(spec: &Specifier, value: i64) -> String {
    let negative = value < 0;
    let magnitude = value.unsigned_abs();
    let digits = integer_digits(magnitude, 10, false, spec.precision);
    let mut prefix = String::new();
    if negative {
        prefix.push('-');
    } else if spec.flags.plus {
        prefix.push('+');
    } else if spec.flags.space {
        prefix.push(' ');
    }
    pad_integer(&prefix, &digits, spec)
}

pub fn format_unsigned(spec: &Specifier, value: u64) -> String {
    if spec.conversion == Conversion::Pointer {
        let digits = format!("{value:x}");
        let pointer = Specifier {
            precision: None,
            ..*spec
        };
        return pad_integer("0x", &digits, &pointer);
    }
    let (radix, uppercase) = match spec.conversion {
        Conversion::HexLower => (16, false),
        Conversion::HexUpper => (16, true),
        Conversion::Octal => (8, false),
        _ => (10, false),
    };
    let digits = integer_digits(value, radix, uppercase, spec.precision);
    let mut prefix = String::new();
    if spec.flags.alternate {
        match spec.conversion {
            Conversion::HexLower if value != 0 => prefix.push_str("0x"),
            Conversion::HexUpper if value != 0 => prefix.push_str("0X"),
            Conversion::Octal if !digits.starts_with('0') => prefix.push('0'),
            _ => {}
        }
    }
    pad_integer(&prefix, &digits, spec)
}

fn integer_digits(value: u64, radix: u32, uppercase: bool, precision: Option<usize>) -> String {
    let mut digits = if value == 0 && precision == Some(0) {
        String::new()
    } else if radix == 16 && uppercase {
        format!("{value:X}")
    } else if radix == 16 {
        format!("{value:x}")
    } else if radix == 8 {
        format!("{value:o}")
    } else {
        value.to_string()
    };
    if let Some(precision) = precision
        && digits.len() < precision
    {
        digits = format!("{}{digits}", "0".repeat(precision - digits.len()));
    }
    digits
}

fn pad_integer(prefix: &str, digits: &str, spec: &Specifier) -> String {
    let width = spec.width;
    let length = prefix.len() + digits.len();
    if length >= width {
        return format!("{prefix}{digits}");
    }
    let padding = width - length;
    if spec.flags.left {
        format!("{prefix}{digits}{}", " ".repeat(padding))
    } else if spec.flags.zero && spec.precision.is_none() {
        format!("{prefix}{}{digits}", "0".repeat(padding))
    } else {
        format!("{}{prefix}{digits}", " ".repeat(padding))
    }
}

pub fn format_float(spec: &Specifier, value: f64) -> String {
    let negative = value.is_sign_negative();
    let uppercase = matches!(
        spec.conversion,
        Conversion::FixedUpper
            | Conversion::ExpUpper
            | Conversion::GeneralUpper
            | Conversion::HexFloatUpper
    );
    let body = if !value.is_finite() {
        let base = if value.is_nan() { "nan" } else { "inf" };
        if uppercase {
            base.to_uppercase()
        } else {
            base.to_owned()
        }
    } else {
        let magnitude = value.abs();
        match spec.conversion {
            Conversion::FixedLower | Conversion::FixedUpper => {
                let precision = spec.precision.unwrap_or(6);
                let mut text = format!("{magnitude:.precision$}");
                if spec.flags.alternate && precision == 0 && !text.contains('.') {
                    text.push('.');
                }
                text
            }
            Conversion::ExpLower | Conversion::ExpUpper => {
                let precision = spec.precision.unwrap_or(6);
                let mut text = format_exponential(magnitude, precision, uppercase);
                if spec.flags.alternate && precision == 0 {
                    let marker = if uppercase { 'E' } else { 'e' };
                    if let Some((mantissa, tail)) = text.split_once(marker)
                        && !mantissa.ends_with('.')
                    {
                        text = format!("{mantissa}.{marker}{tail}");
                    }
                }
                text
            }
            Conversion::GeneralLower | Conversion::GeneralUpper => {
                let precision = spec.precision.unwrap_or(6).max(1);
                format_general(magnitude, precision, uppercase, spec.flags.alternate)
            }
            Conversion::HexFloatLower | Conversion::HexFloatUpper => {
                let mut text = format_hex_float(magnitude, spec.precision, uppercase);
                if spec.flags.alternate && !text.contains('.') {
                    let marker = if uppercase { 'P' } else { 'p' };
                    if let Some((mantissa, tail)) = text.split_once(marker) {
                        text = format!("{mantissa}.{marker}{tail}");
                    }
                }
                text
            }
            _ => magnitude.to_string(),
        }
    };
    let sign = if negative {
        Some('-')
    } else if spec.flags.plus {
        Some('+')
    } else if spec.flags.space {
        Some(' ')
    } else {
        None
    };
    pad_float(sign, body, spec)
}

fn pad_float(sign: Option<char>, body: String, spec: &Specifier) -> String {
    let sign_text = sign.map(String::from).unwrap_or_default();
    let width = spec.width;
    let length = sign_text.len() + body.len();
    if length >= width {
        return format!("{sign_text}{body}");
    }
    let padding = width - length;
    if spec.flags.left {
        format!("{sign_text}{body}{}", " ".repeat(padding))
    } else if spec.flags.zero {
        format!("{sign_text}{}{body}", "0".repeat(padding))
    } else {
        format!("{}{sign_text}{body}", " ".repeat(padding))
    }
}

fn format_exponential(value: f64, precision: usize, uppercase: bool) -> String {
    let raw = format!("{value:.precision$e}");
    let Some((mantissa, exponent)) = raw.split_once('e') else {
        return if uppercase { raw.to_uppercase() } else { raw };
    };
    let Ok(exponent) = exponent.parse::<i64>() else {
        return raw;
    };
    let marker = if uppercase { 'E' } else { 'e' };
    let sign = if exponent < 0 { '-' } else { '+' };
    format!("{mantissa}{marker}{sign}{:02}", exponent.unsigned_abs())
}

fn trim_decimal(text: String) -> String {
    if !text.contains('.') {
        return text;
    }
    text.trim_end_matches('0').trim_end_matches('.').to_owned()
}

fn format_general(value: f64, precision: usize, uppercase: bool, alternate: bool) -> String {
    let scientific = format!("{value:.decimals$e}", decimals = precision - 1);
    let (mantissa, exponent) = scientific
        .split_once('e')
        .expect("exponential format has an exponent marker");
    let exponent = exponent
        .parse::<i32>()
        .expect("exponential format has an integer exponent");
    let marker = if uppercase { 'E' } else { 'e' };
    if exponent < -4 || exponent >= precision as i32 {
        let mantissa = if alternate {
            if precision == 1 {
                format!("{mantissa}.")
            } else {
                mantissa.to_owned()
            }
        } else {
            trim_decimal(mantissa.to_owned())
        };
        let sign = if exponent < 0 { '-' } else { '+' };
        format!("{mantissa}{marker}{sign}{:02}", exponent.unsigned_abs())
    } else {
        let decimals = (precision as i32 - 1 - exponent).max(0) as usize;
        let mut text = format!("{value:.decimals$}");
        if alternate {
            if !text.contains('.') {
                text.push('.');
            }
        } else {
            text = trim_decimal(text);
        }
        text
    }
}

fn format_hex_float(value: f64, precision: Option<usize>, uppercase: bool) -> String {
    let bits = value.to_bits();
    let exponent_bits = ((bits >> 52) & 0x7ff) as i32;
    let fraction = bits & ((1u64 << 52) - 1);
    let prefix = if uppercase { "0X" } else { "0x" };
    let marker = if uppercase { 'P' } else { 'p' };
    if exponent_bits == 0 && fraction == 0 {
        let digits = match precision {
            Some(precision) if precision > 0 => format!(".{}", "0".repeat(precision)),
            _ => String::new(),
        };
        return format!("{prefix}0{digits}{marker}+0");
    }
    let (exponent, significand) = if exponent_bits == 0 {
        let mut exponent = -1022;
        let mut fraction = fraction;
        while fraction & (1u64 << 52) == 0 {
            fraction <<= 1;
            exponent -= 1;
        }
        (exponent, fraction)
    } else {
        (exponent_bits - 1023, (1u64 << 52) | fraction)
    };
    let (leading, digits) = match precision {
        Some(precision) if precision < 13 => {
            let shift = 52 - precision * 4;
            let half = 1u64 << (shift - 1);
            let mask = (1u64 << shift) - 1;
            let remainder = significand & mask;
            let mut kept = significand >> shift;
            if remainder > half || (remainder == half && kept & 1 == 1) {
                kept += 1;
            }
            let text = format!("{kept:0width$x}", width = precision + 1);
            let (leading, digits) = text.split_at(1);
            (leading.to_owned(), digits.to_owned())
        }
        Some(precision) => {
            let mut text = format!("{significand:014x}");
            let leading = text.remove(0);
            if precision > 13 {
                text.push_str(&"0".repeat(precision - 13));
            }
            (leading.to_string(), text)
        }
        None => {
            let mut text = format!("{significand:014x}");
            let leading = text.remove(0);
            (leading.to_string(), text.trim_end_matches('0').to_owned())
        }
    };
    let leading = if uppercase {
        leading.to_uppercase()
    } else {
        leading
    };
    let digits = if uppercase {
        digits.to_uppercase()
    } else {
        digits
    };
    let fraction = if digits.is_empty() {
        String::new()
    } else {
        format!(".{digits}")
    };
    let sign = if exponent < 0 { '-' } else { '+' };
    format!(
        "{prefix}{leading}{fraction}{marker}{sign}{}",
        exponent.unsigned_abs()
    )
}

pub fn half_to_float(half: u16) -> f32 {
    let sign = u32::from(half & 0x8000) << 16;
    let mut exponent = u32::from((half >> 10) & 0x1f);
    let mut mantissa = u32::from(half & 0x03ff);
    let bits = if exponent == 0x1f {
        sign | 0x7f80_0000 | (mantissa << 13)
    } else if exponent != 0 {
        sign | ((exponent + 127 - 15) << 23) | (mantissa << 13)
    } else if mantissa == 0 {
        sign
    } else {
        exponent = 127 - 15 + 1;
        while mantissa & 0x0400 == 0 {
            mantissa <<= 1;
            exponent -= 1;
        }
        sign | (exponent << 23) | ((mantissa & 0x03ff) << 13)
    };
    f32::from_bits(bits)
}

pub fn sign_extend(bits: u64, size: usize) -> i64 {
    if size >= 8 {
        return bits as i64;
    }
    let sign = 1u64 << (size * 8 - 1);
    if bits & sign != 0 {
        (bits as i64) - (sign << 1) as i64
    } else {
        bits as i64
    }
}
