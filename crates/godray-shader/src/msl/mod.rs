mod access;
pub mod access_trace;
pub mod counts;
pub mod meshshading;
pub mod message;
pub mod overdraw;
pub(crate) mod preprocess;
mod ty;

pub(crate) use ty::{parse_layout_text, parse_layout_tokens};

pub(crate) use access::binding_access;

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use crate::error::{Error, Result};
use crate::trace::{
    BARRIER_TAG, BarrierKind, Invocation, MAX_CAPACITY, PAYLOAD_WORD, RECORD_WORDS, ScalarKind,
    SubgroupOp, SubgroupOperation, TraceAccess, TraceMemory, TracePoint, TraceRole, TraceScope,
    TraceStage,
};

const MAX_BUFFER_INDEX: u32 = 30;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CompileOptions {
    pub language_version: Option<u32>,
    pub macros: Vec<(String, String)>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TraceConfig {
    pub function: String,
    pub stage: TraceStage,
    pub scope: TraceScope,
    pub capacity: u32,
    pub reserved_buffers: Vec<u32>,
}

#[derive(Clone, Debug)]
pub struct Instrumented {
    pub source: String,
    pub points: Vec<TracePoint>,
    pub buffer_index: u32,
    pub capacity: u32,
    pub buffer_bytes: u64,
    pub counter_offset: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TokenKind {
    Ident,
    Number,
    Literal,
    Punct,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Token {
    pub(crate) kind: TokenKind,
    pub(crate) start: usize,
    pub(crate) end: usize,
}

impl Token {
    pub(crate) fn text<'a>(&self, source: &'a str) -> &'a str {
        &source[self.start..self.end]
    }
}

pub(crate) fn lex(source: &str) -> Result<Vec<Token>> {
    let bytes = source.as_bytes();
    let mut tokens = Vec::new();
    let mut index = 0usize;
    let mut line_start = true;
    while index < bytes.len() {
        let byte = bytes[index];
        if byte == b'\n' {
            line_start = true;
            index += 1;
            continue;
        }
        if byte.is_ascii_whitespace() {
            index += 1;
            continue;
        }
        if byte == b'/' && bytes.get(index + 1) == Some(&b'/') {
            index += 2;
            while index < bytes.len() && bytes[index] != b'\n' {
                index += 1;
            }
            continue;
        }
        if byte == b'/' && bytes.get(index + 1) == Some(&b'*') {
            let start = index;
            index += 2;
            let mut closed = false;
            while index + 1 < bytes.len() {
                if bytes[index] == b'*' && bytes[index + 1] == b'/' {
                    index += 2;
                    closed = true;
                    break;
                }
                if bytes[index] == b'\n' {
                    line_start = true;
                }
                index += 1;
            }
            if !closed {
                let _ = start;
                return Err(Error::MslMalformed("unterminated block comment"));
            }
            continue;
        }
        if line_start && byte == b'#' {
            let mut cursor = index + 1;
            while cursor < bytes.len() && (bytes[cursor] == b' ' || bytes[cursor] == b'\t') {
                cursor += 1;
            }
            let word_start = cursor;
            while cursor < bytes.len() && bytes[cursor].is_ascii_alphabetic() {
                cursor += 1;
            }
            let directive = &source[word_start..cursor];
            if matches!(
                directive,
                "if" | "ifdef" | "ifndef" | "else" | "elif" | "endif"
            ) {
                return Err(Error::MslUnsupported(
                    "shader source uses preprocessor conditionals".to_owned(),
                ));
            }
            while index < bytes.len() {
                if bytes[index] == b'\\' && bytes.get(index + 1) == Some(&b'\n') {
                    index += 2;
                    continue;
                }
                if bytes[index] == b'\n' {
                    break;
                }
                index += 1;
            }
            continue;
        }
        if byte == b'"' || byte == b'\'' {
            let quote = byte;
            let start = index;
            index += 1;
            let mut closed = false;
            while index < bytes.len() {
                if bytes[index] == b'\\' {
                    index += 2;
                    continue;
                }
                if bytes[index] == quote {
                    index += 1;
                    closed = true;
                    break;
                }
                if bytes[index] == b'\n' {
                    break;
                }
                index += 1;
            }
            if !closed {
                return Err(Error::MslMalformed("unterminated literal"));
            }
            tokens.push(Token {
                kind: TokenKind::Literal,
                start,
                end: index,
            });
            line_start = false;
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
            tokens.push(Token {
                kind: TokenKind::Ident,
                start,
                end: index,
            });
            line_start = false;
            continue;
        }
        if byte.is_ascii_digit()
            || (byte == b'.' && bytes.get(index + 1).is_some_and(u8::is_ascii_digit))
        {
            let start = index;
            index += 1;
            while index < bytes.len() {
                let next = bytes[index];
                if next.is_ascii_alphanumeric() || next == b'.' || next == b'_' {
                    index += 1;
                    continue;
                }
                if (next == b'+' || next == b'-')
                    && matches!(bytes[index - 1], b'e' | b'E' | b'p' | b'P')
                {
                    index += 1;
                    continue;
                }
                break;
            }
            tokens.push(Token {
                kind: TokenKind::Number,
                start,
                end: index,
            });
            line_start = false;
            continue;
        }
        let rest = &source[index..];
        let mut length = 1usize;
        for operator in [
            "<<=", ">>=", "+=", "-=", "*=", "/=", "%=", "&=", "|=", "^=", "++", "--", "->", "::",
            "==", "!=", "<=", ">=", "&&", "||",
        ] {
            if rest.starts_with(operator) {
                length = operator.len();
                break;
            }
        }
        tokens.push(Token {
            kind: TokenKind::Punct,
            start: index,
            end: index + length,
        });
        index += length;
        line_start = false;
    }
    Ok(tokens)
}

#[derive(Clone, Debug)]
pub(crate) struct Attribute {
    pub(crate) name: String,
    pub(crate) numbers: Vec<u32>,
}

fn parse_u32_literal(text: &str) -> Option<u32> {
    let digits: String = text.chars().take_while(char::is_ascii_digit).collect();
    if digits.is_empty() {
        None
    } else {
        digits.parse().ok()
    }
}

pub(crate) fn try_attribute(
    source: &str,
    tokens: &[Token],
    index: usize,
) -> Option<(Vec<Attribute>, usize)> {
    let first = tokens.get(index)?;
    if first.text(source) != "[" {
        return None;
    }
    let second = tokens.get(index + 1)?;
    if second.text(source) != "[" || first.end != second.start {
        return None;
    }
    let mut depth = 0i32;
    let mut cursor = index;
    let mut close = None;
    while cursor < tokens.len() {
        match tokens[cursor].text(source) {
            "[" => depth += 1,
            "]" => {
                depth -= 1;
                if depth == 0 {
                    close = Some(cursor);
                    break;
                }
            }
            _ => {}
        }
        cursor += 1;
    }
    let close = close?;
    let inner_start = index + 2;
    let inner_end = close;
    let mut groups: Vec<&[Token]> = Vec::new();
    let mut group_start = inner_start;
    let mut paren = 0i32;
    let mut bracket = 0i32;
    for token_index in inner_start..inner_end {
        match tokens[token_index].text(source) {
            "(" => paren += 1,
            ")" => paren -= 1,
            "[" => bracket += 1,
            "]" => bracket -= 1,
            "," if paren == 0 && bracket == 0 => {
                groups.push(&tokens[group_start..token_index]);
                group_start = token_index + 1;
            }
            _ => {}
        }
    }
    groups.push(&tokens[group_start..inner_end]);
    let mut attributes = Vec::new();
    for group in groups {
        let Some(name_token) = group.iter().find(|token| token.kind == TokenKind::Ident) else {
            continue;
        };
        let name = name_token.text(source).to_owned();
        let mut numbers = Vec::new();
        if let Some(open) = group.iter().position(|token| token.text(source) == "(") {
            for token in &group[open + 1..] {
                if token.text(source) == ")" {
                    break;
                }
                if token.kind == TokenKind::Number
                    && let Some(value) = parse_u32_literal(token.text(source))
                {
                    numbers.push(value);
                }
            }
        }
        attributes.push(Attribute { name, numbers });
    }
    Some((attributes, close + 1))
}

pub(crate) fn split_attributes(
    source: &str,
    tokens: &[Token],
    indices: &[usize],
) -> Result<(Vec<Attribute>, Vec<usize>)> {
    let mut attributes = Vec::new();
    let mut remaining = Vec::new();
    let mut cursor = 0usize;
    while cursor < indices.len() {
        let token_index = indices[cursor];
        if let Some((found, after)) = try_attribute(source, tokens, token_index) {
            attributes.extend(found);
            while cursor < indices.len() && indices[cursor] < after {
                cursor += 1;
            }
        } else {
            remaining.push(token_index);
            cursor += 1;
        }
    }
    Ok((attributes, remaining))
}

pub(crate) fn statement_end(
    source: &str,
    tokens: &[Token],
    start: usize,
    end: usize,
) -> Result<usize> {
    let mut paren = 0i32;
    let mut bracket = 0i32;
    let mut brace = 0i32;
    for (index, token) in tokens.iter().enumerate().take(end).skip(start) {
        match token.text(source) {
            "(" => paren += 1,
            ")" => paren -= 1,
            "[" => bracket += 1,
            "]" => bracket -= 1,
            "{" => brace += 1,
            "}" => {
                if brace == 0 && paren == 0 && bracket == 0 {
                    return Err(Error::MslMalformed("statement misses a semicolon"));
                }
                brace -= 1;
            }
            ";" if paren == 0 && bracket == 0 && brace == 0 => return Ok(index),
            _ => {}
        }
    }
    Err(Error::MslMalformed("statement misses a semicolon"))
}

pub(crate) fn condition_close(
    source: &str,
    tokens: &[Token],
    start: usize,
    end: usize,
) -> Result<usize> {
    let open = start + 1;
    if open >= end || tokens[open].text(source) != "(" {
        return Err(Error::MslMalformed(
            "control statement misses its condition",
        ));
    }
    find_matching(source, tokens, open, "(", ")")
        .ok_or(Error::MslMalformed("unterminated control condition"))
}

pub(crate) fn find_matching(
    source: &str,
    tokens: &[Token],
    open_index: usize,
    open: &str,
    close: &str,
) -> Option<usize> {
    if tokens.get(open_index)?.text(source) != open {
        return None;
    }
    let mut depth = 0i32;
    for (offset, token) in tokens.iter().enumerate().skip(open_index) {
        let text = token.text(source);
        if text == open {
            depth += 1;
        } else if text == close {
            depth -= 1;
            if depth == 0 {
                return Some(offset);
            }
        }
    }
    None
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SourceScalar {
    Bool,
    SignedInt,
    UnsignedInt,
    Float,
    Half,
    BFloat,
    Long,
    Ulong,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ValueType {
    pub(crate) scalar: SourceScalar,
    pub(crate) components: u32,
}

impl ValueType {
    fn kind(self) -> ScalarKind {
        match self.scalar {
            SourceScalar::Bool => ScalarKind::Bool,
            SourceScalar::SignedInt => ScalarKind::Int32,
            SourceScalar::UnsignedInt => ScalarKind::Uint32,
            SourceScalar::Float => ScalarKind::Float32,
            SourceScalar::Half => ScalarKind::Float16,
            SourceScalar::BFloat => ScalarKind::BFloat16,
            SourceScalar::Long => ScalarKind::Int64,
            SourceScalar::Ulong => ScalarKind::Uint64,
        }
    }
}

pub(crate) fn scalar_from_name(name: &str) -> Option<SourceScalar> {
    let name = name.strip_prefix("atomic_").unwrap_or(name);
    match name {
        "bool" => Some(SourceScalar::Bool),
        "char" | "int8_t" | "short" | "int16_t" | "int" | "int32_t" => {
            Some(SourceScalar::SignedInt)
        }
        "uchar" | "uint8_t" | "ushort" | "uint16_t" | "uint" | "uint32_t" => {
            Some(SourceScalar::UnsignedInt)
        }
        "half" => Some(SourceScalar::Half),
        "bfloat" | "bfloat16" | "bfloat16_t" | "bf16" => Some(SourceScalar::BFloat),
        "float" => Some(SourceScalar::Float),
        "long" | "int64_t" => Some(SourceScalar::Long),
        "ulong" | "uint64_t" => Some(SourceScalar::Ulong),
        _ => None,
    }
}

pub(crate) fn scalar_and_components(name: &str) -> Option<ValueType> {
    let name = name.strip_prefix("packed_").unwrap_or(name);
    let (base, components) = if let Some(first) = name.chars().next_back()
        && matches!(first, '2' | '3' | '4')
    {
        let base = &name[..name.len() - 1];
        let components = first.to_digit(10)?;
        (base, components)
    } else {
        (name, 1)
    };
    Some(ValueType {
        scalar: scalar_from_name(base)?,
        components,
    })
}

pub(crate) fn is_qualifier(text: &str) -> bool {
    matches!(
        text,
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
            | "signed"
    )
}

fn skip_namespace(source: &str, tokens: &[Token], index: usize, end: usize) -> usize {
    if index + 1 < end
        && tokens[index].kind == TokenKind::Ident
        && tokens[index].text(source) == "metal"
        && tokens[index + 1].text(source) == "::"
    {
        index + 2
    } else {
        index
    }
}

pub(crate) fn parse_type(
    source: &str,
    tokens: &[Token],
    start: usize,
    end: usize,
) -> Option<(ValueType, usize)> {
    let mut index = start;
    loop {
        let text = tokens.get(index).filter(|_| index < end)?.text(source);
        if is_qualifier(text) {
            index += 1;
            continue;
        }
        if text == "unsigned" {
            if index + 1 < end {
                let next = tokens[index + 1].text(source);
                if next == "int" {
                    return Some((
                        ValueType {
                            scalar: SourceScalar::UnsignedInt,
                            components: 1,
                        },
                        index + 2,
                    ));
                }
                if next == "long" {
                    return Some((
                        ValueType {
                            scalar: SourceScalar::Ulong,
                            components: 1,
                        },
                        index + 2,
                    ));
                }
            }
            return Some((
                ValueType {
                    scalar: SourceScalar::UnsignedInt,
                    components: 1,
                },
                index + 1,
            ));
        }
        if text == "signed" {
            index += 1;
            continue;
        }
        break;
    }
    index = skip_namespace(source, tokens, index, end);
    let token = tokens.get(index).filter(|_| index < end)?;
    if token.kind != TokenKind::Ident {
        return None;
    }
    let name = token.text(source);
    if name == "vec" {
        if index + 1 < end && tokens[index + 1].text(source) == "<" {
            let mut cursor = index + 2;
            cursor = skip_namespace(source, tokens, cursor, end);
            let scalar_token = tokens.get(cursor).filter(|_| cursor < end)?;
            if scalar_token.kind != TokenKind::Ident {
                return None;
            }
            let scalar = scalar_from_name(scalar_token.text(source))?;
            cursor += 1;
            if cursor >= end || tokens[cursor].text(source) != "," {
                return None;
            }
            cursor += 1;
            let count_token = tokens.get(cursor).filter(|_| cursor < end)?;
            if count_token.kind != TokenKind::Number {
                return None;
            }
            let components = parse_u32_literal(count_token.text(source))?;
            if !(1..=4).contains(&components) {
                return None;
            }
            cursor += 1;
            if cursor >= end || tokens[cursor].text(source) != ">" {
                return None;
            }
            return Some((ValueType { scalar, components }, cursor + 1));
        }
        return None;
    }
    let value = scalar_and_components(name)?;
    Some((value, index + 1))
}

pub(crate) fn normalize_statement(source: &str, start: usize, end: usize) -> String {
    let bytes = source.as_bytes();
    let mut out = String::new();
    let mut index = start;
    let mut pending_space = false;
    while index < end {
        let byte = bytes[index];
        if byte == b'/' && index + 1 < end && bytes[index + 1] == b'/' {
            index += 2;
            while index < end && bytes[index] != b'\n' {
                index += 1;
            }
            pending_space = true;
            continue;
        }
        if byte == b'/' && index + 1 < end && bytes[index + 1] == b'*' {
            index += 2;
            while index + 1 < end && !(bytes[index] == b'*' && bytes[index + 1] == b'/') {
                index += 1;
            }
            index = (index + 2).min(end);
            pending_space = true;
            continue;
        }
        if byte == b'"' || byte == b'\'' {
            if pending_space && !out.is_empty() {
                out.push(' ');
            }
            pending_space = false;
            let quote = byte;
            out.push(char::from(byte));
            index += 1;
            while index < end {
                let current = bytes[index];
                out.push(char::from(current));
                index += 1;
                if current == b'\\' && index < end {
                    out.push(char::from(bytes[index]));
                    index += 1;
                    continue;
                }
                if current == quote {
                    break;
                }
            }
            continue;
        }
        if byte.is_ascii_whitespace() {
            pending_space = true;
            index += 1;
            continue;
        }
        if pending_space && !out.is_empty() {
            out.push(' ');
        }
        pending_space = false;
        if byte.is_ascii() {
            out.push(char::from(byte));
            index += 1;
        } else {
            let ch = source[index..].chars().next().expect("utf-8 boundary");
            out.push(ch);
            index += ch.len_utf8();
        }
    }
    out.trim().to_owned()
}

#[derive(Clone, Debug)]
pub(crate) struct StructField {
    pub(crate) name: String,
    pub(crate) attributes: Vec<Attribute>,
    pub(crate) type_tokens: Vec<String>,
    pub(crate) array: Option<u32>,
    pub(crate) valid: bool,
}

pub(crate) struct StructDef {
    pub(crate) fields: Vec<StructField>,
}

pub(crate) fn collect_structs(
    source: &str,
    tokens: &[Token],
) -> Result<BTreeMap<String, StructDef>> {
    let mut structs = BTreeMap::new();
    let mut index = 0usize;
    while index < tokens.len() {
        if tokens[index].kind == TokenKind::Ident && tokens[index].text(source) == "struct" {
            let next = index + 1;
            if next < tokens.len() {
                if tokens[next].kind == TokenKind::Ident
                    && tokens.get(next + 1).is_some_and(|t| t.text(source) == "{")
                {
                    let name = tokens[next].text(source).to_owned();
                    let body_open = next + 1;
                    let body_close = find_matching(source, tokens, body_open, "{", "}")
                        .ok_or(Error::MslMalformed("unterminated struct body"))?;
                    let fields = parse_struct_fields(source, tokens, body_open + 1, body_close)?;
                    structs.insert(name, StructDef { fields });
                    index = body_close + 1;
                    continue;
                }
                if tokens[next].text(source) == "{" {
                    let body_open = next;
                    let body_close = find_matching(source, tokens, body_open, "{", "}")
                        .ok_or(Error::MslMalformed("unterminated struct body"))?;
                    if let Some(name_token) = tokens
                        .get(body_close + 1)
                        .filter(|token| token.kind == TokenKind::Ident)
                    {
                        let fields =
                            parse_struct_fields(source, tokens, body_open + 1, body_close)?;
                        structs.insert(name_token.text(source).to_owned(), StructDef { fields });
                    }
                    index = body_close + 1;
                    continue;
                }
            }
        }
        index += 1;
    }
    Ok(structs)
}

pub(crate) fn parse_struct_fields(
    source: &str,
    tokens: &[Token],
    start: usize,
    end: usize,
) -> Result<Vec<StructField>> {
    let mut fields = Vec::new();
    let mut field_start = start;
    let mut paren = 0i32;
    let mut bracket = 0i32;
    let mut brace = 0i32;
    for index in start..end {
        match tokens[index].text(source) {
            "(" => paren += 1,
            ")" => paren -= 1,
            "[" => bracket += 1,
            "]" => bracket -= 1,
            "{" => brace += 1,
            "}" => brace -= 1,
            ";" if paren == 0 && bracket == 0 && brace == 0 => {
                record_field(source, tokens, field_start, index, &mut fields)?;
                field_start = index + 1;
            }
            _ => {}
        }
    }
    record_field(source, tokens, field_start, end, &mut fields)?;
    Ok(fields)
}

fn record_field(
    source: &str,
    tokens: &[Token],
    start: usize,
    end: usize,
    fields: &mut Vec<StructField>,
) -> Result<()> {
    if start >= end {
        return Ok(());
    }
    let indices: Vec<usize> = (start..end).collect();
    let (attributes, remaining) = split_attributes(source, tokens, &indices)?;
    if remaining.is_empty() {
        return Ok(());
    }
    let name_index = remaining.iter().rev().copied().find(|index| {
        let token = tokens[*index];
        token.kind == TokenKind::Ident && !is_qualifier(token.text(source))
    });
    let Some(name_index) = name_index else {
        return Ok(());
    };
    let name = tokens[name_index].text(source).to_owned();
    let type_tokens = remaining
        .iter()
        .filter(|index| **index < name_index)
        .map(|index| tokens[*index].text(source).to_owned())
        .filter(|token| !is_qualifier(token))
        .collect::<Vec<_>>();
    if type_tokens.is_empty() {
        return Ok(());
    }
    let mut valid = !type_tokens.iter().any(|token| token == ",")
        || type_tokens
            .first()
            .is_some_and(|token| matches!(token.as_str(), "packed_numeric_type" | "vec"));
    let mut array = None;
    let after: Vec<usize> = remaining
        .iter()
        .copied()
        .filter(|index| *index > name_index)
        .collect();
    if !after.is_empty() {
        if after.len() == 3
            && tokens[after[0]].text(source) == "["
            && tokens[after[2]].text(source) == "]"
        {
            match tokens[after[1]].text(source).parse::<u32>() {
                Ok(length) if length > 0 => array = Some(length),
                Ok(_) => valid = false,
                Err(_) => valid = false,
            }
        } else {
            valid = false;
        }
    }
    fields.push(StructField {
        name,
        attributes,
        type_tokens,
        array,
        valid,
    });
    Ok(())
}

pub(crate) struct Param {
    pub(crate) name: String,
    pub(crate) attributes: Vec<Attribute>,
    pub(crate) type_indices: Vec<usize>,
}

pub(crate) fn parse_params(
    source: &str,
    tokens: &[Token],
    open: usize,
    close: usize,
) -> Result<(Vec<Param>, bool)> {
    let mut params = Vec::new();
    let mut has_void_only = false;
    if open + 1 == close {
        return Ok((params, has_void_only));
    }
    let mut groups: Vec<Vec<usize>> = Vec::new();
    let mut current = Vec::new();
    let mut paren = 0i32;
    let mut bracket = 0i32;
    let mut brace = 0i32;
    let mut angle = 0i32;
    for (index, token) in tokens.iter().enumerate().take(close).skip(open + 1) {
        let text = token.text(source);
        match text {
            "(" => paren += 1,
            ")" => paren -= 1,
            "[" => bracket += 1,
            "]" => bracket -= 1,
            "{" => brace += 1,
            "}" => brace -= 1,
            "<" => angle += 1,
            ">" if angle > 0 => angle -= 1,
            "," if paren == 0 && bracket == 0 && brace == 0 && angle == 0 => {
                groups.push(std::mem::take(&mut current));
                continue;
            }
            _ => {}
        }
        current.push(index);
    }
    groups.push(current);
    for group in groups {
        if group.is_empty() {
            continue;
        }
        let (attributes, remaining) = split_attributes(source, tokens, &group)?;
        if remaining.len() == 1
            && tokens[remaining[0]].kind == TokenKind::Ident
            && tokens[remaining[0]].text(source) == "void"
        {
            has_void_only = true;
            continue;
        }
        let Some(&name_index) = remaining.iter().rev().find(|token_index| {
            let token = tokens[**token_index];
            token.kind == TokenKind::Ident && !is_qualifier(token.text(source))
        }) else {
            continue;
        };
        let name = tokens[name_index].text(source).to_owned();
        let type_indices: Vec<usize> = remaining
            .into_iter()
            .filter(|index| *index != name_index)
            .collect();
        params.push(Param {
            name,
            attributes,
            type_indices,
        });
    }
    Ok((params, has_void_only))
}

pub(crate) struct FoundFunction {
    pub(crate) param_close: usize,
    pub(crate) body_open: usize,
    pub(crate) body_close: usize,
    pub(crate) params: Vec<Param>,
    pub(crate) has_void_only: bool,
    pub(crate) qualifier: TraceStage,
    pub(crate) return_indices: Vec<usize>,
}

fn stage_for_keyword(text: &str) -> Option<TraceStage> {
    match text {
        "vertex" => Some(TraceStage::Vertex),
        "fragment" => Some(TraceStage::Fragment),
        "kernel" => Some(TraceStage::Compute),
        "object" => Some(TraceStage::Object),
        "mesh" => Some(TraceStage::Mesh),
        _ => None,
    }
}

fn stage_matches(function_stage: TraceStage, requested: TraceStage) -> bool {
    function_stage == requested
        || (requested == TraceStage::Tile
            && matches!(function_stage, TraceStage::Compute | TraceStage::Fragment))
}

pub(crate) fn find_function(
    source: &str,
    tokens: &[Token],
    function: &str,
    stage: TraceStage,
) -> Result<FoundFunction> {
    let mut index = 0usize;
    let mut wrong_stage = None;
    while index < tokens.len() {
        let token = tokens[index];
        if token.kind == TokenKind::Ident
            && matches!(token.text(source), "struct" | "class" | "union" | "enum")
        {
            let mut cursor = index + 1;
            while cursor < tokens.len() {
                match tokens[cursor].text(source) {
                    "{" => {
                        if let Some(close) = find_matching(source, tokens, cursor, "{", "}") {
                            cursor = close + 1;
                        }
                        break;
                    }
                    ";" => {
                        cursor += 1;
                        break;
                    }
                    _ => cursor += 1,
                }
            }
            index = cursor;
            continue;
        }
        if token.text(source) == "{"
            && let Some(close) = find_matching(source, tokens, index, "{", "}")
        {
            index = close + 1;
            continue;
        }
        let mut detected: Option<TraceStage> = None;
        if token.kind == TokenKind::Ident {
            detected = stage_for_keyword(token.text(source));
        }
        let mut after = index;
        if let Some((attributes, next)) = try_attribute(source, tokens, index) {
            for attribute in attributes {
                if let Some(stage) = stage_for_keyword(&attribute.name) {
                    detected = Some(stage);
                }
            }
            after = next;
        } else if detected.is_some() {
            after = index + 1;
        }
        if detected.is_none() {
            index = after.max(index + 1);
            continue;
        }
        let Some(function_stage) = detected else {
            index = after + 1;
            continue;
        };
        let mut cursor = after;
        let mut param_open = None;
        while cursor < tokens.len() {
            let text = tokens[cursor].text(source);
            if text == "(" {
                param_open = Some(cursor);
                break;
            }
            if text == ";" || text == "{" || text == "}" {
                break;
            }
            cursor += 1;
        }
        let Some(param_open) = param_open else {
            index = after;
            continue;
        };
        let Some(name_index) = param_open.checked_sub(1) else {
            index = param_open + 1;
            continue;
        };
        if tokens[name_index].kind != TokenKind::Ident {
            index = param_open + 1;
            continue;
        }
        let name = tokens[name_index].text(source);
        let Some(param_close) = find_matching(source, tokens, param_open, "(", ")") else {
            return Err(Error::MslMalformed("unterminated parameter list"));
        };
        let mut tail = param_close + 1;
        let mut body_open = None;
        let mut is_prototype = false;
        while tail < tokens.len() {
            if let Some((_, next)) = try_attribute(source, tokens, tail) {
                tail = next;
                continue;
            }
            let text = tokens[tail].text(source);
            if text == "{" {
                body_open = Some(tail);
                break;
            }
            if text == ";" {
                is_prototype = true;
                break;
            }
            if text == "(" {
                let close = find_matching(source, tokens, tail, "(", ")")
                    .ok_or(Error::MslMalformed("unterminated declaration attribute"))?;
                tail = close + 1;
                continue;
            }
            if text == "}" {
                break;
            }
            tail += 1;
        }
        let Some(body_open) = body_open else {
            index = if is_prototype {
                tail + 1
            } else {
                param_close + 1
            };
            continue;
        };
        let body_close = find_matching(source, tokens, body_open, "{", "}")
            .ok_or(Error::MslMalformed("unterminated function body"))?;
        if name == function {
            if !stage_matches(function_stage, stage) {
                wrong_stage = Some(function_stage);
                index = body_close + 1;
                continue;
            }
            let (params, has_void_only) = parse_params(source, tokens, param_open, param_close)?;
            return Ok(FoundFunction {
                param_close,
                body_open,
                body_close,
                params,
                has_void_only,
                qualifier: function_stage,
                return_indices: (after..name_index).collect(),
            });
        }
        index = body_close + 1;
    }
    if let Some(actual) = wrong_stage {
        return Err(Error::MslUnsupported(format!(
            "function {function} is a {} shader, not {}",
            actual.name(),
            stage.name()
        )));
    }
    Err(Error::MslUnsupported(format!(
        "shader source has no {} entry function {function}",
        stage.name()
    )))
}

pub(crate) fn choose_buffer_index(used: &BTreeSet<u32>) -> Result<u32> {
    (0..=MAX_BUFFER_INDEX)
        .find(|candidate| !used.contains(candidate))
        .ok_or_else(|| {
            Error::MslUnsupported(
                "no free buffer binding index for Metal shader instrumentation".to_owned(),
            )
        })
}

pub(crate) fn param_has<'a>(param: &'a Param, name: &str) -> Option<&'a Attribute> {
    param
        .attributes
        .iter()
        .find(|attribute| attribute.name == name)
}

pub(crate) fn param_expression(param: &Param) -> String {
    param.name.clone()
}

pub(crate) fn fragment_position(
    source: &str,
    tokens: &[Token],
    params: &[Param],
    structs: &BTreeMap<String, StructDef>,
) -> Option<String> {
    for param in params {
        if param_has(param, "position").is_some() {
            return Some(param.name.clone());
        }
        if param_has(param, "stage_in").is_some() {
            let type_name = param
                .type_indices
                .iter()
                .rev()
                .filter_map(|index| {
                    let token = tokens[*index];
                    (token.kind == TokenKind::Ident && !is_qualifier(token.text(source)))
                        .then(|| token.text(source))
                })
                .find(|name| *name != "metal");
            if let Some(type_name) = type_name
                && let Some(definition) = structs.get(type_name)
                && let Some(field) = definition.fields.iter().find(|entry| {
                    entry
                        .attributes
                        .iter()
                        .any(|attribute| attribute.name == "position")
                })
            {
                return Some(format!("{}.{}", param.name, field.name));
            }
        }
    }
    None
}

pub(crate) fn parse_builtin_components(source: &str, tokens: &[Token], param: &Param) -> u32 {
    let mut components = 3;
    for index in param.type_indices.iter().rev() {
        let token = tokens[*index];
        if token.kind != TokenKind::Ident {
            continue;
        }
        let text = token.text(source);
        if let Some(value) = scalar_and_components(text) {
            components = value.components;
            break;
        }
        if let Some(last) = text.chars().next_back()
            && let Some(digit) = last.to_digit(10)
            && (1..=4).contains(&digit)
        {
            components = digit;
            break;
        }
        components = 1;
        break;
    }
    components
}

fn float_literal(value: f32) -> String {
    format!("{value:?}f")
}

#[derive(Clone, Debug)]
struct PendingPoint {
    offset: usize,
    point_index: u32,
    variable_type: ValueType,
    variable: String,
    prelude: Option<String>,
    prelude_offset: Option<usize>,
}

#[derive(Clone, Copy, Debug)]
struct PendingBarrier {
    offset: usize,
    kind: BarrierKind,
    execution_scope: Option<u32>,
    memory_scope: Option<u32>,
    semantics: u32,
}

#[derive(Clone, Debug)]
enum SharedType {
    Value(ValueType),
    Struct(String),
}

#[derive(Clone, Copy, Debug)]
struct SharedTarget {
    value: Option<ValueType>,
    end: usize,
}

#[derive(Clone, Copy, Debug)]
struct WorkgroupEmit<'a> {
    counter_word: u32,
    invocation: &'a str,
}

