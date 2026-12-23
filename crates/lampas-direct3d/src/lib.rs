pub mod d3d11;
pub mod debug;
pub mod dxdmp;
pub mod file;
pub mod layout;
pub mod slices;
pub mod standard_swizzle;
pub mod subresource;
#[cfg(windows)]
mod video_journal;
pub mod windows;

pub const LIBRARY_ENV: &str = "LAMPAS_DIRECT3D_LIBRARY";

pub fn library_file_name() -> &'static str {
    if cfg!(target_os = "windows") {
        "lampas_direct3d.dll"
    } else if cfg!(target_os = "macos") {
        "liblampas_direct3d.dylib"
    } else {
        "liblampas_direct3d.so"
    }
}
