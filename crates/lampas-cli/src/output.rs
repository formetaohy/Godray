use serde::Serialize;

use crate::Error;

pub(crate) fn json<T: Serialize>(value: &T) -> Result<String, Error> {
    let mut text = serde_json::to_string(value)?;
    text.push('\n');
    Ok(text)
}
