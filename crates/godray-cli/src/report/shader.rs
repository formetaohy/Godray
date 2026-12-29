use super::*;

pub fn shaders(capture: &Capture, limit: Option<usize>) -> String {
    let mut listing = godray_query::listing::Listing::new(
        "shaders",
        "id words label entries bindings pushConstants usedBy language source lines",
    )
    .limit(limit);
    for entry in capture.objects.iter() {
        let (words, code, fallback_entry) = match &entry.object {
            Object::Shader(shader) => (shader.code.clone(), None, None),
            Object::ShaderObject(object) => {
                match godray_query::adapter::vulkan::shader_object_words(object) {
                    Some(words) => (words, Some(object.code.len().div_ceil(4)), None),
                    None => (
                        Vec::new(),
                        Some(object.code.len()),
                        Some(format!(
                            "{}:{}",
                            names::shader_stage(object.stage),
                            object.entry_point
                        )),
                    ),
                }
            }
            _ => continue,
        };
        let debug_info =
            (!words.is_empty()).then(|| godray_shader::debug::spirv_debug_info(&words));
        let owner = if matches!(entry.object, Object::ShaderObject(_)) {
            format!("shaderObject:{}", entry.id.raw())
        } else {
            format!("shader:{}", entry.id.raw())
        };
        let used = shader_usage(capture, entry.id);
        listing.row_with(
            || {
                let (entries, bindings, push_constants) = if words.is_empty() {
                    (
                        fallback_entry.unwrap_or_else(|| "-".to_owned()),
                        "-".to_owned(),
                        "-".to_owned(),
                    )
                } else {
                    match Reflection::parse(&words) {
                        Ok(reflection) => (
                            reflection
                                .entry_points
                                .iter()
                                .map(|point| match point.workgroup_size {
                                    [x, y, z] if x != 0 || y != 0 || z != 0 => format!(
                                        "{}:{}[{}x{}x{}]",
                                        point.stage.name().replace(' ', "_"),
                                        point.name,
                                        x,
                                        y,
                                        z
                                    ),
                                    _ => format!(
                                        "{}:{}",
                                        point.stage.name().replace(' ', "_"),
                                        point.name
                                    ),
                                })
                                .collect::<Vec<_>>()
                                .join(","),
                            {
                                reflection
                                    .bindings
                                    .iter()
                                    .map(|binding| {
                                        format!(
                                            "{}:{}={}",
                                            binding.group,
                                            binding.binding,
                                            binding.kind.name().replace(' ', "_")
                                        )
                                    })
                                    .chain(reflection.heap_bindings.iter().map(|binding| {
                                        format!(
                                            "heap.{}={}",
                                            binding.heap.name(),
                                            binding.kind.name().replace(' ', "_")
                                        )
                                    }))
                                    .collect::<Vec<_>>()
                                    .join(",")
                            },
                            reflection.push_constant_bytes.to_string(),
                        ),
                        Err(error) => (format!("error:{error}"), "-".to_owned(), "-".to_owned()),
                    }
                };
                format!(
                    "{} {} {} {} {} {} {} {}",
                    entry.id.raw(),
                    code.unwrap_or(words.len()),
                    if entry.name.is_empty() {
                        "-".to_owned()
                    } else {
                        quote(&entry.name)
                    },
                    if entries.is_empty() { "-" } else { &entries },
                    if bindings.is_empty() { "-" } else { &bindings },
                    push_constants,
                    if used.is_empty() {
                        "-".to_owned()
                    } else {
                        used.join(",")
                    },
                    godray_query::view::debug_columns(debug_info.as_ref())
                )
            },
            || godray_query::view::debug_line_rows(&owner, debug_info.as_ref()),
        );
    }
    listing.text()
}

