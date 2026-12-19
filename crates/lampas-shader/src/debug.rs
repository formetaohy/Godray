use std::collections::HashMap;

use rspirv::dr::{Instruction, Module, Operand};
use rspirv::spirv::Op;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct SourceLocation {
    pub file: Option<String>,
    pub line: u32,
    pub column: u32,
}

impl SourceLocation {
    pub fn new(file: Option<String>, line: u32, column: u32) -> Self {
        Self { file, line, column }
    }

    pub fn text(&self) -> String {
        let file = self.file.as_deref().filter(|file| !file.is_empty());
        match (file, self.column) {
            (Some(file), 0) => format!("{file}:{}", self.line),
            (Some(file), column) => format!("{file}:{}:{column}", self.line),
            (None, 0) => format!("line {}", self.line),
            (None, column) => format!("line {}:{column}", self.line),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceFilter {
    file: Option<String>,
    line: u32,
}

impl SourceFilter {
    pub fn parse(spec: &str) -> Result<Self, String> {
        let text = spec.trim();
        if text.is_empty() {
            return Err("source filter is empty".to_owned());
        }
        let (file, line) = match text.rsplit_once(':') {
            Some((file, line))
                if !line.is_empty() && line.bytes().all(|byte| byte.is_ascii_digit()) =>
            {
                ((!file.is_empty()).then(|| file.replace('\\', "/")), line)
            }
            _ if text.bytes().all(|byte| byte.is_ascii_digit()) => (None, text),
            _ => return Err("source filter expects FILE:LINE or LINE".to_owned()),
        };
        let line: u32 = line
            .parse()
            .map_err(|_| "source filter line is outside u32".to_owned())?;
        if line == 0 {
            return Err("source filter line must be at least 1".to_owned());
        }
        Ok(Self { file, line })
    }

    pub fn matches(&self, location: &SourceLocation) -> bool {
        self.matches_parts(location.file.as_deref(), location.line)
    }

    pub fn matches_parts(&self, file: Option<&str>, line: u32) -> bool {
        if self.line != line {
            return false;
        }
        let Some(filter) = &self.file else {
            return true;
        };
        let Some(file) = file else {
            return false;
        };
        let file = file.replace('\\', "/").to_ascii_lowercase();
        let filter = filter.to_ascii_lowercase();
        file == filter
            || (file.ends_with(&filter)
                && file
                    .as_bytes()
                    .get(file.len().saturating_sub(filter.len() + 1))
                    .is_some_and(|byte| *byte == b'/'))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShaderLine {
    pub offset: u32,
    pub file: Option<String>,
    pub line: u32,
    pub column: u32,
}

impl ShaderLine {
    pub fn location(&self) -> SourceLocation {
        SourceLocation::new(self.file.clone(), self.line, self.column)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ShaderDebugInfo {
    pub language: Option<String>,
    pub source: Option<String>,
    pub line_table: Vec<ShaderLine>,
}

impl ShaderDebugInfo {
    pub fn merge(&mut self, other: ShaderDebugInfo) {
        if self.language.is_none() {
            self.language = other.language;
        }
        if self.source.is_none() {
            self.source = other.source;
        }
        self.line_table.extend(other.line_table);
    }
}

pub struct LineIndex {
    starts: Vec<usize>,
}

impl LineIndex {
    pub fn new(source: &str) -> Self {
        let mut starts = vec![0usize];
        for (index, byte) in source.bytes().enumerate() {
            if byte == b'\n' {
                starts.push(index + 1);
            }
        }
        Self { starts }
    }

    pub fn locate(&self, offset: usize) -> SourceLocation {
        let line = self.starts.partition_point(|start| *start <= offset);
        let line_start = self.starts[line.saturating_sub(1)];
        let column = offset
            .checked_sub(line_start)
            .and_then(|value| u32::try_from(value + 1).ok())
            .unwrap_or(1);
        SourceLocation::new(None, line as u32, column)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SpirvSource {
    pub language: u32,
    pub version: u32,
    pub file: Option<String>,
    pub text: Option<String>,
}

pub fn spirv_files(module: &Module) -> HashMap<u32, String> {
    let mut files = HashMap::new();
    for instruction in &module.debug_string_source {
        if instruction.class.opcode != Op::String {
            continue;
        }
        if let (Some(result_id), [Operand::LiteralString(text)]) =
            (instruction.result_id, instruction.operands.as_slice())
        {
            files.insert(result_id, text.clone());
        }
    }
    files
}

pub fn spirv_sources(module: &Module) -> Vec<SpirvSource> {
    let files = spirv_files(module);
    let mut sources: Vec<SpirvSource> = Vec::new();
    for instruction in &module.debug_string_source {
        match instruction.class.opcode {
            Op::Source => {
                let operands = instruction.operands.as_slice();
                let [
                    Operand::SourceLanguage(language),
                    Operand::LiteralBit32(version),
                    rest @ ..,
                ] = operands
                else {
                    continue;
                };
                let mut index = 0usize;
                let file = match rest.first() {
                    Some(Operand::IdRef(id)) => {
                        index += 1;
                        files.get(id).cloned()
                    }
                    _ => None,
                };
                let mut text = None;
                while let Some(operand) = rest.get(index) {
                    if let Operand::LiteralString(piece) = operand {
                        text.get_or_insert_with(String::new).push_str(piece);
                    }
                    index += 1;
                }
                sources.push(SpirvSource {
                    language: *language as u32,
                    version: *version,
                    file,
                    text,
                });
            }
            Op::SourceContinued => {
                if let [Operand::LiteralString(piece)] = instruction.operands.as_slice()
                    && let Some(source) = sources.last_mut()
                {
                    source.text.get_or_insert_with(String::new).push_str(piece);
                }
            }
            _ => {}
        }
    }
    sources
}

pub fn update_spirv_location(
    instruction: &Instruction,
    files: &HashMap<u32, String>,
    current: &mut Option<SourceLocation>,
) {
    match instruction.class.opcode {
        Op::Line => {
            if let [
                Operand::IdRef(file),
                Operand::LiteralBit32(line),
                Operand::LiteralBit32(column),
            ] = instruction.operands.as_slice()
            {
                *current = Some(SourceLocation::new(
                    files.get(file).cloned(),
                    *line,
                    *column,
                ));
            }
        }
        Op::NoLine => *current = None,
        _ => {}
    }
}

fn spirv_literal_string(words: &[u32], start: usize) -> String {
    let mut bytes = Vec::new();
    for word in words.get(start..).unwrap_or_default() {
        let raw = word.to_le_bytes();
        if let Some(end) = raw.iter().position(|byte| *byte == 0) {
            bytes.extend_from_slice(&raw[..end]);
            break;
        }
        bytes.extend_from_slice(&raw);
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

fn spirv_language_name(language: u32) -> Option<&'static str> {
    match language {
        1 | 2 => Some("glsl"),
        3 | 4 | 6 => Some("opencl"),
        5 => Some("hlsl"),
        7 => Some("sycl"),
        8 => Some("hero-c"),
        _ => None,
    }
}

pub fn spirv_debug_info(words: &[u32]) -> ShaderDebugInfo {
    let mut files: HashMap<u32, String> = HashMap::new();
    let mut language_code = None;
    let mut source = None;
    let mut line_table = Vec::new();
    let mut cursor = 5usize;
    while cursor < words.len() {
        let header = words[cursor];
        let length = (header >> 16) as usize;
        let opcode = header & 0xffff;
        if length == 0 || cursor + length > words.len() {
            break;
        }
        let operands = &words[cursor + 1..cursor + length];
        match opcode {
            7 if operands.len() >= 2 => {
                files.insert(operands[0], spirv_literal_string(operands, 1));
            }
            3 if operands.len() >= 2 => {
                let language = operands[0] & 0xffff;
                if language_code.is_none() {
                    language_code = Some(language);
                }
                if operands.len() >= 4 {
                    let text = spirv_literal_string(operands, 3);
                    if !text.is_empty() {
                        source.get_or_insert_with(String::new).push_str(&text);
                    }
                }
            }
            4 if !operands.is_empty() => {
                let piece = spirv_literal_string(operands, 0);
                source.get_or_insert_with(String::new).push_str(&piece);
            }
            8 if operands.len() >= 3 => {
                line_table.push(ShaderLine {
                    offset: cursor as u32,
                    file: files.get(&operands[0]).cloned(),
                    line: operands[1],
                    column: operands[2],
                });
            }
            _ => {}
        }
        cursor += length;
    }
    ShaderDebugInfo {
        language: Some(
            language_code
                .and_then(spirv_language_name)
                .unwrap_or("spirv")
                .to_owned(),
        ),
        source,
        line_table,
    }
}

pub(crate) fn metadata_location_fields(value: &str) -> Option<(u32, u32, Option<u32>)> {
    let open = value.find('(')?;
    let close = value.rfind(')')?;
    let body = value.get(open + 1..close)?;
    let mut line = None;
    let mut column = 0u32;
    let mut scope = None;
    for field in split_fields(body) {
        let Some((name, value)) = field.split_once(':') else {
            continue;
        };
        let name = name.trim();
        let value = value.trim();
        match name {
            "line" => line = value.parse::<u32>().ok(),
            "column" => column = value.parse::<u32>().unwrap_or(0),
            "scope" => {
                scope = value
                    .strip_prefix('!')
                    .and_then(|value| value.parse::<u32>().ok())
            }
            _ => {}
        }
    }
    Some((line?, column, scope))
}

pub(crate) fn resolve_metadata_file(
    entries: &HashMap<u32, String>,
    mut scope: u32,
) -> Option<String> {
    for _ in 0..32 {
        let value = entries.get(&scope)?;
        let open = value.find('(')?;
        let close = value.rfind(')')?;
        let body = value.get(open + 1..close)?;
        if value.starts_with("!DIFile(") {
            let mut filename = None;
            let mut directory = None;
            for field in split_fields(body) {
                let Some((name, value)) = field.split_once(':') else {
                    continue;
                };
                match name.trim() {
                    "filename" => filename = quoted_string(value.trim()),
                    "directory" => directory = quoted_string(value.trim()),
                    _ => {}
                }
            }
            let filename = filename?;
            return Some(join_file_path(directory.as_deref(), &filename));
        }
        let mut file = None;
        let mut parent = None;
        for field in split_fields(body) {
            let Some((name, value)) = field.split_once(':') else {
                continue;
            };
            let value = value.trim();
            match name.trim() {
                "file" => {
                    file = value
                        .strip_prefix('!')
                        .and_then(|value| value.parse::<u32>().ok())
                }
                "scope" => {
                    parent = value
                        .strip_prefix('!')
                        .and_then(|value| value.parse::<u32>().ok())
                }
                _ => {}
            }
        }
        if let Some(file) = file
            && let Some(path) = resolve_metadata_file(entries, file)
        {
            return Some(path);
        }
        scope = parent?;
    }
    None
}

pub(crate) fn join_file_path(directory: Option<&str>, filename: &str) -> String {
    let absolute = filename.starts_with('/')
        || filename.starts_with('\\')
        || filename.as_bytes().get(1) == Some(&b':');
    if absolute {
        return filename.to_owned();
    }
    match directory.filter(|directory| !directory.is_empty()) {
        Some(directory) => {
            if directory.ends_with('/') || directory.ends_with('\\') {
                format!("{directory}{filename}")
            } else {
                format!("{directory}/{filename}")
            }
        }
        None => filename.to_owned(),
    }
}

fn quoted_string(value: &str) -> Option<String> {
    let rest = value.strip_prefix('"')?;
    let mut output = String::new();
    let mut escaped = false;
    for character in rest.chars() {
        if escaped {
            output.push(character);
            escaped = false;
        } else if character == '\\' {
            escaped = true;
        } else if character == '"' {
            return Some(output);
        } else {
            output.push(character);
        }
    }
    None
}

fn split_fields(body: &str) -> Vec<String> {
    let mut fields = Vec::new();
    let mut start = 0usize;
    let mut depth = 0i32;
    let mut quoted = false;
    let mut escaped = false;
    for (index, character) in body.char_indices() {
        if quoted {
            if escaped {
                escaped = false;
            } else if character == '\\' {
                escaped = true;
            } else if character == '"' {
                quoted = false;
            }
            continue;
        }
        match character {
            '"' => quoted = true,
            '(' | '[' | '{' | '<' => depth += 1,
            ')' | ']' | '}' | '>' => depth -= 1,
            ',' if depth == 0 => {
                fields.push(body[start..index].trim().to_owned());
                start = index + 1;
            }
            _ => {}
        }
    }
    let tail = body[start..].trim();
    if !tail.is_empty() {
        fields.push(tail.to_owned());
    }
    fields
}

pub(crate) fn debug_attachment_id(line: &str) -> Option<u32> {
    let code = line.split(';').next().unwrap_or(line);
    let index = code.find("!dbg !")?;
    let rest = &code[index + 6..];
    let digits: String = rest
        .chars()
        .take_while(|character| character.is_ascii_digit())
        .collect();
    if digits.is_empty() {
        return None;
    }
    digits.parse().ok()
}

pub(crate) fn strip_debug_attachment(line: &str) -> String {
    let mut output = line.to_owned();
    while let Some(index) = output.find(", !dbg !") {
        let start = index + ", !dbg !".len();
        let mut end = start;
        while output.as_bytes().get(end).is_some_and(u8::is_ascii_digit) {
            end += 1;
        }
        output.replace_range(index..end, "");
    }
    output
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_index_maps_offsets_to_lines_and_columns() {
        let source = "abc\ndef\n\nghi";
        let index = LineIndex::new(source);
        assert_eq!(index.locate(0), SourceLocation::new(None, 1, 1));
        assert_eq!(index.locate(4), SourceLocation::new(None, 2, 1));
        assert_eq!(index.locate(6), SourceLocation::new(None, 2, 3));
        assert_eq!(index.locate(8), SourceLocation::new(None, 3, 1));
        assert_eq!(index.locate(9), SourceLocation::new(None, 4, 1));
    }

    #[test]
    fn metadata_fields_and_files_resolve() {
        let mut entries = HashMap::new();
        entries.insert(
            1,
            "!DIFile(filename: \"shader.hlsl\", directory: \"shaders\")".to_owned(),
        );
        entries.insert(
            2,
            "!DISubprogram(name: \"ps\", file: !1, line: 4)".to_owned(),
        );
        entries.insert(3, "!DILocation(line: 12, column: 5, scope: !2)".to_owned());
        let (line, column, scope) = metadata_location_fields(entries.get(&3).unwrap()).unwrap();
        assert_eq!((line, column, scope), (12, 5, Some(2)));
        assert_eq!(
            resolve_metadata_file(&entries, 2).as_deref(),
            Some("shaders/shader.hlsl")
        );
        assert_eq!(
            debug_attachment_id("  %1 = add i32 %2, 1, !dbg !3"),
            Some(3)
        );
        assert_eq!(debug_attachment_id("  %1 = add i32 %2, 1 ; !dbg !3"), None);
    }

    #[test]
    fn source_location_text_formats_known_and_partial_positions() {
        assert_eq!(
            SourceLocation::new(Some("a.hlsl".to_owned()), 7, 3).text(),
            "a.hlsl:7:3"
        );
        assert_eq!(
            SourceLocation::new(Some("a.hlsl".to_owned()), 7, 0).text(),
            "a.hlsl:7"
        );
        assert_eq!(SourceLocation::new(None, 7, 2).text(), "line 7:2");
    }

    #[test]
    fn source_filters_match_lines_basenames_and_windows_paths() {
        let line = SourceFilter::parse("12").unwrap();
        assert!(line.matches(&SourceLocation::new(None, 12, 3)));
        assert!(!line.matches(&SourceLocation::new(None, 13, 3)));
        let file = SourceFilter::parse("shaders/probe.hlsl:9").unwrap();
        assert!(file.matches(&SourceLocation::new(
            Some("work\\shaders\\probe.hlsl".to_owned()),
            9,
            1
        )));
        assert!(!file.matches(&SourceLocation::new(
            Some("work\\other\\probe.hlsl".to_owned()),
            9,
            1
        )));
        let windows = SourceFilter::parse("work\\probe.hlsl:4").unwrap();
        assert!(windows.matches(&SourceLocation::new(
            Some("work/probe.hlsl".to_owned()),
            4,
            0
        )));
        assert!(SourceFilter::parse("").is_err());
        assert!(SourceFilter::parse("0").is_err());
        assert!(SourceFilter::parse("probe.hlsl").is_err());
    }
}
