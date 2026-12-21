#[cfg(target_os = "windows")]
include!("../probes/lampas_d3d11_reuse_probe.rs");

#[cfg(not(target_os = "windows"))]
include!("../probes/unsupported.rs");
