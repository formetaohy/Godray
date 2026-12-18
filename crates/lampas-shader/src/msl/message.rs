use std::collections::BTreeSet;
use std::fmt::Write as _;

use crate::error::{Error, Result};
use crate::message::{
    HEADER_BYTES, MAX_CAPACITY, MessageArgument, MessageSite, PREFIX_WORDS, RECORD_BYTES,
    RECORD_WORDS,
};
use crate::printf::{self, Conversion, ParsedSpecifier};
use crate::trace::{ScalarKind, TraceStage};

use super::{
    Token, TokenKind, choose_buffer_index, collect_structs, find_function, find_matching,
    is_qualifier, lex, param_has, parse_builtin_components,
};

const METHOD_NAMES: [&str; 6] = [
    "log",
    "log_debug",
    "log_info",
    "log_error",
    "log_fault",
    "log_with_type",
];
const MAX_FIELD: usize = 4096;
const MAX_PAYLOAD_WORDS: u32 = RECORD_WORDS - PREFIX_WORDS;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Config {
    pub function: String,
    pub stage: TraceStage,
    pub site_base: u32,
    pub capacity: u32,
    pub reserved_buffers: Vec<u32>,
}

#[derive(Clone, Debug)]
pub struct Instrumented {
    pub source: String,
    pub sites: Vec<MessageSite>,
    pub buffer_index: u32,
}

struct FormatArgument {
    argument: MessageArgument,
    size: u32,
}

struct ParsedCall {
    statement_start: usize,
    statement_end: usize,
    format: String,
    arguments: Vec<FormatArgument>,
    expressions: Vec<String>,
}

enum InvocationCode {
    Vertex { vertex: String, instance: String },
    Fragment { position: String },
    Grid { expression: String, components: u32 },
    Tile { position: String },
}

struct StatementWalker<'a> {
    source: &'a str,
    tokens: &'a [Token],
    statements: Vec<(usize, usize)>,
}

