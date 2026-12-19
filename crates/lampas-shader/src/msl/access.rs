use std::collections::{BTreeSet, HashMap};

use crate::access::{AccessSet, Binding, BindingClass};
use crate::trace::TraceStage;

use super::{CompileOptions, Token, find_function, lex, param_has, preprocess};

fn is_assignment(text: &str) -> bool {
    matches!(
        text,
        "=" | "+=" | "-=" | "*=" | "/=" | "%=" | "&=" | "|=" | "^=" | "<<=" | ">>="
    )
}

fn lvalue_start(source: &str, tokens: &[Token], assignment: usize, start: usize) -> usize {
    let mut paren = 0i32;
    let mut bracket = 0i32;
    let mut index = assignment;
    while index > start {
        index -= 1;
        let text = tokens[index].text(source);
        if text == "]" {
            bracket += 1;
            continue;
        }
        if text == "[" {
            if bracket > 0 {
                bracket -= 1;
                continue;
            }
            return index + 1;
        }
        if text == ")" {
            if bracket > 0 {
                continue;
            }
            if paren > 0 {
                paren -= 1;
                continue;
            }
            return index + 1;
        }
        if text == "(" {
            if paren > 0 {
                paren -= 1;
                continue;
            }
            return index + 1;
        }
        if paren == 0
            && bracket == 0
            && matches!(
                text,
                ";" | "{"
                    | "}"
                    | ":"
                    | ","
                    | "return"
                    | "if"
                    | "else"
                    | "for"
                    | "while"
                    | "do"
                    | "switch"
            )
        {
            return index + 1;
        }
    }
    start
}

fn writes_through_lvalue(
    source: &str,
    tokens: &[Token],
    occurrence: usize,
    start: usize,
    end: usize,
) -> bool {
    let mut cursor = occurrence;
    while cursor < end {
        let text = tokens[cursor].text(source);
        if matches!(text, ";" | "}" | "{") {
            break;
        }
        if tokens[cursor].kind == super::TokenKind::Punct
            && is_assignment(text)
            && cursor > occurrence
        {
            let lvalue = lvalue_start(source, tokens, cursor, start);
            if occurrence >= lvalue && occurrence < cursor {
                return true;
            }
        }
        cursor += 1;
    }
    false
}

pub(crate) fn binding_access(
    source: &str,
    function: &str,
    options: &CompileOptions,
) -> Option<AccessSet> {
    let processed = preprocess::preprocess(source, options).ok()?;
    let source = processed.as_ref();
    let tokens = lex(source).ok()?;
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
            Err(crate::Error::MslMalformed(_)) => return None,
            Err(_) => {}
        }
    }
    let found = found?;
    let mut names = HashMap::new();
    for param in &found.params {
        if let Some(attribute) = param_has(param, "buffer") {
            let index = attribute.numbers.first().copied().unwrap_or(0);
            names.insert(
                param.name.clone(),
                Binding::new(BindingClass::Buffer, 0, index),
            );
        } else if let Some(attribute) = param_has(param, "texture") {
            let index = attribute.numbers.first().copied().unwrap_or(0);
            names.insert(
                param.name.clone(),
                Binding::new(BindingClass::Texture, 0, index),
            );
        }
    }
    if names.is_empty() {
        return Some(AccessSet::complete(BTreeSet::new(), BTreeSet::new()));
    }
    let start = found.body_open + 1;
    let end = found.body_close.min(tokens.len());
    let mut reads = BTreeSet::new();
    let mut writes = BTreeSet::new();
    let mut complete = true;
    for index in start..end {
        if tokens[index].kind != super::TokenKind::Ident {
            continue;
        }
        let text = tokens[index].text(source);
        let Some(binding) = names.get(text) else {
            continue;
        };
        let next = index + 1;
        let next_text = tokens
            .get(next)
            .filter(|_| next < end)
            .map(|token| token.text(source));
        if matches!(next_text, Some("." | "->")) {
            let method = tokens
                .get(next + 1)
                .filter(|_| next + 1 < end)
                .map(|token| token.text(source));
            if let Some(method) = method {
                if matches!(method, "write" | "store")
                    || method.starts_with("atomic_store")
                    || method.starts_with("atomic_exchange")
                    || method.starts_with("atomic_fetch")
                {
                    writes.insert(*binding);
                } else {
                    reads.insert(*binding);
                }
            } else {
                reads.insert(*binding);
            }
            continue;
        }
        if matches!(next_text, Some("++" | "--")) {
            writes.insert(*binding);
            continue;
        }
        if let Some(previous) = index.checked_sub(1).filter(|cursor| *cursor >= start)
            && matches!(tokens[previous].text(source), "++" | "--")
        {
            writes.insert(*binding);
            continue;
        }
        if writes_through_lvalue(source, &tokens, index, start, end) {
            writes.insert(*binding);
            continue;
        }
        if let Some(previous) = index.checked_sub(1).filter(|cursor| *cursor >= start)
            && matches!(tokens[previous].text(source), "(" | "," | "&")
        {
            complete = false;
        }
        reads.insert(*binding);
    }
    Some(AccessSet {
        reads,
        writes,
        read_ranges: BTreeSet::new(),
        write_ranges: BTreeSet::new(),
        complete,
    })
}
