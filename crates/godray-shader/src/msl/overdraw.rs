use crate::error::{Error, Result};
use crate::trace::TraceStage;

use super::{choose_buffer_index, collect_structs, find_function, fragment_position, lex};

pub struct Config {
    pub function: String,
    pub reserved_buffers: Vec<u32>,
}

pub struct Instrumented {
    pub source: String,
    pub buffer_index: u32,
}

pub fn instrument_log(
    source: &str,
    config: &Config,
    options: &super::CompileOptions,
    width: u32,
    height: u32,
    capacity: u32,
    tag: u32,
) -> Result<Instrumented> {
    crate::overdraw::buffer_bytes(width, height)?;
    crate::overdraw::log_buffer_bytes(capacity)?;
    let processed = super::preprocess::preprocess(source, options)?;
    let source = processed.as_ref();
    let tokens = lex(source)?;
    let structs = collect_structs(source, &tokens)?;
    let found = find_function(source, &tokens, &config.function, TraceStage::Fragment)?;
    if found.has_void_only {
        return Err(Error::MslUnsupported(
            "entry function has a void parameter list".to_owned(),
        ));
    }
    let mut used = super::counts::reserved_buffers(&found.params);
    used.extend(config.reserved_buffers.iter().copied());
    let buffer_index = choose_buffer_index(&used)?;
    let existing_position = fragment_position(source, &tokens, &found.params, &structs);
    let position_name = existing_position
        .clone()
        .unwrap_or_else(|| "__godray_overdraw_fragment".to_owned());
    let mut additions = Vec::new();
    if existing_position.is_none() {
        additions.push(format!("float4 {position_name} [[position]]"));
    }
    additions.push(format!(
        "device metal::uint* __godray_overdraw_buffer [[buffer({buffer_index})]]"
    ));
    let param = additions.join(", ");
    let param_insertion = if found.params.is_empty() {
        param
    } else {
        format!(", {param}")
    };
    let last = capacity.saturating_sub(1);
    let header = crate::overdraw::LOG_HEADER_BYTES / 4;
    let record = crate::overdraw::LOG_RECORD_BYTES / 4;
    let body = format!(
        "\n  device metal::atomic_uint* __godray_overdraw_counter = reinterpret_cast<device metal::atomic_uint*>(__godray_overdraw_buffer);\n  metal::uint __godray_overdraw_x = static_cast<metal::uint>({position_name}.x) % {width}u;\n  metal::uint __godray_overdraw_y = static_cast<metal::uint>({position_name}.y) % {height}u;\n  metal::uint __godray_overdraw_slot = metal::atomic_fetch_add_explicit(__godray_overdraw_counter, 1u, metal::memory_order_relaxed);\n  metal::uint __godray_overdraw_selected = __godray_overdraw_slot < {capacity}u ? __godray_overdraw_slot : {last}u;\n  device metal::uint* __godray_overdraw_records = __godray_overdraw_buffer + {header}u + __godray_overdraw_selected * {record}u;\n  __godray_overdraw_records[0] = __godray_overdraw_y * {width}u + __godray_overdraw_x;\n  __godray_overdraw_records[1] = {tag}u;\n"
    );
    let mut edits: Vec<(usize, u8, String)> = vec![
        (0, 0, "#include <metal_stdlib>\n".to_owned()),
        (tokens[found.param_close].start, 0, param_insertion),
        (tokens[found.body_open].end, 0, body),
    ];
    edits.sort_by_key(|edit| (edit.0, edit.1));
    let mut output =
        String::with_capacity(source.len() + edits.iter().map(|(_, _, t)| t.len()).sum::<usize>());
    let mut cursor = 0usize;
    for (offset, _, text) in edits {
        output.push_str(&source[cursor..offset]);
        output.push_str(&text);
        cursor = offset;
    }
    output.push_str(&source[cursor..]);
    Ok(Instrumented {
        source: output,
        buffer_index,
    })
}
