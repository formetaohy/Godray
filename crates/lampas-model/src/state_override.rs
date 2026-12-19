use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FaceCull {
    None,
    Front,
    Back,
}

impl FaceCull {
    pub const fn name(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Front => "front",
            Self::Back => "back",
        }
    }

    pub const fn vulkan(self) -> u32 {
        match self {
            Self::None => 0,
            Self::Front => 1,
            Self::Back => 2,
        }
    }

    pub const fn direct3d(self) -> u32 {
        match self {
            Self::None => 1,
            Self::Front => 2,
            Self::Back => 3,
        }
    }

    pub const fn metal(self) -> u32 {
        match self {
            Self::None => 0,
            Self::Front => 1,
            Self::Back => 2,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CompareOp {
    Never,
    Less,
    Equal,
    LessEqual,
    Greater,
    NotEqual,
    GreaterEqual,
    Always,
}

impl CompareOp {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Never => "never",
            Self::Less => "less",
            Self::Equal => "equal",
            Self::LessEqual => "less-equal",
            Self::Greater => "greater",
            Self::NotEqual => "not-equal",
            Self::GreaterEqual => "greater-equal",
            Self::Always => "always",
        }
    }

    pub const fn vulkan(self) -> u32 {
        match self {
            Self::Never => 0,
            Self::Less => 1,
            Self::Equal => 2,
            Self::LessEqual => 3,
            Self::Greater => 4,
            Self::NotEqual => 5,
            Self::GreaterEqual => 6,
            Self::Always => 7,
        }
    }

    pub const fn direct3d(self) -> u32 {
        match self {
            Self::Never => 1,
            Self::Less => 2,
            Self::Equal => 3,
            Self::LessEqual => 4,
            Self::Greater => 5,
            Self::NotEqual => 6,
            Self::GreaterEqual => 7,
            Self::Always => 8,
        }
    }

    pub const fn metal(self) -> u32 {
        self.vulkan()
    }
}

pub const COLOR_MASK_RED: u8 = 1;
pub const COLOR_MASK_GREEN: u8 = 2;
pub const COLOR_MASK_BLUE: u8 = 4;
pub const COLOR_MASK_ALPHA: u8 = 8;
pub const COLOR_MASK_ALL: u8 = 0xf;

