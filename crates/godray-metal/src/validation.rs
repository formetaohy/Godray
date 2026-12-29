#[derive(Clone, Debug, Default)]
pub struct ValidationReport {
    pub messages: Vec<String>,
    pub errors: usize,
}

impl ValidationReport {
    pub fn error(&mut self, message: impl Into<String>) {
        let message = format!("error {}", message.into());
        if self.messages.contains(&message) {
            return;
        }
        self.errors += 1;
        self.messages.push(message);
    }

    pub fn warning(&mut self, message: impl Into<String>) {
        let message = format!("warning {}", message.into());
        if self.messages.contains(&message) {
            return;
        }
        self.messages.push(message);
    }

    pub fn merge(&mut self, other: &Self) {
        for message in &other.messages {
            if self.messages.contains(message) {
                continue;
            }
            if message.starts_with("error ") {
                self.errors += 1;
            }
            self.messages.push(message.clone());
        }
    }
}

pub fn validation_text(report: &ValidationReport) -> String {
    use std::fmt::Write as _;
    let mut text = format!("validation errors {}\n", report.errors);
    for message in &report.messages {
        let _ = writeln!(text, "validation {message}");
    }
    text
}

#[cfg(any(target_os = "macos", test))]
pub(crate) struct LogOutput {
    pub report: ValidationReport,
    pub other: Vec<u8>,
}

#[cfg(any(target_os = "macos", test))]
struct LogRecord {
    content: String,
    raw: Vec<u8>,
}

#[cfg(any(target_os = "macos", test))]
pub(crate) fn parse_log(bytes: &[u8]) -> LogOutput {
    let mut output = LogOutput {
        report: ValidationReport::default(),
        other: Vec::new(),
    };
    let mut record: Option<LogRecord> = None;
    for chunk in bytes.split_inclusive(|byte| *byte == b'\n') {
        let line = chunk.strip_suffix(b"\n").unwrap_or(chunk);
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        let text = String::from_utf8_lossy(line);
        if let Some(content) = strip_nslog_prefix(&text) {
            flush_record(record.take(), &mut output);
            record = Some(LogRecord {
                content: content.to_owned(),
                raw: chunk.to_vec(),
            });
        } else if let Some(current) = record.as_mut() {
            current.content.push('\n');
            current.content.push_str(&text);
            current.raw.extend_from_slice(chunk);
        } else {
            output.other.extend_from_slice(chunk);
        }
    }
    flush_record(record, &mut output);
    output
}

#[cfg(any(target_os = "macos", test))]
fn flush_record(record: Option<LogRecord>, output: &mut LogOutput) {
    let Some(record) = record else {
        return;
    };
    let content = record.content.trim();
    if content.is_empty() || content.contains("Metal API Validation Enabled") {
        return;
    }
    let metal = content.contains("MTLDebug")
        || content.contains("MTLToolsLayer")
        || content.contains("MTLGPUDebug")
        || content.contains("failed assertion")
        || content.contains("Metal API Validation")
        || content.contains("Shader Validation");
    if !metal {
        output.other.extend_from_slice(&record.raw);
        return;
    }
    if content.contains("failed assertion") {
        output.report.error(content);
        return;
    }
    let lower = content.to_ascii_lowercase();
    if lower.contains("warning") {
        output.report.warning(content);
    } else {
        output.report.error(content);
    }
}

#[cfg(any(target_os = "macos", test))]
fn strip_nslog_prefix(line: &str) -> Option<&str> {
    let bytes = line.as_bytes();
    if bytes.len() < 19 {
        return None;
    }
    let digits = |range: std::ops::Range<usize>| {
        bytes
            .get(range)
            .is_some_and(|slice| slice.iter().all(u8::is_ascii_digit))
    };
    if !(digits(0..4)
        && bytes[4] == b'-'
        && digits(5..7)
        && bytes[7] == b'-'
        && digits(8..10)
        && bytes[10] == b' '
        && digits(11..13)
        && bytes[13] == b':'
        && digits(14..16)
        && bytes[16] == b':'
        && digits(17..19))
    {
        return None;
    }
    let mut index = 19;
    if bytes.get(index) == Some(&b'.') {
        index += 1;
        let start = index;
        while index < bytes.len() && bytes[index].is_ascii_digit() {
            index += 1;
        }
        if index == start {
            return None;
        }
    }
    while index < bytes.len() && bytes[index] != b' ' {
        index += 1;
    }
    if bytes.get(index) != Some(&b' ') {
        return None;
    }
    while bytes.get(index) == Some(&b' ') {
        index += 1;
    }
    let rest = line.get(index..)?;
    let open = rest.find('[')?;
    let after_open = rest.get(open + 1..)?;
    let close = after_open.find(']')?;
    let identifiers = after_open.get(..close)?;
    let mut parts = identifiers.split(':');
    let pid = parts.next()?;
    let tid = parts.next()?;
    if parts.next().is_some()
        || pid.is_empty()
        || tid.is_empty()
        || !pid.bytes().all(|byte| byte.is_ascii_digit())
        || !tid
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
    {
        return None;
    }
    let tail = after_open.get(close + 1..)?;
    Some(tail.strip_prefix(' ').unwrap_or(tail))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn official_validation_log_parsing_classifies_records_and_forwards_the_rest() {
        let log = b"stray line\n2026-12-29 12:00:00.123456+0800 godray[10:20] Metal API Validation Enabled\n2026-12-29 12:00:00.200000+0800 godray[10:20] -[MTLDebugRenderCommandEncoder validateCommonDrawErrors:]:5775: failed assertion `Draw Errors Validation\nVertex Function(main0): missing buffer binding at index 0.'\n2026-12-29 12:00:00.300000+0800 godray[10:20] -[MTLDebugCommandBuffer commit]:42: warning: unused resource\n2026-12-29 12:00:00.400000+0800 godray[10:20] application log line\n";
        let parsed = parse_log(log);
        assert_eq!(parsed.report.errors, 1);
        assert_eq!(parsed.report.messages.len(), 2);
        assert!(parsed.report.messages[0].starts_with("error -[MTLDebugRenderCommandEncoder"));
        assert!(parsed.report.messages[0].contains("Vertex Function(main0)"));
        assert!(parsed.report.messages[1].starts_with("warning -[MTLDebugCommandBuffer commit]"));
        let other = String::from_utf8(parsed.other).unwrap();
        assert!(other.contains("stray line"));
        assert!(other.contains("application log line"));
        assert!(!other.contains("Validation Enabled"));
        assert!(!other.contains("failed assertion"));
    }
}
