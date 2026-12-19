use lampas_core::ObjectId;
use lampas_image::{ClearValue, ImageAspect, TexelWindow};
use serde::ser::{SerializeMap, SerializeStruct};
use serde::{Serialize, Serializer};

pub fn pretty_json<T: Serialize>(value: &T) -> Result<String, serde_json::Error> {
    let mut text = serde_json::to_string_pretty(value)?;
    text.push('\n');
    Ok(text)
}

pub fn object_id<S: Serializer>(value: &ObjectId, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_u32(value.raw())
}

pub fn option_object_id<S: Serializer>(
    value: &Option<ObjectId>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    match value {
        Some(value) => serializer.serialize_u32(value.raw()),
        None => serializer.serialize_none(),
    }
}

pub fn image_aspect<S: Serializer>(value: &ImageAspect, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(value.name())
}

pub struct HexBytes<'a>(pub &'a [u8]);

impl Serialize for HexBytes<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut text = String::with_capacity(self.0.len() * 2);
        for byte in self.0 {
            use std::fmt::Write as _;
            let _ = write!(text, "{byte:02x}");
        }
        serializer.serialize_str(&text)
    }
}

pub struct ClearValueRef<'a>(pub &'a ClearValue);

impl Serialize for ClearValueRef<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self.0 {
            ClearValue::Float(values) => {
                let mut state = serializer.serialize_struct("ClearValue", 2)?;
                state.serialize_field("kind", "float")?;
                state.serialize_field("value", values)?;
                state.end()
            }
            ClearValue::Uint(values) => {
                let mut state = serializer.serialize_struct("ClearValue", 2)?;
                state.serialize_field("kind", "uint")?;
                state.serialize_field("value", values)?;
                state.end()
            }
            ClearValue::Sint(values) => {
                let mut state = serializer.serialize_struct("ClearValue", 2)?;
                state.serialize_field("kind", "sint")?;
                state.serialize_field("value", values)?;
                state.end()
            }
            ClearValue::DepthStencil { depth, stencil } => {
                let mut state = serializer.serialize_struct("ClearValue", 3)?;
                state.serialize_field("kind", "depth-stencil")?;
                state.serialize_field("depth", depth)?;
                state.serialize_field("stencil", stencil)?;
                state.end()
            }
        }
    }
}

pub fn option_clear_value<S: Serializer>(
    value: &Option<ClearValue>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    match value {
        Some(value) => serializer.serialize_some(&ClearValueRef(value)),
        None => serializer.serialize_none(),
    }
}

pub fn option_texel_window<S: Serializer>(
    value: &Option<TexelWindow>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    let Some(window) = value else {
        return serializer.serialize_none();
    };
    let mut state = serializer.serialize_struct("TexelWindow", 7)?;
    state.serialize_field("aspect", window.aspect.name())?;
    state.serialize_field("pixel", &window.pixel)?;
    state.serialize_field("element", &window.element)?;
    state.serialize_field("element_bytes", &window.element_bytes)?;
    state.serialize_field("offset", &window.offset)?;
    state.serialize_field("extent", &window.extent)?;
    state.serialize_field("local", &window.local)?;
    state.end()
}

pub fn map_pairs<S, V>(value: &[(String, V)], serializer: S) -> Result<S::Ok, S::Error>
where
    S: Serializer,
    V: Serialize,
{
    let mut map = serializer.serialize_map(Some(value.len()))?;
    for (key, value) in value {
        map.serialize_entry(key, value)?;
    }
    map.end()
}
