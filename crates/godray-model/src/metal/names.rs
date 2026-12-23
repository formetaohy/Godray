pub fn compare_function(value: u32) -> Option<&'static str> {
    match value {
        0 => Some("NEVER"),
        1 => Some("LESS"),
        2 => Some("EQUAL"),
        3 => Some("LESS_OR_EQUAL"),
        4 => Some("GREATER"),
        5 => Some("NOT_EQUAL"),
        6 => Some("GREATER_OR_EQUAL"),
        7 => Some("ALWAYS"),
        _ => None,
    }
}

pub fn stencil_operation(value: u32) -> Option<&'static str> {
    match value {
        0 => Some("KEEP"),
        1 => Some("ZERO"),
        2 => Some("REPLACE"),
        3 => Some("INCREMENT_AND_CLAMP"),
        4 => Some("DECREMENT_AND_CLAMP"),
        5 => Some("INVERT"),
        6 => Some("INCREMENT_AND_WRAP"),
        7 => Some("DECREMENT_AND_WRAP"),
        _ => None,
    }
}

pub fn blend_factor(value: u32) -> Option<&'static str> {
    match value {
        0 => Some("ZERO"),
        1 => Some("ONE"),
        2 => Some("SRC_COLOR"),
        3 => Some("ONE_MINUS_SRC_COLOR"),
        4 => Some("SRC_ALPHA"),
        5 => Some("ONE_MINUS_SRC_ALPHA"),
        6 => Some("DST_COLOR"),
        7 => Some("ONE_MINUS_DST_COLOR"),
        8 => Some("DST_ALPHA"),
        9 => Some("ONE_MINUS_DST_ALPHA"),
        10 => Some("SRC_ALPHA_SATURATE"),
        11 => Some("CONSTANT_COLOR"),
        12 => Some("ONE_MINUS_CONSTANT_COLOR"),
        13 => Some("CONSTANT_ALPHA"),
        14 => Some("ONE_MINUS_CONSTANT_ALPHA"),
        15 => Some("SRC1_COLOR"),
        16 => Some("ONE_MINUS_SRC1_COLOR"),
        17 => Some("SRC1_ALPHA"),
        18 => Some("ONE_MINUS_SRC1_ALPHA"),
        19 => Some("UNSPECIALIZED"),
        _ => None,
    }
}

pub fn blend_operation(value: u32) -> Option<&'static str> {
    match value {
        0 => Some("ADD"),
        1 => Some("SUBTRACT"),
        2 => Some("REVERSE_SUBTRACT"),
        3 => Some("MIN"),
        4 => Some("MAX"),
        5 => Some("UNSPECIALIZED"),
        _ => None,
    }
}

pub fn triangle_fill_mode(value: u32) -> Option<&'static str> {
    match value {
        0 => Some("SOLID"),
        1 => Some("WIREFRAME"),
        _ => None,
    }
}

pub fn cull_mode(value: u32) -> Option<&'static str> {
    match value {
        0 => Some("NONE"),
        1 => Some("FRONT"),
        2 => Some("BACK"),
        _ => None,
    }
}

pub const fn front_ccw(winding: u32) -> bool {
    winding == 1
}

pub const fn depth_clip(mode: u32) -> bool {
    mode == 0
}

pub const fn color_write_mask(mask: u64) -> u64 {
    let mut canonical = 0u64;
    if mask & (1 << 3) != 0 {
        canonical |= 1;
    }
    if mask & (1 << 2) != 0 {
        canonical |= 2;
    }
    if mask & (1 << 1) != 0 {
        canonical |= 4;
    }
    if mask & 1 != 0 {
        canonical |= 8;
    }
    canonical
}

pub const fn blend_enabled(state: u32) -> bool {
    state == super::pipeline::BLEND_STATE_ENABLED
}
