#[cfg(target_os = "windows")]
include!("../probes/lampas_vk_external_compute_queue_probe.rs");

#[cfg(not(target_os = "windows"))]
include!("../probes/unsupported.rs");
