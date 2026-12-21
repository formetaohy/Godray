use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use lampas_frame::{Capture, EventKind, Frame, FrameOp, ObjectEntry};
use lampas_model::vulkan::names;
use lampas_model::vulkan::{MemoryBinding, Object};
use lampas_shader::{Disassembly, Reflection};

use crate::format::{bytes, decimal, duration, flag, quote, short};
use lampas_query::adapter::vulkan::report::stage_summary;
pub use lampas_query::adapter::vulkan::report::{
    event, label, pipelines, pixel_name, queue_text, submissions, usage,
};

mod detail_object;
mod diff;
mod minimize;
mod probe;
mod replay;
mod shader;
mod summary;
mod validate;

pub use detail_object::{detail, events, kind_matches, layout_summary, resources, shader_usage};
pub use diff::diff;
pub(crate) use diff::image_lines;
pub use minimize::minimize;
pub use probe::{messages, messages_text, profile, shader_trace, shader_trace_filtered};
pub use replay::{replay, validation};
pub use shader::{dump_shaders, shaders, shaders_view, vulkan_shader_disassembly};
pub use summary::summary;
pub use validate::{Validation, validate};

pub fn timing(capture: &Capture, frame: &Frame) -> String {
    lampas_query::adapter::vulkan::timing_text(capture, frame)
}

fn identified(name: &str, fallback: &str) -> String {
    if name.is_empty() {
        fallback.to_owned()
    } else {
        name.to_owned()
    }
}

fn hex_text(value: &[u8]) -> String {
    value.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn timestamp(seconds: u64) -> String {
    match time::OffsetDateTime::from_unix_timestamp(seconds as i64) {
        Ok(value) => format!(
            "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z",
            value.year(),
            value.month() as u8,
            value.day(),
            value.hour(),
            value.minute(),
            value.second()
        ),
        Err(_) => seconds.to_string(),
    }
}

pub fn api_version(value: u32) -> String {
    format!(
        "{}.{}.{}",
        value >> 22,
        (value >> 12) & 0x3ff,
        value & 0xfff
    )
}

pub fn lossy_summary(lossy: &[lampas_frame::LossyContent]) -> String {
    lossy
        .iter()
        .map(|entry| {
            format!(
                "{} {} {}",
                entry.resource.raw(),
                entry.stage,
                entry.samples.describe(entry.source_samples)
            )
        })
        .collect::<Vec<_>>()
        .join("; ")
}

pub fn issues(frame: &Frame) {
    for warning in &frame.warnings {
        crate::note(format!("w {warning}"));
    }
}
