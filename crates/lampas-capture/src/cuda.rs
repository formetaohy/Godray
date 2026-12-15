use std::collections::BTreeSet;
use std::ffi::c_void;

use lampas_core::{ObjectId, ObjectKind};
use lampas_model::vulkan::Object;

use crate::state;

pub fn strip_ptx_comments(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut output: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if index + 1 < bytes.len() && bytes[index] == b'/' && bytes[index + 1] == b'/' {
            index += 2;
            while index < bytes.len() && bytes[index] != b'\n' {
                index += 1;
            }
            output.push(b' ');
            continue;
        }
        if index + 1 < bytes.len() && bytes[index] == b'/' && bytes[index + 1] == b'*' {
            index += 2;
            while index + 1 < bytes.len() && !(bytes[index] == b'*' && bytes[index + 1] == b'/') {
                index += 1;
            }
            index = (index + 2).min(bytes.len());
            output.push(b' ');
            continue;
        }
        output.push(bytes[index]);
        index += 1;
    }
    String::from_utf8_lossy(&output).into_owned()
}

fn scalar_size(token: &str) -> Option<usize> {
    match token {
        ".b8" | ".u8" | ".s8" => Some(1),
        ".b16" | ".u16" | ".s16" | ".f16" | ".bf16" => Some(2),
        ".b32" | ".u32" | ".s32" | ".f32" => Some(4),
        ".b64" | ".u64" | ".s64" | ".f64" => Some(8),
        _ => None,
    }
}

fn vector_width(token: &str) -> usize {
    match token {
        ".v2" => 2,
        ".v3" => 3,
        ".v4" => 4,
        _ => 1,
    }
}

fn array_count(text: &str) -> usize {
    let Some(open) = text.rfind('[') else {
        return 1;
    };
    let Some(close) = text[open + 1..].find(']') else {
        return 1;
    };
    text[open + 1..open + 1 + close]
        .trim()
        .parse::<usize>()
        .unwrap_or(1)
        .max(1)
}

fn parameter_bytes(declaration: &str) -> Option<usize> {
    let declaration = declaration.trim();
    let declaration = declaration.strip_prefix(".param")?.trim();
    let mut pointer = false;
    let mut width = 1usize;
    let mut scalar = None;
    for token in declaration.split_whitespace() {
        if token == ".ptr" {
            pointer = true;
        }
        if scalar.is_none() {
            scalar = scalar_size(token);
        }
        width = width.max(vector_width(token));
    }
    if pointer {
        return Some(8 * array_count(declaration));
    }
    scalar.map(|size| size * width * array_count(declaration))
}

fn u16_le(data: &[u8], offset: usize) -> Option<u16> {
    let bytes: [u8; 2] = data.get(offset..offset + 2)?.try_into().ok()?;
    Some(u16::from_le_bytes(bytes))
}

fn u32_le(data: &[u8], offset: usize) -> Option<u32> {
    let bytes: [u8; 4] = data.get(offset..offset + 4)?.try_into().ok()?;
    Some(u32::from_le_bytes(bytes))
}

fn u64_le(data: &[u8], offset: usize) -> Option<u64> {
    let bytes: [u8; 8] = data.get(offset..offset + 8)?.try_into().ok()?;
    Some(u64::from_le_bytes(bytes))
}

struct ElfSection<'a> {
    name: &'a str,
    offset: usize,
    size: usize,
}

fn elf_sections(code: &[u8]) -> Option<Vec<ElfSection<'_>>> {
    if code.len() < 0x40 || &code[..4] != b"\x7fELF" || code[4] != 2 || code[5] != 1 {
        return None;
    }
    let table = usize::try_from(u64_le(code, 0x28)?).ok()?;
    let entry_size = usize::from(u16_le(code, 0x3a)?);
    let count = usize::from(u16_le(code, 0x3c)?);
    let names_index = usize::from(u16_le(code, 0x3e)?);
    if entry_size < 64 || count == 0 || names_index >= count {
        return None;
    }
    let header = |index: usize| -> Option<(u32, usize, usize)> {
        let base = table.checked_add(index.checked_mul(entry_size)?)?;
        let name = u32_le(code, base)?;
        let offset = usize::try_from(u64_le(code, base + 24)?).ok()?;
        let size = usize::try_from(u64_le(code, base + 32)?).ok()?;
        let end = offset.checked_add(size)?;
        (end <= code.len()).then_some((name, offset, size))
    };
    let (_, names_offset, names_size) = header(names_index)?;
    let names = code.get(names_offset..names_offset + names_size)?;
    let name_of = |name_offset: u32| -> Option<&str> {
        let start = usize::try_from(name_offset).ok()?;
        let tail = names.get(start..)?;
        let end = tail.iter().position(|byte| *byte == 0)?;
        std::str::from_utf8(&tail[..end]).ok()
    };
    let mut sections = Vec::with_capacity(count);
    for index in 0..count {
        let (name_offset, offset, size) = header(index)?;
        sections.push(ElfSection {
            name: name_of(name_offset)?,
            offset,
            size,
        });
    }
    Some(sections)
}

