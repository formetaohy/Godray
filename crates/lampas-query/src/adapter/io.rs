use std::io::Write;
use std::path::Path;

use lampas_metal::file::Error as MetalFileError;

pub use lampas_direct3d::file::Error as Direct3DFileError;

use crate::adapter::Error;

pub fn write_file(out: &Path, data: &[u8], force: bool) -> Result<(), Error> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true);
    if force {
        options.create(true).truncate(true);
    } else {
        options.create_new(true);
    }
    let mut file = match options.open(out) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            return Err(Error::DestinationExists {
                path: out.to_path_buf(),
            });
        }
        Err(error) => return Err(Error::Io(error)),
    };
    file.write_all(data)?;
    Ok(())
}

pub fn metal_error(message: impl Into<String>) -> Error {
    Error::Metal(MetalFileError::Metal(message.into()))
}

pub fn d3d_error(message: impl Into<String>) -> Error {
    Error::Direct3D(Direct3DFileError::Windows(message.into()))
}
