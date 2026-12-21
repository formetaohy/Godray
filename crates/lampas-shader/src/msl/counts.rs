use std::collections::BTreeSet;

use crate::counts::Plan;
use crate::error::{Error, Result};
use crate::trace::TraceStage;

use super::{
    Param, Token, TokenKind, choose_buffer_index, find_function, find_matching, lex,
    normalize_statement,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Config {
    pub function: String,
    pub stage: TraceStage,
    pub reserved_buffers: Vec<u32>,
}

#[derive(Clone, Debug)]
pub struct Instrumented {
    pub source: String,
    pub plan: Plan,
    pub buffer_index: u32,
}

pub(crate) struct PendingBlock {
    pub(crate) start: usize,
    pub(crate) instructions: Vec<String>,
    pub(crate) spans: Vec<(usize, usize)>,
}

pub(crate) struct ParsedBody {
    pub(crate) blocks: Vec<PendingBlock>,
    pub(crate) wrappers: Vec<(usize, String)>,
}

struct Parser<'a> {
    source: &'a str,
    tokens: &'a [Token],
    blocks: Vec<PendingBlock>,
    active_start: Option<usize>,
    active: Vec<String>,
    active_spans: Vec<(usize, usize)>,
    wrappers: Vec<(usize, String)>,
}

