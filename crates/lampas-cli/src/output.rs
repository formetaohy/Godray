use serde::Serialize;

use crate::Error;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum OutputFormat {
    #[default]
    Text,
    Json,
}

impl OutputFormat {
    pub(crate) const fn json(self) -> bool {
        matches!(self, Self::Json)
    }
}

pub(crate) fn json<T: Serialize>(value: &T) -> Result<String, Error> {
    let mut text = serde_json::to_string(value)?;
    text.push('\n');
    Ok(text)
}
