#[doc(hidden)]
pub mod bitwrite;
mod decode;
pub mod ir;
mod print;

use crate::error::Result;

pub use ir::Module;

pub fn decode(data: &[u8]) -> Result<Module> {
    decode::decode(data)
}

pub fn disassemble(data: &[u8]) -> Result<String> {
    let module = decode(data)?;
    Ok(print::disassemble(&module))
}
