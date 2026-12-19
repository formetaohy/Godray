mod access;
pub mod access_trace;
#[doc(hidden)]
pub mod bitwrite;
mod build;
mod decode;
mod edit;
mod emit;
mod encode;
pub mod instrument;
pub mod interface;
pub mod ir;
pub mod mesh;
pub mod message;
mod print;
pub mod tess;

use crate::error::Result;
pub(crate) use access::access;
pub use ir::Module;

pub fn decode(data: &[u8]) -> Result<Module> {
    decode::decode(data)
}

pub fn encode(module: &Module) -> Result<Vec<u8>> {
    encode::encode(module)
}

pub fn instruction_lines(module: &Module, body: &ir::FunctionBody) -> Vec<String> {
    print::function_instruction_lines(module, body)
}

pub fn disassemble(data: &[u8]) -> Result<String> {
    let module = decode(data)?;
    Ok(print::disassemble(&module))
}
