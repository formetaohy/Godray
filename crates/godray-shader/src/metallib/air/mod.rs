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
pub mod overdraw;
mod print;
pub mod tess;

use crate::error::Result;
pub(crate) use access::access;
pub use ir::Module;

pub(crate) fn pointer_address_space(
    module: &Module,
    body: &ir::FunctionBody,
    id: u32,
) -> Option<u32> {
    let ty = module.value_type(Some(body), id)?;
    match module.types.get(ty as usize)? {
        ir::Type::Pointer { address_space } => Some(*address_space),
        ir::Type::TypedPointer { address_space, .. } => Some(*address_space),
        _ => None,
    }
}

pub fn decode(data: &[u8]) -> Result<Module> {
    decode::decode(data)
}

pub fn encode(module: &Module) -> Result<Vec<u8>> {
    encode::encode(module)
}

pub fn instruction_lines(module: &Module, body: &ir::FunctionBody) -> Vec<String> {
    print::function_instruction_lines(module, body)
}

pub fn instruction_debug_info(body: &ir::FunctionBody) -> crate::debug::ShaderDebugInfo {
    crate::debug::ShaderDebugInfo {
        language: Some("msl".to_owned()),
        source: None,
        line_table: body
            .instruction_sources
            .iter()
            .enumerate()
            .filter_map(|(index, source)| {
                source.as_ref().map(|location| crate::debug::ShaderLine {
                    offset: index as u32,
                    file: location.file.clone(),
                    line: location.line,
                    column: location.column,
                })
            })
            .collect(),
    }
}

pub fn disassemble(data: &[u8]) -> Result<String> {
    let module = decode(data)?;
    Ok(print::disassemble(&module))
}