pub fn shaders_view(capture: &Capture) -> godray_query::view::ShadersView {
    let mut shaders = Vec::new();
    for entry in capture.objects.iter() {
        let (words, code_bytes, fallback_entry) = match &entry.object {
            Object::Shader(shader) => (Some(shader.code.clone()), None, None),
            Object::ShaderObject(object) => {
                match godray_query::adapter::vulkan::shader_object_words(object) {
                    Some(words) => (Some(words), Some(object.code.len() as u64), None),
                    None => (
                        None,
                        Some(object.code.len() as u64),
                        Some(godray_query::view::ShaderEntryPointView {
                            stage: names::shader_stage(object.stage),
                            name: object.entry_point.clone(),
                            workgroup: None,
                        }),
                    ),
                }
            }
            _ => continue,
        };
        let used = shader_usage(capture, entry.id);
        let mut view = godray_query::view::ShaderView {
            id: Some(entry.id.raw()),
            owner: if matches!(entry.object, Object::ShaderObject(_)) {
                format!("shaderObject:{}", entry.id.raw())
            } else {
                format!("shader:{}", entry.id.raw())
            },
            stage: None,
            bytes: code_bytes
                .or_else(|| words.as_ref().map(|words| words.len() as u64 * 4))
                .unwrap_or(0),
            detail: None,
            words: words.as_ref().map(|words| words.len() as u64),
            label: (!entry.name.is_empty()).then(|| entry.name.clone()),
            entries: Vec::new(),
            bindings: Vec::new(),
            heap_bindings: Vec::new(),
            push_constant_bytes: None,
            used_by: used,
            functions: Vec::new(),
            exports: Vec::new(),
            stream_output: None,
            class_linkage: None,
            issue: None,
            language: None,
            source: None,
            line_table: Vec::new(),
        };
        let debug_info = words
            .as_ref()
            .filter(|words| !words.is_empty())
            .map(|words| godray_shader::debug::spirv_debug_info(words));
        match words {
            None => {
                if let Some(entry) = fallback_entry {
                    view.entries.push(entry);
                }
            }
            Some(words) if words.is_empty() => {}
            Some(words) => match Reflection::parse(&words) {
                Ok(reflection) => {
                    view.entries = reflection
                        .entry_points
                        .iter()
                        .map(|point| godray_query::view::ShaderEntryPointView {
                            stage: point.stage.name().replace(' ', "_"),
                            name: point.name.clone(),
                            workgroup: match point.workgroup_size {
                                [x, y, z] if x != 0 || y != 0 || z != 0 => Some([x, y, z]),
                                _ => None,
                            },
                        })
                        .collect();
                    view.bindings = reflection
                        .bindings
                        .iter()
                        .map(|binding| godray_query::view::ShaderBindingView {
                            set: binding.group,
                            binding: binding.binding,
                            kind: binding.kind.name().replace(' ', "_"),
                        })
                        .collect();
                    view.heap_bindings = reflection
                        .heap_bindings
                        .iter()
                        .map(|binding| godray_query::view::ShaderHeapBindingView {
                            heap: binding.heap.name().to_owned(),
                            kind: binding.kind.name().replace(' ', "_"),
                        })
                        .collect();
                    view.push_constant_bytes = Some(reflection.push_constant_bytes);
                }
                Err(error) => view.issue = Some(format!("error:{error}")),
            },
        }
        shaders.push(view.with_debug_info(debug_info.as_ref()));
    }
    godray_query::view::ShadersView { shaders }
}

