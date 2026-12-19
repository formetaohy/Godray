use serde::Serialize;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct StackFrameView {
    pub module: String,
    pub offset: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub function: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct StackView {
    pub kind: String,
    pub id: u32,
    pub frames: Vec<StackFrameView>,
}

impl StackView {
    pub fn new(kind: &str, id: u32) -> Self {
        Self {
            kind: kind.to_owned(),
            id,
            frames: Vec::new(),
        }
    }

    pub fn push(
        &mut self,
        module: &str,
        offset: u64,
        function: Option<String>,
        source: Option<(String, u32)>,
    ) {
        let (file, line) = match source {
            Some((file, line)) => (Some(file), Some(line)),
            None => (None, None),
        };
        self.frames.push(StackFrameView {
            module: module.to_owned(),
            offset,
            function,
            file,
            line,
        });
    }
}
