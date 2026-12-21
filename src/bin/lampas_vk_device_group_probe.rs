#[cfg(target_os = "windows")]
include!("../probes/lampas_vk_device_group_probe.rs");

#[cfg(not(target_os = "windows"))]
include!("../probes/unsupported.rs");