impl<'a> Parser<'a> {
    fn text(&self, index: usize) -> &'a str {
        self.tokens[index].text(self.source)
    }

    fn flush(&mut self) {
        if self.active.is_empty() {
            return;
        }
        self.blocks.push(PendingBlock {
            start: self.active_start.take().expect("active block has a start"),
            instructions: std::mem::take(&mut self.active),
            spans: std::mem::take(&mut self.active_spans),
        });
    }

    fn emit_header(&mut self, start: usize, end: usize) {
        self.flush();
        self.blocks.push(PendingBlock {
            start: self.tokens[start].start,
            instructions: vec![normalize_statement(
                self.source,
                self.tokens[start].start,
                self.tokens[end].end,
            )],
            spans: vec![(start, end + 1)],
        });
    }

    fn statement_end(&self, start: usize, end: usize) -> Result<usize> {
        let mut paren = 0i32;
        let mut bracket = 0i32;
        let mut brace = 0i32;
        let mut index = start;
        while index < end {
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
            index += 1;
        }
        Err(Error::MslMalformed("statement misses a semicolon"))
    }

    fn parse_condition(&self, start: usize, end: usize) -> Result<usize> {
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
            self.flush();
            return Ok(close + 1);
        }
        let block_count = self.blocks.len();
        let next = self.parse_statement(start, end)?;
        self.flush();
        if self.blocks.len() > block_count {
            self.wrappers
                .push((self.tokens[start].start, "{\n".to_owned()));
            self.wrappers
                .push((self.tokens[next - 1].end, "\n}\n".to_owned()));
        }
        Ok(next)
    }

    fn parse_statement(&mut self, start: usize, end: usize) -> Result<usize> {
        if start >= end {
            return Ok(end);
        }
        let text = self.text(start);
        if text == "{" {
            self.flush();
            let close = find_matching(self.source, self.tokens, start, "{", "}")
                .ok_or(Error::MslMalformed("unterminated block"))?;
            if close > end {
                return Err(Error::MslMalformed("block extends past its parent"));
            }
            self.parse_range(start + 1, close)?;
            self.flush();
            return Ok(close + 1);
        }
        if text == ";" {
            return Ok(start + 1);
        }
        if text == "if" {
            let close = self.parse_condition(start, end)?;
            self.emit_header(start, close);
            let mut next = self.parse_substatement(close + 1, end)?;
            if next < end && self.text(next) == "else" {
                next = self.parse_substatement(next + 1, end)?;
            }
            return Ok(next);
        }
        if text == "while" || text == "switch" {
            let close = self.parse_condition(start, end)?;
            self.emit_header(start, close);
            return self.parse_substatement(close + 1, end);
        }
        if text == "for" {
            let close = self.parse_condition(start, end)?;
            self.emit_header(start, close);
            return self.parse_substatement(close + 1, end);
        }
        if text == "do" {
            self.flush();
            self.blocks.push(PendingBlock {
                start: self.tokens[start].start,
                instructions: vec![normalize_statement(
                    self.source,
                    self.tokens[start].start,
                    self.tokens[start].end,
                )],
                spans: Vec::new(),
            });
            let next = self.parse_substatement(start + 1, end)?;
            if next >= end || self.text(next) != "while" {
                return Err(Error::MslMalformed("do statement misses while"));
            }
            let close = self.parse_condition(next, end)?;
            let mut cursor = close + 1;
            if cursor < end && self.text(cursor) == ";" {
                cursor += 1;
            }
            return Ok(cursor);
        }
        let semicolon = self.statement_end(start, end)?;
        if self.active.is_empty() {
            self.active_start = Some(self.tokens[start].start);
        }
        self.active_spans.push((start, semicolon + 1));
        self.active.push(normalize_statement(
            self.source,
            self.tokens[start].start,
            self.tokens[semicolon].end,
        ));
        if matches!(text, "return" | "break" | "continue" | "discard_fragment") {
            self.flush();
        }
        Ok(semicolon + 1)
    }

    fn parse_range(&mut self, mut index: usize, end: usize) -> Result<()> {
        while index < end {
            if self.text(index) == "case" || self.text(index) == "default" {
                self.flush();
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
                self.flush();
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

pub(super) fn reserved_buffers(params: &[Param]) -> BTreeSet<u32> {
    let mut used = BTreeSet::new();
    for param in params {
        for attribute in &param.attributes {
            if attribute.name == "buffer"
                && let Some(value) = attribute.numbers.first()
            {
                used.insert(*value);
            }
        }
    }
    used
}

pub(crate) fn parse_blocks(
    source: &str,
    tokens: &[Token],
    body_open: usize,
    body_close: usize,
) -> Result<ParsedBody> {
    let mut parser = Parser {
        source,
        tokens,
        blocks: Vec::new(),
        active_start: None,
        active: Vec::new(),
        active_spans: Vec::new(),
        wrappers: Vec::new(),
    };
    parser.parse_range(body_open + 1, body_close)?;
    parser.flush();
    Ok(ParsedBody {
        blocks: parser.blocks,
        wrappers: parser.wrappers,
    })
}

pub fn instrument(
    source: &str,
    config: &Config,
    options: &super::CompileOptions,
) -> Result<Instrumented> {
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
            "Metal shader instrumentation does not support {} shaders",
            config.stage.name()
        )));
    }
    let processed = super::preprocess::preprocess(source, options)?;
    let source = processed.as_ref();
    let tokens = lex(source)?;
    let found = find_function(source, &tokens, &config.function, config.stage)?;
    if found.has_void_only {
        return Err(Error::MslUnsupported(
            "entry function has a void parameter list".to_owned(),
        ));
    }
    let mut used = reserved_buffers(&found.params);
    used.extend(config.reserved_buffers.iter().copied());
    let buffer_index = choose_buffer_index(&used)?;
    let params_empty = found.params.is_empty();
    let param = format!("device metal::uint* __lampas_count_buffer [[buffer({buffer_index})]]");
    let param_insertion = if params_empty {
        param
    } else {
        format!(", {param}")
    };

    let parsed = parse_blocks(source, &tokens, found.body_open, found.body_close)?;
    if parsed.blocks.is_empty() {
        return Err(Error::MslUnsupported(format!(
            "shader function {} has no executable statements",
            config.function
        )));
    }

    let mut plan = Plan::default();
    let mut edits: Vec<(usize, u8, String)> = Vec::with_capacity(parsed.blocks.len() * 2 + 3);
    edits.push((0, 0, "#include <metal_stdlib>\n".to_owned()));
    edits.push((tokens[found.param_close].start, 0, param_insertion));
    edits.push((
        tokens[found.body_open].end,
        0,
        "\n  device metal::atomic_uint* __lampas_count_atomic = reinterpret_cast<device metal::atomic_uint*>(__lampas_count_buffer);\n"
            .to_owned(),
    ));
    let line_index = crate::debug::LineIndex::new(source);
    for block in &parsed.blocks {
        let instructions = block
            .instructions
            .iter()
            .enumerate()
            .map(|(ordinal, text)| {
                let offset = block
                    .spans
                    .get(ordinal)
                    .and_then(|(start, _)| tokens.get(*start).map(|token| token.start))
                    .unwrap_or(block.start);
                (text.clone(), Some(line_index.locate(offset)))
            })
            .collect::<Vec<_>>();
        let index = plan.append_located_block(instructions);
        edits.push((
            block.start,
            1,
            format!(
                "metal::atomic_fetch_add_explicit(&__lampas_count_atomic[{index}u], 1u, metal::memory_order_relaxed);\n"
            ),
        ));
    }
    for (offset, text) in parsed.wrappers {
        let priority = if text.starts_with('{') { 0 } else { 2 };
        edits.push((offset, priority, text));
    }
    edits.sort_by_key(|edit| (edit.0, edit.1));
    let mut output = String::with_capacity(
        source.len() + edits.iter().map(|(_, _, text)| text.len()).sum::<usize>(),
    );
    let mut cursor = 0usize;
    for (offset, _, text) in edits {
        if offset < cursor {
            return Err(Error::MslMalformed("overlapping instrumentation edits"));
        }
        output.push_str(&source[cursor..offset]);
        output.push_str(&text);
        cursor = offset;
    }
    output.push_str(&source[cursor..]);
    Ok(Instrumented {
        source: output,
        plan,
        buffer_index,
    })
}
