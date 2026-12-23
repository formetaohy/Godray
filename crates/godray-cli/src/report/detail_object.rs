use super::*;

pub fn events(
    capture: &Capture,
    frame: &Frame,
    filter: &godray_query::EventFilter,
    only_draws: bool,
    limit: Option<usize>,
) -> String {
    let query = godray_query::adapter::vulkan::query_frame(capture, frame);
    let allowed: Option<BTreeSet<u32>> = (!filter.is_empty()).then(|| {
        query
            .events
            .iter()
            .filter(|event| filter.matches(event))
            .map(|event| event.id)
            .collect()
    });
    let matches = |event: &godray_frame::Event| {
        (!only_draws || matches!(event.kind, EventKind::Draw | EventKind::Dispatch))
            && allowed
                .as_ref()
                .is_none_or(|allowed| allowed.contains(&event.id.raw()))
    };
    let mut out = String::new();
    out.push_str("event depth kind queue submit [p=] [dep=] label\n");
    let mut shown = 0usize;
    let total = frame.events.iter().filter(|event| matches(event)).count();
    for (position, event) in frame.events.iter().enumerate() {
        if !matches(event) {
            continue;
        }
        if let Some(limit) = limit
            && shown >= limit
        {
            out.push_str(&format!("more {}\n", total.saturating_sub(shown)));
            break;
        }
        let mut line = format!(
            "{} {} {} {} {}",
            event.id.raw(),
            event.depth,
            event.kind.name(),
            queue_text(capture, event.queue),
            event.submission
        );
        let pipeline = event.pipeline.map(|pipeline| label(capture, pipeline));
        if let Some(pipeline) = pipeline {
            line.push_str(&format!(" p={pipeline}"));
        }
        if event.kind == EventKind::Queue
            && let Some(tree) = frame.queue_of(position)
            && !tree.dependencies.is_empty()
        {
            line.push_str(" dep=");
            line.push_str(
                &tree
                    .dependencies
                    .iter()
                    .map(|dependency| {
                        format!(
                            "q{}:{}:{}",
                            dependency.producer,
                            dependency.semaphore.raw(),
                            dependency.value
                        )
                    })
                    .collect::<Vec<_>>()
                    .join(","),
            );
        }
        line.push(' ');
        line.push_str(&quote(&event.label));
        out.push_str(&line);
        out.push('\n');
        shown += 1;
    }
    if frame.events.is_empty() {
        out.push_str("events 0\n");
    }
    out
}

pub fn resources(
    capture: &Capture,
    frame: u32,
    kind: Option<&str>,
    filter: Option<&BTreeSet<godray_core::ObjectId>>,
) -> String {
    let mut out = String::from("id kind label detail\n");
    let mut rows = 0usize;
    for entry in capture.objects.iter() {
        if let Some(kind) = kind
            && !kind_matches(entry, kind)
        {
            continue;
        }
        if let Some(allowed) = filter
            && !allowed.contains(&entry.id)
        {
            continue;
        }
        let name = if entry.name.is_empty() {
            "-".to_owned()
        } else {
            quote(&entry.name)
        };
        let state = if entry.destroyed { " destroyed" } else { "" };
        let mut text = detail(capture, frame, entry);
        if capture.devices.len() > 1 {
            text.push_str(&format!(
                " device={}",
                entry
                    .device
                    .map(|device| device.to_string())
                    .unwrap_or_else(|| "-".to_owned())
            ));
        }
        out.push_str(&format!(
            "{} {} {}{} {}\n",
            entry.id.raw(),
            entry.object.kind().name().replace(' ', "_"),
            name,
            state,
            text
        ));
        rows += 1;
    }
    if rows == 0 {
        out.push_str("resources 0\n");
    }
    out
}

pub fn layout_summary(capture: &Capture, id: godray_core::ObjectId) -> String {
    let ranges = capture.image_layouts(id);
    let Some(first) = ranges.first() else {
        return "-".to_owned();
    };
    let mut layouts: Vec<&str> = ranges
        .iter()
        .filter_map(|range| names::image_layout(range.layout))
        .collect();
    layouts.sort_unstable();
    layouts.dedup();
    match layouts.as_slice() {
        [] => "-".to_owned(),
        [single] if ranges.len() == 1 => (*single).to_owned(),
        [single] => format!("{single}[{}]", ranges.len()),
        _ => format!(
            "{}[{}]",
            names::image_layout(first.layout).unwrap_or("?"),
            ranges.len()
        ),
    }
}

