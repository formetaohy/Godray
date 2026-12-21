#[cfg(target_os = "windows")]
include!("../probes/lampas_d3d12_multi_adapter_probe.rs");

#[cfg(not(target_os = "windows"))]
include!("../probes/unsupported.rs");