#[derive(Clone)]
enum ReturnShape {
    None,
    Scalar(ValueType),
    Struct(Vec<ReturnField>),
}

#[derive(Clone)]
struct ReturnField {
    name: String,
    value: ValueType,
}

fn field_value_type(field: &StructField) -> Option<ValueType> {
    if !field.valid
        || field.array.is_some()
        || field
            .type_tokens
            .iter()
            .any(|token| matches!(token.as_str(), "*" | "&" | "&&" | ","))
    {
        return None;
    }
    let last = field.type_tokens.last()?;
    if field.type_tokens.iter().any(|token| token == "unsigned") {
        return match last.as_str() {
            "int" => Some(ValueType {
                scalar: SourceScalar::UnsignedInt,
                components: 1,
            }),
            "long" => Some(ValueType {
                scalar: SourceScalar::Ulong,
                components: 1,
            }),
            _ => None,
        };
    }
    scalar_and_components(last)
}

fn return_shape(
    source: &str,
    tokens: &[Token],
    found: &FoundFunction,
    structs: &BTreeMap<String, StructDef>,
) -> ReturnShape {
    let (Some(&first), Some(&last)) = (found.return_indices.first(), found.return_indices.last())
    else {
        return ReturnShape::None;
    };
    if let Some((value, _)) = parse_type(source, tokens, first, last + 1) {
        return ReturnShape::Scalar(value);
    }
    let Some(name) = found.return_indices.iter().rev().find_map(|index| {
        let token = tokens[*index];
        (token.kind == TokenKind::Ident
            && !is_qualifier(token.text(source))
            && !matches!(
                token.text(source),
                "vertex" | "fragment" | "kernel" | "object" | "mesh"
            ))
        .then(|| token.text(source))
    }) else {
        return ReturnShape::None;
    };
    let Some(definition) = structs.get(name) else {
        return ReturnShape::None;
    };
    let fields: Vec<ReturnField> = definition
        .fields
        .iter()
        .filter_map(|field| {
            field_value_type(field).map(|value| ReturnField {
                name: field.name.clone(),
                value,
            })
        })
        .collect();
    if fields.is_empty() {
        ReturnShape::None
    } else {
        ReturnShape::Struct(fields)
    }
}

