#[cfg(target_os = "windows")]
include!("../probes/lampas_d3d12_depth_uav_probe.rs");

#[cfg(not(target_os = "windows"))]
include!("../probes/unsupported.rs");
