pub(crate) fn d3d_fill_mode(value: u32) -> String {
    match value {
        2 => "WIREFRAME".to_owned(),
        3 => "SOLID".to_owned(),
        other => other.to_string(),
    }
}

pub(crate) fn d3d_cull_mode(value: u32) -> String {
    match value {
        1 => "NONE".to_owned(),
        2 => "FRONT".to_owned(),
        3 => "BACK".to_owned(),
        other => other.to_string(),
    }
}

pub(crate) fn d3d_blend_factor(value: u32) -> String {
    match value {
        1 => "ZERO".to_owned(),
        2 => "ONE".to_owned(),
        3 => "SRC_COLOR".to_owned(),
        4 => "ONE_MINUS_SRC_COLOR".to_owned(),
        5 => "SRC_ALPHA".to_owned(),
        6 => "ONE_MINUS_SRC_ALPHA".to_owned(),
        7 => "DST_ALPHA".to_owned(),
        8 => "ONE_MINUS_DST_ALPHA".to_owned(),
        9 => "DST_COLOR".to_owned(),
        10 => "ONE_MINUS_DST_COLOR".to_owned(),
        11 => "SRC_ALPHA_SATURATE".to_owned(),
        14 => "CONSTANT_COLOR".to_owned(),
        15 => "ONE_MINUS_CONSTANT_COLOR".to_owned(),
        16 => "SRC1_COLOR".to_owned(),
        17 => "ONE_MINUS_SRC1_COLOR".to_owned(),
        18 => "SRC1_ALPHA".to_owned(),
        19 => "ONE_MINUS_SRC1_ALPHA".to_owned(),
        other => other.to_string(),
    }
}

pub(crate) fn d3d_blend_op(value: u32) -> String {
    match value {
        1 => "ADD".to_owned(),
        2 => "SUBTRACT".to_owned(),
        3 => "REVERSE_SUBTRACT".to_owned(),
        4 => "MIN".to_owned(),
        5 => "MAX".to_owned(),
        other => other.to_string(),
    }
}

pub(crate) fn d3d_compare_op(value: u32) -> String {
    match value {
        1 => "NEVER".to_owned(),
        2 => "LESS".to_owned(),
        3 => "EQUAL".to_owned(),
        4 => "LESS_OR_EQUAL".to_owned(),
        5 => "GREATER".to_owned(),
        6 => "NOT_EQUAL".to_owned(),
        7 => "GREATER_OR_EQUAL".to_owned(),
        8 => "ALWAYS".to_owned(),
        other => other.to_string(),
    }
}

pub(crate) fn d3d_stencil_op(value: u32) -> String {
    match value {
        1 => "KEEP".to_owned(),
        2 => "ZERO".to_owned(),
        3 => "REPLACE".to_owned(),
        4 => "INCREMENT_AND_CLAMP".to_owned(),
        5 => "DECREMENT_AND_CLAMP".to_owned(),
        6 => "INVERT".to_owned(),
        7 => "INCREMENT_AND_WRAP".to_owned(),
        8 => "DECREMENT_AND_WRAP".to_owned(),
        other => other.to_string(),
    }
}

pub(crate) fn d3d_logic_op(value: u32) -> String {
    match value {
        0 => "CLEAR".to_owned(),
        1 => "SET".to_owned(),
        2 => "COPY".to_owned(),
        3 => "COPY_INVERTED".to_owned(),
        4 => "NOOP".to_owned(),
        5 => "INVERT".to_owned(),
        6 => "AND".to_owned(),
        7 => "NAND".to_owned(),
        8 => "OR".to_owned(),
        9 => "NOR".to_owned(),
        10 => "XOR".to_owned(),
        11 => "EQUIV".to_owned(),
        12 => "AND_REVERSE".to_owned(),
        13 => "AND_INVERTED".to_owned(),
        14 => "OR_REVERSE".to_owned(),
        15 => "OR_INVERTED".to_owned(),
        other => other.to_string(),
    }
}

pub(crate) fn d3d_root_visibility(value: u32) -> String {
    match value {
        0 => "all".to_owned(),
        1 => "vertex".to_owned(),
        2 => "hull".to_owned(),
        3 => "domain".to_owned(),
        4 => "geometry".to_owned(),
        5 => "pixel".to_owned(),
        6 => "amplification".to_owned(),
        7 => "mesh".to_owned(),
        other => other.to_string(),
    }
}

pub(crate) fn d3d_range_type(value: u32) -> String {
    match value {
        0 => "srv".to_owned(),
        1 => "uav".to_owned(),
        2 => "cbv".to_owned(),
        3 => "sampler".to_owned(),
        4 => "acceleration-structure".to_owned(),
        other => other.to_string(),
    }
}

pub(crate) fn dxgi_format(value: u32) -> String {
    match value {
        21 => return "R32_FLOAT_X8X24_TYPELESS".to_owned(),
        22 => return "X32_TYPELESS_G8X24_UINT".to_owned(),
        _ => {}
    }
    godray_image::PixelFormat::from_dxgi_code(value).map_or_else(
        || format!("{value:#x}"),
        |format| format.bare_name().to_owned(),
    )
}

pub(crate) fn d3d_texture_address(value: u32) -> String {
    match value {
        1 => "WRAP".to_owned(),
        2 => "MIRROR".to_owned(),
        3 => "CLAMP".to_owned(),
        4 => "BORDER".to_owned(),
        5 => "MIRROR_ONCE".to_owned(),
        other => other.to_string(),
    }
}

pub(crate) fn binding_kind(kind: godray_shader::BindingKind) -> (&'static str, u32) {
    use godray_shader::BindingKind;
    match kind {
        BindingKind::UniformBuffer => ("cbuffer", 2),
        BindingKind::StorageBuffer { read_only: true }
        | BindingKind::StorageImage { read_only: true } => ("srv", 0),
        BindingKind::StorageBuffer { read_only: false }
        | BindingKind::StorageImage { read_only: false } => ("uav", 1),
        BindingKind::SampledImage { .. } | BindingKind::InputAttachment => ("srv", 0),
        BindingKind::Sampler { .. } => ("sampler", 3),
        BindingKind::AccelerationStructure => ("acceleration-structure", 4),
        BindingKind::Tensor { read_only: true } => ("tensor", 0),
        BindingKind::Tensor { read_only: false } => ("tensor", 1),
    }
}