struct Instrumenter<'a> {
    source: &'a str,
    tokens: &'a [Token],
    line_index: &'a crate::debug::LineIndex,
    current_instruction: String,
    current_offset: usize,
    current_statement: usize,
    return_shape: ReturnShape,
    scopes: Vec<BTreeMap<String, Option<ValueType>>>,
    shared: BTreeMap<String, SharedType>,
    structs: &'a BTreeMap<String, StructDef>,
    workgroup: bool,
    exclude_shared: bool,
    points: Vec<TracePoint>,
    pending: Vec<PendingPoint>,
    pending_barriers: Vec<PendingBarrier>,
    latest_points: BTreeMap<String, u32>,
}

impl<'a> Instrumenter<'a> {
    fn text(&self, index: usize) -> &'a str {
        self.tokens[index].text(self.source)
    }

    fn lookup(&self, name: &str) -> Option<Option<ValueType>> {
        for scope in self.scopes.iter().rev() {
            if let Some(value) = scope.get(name) {
                return Some(*value);
            }
        }
        None
    }

    fn insert_symbol(&mut self, name: String, value: Option<ValueType>) {
        if let Some(scope) = self.scopes.last_mut() {
            scope.insert(name, value);
        }
    }

    fn add_point_with(
        &mut self,
        name: &str,
        value: ValueType,
        memory: TraceMemory,
        access: TraceAccess,
        subgroup: Option<SubgroupOperation>,
    ) {
        self.push_point_with(
            name.to_owned(),
            value,
            self.current_offset,
            None,
            self.current_instruction.clone(),
            self.current_statement,
            memory,
            access,
            subgroup,
        );
    }

    fn push_point(
        &mut self,
        variable: String,
        variable_type: ValueType,
        offset: usize,
        prelude: Option<String>,
        instruction: String,
        location: usize,
    ) {
        self.push_point_with(
            variable,
            variable_type,
            offset,
            prelude,
            instruction,
            location,
            TraceMemory::Register,
            TraceAccess::Value,
            None,
        );
    }

    fn push_point_with(
        &mut self,
        variable: String,
        variable_type: ValueType,
        offset: usize,
        prelude: Option<String>,
        instruction: String,
        location: usize,
        memory: TraceMemory,
        access: TraceAccess,
        subgroup: Option<SubgroupOperation>,
    ) {
        let point_index = self.points.len() as u32;
        if !variable.starts_with("__godray_trace") {
            self.latest_points.insert(variable.clone(), point_index);
        }
        self.points.push(TracePoint {
            result_id: point_index,
            instruction,
            kind: variable_type.kind(),
            components: variable_type.components,
            memory,
            access,
            role: TraceRole::Value,
            subgroup,
            source: Some(self.line_index.locate(location)),
        });
        self.pending.push(PendingPoint {
            offset,
            point_index,
            variable_type,
            variable,
            prelude,
            prelude_offset: None,
        });
    }

    fn statement_metadata(
        &mut self,
        indices: &[usize],
        trace_insert: bool,
    ) -> (TraceMemory, TraceAccess, Option<SubgroupOperation>) {
        let mut shared = false;
        let mut atomic = false;
        if !self.exclude_shared {
            for &index in indices {
                let text = self.text(index);
                if self.tokens[index].kind != TokenKind::Ident {
                    continue;
                }
                if self.shared.contains_key(text) {
                    shared = true;
                }
                if text.starts_with("atomic_") {
                    atomic = true;
                }
            }
        }
        let subgroup = if trace_insert {
            self.subgroup_metadata(indices)
        } else {
            None
        };
        if shared {
            (
                TraceMemory::Workgroup,
                if atomic {
                    TraceAccess::Atomic
                } else {
                    TraceAccess::Read
                },
                subgroup,
            )
        } else {
            (TraceMemory::Register, TraceAccess::Value, subgroup)
        }
    }

    fn subgroup_metadata(&mut self, indices: &[usize]) -> Option<SubgroupOperation> {
        let position = indices.iter().position(|index| {
            self.tokens[*index].kind == TokenKind::Ident
                && simd_subgroup_op(self.text(*index)).is_some()
        })?;
        let name = self.text(indices[position]).to_owned();
        let op = simd_subgroup_op(&name)?;
        let broadcast_first = name == "simd_broadcast_first";
        if indices
            .get(position + 1)
            .is_none_or(|index| self.text(*index) != "(")
        {
            return Some(SubgroupOperation {
                op,
                source: None,
                lane: broadcast_first.then_some(0),
                lane_source: None,
            });
        }
        let args = self.call_arguments(indices, position + 1);
        let source = args.first().and_then(|arg| {
            if let Some(point) = self.source_point(arg) {
                Some(point)
            } else if broadcast_first {
                None
            } else {
                self.synthetic_argument_point(arg, "simdgroup source")
            }
        });
        let mut lane = None;
        let mut lane_source = None;
        if matches!(op, SubgroupOp::Broadcast | SubgroupOp::Shuffle) {
            if broadcast_first {
                lane = Some(0);
            } else if let Some(arg) = args.get(1) {
                if let Some(value) = self.lane_literal(arg) {
                    lane = Some(value);
                } else if let Some(point) = self.source_point(arg) {
                    lane_source = Some(point);
                } else {
                    lane_source = self.synthetic_argument_point(arg, "simdgroup lane");
                }
            }
        }
        Some(SubgroupOperation {
            op,
            source,
            lane,
            lane_source,
        })
    }

    fn synthetic_argument_point(&mut self, arg: &[usize], label: &str) -> Option<u32> {
        let value_type = self.infer_argument_type(arg)?;
        let expression = self.argument_expression(arg)?;
        let point = self.points.len() as u32;
        let variable = format!("__godray_trace_arg{point}");
        let prelude = format!("auto {variable} = ({expression});");
        self.points.push(TracePoint {
            result_id: point,
            instruction: format!("{label} {expression}"),
            kind: value_type.kind(),
            components: value_type.components,
            memory: TraceMemory::Register,
            access: TraceAccess::Value,
            role: TraceRole::Value,
            subgroup: None,
            source: Some(self.line_index.locate(self.current_statement)),
        });
        self.pending.push(PendingPoint {
            offset: self.current_offset,
            point_index: point,
            variable_type: value_type,
            variable,
            prelude: Some(prelude),
            prelude_offset: Some(self.current_statement),
        });
        Some(point)
    }

    fn infer_argument_type(&self, arg: &[usize]) -> Option<ValueType> {
        if let [index] = arg {
            let token = self.tokens[*index];
            if token.kind == TokenKind::Number {
                return number_literal_type(self.text(*index));
            }
            if token.kind == TokenKind::Ident {
                let name = self.text(*index);
                if let Some(value) = self.lookup(name).flatten() {
                    return Some(value);
                }
                if let Some(value) = self.shared.get(name) {
                    return match value {
                        SharedType::Value(value) => Some(*value),
                        SharedType::Struct(_) => None,
                    };
                }
            }
            return None;
        }
        let texts: Vec<&str> = arg.iter().map(|index| self.text(*index)).collect();
        match texts.as_slice() {
            ["thread_index_in_simdgroup", "(", ")"] => Some(ValueType {
                scalar: SourceScalar::UnsignedInt,
                components: 1,
            }),
            ["threads_per_simdgroup", "(", ")"] | ["simdgroups_per_threadgroup", "(", ")"] => {
                Some(ValueType {
                    scalar: SourceScalar::UnsignedInt,
                    components: 1,
                })
            }
            _ => None,
        }
    }

    fn argument_expression(&self, arg: &[usize]) -> Option<String> {
        let first = *arg.first()?;
        let last = *arg.last()?;
        let text = self.source[self.tokens[first].start..self.tokens[last].end].trim();
        (!text.is_empty()).then(|| text.to_owned())
    }

    fn call_arguments<'b>(&self, indices: &'b [usize], open: usize) -> Vec<&'b [usize]> {
        let mut args = Vec::new();
        let mut depth = 0i32;
        let mut start = open + 1;
        let mut cursor = open;
        while cursor < indices.len() {
            match self.text(indices[cursor]) {
                "(" => depth += 1,
                ")" => {
                    depth -= 1;
                    if depth == 0 {
                        if start < cursor {
                            args.push(&indices[start..cursor]);
                        }
                        break;
                    }
                }
                "," if depth == 1 => {
                    args.push(&indices[start..cursor]);
                    start = cursor + 1;
                }
                _ => {}
            }
            cursor += 1;
        }
        args
    }

    fn source_point(&self, arg: &[usize]) -> Option<u32> {
        let [index] = arg else {
            return None;
        };
        if self.tokens[*index].kind != TokenKind::Ident {
            return None;
        }
        self.latest_points.get(self.text(*index)).copied()
    }

    fn lane_literal(&self, arg: &[usize]) -> Option<u32> {
        let [index] = arg else {
            return None;
        };
        if self.tokens[*index].kind != TokenKind::Number {
            return None;
        }
        let text = self.text(*index).trim_end_matches(['u', 'U', 'l', 'L']);
        if let Some(hex) = text.strip_prefix("0x").or_else(|| text.strip_prefix("0X")) {
            u32::from_str_radix(hex, 16).ok()
        } else {
            text.parse::<u32>().ok()
        }
    }

    fn parse_block(&mut self, start: usize, end: usize) -> Result<()> {
        self.scopes.push(BTreeMap::new());
        self.parse_range(start, end)?;
        self.scopes.pop();
        Ok(())
    }

    fn parse_range(&mut self, start: usize, end: usize) -> Result<()> {
        let mut index = start;
        while index < end {
            let text = self.text(index);
            if text == "case" || text == "default" {
                let mut cursor = index + 1;
                while cursor < end && self.text(cursor) != ":" {
                    cursor += 1;
                }
                index = (cursor + 1).min(end);
                continue;
            }
            if self.tokens[index].kind == TokenKind::Ident
                && index + 1 < end
                && self.text(index + 1) == ":"
            {
                index += 2;
                continue;
            }
            let next = self.parse_statement(index, end, true)?;
            if next <= index {
                return Err(Error::MslMalformed("statement parser did not advance"));
            }
            index = next;
        }
        Ok(())
    }

    fn parse_statement(&mut self, start: usize, end: usize, trace_insert: bool) -> Result<usize> {
        if start >= end {
            return Ok(end);
        }
        let text = self.text(start);
        if text == "{" {
            let close = find_matching(self.source, self.tokens, start, "{", "}")
                .ok_or(Error::MslMalformed("unterminated block"))?;
            if close > end {
                return Err(Error::MslMalformed("block extends past its parent"));
            }
            self.parse_block(start + 1, close)?;
            return Ok(close + 1);
        }
        if text == ";" {
            return Ok(start + 1);
        }
        if text == "if" {
            let open = start + 1;
            if open >= end || self.text(open) != "(" {
                return Err(Error::MslMalformed("if statement misses its condition"));
            }
            let close = find_matching(self.source, self.tokens, open, "(", ")")
                .ok_or(Error::MslMalformed("unterminated if condition"))?;
            let mut next = self.parse_substatement(close + 1, end)?;
            if next < end && self.text(next) == "else" {
                next = self.parse_substatement(next + 1, end)?;
            }
            return Ok(next);
        }
        if text == "while" || text == "switch" {
            let open = start + 1;
            if open >= end || self.text(open) != "(" {
                return Err(Error::MslMalformed(
                    "control statement misses its condition",
                ));
            }
            let close = find_matching(self.source, self.tokens, open, "(", ")")
                .ok_or(Error::MslMalformed("unterminated control condition"))?;
            return self.parse_substatement(close + 1, end);
        }
        if text == "for" {
            let open = start + 1;
            if open >= end || self.text(open) != "(" {
                return Err(Error::MslMalformed("for statement misses its header"));
            }
            let close = find_matching(self.source, self.tokens, open, "(", ")")
                .ok_or(Error::MslMalformed("unterminated for header"))?;
            self.scopes.push(BTreeMap::new());
            let header_end = self.find_top_level_semicolon(open + 1, close);
            if let Some(first_semicolon) = header_end {
                let init: Vec<usize> = (open + 1..first_semicolon).collect();
                if !init.is_empty() {
                    let _ = self.analyze_declaration(&init, false)?;
                }
            }
            let next = self.parse_substatement(close + 1, end);
            self.scopes.pop();
            return next;
        }
        if text == "do" {
            let mut next = self.parse_substatement(start + 1, end)?;
            if next >= end || self.text(next) != "while" {
                return Err(Error::MslMalformed("do statement misses while"));
            }
            next += 1;
            if next >= end || self.text(next) != "(" {
                return Err(Error::MslMalformed("do statement misses condition"));
            }
            let close = find_matching(self.source, self.tokens, next, "(", ")")
                .ok_or(Error::MslMalformed("unterminated do condition"))?;
            let mut cursor = close + 1;
            if cursor < end && self.text(cursor) == ";" {
                cursor += 1;
            }
            return Ok(cursor);
        }
        if text == "return" {
            let semicolon = statement_end(self.source, self.tokens, start, end)?;
            if trace_insert {
                self.analyze_return(start, semicolon);
            }
            return Ok(semicolon + 1);
        }
        let semicolon = statement_end(self.source, self.tokens, start, end)?;
        let indices: Vec<usize> = (start..semicolon).collect();
        self.analyze_statement(&indices, semicolon, trace_insert)?;
        Ok(semicolon + 1)
    }

    fn find_top_level_semicolon(&self, start: usize, end: usize) -> Option<usize> {
        let mut paren = 0i32;
        let mut bracket = 0i32;
        let mut brace = 0i32;
        let mut angle = 0i32;
        for index in start..end {
            match self.text(index) {
                "(" => paren += 1,
                ")" => paren -= 1,
                "[" => bracket += 1,
                "]" => bracket -= 1,
                "{" => brace += 1,
                "}" => brace -= 1,
                "<" => angle += 1,
                ">" if angle > 0 => angle -= 1,
                ";" if paren == 0 && bracket == 0 && brace == 0 && angle == 0 => {
                    return Some(index);
                }
                _ => {}
            }
        }
        None
    }

    fn parse_substatement(&mut self, start: usize, end: usize) -> Result<usize> {
        if start >= end {
            return Ok(end);
        }
        if self.text(start) == "{" {
            return self.parse_statement(start, end, false);
        }
        self.scopes.push(BTreeMap::new());
        let next = self.parse_statement(start, end, false);
        self.scopes.pop();
        next
    }

    fn analyze_return(&mut self, start: usize, semicolon: usize) {
        if semicolon <= start + 1 {
            return;
        }
        let expression = self.source[self.tokens[start + 1].start..self.tokens[semicolon].start]
            .trim()
            .to_owned();
        if expression.is_empty() {
            return;
        }
        let instruction = normalize_statement(
            self.source,
            self.tokens[start].start,
            self.tokens[semicolon].end,
        );
        let offset = self.tokens[start].start;
        match self.return_shape.clone() {
            ReturnShape::None => {}
            ReturnShape::Scalar(value) => {
                let point = self.points.len() as u32;
                let variable = format!("__godray_trace_return{point}");
                let prelude = format!("auto {variable} = ({expression});");
                self.push_point(variable, value, offset, Some(prelude), instruction, offset);
            }
            ReturnShape::Struct(fields) => {
                let point = self.points.len() as u32;
                let temp = format!("__godray_trace_return{point}");
                let mut first = true;
                for field in fields {
                    let prelude = if first {
                        first = false;
                        Some(format!("auto {temp} = ({expression});"))
                    } else {
                        None
                    };
                    self.push_point(
                        format!("{temp}.{}", field.name),
                        field.value,
                        offset,
                        prelude,
                        instruction.clone(),
                        offset,
                    );
                }
            }
        }
    }

    fn analyze_statement(
        &mut self,
        indices: &[usize],
        semicolon: usize,
        trace_insert: bool,
    ) -> Result<()> {
        if indices.is_empty() {
            return Ok(());
        }
        self.current_instruction = normalize_statement(
            self.source,
            self.tokens[indices[0]].start,
            self.tokens[semicolon].end,
        );
        self.current_offset = self.tokens[semicolon].end;
        self.current_statement = self.tokens[indices[0]].start;
        self.exclude_shared = false;
        let barrier_position = if self.workgroup {
            indices.iter().take(8).position(|&index| {
                self.tokens[index].kind == TokenKind::Ident
                    && matches!(
                        self.text(index),
                        "threadgroup_barrier" | "simdgroup_barrier"
                    )
            })
        } else {
            None
        };
        if let Some(position) = barrier_position {
            let name = self.text(indices[position]).to_owned();
            let args = self.call_arguments(indices, position + 1);
            let (execution_scope, memory_scope, semantics) = self.barrier_signature(&name, &args);
            self.pending_barriers.push(PendingBarrier {
                offset: self.current_offset,
                kind: BarrierKind::Control,
                execution_scope,
                memory_scope,
                semantics,
            });
            return Ok(());
        }
        if trace_insert && self.atomic_shared_access(indices) {
            self.exclude_shared = true;
        }
        if self.shared_write(indices, semicolon) {
            return Ok(());
        }
        let declaration = self.analyze_declaration(indices, trace_insert)?;
        if declaration {
            return Ok(());
        }
        if let Some((name, value)) = self.analyze_assignment(indices)
            && trace_insert
        {
            let (memory, access, subgroup) = if self.workgroup {
                self.statement_metadata(indices, true)
            } else {
                (TraceMemory::Register, TraceAccess::Value, None)
            };
            self.add_point_with(&name, value, memory, access, subgroup);
        }
        Ok(())
    }

    fn barrier_signature(&self, name: &str, args: &[&[usize]]) -> (Option<u32>, Option<u32>, u32) {
        let simdgroup = name == "simdgroup_barrier";
        let mut flags = 0u32;
        let mut order = None;
        let mut scope = None;
        for arg in args {
            let texts: Vec<&str> = arg.iter().map(|index| self.text(*index)).collect();
            if arg.len() == 1 {
                let index = arg[0];
                if self.tokens[index].kind == TokenKind::Number
                    && let Some(value) = parse_u32_literal(self.text(index))
                {
                    flags = value;
                }
            }
            for text in &texts {
                if let Some(bits) = memory_flag_bits(text) {
                    flags |= bits;
                }
                if let Some(value) = memory_order_name(text) {
                    order = Some(value);
                }
                if let Some(value) = thread_scope_name(text) {
                    scope = Some(value);
                }
            }
        }
        let execution = if simdgroup { 4 } else { 1 };
        let scope = scope.unwrap_or(execution);
        let order = order.unwrap_or(5);
        (Some(execution), Some(scope), flags | (order << 8))
    }

    fn parse_shared_target(&self, indices: &[usize], start: usize) -> Option<SharedTarget> {
        let base = *indices.get(start)?;
        if self.tokens[base].kind != TokenKind::Ident {
            return None;
        }
        let mut current = self.shared.get(self.text(base))?.clone();
        let mut cursor = start + 1;
        while let Some(&index) = indices.get(cursor) {
            match self.text(index) {
                "[" => {
                    let mut depth = 0i32;
                    let mut close = None;
                    for (position, &nested) in indices.iter().enumerate().skip(cursor) {
                        match self.text(nested) {
                            "[" => depth += 1,
                            "]" => {
                                depth -= 1;
                                if depth == 0 {
                                    close = Some(position);
                                    break;
                                }
                            }
                            _ => {}
                        }
                    }
                    cursor = close? + 1;
                }
                "." => {
                    let member_index = *indices.get(cursor + 1)?;
                    if self.tokens[member_index].kind != TokenKind::Ident {
                        return None;
                    }
                    let member = self.text(member_index);
                    match &current {
                        SharedType::Value(value)
                            if !member.is_empty()
                                && member.len() as u32 <= value.components
                                && member.chars().all(|ch| {
                                    matches!(ch, 'x' | 'y' | 'z' | 'w' | 'r' | 'g' | 'b' | 'a')
                                }) =>
                        {
                            current = SharedType::Value(ValueType {
                                scalar: value.scalar,
                                components: member.len() as u32,
                            });
                        }
                        SharedType::Struct(name) => {
                            let field = self
                                .structs
                                .get(name)?
                                .fields
                                .iter()
                                .find(|field| field.name == member)?;
                            current = SharedType::Value(field_value_type(field)?);
                        }
                        _ => return None,
                    }
                    cursor += 2;
                }
                _ => break,
            }
        }
        let value = match current {
            SharedType::Value(value) => Some(value),
            SharedType::Struct(_) => None,
        };
        Some(SharedTarget { value, end: cursor })
    }

    fn atomic_shared_access(&mut self, indices: &[usize]) -> bool {
        let Some(atomic_position) = indices.iter().position(|&index| {
            self.tokens[index].kind == TokenKind::Ident && self.text(index).starts_with("atomic_")
        }) else {
            return false;
        };
        let Some(open) = (atomic_position + 1..indices.len())
            .find(|&position| self.text(indices[position]) == "(")
        else {
            return false;
        };
        let args = self.call_arguments(indices, open);
        for arg in args {
            let Some(shared_position) = arg.iter().position(|&index| {
                self.tokens[index].kind == TokenKind::Ident
                    && self.shared.contains_key(self.text(index))
            }) else {
                continue;
            };
            let Some(target) = self.parse_shared_target(arg, shared_position) else {
                continue;
            };
            let Some(value) = target.value else {
                continue;
            };
            let Some(end_index) = arg.get(target.end - 1) else {
                continue;
            };
            let expression = self.source
                [self.tokens[arg[shared_position]].start..self.tokens[*end_index].end]
                .trim()
                .to_owned();
            if expression.is_empty() {
                continue;
            }
            let point = self.points.len() as u32;
            let variable = format!("__godray_trace_atomic{point}");
            let prelude = format!("auto {variable} = ({expression});");
            self.push_point_with(
                variable,
                value,
                self.current_offset,
                Some(prelude),
                self.current_instruction.clone(),
                self.current_statement,
                TraceMemory::Workgroup,
                TraceAccess::Atomic,
                None,
            );
            return true;
        }
        false
    }

    fn shared_write(&mut self, indices: &[usize], semicolon: usize) -> bool {
        if !self.workgroup || indices.len() < 2 {
            return false;
        }
        let prefix = self.tokens[indices[0]].kind == TokenKind::Ident
            && matches!(self.text(indices[0]), "++" | "--");
        let start = usize::from(prefix);
        let Some(target) = self.parse_shared_target(indices, start) else {
            return false;
        };
        let cursor = target.end;
        let operator = if prefix {
            if cursor != indices.len() {
                return false;
            }
            self.text(indices[0]).to_owned()
        } else {
            let Some(&operator_index) = indices.get(cursor) else {
                return false;
            };
            let operator = self.text(operator_index).to_owned();
            match operator.as_str() {
                "=" => {
                    if cursor + 1 >= indices.len() {
                        return false;
                    }
                }
                "+=" | "-=" | "*=" | "/=" | "%=" | "&=" | "|=" | "^=" | "<<=" | ">>=" => {
                    if cursor + 1 >= indices.len() {
                        return false;
                    }
                }
                "++" | "--" => {
                    if cursor + 1 != indices.len() {
                        return false;
                    }
                }
                _ => return false,
            }
            operator
        };
        let Some(written) = target.value else {
            return true;
        };
        if !matches!(
            operator.as_str(),
            "=" | "+="
                | "-="
                | "*="
                | "/="
                | "%="
                | "&="
                | "|="
                | "^="
                | "<<="
                | ">>="
                | "++"
                | "--"
        ) {
            return false;
        }
        let Some(last_index) = indices.get(cursor.saturating_sub(1)) else {
            return false;
        };
        let expression = self.source
            [self.tokens[indices[start]].start..self.tokens[*last_index].end]
            .trim()
            .to_owned();
        if expression.is_empty() || semicolon == 0 {
            return false;
        }
        let point = self.points.len() as u32;
        let variable = format!("__godray_trace_shared{point}");
        let prelude = format!("auto {variable} = ({expression});");
        self.push_point_with(
            variable,
            written,
            self.current_offset,
            Some(prelude),
            self.current_instruction.clone(),
            self.current_statement,
            TraceMemory::Workgroup,
            TraceAccess::Write,
            None,
        );
        true
    }

    fn analyze_assignment(&self, indices: &[usize]) -> Option<(String, ValueType)> {
        let texts: Vec<&str> = indices.iter().map(|index| self.text(*index)).collect();
        if texts.len() >= 2
            && matches!(texts[0], "++" | "--")
            && self.tokens[indices[1]].kind == TokenKind::Ident
        {
            let name = texts[1];
            if let Some(Some(value)) = self.lookup(name) {
                return Some((name.to_owned(), value));
            }
        }
        if texts.len() == 2
            && matches!(texts[1], "++" | "--")
            && self.tokens[indices[0]].kind == TokenKind::Ident
        {
            let name = texts[0];
            if let Some(Some(value)) = self.lookup(name) {
                return Some((name.to_owned(), value));
            }
        }
        if self.tokens[indices[0]].kind != TokenKind::Ident {
            return None;
        }
        let name = texts[0];
        let Some(Some(value)) = self.lookup(name) else {
            return None;
        };
        if indices.len() < 3 {
            return None;
        }
        let direct = matches!(
            texts[1],
            "=" | "+=" | "-=" | "*=" | "/=" | "%=" | "&=" | "|=" | "^=" | "<<=" | ">>="
        );
        if direct && indices.len() > 2 {
            return Some((name.to_owned(), value));
        }
        if texts[1] == "."
            && indices.len() >= 5
            && self.tokens[indices[2]].kind == TokenKind::Ident
            && !texts[2].is_empty()
            && (texts[2]
                .chars()
                .all(|ch| matches!(ch, 'x' | 'y' | 'z' | 'w'))
                || texts[2]
                    .chars()
                    .all(|ch| matches!(ch, 'r' | 'g' | 'b' | 'a')))
            && matches!(
                texts[3],
                "=" | "+=" | "-=" | "*=" | "/=" | "%=" | "&=" | "|=" | "^=" | "<<=" | ">>="
            )
        {
            return Some((name.to_owned(), value));
        }
        None
    }

    fn analyze_declaration(&mut self, indices: &[usize], trace_insert: bool) -> Result<bool> {
        let start = indices[0];
        let end = *indices.last().expect("indices are not empty") + 1;
        let threadgroup_declaration = indices.iter().any(|index| {
            self.tokens[*index].kind == TokenKind::Ident && self.text(*index) == "threadgroup"
        });
        let Some((value, mut cursor)) = parse_type(self.source, self.tokens, start, end) else {
            return self.analyze_shared_struct_declaration(indices);
        };
        let mut pointer = false;
        while cursor < end {
            let text = self.text(cursor);
            if matches!(text, "*" | "&" | "&&") {
                pointer = true;
                cursor += 1;
                continue;
            }
            if is_qualifier(text) {
                cursor += 1;
                continue;
            }
            break;
        }
        if cursor >= end || self.tokens[cursor].kind != TokenKind::Ident {
            return Ok(false);
        }
        let mut parsed: Vec<(String, Option<ValueType>)> = Vec::new();
        let mut candidates: Vec<(String, ValueType)> = Vec::new();
        loop {
            if cursor >= end {
                break;
            }
            if self.tokens[cursor].kind != TokenKind::Ident {
                return Ok(false);
            }
            let name = self.text(cursor).to_owned();
            cursor += 1;
            let mut declarator_pointer = pointer;
            let mut is_array = false;
            while cursor < end {
                let text = self.text(cursor);
                if text == "*" || text == "&" || text == "&&" {
                    declarator_pointer = true;
                    cursor += 1;
                    continue;
                }
                if text == "[" {
                    is_array = true;
                    let mut depth = 0i32;
                    while cursor < end {
                        match self.text(cursor) {
                            "[" => depth += 1,
                            "]" => {
                                depth -= 1;
                                cursor += 1;
                                if depth == 0 {
                                    break;
                                }
                                continue;
                            }
                            _ => {}
                        }
                        cursor += 1;
                    }
                    continue;
                }
                break;
            }
            let mut has_init = false;
            if cursor < end {
                let text = self.text(cursor);
                if text == "=" {
                    has_init = true;
                    cursor += 1;
                    let mut paren = 0i32;
                    let mut bracket = 0i32;
                    let mut brace = 0i32;
                    while cursor < end {
                        match self.text(cursor) {
                            "(" => paren += 1,
                            ")" => paren -= 1,
                            "[" => bracket += 1,
                            "]" => bracket -= 1,
                            "{" => brace += 1,
                            "}" => brace -= 1,
                            "," if paren == 0 && bracket == 0 && brace == 0 => break,
                            _ => {}
                        }
                        cursor += 1;
                    }
                } else if text == "{" {
                    has_init = true;
                    let mut depth = 0i32;
                    while cursor < end {
                        match self.text(cursor) {
                            "{" => depth += 1,
                            "}" => {
                                depth -= 1;
                                cursor += 1;
                                if depth == 0 {
                                    break;
                                }
                                continue;
                            }
                            _ => {}
                        }
                        cursor += 1;
                    }
                } else if text == "(" {
                    let mut depth = 0i32;
                    while cursor < end {
                        match self.text(cursor) {
                            "(" => depth += 1,
                            ")" => {
                                depth -= 1;
                                cursor += 1;
                                if depth == 0 {
                                    break;
                                }
                                continue;
                            }
                            _ => {}
                        }
                        cursor += 1;
                    }
                }
            }
            let traceable = !declarator_pointer && !is_array;
            parsed.push((name.clone(), traceable.then_some(value)));
            if has_init && traceable {
                candidates.push((name, value));
            }
            if cursor < end {
                if self.text(cursor) != "," {
                    return Ok(false);
                }
                cursor += 1;
                if cursor >= end || self.tokens[cursor].kind != TokenKind::Ident {
                    return Ok(false);
                }
            }
        }
        let metadata = if self.workgroup && !threadgroup_declaration && trace_insert {
            self.statement_metadata(indices, trace_insert)
        } else {
            (TraceMemory::Register, TraceAccess::Value, None)
        };
        for (name, value) in &parsed {
            self.insert_symbol(name.clone(), *value);
        }
        if threadgroup_declaration {
            for (name, _) in &parsed {
                self.shared.insert(name.clone(), SharedType::Value(value));
            }
        }
        if trace_insert {
            for (name, value) in candidates {
                self.add_point_with(&name, value, metadata.0, metadata.1, metadata.2);
            }
        }
        Ok(true)
    }

    fn analyze_shared_struct_declaration(&mut self, indices: &[usize]) -> Result<bool> {
        let mut cursor = 0usize;
        let mut threadgroup = false;
        while cursor < indices.len() {
            let text = self.text(indices[cursor]);
            if text == "threadgroup" {
                threadgroup = true;
                cursor += 1;
            } else if is_qualifier(text) {
                cursor += 1;
            } else if text == "metal"
                && indices
                    .get(cursor + 1)
                    .is_some_and(|index| self.text(*index) == "::")
            {
                cursor += 2;
            } else {
                break;
            }
        }
        if !threadgroup
            || cursor >= indices.len()
            || self.tokens[indices[cursor]].kind != TokenKind::Ident
        {
            return Ok(false);
        }
        let type_name = self.text(indices[cursor]).to_owned();
        if !self.structs.contains_key(&type_name) {
            return Ok(false);
        }
        cursor += 1;
        let mut declared = false;
        while cursor < indices.len() {
            if self.tokens[indices[cursor]].kind != TokenKind::Ident {
                return Ok(declared);
            }
            let name = self.text(indices[cursor]).to_owned();
            cursor += 1;
            while cursor < indices.len() {
                match self.text(indices[cursor]) {
                    "*" | "&" | "&&" => cursor += 1,
                    "[" => {
                        let mut depth = 0i32;
                        while cursor < indices.len() {
                            match self.text(indices[cursor]) {
                                "[" => depth += 1,
                                "]" => {
                                    depth -= 1;
                                    cursor += 1;
                                    if depth == 0 {
                                        break;
                                    }
                                }
                                _ => cursor += 1,
                            }
                        }
                    }
                    _ => break,
                }
            }
            self.shared
                .insert(name.clone(), SharedType::Struct(type_name.clone()));
            self.insert_symbol(name, None);
            declared = true;
            if cursor >= indices.len() {
                break;
            }
            if self.text(indices[cursor]) != "," {
                break;
            }
            cursor += 1;
        }
        Ok(declared)
    }
}