impl<'a> StatementWalker<'a> {
    fn text(&self, index: usize) -> &'a str {
        self.tokens[index].text(self.source)
    }

    fn statement_end(&self, start: usize, end: usize) -> Result<usize> {
        let mut paren = 0i32;
        let mut bracket = 0i32;
        let mut brace = 0i32;
        for index in start..end {
            match self.text(index) {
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

    fn condition_close(&self, start: usize, end: usize) -> Result<usize> {
        let open = start + 1;
        if open >= end || self.text(open) != "(" {
            return Err(Error::MslMalformed(
                "control statement misses its condition",
            ));
        }
        find_matching(self.source, self.tokens, open, "(", ")")
            .ok_or(Error::MslMalformed("unterminated control condition"))
    }

    fn parse_substatement(&mut self, start: usize, end: usize) -> Result<usize> {
        if start >= end {
            return Ok(end);
        }
        if self.text(start) == "{" {
            let close = find_matching(self.source, self.tokens, start, "{", "}")
                .ok_or(Error::MslMalformed("unterminated block"))?;
            if close > end {
                return Err(Error::MslMalformed("block extends past its parent"));
            }
            self.parse_range(start + 1, close)?;
            Ok(close + 1)
        } else {
            self.parse_statement(start, end)
        }
    }

    fn parse_statement(&mut self, start: usize, end: usize) -> Result<usize> {
        if start >= end {
            return Ok(end);
        }
        let text = self.text(start);
        if text == "{" {
            return self.parse_substatement(start, end);
        }
        if text == ";" {
            return Ok(start + 1);
        }
        if text == "if" {
            let close = self.condition_close(start, end)?;
            let mut next = self.parse_substatement(close + 1, end)?;
            if next < end && self.text(next) == "else" {
                next = self.parse_substatement(next + 1, end)?;
            }
            return Ok(next);
        }
        if text == "while" || text == "switch" {
            let close = self.condition_close(start, end)?;
            return self.parse_substatement(close + 1, end);
        }
        if text == "for" {
            let close = self.condition_close(start, end)?;
            return self.parse_substatement(close + 1, end);
        }
        if text == "do" {
            let next = self.parse_substatement(start + 1, end)?;
            if next >= end || self.text(next) != "while" {
                return Err(Error::MslMalformed("do statement misses while"));
            }
            let close = self.condition_close(next, end)?;
            let mut cursor = close + 1;
            if cursor < end && self.text(cursor) == ";" {
                cursor += 1;
            }
            return Ok(cursor);
        }
        let semicolon = self.statement_end(start, end)?;
        self.statements.push((start, semicolon));
        Ok(semicolon + 1)
    }

    fn parse_range(&mut self, mut index: usize, end: usize) -> Result<()> {
        while index < end {
            if self.text(index) == "case" || self.text(index) == "default" {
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
            let next = self.parse_statement(index, end)?;
            if next <= index {
                return Err(Error::MslMalformed("statement parser did not advance"));
            }
            index = next;
        }
        Ok(())
    }
}

fn decode_string_literal(text: &str) -> Result<String> {
    if text.len() < 2 || !text.starts_with('"') || !text.ends_with('"') {
        return Err(Error::MslMalformed(
            "os_log format argument is not a string literal",
        ));
    }
    let body = &text[1..text.len() - 1];
    let mut out = String::with_capacity(body.len());
    let mut chars = body.chars();
    while let Some(character) = chars.next() {
        if character != '\\' {
            out.push(character);
            continue;
        }
        let Some(escaped) = chars.next() else {
            return Err(Error::MslMalformed(
                "os_log format string ends inside an escape",
            ));
        };
        match escaped {
            'n' => out.push('\n'),
            'r' => out.push('\r'),
            't' => out.push('\t'),
            '0' => out.push('\0'),
            '\\' => out.push('\\'),
            '"' => out.push('"'),
            '\'' => out.push('\''),
            'x' => {
                let mut digits = String::new();
                for _ in 0..2 {
                    let Some(next) = chars.clone().next() else {
                        break;
                    };
                    if !next.is_ascii_hexdigit() {
                        break;
                    }
                    digits.push(next);
                    let _ = chars.next();
                }
                if digits.is_empty() {
                    return Err(Error::MslMalformed(
                        "os_log format string has an empty hex escape",
                    ));
                }
                let value = u8::from_str_radix(&digits, 16)
                    .map_err(|_| Error::MslMalformed("invalid os_log format hex escape"))?;
                out.push(char::from(value));
            }
            other => out.push(other),
        }
    }
    Ok(out)
}

fn parse_format(format: &str) -> Result<Vec<FormatArgument>> {
    let bytes = format.as_bytes();
    let mut arguments = Vec::new();
    let mut index = 0usize;
    while index < bytes.len() {
        if bytes[index] != b'%' {
            index += 1;
            continue;
        }
        index += 1;
        if bytes.get(index) == Some(&b'%') {
            index += 1;
            continue;
        }
        match printf::parse_specifier(bytes, index, MAX_FIELD) {
            ParsedSpecifier::Valid {
                end,
                spec,
                exceeded_limit,
            } => {
                if exceeded_limit {
                    return Err(Error::MessageFormat(
                        "format field is above the supported limit".to_owned(),
                    ));
                }
                if spec.conversion == Conversion::Pointer {
                    return Err(Error::MessageUnsupported(
                        "Metal shader messages do not support pointer format specifiers".to_owned(),
                    ));
                }
                let (kind, size) = if spec.conversion.is_float() {
                    (
                        if spec.size >= 8 {
                            ScalarKind::Float64
                        } else {
                            ScalarKind::Float32
                        },
                        spec.size as u32,
                    )
                } else if spec.conversion.is_signed() {
                    (
                        if spec.size >= 8 {
                            ScalarKind::Int64
                        } else {
                            ScalarKind::Int32
                        },
                        spec.size as u32,
                    )
                } else {
                    (
                        if spec.size >= 8 {
                            ScalarKind::Uint64
                        } else {
                            ScalarKind::Uint32
                        },
                        spec.size as u32,
                    )
                };
                arguments.push(FormatArgument {
                    argument: MessageArgument {
                        kind,
                        components: spec.components as u32,
                    },
                    size,
                });
                index = end;
            }
            ParsedSpecifier::Incomplete { .. } => {
                return Err(Error::MessageFormat(
                    "format string ends inside a specifier".to_owned(),
                ));
            }
            ParsedSpecifier::Unsupported { .. } => {
                return Err(Error::MessageFormat(
                    "unsupported format specifier".to_owned(),
                ));
            }
        }
    }
    Ok(arguments)
}

fn split_arguments(
    source: &str,
    tokens: &[Token],
    start: usize,
    end: usize,
) -> Vec<(usize, usize)> {
    let mut groups = Vec::new();
    if start >= end {
        return groups;
    }
    let mut paren = 0i32;
    let mut bracket = 0i32;
    let mut brace = 0i32;
    let mut group_start = start;
    for (index, token) in tokens.iter().enumerate().take(end).skip(start) {
        match token.text(source) {
            "(" => paren += 1,
            ")" => paren -= 1,
            "[" => bracket += 1,
            "]" => bracket -= 1,
            "{" => brace += 1,
            "}" => brace -= 1,
            "," if paren == 0 && bracket == 0 && brace == 0 => {
                groups.push((group_start, index));
                group_start = index + 1;
            }
            _ => {}
        }
    }
    groups.push((group_start, end));
    groups
}

fn has_side_effect(source: &str, tokens: &[Token], start: usize, end: usize) -> bool {
    tokens[start..end].iter().any(|token| {
        matches!(
            token.text(source),
            "++" | "--"
                | "="
                | "+="
                | "-="
                | "*="
                | "/="
                | "%="
                | "&="
                | "|="
                | "^="
                | "<<="
                | ">>="
        )
    })
}

fn parse_call(
    source: &str,
    tokens: &[Token],
    statement: (usize, usize),
) -> Result<Option<ParsedCall>> {
    let (start, semicolon) = statement;
    let mut found = None;
    for index in start..semicolon {
        let token = tokens[index];
        if token.kind != TokenKind::Ident
            || !METHOD_NAMES.contains(&token.text(source))
            || index + 1 >= semicolon
            || tokens[index + 1].text(source) != "("
            || index < 2
            || tokens[index - 1].text(source) != "."
        {
            continue;
        }
        if found.is_some() {
            return Err(Error::MslUnsupported(
                "multiple os_log calls in one statement are not supported".to_owned(),
            ));
        }
        found = Some(index);
    }
    let Some(method_index) = found else {
        return Ok(None);
    };
    let method = tokens[method_index].text(source);
    let receiver = method_index - 2;
    if tokens[receiver].kind != TokenKind::Ident {
        return Err(Error::MslUnsupported(
            "os_log receiver is not an identifier".to_owned(),
        ));
    }
    let mut call_start = receiver;
    if receiver >= 2
        && tokens[receiver - 1].text(source) == "::"
        && tokens[receiver - 2].text(source) == "metal"
    {
        call_start = receiver - 2;
    }
    if call_start != start {
        return Err(Error::MslUnsupported(
            "os_log calls must be standalone statements".to_owned(),
        ));
    }
    let open = method_index + 1;
    let close = find_matching(source, tokens, open, "(", ")")
        .ok_or(Error::MslMalformed("unterminated os_log call"))?;
    if close + 1 != semicolon {
        return Err(Error::MslUnsupported(
            "os_log calls must be standalone statements".to_owned(),
        ));
    }
    let groups = split_arguments(source, tokens, open + 1, close);
    let format_index = usize::from(method == "log_with_type");
    let Some(format_group) = groups.get(format_index) else {
        return Err(Error::MslMalformed("os_log call has no format string"));
    };
    if format_group.0 >= format_group.1 {
        return Err(Error::MslMalformed(
            "os_log call has an empty format argument",
        ));
    }
    let mut format = String::new();
    for token in tokens.iter().take(format_group.1).skip(format_group.0) {
        let token = *token;
        if token.kind != TokenKind::Literal || !token.text(source).starts_with('"') {
            return Err(Error::MslUnsupported(
                "os_log format argument must be a string literal".to_owned(),
            ));
        }
        format.push_str(&decode_string_literal(token.text(source))?);
    }
    let arguments = parse_format(&format)?;
    let values = &groups[format_index + 1..];
    if arguments.len() != values.len() {
        return Err(Error::MessageFormat(format!(
            "os_log format declares {} argument(s) but the call passes {}",
            arguments.len(),
            values.len()
        )));
    }
    let mut expressions = Vec::with_capacity(values.len());
    for (start, end) in values {
        if start >= end {
            return Err(Error::MslMalformed("os_log call has an empty argument"));
        }
        if has_side_effect(source, tokens, *start, *end) {
            return Err(Error::MslUnsupported(
                "os_log argument expressions with side effects are not supported".to_owned(),
            ));
        }
        expressions.push(
            source[tokens[*start].start..tokens[end - 1].end]
                .trim()
                .to_owned(),
        );
    }
    Ok(Some(ParsedCall {
        statement_start: tokens[start].start,
        statement_end: tokens[semicolon].end,
        format,
        arguments,
        expressions,
    }))
}

fn emit_word(out: &mut String, pointer: &str, word: u32, expression: &str) {
    let _ = writeln!(out, "    {pointer}[{word}] = {expression};");
}

fn emit_invocation(out: &mut String, pointer: &str, invocation: &InvocationCode) {
    match invocation {
        InvocationCode::Vertex { vertex, instance } => {
            emit_word(out, pointer, 1, &format!("metal::uint({vertex})"));
            emit_word(out, pointer, 2, &format!("metal::uint({instance})"));
            emit_word(out, pointer, 3, "0u");
            emit_word(out, pointer, 4, "0u");
        }
        InvocationCode::Fragment { position } => {
            emit_word(
                out,
                pointer,
                1,
                &format!("metal::as_type<metal::uint>((float)({position}).x)"),
            );
            emit_word(
                out,
                pointer,
                2,
                &format!("metal::as_type<metal::uint>((float)({position}).y)"),
            );
            emit_word(out, pointer, 3, "0u");
            emit_word(out, pointer, 4, "0u");
        }
        InvocationCode::Grid {
            expression,
            components,
        } => {
            let letters = ["x", "y", "z"];
            for axis in 0..3u32 {
                let value = if axis < *components {
                    if *components == 1 {
                        format!("metal::uint({expression})")
                    } else {
                        format!("metal::uint(({expression}).{})", letters[axis as usize])
                    }
                } else {
                    "0u".to_owned()
                };
                emit_word(out, pointer, 1 + axis, &value);
            }
            emit_word(out, pointer, 4, "0u");
        }
        InvocationCode::Tile { position } => {
            emit_word(out, pointer, 1, &format!("metal::uint(({position}).x)"));
            emit_word(out, pointer, 2, &format!("metal::uint(({position}).y)"));
            emit_word(out, pointer, 3, "0u");
            emit_word(out, pointer, 4, "0u");
        }
    }
}

fn emit_payload(
    out: &mut String,
    pointer: &str,
    site_index: usize,
    arguments: &[FormatArgument],
) -> Result<()> {
    let mut word = PREFIX_WORDS;
    let letters = ["x", "y", "z", "w"];
    for (argument_index, argument) in arguments.iter().enumerate() {
        let base = format!("__lampas_message_{site_index}_arg_{argument_index}");
        for component in 0..argument.argument.components {
            let expression = if argument.argument.components == 1 {
                base.clone()
            } else {
                format!("({base}).{}", letters[component as usize])
            };
            if word >= RECORD_WORDS {
                return Err(Error::MessageFormat(format!(
                    "os_log site payload exceeds {MAX_PAYLOAD_WORDS} words"
                )));
            }
            match argument.argument.kind {
                ScalarKind::Float32 => {
                    emit_word(
                        out,
                        pointer,
                        word,
                        &format!("metal::as_type<metal::uint>((float)({expression}))"),
                    );
                    word += 1;
                }
                ScalarKind::Float64 => {
                    let variable =
                        format!("__lampas_message_{site_index}_bits_{argument_index}_{component}");
                    let _ = writeln!(
                        out,
                        "    metal::ulong {variable} = metal::as_type<metal::ulong>((double)({expression}));"
                    );
                    emit_word(out, pointer, word, &format!("metal::uint({variable})"));
                    emit_word(
                        out,
                        pointer,
                        word + 1,
                        &format!("metal::uint({variable} >> 32u)"),
                    );
                    word += 2;
                }
                ScalarKind::Int32 => {
                    let cast = match argument.size {
                        1 => format!("(int)(char)({expression})"),
                        2 => format!("(int)(short)({expression})"),
                        _ => format!("(int)({expression})"),
                    };
                    emit_word(
                        out,
                        pointer,
                        word,
                        &format!("metal::as_type<metal::uint>({cast})"),
                    );
                    word += 1;
                }
                ScalarKind::Uint32 => {
                    let cast = match argument.size {
                        1 => format!("(metal::uint)(metal::uchar)({expression})"),
                        2 => format!("(metal::uint)(metal::ushort)({expression})"),
                        _ => format!("(metal::uint)({expression})"),
                    };
                    emit_word(out, pointer, word, &cast);
                    word += 1;
                }
                ScalarKind::Int64 => {
                    let variable =
                        format!("__lampas_message_{site_index}_bits_{argument_index}_{component}");
                    let _ = writeln!(
                        out,
                        "    metal::ulong {variable} = (metal::ulong)((long)({expression}));"
                    );
                    emit_word(out, pointer, word, &format!("metal::uint({variable})"));
                    emit_word(
                        out,
                        pointer,
                        word + 1,
                        &format!("metal::uint({variable} >> 32u)"),
                    );
                    word += 2;
                }
                ScalarKind::Uint64 => {
                    let variable =
                        format!("__lampas_message_{site_index}_bits_{argument_index}_{component}");
                    let _ = writeln!(
                        out,
                        "    metal::ulong {variable} = (metal::ulong)({expression});"
                    );
                    emit_word(out, pointer, word, &format!("metal::uint({variable})"));
                    emit_word(
                        out,
                        pointer,
                        word + 1,
                        &format!("metal::uint({variable} >> 32u)"),
                    );
                    word += 2;
                }
                ScalarKind::Bool => {
                    emit_word(out, pointer, word, &format!("(({expression}) ? 1u : 0u)"));
                    word += 1;
                }
            }
        }
    }
    Ok(())
}

fn emit_site_code(
    out: &mut String,
    site_index: usize,
    site_id: u32,
    capacity: u32,
    invocation: &InvocationCode,
    call: &ParsedCall,
    original: &str,
) -> Result<()> {
    let _ = writeln!(out, "{{");
    for (argument_index, expression) in call.expressions.iter().enumerate() {
        let _ = writeln!(
            out,
            "  auto __lampas_message_{site_index}_arg_{argument_index} = ({expression});"
        );
    }
    let _ = writeln!(
        out,
        "  metal::uint __lampas_message_{site_index}_slot = metal::atomic_fetch_add_explicit(__lampas_message_atomic, 1u, metal::memory_order_relaxed);"
    );
    let _ = writeln!(
        out,
        "  if (__lampas_message_{site_index}_slot < {capacity}u) {{"
    );
    let _ = writeln!(
        out,
        "    device metal::uint* __lampas_message_{site_index}_ptr = __lampas_message_buffer + {}u + __lampas_message_{site_index}_slot * {}u;",
        HEADER_BYTES / 4,
        RECORD_BYTES / 4
    );
    let pointer = format!("__lampas_message_{site_index}_ptr");
    emit_word(out, &pointer, 0, &format!("{site_id}u"));
    emit_invocation(out, &pointer, invocation);
    emit_payload(out, &pointer, site_index, &call.arguments)?;
    let _ = writeln!(out, "  }}");
    let _ = writeln!(out, "  {original}");
    let _ = writeln!(out, "}}");
    Ok(())
}

pub fn instrument(
    source: &str,
    config: &Config,
    options: &super::CompileOptions,
) -> Result<Instrumented> {
    if config.capacity == 0 || config.capacity > MAX_CAPACITY {
        return Err(Error::MessageCapacity {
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
            "Metal shader messages do not support {} shaders",
            config.stage.name()
        )));
    }
    let processed = super::preprocess::preprocess(source, options)?;
    let source = processed.as_ref();
    let tokens = lex(source)?;
    let structs = collect_structs(source, &tokens)?;
    let found = find_function(source, &tokens, &config.function, config.stage)?;
    let mut walker = StatementWalker {
        source,
        tokens: &tokens,
        statements: Vec::new(),
    };
    walker.parse_range(found.body_open + 1, found.body_close)?;
    let statements = walker.statements;
    let mut calls = Vec::new();
    for statement in statements {
        if let Some(call) = parse_call(source, &tokens, statement)? {
            calls.push(call);
        }
    }
    if calls.is_empty() {
        return Ok(Instrumented {
            source: source.to_owned(),
            sites: Vec::new(),
            buffer_index: 0,
        });
    }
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
        "device metal::uint* __lampas_message_buffer [[buffer({buffer_index})]]"
    )];
    let invocation = match config.stage {
        TraceStage::Vertex => {
            let vertex = match found
                .params
                .iter()
                .find(|param| param_has(param, "vertex_id").is_some())
            {
                Some(param) => param.name.clone(),
                None => {
                    let name = "__lampas_message_vertex".to_owned();
                    added_params.push(format!("metal::uint {name} [[vertex_id]]"));
                    name
                }
            };
            let instance = match found
                .params
                .iter()
                .find(|param| param_has(param, "instance_id").is_some())
            {
                Some(param) => param.name.clone(),
                None => {
                    let name = "__lampas_message_instance".to_owned();
                    added_params.push(format!("metal::uint {name} [[instance_id]]"));
                    name
                }
            };
            InvocationCode::Vertex { vertex, instance }
        }
        TraceStage::Fragment => {
            let mut position = None;
            for param in &found.params {
                if param_has(param, "position").is_some() {
                    position = Some(param.name.clone());
                    break;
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
                        position = Some(format!("{}.{}", param.name, field.name));
                        break;
                    }
                }
            }
            let position = match position {
                Some(position) => position,
                None => {
                    let name = "__lampas_message_position".to_owned();
                    added_params.push(format!("metal::float4 {name} [[position]]"));
                    name
                }
            };
            InvocationCode::Fragment { position }
        }
        TraceStage::Compute | TraceStage::Object | TraceStage::Mesh => {
            let (expression, components) = match found
                .params
                .iter()
                .find(|param| param_has(param, "thread_position_in_grid").is_some())
            {
                Some(param) => (
                    param.name.clone(),
                    parse_builtin_components(source, &tokens, param),
                ),
                None => {
                    let name = "__lampas_message_grid".to_owned();
                    added_params.push(format!("metal::uint3 {name} [[thread_position_in_grid]]"));
                    (name, 3)
                }
            };
            InvocationCode::Grid {
                expression,
                components,
            }
        }
        TraceStage::Tile => {
            if found.qualifier == TraceStage::Fragment {
                let position = match found
                    .params
                    .iter()
                    .find(|param| param_has(param, "pixel_position_in_tile").is_some())
                {
                    Some(param) => param.name.clone(),
                    None => {
                        let name = "__lampas_message_tile".to_owned();
                        added_params
                            .push(format!("metal::uint2 {name} [[pixel_position_in_tile]]"));
                        name
                    }
                };
                InvocationCode::Tile { position }
            } else {
                let (expression, components) = match found
                    .params
                    .iter()
                    .find(|param| param_has(param, "thread_position_in_grid").is_some())
                {
                    Some(param) => (
                        param.name.clone(),
                        parse_builtin_components(source, &tokens, param),
                    ),
                    None => {
                        let name = "__lampas_message_grid".to_owned();
                        added_params
                            .push(format!("metal::uint3 {name} [[thread_position_in_grid]]"));
                        (name, 3)
                    }
                };
                InvocationCode::Grid {
                    expression,
                    components,
                }
            }
        }
        _ => unreachable!("stage validated above"),
    };

    let mut sites = Vec::with_capacity(calls.len());
    let mut edits: Vec<(usize, usize, String)> = Vec::new();
    edits.push((0, 0, "#include <metal_stdlib>\n".to_owned()));
    let param_insertion = if found.params.is_empty() {
        added_params.join(", ")
    } else {
        format!(", {}", added_params.join(", "))
    };
    edits.push((
        tokens[found.param_close].start,
        tokens[found.param_close].start,
        param_insertion,
    ));
    edits.push((
        tokens[found.body_open].end,
        tokens[found.body_open].end,
        "\n  device metal::atomic_uint* __lampas_message_atomic = reinterpret_cast<device metal::atomic_uint*>(__lampas_message_buffer);\n"
            .to_owned(),
    ));
    for (site_index, call) in calls.iter().enumerate() {
        let site = config
            .site_base
            .checked_add(sites.len() as u32)
            .ok_or(Error::MessageFormat(
                "shader message site overflow".to_owned(),
            ))?;
        let payload: u32 = call
            .arguments
            .iter()
            .map(|argument| argument.argument.words())
            .sum();
        if payload > MAX_PAYLOAD_WORDS {
            return Err(Error::MessageFormat(format!(
                "os_log site {site} payload exceeds {MAX_PAYLOAD_WORDS} words"
            )));
        }
        sites.push(MessageSite {
            site,
            stage: config.stage.shader_stage(),
            format: call.format.clone(),
            arguments: call
                .arguments
                .iter()
                .map(|argument| argument.argument)
                .collect(),
        });
        let original = &source[call.statement_start..call.statement_end];
        let mut replacement = String::new();
        emit_site_code(
            &mut replacement,
            site_index,
            site,
            config.capacity,
            &invocation,
            call,
            original,
        )?;
        edits.push((call.statement_start, call.statement_end, replacement));
    }
    edits.sort_by_key(|edit| (edit.0, edit.1));
    let mut output = String::with_capacity(
        source.len() + edits.iter().map(|(_, _, text)| text.len()).sum::<usize>(),
    );
    let mut cursor = 0usize;
    for (start, end, text) in edits {
        if start < cursor {
            return Err(Error::MslMalformed("overlapping instrumentation edits"));
        }
        output.push_str(&source[cursor..start]);
        output.push_str(&text);
        cursor = end;
    }
    output.push_str(&source[cursor..]);
    Ok(Instrumented {
        source: output,
        sites,
        buffer_index,
    })
}