fn cubin_parameter_sizes(code: &[u8], function: &str) -> Option<Vec<usize>> {
    let sections = elf_sections(code)?;
    let section_name = format!(".nv.info.{function}");
    let section = sections
        .iter()
        .find(|section| section.name == section_name)?;
    let data = code.get(section.offset..section.offset + section.size)?;
    let mut params: Vec<(u16, u16, usize)> = Vec::new();
    let mut cursor = 0usize;
    while cursor + 4 <= data.len() {
        let format = data[cursor];
        let attribute = data[cursor + 1];
        let value = u16_le(data, cursor + 2)?;
        if format >= 4 {
            let length = usize::from(value);
            let start = cursor + 4;
            let end = start.checked_add(length)?;
            if end > data.len() {
                return None;
            }
            if attribute == 0x17 {
                if length < 12 {
                    return None;
                }
                let payload = data.get(start..start + 12)?;
                let ordinal = u16::from_le_bytes(payload[4..6].try_into().ok()?);
                let offset = u16::from_le_bytes(payload[6..8].try_into().ok()?);
                let size_field = u16::from_le_bytes(payload[10..12].try_into().ok()?);
                if size_field & 3 != 1 {
                    return None;
                }
                let size = usize::from(size_field >> 2);
                params.push((ordinal, offset, size));
            }
            cursor = start + length;
            cursor = (cursor + 3) & !3;
        } else {
            cursor += 4;
        }
    }
    if params.is_empty() {
        return Some(Vec::new());
    }
    let count = params.len();
    let mut ordered: Vec<Option<(u16, usize)>> = vec![None; count];
    for (ordinal, offset, size) in params {
        let slot = usize::from(ordinal);
        if slot >= count || ordered[slot].is_some() {
            return None;
        }
        ordered[slot] = Some((offset, size));
    }
    let mut last_end = 0usize;
    let mut sizes = Vec::with_capacity(count);
    for entry in ordered {
        let (offset, size) = entry?;
        if usize::from(offset) < last_end {
            return None;
        }
        last_end = usize::from(offset).checked_add(size)?;
        sizes.push(size);
    }
    Some(sizes)
}

pub fn parameter_sizes(code: &[u8], function: &str) -> Option<Vec<usize>> {
    ptx_parameter_sizes(code, function).or_else(|| cubin_parameter_sizes(code, function))
}

fn ptx_parameter_sizes(code: &[u8], function: &str) -> Option<Vec<usize>> {
    let text = strip_ptx_comments(std::str::from_utf8(code).ok()?);
    let bytes = text.as_bytes();
    let mut index = 0usize;
    while index < bytes.len() {
        if bytes[index] != b'.' {
            index += 1;
            continue;
        }
        if !text[index..].starts_with(".entry") {
            index += 1;
            continue;
        }
        let after = index + ".entry".len();
        if after < bytes.len() && !bytes[after].is_ascii_whitespace() {
            index = after;
            continue;
        }
        let mut cursor = after;
        while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
            cursor += 1;
        }
        let name_start = cursor;
        while cursor < bytes.len() && !bytes[cursor].is_ascii_whitespace() && bytes[cursor] != b'('
        {
            cursor += 1;
        }
        let name = &text[name_start..cursor];
        while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
            cursor += 1;
        }
        if cursor >= bytes.len() || bytes[cursor] != b'(' {
            index = cursor.max(index + 1);
            continue;
        }
        if name != function {
            index = cursor + 1;
            continue;
        }
        let open = cursor + 1;
        let relative_close = text[open..].find(')')?;
        let close = open + relative_close;
        let body = text[open..close].trim();
        if body.is_empty() {
            return Some(Vec::new());
        }
        let mut sizes = Vec::new();
        for declaration in body.split(',') {
            sizes.push(parameter_bytes(declaration)?);
        }
        return Some(sizes);
    }
    None
}