fn sparse_aspect_name(mask: u32) -> String {
    let mut parts = Vec::new();
    for (bit, name) in [
        (1u32, "color"),
        (2, "depth"),
        (4, "stencil"),
        (8, "metadata"),
        (16, "plane0"),
        (32, "plane1"),
        (64, "plane2"),
    ] {
        if mask & bit != 0 {
            parts.push(name);
        }
    }
    match parts.is_empty() {
        true => format!("{mask:#x}"),
        false => parts.join("+"),
    }
}

fn sparse_image_detail(memory: &godray_model::vulkan::SparseImageMemory) -> String {
    let mut text = format!(" sparseBlock={}", bytes(memory.block_bytes));
    for aspect in &memory.aspects {
        let name = sparse_aspect_name(aspect.aspect);
        text.push_str(&format!(
            " {name}Block={}x{}x{}@{} mipTail={}..{}",
            aspect.granularity[0],
            aspect.granularity[1],
            aspect.granularity[2],
            bytes(memory.block_bytes),
            aspect.mip_tail_first_lod,
            bytes(aspect.mip_tail_size)
        ));
    }
    text
}

pub fn kind_matches(entry: &ObjectEntry, filter: &str) -> bool {
    let filter = filter.to_lowercase();
    let kind = entry.object.kind().name().to_lowercase();
    if kind.contains(&filter) {
        return true;
    }
    match filter.as_str() {
        "image" => matches!(entry.object, Object::Image(_) | Object::ImageView(_)),
        "buffer" => matches!(entry.object, Object::Buffer(_)),
        "shader" => matches!(entry.object, Object::Shader(_)),
        "pipeline" => matches!(
            entry.object,
            Object::GraphicsPipeline(_)
                | Object::ComputePipeline(_)
                | Object::RayTracingPipeline(_)
                | Object::DataGraphPipeline(_)
                | Object::ExecutionGraphPipeline(_)
        ),
        "acceleration" => matches!(entry.object, Object::AccelerationStructure(_)),
        "micromap" => matches!(entry.object, Object::Micromap(_)),
        "indirect" | "generated" => matches!(
            entry.object,
            Object::IndirectCommandsLayoutExt(_)
                | Object::IndirectCommandsLayoutNv(_)
                | Object::IndirectExecutionSet(_)
        ),
        "descriptor" => matches!(
            entry.object,
            Object::DescriptorSet(_) | Object::DescriptorSetLayout(_)
        ),
        "pass" => matches!(entry.object, Object::RenderPass(_)),
        "framebuffer" => matches!(entry.object, Object::Framebuffer(_)),
        "sampler" => matches!(entry.object, Object::Sampler(_)),
        "swapchain" => matches!(entry.object, Object::Swapchain(_)),
        "memory" => matches!(entry.object, Object::Memory(_)),
        "semaphore" => matches!(entry.object, Object::Semaphore(_)),
        _ => false,
    }
}

fn memory_label(capture: &Capture, binding: &MemoryBinding) -> String {
    match binding.memory {
        Some(memory) => match capture.objects.get(memory) {
            Some(entry) => match &entry.object {
                Object::Memory(value) => format!(
                    "{}@type{}+{}",
                    bytes(value.allocation_size),
                    value.memory_type_index,
                    binding.offset
                ),
                _ => format!("{}+{}", memory.raw(), binding.offset),
            },
            None => format!("{}+{}", memory.raw(), binding.offset),
        },
        None => "-".to_owned(),
    }
}

fn device_group_binding_text(group: &godray_model::vulkan::MemoryDeviceGroup) -> String {
    let mut text = format!(
        " bindDevices=[{}]",
        group
            .device_indices
            .iter()
            .map(|index| index.to_string())
            .collect::<Vec<_>>()
            .join(",")
    );
    if !group.split_regions.is_empty() {
        text.push_str(&format!(
            " splitRegions=[{}]",
            group
                .split_regions
                .iter()
                .map(|region| format!(
                    "{}x{}+{}+{}",
                    region.extent[0], region.extent[1], region.offset[0], region.offset[1]
                ))
                .collect::<Vec<_>>()
                .join(",")
        ));
    }
    text
}