fn emit_store(out: &mut String, base_index: u32, expression: &str) {
    let _ = writeln!(
        out,
        "  __godray_trace_buffer[__godray_trace_base + {base_index}u] = {expression};"
    );
}

fn emit_point_code(
    out: &mut String,
    point_index: usize,
    variable: &str,
    value_type: ValueType,
    capacity: u32,
    workgroup: Option<WorkgroupEmit<'_>>,
) -> Result<()> {
    let _ = writeln!(out, "{{");
    if let Some(workgroup) = workgroup {
        let _ = writeln!(out, "  if (__godray_trace_match) {{");
        let _ = writeln!(
            out,
            "    device metal::atomic_uint* __godray_trace_counter = reinterpret_cast<device metal::atomic_uint*>(__godray_trace_buffer + {}u);",
            workgroup.counter_word
        );
        let _ = writeln!(
            out,
            "    metal::uint __godray_trace_count = metal::atomic_fetch_add_explicit(__godray_trace_counter, 1u, metal::memory_order_relaxed);"
        );
        let _ = writeln!(
            out,
            "    metal::uint __godray_trace_slot = __godray_trace_count < {}u ? __godray_trace_count : {}u;",
            capacity, capacity
        );
        let _ = writeln!(
            out,
            "    metal::uint __godray_trace_base = __godray_trace_slot * {}u;",
            RECORD_WORDS
        );
        emit_store(out, 0, &format!("{point_index}u"));
        emit_store(out, 1, workgroup.invocation);
    } else {
        let _ = writeln!(
            out,
            "  if (__godray_trace_match && __godray_trace_count <= {capacity}u) {{"
        );
        let _ = writeln!(
            out,
            "    metal::uint __godray_trace_slot = __godray_trace_count < {capacity}u ? __godray_trace_count : {capacity}u;"
        );
        let _ = writeln!(
            out,
            "    metal::uint __godray_trace_base = __godray_trace_slot * {}u;",
            RECORD_WORDS
        );
        emit_store(out, 0, &format!("{point_index}u"));
    }
    let letters = ["x", "y", "z", "w"];
    let mut word = PAYLOAD_WORD;
    for component in 0..value_type.components {
        let expression = if value_type.components == 1 {
            variable.to_owned()
        } else {
            format!("{variable}.{}", letters[component as usize])
        };
        match value_type.scalar {
            SourceScalar::Bool => {
                emit_store(out, word, &format!("(({expression}) ? 1u : 0u)"));
                word += 1;
            }
            SourceScalar::UnsignedInt => {
                emit_store(out, word, &format!("metal::uint({expression})"));
                word += 1;
            }
            SourceScalar::SignedInt => {
                emit_store(
                    out,
                    word,
                    &format!("as_type<metal::uint>(int({expression}))"),
                );
                word += 1;
            }
            SourceScalar::Float | SourceScalar::Half | SourceScalar::BFloat => {
                emit_store(
                    out,
                    word,
                    &format!("as_type<metal::uint>(float({expression}))"),
                );
                word += 1;
            }
            SourceScalar::Long | SourceScalar::Ulong => {
                let temp = format!("__godray_trace_bits_{point_index}_{component}");
                let _ = writeln!(out, "    metal::ulong {temp} = metal::ulong({expression});");
                emit_store(out, word, &format!("metal::uint({temp})"));
                emit_store(out, word + 1, &format!("metal::uint({temp} >> 32u)"));
                word += 2;
            }
        }
    }
    if workgroup.is_none() {
        let _ = writeln!(out, "    __godray_trace_count = __godray_trace_count + 1u;");
    }
    let _ = writeln!(out, "  }}");
    let _ = writeln!(out, "}}");
    Ok(())
}

