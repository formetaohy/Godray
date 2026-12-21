#[cfg(target_os = "windows")]
include!("../probes/lampas_mesh_probe.rs");

#[cfg(not(target_os = "windows"))]
include!("../probes/unsupported.rs");