pub fn vulkan_shader_disassembly(
    capture: &Capture,
) -> Result<Vec<godray_query::adapter::ShaderText>, crate::Error> {
    enum Source {
        Shader {
            id: godray_core::ObjectId,
            words: Vec<u32>,
        },
        ShaderObject {
            id: godray_core::ObjectId,
            words: Vec<u32>,
            stage: Option<godray_shader::ShaderStage>,
        },
    }
    let mut sources = Vec::new();
    for entry in capture.objects.iter() {
        match &entry.object {
            Object::Shader(shader) => sources.push(Source::Shader {
                id: entry.id,
                words: shader.code.clone(),
            }),
            Object::ShaderObject(object) => {
                if let Some(words) = godray_query::adapter::vulkan::shader_object_words(object) {
                    sources.push(Source::ShaderObject {
                        id: entry.id,
                        words,
                        stage: godray_shader::ShaderStage::from_vulkan_flag(object.stage),
                    });
                }
            }
            _ => {}
        }
    }
    let disassemble = |source: &Source| -> Result<godray_query::adapter::ShaderText, crate::Error> {
        match source {
            Source::Shader { id, words } => {
                let reflection = Reflection::parse(words).ok();
                let stages: Vec<godray_shader::ShaderStage> = reflection
                    .as_ref()
                    .map(|reflection| {
                        reflection
                            .entry_points
                            .iter()
                            .map(|entry| entry.stage)
                            .collect()
                    })
                    .unwrap_or_default();
                let stage = reflection
                    .as_ref()
                    .map(|reflection| {
                        reflection
                            .entry_points
                            .iter()
                            .map(|entry| entry.stage.name().replace(' ', "_"))
                            .collect::<Vec<_>>()
                            .join(",")
                    })
                    .filter(|stage| !stage.is_empty())
                    .unwrap_or_else(|| "-".to_owned());
                let disassembly =
                    Disassembly::parse(words).map_err(|source| crate::Error::Shader {
                        id: id.raw(),
                        source,
                    })?;
                Ok(godray_query::adapter::ShaderText {
                    label: format!("shader:{}", id.raw()),
                    stage,
                    stages,
                    text: disassembly.text(),
                })
            }
            Source::ShaderObject { id, words, stage } => {
                let disassembly =
                    Disassembly::parse(words).map_err(|source| crate::Error::Shader {
                        id: id.raw(),
                        source,
                    })?;
                Ok(godray_query::adapter::ShaderText {
                    label: format!("shaderObject:{}", id.raw()),
                    stage: (*stage)
                        .map(|stage| stage.name().replace(' ', "_"))
                        .unwrap_or_else(|| "-".to_owned()),
                    stages: (*stage).into_iter().collect(),
                    text: disassembly.text(),
                })
            }
        }
    };
    let workers = std::thread::available_parallelism()
        .map(|count| count.get())
        .unwrap_or(1)
        .min(8)
        .min(sources.len().max(1));
    let chunk = sources.len().div_ceil(workers.max(1)).max(1);
    let mut shaders = Vec::with_capacity(sources.len());
    let results: Vec<Result<godray_query::adapter::ShaderText, crate::Error>> =
        std::thread::scope(|scope| {
            let handles: Vec<_> = sources
                .chunks(chunk)
                .map(|chunk| {
                    scope.spawn(move || chunk.iter().map(&disassemble).collect::<Vec<_>>())
                })
                .collect();
            let mut collected = Vec::with_capacity(sources.len());
            for handle in handles {
                collected.extend(handle.join().expect("shader disassembly worker panics"));
            }
            collected
        });
    for result in results {
        shaders.push(result?);
    }
    Ok(shaders)
}

pub fn dump_shaders(
    capture: &Capture,
    directory: &Path,
    force: bool,
) -> Result<usize, crate::Error> {
    std::fs::create_dir_all(directory)?;
    let mut written = 0;
    for entry in capture.objects.iter() {
        match &entry.object {
            Object::Shader(shader) => {
                let mut bytes = Vec::with_capacity(shader.code.len() * 4);
                for word in &shader.code {
                    bytes.extend_from_slice(&word.to_le_bytes());
                }
                let path = directory.join(format!("shader-{}.spv", entry.id.raw()));
                crate::content::write_file(&path, &bytes, force)?;
                written += 1;
            }
            Object::ShaderObject(object) => {
                let extension = if object.code_type == godray_model::vulkan::SHADER_CODE_TYPE_SPIRV
                {
                    "spv"
                } else {
                    "bin"
                };
                let path = directory.join(format!("shader-{}.{extension}", entry.id.raw()));
                crate::content::write_file(&path, &object.code, force)?;
                written += 1;
            }
            _ => {}
        }
    }
    Ok(written)
}
