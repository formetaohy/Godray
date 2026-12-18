use crate::dxbc::reflect::{self as dxbc, Reflection};
use crate::dxil::reflect as dxil;
use crate::error::Result;
use crate::reflect::ShaderStage;

pub fn reflection(bytecode: &[u8], stage: ShaderStage) -> Result<Option<Reflection>> {
    let reflection = match dxbc::reflection(bytecode)? {
        Some(reflection) => Some(reflection),
        None => dxil::reflection(bytecode)?,
    };
    Ok(reflection.map(|mut reflection| {
        reflection.stage = stage;
        reflection
    }))
}
