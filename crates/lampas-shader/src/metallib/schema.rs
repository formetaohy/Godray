#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Base {
    None,
    Utype,
    Bool,
    Byte,
    Ubyte,
    Short,
    Ushort,
    Int,
    Uint,
    Long,
    Ulong,
    Float,
    Double,
    String,
    Vector,
    Obj,
    Union,
    Array,
    Vector64,
    Utype32,
}

impl Base {
    pub fn scalar_size(self) -> Option<u32> {
        Some(match self {
            Base::Utype | Base::Bool | Base::Byte | Base::Ubyte => 1,
            Base::Short | Base::Ushort => 2,
            Base::Utype32 | Base::Int | Base::Uint | Base::Float => 4,
            Base::Long | Base::Ulong | Base::Double => 8,
            _ => return None,
        })
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Type {
    pub base: Base,
    pub element: Base,
    pub index: i32,
    pub fixed_length: u16,
}

#[derive(Clone, Copy, Debug)]
pub struct Field {
    pub name: &'static str,
    pub ty: Type,
    pub id: u16,
    pub offset: u16,
    pub default_integer: i64,
    pub default_real: f64,
    pub deprecated: bool,
}

#[derive(Clone, Copy, Debug)]
pub struct Object {
    pub name: &'static str,
    pub is_struct: bool,
    pub bytesize: i32,
    pub fields: &'static [Field],
}

#[derive(Clone, Copy, Debug)]
pub struct Enum {
    pub values: &'static [(&'static str, i64)],
    pub union_objects: &'static [i32],
}

#[derive(Clone, Copy, Debug)]
pub struct Schema {
    pub identifier: [u8; 4],
    pub root: i32,
    pub objects: &'static [Object],
    pub enums: &'static [Enum],
}
