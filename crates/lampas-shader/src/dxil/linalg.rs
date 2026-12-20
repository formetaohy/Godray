#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MatrixType {
    pub component: u32,
    pub rows: u32,
    pub columns: u32,
    pub usage: u32,
    pub scope: u32,
}

impl MatrixType {
    pub const fn component_name(self) -> &'static str {
        match self.component {
            1 => "bool",
            2 => "i16",
            3 => "u16",
            4 => "i32",
            5 => "u32",
            6 => "i64",
            7 => "u64",
            8 => "f16",
            9 => "f32",
            10 => "f64",
            11 => "snorm_f16",
            12 => "unorm_f16",
            13 => "snorm_f32",
            14 => "unorm_f32",
            15 => "snorm_f64",
            16 => "unorm_f64",
            17 => "packed_s8x32",
            18 => "packed_u8x32",
            19 => "i8",
            20 => "u8",
            21 => "f8_e4m3fn",
            22 => "f8_e5m2",
            23 => "bf16",
            _ => "unknown",
        }
    }

    pub const fn usage_name(self) -> &'static str {
        match self.usage {
            0 => "a",
            1 => "b",
            2 => "accumulator",
            _ => "unknown",
        }
    }

    pub const fn scope_name(self) -> &'static str {
        match self.scope {
            0 => "thread",
            1 => "wave",
            2 => "thread group",
            _ => "unknown",
        }
    }
}

pub fn parse_type_name(name: &str) -> Option<MatrixType> {
    let rest = name.strip_prefix("%dx.types.LinAlgMatrixC")?;
    let (component, rest) = rest.split_once('M')?;
    let (rows, rest) = rest.split_once('N')?;
    let (columns, rest) = rest.split_once('U')?;
    let (usage, scope) = rest.split_once('S')?;
    Some(MatrixType {
        component: component.parse().ok()?,
        rows: rows.parse().ok()?,
        columns: columns.parse().ok()?,
        usage: usage.parse().ok()?,
        scope: scope.parse().ok()?,
    })
}

pub fn is_intrinsic(name: &str) -> bool {
    name.starts_with("linAlg")
}

pub fn is_write_intrinsic(name: &str) -> bool {
    matches!(
        name,
        "linAlgMatrixStoreToDescriptor"
            | "linAlgMatrixStoreToMemory"
            | "linAlgMatrixAccumulateToDescriptor"
            | "linAlgMatrixAccumulateToMemory"
            | "linAlgVectorAccumulateToDescriptor"
            | "rawBufferVectorStore"
    )
}
