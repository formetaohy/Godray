#[cfg(target_os = "windows")]
include!("../probes/lampas_vk_dense_geometry_probe.rs");

#[cfg(not(target_os = "windows"))]
include!("../probes/unsupported.rs");
