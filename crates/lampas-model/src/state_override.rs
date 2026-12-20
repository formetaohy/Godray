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
pub enum FrontFace {
    Clockwise,
    CounterClockwise,
}

impl FrontFace {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Clockwise => "cw",
            Self::CounterClockwise => "ccw",
        }
    }

    pub const fn vulkan(self) -> u32 {
        match self {
            Self::Clockwise => 1,
            Self::CounterClockwise => 0,
        }
    }

    pub const fn direct3d_ccw(self) -> bool {
        matches!(self, Self::CounterClockwise)
    }

    pub const fn metal(self) -> u32 {
        match self {
            Self::Clockwise => 0,
            Self::CounterClockwise => 1,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FillMode {
    Solid,
    Wireframe,
}

impl FillMode {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Solid => "solid",
            Self::Wireframe => "wireframe",
        }
    }

    pub const fn vulkan(self) -> u32 {
        match self {
            Self::Solid => 0,
            Self::Wireframe => 1,
        }
    }

    pub const fn direct3d(self) -> u32 {
        match self {
            Self::Solid => 3,
            Self::Wireframe => 2,
        }
    }

    pub const fn metal(self) -> u32 {
        match self {
            Self::Solid => 0,
            Self::Wireframe => 1,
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlendFactor {
    Zero,
    One,
    SrcColor,
    OneMinusSrcColor,
    SrcAlpha,
    OneMinusSrcAlpha,
    DstColor,
    OneMinusDstColor,
    DstAlpha,
    OneMinusDstAlpha,
    SrcAlphaSaturate,
    ConstantColor,
    OneMinusConstantColor,
    ConstantAlpha,
    OneMinusConstantAlpha,
    Src1Color,
    OneMinusSrc1Color,
    Src1Alpha,
    OneMinusSrc1Alpha,
}

impl BlendFactor {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Zero => "zero",
            Self::One => "one",
            Self::SrcColor => "src-color",
            Self::OneMinusSrcColor => "one-minus-src-color",
            Self::SrcAlpha => "src-alpha",
            Self::OneMinusSrcAlpha => "one-minus-src-alpha",
            Self::DstColor => "dst-color",
            Self::OneMinusDstColor => "one-minus-dst-color",
            Self::DstAlpha => "dst-alpha",
            Self::OneMinusDstAlpha => "one-minus-dst-alpha",
            Self::SrcAlphaSaturate => "src-alpha-saturate",
            Self::ConstantColor => "constant-color",
            Self::OneMinusConstantColor => "one-minus-constant-color",
            Self::ConstantAlpha => "constant-alpha",
            Self::OneMinusConstantAlpha => "one-minus-constant-alpha",
            Self::Src1Color => "src1-color",
            Self::OneMinusSrc1Color => "one-minus-src1-color",
            Self::Src1Alpha => "src1-alpha",
            Self::OneMinusSrc1Alpha => "one-minus-src1-alpha",
        }
    }

    pub const fn vulkan(self) -> u32 {
        match self {
            Self::Zero => 0,
            Self::One => 1,
            Self::SrcColor => 2,
            Self::OneMinusSrcColor => 3,
            Self::DstColor => 4,
            Self::OneMinusDstColor => 5,
            Self::SrcAlpha => 6,
            Self::OneMinusSrcAlpha => 7,
            Self::DstAlpha => 8,
            Self::OneMinusDstAlpha => 9,
            Self::ConstantColor => 10,
            Self::OneMinusConstantColor => 11,
            Self::ConstantAlpha => 12,
            Self::OneMinusConstantAlpha => 13,
            Self::SrcAlphaSaturate => 14,
            Self::Src1Color => 15,
            Self::OneMinusSrc1Color => 16,
            Self::Src1Alpha => 17,
            Self::OneMinusSrc1Alpha => 18,
        }
    }

    pub const fn direct3d(self) -> u32 {
        match self {
            Self::Zero => 1,
            Self::One => 2,
            Self::SrcColor => 3,
            Self::OneMinusSrcColor => 4,
            Self::SrcAlpha => 5,
            Self::OneMinusSrcAlpha => 6,
            Self::DstAlpha => 7,
            Self::OneMinusDstAlpha => 8,
            Self::DstColor => 9,
            Self::OneMinusDstColor => 10,
            Self::SrcAlphaSaturate => 11,
            Self::ConstantColor | Self::ConstantAlpha => 14,
            Self::OneMinusConstantColor | Self::OneMinusConstantAlpha => 15,
            Self::Src1Color => 16,
            Self::OneMinusSrc1Color => 17,
            Self::Src1Alpha => 18,
            Self::OneMinusSrc1Alpha => 19,
        }
    }

    pub const fn metal(self) -> u32 {
        match self {
            Self::Zero => 0,
            Self::One => 1,
            Self::SrcColor => 2,
            Self::OneMinusSrcColor => 3,
            Self::SrcAlpha => 4,
            Self::OneMinusSrcAlpha => 5,
            Self::DstColor => 6,
            Self::OneMinusDstColor => 7,
            Self::DstAlpha => 8,
            Self::OneMinusDstAlpha => 9,
            Self::SrcAlphaSaturate => 10,
            Self::ConstantColor => 11,
            Self::OneMinusConstantColor => 12,
            Self::ConstantAlpha => 13,
            Self::OneMinusConstantAlpha => 14,
            Self::Src1Color => 15,
            Self::OneMinusSrc1Color => 16,
            Self::Src1Alpha => 17,
            Self::OneMinusSrc1Alpha => 18,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlendOp {
    Add,
    Subtract,
    ReverseSubtract,
    Min,
    Max,
}

impl BlendOp {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Add => "add",
            Self::Subtract => "subtract",
            Self::ReverseSubtract => "reverse-subtract",
            Self::Min => "min",
            Self::Max => "max",
        }
    }

    pub const fn vulkan(self) -> u32 {
        match self {
            Self::Add => 0,
            Self::Subtract => 1,
            Self::ReverseSubtract => 2,
            Self::Min => 3,
            Self::Max => 4,
        }
    }

    pub const fn direct3d(self) -> u32 {
        self.vulkan() + 1
    }

    pub const fn metal(self) -> u32 {
        self.vulkan()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StencilOp {
    Keep,
    Zero,
    Replace,
    IncrementClamp,
    DecrementClamp,
    Invert,
    IncrementWrap,
    DecrementWrap,
}

impl StencilOp {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Keep => "keep",
            Self::Zero => "zero",
            Self::Replace => "replace",
            Self::IncrementClamp => "increment-clamp",
            Self::DecrementClamp => "decrement-clamp",
            Self::Invert => "invert",
            Self::IncrementWrap => "increment-wrap",
            Self::DecrementWrap => "decrement-wrap",
        }
    }

    pub const fn vulkan(self) -> u32 {
        match self {
            Self::Keep => 0,
            Self::Zero => 1,
            Self::Replace => 2,
            Self::IncrementClamp => 3,
            Self::DecrementClamp => 4,
            Self::Invert => 5,
            Self::IncrementWrap => 6,
            Self::DecrementWrap => 7,
        }
    }

    pub const fn direct3d(self) -> u32 {
        self.vulkan() + 1
    }

    pub const fn metal(self) -> u32 {
        self.vulkan()
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ViewportOverride {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub min_depth: f32,
    pub max_depth: f32,
}

impl ViewportOverride {
    pub fn summary(self) -> String {
        format!(
            "{},{},{},{},{},{}",
            number(self.x),
            number(self.y),
            number(self.width),
            number(self.height),
            number(self.min_depth),
            number(self.max_depth)
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScissorOverride {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl ScissorOverride {
    pub fn summary(self) -> String {
        format!("{},{},{},{}", self.left, self.top, self.right, self.bottom)
    }

    pub fn width(self) -> u32 {
        self.right.saturating_sub(self.left).max(0) as u32
    }

    pub fn height(self) -> u32 {
        self.bottom.saturating_sub(self.top).max(0) as u32
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DepthBiasOverride {
    pub constant: f32,
    pub slope: f32,
    pub clamp: f32,
}

impl DepthBiasOverride {
    pub fn summary(self) -> String {
        format!(
            "{},{},{}",
            number(self.constant),
            number(self.slope),
            number(self.clamp)
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StencilFaceOverride {
    pub fail: StencilOp,
    pub pass: StencilOp,
    pub zfail: StencilOp,
    pub compare: CompareOp,
}

impl StencilFaceOverride {
    pub fn summary(self) -> String {
        format!(
            "{},{},{},{}",
            self.fail.name(),
            self.pass.name(),
            self.zfail.name(),
            self.compare.name()
        )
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

    fn insert(&mut self, key: &str, slot: Option<u32>, value: T) -> Result<(), String> {
        match slot {
            None => {
                if self.all.replace(value).is_some() {
                    return Err(format!("state override repeats {key}"));
                }
            }
            Some(slot) => {
                if self.slots.insert(slot, value).is_some() {
                    return Err(format!("state override repeats {key}"));
                }
            }
        }
        Ok(())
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
    pub front_face: Option<FrontFace>,
    pub fill_mode: Option<FillMode>,
    pub depth_bias: Option<DepthBiasOverride>,
    pub viewport: Option<ViewportOverride>,
    pub scissor: Option<ScissorOverride>,
    pub stencil_reference: Option<u32>,
    pub stencil_read_mask: Option<u8>,
    pub stencil_write_mask: Option<u8>,
    pub stencil_front: Option<StencilFaceOverride>,
    pub stencil_back: Option<StencilFaceOverride>,
    pub blend_constants: Option<[f32; 4]>,
    pub alpha_to_coverage: Option<bool>,
    pub sample_mask: Option<u32>,
    pub blend_src_color: SlotOverride<BlendFactor>,
    pub blend_dst_color: SlotOverride<BlendFactor>,
    pub blend_color_op: SlotOverride<BlendOp>,
    pub blend_src_alpha: SlotOverride<BlendFactor>,
    pub blend_dst_alpha: SlotOverride<BlendFactor>,
    pub blend_alpha_op: SlotOverride<BlendOp>,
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
            && self.front_face.is_none()
            && self.fill_mode.is_none()
            && self.depth_bias.is_none()
            && self.viewport.is_none()
            && self.scissor.is_none()
            && self.stencil_reference.is_none()
            && self.stencil_read_mask.is_none()
            && self.stencil_write_mask.is_none()
            && self.stencil_front.is_none()
            && self.stencil_back.is_none()
            && self.blend_constants.is_none()
            && self.alpha_to_coverage.is_none()
            && self.sample_mask.is_none()
            && self.blend_src_color.is_empty()
            && self.blend_dst_color.is_empty()
            && self.blend_color_op.is_empty()
            && self.blend_src_alpha.is_empty()
            && self.blend_dst_alpha.is_empty()
            && self.blend_alpha_op.is_empty()
    }

    pub fn has_rasterizer_override(&self) -> bool {
        self.cull.is_some()
            || self.front_face.is_some()
            || self.fill_mode.is_some()
            || self.depth_bias.is_some()
    }

    pub fn has_depth_override(&self) -> bool {
        self.depth_test.is_some()
            || self.depth_write.is_some()
            || self.depth_compare.is_some()
            || self.stencil_test.is_some()
            || self.stencil_read_mask.is_some()
            || self.stencil_write_mask.is_some()
            || self.stencil_front.is_some()
            || self.stencil_back.is_some()
    }

    pub fn has_blend_override(&self) -> bool {
        !self.blend.is_empty()
            || !self.write_mask.is_empty()
            || self.alpha_to_coverage.is_some()
            || !self.blend_src_color.is_empty()
            || !self.blend_dst_color.is_empty()
            || !self.blend_color_op.is_empty()
            || !self.blend_src_alpha.is_empty()
            || !self.blend_dst_alpha.is_empty()
            || !self.blend_alpha_op.is_empty()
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
                let compare = parse_compare("depth-compare", value)?;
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
                self.blend.insert(key, slot, enabled)?;
            }
            "write-mask" => {
                let mask = parse_write_mask(value)?;
                self.write_mask.insert(key, slot, mask)?;
            }
            "front-face" => {
                reject_slot(key, slot)?;
                let front = parse_front_face(value)?;
                set_once(&mut self.front_face, front, "front-face")?;
            }
            "fill-mode" => {
                reject_slot(key, slot)?;
                let fill = parse_fill_mode(value)?;
                set_once(&mut self.fill_mode, fill, "fill-mode")?;
            }
            "depth-bias" => {
                reject_slot(key, slot)?;
                let bias = parse_depth_bias(value)?;
                set_once(&mut self.depth_bias, bias, "depth-bias")?;
            }
            "viewport" => {
                reject_slot(key, slot)?;
                let viewport = parse_viewport(value)?;
                set_once(&mut self.viewport, viewport, "viewport")?;
            }
            "scissor" => {
                reject_slot(key, slot)?;
                let scissor = parse_scissor(value)?;
                set_once(&mut self.scissor, scissor, "scissor")?;
            }
            "stencil-reference" => {
                reject_slot(key, slot)?;
                let reference = parse_u32("stencil-reference", value)?;
                set_once(&mut self.stencil_reference, reference, "stencil-reference")?;
            }
            "stencil-read-mask" => {
                reject_slot(key, slot)?;
                let mask = parse_byte_mask("stencil-read-mask", value)?;
                set_once(&mut self.stencil_read_mask, mask, "stencil-read-mask")?;
            }
            "stencil-write-mask" => {
                reject_slot(key, slot)?;
                let mask = parse_byte_mask("stencil-write-mask", value)?;
                set_once(&mut self.stencil_write_mask, mask, "stencil-write-mask")?;
            }
            "stencil-front" => {
                reject_slot(key, slot)?;
                let face = parse_stencil_face("stencil-front", value)?;
                set_once(&mut self.stencil_front, face, "stencil-front")?;
            }
            "stencil-back" => {
                reject_slot(key, slot)?;
                let face = parse_stencil_face("stencil-back", value)?;
                set_once(&mut self.stencil_back, face, "stencil-back")?;
            }
            "blend-constants" => {
                reject_slot(key, slot)?;
                let constants = parse_rgba("blend-constants", value)?;
                set_once(&mut self.blend_constants, constants, "blend-constants")?;
            }
            "alpha-to-coverage" => {
                reject_slot(key, slot)?;
                let enabled = parse_toggle("alpha-to-coverage", value)?;
                set_once(&mut self.alpha_to_coverage, enabled, "alpha-to-coverage")?;
            }
            "sample-mask" => {
                reject_slot(key, slot)?;
                let mask = parse_u32("sample-mask", value)?;
                set_once(&mut self.sample_mask, mask, "sample-mask")?;
            }
            "blend-src-color" => {
                let factor = parse_blend_factor(value)?;
                self.blend_src_color.insert(key, slot, factor)?;
            }
            "blend-dst-color" => {
                let factor = parse_blend_factor(value)?;
                self.blend_dst_color.insert(key, slot, factor)?;
            }
            "blend-color-op" => {
                let op = parse_blend_op(value)?;
                self.blend_color_op.insert(key, slot, op)?;
            }
            "blend-src-alpha" => {
                let factor = parse_blend_factor(value)?;
                self.blend_src_alpha.insert(key, slot, factor)?;
            }
            "blend-dst-alpha" => {
                let factor = parse_blend_factor(value)?;
                self.blend_dst_alpha.insert(key, slot, factor)?;
            }
            "blend-alpha-op" => {
                let op = parse_blend_op(value)?;
                self.blend_alpha_op.insert(key, slot, op)?;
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
        if let Some(value) = self.front_face {
            lines.push(format!("front-face={}", value.name()));
        }
        if let Some(value) = self.fill_mode {
            lines.push(format!("fill-mode={}", value.name()));
        }
        if let Some(value) = self.depth_bias {
            lines.push(format!("depth-bias={}", value.summary()));
        }
        if let Some(value) = self.viewport {
            lines.push(format!("viewport={}", value.summary()));
        }
        if let Some(value) = self.scissor {
            lines.push(format!("scissor={}", value.summary()));
        }
        if let Some(value) = self.stencil_reference {
            lines.push(format!("stencil-reference={value}"));
        }
        if let Some(value) = self.stencil_read_mask {
            lines.push(format!("stencil-read-mask={value:#x}"));
        }
        if let Some(value) = self.stencil_write_mask {
            lines.push(format!("stencil-write-mask={value:#x}"));
        }
        if let Some(value) = self.stencil_front {
            lines.push(format!("stencil-front={}", value.summary()));
        }
        if let Some(value) = self.stencil_back {
            lines.push(format!("stencil-back={}", value.summary()));
        }
        if let Some(value) = self.blend_constants {
            lines.push(format!(
                "blend-constants=({},{},{},{})",
                number(value[0]),
                number(value[1]),
                number(value[2]),
                number(value[3])
            ));
        }
        if let Some(value) = self.alpha_to_coverage {
            lines.push(format!("alpha-to-coverage={}", toggle_name(value)));
        }
        if let Some(value) = self.sample_mask {
            lines.push(format!("sample-mask={value:#x}"));
        }
        push_slot_summary(
            &mut lines,
            "blend-src-color",
            &self.blend_src_color,
            |value| value.name().to_owned(),
        );
        push_slot_summary(
            &mut lines,
            "blend-dst-color",
            &self.blend_dst_color,
            |value| value.name().to_owned(),
        );
        push_slot_summary(
            &mut lines,
            "blend-color-op",
            &self.blend_color_op,
            |value| value.name().to_owned(),
        );
        push_slot_summary(
            &mut lines,
            "blend-src-alpha",
            &self.blend_src_alpha,
            |value| value.name().to_owned(),
        );
        push_slot_summary(
            &mut lines,
            "blend-dst-alpha",
            &self.blend_dst_alpha,
            |value| value.name().to_owned(),
        );
        push_slot_summary(
            &mut lines,
            "blend-alpha-op",
            &self.blend_alpha_op,
            |value| value.name().to_owned(),
        );
        lines
    }
}

fn set_once<T>(target: &mut Option<T>, value: T, name: &str) -> Result<(), String> {
    if target.replace(value).is_some() {
        return Err(format!("state override repeats {name}"));
    }
    Ok(())
}

fn number(value: f32) -> String {
    format!("{value}")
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

fn parse_front_face(value: &str) -> Result<FrontFace, String> {
    match value {
        "cw" => Ok(FrontFace::Clockwise),
        "ccw" => Ok(FrontFace::CounterClockwise),
        _ => Err(format!(
            "state override front-face expects cw or ccw, got {value:?}"
        )),
    }
}

fn parse_fill_mode(value: &str) -> Result<FillMode, String> {
    match value {
        "solid" => Ok(FillMode::Solid),
        "wireframe" => Ok(FillMode::Wireframe),
        _ => Err(format!(
            "state override fill-mode expects solid or wireframe, got {value:?}"
        )),
    }
}

fn parse_compare(name: &str, value: &str) -> Result<CompareOp, String> {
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
            "state override {name} expects never, less, equal, less-equal, greater, not-equal, greater-equal or always, got {value:?}"
        )),
    }
}

fn parse_blend_factor(value: &str) -> Result<BlendFactor, String> {
    match value {
        "zero" => Ok(BlendFactor::Zero),
        "one" => Ok(BlendFactor::One),
        "src-color" => Ok(BlendFactor::SrcColor),
        "one-minus-src-color" => Ok(BlendFactor::OneMinusSrcColor),
        "src-alpha" => Ok(BlendFactor::SrcAlpha),
        "one-minus-src-alpha" => Ok(BlendFactor::OneMinusSrcAlpha),
        "dst-color" => Ok(BlendFactor::DstColor),
        "one-minus-dst-color" => Ok(BlendFactor::OneMinusDstColor),
        "dst-alpha" => Ok(BlendFactor::DstAlpha),
        "one-minus-dst-alpha" => Ok(BlendFactor::OneMinusDstAlpha),
        "src-alpha-saturate" => Ok(BlendFactor::SrcAlphaSaturate),
        "constant-color" => Ok(BlendFactor::ConstantColor),
        "one-minus-constant-color" => Ok(BlendFactor::OneMinusConstantColor),
        "constant-alpha" => Ok(BlendFactor::ConstantAlpha),
        "one-minus-constant-alpha" => Ok(BlendFactor::OneMinusConstantAlpha),
        "src1-color" => Ok(BlendFactor::Src1Color),
        "one-minus-src1-color" => Ok(BlendFactor::OneMinusSrc1Color),
        "src1-alpha" => Ok(BlendFactor::Src1Alpha),
        "one-minus-src1-alpha" => Ok(BlendFactor::OneMinusSrc1Alpha),
        _ => Err(format!(
            "state override blend factor expects a known factor name, got {value:?}"
        )),
    }
}

fn parse_blend_op(value: &str) -> Result<BlendOp, String> {
    match value {
        "add" => Ok(BlendOp::Add),
        "subtract" => Ok(BlendOp::Subtract),
        "reverse-subtract" => Ok(BlendOp::ReverseSubtract),
        "min" => Ok(BlendOp::Min),
        "max" => Ok(BlendOp::Max),
        _ => Err(format!(
            "state override blend operation expects add, subtract, reverse-subtract, min or max, got {value:?}"
        )),
    }
}

fn parse_stencil_op(value: &str) -> Result<StencilOp, String> {
    match value {
        "keep" => Ok(StencilOp::Keep),
        "zero" => Ok(StencilOp::Zero),
        "replace" => Ok(StencilOp::Replace),
        "increment-clamp" => Ok(StencilOp::IncrementClamp),
        "decrement-clamp" => Ok(StencilOp::DecrementClamp),
        "invert" => Ok(StencilOp::Invert),
        "increment-wrap" => Ok(StencilOp::IncrementWrap),
        "decrement-wrap" => Ok(StencilOp::DecrementWrap),
        _ => Err(format!(
            "state override stencil operation expects keep, zero, replace, increment-clamp, decrement-clamp, invert, increment-wrap or decrement-wrap, got {value:?}"
        )),
    }
}

fn parse_stencil_face(name: &str, value: &str) -> Result<StencilFaceOverride, String> {
    let fields: Vec<&str> = value.split(',').map(str::trim).collect();
    if fields.len() != 4 {
        return Err(format!(
            "state override {name} expects fail,pass,zfail,compare, got {value:?}"
        ));
    }
    Ok(StencilFaceOverride {
        fail: parse_stencil_op(fields[0])?,
        pass: parse_stencil_op(fields[1])?,
        zfail: parse_stencil_op(fields[2])?,
        compare: parse_compare(name, fields[3])?,
    })
}

fn parse_floats(name: &str, value: &str, count: usize) -> Result<Vec<f32>, String> {
    let mut values = Vec::with_capacity(count);
    for field in value.split(',') {
        let parsed = field
            .trim()
            .parse::<f32>()
            .map_err(|_| format!("state override {name} {field:?} is not a number"))?;
        if !parsed.is_finite() {
            return Err(format!("state override {name} {field:?} is not finite"));
        }
        values.push(parsed);
    }
    if values.len() != count {
        return Err(format!(
            "state override {name} expects {count} comma separated numbers, got {value:?}"
        ));
    }
    Ok(values)
}

fn parse_depth_bias(value: &str) -> Result<DepthBiasOverride, String> {
    let values = parse_floats("depth-bias", value, 3)?;
    Ok(DepthBiasOverride {
        constant: values[0],
        slope: values[1],
        clamp: values[2],
    })
}

fn parse_rgba(name: &str, value: &str) -> Result<[f32; 4], String> {
    let values = parse_floats(name, value, 4)?;
    Ok([values[0], values[1], values[2], values[3]])
}

fn parse_viewport(value: &str) -> Result<ViewportOverride, String> {
    let fields: Vec<&str> = value.split(',').map(str::trim).collect();
    if fields.len() != 4 && fields.len() != 6 {
        return Err(format!(
            "state override viewport expects x,y,width,height[,min-depth,max-depth], got {value:?}"
        ));
    }
    let mut numbers = Vec::with_capacity(fields.len());
    for field in fields {
        let parsed = field
            .parse::<f32>()
            .map_err(|_| format!("state override viewport {field:?} is not a number"))?;
        if !parsed.is_finite() {
            return Err(format!("state override viewport {field:?} is not finite"));
        }
        numbers.push(parsed);
    }
    let (min_depth, max_depth) = if numbers.len() == 6 {
        (numbers[4], numbers[5])
    } else {
        (0.0, 1.0)
    };
    Ok(ViewportOverride {
        x: numbers[0],
        y: numbers[1],
        width: numbers[2],
        height: numbers[3],
        min_depth,
        max_depth,
    })
}

fn parse_scissor(value: &str) -> Result<ScissorOverride, String> {
    let fields: Vec<&str> = value.split(',').map(str::trim).collect();
    if fields.len() != 4 {
        return Err(format!(
            "state override scissor expects left,top,right,bottom, got {value:?}"
        ));
    }
    let mut numbers = [0i32; 4];
    for (index, field) in fields.iter().enumerate() {
        numbers[index] = field
            .parse::<i32>()
            .map_err(|_| format!("state override scissor {field:?} is not an integer"))?;
    }
    if numbers[2] < numbers[0] || numbers[3] < numbers[1] {
        return Err(format!(
            "state override scissor expects right >= left and bottom >= top, got {value:?}"
        ));
    }
    Ok(ScissorOverride {
        left: numbers[0],
        top: numbers[1],
        right: numbers[2],
        bottom: numbers[3],
    })
}

fn parse_u32(name: &str, value: &str) -> Result<u32, String> {
    if let Some(hex) = value.strip_prefix("0x") {
        return u32::from_str_radix(hex, 16)
            .map_err(|_| format!("state override {name} {value:?} is not hexadecimal"));
    }
    value
        .parse::<u32>()
        .map_err(|_| format!("state override {name} {value:?} is not a number"))
}

fn parse_byte_mask(name: &str, value: &str) -> Result<u8, String> {
    let mask = if let Some(hex) = value.strip_prefix("0x") {
        u8::from_str_radix(hex, 16)
            .map_err(|_| format!("state override {name} {value:?} is not hexadecimal"))?
    } else {
        value
            .parse::<u8>()
            .map_err(|_| format!("state override {name} {value:?} is not a number"))?
    };
    Ok(mask)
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
    fn specs_parse_extended_state_fields() {
        let state = parsed(&[
            "front-face=ccw",
            "fill-mode=wireframe",
            "depth-bias=1.5,0.25,0.5",
            "viewport=0,0,640,480",
            "scissor=1,2,63,62",
            "stencil-reference=7",
            "stencil-read-mask=0xff",
            "stencil-write-mask=15",
            "stencil-front=keep,replace,zero,less-equal",
            "stencil-back=invert,keep,keep,always",
            "blend-constants=1,0.5,0.25,1",
            "alpha-to-coverage=on",
            "sample-mask=0xff",
            "blend-src-color=src-alpha",
            "blend-dst-color[1]=one-minus-src-alpha",
            "blend-color-op=add",
            "blend-src-alpha=one",
            "blend-dst-alpha=zero",
            "blend-alpha-op=reverse-subtract",
        ]);
        assert!(!state.is_empty());
        assert_eq!(
            state.summary(),
            vec![
                "front-face=ccw",
                "fill-mode=wireframe",
                "depth-bias=1.5,0.25,0.5",
                "viewport=0,0,640,480,0,1",
                "scissor=1,2,63,62",
                "stencil-reference=7",
                "stencil-read-mask=0xff",
                "stencil-write-mask=0xf",
                "stencil-front=keep,replace,zero,less-equal",
                "stencil-back=invert,keep,keep,always",
                "blend-constants=(1,0.5,0.25,1)",
                "alpha-to-coverage=on",
                "sample-mask=0xff",
                "blend-src-color=src-alpha",
                "blend-dst-color[1]=one-minus-src-alpha",
                "blend-color-op=add",
                "blend-src-alpha=one",
                "blend-dst-alpha=zero",
                "blend-alpha-op=reverse-subtract",
            ]
        );
        assert_eq!(state.blend_dst_color.resolved(0), None);
        assert_eq!(
            state.blend_dst_color.resolved(1),
            Some(BlendFactor::OneMinusSrcAlpha)
        );
        assert!(state.has_rasterizer_override());
        assert!(state.has_depth_override());
        assert!(state.has_blend_override());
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
        assert!(
            state
                .insert_spec("front-face=sideways")
                .unwrap_err()
                .contains("cw or ccw")
        );
        assert!(
            state
                .insert_spec("fill-mode=point")
                .unwrap_err()
                .contains("solid or wireframe")
        );
        assert!(
            state
                .insert_spec("depth-bias=1,2")
                .unwrap_err()
                .contains("3 comma")
        );
        assert!(
            state
                .insert_spec("viewport=0,0,64")
                .unwrap_err()
                .contains("viewport expects")
        );
        assert!(
            state
                .insert_spec("scissor=10,0,5,10")
                .unwrap_err()
                .contains("right >= left")
        );
        assert!(
            state
                .insert_spec("blend-src-color=sideways")
                .unwrap_err()
                .contains("blend factor")
        );
        assert!(
            state
                .insert_spec("blend-color-op=sideways")
                .unwrap_err()
                .contains("blend operation")
        );
        assert!(
            state
                .insert_spec("stencil-front=keep,keep,keep,sideways")
                .unwrap_err()
                .contains("stencil-front expects")
        );
        assert!(
            state
                .insert_spec("stencil-back=keep,keep")
                .unwrap_err()
                .contains("fail,pass,zfail,compare")
        );
        assert!(state.insert_spec("sample-mask=0xffff").is_ok());
        assert!(
            state
                .insert_spec("sample-mask=1")
                .unwrap_err()
                .contains("repeats sample-mask")
        );
        assert!(
            state
                .insert_spec("stencil-read-mask=256")
                .unwrap_err()
                .contains("not a number")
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
        assert_eq!(FrontFace::Clockwise.vulkan(), 1);
        assert_eq!(FrontFace::CounterClockwise.vulkan(), 0);
        assert!(FrontFace::CounterClockwise.direct3d_ccw());
        assert_eq!(FrontFace::CounterClockwise.metal(), 1);
        assert_eq!(FillMode::Solid.direct3d(), 3);
        assert_eq!(FillMode::Wireframe.direct3d(), 2);
        assert_eq!(FillMode::Wireframe.vulkan(), 1);
        assert_eq!(FillMode::Wireframe.metal(), 1);
        assert_eq!(BlendFactor::SrcColor.vulkan(), 2);
        assert_eq!(BlendFactor::SrcColor.direct3d(), 3);
        assert_eq!(BlendFactor::SrcColor.metal(), 2);
        assert_eq!(BlendFactor::DstColor.vulkan(), 4);
        assert_eq!(BlendFactor::DstColor.direct3d(), 9);
        assert_eq!(BlendFactor::DstColor.metal(), 6);
        assert_eq!(BlendFactor::SrcAlpha.vulkan(), 6);
        assert_eq!(BlendFactor::SrcAlpha.direct3d(), 5);
        assert_eq!(BlendFactor::SrcAlpha.metal(), 4);
        assert_eq!(BlendFactor::ConstantColor.metal(), 11);
        assert_eq!(BlendFactor::Src1Color.metal(), 15);
        assert_eq!(BlendOp::Add.direct3d(), 1);
        assert_eq!(BlendOp::Max.vulkan(), 4);
        assert_eq!(BlendOp::Max.metal(), 4);
        assert_eq!(StencilOp::Replace.vulkan(), 2);
        assert_eq!(StencilOp::Replace.direct3d(), 3);
        assert_eq!(StencilOp::Replace.metal(), 2);
        assert_eq!(StencilOp::DecrementWrap.direct3d(), 8);
        assert_eq!(metal_color_write_mask(COLOR_MASK_RED), 0x8);
        assert_eq!(metal_color_write_mask(COLOR_MASK_GREEN), 0x4);
        assert_eq!(metal_color_write_mask(COLOR_MASK_BLUE), 0x2);
        assert_eq!(metal_color_write_mask(COLOR_MASK_ALPHA), 0x1);
        assert_eq!(metal_color_write_mask(COLOR_MASK_ALL), 0xf);
        assert_eq!(metal_color_write_mask(0), 0);
    }
}
