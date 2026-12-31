pub mod backend;
pub mod ddmin;
pub mod direct3d;
pub mod direct3d11;
pub mod oracle;
pub mod records;
pub mod run;
pub mod scan;
pub mod splice;
pub mod transform;

pub use backend::Plan;
pub use ddmin::{Outcome, Progress, minimize, minimize_limited};
pub use oracle::{Error, Oracle, Verdict};
pub use run::{OracleKind, ProcessOracle, Property, ReplayCallback, ReplayRun, godray_executable};
pub use scan::{CapturePlan, Selection};
pub use transform::{Rewrite, rewrite};

pub fn load_plan(path: &std::path::Path, frame: Option<u32>) -> Result<Box<dyn Plan>, Error> {
    let file = godray_format::RawFile::open(path)?;
    match file.api {
        godray_core::GraphicsApi::Vulkan => Ok(Box::new(scan::CapturePlan::load(path, frame)?)),
        godray_core::GraphicsApi::Direct3D12 => Ok(Box::new(direct3d::load(path, frame)?)),
        godray_core::GraphicsApi::Direct3D11 => Ok(Box::new(direct3d11::load(path, frame)?)),
        godray_core::GraphicsApi::OpenGL => {
            Err(Error::UnsupportedApi(godray_core::GraphicsApi::OpenGL))
        }
    }
}