fn image_compression_detail(compression: &godray_model::vulkan::ImageCompressionControl) -> String {
    let mut text = format!(
        " compression={}",
        names::image_compression_flags(compression.flags)
    );
    if compression.plane_count > 0 {
        text.push_str(&format!(" compressionPlanes={}", compression.plane_count));
    }
    if !compression.fixed_rate_flags.is_empty() {
        text.push_str(&format!(
            " fixedRates={}",
            compression
                .fixed_rate_flags
                .iter()
                .map(|flags| names::image_compression_fixed_rate_flags(*flags))
                .collect::<Vec<_>>()
                .join(",")
        ));
    }
    text
}

pub fn detail(capture: &Capture, frame: u32, entry: &ObjectEntry) -> String {
    match &entry.object {
        Object::Buffer(buffer) => {
            let mut text = format!(
                "size={} usage={} mem={}",
                bytes(buffer.size),
                names::buffer_usage(buffer.usage),
                memory_label(capture, &buffer.memory)
            );
            if let Some(memory) = capture.sparse_buffers.get(&entry.id) {
                text.push_str(&format!(" sparsePage={}", bytes(memory.block_bytes)));
            }
            if let Some(group) = &buffer.memory_group {
                text.push_str(&device_group_binding_text(group));
            }
            text
        }
        Object::BufferView(view) => {
            let mut text = format!(
                "buffer={} format={} offset={} size={}",
                label(capture, view.buffer),
                names::format(view.format).unwrap_or("?"),
                view.offset,
                bytes(view.size)
            );
            if let Some(usage) = view.usage_flags2 {
                text.push_str(&format!(" usage={}", names::buffer_usage(usage)));
            }
            text
        }
        Object::Image(image) => {
            let mut text = format!(
                "size={}x{}x{} format={} mips={} layers={} samples={} usage={} tiling={} layout={} content={} mem={}",
                image.extent[0],
                image.extent[1],
                image.extent[2],
                names::format(image.effective_format()).unwrap_or("?"),
                image.mip_levels,
                image.array_layers,
                image.samples,
                names::image_usage(image.usage),
                names::image_tiling(image.tiling).unwrap_or("?"),
                layout_summary(capture, entry.id),
                capture
                    .preferred_content_size(frame, entry.id)
                    .map(bytes)
                    .unwrap_or_else(|| "-".to_owned()),
                memory_label(capture, &image.memory)
            );
            if let Some(memory) = capture.linear_image(entry.id)
                && let Some(first) = memory.subresources.first()
            {
                text.push_str(&format!(
                    " linear=row:{},array:{},offset:{},size:{}",
                    first.row_pitch,
                    first.array_pitch,
                    first.offset,
                    bytes(first.size)
                ));
            }
            if let Some(compression) = &image.compression {
                text.push_str(&image_compression_detail(compression));
            }
            if let Some(control) = image.tiling_control {
                text.push_str(&format!(
                    " tilingControl={}",
                    names::image_tiling_control(control).unwrap_or("?")
                ));
            }
            if let Some(memory) = capture.sparse_images.get(&entry.id) {
                text.push_str(&sparse_image_detail(memory));
            }
            if let Some(group) = &image.memory_group {
                text.push_str(&device_group_binding_text(group));
            }
            text
        }
        Object::ImageView(view) => {
            let mut text = format!(
                "image={} format={} type={} mip={}+{} layers={}",
                label(capture, view.image),
                names::format(view.format).unwrap_or("?"),
                names::image_view_type(view.view_type).unwrap_or("?"),
                view.base_mip_level,
                view.level_count,
                view.layer_count
            );
            let handles: Vec<String> = capture
                .image_view_handles
                .iter()
                .filter(|(key, _)| key.view == entry.id)
                .map(|(key, value)| {
                    let sampler = key
                        .sampler
                        .map(|sampler| format!("+{}", label(capture, sampler)))
                        .unwrap_or_default();
                    format!(
                        "{}{}:{}={value:#x}",
                        names::descriptor_type(key.descriptor_type).unwrap_or("?"),
                        sampler,
                        if key.wide { "64" } else { "32" }
                    )
                })
                .collect();
            if !handles.is_empty() {
                text.push_str(&format!(" nvxHandles={}", handles.join(",")));
            }
            if let Some(address) = capture.image_view_addresses.get(&entry.id) {
                text.push_str(&format!(
                    " nvxAddress={:#x}/{}",
                    address.address,
                    bytes(address.size)
                ));
            }
            text
        }
        Object::Sampler(sampler) => format!(
            "filter={}/{} address={}/{}/{} aniso={}({}) cmp={}({}) bias={} lod={},{} border={} unnormalized={}",
            names::filter(sampler.mag_filter).unwrap_or("?"),
            names::filter(sampler.min_filter).unwrap_or("?"),
            names::sampler_address_mode(sampler.address_u).unwrap_or("?"),
            names::sampler_address_mode(sampler.address_v).unwrap_or("?"),
            names::sampler_address_mode(sampler.address_w).unwrap_or("?"),
            short(f64::from(sampler.anisotropy)),
            flag(sampler.anisotropy_enable),
            names::compare_op(sampler.compare).unwrap_or("?"),
            flag(sampler.compare_enable),
            short(f64::from(sampler.mip_lod_bias)),
            short(f64::from(sampler.min_lod)),
            short(f64::from(sampler.max_lod)),
            names::border_color(sampler.border_color).unwrap_or("?"),
            flag(sampler.unnormalized)
        ),
        Object::Shader(shader) => format!(
            "words={} bytes={}",
            shader.code.len(),
            shader.code.len() * 4
        ),
        Object::ShaderObject(shader) => format!(
            "stage={} next={} codeType={} bytes={} sets={} pushConstants={} subgroup={} linked={} heap={}",
            names::shader_stage(shader.stage),
            if shader.next_stage == 0 {
                "-".to_owned()
            } else {
                names::shader_stage(shader.next_stage)
            },
            shader.code_type,
            shader.code.len(),
            shader.set_layouts.len(),
            shader.push_constants.len(),
            shader
                .required_subgroup_size
                .map(|size| size.to_string())
                .unwrap_or_else(|| "-".to_owned()),
            flag(shader.linked()),
            flag(shader.descriptor_heap())
        ),
        Object::GraphicsPipeline(pipeline) => format!(
            "stages={} topology={} cull={} depth={}/{}/{} samples={}",
            stage_summary(pipeline),
            names::primitive_topology(pipeline.topology).unwrap_or("?"),
            names::cull_mode(pipeline.cull_mode),
            flag(pipeline.depth_test),
            flag(pipeline.depth_write),
            names::compare_op(pipeline.depth_compare).unwrap_or("?"),
            pipeline.samples
        ),
        Object::ComputePipeline(pipeline) => format!(
            "stage={}:{}@{}",
            names::shader_stage(pipeline.stage.stage),
            pipeline.stage.entry_point,
            pipeline.stage.module.raw()
        ),
        Object::RayTracingPipeline(pipeline) => {
            let mut text = format!(
                "stages={} groups={} recursion={} flags={:#x}",
                names::shader_stage(
                    pipeline
                        .stages
                        .iter()
                        .fold(0, |mask, stage| mask | stage.stage)
                ),
                pipeline.groups.len(),
                pipeline.max_recursion_depth,
                pipeline.flags
            );
            if pipeline.flags2 != 0 {
                text.push_str(&format!(
                    " flags2={:#x} ({})",
                    pipeline.flags2,
                    names::pipeline_create_flags2(pipeline.flags2)
                ));
            }
            text
        }
        Object::ExecutionGraphPipeline(pipeline) => format!(
            "stages={} nodes={} libraries={} flags={:#x}/{:#x}",
            names::shader_stage(
                pipeline
                    .stages
                    .iter()
                    .fold(0, |mask, stage| mask | stage.stage)
            ),
            pipeline.nodes.len(),
            pipeline.libraries.len(),
            pipeline.flags,
            pipeline.flags2
        ),
        Object::AccelerationStructure(structure) => {
            let builds = capture
                .acceleration_builds
                .get(&entry.id)
                .map(Vec::len)
                .unwrap_or(0);
            let builds = if builds == 0 {
                String::new()
            } else {
                format!(" builds={builds}")
            };
            let address = match &structure.nv {
                Some(nv) => format!("handle={:#x}", nv.handle),
                None => format!("address={:#x}", structure.device_address),
            };
            format!(
                "type={} flags={:#x} size={} {address}{builds}",
                names::acceleration_structure_type(structure.kind).unwrap_or("?"),
                structure.flags,
                bytes(structure.size)
            )
        }
        Object::Micromap(micromap) => {
            let builds = capture
                .micromap_builds
                .get(&entry.id)
                .map(Vec::len)
                .unwrap_or(0);
            format!(
                "type={} flags={:#x} size={} address={:#x} builds={builds}",
                names::micromap_type(micromap.kind).unwrap_or("?"),
                micromap.flags,
                bytes(micromap.size),
                micromap.device_address
            )
        }
        Object::ExternalComputeQueue(queue) => {
            format!("preferredQueue={}", queue.preferred_queue)
        }
        Object::DeferredOperation => "host deferred operation".to_owned(),
        Object::OpticalFlowSession(session) => format!(
            "size={}x{} imageFormat={} flowVectorFormat={} costFormat={} outputGrid={:#x} hintGrid={:#x} performance={} flags={:#x}",
            session.width,
            session.height,
            names::format(session.image_format).unwrap_or("?"),
            names::format(session.flow_vector_format).unwrap_or("?"),
            names::format(session.cost_format).unwrap_or("?"),
            session.output_grid_size,
            session.hint_grid_size,
            session.performance_level,
            session.flags
        ),
        Object::CudaModule(module) => format!("code={} bytes", bytes(module.code.len() as u64)),
        Object::CudaFunction(function) => format!(
            "module={} entry={}",
            label(capture, function.module),
            quote(&function.name)
        ),
        Object::CuModule(module) => {
            let mut text = format!("code={} bytes", bytes(module.code.len() as u64));
            if let Some(use64bit) = module.use64bit_texturing {
                text.push_str(&format!(" texturing64={use64bit}"));
            }
            text
        }
        Object::CuFunction(function) => format!(
            "module={} entry={}",
            label(capture, function.module),
            quote(&function.name)
        ),
        Object::Tensor(tensor) => {
            let mut text = format!(
                "tiling={} format={} dims={} usage={:#x} mem={}",
                names::tensor_tiling(tensor.tiling).unwrap_or("?"),
                names::format(tensor.format).unwrap_or("?"),
                tensor.dimensions.len(),
                tensor.usage,
                memory_label(capture, &tensor.memory)
            );
            if let Some(wraps) = tensor.rolling_backing {
                text.push_str(&format!(
                    " rolling={}x{}x{}x{}",
                    wraps[0], wraps[1], wraps[2], wraps[3]
                ));
            }
            text
        }
        Object::TensorView(view) => format!(
            "tensor={} format={} flags={:#x}",
            label(capture, view.tensor),
            names::format(view.format).unwrap_or("?"),
            view.flags
        ),
        Object::DataGraphPipeline(pipeline) => format!(
            "source={} layout={} resources={} compiler={} engines={} neuralStatistics={} identifier={}",
            match &pipeline.source {
                godray_model::vulkan::DataGraphPipelineSource::Shader(shader) => format!(
                    "shader {}:{}@{} constants={}",
                    quote(&shader.entry_point),
                    "graph",
                    label(capture, shader.module),
                    shader.constants.len()
                ),
                godray_model::vulkan::DataGraphPipelineSource::Identifier(identifier) => {
                    format!("identifier {} bytes", identifier.len())
                }
                godray_model::vulkan::DataGraphPipelineSource::SingleNode(node) => format!(
                    "singleNode type={} connections={} opticalFlow={}",
                    node.node_type,
                    node.connections.len(),
                    node.optical_flow.is_some()
                ),
            },
            label(capture, pipeline.layout),
            pipeline.resources.len(),
            pipeline
                .compiler_options
                .as_ref()
                .map(|options| quote(options))
                .unwrap_or_else(|| "-".to_owned()),
            pipeline.engines.as_ref().map_or(0, Vec::len),
            pipeline
                .neural_statistics
                .map_or_else(|| "-".to_owned(), |allow| allow.to_string()),
            pipeline
                .identifier
                .as_ref()
                .map_or_else(|| "-".to_owned(), |identifier| identifier.len().to_string())
        ),
        Object::VideoSession(session) => format!(
            "queueFamily={} flags={:#x} codec={:#x} format={} extent={}x{} referenceFormat={} dpbSlots={} activeReferences={}",
            session.queue_family_index,
            session.flags,
            session.profile.codec_operation,
            names::format(session.picture_format).unwrap_or("?"),
            session.max_coded_extent[0],
            session.max_coded_extent[1],
            names::format(session.reference_picture_format).unwrap_or("?"),
            session.max_dpb_slots,
            session.max_active_reference_pictures
        ),
        Object::VideoSessionParameters(parameters) => {
            let mut codecs = Vec::new();
            if parameters.decode_h264.is_some() {
                codecs.push("decodeH264");
            }
            if parameters.decode_h265.is_some() {
                codecs.push("decodeH265");
            }
            if parameters.decode_av1.is_some() {
                codecs.push("decodeAv1");
            }
            if parameters.encode_h264.is_some() {
                codecs.push("encodeH264");
            }
            if parameters.encode_h265.is_some() {
                codecs.push("encodeH265");
            }
            if parameters.encode_av1.is_some() {
                codecs.push("encodeAv1");
            }
            format!(
                "session={} template={} flags={:#x} codecs={}",
                label(capture, parameters.session),
                parameters
                    .template
                    .map(|template| label(capture, template))
                    .unwrap_or_else(|| "-".to_owned()),
                parameters.flags,
                codecs.join(",")
            )
        }
        Object::GpaSession(session) => format!(
            "secondaryCopySource={}",
            session
                .secondary_copy_source
                .map(|source| label(capture, source))
                .unwrap_or_else(|| "-".to_owned())
        ),
        Object::DataGraphPipelineSession(session) => format!(
            "pipeline={} flags={:#x} neuralStatistics={} bindings={}",
            label(capture, session.pipeline),
            session.flags,
            session
                .neural_statistics
                .map_or_else(|| "-".to_owned(), |mode| mode.to_string()),
            session
                .bindings
                .iter()
                .map(|binding| format!(
                    "{}#{}:{}@{}+{}",
                    binding.bind_point,
                    binding.object_index,
                    label(capture, binding.memory),
                    binding.offset,
                    bytes(binding.size)
                ))
                .collect::<Vec<_>>()
                .join(",")
        ),
        Object::RenderPass(pass) => format!(
            "attachments={} subpasses={}",
            pass.attachments.len(),
            pass.subpasses.len()
        ),
        Object::Framebuffer(framebuffer) => format!(
            "size={}x{} attachments={}",
            framebuffer.extent[0],
            framebuffer.extent[1],
            framebuffer
                .attachments
                .iter()
                .map(|attachment| label(capture, *attachment))
                .collect::<Vec<_>>()
                .join(",")
        ),
        Object::DescriptorSetLayout(layout) => format!("bindings={}", layout.bindings.len()),
        Object::PipelineLayout(layout) => {
            let push_constant_bytes: u64 = layout
                .push_constants
                .iter()
                .map(|range| u64::from(range.size))
                .sum();
            format!(
                "sets={} pushConstants={}B/{}",
                layout.set_layouts.len(),
                push_constant_bytes,
                layout.push_constants.len()
            )
        }
        Object::DescriptorSet(set) => format!(
            "layout={} bindings={}",
            label(capture, set.layout),
            entry.bindings.len()
        ),
        Object::Memory(memory) => {
            let mut text = format!(
                "size={} type={}",
                bytes(memory.allocation_size),
                memory.memory_type_index
            );
            if let Some(dedicated) = memory.dedicated {
                let (kind, id) = match dedicated {
                    godray_model::vulkan::DedicatedMemory::Buffer(id) => ("buffer", id),
                    godray_model::vulkan::DedicatedMemory::Image(id) => ("image", id),
                    godray_model::vulkan::DedicatedMemory::Tensor(id) => ("tensor", id),
                };
                text.push_str(&format!(" dedicated={kind}#{}", id.raw()));
            }
            if let Some(external) = &memory.external {
                let mut flags = Vec::new();
                if external.import.is_some() {
                    flags.push("import");
                }
                if external.export.is_some() {
                    flags.push("export");
                }
                if !flags.is_empty() {
                    text.push_str(&format!(" external={}", flags.join("+")));
                }
                if let Some(origin) = external.origin {
                    text.push_str(&format!(" from=#{}", origin.raw()));
                }
            }
            text
        }
        Object::Semaphore(semaphore) => {
            if semaphore.timeline {
                format!("timeline initial={}", semaphore.initial_value)
            } else {
                "binary".to_owned()
            }
        }
        Object::Swapchain(swapchain) => {
            let mut text = format!(
                "size={}x{} format={} images={} present={}{}{}{}",
                swapchain.extent[0],
                swapchain.extent[1],
                names::format(swapchain.format).unwrap_or("?"),
                swapchain.image_count,
                names::present_mode(swapchain.present_mode).unwrap_or("?"),
                if swapchain.present_timing {
                    " presentTiming"
                } else {
                    ""
                },
                if swapchain.flags != 0 {
                    format!(" flags={}", names::swapchain_create(swapchain.flags))
                } else {
                    String::new()
                },
                if swapchain.device_group_modes != 0 {
                    format!(" deviceGroupModes={:#x}", swapchain.device_group_modes)
                } else {
                    String::new()
                }
            );
            if let Some(compression) = &swapchain.compression {
                text.push_str(&image_compression_detail(compression));
            }
            text
        }
        Object::CommandBuffer(command_buffer) => format!("level={}", command_buffer.level),
        Object::CommandPool(command_pool) => format!(
            "family={} flags={:#x}",
            command_pool.queue_family, command_pool.flags
        ),
        Object::QueryPool(query_pool) => format!(
            "type={} count={} statistics={:#x}",
            query_pool.kind.name(),
            query_pool.count,
            query_pool.statistics
        ),
        Object::Event(event) => format!("flags={:#x}", event.flags),
        Object::Fence(fence) => format!("signaled={}", fence.signaled),
        Object::SamplerYcbcrConversion(conversion) => format!(
            "format={} model={} range={} chroma={}",
            names::format(conversion.format).unwrap_or("?"),
            names::sampler_ycbcr_model(conversion.model),
            names::sampler_ycbcr_range(conversion.range),
            names::chroma_location(conversion.x_chroma_offset)
        ),
        Object::IndirectCommandsLayoutExt(layout) => format!(
            "flags={:#x} stages={} stride={} layout={} tokens={}",
            layout.flags,
            names::shader_stage(layout.shader_stages),
            layout.stride,
            label(capture, layout.pipeline_layout),
            layout.tokens.len()
        ),
        Object::IndirectCommandsLayoutNv(layout) => format!(
            "nv flags={:#x} bindPoint={} streams={} strides={:?} tokens={}",
            layout.flags,
            layout.bind_point,
            layout.stream_strides.len(),
            layout.stream_strides,
            layout.tokens.len()
        ),
        Object::ShaderInstrumentation(instrumentation) => {
            format!("metrics={}", instrumentation.metrics.len())
        }
        Object::PipelineBinary(binary) => format!(
            "key={} data={}",
            binary.key.len(),
            bytes(binary.data.len() as u64)
        ),
        Object::IndirectExecutionSet(set) => format!(
            "type={} initial={} max={} pipelines={} shaders={} layouts={} pushRanges={}",
            set.kind,
            set.initial,
            set.max_count,
            set.pipelines.len(),
            set.shaders.len(),
            set.shader_layouts.len(),
            set.push_ranges.len()
        ),
    }
}