pub fn metal_color_write_mask(mask: u8) -> u64 {
    let mut metal = 0u64;
    if mask & COLOR_MASK_RED != 0 {
        metal |= 1 << 3;
    }
    if mask & COLOR_MASK_GREEN != 0 {
        metal |= 1 << 2;
    }
    if mask & COLOR_MASK_BLUE != 0 {
        metal |= 1 << 1;
    }
    if mask & COLOR_MASK_ALPHA != 0 {
        metal |= 1;
    }
    metal
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SlotOverride<T> {
    pub all: Option<T>,
    pub slots: BTreeMap<u32, T>,
}

impl<T> Default for SlotOverride<T> {
    fn default() -> Self {
        Self {
            all: None,
            slots: BTreeMap::new(),
        }
    }
}

impl<T: Copy> SlotOverride<T> {
    pub fn is_empty(&self) -> bool {
        self.all.is_none() && self.slots.is_empty()
    }

    pub fn resolved(&self, slot: u32) -> Option<T> {
        self.slots.get(&slot).copied().or(self.all)
    }

    pub fn has_slot_specific(&self) -> bool {
        self.slots.keys().any(|slot| *slot != 0)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct StateOverride {
    pub cull: Option<FaceCull>,
    pub depth_test: Option<bool>,
    pub depth_write: Option<bool>,
    pub depth_compare: Option<CompareOp>,
    pub stencil_test: Option<bool>,
    pub blend: SlotOverride<bool>,
    pub write_mask: SlotOverride<u8>,
}

impl StateOverride {
    pub fn is_empty(&self) -> bool {
        self.cull.is_none()
            && self.depth_test.is_none()
            && self.depth_write.is_none()
            && self.depth_compare.is_none()
            && self.stencil_test.is_none()
            && self.blend.is_empty()
            && self.write_mask.is_empty()
    }

    pub fn insert_spec(&mut self, spec: &str) -> Result<(), String> {
        let (key, value) = spec
            .split_once('=')
            .ok_or_else(|| format!("state override expects KEY=VALUE, got {spec:?}"))?;
        let (name, slot) = parse_key(key)?;
        if value.is_empty() {
            return Err(format!("state override {key} has no value"));
        }
        match name {
            "cull" => {
                reject_slot(key, slot)?;
                let cull = parse_cull(value)?;
                if self.cull.replace(cull).is_some() {
                    return Err("state override repeats cull".to_owned());
                }
            }
            "depth-test" => {
                reject_slot(key, slot)?;
                let enabled = parse_toggle("depth-test", value)?;
                if self.depth_test.replace(enabled).is_some() {
                    return Err("state override repeats depth-test".to_owned());
                }
            }
            "depth-write" => {
                reject_slot(key, slot)?;
                let enabled = parse_toggle("depth-write", value)?;
                if self.depth_write.replace(enabled).is_some() {
                    return Err("state override repeats depth-write".to_owned());
                }
            }
            "depth-compare" => {
                reject_slot(key, slot)?;
                let compare = parse_compare(value)?;
                if self.depth_compare.replace(compare).is_some() {
                    return Err("state override repeats depth-compare".to_owned());
                }
            }
            "stencil-test" => {
                reject_slot(key, slot)?;
                let enabled = parse_toggle("stencil-test", value)?;
                if self.stencil_test.replace(enabled).is_some() {
                    return Err("state override repeats stencil-test".to_owned());
                }
            }
            "blend" => {
                let enabled = parse_toggle("blend", value)?;
                insert_blend(&mut self.blend, key, slot, enabled)?;
            }
            "write-mask" => {
                let mask = parse_write_mask(value)?;
                return insert_write_mask(&mut self.write_mask, key, slot, mask);
            }
            _ => return Err(format!("unknown state override key {name:?}")),
        }
        Ok(())
    }

    pub fn summary(&self) -> Vec<String> {
        let mut lines = Vec::new();
        if let Some(value) = self.cull {
            lines.push(format!("cull={}", value.name()));
        }
        if let Some(value) = self.depth_test {
            lines.push(format!("depth-test={}", toggle_name(value)));
        }
        if let Some(value) = self.depth_write {
            lines.push(format!("depth-write={}", toggle_name(value)));
        }
        if let Some(value) = self.depth_compare {
            lines.push(format!("depth-compare={}", value.name()));
        }
        if let Some(value) = self.stencil_test {
            lines.push(format!("stencil-test={}", toggle_name(value)));
        }
        push_slot_summary(&mut lines, "blend", &self.blend, |value| {
            toggle_name(*value).to_owned()
        });
        push_slot_summary(&mut lines, "write-mask", &self.write_mask, |value| {
            write_mask_name(*value)
        });
        lines
    }
}

fn insert_write_mask(
    target: &mut SlotOverride<u8>,
    key: &str,
    slot: Option<u32>,
    mask: u8,
) -> Result<(), String> {
    match slot {
        None => {
            if target.all.replace(mask).is_some() {
                return Err("state override repeats write-mask".to_owned());
            }
        }
        Some(slot) => {
            if target.slots.insert(slot, mask).is_some() {
                return Err(format!("state override repeats {key}"));
            }
        }
    }
    Ok(())
}

fn insert_blend(
    target: &mut SlotOverride<bool>,
    key: &str,
    slot: Option<u32>,
    enabled: bool,
) -> Result<(), String> {
    match slot {
        None => {
            if target.all.replace(enabled).is_some() {
                return Err("state override repeats blend".to_owned());
            }
        }
        Some(slot) => {
            if target.slots.insert(slot, enabled).is_some() {
                return Err(format!("state override repeats {key}"));
            }
        }
    }
    Ok(())
}

fn push_slot_summary<T: Copy>(
    lines: &mut Vec<String>,
    name: &str,
    target: &SlotOverride<T>,
    format: impl Fn(&T) -> String,
) {
    if let Some(value) = target.all.as_ref() {
        lines.push(format!("{name}={}", format(value)));
    }
    for (slot, value) in &target.slots {
        lines.push(format!("{name}[{slot}]={}", format(value)));
    }
}

fn parse_key(key: &str) -> Result<(&str, Option<u32>), String> {
    let Some(open) = key.find('[') else {
        if key.contains(']') {
            return Err(format!("state override key {key:?} has an unmatched ']'"));
        }
        return Ok((key, None));
    };
    if !key.ends_with(']') {
        return Err(format!("state override key {key:?} has no closing ']'"));
    }
    let name = &key[..open];
    let slot_text = &key[open + 1..key.len() - 1];
    let slot = slot_text
        .parse::<u32>()
        .map_err(|_| format!("state override slot {slot_text:?} is not a number"))?;
    if slot >= 32 {
        return Err(format!("state override slot {slot} exceeds 31"));
    }
    Ok((name, Some(slot)))
}

fn reject_slot(key: &str, slot: Option<u32>) -> Result<(), String> {
    if slot.is_some() {
        Err(format!("state override {key} does not take a slot"))
    } else {
        Ok(())
    }
}

fn parse_toggle(name: &str, value: &str) -> Result<bool, String> {
    match value {
        "on" | "true" => Ok(true),
        "off" | "false" => Ok(false),
        _ => Err(format!(
            "state override {name} expects on or off, got {value:?}"
        )),
    }
}

fn toggle_name(value: bool) -> &'static str {
    if value { "on" } else { "off" }
}

fn parse_cull(value: &str) -> Result<FaceCull, String> {
    match value {
        "none" => Ok(FaceCull::None),
        "front" => Ok(FaceCull::Front),
        "back" => Ok(FaceCull::Back),
        _ => Err(format!(
            "state override cull expects none, front or back, got {value:?}"
        )),
    }
}

fn parse_compare(value: &str) -> Result<CompareOp, String> {
    match value {
        "never" => Ok(CompareOp::Never),
        "less" => Ok(CompareOp::Less),
        "equal" => Ok(CompareOp::Equal),
        "less-equal" => Ok(CompareOp::LessEqual),
        "greater" => Ok(CompareOp::Greater),
        "not-equal" => Ok(CompareOp::NotEqual),
        "greater-equal" => Ok(CompareOp::GreaterEqual),
        "always" => Ok(CompareOp::Always),
        _ => Err(format!(
            "state override depth-compare expects never, less, equal, less-equal, greater, not-equal, greater-equal or always, got {value:?}"
        )),
    }
}

fn parse_write_mask(value: &str) -> Result<u8, String> {
    if let Some(hex) = value.strip_prefix("0x") {
        let mask = u8::from_str_radix(hex, 16)
            .map_err(|_| format!("state override write-mask {value:?} is not hexadecimal"))?;
        return check_mask(value, mask);
    }
    if value.bytes().all(|byte| byte.is_ascii_digit()) {
        let mask = value
            .parse::<u8>()
            .map_err(|_| format!("state override write-mask {value:?} is out of range"))?;
        return check_mask(value, mask);
    }
    if value == "none" {
        return Ok(0);
    }
    let mut mask = 0u8;
    for character in value.chars() {
        let bit = match character {
            'r' => COLOR_MASK_RED,
            'g' => COLOR_MASK_GREEN,
            'b' => COLOR_MASK_BLUE,
            'a' => COLOR_MASK_ALPHA,
            _ => {
                return Err(format!(
                    "state override write-mask expects channel letters r, g, b, a or a number from 0 to 15, got {value:?}"
                ));
            }
        };
        if mask & bit != 0 {
            return Err(format!(
                "state override write-mask {value:?} repeats a channel"
            ));
        }
        mask |= bit;
    }
    Ok(mask)
}

fn check_mask(value: &str, mask: u8) -> Result<u8, String> {
    if mask > COLOR_MASK_ALL {
        Err(format!("state override write-mask {value:?} exceeds 15"))
    } else {
        Ok(mask)
    }
}

fn write_mask_name(mask: u8) -> String {
    if mask == 0 {
        return "none".to_owned();
    }
    let mut name = String::new();
    if mask & COLOR_MASK_RED != 0 {
        name.push('r');
    }
    if mask & COLOR_MASK_GREEN != 0 {
        name.push('g');
    }
    if mask & COLOR_MASK_BLUE != 0 {
        name.push('b');
    }
    if mask & COLOR_MASK_ALPHA != 0 {
        name.push('a');
    }
    name
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parsed(specs: &[&str]) -> StateOverride {
        let mut state = StateOverride::default();
        for spec in specs {
            state.insert_spec(spec).unwrap();
        }
        state
    }

    #[test]
    fn specs_parse_summarize_and_resolve_slots() {
        let state = parsed(&[
            "cull=none",
            "depth-test=off",
            "depth-write=true",
            "depth-compare=less-equal",
            "stencil-test=false",
            "blend=on",
            "blend[2]=off",
            "write-mask=0xf",
            "write-mask[1]=ra",
            "write-mask[3]=0",
        ]);
        assert!(!state.is_empty());
        assert_eq!(
            state.summary(),
            vec![
                "cull=none",
                "depth-test=off",
                "depth-write=on",
                "depth-compare=less-equal",
                "stencil-test=off",
                "blend=on",
                "blend[2]=off",
                "write-mask=rgba",
                "write-mask[1]=ra",
                "write-mask[3]=none",
            ]
        );
        assert_eq!(state.blend.resolved(0), Some(true));
        assert_eq!(state.blend.resolved(2), Some(false));
        assert_eq!(
            state.write_mask.resolved(1),
            Some(COLOR_MASK_RED | COLOR_MASK_ALPHA)
        );
        assert_eq!(state.write_mask.resolved(3), Some(0));
        assert!(state.write_mask.has_slot_specific());
    }

    #[test]
    fn specs_reject_malformed_duplicates_and_unknown_keys() {
        let mut state = StateOverride::default();
        assert!(state.insert_spec("cull").unwrap_err().contains("KEY=VALUE"));
        assert!(state.insert_spec("cull=").unwrap_err().contains("no value"));
        assert!(
            state
                .insert_spec("cull[0]=none")
                .unwrap_err()
                .contains("slot")
        );
        assert!(
            state
                .insert_spec("blend=x")
                .unwrap_err()
                .contains("on or off")
        );
        assert!(state.insert_spec("blend=on").is_ok());
        assert!(
            state
                .insert_spec("blend=off")
                .unwrap_err()
                .contains("repeats blend")
        );
        assert!(state.insert_spec("blend[1]=on").is_ok());
        assert!(
            state
                .insert_spec("blend[1]=off")
                .unwrap_err()
                .contains("blend[1]")
        );
        assert!(state.insert_spec("blend[32]=on").is_err());
        assert!(
            state
                .insert_spec("write-mask=rgx")
                .unwrap_err()
                .contains("channel letters")
        );
        assert!(
            state
                .insert_spec("write-mask=16")
                .unwrap_err()
                .contains("exceeds 15")
        );
        assert!(
            state
                .insert_spec("write-mask=rr")
                .unwrap_err()
                .contains("repeats a channel")
        );
        assert!(
            state
                .insert_spec("write-mask=x")
                .unwrap_err()
                .contains("channel letters")
        );
        assert!(state.insert_spec("depth-compare=always").is_ok());
        assert!(
            state
                .insert_spec("depth-compare=always")
                .unwrap_err()
                .contains("repeats")
        );
        assert!(
            state
                .insert_spec("depth-test[1]=on")
                .unwrap_err()
                .contains("slot")
        );
        assert!(
            state
                .insert_spec("depth-test=maybe")
                .unwrap_err()
                .contains("on or off")
        );
        assert!(
            state
                .insert_spec("unknown=on")
                .unwrap_err()
                .contains("unknown")
        );
        assert!(
            state
                .insert_spec("cull]=none")
                .unwrap_err()
                .contains("unmatched")
        );
        assert!(
            state
                .insert_spec("cull[0=none")
                .unwrap_err()
                .contains("closing")
        );
    }

    #[test]
    fn backend_value_mappings_follow_each_api_encoding() {
        assert_eq!(FaceCull::None.vulkan(), 0);
        assert_eq!(FaceCull::Front.vulkan(), 1);
        assert_eq!(FaceCull::Back.vulkan(), 2);
        assert_eq!(FaceCull::None.direct3d(), 1);
        assert_eq!(FaceCull::Front.direct3d(), 2);
        assert_eq!(FaceCull::Back.direct3d(), 3);
        assert_eq!(FaceCull::Back.metal(), 2);
        assert_eq!(CompareOp::Never.direct3d(), 1);
        assert_eq!(CompareOp::Always.direct3d(), 8);
        assert_eq!(CompareOp::Never.vulkan(), 0);
        assert_eq!(CompareOp::GreaterEqual.metal(), 6);
        assert_eq!(CompareOp::LessEqual.name(), "less-equal");
        assert_eq!(metal_color_write_mask(COLOR_MASK_RED), 0x8);
        assert_eq!(metal_color_write_mask(COLOR_MASK_GREEN), 0x4);
        assert_eq!(metal_color_write_mask(COLOR_MASK_BLUE), 0x2);
        assert_eq!(metal_color_write_mask(COLOR_MASK_ALPHA), 0x1);
        assert_eq!(metal_color_write_mask(COLOR_MASK_ALL), 0xf);
        assert_eq!(metal_color_write_mask(0), 0);
    }
}
