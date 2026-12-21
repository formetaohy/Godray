#[cfg(target_os = "windows")]
include!("../probes/lampas_vk_host_write_probe.rs");

#[cfg(not(target_os = "windows"))]
include!("../probes/unsupported.rs");