pub fn shader_usage(capture: &Capture, id: godray_core::ObjectId) -> Vec<String> {
    let mut used = Vec::new();
    for pipeline in capture.objects.iter() {
        match &pipeline.object {
            Object::GraphicsPipeline(graphics) => {
                for stage in &graphics.stages {
                    if stage.module == id {
                        used.push(format!(
                            "{}:{}@{}",
                            names::shader_stage(stage.stage),
                            stage.entry_point,
                            pipeline.id.raw()
                        ));
                    }
                }
            }
            Object::ComputePipeline(compute) if compute.stage.module == id => {
                used.push(format!(
                    "{}:{}@{}",
                    names::shader_stage(compute.stage.stage),
                    compute.stage.entry_point,
                    pipeline.id.raw()
                ));
            }
            Object::RayTracingPipeline(ray) => {
                for stage in &ray.stages {
                    if stage.module == id {
                        used.push(format!(
                            "{}:{}@{}",
                            names::shader_stage(stage.stage),
                            stage.entry_point,
                            pipeline.id.raw()
                        ));
                    }
                }
            }
            Object::ExecutionGraphPipeline(graph) => {
                for stage in &graph.stages {
                    if stage.module == id {
                        used.push(format!(
                            "{}:{}@{}",
                            names::shader_stage(stage.stage),
                            stage.entry_point,
                            pipeline.id.raw()
                        ));
                    }
                }
            }
            Object::IndirectExecutionSet(set) if set.shaders.contains(&id) => {
                used.push(format!("shaderObject@{}", pipeline.id.raw()));
            }
            _ => {}
        }
    }
    used
}