fn scan_addresses(bytes: &[u8], resources: &mut BTreeSet<ObjectId>) {
    if bytes.len() < std::mem::size_of::<u64>() {
        return;
    }
    for offset in 0..=bytes.len() - std::mem::size_of::<u64>() {
        let mut raw = [0u8; 8];
        raw.copy_from_slice(&bytes[offset..offset + 8]);
        let address = u64::from_le_bytes(raw);
        if let Some((id, _)) = state::buffer_at_address(address)
            && !id.is_none()
        {
            resources.insert(id);
        }
    }
}

fn capture_extras(
    subject: &str,
    extra_count: usize,
    p_extras: *const *const c_void,
) -> Option<Option<lampas_model::vulkan::CudaExtras>> {
    if extra_count == 0 && p_extras.is_null() {
        return Some(None);
    }
    if extra_count == 0 {
        state::blocker_now(format!(
            "{subject} passed an extras table with zero extra count"
        ));
        return None;
    }
    if p_extras.is_null() {
        state::blocker_now(format!(
            "{subject} declared {extra_count} extra launch parameters with a null extras table"
        ));
        return None;
    }
    const MAX_EXTRAS: usize = 64;
    let mut buffer_pointer: *const c_void = std::ptr::null();
    let mut buffer_size: Option<usize> = None;
    let mut terminated = false;
    for pair in 0..MAX_EXTRAS {
        let key = unsafe { *p_extras.add(pair * 2) } as usize;
        if key == 0 {
            terminated = true;
            break;
        }
        let value = unsafe { *p_extras.add(pair * 2 + 1) };
        match key {
            1 => {
                if value.is_null() {
                    state::blocker_now(format!(
                        "{subject} passed a null parameter buffer pointer in its extras table"
                    ));
                    return None;
                }
                buffer_pointer = value;
            }
            2 => {
                if value.is_null() {
                    state::blocker_now(format!(
                        "{subject} passed a null parameter buffer size pointer in its extras table"
                    ));
                    return None;
                }
                buffer_size = Some(unsafe { value.cast::<usize>().read_unaligned() });
            }
            other => {
                state::blocker_now(format!(
                    "{subject} used CUDA extra launch parameter key {other}, which lampas does not model"
                ));
                return None;
            }
        }
    }
    if !terminated {
        state::blocker_now(format!(
            "{subject} passed an extras table without a terminator, which lampas cannot capture"
        ));
        return None;
    }
    let params = match (buffer_size, buffer_pointer.is_null()) {
        (None, true) => Vec::new(),
        (Some(0), _) => Vec::new(),
        (Some(size), false) => {
            if size > 1 << 30 {
                state::blocker_now(format!(
                    "{subject} passed a {size}-byte CUDA parameter buffer, which exceeds what lampas captures"
                ));
                return None;
            }
            unsafe { std::slice::from_raw_parts(buffer_pointer.cast::<u8>(), size).to_vec() }
        }
        (Some(_), true) => {
            state::blocker_now(format!(
                "{subject} passed a CUDA parameter buffer size without a buffer pointer"
            ));
            return None;
        }
        (None, false) => {
            state::blocker_now(format!(
                "{subject} passed a CUDA parameter buffer pointer without a size"
            ));
            return None;
        }
    };
    Some(Some(lampas_model::vulkan::CudaExtras {
        count: extra_count,
        params,
    }))
}

fn parameters_satisfied_by_extras(
    sizes: &[usize],
    param_count: usize,
    extras: Option<&lampas_model::vulkan::CudaExtras>,
) -> bool {
    if sizes.len() == param_count {
        return true;
    }
    if param_count != 0 {
        return false;
    }
    let Some(extras) = extras else {
        return false;
    };
    let total = sizes
        .iter()
        .fold(0usize, |total, size| total.saturating_add(*size));
    !extras.params.is_empty() && extras.params.len() >= total
}

type CapturedLaunch = (
    Vec<Vec<u8>>,
    Option<lampas_model::vulkan::CudaExtras>,
    Vec<ObjectId>,
);