fn emit_barrier_code(
    out: &mut String,
    barrier: PendingBarrier,
    capacity: u32,
    workgroup: WorkgroupEmit<'_>,
) {
    let _ = writeln!(out, "{{");
    let _ = writeln!(out, "  if (__godray_trace_match) {{");
    let _ = writeln!(
        out,
        "    device metal::atomic_uint* __godray_trace_counter = reinterpret_cast<device metal::atomic_uint*>(__godray_trace_buffer + {}u);",
        workgroup.counter_word
    );
    let _ = writeln!(
        out,
        "    metal::uint __godray_trace_count = metal::atomic_fetch_add_explicit(__godray_trace_counter, 1u, metal::memory_order_relaxed);"
    );
    let _ = writeln!(
        out,
        "    metal::uint __godray_trace_slot = __godray_trace_count < {capacity}u ? __godray_trace_count : {capacity}u;"
    );
    let _ = writeln!(
        out,
        "    metal::uint __godray_trace_base = __godray_trace_slot * {}u;",
        RECORD_WORDS
    );
    emit_store(out, 0, &format!("{}u", BARRIER_TAG));
    emit_store(out, 1, workgroup.invocation);
    emit_store(out, 2, &format!("{}u", barrier.kind.wire()));
    let execution = barrier
        .execution_scope
        .map_or(0, |scope| scope.wrapping_add(1));
    let memory = barrier
        .memory_scope
        .map_or(0, |scope| scope.wrapping_add(1));
    emit_store(out, 3, &format!("{execution}u"));
    emit_store(out, 4, &format!("{memory}u"));
    emit_store(out, 5, &format!("{}u", barrier.semantics));
    let _ = writeln!(out, "  }}");
    let _ = writeln!(out, "}}");
}

