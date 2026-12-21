#[cfg(target_os = "windows")]
include!("../probes/lampas_vk_shader_object_probe.rs");

#[cfg(not(target_os = "windows"))]
include!("../probes/unsupported.rs");
