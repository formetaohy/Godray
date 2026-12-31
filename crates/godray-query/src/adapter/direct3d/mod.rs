pub mod acceleration;
pub mod access;
pub mod cache;
pub mod capability;
pub mod constants;
pub mod database;
pub mod diagnostics;
pub mod dxdmp;
pub mod fault;
pub mod history;
pub mod input;
pub mod marker;
pub mod memory;
pub mod model;
pub mod pipeline;
pub mod reflection;
pub mod report;
pub mod sampling;
pub mod sbt;
pub(crate) mod scope;
pub mod shader;
pub mod state;
pub mod stateobject;
pub mod sync;
pub mod view;

pub use crate::adapter::direct3d::fault::debug_message_line;
pub use acceleration::{
    acceleration_json, acceleration_text, acceleration_text_with_buffers, overlap_text,
    overlap_text_with_buffers,
};
pub use cache::Cache;
pub use capability::capability_risks;
pub use constants::{constants_report, constants_report_with_dynamic, constants_text};
pub use database::{databases_text, databases_view};
pub use diagnostics::diagnostics_report;
pub use dxdmp::{dump_text, dump_view};
pub use fault::{debug_messages_text, fault_report_text, fault_view};
pub use history::{history_json, history_json_dynamic, history_text, history_text_dynamic};
pub(crate) use input::vertex_input_lines;
pub use marker::{decode_marker, marker_description, marker_detail};
pub use memory::memory_report;
pub use model::{
    command_description, command_resources, descriptor_resource, descriptor_resource_id,
};
pub use pipeline::{pipeline_issues, pipeline_issues_cached};
pub use reflection::reflection_text;
pub use report::shader_disassembly;
pub use report::*;
pub use sbt::sbt_text;
pub use sync::sync_report;

pub fn queue_text(capture: &godray_direct3d::file::Capture, queue: u32) -> String {
    let name = match capture
        .queues
        .get(&godray_core::ObjectId::from_raw(queue))
        .map(|queue| queue.desc.queue_type)
    {
        Some(0) => "direct",
        Some(1) => "bundle",
        Some(2) => "compute",
        Some(3) => "copy",
        Some(4) => "video-decode",
        Some(5) => "video-process",
        Some(6) => "video-encode",
        _ => return format!("q{queue}"),
    };
    format!("q{queue}({name})")
}

pub(crate) fn reflect_bytecode(
    bytecode: &[u8],
    stage: godray_shader::reflect::ShaderStage,
    search: &super::debug::DebugSearch,
) -> Result<Option<godray_shader::dxbc::reflect::Reflection>, String> {
    match search.reflect(bytecode, stage) {
        Ok(Some(reflection)) => return Ok(Some(reflection)),
        Ok(None) => {}
        Err(error) => return Err(error),
    }
    if !godray_shader::dxil::is_dxil_container(bytecode) {
        return Ok(None);
    }
    godray_direct3d::windows::reflect_d3d12_shader(bytecode, stage)
}
