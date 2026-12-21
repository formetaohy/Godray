#[cfg(target_os = "windows")]
include!("../probes/lampas_vk_opacity_micromap_probe.rs");

#[cfg(not(target_os = "windows"))]
include!("../probes/unsupported.rs");
