use crate::interface::ScalarKind;
use crate::reflect::ShaderStage;

mod dxbc;
mod dxil;
mod metallib;
mod msl;
mod spirv;

pub use dxbc::dxbc;
pub use dxil::dxil;
pub use metallib::metallib;
pub use msl::msl;
pub use spirv::spirv;

const MAX_COLUMNS: usize = 1024;

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct StageColumn {
    pub name: String,
    pub semantic: Option<String>,
    pub location: Option<u32>,
    pub component: Option<u32>,
    pub format: String,
    pub builtin: Option<String>,
    pub components: u8,
    pub array: Option<u32>,
    pub patch: bool,
    pub per_primitive: bool,
    pub flat: bool,
    pub no_perspective: bool,
    pub centroid: bool,
    pub sample: bool,
    pub interpolation_known: bool,
}

impl StageColumn {
    pub(crate) fn push(columns: &mut Vec<StageColumn>, column: StageColumn) -> crate::Result<()> {
        if columns.len() >= MAX_COLUMNS {
            return Err(crate::Error::LayoutOverflow);
        }
        columns.push(column);
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct StageIo {
    pub inputs: Vec<StageColumn>,
    pub outputs: Vec<StageColumn>,
}

pub(crate) fn scalar_name(kind: ScalarKind, width: u32) -> &'static str {
    match (kind, width) {
        (ScalarKind::Float, 16) => "half",
        (ScalarKind::Float, 64) => "double",
        (ScalarKind::Float, _) => "float",
        (ScalarKind::SignedInt, 8) => "int8",
        (ScalarKind::SignedInt, 16) => "int16",
        (ScalarKind::SignedInt, 64) => "int64",
        (ScalarKind::SignedInt, _) => "int",
        (ScalarKind::UnsignedInt, 8) => "uint8",
        (ScalarKind::UnsignedInt, 16) => "uint16",
        (ScalarKind::UnsignedInt, 64) => "uint64",
        (ScalarKind::UnsignedInt, _) => "uint",
        (ScalarKind::Bool, _) => "bool",
        (ScalarKind::BFloat16, _) => "bfloat16",
        (ScalarKind::Float8E4M3, _) => "float8_e4m3",
        (ScalarKind::Float8E5M2, _) => "float8_e5m2",
        (ScalarKind::Float6E2M3, _) => "float6_e2m3",
        (ScalarKind::Float6E3M2, _) => "float6_e3m2",
        (ScalarKind::Float4E2M1, _) => "float4_e2m1",
        (ScalarKind::Float8E8M0, _) => "float8_e8m0",
        (ScalarKind::MxInt8, _) => "mxint8",
    }
}

pub(crate) fn vector_format(kind: ScalarKind, width: u32, count: u32) -> String {
    let base = scalar_name(kind, width);
    if count <= 1 {
        base.to_owned()
    } else if base.ends_with(|character: char| character.is_ascii_digit()) {
        format!("{base}x{count}")
    } else {
        format!("{base}{count}")
    }
}

pub(crate) fn layout_format(layout: &crate::layout::LayoutType) -> Option<(String, u8)> {
    use crate::layout::LayoutType;
    match layout {
        LayoutType::Scalar(scalar) => Some((vector_format(scalar.kind, scalar.width, 1), 1)),
        LayoutType::Vector { scalar, count } => Some((
            vector_format(scalar.kind, scalar.width, *count),
            u8::try_from(*count).unwrap_or(u8::MAX),
        )),
        LayoutType::Matrix {
            scalar,
            rows,
            columns,
            ..
        } => Some((
            format!(
                "{}x{}x{}",
                scalar_name(scalar.kind, scalar.width),
                columns,
                rows
            ),
            u8::try_from(*rows).unwrap_or(u8::MAX),
        )),
        LayoutType::Padded { inner, .. } => layout_format(inner),
        LayoutType::BlockScaled { scalar, block } => Some((
            format!("{}x{}", scalar_name(scalar.kind, scalar.width), block),
            u8::try_from(*block).unwrap_or(u8::MAX),
        )),
        LayoutType::Array { .. } | LayoutType::Struct { .. } | LayoutType::Opaque { .. } => None,
    }
}

pub(crate) fn stage_label(stage: ShaderStage) -> &'static str {
    stage.name()
}

pub fn shader_io(code: &[u8], stage: ShaderStage) -> crate::Result<StageIo> {
    if crate::dxil::is_dxil_container(code) {
        dxil(code, stage)
    } else {
        dxbc(code)
    }
}

pub fn shader_io_entry(
    code: &[u8],
    stage: ShaderStage,
    entry: Option<&str>,
) -> crate::Result<StageIo> {
    if crate::dxil::is_dxil_container(code) {
        dxil::dxil_with_entry(code, stage, entry)
    } else {
        dxbc(code)
    }
}