pub fn capture_launch(
    function: ObjectId,
    function_kind: ObjectKind,
    subject: &str,
    param_count: usize,
    p_params: *const *const c_void,
    extra_count: usize,
    p_extras: *const *const c_void,
) -> Option<CapturedLaunch> {
    let extras = capture_extras(subject, extra_count, p_extras)?;
    let (module_id, name) = match state::object_clone_of(function) {
        Some(Object::CudaFunction(function)) if function_kind == ObjectKind::CudaFunction => {
            (function.module, function.name)
        }
        Some(Object::CuFunction(function)) if function_kind == ObjectKind::CuFunction => {
            (function.module, function.name)
        }
        _ => {
            state::blocker_now(format!(
                "{subject} referenced a function whose creation the capture did not record, so the launch cannot be replayed"
            ));
            return None;
        }
    };
    let code = match state::object_clone_of(module_id) {
        Some(Object::CudaModule(module)) if function_kind == ObjectKind::CudaFunction => {
            module.code
        }
        Some(Object::CuModule(module)) if function_kind == ObjectKind::CuFunction => module.code,
        _ => {
            state::blocker_now(format!(
                "{subject} referenced a module whose creation the capture did not record, so the launch cannot be replayed"
            ));
            return None;
        }
    };
    let Some(sizes) = parameter_sizes(&code, &name) else {
        state::blocker_now(format!(
            "{subject} could not determine the parameter sizes of function {name:?} from its module code, so the launch cannot be replayed"
        ));
        return None;
    };
    if !parameters_satisfied_by_extras(&sizes, param_count, extras.as_ref()) {
        state::blocker_now(format!(
            "{subject} passed {param_count} parameters but function {name:?} declares {}, and no matching CUDA parameter buffer was supplied through extras, so the launch cannot be replayed",
            sizes.len()
        ));
        return None;
    }
    let mut params = Vec::with_capacity(param_count);
    if param_count != 0 {
        if p_params.is_null() {
            state::blocker_now(format!(
                "{subject} declared {param_count} parameters with a null parameter table"
            ));
            return None;
        }
        let pointers = unsafe { std::slice::from_raw_parts(p_params, param_count) };
        for (index, (&pointer, &size)) in pointers.iter().zip(sizes.iter()).enumerate() {
            if size != 0 && pointer.is_null() {
                state::blocker_now(format!(
                    "{subject} passed a null pointer for parameter {index} of function {name:?}"
                ));
                return None;
            }
            let bytes = if size == 0 {
                Vec::new()
            } else {
                unsafe { std::slice::from_raw_parts(pointer.cast::<u8>(), size) }.to_vec()
            };
            params.push(bytes);
        }
    }
    let mut resources = BTreeSet::new();
    for param in &params {
        scan_addresses(param, &mut resources);
    }
    if let Some(extras) = &extras {
        scan_addresses(&extras.params, &mut resources);
    }
    Some((params, extras, resources.into_iter().collect()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ptx_parameter_sizes_parse_scalars_pointers_vectors_and_arrays() {
        let ptx = br#"
            // .entry ignored(.param .u8 bogus)
            .version 8.0
            .target sm_80
            .address_size 64
            .visible .entry write_value(
                .param .u64 out_ptr,
                .param .u32 value,
                /* .param .f32 hidden, */
                .param .align 8 .b8 payload[16],
                .param .v4 .f32 vector,
                .param .ptr .global image,
                .param .align 4 .b8 tail[3]
            )
            {
                ret;
            }
        "#;
        assert_eq!(
            parameter_sizes(ptx, "write_value"),
            Some(vec![8, 4, 16, 16, 8, 3])
        );
        assert_eq!(parameter_sizes(ptx, "missing"), None);
        assert_eq!(parameter_sizes(b"not ptx", "write_value"), None);
    }

    #[test]
    fn cubin_parameter_sizes_read_kparam_info_from_elf_sections() {
        let mut shstrtab = vec![0u8];
        let info_name = shstrtab.len() as u32;
        shstrtab.extend_from_slice(b".shstrtab\0");
        let function_name = shstrtab.len() as u32;
        shstrtab.extend_from_slice(b".nv.info.kernel\0");
        let mut info = Vec::new();
        for (ordinal, offset, size) in [(1u16, 8u16, 4usize), (0, 0, 8)] {
            info.extend_from_slice(&[0x04, 0x17]);
            info.extend_from_slice(&12u16.to_le_bytes());
            info.extend_from_slice(&0u32.to_le_bytes());
            info.extend_from_slice(&ordinal.to_le_bytes());
            info.extend_from_slice(&offset.to_le_bytes());
            info.extend_from_slice(&0xf000u16.to_le_bytes());
            info.extend_from_slice(&(((size as u16) << 2) | 1).to_le_bytes());
        }
        let shstrtab_offset = 64usize;
        let info_offset = shstrtab_offset + shstrtab.len();
        let table_offset = info_offset + info.len();
        let mut sections = [[0u8; 64]; 3];
        sections[1][0..4].copy_from_slice(&info_name.to_le_bytes());
        sections[1][24..32].copy_from_slice(&(shstrtab_offset as u64).to_le_bytes());
        sections[1][32..40].copy_from_slice(&(shstrtab.len() as u64).to_le_bytes());
        sections[2][0..4].copy_from_slice(&function_name.to_le_bytes());
        sections[2][24..32].copy_from_slice(&(info_offset as u64).to_le_bytes());
        sections[2][32..40].copy_from_slice(&(info.len() as u64).to_le_bytes());
        let mut elf = vec![0u8; 64];
        elf[..4].copy_from_slice(b"\x7fELF");
        elf[4] = 2;
        elf[5] = 1;
        elf[0x28..0x30].copy_from_slice(&(table_offset as u64).to_le_bytes());
        elf[0x3a..0x3c].copy_from_slice(&64u16.to_le_bytes());
        elf[0x3c..0x3e].copy_from_slice(&3u16.to_le_bytes());
        elf[0x3e..0x40].copy_from_slice(&1u16.to_le_bytes());
        elf.extend_from_slice(&shstrtab);
        elf.extend_from_slice(&info);
        for entry in &sections {
            elf.extend_from_slice(entry);
        }
        assert_eq!(parameter_sizes(&elf, "kernel"), Some(vec![8, 4]));
        assert_eq!(parameter_sizes(&elf, "other"), None);
    }

    #[test]
    fn ptx_parameter_sizes_handle_empty_and_reject_unknown_types() {
        let empty = br#"
            .entry nothing() { ret; }
        "#;
        assert_eq!(parameter_sizes(empty, "nothing"), Some(Vec::new()));
        let unknown = br#"
            .entry bad(.param .odd value) { ret; }
        "#;
        assert_eq!(parameter_sizes(unknown, "bad"), None);
    }

    #[test]
    fn cuda_extra_parameter_buffers_capture_size_and_raw_bytes() {
        let params: [u8; 16] = [
            0x88, 0x77, 0x66, 0x55, 0x44, 0x33, 0x22, 0x11, 7, 0, 0, 0, 0, 0, 0, 0,
        ];
        let size = params.len();
        let config = [
            std::ptr::without_provenance::<c_void>(1),
            params.as_ptr().cast::<c_void>(),
            std::ptr::without_provenance::<c_void>(2),
            (&raw const size).cast::<c_void>(),
            std::ptr::null(),
        ];
        let extras = capture_extras("test launch", 5, config.as_ptr())
            .expect("known extras parse")
            .expect("extras present");
        assert_eq!(extras.count, 5);
        assert_eq!(extras.params, params);
        assert!(
            capture_extras("test launch", 0, std::ptr::null())
                .expect("absent extras parse")
                .is_none()
        );
    }

    #[test]
    fn launch_parameters_may_live_in_the_cuda_extra_buffer() {
        let extras = lampas_model::vulkan::CudaExtras {
            count: 5,
            params: vec![0; 12],
        };
        assert!(parameters_satisfied_by_extras(&[8, 4], 2, None));
        assert!(parameters_satisfied_by_extras(&[8, 4], 0, Some(&extras)));
        assert!(!parameters_satisfied_by_extras(&[8, 4], 0, None));
        assert!(!parameters_satisfied_by_extras(
            &[8, 4],
            0,
            Some(&lampas_model::vulkan::CudaExtras {
                count: 5,
                params: vec![0; 4],
            })
        ));
        assert!(!parameters_satisfied_by_extras(&[8, 4], 1, Some(&extras)));
    }
}