fn expect_stage_scope(stage: TraceStage, scope: TraceScope) -> Result<()> {
    let matches_scope = match scope {
        TraceScope::Invocation(invocation) => matches!(
            (stage, invocation),
            (TraceStage::Vertex, Invocation::Vertex { .. })
                | (TraceStage::Fragment, Invocation::Fragment { .. })
                | (TraceStage::Compute, Invocation::Compute { .. })
                | (TraceStage::Object, Invocation::Object { .. })
                | (TraceStage::Mesh, Invocation::Mesh { .. })
                | (TraceStage::Tile, Invocation::Tile { .. })
        ),
        TraceScope::Workgroup { .. } => stage == TraceStage::Compute,
    };
    if matches_scope {
        Ok(())
    } else {
        Err(Error::MslUnsupported(
            "shader trace scope does not match its shader stage".to_owned(),
        ))
    }
}

fn workgroup_guard(
    source: &str,
    tokens: &[Token],
    found: &FoundFunction,
    added_params: &mut Vec<String>,
    target: [u32; 3],
) -> (String, String, String) {
    let (expr, components) = if let Some(param) = found
        .params
        .iter()
        .find(|param| param_has(param, "threadgroup_position_in_grid").is_some())
    {
        (
            param_expression(param),
            parse_builtin_components(source, tokens, param),
        )
    } else {
        let name = "__godray_trace_tgid".to_owned();
        added_params.push(format!(
            "metal::uint3 {name} [[threadgroup_position_in_grid]]"
        ));
        (name, 3)
    };
    let letters = ["x", "y", "z"];
    let mut conditions = Vec::new();
    for (component, value) in target.iter().enumerate() {
        if (component as u32) < components {
            let reference = if components == 1 {
                expr.clone()
            } else {
                format!("({expr}).{}", letters[component])
            };
            conditions.push(format!("metal::uint({reference}) == {value}u"));
        } else if *value != 0 {
            conditions.push("(1u == 0u)".to_owned());
        }
    }
    let invocation = if let Some(param) = found
        .params
        .iter()
        .find(|param| param_has(param, "thread_index_in_threadgroup").is_some())
    {
        param_expression(param)
    } else {
        let name = "__godray_trace_inv".to_owned();
        added_params.push(format!(
            "metal::uint {name} [[thread_index_in_threadgroup]]"
        ));
        name
    };
    let lane = if let Some(param) = found
        .params
        .iter()
        .find(|param| param_has(param, "thread_index_in_simdgroup").is_some())
    {
        param_expression(param)
    } else {
        let name = "__godray_trace_lane".to_owned();
        added_params.push(format!("metal::uint {name} [[thread_index_in_simdgroup]]"));
        name
    };
    (
        format!("({})", conditions.join(" && ")),
        format!("(metal::uint({invocation}) + 1u)"),
        format!("metal::uint({lane})"),
    )
}

