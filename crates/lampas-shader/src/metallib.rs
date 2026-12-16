pub mod air;
pub mod airr;
mod airr_schema;
pub mod container;
#[doc(hidden)]
pub mod fixture;
mod flatbuffer;
mod reflect;
pub mod schema;

use crate::dxbc::reflect::Reflection;
use crate::error::{Error, Result};

pub use container::{Function, Library, ProgramType};

pub fn reflection(data: &[u8], function: &str) -> Result<Option<Reflection>> {
    let library = Library::parse(data)?;
    let entry = library
        .functions
        .iter()
        .find(|entry| entry.name == function)
        .ok_or_else(|| {
            Error::MetallibUnsupported(format!("metal library has no function {function}"))
        })?;
    let Some(bytes) = &entry.reflection_data else {
        return Err(Error::MetallibUnsupported(format!(
            "metal library function {function} carries no reflection data"
        )));
    };
    reflect::reflect(bytes, function, entry.program)
}
