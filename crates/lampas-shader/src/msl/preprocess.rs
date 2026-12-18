use std::borrow::Cow;
use std::collections::HashMap;

use crate::error::{Error, Result};

use super::CompileOptions;

const MAX_EXPANSION_DEPTH: usize = 64;
pub(crate) const DEFAULT_METAL_VERSION: u32 = 410;

struct MacroDef {
    params: Option<Vec<String>>,
    body: String,
}

struct Conditional {
    parent_active: bool,
    taken: bool,
    active: bool,
    seen_else: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum ExprToken {
    Ident(String),
    Number(i64),
    Op(Op),
    LParen,
    RParen,
    Comma,
    Question,
    Colon,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Op {
    Plus,
    Minus,
    Not,
    Tilde,
    Mul,
    Div,
    Mod,
    Shl,
    Shr,
    Lt,
    Le,
    Gt,
    Ge,
    Eq,
    Ne,
    BitAnd,
    BitXor,
    BitOr,
    And,
    Or,
}

#[derive(Clone, Copy)]
enum Unary {
    Plus,
    Minus,
    Not,
    BitNot,
}

#[derive(Clone, Copy)]
enum Binary {
    Mul,
    Div,
    Mod,
    Add,
    Sub,
    Shl,
    Shr,
    Lt,
    Le,
    Gt,
    Ge,
    Eq,
    Ne,
    BitAnd,
    BitXor,
    BitOr,
    And,
    Or,
}

enum Expr {
    Number(i64),
    Unary(Unary, Box<Expr>),
    Binary(Binary, Box<Expr>, Box<Expr>),
    Ternary(Box<Expr>, Box<Expr>, Box<Expr>),
}

fn malformed(message: &'static str) -> Error {
    Error::MslMalformed(message)
}

fn skip_space(bytes: &[u8], mut index: usize) -> usize {
    while index < bytes.len() && bytes[index].is_ascii_whitespace() {
        index += 1;
    }
    index
}

fn is_ident_start(byte: u8) -> bool {
    byte.is_ascii_alphabetic() || byte == b'_'
}

fn is_ident_continue(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

fn parse_ident(bytes: &[u8], mut index: usize) -> Option<(String, usize)> {
    index = skip_space(bytes, index);
    if index >= bytes.len() || !is_ident_start(bytes[index]) {
        return None;
    }
    let start = index;
    index += 1;
    while index < bytes.len() && is_ident_continue(bytes[index]) {
        index += 1;
    }
    let name = std::str::from_utf8(&bytes[start..index]).ok()?.to_owned();
    Some((name, index))
}

fn strip_directive_comments(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0usize;
    let mut quote: Option<u8> = None;
    while index < bytes.len() {
        let byte = bytes[index];
        if let Some(mark) = quote {
            out.push(byte);
            if byte == b'\\' && index + 1 < bytes.len() {
                out.push(bytes[index + 1]);
                index += 2;
                continue;
            }
            if byte == mark {
                quote = None;
            }
            index += 1;
            continue;
        }
        if byte == b'"' || byte == b'\'' {
            quote = Some(byte);
            out.push(byte);
            index += 1;
            continue;
        }
        if byte == b'/' && bytes.get(index + 1) == Some(&b'/') {
            while index < bytes.len() {
                out.push(b' ');
                index += 1;
            }
            break;
        }
        if byte == b'/' && bytes.get(index + 1) == Some(&b'*') {
            out.push(b' ');
            out.push(b' ');
            index += 2;
            while index < bytes.len() {
                if bytes[index] == b'*' && bytes.get(index + 1) == Some(&b'/') {
                    out.push(b' ');
                    out.push(b' ');
                    index += 2;
                    break;
                }
                out.push(b' ');
                index += 1;
            }
            continue;
        }
        out.push(byte);
        index += 1;
    }
    out
}

fn advance_comment_state(raw: &[u8], in_block: &mut bool) {
    let mut index = 0usize;
    let mut quote: Option<u8> = None;
    while index < raw.len() {
        let byte = raw[index];
        if let Some(mark) = quote {
            if byte == b'\\' {
                index += 2;
                continue;
            }
            if byte == mark || byte == b'\n' {
                quote = None;
            }
            index += 1;
            continue;
        }
        if *in_block {
            if byte == b'*' && raw.get(index + 1) == Some(&b'/') {
                *in_block = false;
                index += 2;
            } else {
                index += 1;
            }
            continue;
        }
        if byte == b'/' && raw.get(index + 1) == Some(&b'/') {
            while index < raw.len() && raw[index] != b'\n' {
                index += 1;
            }
            continue;
        }
        if byte == b'/' && raw.get(index + 1) == Some(&b'*') {
            *in_block = true;
            index += 2;
            continue;
        }
        if byte == b'"' || byte == b'\'' {
            quote = Some(byte);
        }
        index += 1;
    }
}

fn line_bounds(bytes: &[u8], start: usize) -> (usize, usize) {
    let mut index = start;
    while index < bytes.len() && bytes[index] != b'\n' {
        index += 1;
    }
    let content_end = if index > start && bytes[index - 1] == b'\r' {
        index - 1
    } else {
        index
    };
    let next = if index < bytes.len() {
        index + 1
    } else {
        index
    };
    (content_end, next)
}

fn logical_directive(bytes: &[u8], start: usize) -> (Vec<u8>, usize) {
    let mut content = Vec::new();
    let mut cursor = start;
    loop {
        let (end, next) = line_bounds(bytes, cursor);
        if end > cursor && bytes[end - 1] == b'\\' {
            content.extend_from_slice(&bytes[cursor..end - 1]);
            if next >= bytes.len() {
                return (content, next);
            }
            cursor = next;
        } else {
            content.extend_from_slice(&bytes[cursor..end]);
            return (content, next);
        }
    }
}

fn mask_range(output: &mut Option<Vec<u8>>, source: &[u8], start: usize, end: usize) {
    let bytes = output.get_or_insert_with(|| source.to_vec());
    for byte in &mut bytes[start..end] {
        if *byte != b'\n' && *byte != b'\r' {
            *byte = b' ';
        }
    }
}

fn tokenize_number(bytes: &[u8], start: usize) -> Result<(i64, usize)> {
    let mut index = start;
    let mut radix = 10u32;
    let mut digits_start = start;
    if bytes.get(index) == Some(&b'0') {
        match bytes.get(index + 1) {
            Some(b'x' | b'X') => {
                radix = 16;
                index += 2;
                digits_start = index;
            }
            Some(b'b' | b'B') => {
                radix = 2;
                index += 2;
                digits_start = index;
            }
            Some(b'0'..=b'7') => {
                radix = 8;
            }
            _ => {}
        }
    }
    while index < bytes.len() {
        let byte = bytes[index];
        let valid = match radix {
            16 => byte.is_ascii_hexdigit(),
            8 => matches!(byte, b'0'..=b'7'),
            2 => matches!(byte, b'0' | b'1'),
            _ => byte.is_ascii_digit(),
        };
        if !valid {
            break;
        }
        index += 1;
    }
    if index == digits_start {
        return Err(malformed("invalid preprocessor number"));
    }
    let digits = std::str::from_utf8(&bytes[digits_start..index])
        .map_err(|_| malformed("invalid preprocessor number"))?;
    let value = i128::from_str_radix(digits, radix)
        .map_err(|_| malformed("invalid preprocessor number"))?;
    let mut suffix = 0usize;
    while index < bytes.len() && matches!(bytes[index], b'u' | b'U' | b'l' | b'L') {
        index += 1;
        suffix += 1;
    }
    if suffix > 3 {
        return Err(malformed("invalid preprocessor number"));
    }
    if index < bytes.len() && (bytes[index].is_ascii_alphanumeric() || bytes[index] == b'_') {
        return Err(malformed("invalid preprocessor number"));
    }
    Ok((value as i64, index))
}

fn tokenize_expression(bytes: &[u8]) -> Result<Vec<ExprToken>> {
    let mut tokens = Vec::new();
    let mut index = 0usize;
    while index < bytes.len() {
        let byte = bytes[index];
        if byte.is_ascii_whitespace() {
            index += 1;
            continue;
        }
        if byte == b'/' && bytes.get(index + 1) == Some(&b'/') {
            while index < bytes.len() && bytes[index] != b'\n' {
                index += 1;
            }
            continue;
        }
        if byte == b'/' && bytes.get(index + 1) == Some(&b'*') {
            index += 2;
            while index + 1 < bytes.len() && !(bytes[index] == b'*' && bytes[index + 1] == b'/') {
                index += 1;
            }
            if index + 1 >= bytes.len() {
                return Err(malformed("unterminated preprocessor comment"));
            }
            index += 2;
            continue;
        }
        if is_ident_start(byte) {
            let start = index;
            index += 1;
            while index < bytes.len() && is_ident_continue(bytes[index]) {
                index += 1;
            }
            let name = std::str::from_utf8(&bytes[start..index])
                .map_err(|_| malformed("invalid preprocessor identifier"))?;
            tokens.push(ExprToken::Ident(name.to_owned()));
            continue;
        }
        if byte.is_ascii_digit() {
            let (value, next) = tokenize_number(bytes, index)?;
            tokens.push(ExprToken::Number(value));
            index = next;
            continue;
        }
        if byte == b'\'' {
            let mut cursor = index + 1;
            if cursor >= bytes.len() {
                return Err(malformed("unterminated preprocessor character literal"));
            }
            let value = if bytes[cursor] == b'\\' {
                cursor += 1;
                let escaped = *bytes
                    .get(cursor)
                    .ok_or_else(|| malformed("unterminated preprocessor character literal"))?;
                cursor += 1;
                match escaped {
                    b'n' => b'\n',
                    b't' => b'\t',
                    b'r' => b'\r',
                    b'0' => 0,
                    other => other,
                }
            } else {
                let value = bytes[cursor];
                cursor += 1;
                value
            };
            if bytes.get(cursor) != Some(&b'\'') {
                return Err(malformed("invalid preprocessor character literal"));
            }
            tokens.push(ExprToken::Number(i64::from(value)));
            index = cursor + 1;
            continue;
        }
        let two = bytes.get(index + 1).copied();
        let pair = match (byte, two) {
            (b'&', Some(b'&')) => Some(Op::And),
            (b'|', Some(b'|')) => Some(Op::Or),
            (b'=', Some(b'=')) => Some(Op::Eq),
            (b'!', Some(b'=')) => Some(Op::Ne),
            (b'<', Some(b'=')) => Some(Op::Le),
            (b'>', Some(b'=')) => Some(Op::Ge),
            (b'<', Some(b'<')) => Some(Op::Shl),
            (b'>', Some(b'>')) => Some(Op::Shr),
            _ => None,
        };
        if let Some(op) = pair {
            tokens.push(ExprToken::Op(op));
            index += 2;
            continue;
        }
        let token = match byte {
            b'(' => ExprToken::LParen,
            b')' => ExprToken::RParen,
            b',' => ExprToken::Comma,
            b'?' => ExprToken::Question,
            b':' => ExprToken::Colon,
            b'+' => ExprToken::Op(Op::Plus),
            b'-' => ExprToken::Op(Op::Minus),
            b'!' => ExprToken::Op(Op::Not),
            b'~' => ExprToken::Op(Op::Tilde),
            b'*' => ExprToken::Op(Op::Mul),
            b'/' => ExprToken::Op(Op::Div),
            b'%' => ExprToken::Op(Op::Mod),
            b'<' => ExprToken::Op(Op::Lt),
            b'>' => ExprToken::Op(Op::Gt),
            b'&' => ExprToken::Op(Op::BitAnd),
            b'^' => ExprToken::Op(Op::BitXor),
            b'|' => ExprToken::Op(Op::BitOr),
            _ => return Err(malformed("invalid preprocessor expression")),
        };
        tokens.push(token);
        index += 1;
    }
    Ok(tokens)
}

fn split_macro_args(tokens: &[ExprToken], open: usize) -> Result<(Vec<Vec<ExprToken>>, usize)> {
    let mut args = Vec::new();
    let mut current = Vec::new();
    let mut depth = 0usize;
    let mut index = open + 1;
    if tokens.get(index) == Some(&ExprToken::RParen) {
        return Ok((args, index + 1));
    }
    while index < tokens.len() {
        match &tokens[index] {
            ExprToken::LParen => {
                depth += 1;
                current.push(tokens[index].clone());
            }
            ExprToken::RParen => {
                if depth == 0 {
                    args.push(std::mem::take(&mut current));
                    return Ok((args, index + 1));
                }
                depth -= 1;
                current.push(tokens[index].clone());
            }
            ExprToken::Comma if depth == 0 => {
                args.push(std::mem::take(&mut current));
            }
            token => current.push(token.clone()),
        }
        index += 1;
    }
    Err(malformed("unterminated preprocessor macro invocation"))
}

fn expand_tokens(
    tokens: &[ExprToken],
    macros: &HashMap<String, MacroDef>,
    disabled: &mut Vec<String>,
) -> Result<Vec<ExprToken>> {
    if disabled.len() > MAX_EXPANSION_DEPTH {
        return Err(malformed("preprocessor macro expansion too deep"));
    }
    let mut out = Vec::new();
    let mut index = 0usize;
    while index < tokens.len() {
        let ExprToken::Ident(name) = &tokens[index] else {
            out.push(tokens[index].clone());
            index += 1;
            continue;
        };
        if name == "defined" {
            let mut cursor = index + 1;
            let parenthesized = tokens.get(cursor) == Some(&ExprToken::LParen);
            if parenthesized {
                cursor += 1;
            }
            let Some(ExprToken::Ident(target)) = tokens.get(cursor) else {
                return Err(malformed("defined requires an identifier"));
            };
            cursor += 1;
            if parenthesized {
                if tokens.get(cursor) != Some(&ExprToken::RParen) {
                    return Err(malformed("defined requires a closing parenthesis"));
                }
                cursor += 1;
            }
            out.push(ExprToken::Number(i64::from(macros.contains_key(target))));
            index = cursor;
            continue;
        }
        let Some(definition) = macros.get(name) else {
            out.push(tokens[index].clone());
            index += 1;
            continue;
        };
        if disabled.contains(name) {
            out.push(tokens[index].clone());
            index += 1;
            continue;
        }
        if let Some(params) = &definition.params {
            if tokens.get(index + 1) != Some(&ExprToken::LParen) {
                out.push(tokens[index].clone());
                index += 1;
                continue;
            }
            let (args, next) = split_macro_args(tokens, index + 1)?;
            if args.len() != params.len()
                || (args.len() == 1 && params.is_empty() && args[0].is_empty())
            {
                return Err(malformed("preprocessor macro argument count mismatch"));
            }
            let body = tokenize_expression(definition.body.as_bytes())?;
            let mut substituted = Vec::with_capacity(body.len());
            for token in body {
                if let ExprToken::Ident(identifier) = &token
                    && let Some(position) = params.iter().position(|param| param == identifier)
                {
                    substituted.extend(args[position].iter().cloned());
                } else {
                    substituted.push(token);
                }
            }
            disabled.push(name.clone());
            let expanded = expand_tokens(&substituted, macros, disabled)?;
            disabled.pop();
            out.extend(expanded);
            index = next;
            continue;
        }
        let body = tokenize_expression(definition.body.as_bytes())?;
        disabled.push(name.clone());
        let expanded = expand_tokens(&body, macros, disabled)?;
        disabled.pop();
        out.extend(expanded);
        index += 1;
    }
    Ok(out)
}

struct Parser<'a> {
    tokens: &'a [ExprToken],
    position: usize,
}

impl<'a> Parser<'a> {
    fn peek(&self) -> Option<&ExprToken> {
        self.tokens.get(self.position)
    }

    fn next(&mut self) -> Result<ExprToken> {
        let token = self
            .tokens
            .get(self.position)
            .cloned()
            .ok_or_else(|| malformed("unexpected end of preprocessor expression"))?;
        self.position += 1;
        Ok(token)
    }

    fn parse_ternary(&mut self) -> Result<Expr> {
        let condition = self.parse_binary(1)?;
        if self.peek() == Some(&ExprToken::Question) {
            self.position += 1;
            let then = self.parse_ternary()?;
            if self.next()? != ExprToken::Colon {
                return Err(malformed("preprocessor conditional is missing ':'"));
            }
            let otherwise = self.parse_ternary()?;
            return Ok(Expr::Ternary(
                Box::new(condition),
                Box::new(then),
                Box::new(otherwise),
            ));
        }
        Ok(condition)
    }

    fn parse_binary(&mut self, min_precedence: u8) -> Result<Expr> {
        let mut left = self.parse_unary()?;
        while let Some((binary, precedence)) = self.peek().and_then(|token| match token {
            ExprToken::Op(Op::Or) => Some((Binary::Or, 1)),
            ExprToken::Op(Op::And) => Some((Binary::And, 2)),
            ExprToken::Op(Op::BitOr) => Some((Binary::BitOr, 3)),
            ExprToken::Op(Op::BitXor) => Some((Binary::BitXor, 4)),
            ExprToken::Op(Op::BitAnd) => Some((Binary::BitAnd, 5)),
            ExprToken::Op(Op::Eq) => Some((Binary::Eq, 6)),
            ExprToken::Op(Op::Ne) => Some((Binary::Ne, 6)),
            ExprToken::Op(Op::Lt) => Some((Binary::Lt, 7)),
            ExprToken::Op(Op::Le) => Some((Binary::Le, 7)),
            ExprToken::Op(Op::Gt) => Some((Binary::Gt, 7)),
            ExprToken::Op(Op::Ge) => Some((Binary::Ge, 7)),
            ExprToken::Op(Op::Shl) => Some((Binary::Shl, 8)),
            ExprToken::Op(Op::Shr) => Some((Binary::Shr, 8)),
            ExprToken::Op(Op::Plus) => Some((Binary::Add, 9)),
            ExprToken::Op(Op::Minus) => Some((Binary::Sub, 9)),
            ExprToken::Op(Op::Mul) => Some((Binary::Mul, 10)),
            ExprToken::Op(Op::Div) => Some((Binary::Div, 10)),
            ExprToken::Op(Op::Mod) => Some((Binary::Mod, 10)),
            _ => None,
        }) {
            if precedence < min_precedence {
                break;
            }
            self.position += 1;
            let right = self.parse_binary(precedence + 1)?;
            left = Expr::Binary(binary, Box::new(left), Box::new(right));
        }
        Ok(left)
    }

    fn parse_unary(&mut self) -> Result<Expr> {
        if let Some(ExprToken::Op(op)) = self.peek()
            && let Some(unary) = match op {
                Op::Plus => Some(Unary::Plus),
                Op::Minus => Some(Unary::Minus),
                Op::Not => Some(Unary::Not),
                Op::Tilde => Some(Unary::BitNot),
                _ => None,
            }
        {
            self.position += 1;
            let operand = self.parse_unary()?;
            return Ok(Expr::Unary(unary, Box::new(operand)));
        }
        self.parse_primary()
    }

    fn parse_primary(&mut self) -> Result<Expr> {
        match self.next()? {
            ExprToken::Number(value) => Ok(Expr::Number(value)),
            ExprToken::Ident(_) => Ok(Expr::Number(0)),
            ExprToken::LParen => {
                let value = self.parse_ternary()?;
                if self.next()? != ExprToken::RParen {
                    return Err(malformed("preprocessor expression is missing ')'"));
                }
                Ok(value)
            }
            _ => Err(malformed("unexpected token in preprocessor expression")),
        }
    }
}

impl Expr {
    fn evaluate(&self) -> Result<i64> {
        match self {
            Self::Number(value) => Ok(*value),
            Self::Unary(op, operand) => {
                let value = operand.evaluate()?;
                Ok(match op {
                    Unary::Plus => value,
                    Unary::Minus => value.wrapping_neg(),
                    Unary::Not => i64::from(value == 0),
                    Unary::BitNot => !value,
                })
            }
            Self::Ternary(condition, then, otherwise) => {
                if condition.evaluate()? != 0 {
                    then.evaluate()
                } else {
                    otherwise.evaluate()
                }
            }
            Self::Binary(Binary::And, left, right) => {
                if left.evaluate()? == 0 {
                    Ok(0)
                } else {
                    Ok(i64::from(right.evaluate()? != 0))
                }
            }
            Self::Binary(Binary::Or, left, right) => {
                if left.evaluate()? != 0 {
                    Ok(1)
                } else {
                    Ok(i64::from(right.evaluate()? != 0))
                }
            }
            Self::Binary(op, left, right) => {
                let left = left.evaluate()?;
                let right = right.evaluate()?;
                let value = match op {
                    Binary::Mul => left.wrapping_mul(right),
                    Binary::Div => {
                        if right == 0 {
                            return Err(malformed("division by zero in preprocessor expression"));
                        }
                        left.wrapping_div(right)
                    }
                    Binary::Mod => {
                        if right == 0 {
                            return Err(malformed("division by zero in preprocessor expression"));
                        }
                        left.wrapping_rem(right)
                    }
                    Binary::Add => left.wrapping_add(right),
                    Binary::Sub => left.wrapping_sub(right),
                    Binary::Shl => left.wrapping_shl(right as u32),
                    Binary::Shr => left.wrapping_shr(right as u32),
                    Binary::Lt => i64::from(left < right),
                    Binary::Le => i64::from(left <= right),
                    Binary::Gt => i64::from(left > right),
                    Binary::Ge => i64::from(left >= right),
                    Binary::Eq => i64::from(left == right),
                    Binary::Ne => i64::from(left != right),
                    Binary::BitAnd => left & right,
                    Binary::BitXor => left ^ right,
                    Binary::BitOr => left | right,
                    Binary::And | Binary::Or => unreachable!("handled above"),
                };
                Ok(value)
            }
        }
    }
}

fn evaluate_expression(expression: &[u8], macros: &HashMap<String, MacroDef>) -> Result<bool> {
    let tokens = tokenize_expression(expression)?;
    if tokens.is_empty() {
        return Err(malformed("empty preprocessor expression"));
    }
    let expanded = expand_tokens(&tokens, macros, &mut Vec::new())?;
    if expanded.is_empty() {
        return Err(malformed("empty preprocessor expression"));
    }
    let mut parser = Parser {
        tokens: &expanded,
        position: 0,
    };
    let expression = parser.parse_ternary()?;
    if parser.position != expanded.len() {
        return Err(malformed("unexpected token in preprocessor expression"));
    }
    Ok(expression.evaluate()? != 0)
}

fn parse_define(rest: &[u8], macros: &mut HashMap<String, MacroDef>) -> Result<()> {
    let Some((name, mut cursor)) = parse_ident(rest, 0) else {
        return Err(malformed("preprocessor define is missing a name"));
    };
    if rest.get(cursor) == Some(&b'(') {
        cursor += 1;
        let mut params = Vec::new();
        loop {
            cursor = skip_space(rest, cursor);
            if rest.get(cursor) == Some(&b')') {
                cursor += 1;
                break;
            }
            if rest[cursor..].starts_with(b"...") {
                params.push("__VA_ARGS__".to_owned());
                cursor += 3;
            } else {
                let Some((param, next)) = parse_ident(rest, cursor) else {
                    return Err(malformed("invalid preprocessor macro parameter"));
                };
                params.push(param);
                cursor = next;
            }
            cursor = skip_space(rest, cursor);
            match rest.get(cursor) {
                Some(b',') => cursor += 1,
                Some(b')') => {
                    cursor += 1;
                    break;
                }
                _ => return Err(malformed("invalid preprocessor macro parameter list")),
            }
        }
        let body = std::str::from_utf8(&rest[skip_space(rest, cursor)..])
            .map_err(|_| malformed("preprocessor macro body is not UTF-8"))?
            .trim_end()
            .to_owned();
        macros.insert(
            name,
            MacroDef {
                params: Some(params),
                body,
            },
        );
    } else {
        let body = std::str::from_utf8(&rest[skip_space(rest, cursor)..])
            .map_err(|_| malformed("preprocessor macro body is not UTF-8"))?
            .trim_end()
            .to_owned();
        macros.insert(name, MacroDef { params: None, body });
    }
    Ok(())
}

fn parse_undef(rest: &[u8], macros: &mut HashMap<String, MacroDef>) -> Result<()> {
    let Some((name, _)) = parse_ident(rest, 0) else {
        return Err(malformed("preprocessor undef is missing a name"));
    };
    macros.remove(&name);
    Ok(())
}

fn parse_macro_name(rest: &[u8]) -> Result<String> {
    parse_ident(rest, 0)
        .map(|(name, _)| name)
        .ok_or_else(|| malformed("preprocessor conditional is missing a name"))
}

pub(crate) fn preprocess<'a>(source: &'a str, options: &CompileOptions) -> Result<Cow<'a, str>> {
    let bytes = source.as_bytes();
    let mut output: Option<Vec<u8>> = None;
    let mut macros: HashMap<String, MacroDef> = HashMap::new();
    macros.insert(
        "__METAL__".to_owned(),
        MacroDef {
            params: None,
            body: "1".to_owned(),
        },
    );
    macros.insert(
        "__METAL_VERSION__".to_owned(),
        MacroDef {
            params: None,
            body: options
                .language_version
                .unwrap_or(DEFAULT_METAL_VERSION)
                .to_string(),
        },
    );
    let mut seen_macros = std::collections::HashSet::new();
    for (name, value) in &options.macros {
        let name_bytes = name.as_bytes();
        if name_bytes.is_empty()
            || !is_ident_start(name_bytes[0])
            || !name_bytes[1..].iter().all(|byte| is_ident_continue(*byte))
        {
            return Err(malformed("preprocessor macro name is invalid"));
        }
        if !seen_macros.insert(name.as_str()) {
            return Err(malformed("preprocessor macro is defined more than once"));
        }
        if value.contains(['\n', '\r']) {
            return Err(malformed("preprocessor macro value contains a newline"));
        }
        macros.insert(
            name.clone(),
            MacroDef {
                params: None,
                body: value.clone(),
            },
        );
    }
    let mut stack: Vec<Conditional> = Vec::new();
    let mut in_block_comment = false;
    let mut index = 0usize;
    while index < bytes.len() {
        let line_start = index;
        let (content_end, _) = line_bounds(bytes, line_start);
        let mut cursor = line_start;
        while cursor < content_end
            && matches!(bytes[cursor], b' ' | b'\t' | b'\x0b' | b'\x0c' | b'\r')
        {
            cursor += 1;
        }
        let directive = !in_block_comment && cursor < content_end && bytes[cursor] == b'#';
        let active = stack.last().is_none_or(|frame| frame.active);
        if !directive {
            index = line_bounds(bytes, line_start).1;
            if !active {
                mask_range(&mut output, bytes, line_start, index);
            }
            advance_comment_state(&bytes[line_start..index], &mut in_block_comment);
            continue;
        }
        let (logical, next) = logical_directive(bytes, line_start);
        let stripped = strip_directive_comments(&logical);
        let mut position = skip_space(&stripped, 0);
        if stripped.get(position) != Some(&b'#') {
            return Err(malformed("invalid preprocessor directive"));
        }
        position += 1;
        position = skip_space(&stripped, position);
        let word_start = position;
        while position < stripped.len() && is_ident_continue(stripped[position]) {
            position += 1;
        }
        let word = std::str::from_utf8(&stripped[word_start..position])
            .map_err(|_| malformed("invalid preprocessor directive"))?;
        let rest = &stripped[skip_space(&stripped, position)..];
        let mut conditional = false;
        let mut keep = active;
        match word {
            "if" => {
                conditional = true;
                let parent_active = active;
                let condition = if parent_active {
                    evaluate_expression(rest, &macros)?
                } else {
                    false
                };
                stack.push(Conditional {
                    parent_active,
                    taken: condition,
                    active: parent_active && condition,
                    seen_else: false,
                });
            }
            "ifdef" | "ifndef" => {
                conditional = true;
                let parent_active = active;
                let name = parse_macro_name(rest)?;
                let defined = macros.contains_key(&name);
                let condition = if word == "ifdef" { defined } else { !defined };
                stack.push(Conditional {
                    parent_active,
                    taken: condition,
                    active: parent_active && condition,
                    seen_else: false,
                });
            }
            "elif" => {
                conditional = true;
                let Some(frame) = stack.last_mut() else {
                    return Err(malformed("preprocessor elif without if"));
                };
                if frame.seen_else {
                    return Err(malformed("preprocessor elif after else"));
                }
                let condition = if frame.parent_active && !frame.taken {
                    evaluate_expression(rest, &macros)?
                } else {
                    false
                };
                frame.taken |= condition;
                frame.active = frame.parent_active && condition;
            }
            "else" => {
                conditional = true;
                let Some(frame) = stack.last_mut() else {
                    return Err(malformed("preprocessor else without if"));
                };
                if frame.seen_else {
                    return Err(malformed("duplicate preprocessor else"));
                }
                frame.seen_else = true;
                frame.active = frame.parent_active && !frame.taken;
                frame.taken = true;
            }
            "endif" => {
                conditional = true;
                if stack.pop().is_none() {
                    return Err(malformed("preprocessor endif without if"));
                }
            }
            "define" => {
                keep = active;
                if active {
                    parse_define(rest, &mut macros)?;
                }
            }
            "undef" => {
                keep = active;
                if active {
                    parse_undef(rest, &mut macros)?;
                }
            }
            _ => {
                keep = active;
            }
        }
        index = next;
        if conditional || !keep {
            mask_range(&mut output, bytes, line_start, index);
        }
        advance_comment_state(&bytes[line_start..index], &mut in_block_comment);
    }
    if !stack.is_empty() {
        return Err(malformed("unterminated preprocessor conditional"));
    }
    match output {
        None => Ok(Cow::Borrowed(source)),
        Some(bytes) => {
            Ok(Cow::Owned(String::from_utf8(bytes).map_err(|_| {
                malformed("preprocessor output is not UTF-8")
            })?))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(source: &str) -> String {
        preprocess(source, &CompileOptions::default())
            .unwrap()
            .into_owned()
    }

    fn run_with(source: &str, options: &CompileOptions) -> String {
        preprocess(source, options).unwrap().into_owned()
    }

    #[test]
    fn preprocess_selects_active_branches_and_masks_directives() {
        let source = "\
#define LEVEL 2
#if LEVEL >= 3
alpha
#elif LEVEL == 2 && defined(LEVEL)
beta
#else
gamma
#endif
#ifndef MISSING
delta
#endif
";
        let output = run(source);
        assert_eq!(output.len(), source.len());
        assert!(!output.contains("alpha"));
        assert!(output.contains("beta"));
        assert!(!output.contains("gamma"));
        assert!(output.contains("delta"));
        assert!(output.contains("#define LEVEL 2"));
        assert!(!output.contains("#if"));
        assert!(!output.contains("#elif"));
        assert!(!output.contains("#endif"));
    }

    #[test]
    fn preprocess_expands_object_and_function_macros() {
        let source = "\
#define SCALE(x) ((x) * 2)
#define BASE 3
#if SCALE(BASE) == 6 && (1 ? 4 : 0) == 4 && 010 == 8
selected
#endif
";
        let output = run(source);
        assert!(output.contains("selected"));
    }

    #[test]
    fn preprocess_ignores_directives_in_comments_and_tracks_else_chains() {
        let source = "\
/*
#if 0
*/
#if 0
one
#elif 1
two
#elif 1
three
#else
four
#endif
selected
";
        let output = run(source);
        assert!(!output.contains("one"));
        assert!(output.contains("two"));
        assert!(!output.contains("three"));
        assert!(!output.contains("four"));
        assert!(output.contains("selected"));
    }

    #[test]
    fn preprocess_rejects_malformed_conditionals() {
        assert!(preprocess("#if 1\nvalue\n", &CompileOptions::default()).is_err());
        assert!(preprocess("#else\nvalue\n#endif\n", &CompileOptions::default()).is_err());
        assert!(preprocess("#if 1 / 0\nvalue\n#endif\n", &CompileOptions::default()).is_err());
        assert!(
            preprocess(
                "#if 1\nvalue\n#else\n#else\n#endif\n",
                &CompileOptions::default()
            )
            .is_err()
        );
    }

    #[test]
    fn preprocess_applies_compile_options() {
        let source = "\
#if __METAL_VERSION__ >= 300 && FEATURE == 7 && !defined(DISABLED)
selected
#endif
#ifdef COUNT
counted
#endif
";
        let options = CompileOptions {
            language_version: Some(310),
            macros: vec![
                ("FEATURE".to_owned(), "7".to_owned()),
                ("COUNT".to_owned(), "1".to_owned()),
            ],
        };
        let output = run_with(source, &options);
        assert!(output.contains("selected"));
        assert!(output.contains("counted"));
        assert!(!output.contains("#define FEATURE"));
        let old = CompileOptions {
            language_version: Some(200),
            macros: vec![
                ("FEATURE".to_owned(), "7".to_owned()),
                ("DISABLED".to_owned(), String::new()),
            ],
        };
        let output = run_with(source, &old);
        assert!(!output.contains("selected"));
        assert!(!output.contains("counted"));
        assert!(
            preprocess(
                "#ifdef EMPTY\nempty\n#endif\n",
                &CompileOptions {
                    language_version: None,
                    macros: vec![("EMPTY".to_owned(), String::new())],
                }
            )
            .is_ok_and(|output| output.contains("empty"))
        );
        assert!(
            preprocess(
                "#if EMPTY\nempty\n#endif\n",
                &CompileOptions {
                    language_version: None,
                    macros: vec![("EMPTY".to_owned(), String::new())],
                }
            )
            .is_err()
        );
        assert!(
            preprocess(
                "value",
                &CompileOptions {
                    language_version: None,
                    macros: vec![("bad name".to_owned(), "1".to_owned())],
                }
            )
            .is_err()
        );
        assert!(
            preprocess(
                "value",
                &CompileOptions {
                    language_version: None,
                    macros: vec![
                        ("DUP".to_owned(), "1".to_owned()),
                        ("DUP".to_owned(), "2".to_owned()),
                    ],
                }
            )
            .is_err()
        );
    }
}