fn simd_subgroup_op(name: &str) -> Option<SubgroupOp> {
    if !name.starts_with("simd_") {
        return None;
    }
    Some(match name {
        "simd_sum" => SubgroupOp::Add,
        "simd_product" => SubgroupOp::Mul,
        "simd_min" => SubgroupOp::Min,
        "simd_max" => SubgroupOp::Max,
        "simd_and" => SubgroupOp::BitAnd,
        "simd_or" => SubgroupOp::BitOr,
        "simd_xor" => SubgroupOp::BitXor,
        "simd_broadcast" => SubgroupOp::Broadcast,
        "simd_broadcast_first" => SubgroupOp::Broadcast,
        "simd_shuffle" => SubgroupOp::Shuffle,
        "simd_all" => SubgroupOp::All,
        "simd_any" => SubgroupOp::Any,
        "simd_ballot" => SubgroupOp::Ballot,
        name if name.starts_with("simd_prefix_") => SubgroupOp::Other,
        _ => SubgroupOp::Other,
    })
}

fn number_literal_type(text: &str) -> Option<ValueType> {
    let lower = text.to_ascii_lowercase();
    if lower.starts_with("0x") {
        let scalar = if lower.ends_with('u') {
            SourceScalar::UnsignedInt
        } else if lower.ends_with('l') {
            SourceScalar::Long
        } else {
            SourceScalar::SignedInt
        };
        return Some(ValueType {
            scalar,
            components: 1,
        });
    }
    if lower.contains('.') || lower.contains('e') {
        let scalar = if lower.ends_with('h') {
            SourceScalar::Half
        } else {
            SourceScalar::Float
        };
        return Some(ValueType {
            scalar,
            components: 1,
        });
    }
    let scalar = if lower.ends_with('u') {
        if lower.ends_with("ul") || lower.ends_with("ull") {
            SourceScalar::Ulong
        } else {
            SourceScalar::UnsignedInt
        }
    } else if lower.ends_with("ll") || lower.ends_with('l') {
        SourceScalar::Long
    } else if lower.ends_with('f') {
        SourceScalar::Float
    } else if lower.ends_with('h') {
        SourceScalar::Half
    } else {
        SourceScalar::SignedInt
    };
    Some(ValueType {
        scalar,
        components: 1,
    })
}

fn memory_order_name(text: &str) -> Option<u32> {
    Some(match text {
        "memory_order_relaxed" => 0,
        "memory_order_consume" => 1,
        "memory_order_acquire" => 2,
        "memory_order_release" => 3,
        "memory_order_acq_rel" => 4,
        "memory_order_seq_cst" => 5,
        _ => return None,
    })
}

fn thread_scope_name(text: &str) -> Option<u32> {
    Some(match text {
        "thread_scope_thread" => 0,
        "thread_scope_threadgroup" => 1,
        "thread_scope_device" => 2,
        "thread_scope_simdgroup" => 4,
        _ => return None,
    })
}

fn memory_flag_bits(text: &str) -> Option<u32> {
    Some(match text {
        "mem_none" => 0,
        "mem_device" => 1,
        "mem_threadgroup" => 2,
        "mem_texture" => 4,
        "mem_threadgroup_imageblock" => 8,
        "mem_object_data" => 16,
        _ => return None,
    })
}

fn grid_guard(
    source: &str,
    tokens: &[Token],
    found: &FoundFunction,
    added_params: &mut Vec<String>,
    target: [u32; 3],
) -> String {
    let (expr, components) = if let Some(param) = found
        .params
        .iter()
        .find(|param| param_has(param, "thread_position_in_grid").is_some())
    {
        (
            param_expression(param),
            parse_builtin_components(source, tokens, param),
        )
    } else {
        let name = "__godray_trace_gid".to_owned();
        added_params.push(format!("metal::uint3 {name} [[thread_position_in_grid]]"));
        (name, 3)
    };
    let letters = ["x", "y", "z"];
    let mut conditions = Vec::new();
    for (component, value) in target.iter().enumerate() {
        if (component as u32) < components {
            let reference = if components == 1 {
                expr.clone()
            } else {
                format!("({expr}).{}", letters[component])
            };
            conditions.push(format!("metal::uint({reference}) == {value}u"));
        } else if *value != 0 {
            conditions.push("(1u == 0u)".to_owned());
        }
    }
    format!("({})", conditions.join(" && "))
}

pub fn instrument(
    source: &str,
    config: &TraceConfig,
    options: &CompileOptions,
) -> Result<Instrumented> {
    if config.capacity == 0 || config.capacity > MAX_CAPACITY {
        return Err(Error::TraceCapacity {
            capacity: config.capacity,
            max: MAX_CAPACITY,
        });
    }
    if !matches!(
        config.stage,
        TraceStage::Vertex
            | TraceStage::Fragment
            | TraceStage::Compute
            | TraceStage::Object
            | TraceStage::Mesh
            | TraceStage::Tile
    ) {
        return Err(Error::MslUnsupported(format!(
            "Metal shader trace does not support {} shaders",
            config.stage.name()
        )));
    }
    expect_stage_scope(config.stage, config.scope)?;
    let workgroup_scope = config.scope.workgroup();
    let processed = preprocess::preprocess(source, options)?;
    let source = processed.as_ref();
    let tokens = lex(source)?;
    let structs = collect_structs(source, &tokens)?;
    let found = find_function(source, &tokens, &config.function, config.stage)?;
    if found.has_void_only {
        return Err(Error::MslUnsupported(
            "entry function has a void parameter list".to_owned(),
        ));
    }
    let mut used = BTreeSet::new();
    for param in &found.params {
        for attribute in &param.attributes {
            if attribute.name == "buffer"
                && let Some(value) = attribute.numbers.first()
            {
                used.insert(*value);
            }
        }
    }
    used.extend(config.reserved_buffers.iter().copied());
    let buffer_index = choose_buffer_index(&used)?;
    let mut added_params = vec![format!(
        "device metal::uint* __godray_trace_buffer [[buffer({buffer_index})]]"
    )];
    let mut workgroup_invocation = None;
    let mut workgroup_lane = None;
    let guard = match config.scope {
        TraceScope::Workgroup { workgroup } => {
            let (guard, invocation, lane) =
                workgroup_guard(source, &tokens, &found, &mut added_params, workgroup);
            workgroup_invocation = Some(invocation);
            workgroup_lane = Some(lane);
            guard
        }
        TraceScope::Invocation(invocation) => match (invocation, config.stage) {
            (Invocation::Vertex { vertex, instance }, TraceStage::Vertex) => {
                let vertex_param = found
                    .params
                    .iter()
                    .find(|param| param_has(param, "vertex_id").is_some());
                let instance_param = found
                    .params
                    .iter()
                    .find(|param| param_has(param, "instance_id").is_some());
                let vertex_expr = match vertex_param {
                    Some(param) => param_expression(param),
                    None => {
                        let name = "__godray_trace_vertex_id".to_owned();
                        added_params.push(format!("metal::uint {name} [[vertex_id]]"));
                        name
                    }
                };
                let instance_expr = match instance_param {
                    Some(param) => param_expression(param),
                    None => {
                        let name = "__godray_trace_instance_id".to_owned();
                        added_params.push(format!("metal::uint {name} [[instance_id]]"));
                        name
                    }
                };
                format!(
                    "(metal::uint({vertex_expr}) == {vertex}u && metal::uint({instance_expr}) == {instance}u)"
                )
            }
            (Invocation::Fragment { x, y }, TraceStage::Fragment) => {
                let mut position_expr = None;
                for param in &found.params {
                    if param_has(param, "position").is_some() {
                        position_expr = Some(param_expression(param));
                        break;
                    }
                    if param_has(param, "stage_in").is_some() {
                        let type_name = param
                            .type_indices
                            .iter()
                            .rev()
                            .filter_map(|index| {
                                let token = tokens[*index];
                                (token.kind == TokenKind::Ident
                                    && !is_qualifier(token.text(source)))
                                .then(|| token.text(source))
                            })
                            .find(|name| *name != "metal");
                        if let Some(type_name) = type_name
                            && let Some(definition) = structs.get(type_name)
                            && let Some(field) = definition.fields.iter().find(|entry| {
                                entry
                                    .attributes
                                    .iter()
                                    .any(|attribute| attribute.name == "position")
                            })
                        {
                            position_expr = Some(format!("{}.{}", param.name, field.name));
                            break;
                        }
                    }
                }
                let position_expr = match position_expr {
                    Some(expression) => expression,
                    None => {
                        let name = "__godray_trace_position".to_owned();
                        added_params.push(format!("metal::float4 {name} [[position]]"));
                        name
                    }
                };
                let x0 = float_literal(x as f32);
                let x1 = float_literal(x as f32 + 1.0);
                let y0 = float_literal(y as f32);
                let y1 = float_literal(y as f32 + 1.0);
                format!(
                    "((({position_expr}).x >= {x0} && ({position_expr}).x < {x1}) && (({position_expr}).y >= {y0} && ({position_expr}).y < {y1}))"
                )
            }
            (Invocation::Compute { x, y, z }, TraceStage::Compute) => {
                grid_guard(source, &tokens, &found, &mut added_params, [x, y, z])
            }
            (Invocation::Object { x, y, z }, TraceStage::Object) => {
                grid_guard(source, &tokens, &found, &mut added_params, [x, y, z])
            }
            (Invocation::Mesh { x, y, z }, TraceStage::Mesh) => {
                grid_guard(source, &tokens, &found, &mut added_params, [x, y, z])
            }
            (Invocation::Tile { x, y, z }, TraceStage::Tile) => {
                if found.qualifier == TraceStage::Fragment {
                    let position_expr = match found
                        .params
                        .iter()
                        .find(|param| param_has(param, "pixel_position_in_tile").is_some())
                    {
                        Some(param) => param_expression(param),
                        None => {
                            let name = "__godray_trace_tile_position".to_owned();
                            added_params
                                .push(format!("metal::uint2 {name} [[pixel_position_in_tile]]"));
                            name
                        }
                    };
                    let mut conditions = vec![
                        format!("metal::uint(({position_expr}).x) == {x}u"),
                        format!("metal::uint(({position_expr}).y) == {y}u"),
                    ];
                    if z != 0 {
                        conditions.push("(1u == 0u)".to_owned());
                    }
                    format!("({})", conditions.join(" && "))
                } else {
                    grid_guard(source, &tokens, &found, &mut added_params, [x, y, z])
                }
            }
            _ => {
                return Err(Error::MslUnsupported(
                    "shader trace invocation does not match its shader stage".to_owned(),
                ));
            }
        },
    };

    let params_empty = found.params.is_empty();
    let param_insertion = if params_empty {
        added_params.join(", ")
    } else {
        format!(", {}", added_params.join(", "))
    };
    let mut token_edits: Vec<(usize, String)> = Vec::new();
    token_edits.push((
        0,
        if workgroup_scope.is_some() {
            "#include <metal_stdlib>\n#include <metal_atomic>\n".to_owned()
        } else {
            "#include <metal_stdlib>\n".to_owned()
        },
    ));
    token_edits.push((tokens[found.param_close].start, param_insertion));
    token_edits.push((
        tokens[found.body_open].end,
        if workgroup_scope.is_some() {
            format!("\nbool __godray_trace_match = {guard};\n")
        } else {
            format!(
                "\nmetal::uint __godray_trace_count = 0u;\nbool __godray_trace_match = {guard};\n"
            )
        },
    ));

    let return_type = return_shape(source, &tokens, &found, &structs);
    let line_index = crate::debug::LineIndex::new(source);
    let mut shared = BTreeMap::new();
    for param in &found.params {
        if param
            .type_indices
            .iter()
            .any(|index| tokens[*index].text(source) == "threadgroup")
        {
            let parsed = param
                .type_indices
                .first()
                .zip(param.type_indices.last())
                .and_then(|(first, last)| parse_type(source, &tokens, *first, *last + 1))
                .map(|(value, _)| value);
            let shared_type = if let Some(value) = parsed {
                SharedType::Value(value)
            } else if let Some(name) = param
                .type_indices
                .iter()
                .map(|index| tokens[*index].text(source))
                .find(|name| structs.contains_key(*name))
            {
                SharedType::Struct(name.to_owned())
            } else {
                SharedType::Value(ValueType {
                    scalar: SourceScalar::UnsignedInt,
                    components: 1,
                })
            };
            shared.insert(param.name.clone(), shared_type);
        }
    }
    let mut instrumenter = Instrumenter {
        source,
        tokens: &tokens,
        line_index: &line_index,
        current_instruction: String::new(),
        current_offset: 0,
        current_statement: 0,
        return_shape: return_type,
        scopes: vec![BTreeMap::new()],
        shared,
        structs: &structs,
        workgroup: workgroup_scope.is_some(),
        exclude_shared: false,
        points: Vec::new(),
        pending: Vec::new(),
        pending_barriers: Vec::new(),
        latest_points: BTreeMap::new(),
    };
    for param in &found.params {
        let pointer = param
            .type_indices
            .iter()
            .any(|index| matches!(tokens[*index].text(source), "*" | "&" | "&&"));
        let value = if pointer {
            None
        } else {
            param
                .type_indices
                .first()
                .zip(param.type_indices.last())
                .and_then(|(first, last)| parse_type(source, &tokens, *first, *last + 1))
                .map(|(value, _)| value)
        };
        instrumenter.insert_symbol(param.name.clone(), value);
    }
    instrumenter.parse_range(found.body_open + 1, found.body_close)?;
    if instrumenter.points.is_empty()
        && instrumenter.pending.is_empty()
        && instrumenter.pending_barriers.is_empty()
    {
        return Err(Error::MslUnsupported(format!(
            "shader function {} has no traceable scalar values",
            config.function
        )));
    }
    if workgroup_scope.is_some()
        && instrumenter
            .points
            .iter()
            .any(|point| point.subgroup.is_some())
        && let Some(lane) = workgroup_lane
    {
        let point = instrumenter.points.len() as u32;
        let offset = tokens[found.body_open].end;
        instrumenter.points.push(TracePoint {
            result_id: point,
            instruction: "thread_index_in_simdgroup".to_owned(),
            kind: ScalarKind::Uint32,
            components: 1,
            memory: TraceMemory::Register,
            access: TraceAccess::Value,
            role: TraceRole::SubgroupLane,
            subgroup: None,
            source: Some(line_index.locate(offset)),
        });
        instrumenter.pending.push(PendingPoint {
            offset,
            point_index: point,
            variable_type: ValueType {
                scalar: SourceScalar::UnsignedInt,
                components: 1,
            },
            variable: "__godray_trace_lane_value".to_owned(),
            prelude: Some(format!("auto __godray_trace_lane_value = {lane};")),
            prelude_offset: None,
        });
    }
    let points = instrumenter.points;
    let workgroup_emit = workgroup_invocation
        .as_deref()
        .map(|invocation| WorkgroupEmit {
            counter_word: (config.capacity + 1) * RECORD_WORDS,
            invocation,
        });
    let mut point_edits: Vec<(usize, u32, String)> = Vec::new();
    let mut prelude_edits: Vec<(usize, String)> = Vec::new();
    for pending in &instrumenter.pending {
        let mut code = String::new();
        if let Some(prelude) = &pending.prelude {
            match pending.prelude_offset {
                Some(offset) if offset != pending.offset => {
                    prelude_edits.push((offset, prelude.clone()));
                }
                _ => code.push_str(prelude),
            }
        }
        emit_point_code(
            &mut code,
            pending.point_index as usize,
            &pending.variable,
            pending.variable_type,
            config.capacity,
            workgroup_emit,
        )?;
        point_edits.push((pending.offset, pending.point_index, code));
    }
    token_edits.extend(prelude_edits);
    point_edits.sort_by_key(|(offset, point_index, _)| (*offset, *point_index));
    let mut merged: Vec<(usize, String)> = Vec::new();
    for (offset, _, code) in point_edits {
        if let Some((last_offset, last_code)) = merged.last_mut()
            && *last_offset == offset
        {
            last_code.push_str(&code);
        } else {
            merged.push((offset, code));
        }
    }
    token_edits.extend(merged);
    if let Some(workgroup) = workgroup_emit {
        for barrier in &instrumenter.pending_barriers {
            let mut code = String::new();
            emit_barrier_code(&mut code, *barrier, config.capacity, workgroup);
            token_edits.push((barrier.offset, code));
        }
    }
    token_edits.sort_by_key(|(offset, _)| *offset);
    let mut merged: Vec<(usize, String)> = Vec::new();
    for (offset, text) in token_edits {
        if let Some((last_offset, last_text)) = merged.last_mut()
            && *last_offset == offset
        {
            last_text.push_str(&text);
        } else {
            merged.push((offset, text));
        }
    }
    let token_edits = merged;
    let mut output = String::with_capacity(
        source.len()
            + token_edits
                .iter()
                .map(|(_, text)| text.len())
                .sum::<usize>(),
    );
    let mut cursor = 0usize;
    for (offset, text) in token_edits {
        if offset < cursor {
            return Err(Error::MslMalformed("overlapping instrumentation edits"));
        }
        output.push_str(&source[cursor..offset]);
        output.push_str(&text);
        cursor = offset;
    }
    output.push_str(&source[cursor..]);
    let (buffer_bytes, counter_offset) = if workgroup_scope.is_some() {
        (
            u64::from(config.capacity + 2) * u64::from(crate::trace::RECORD_BYTES),
            Some(u64::from(config.capacity + 1) * u64::from(crate::trace::RECORD_BYTES)),
        )
    } else {
        (
            u64::from(config.capacity + 2) * u64::from(crate::trace::RECORD_BYTES),
            None,
        )
    };
    Ok(Instrumented {
        source: output,
        points,
        buffer_index,
        capacity: config.capacity,
        buffer_bytes,
        counter_offset,
    })
}

