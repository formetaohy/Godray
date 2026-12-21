#[cfg(target_os = "windows")]
include!("../probes/lampas_vk_ray_tracing_probe.rs");

#[cfg(not(target_os = "windows"))]
include!("../probes/unsupported.rs");