pub(crate) fn collect_reflection_structs(
    source: &str,
    tokens: &[Token],
) -> Result<BTreeMap<String, Vec<StructField>>> {
    let structs = collect_structs(source, tokens)?;
    Ok(structs
        .into_iter()
        .map(|(name, definition)| (name, definition.fields))
        .collect())
}

fn align_up(value: u32, alignment: u32) -> u32 {
    if alignment == 0 {
        return value;
    }
    value.div_ceil(alignment).saturating_mul(alignment)
}

pub(crate) fn msl_struct_layout(
    name: &str,
    structs: &BTreeMap<String, Vec<StructField>>,
    visiting: &mut BTreeSet<String>,
    depth: u32,
) -> Option<crate::layout::LayoutType> {
    use crate::layout::{LayoutMember, LayoutType};
    if depth > 32 || !visiting.insert(name.to_owned()) {
        return None;
    }
    let fields = structs.get(name)?;
    let mut members = Vec::new();
    let mut cursor = 0u32;
    let mut alignment = 1u32;
    for field in fields {
        if !field.valid {
            return None;
        }
        let ty = msl_type_layout(&field.type_tokens, structs, visiting, depth + 1)?;
        let ty = if let Some(length) = field.array {
            let stride = align_up(ty.size(), ty.align());
            LayoutType::Array {
                element: Box::new(ty),
                length: Some(length),
                stride,
            }
        } else {
            ty
        };
        let offset = align_up(cursor, ty.align());
        cursor = offset.saturating_add(ty.size());
        alignment = alignment.max(ty.align());
        members.push(LayoutMember {
            name: field.name.clone(),
            offset,
            ty,
            origin: crate::layout::LayoutOrigin::Declared,
        });
    }
    visiting.remove(name);
    let size = align_up(cursor, alignment);
    Some(LayoutType::Struct {
        name: name.to_owned(),
        members,
        size,
    })
}

pub(crate) fn msl_type_layout(
    tokens: &[String],
    structs: &BTreeMap<String, Vec<StructField>>,
    visiting: &mut BTreeSet<String>,
    depth: u32,
) -> Option<crate::layout::LayoutType> {
    if depth > 32 {
        return None;
    }
    if let Some(layout) = parse_layout_tokens(tokens) {
        return Some(layout);
    }
    for token in tokens {
        if matches!(
            token.as_str(),
            "const"
                | "constant"
                | "device"
                | "threadgroup"
                | "thread"
                | "volatile"
                | "restrict"
                | "struct"
                | "*"
                | "&"
                | "&&"
                | "::"
                | "metal"
        ) {
            continue;
        }
        if let Some(layout) = msl_struct_layout(token, structs, visiting, depth + 1) {
            return Some(layout);
        }
        return None;
    }
    None
}

pub fn reflection(
    source: &str,
    function: &str,
    options: &CompileOptions,
) -> Result<Option<crate::dxbc::reflect::Reflection>> {
    use crate::binding::BindingKind;
    use crate::dxbc::reflect::{ConstantBuffer, Reflection, ResourceBinding};
    let processed = preprocess::preprocess(source, options)?;
    let source = processed.as_ref();
    let tokens = lex(source)?;
    let mut found = None;
    for stage in [
        TraceStage::Vertex,
        TraceStage::Fragment,
        TraceStage::Compute,
        TraceStage::Object,
        TraceStage::Mesh,
    ] {
        match find_function(source, &tokens, function, stage) {
            Ok(value) => {
                found = Some(value);
                break;
            }
            Err(Error::MslMalformed(message)) => return Err(Error::MslMalformed(message)),
            Err(Error::MslUnsupported(_)) => {}
            Err(error) => return Err(error),
        }
    }
    let Some(found) = found else {
        return Ok(None);
    };
    let structs = collect_reflection_structs(source, &tokens)?;
    let mut bindings = Vec::new();
    let mut constant_buffers = Vec::new();
    for param in &found.params {
        if let Some(attribute) = param_has(param, "buffer") {
            let index = attribute.numbers.first().copied().unwrap_or(0);
            let type_texts: Vec<String> = param
                .type_indices
                .iter()
                .map(|token_index| tokens[*token_index].text(source).to_owned())
                .collect();
            let kind = if type_texts.iter().any(|text| text == "constant") {
                BindingKind::UniformBuffer
            } else if type_texts.iter().any(|text| text == "device") {
                BindingKind::StorageBuffer {
                    read_only: type_texts.iter().any(|text| text == "const"),
                }
            } else {
                BindingKind::UniformBuffer
            };
            let layout = {
                let mut visiting = BTreeSet::new();
                msl_type_layout(&type_texts, &structs, &mut visiting, 0)
            };
            bindings.push(ResourceBinding {
                name: param.name.clone(),
                kind,
                register: index,
                space: 0,
                count: 1,
                layout: layout.clone(),
            });
            if kind == BindingKind::UniformBuffer
                && let Some(layout) = layout
            {
                constant_buffers.push(ConstantBuffer {
                    name: param.name.clone(),
                    register: index,
                    space: 0,
                    count: 1,
                    layout,
                });
            }
        } else if let Some(attribute) = param_has(param, "texture") {
            let index = attribute.numbers.first().copied().unwrap_or(0);
            let writable = param
                .type_indices
                .iter()
                .enumerate()
                .any(|(position, token_index)| {
                    tokens[*token_index].text(source) == "access"
                        && param
                            .type_indices
                            .get(position + 1)
                            .is_some_and(|next| tokens[*next].text(source) == "::")
                        && param.type_indices.get(position + 2).is_some_and(|value| {
                            matches!(tokens[*value].text(source), "write" | "read_write")
                        })
                });
            let kind = if writable {
                BindingKind::StorageImage { read_only: false }
            } else {
                BindingKind::SampledImage {
                    depth: false,
                    arrayed: false,
                    multisampled: false,
                    combined: false,
                }
            };
            bindings.push(ResourceBinding {
                name: param.name.clone(),
                kind,
                register: index,
                space: 0,
                count: 1,
                layout: None,
            });
        } else if let Some(attribute) = param_has(param, "sampler") {
            let index = attribute.numbers.first().copied().unwrap_or(0);
            bindings.push(ResourceBinding {
                name: param.name.clone(),
                kind: BindingKind::Sampler { comparison: false },
                register: index,
                space: 0,
                count: 1,
                layout: None,
            });
        }
    }
    Ok(Some(Reflection {
        stage: found.qualifier.shader_stage(),
        constant_buffers,
        bindings,
        linalg_matrices: Vec::new(),
        shader_model: None,
        entries: Vec::new(),
        features: Vec::new(),
    }))
}
