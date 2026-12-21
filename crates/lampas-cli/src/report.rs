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

pub fn summary(capture: &Capture, path: &Path, frame: &Frame) -> String {
    let stats = frame.stats();
    let mut out = String::new();
    let mut fact = |key: &str, value: String| {
        out.push_str(key);
        out.push(' ');
        out.push_str(&value);
        out.push('\n');
    };
    fact("file", path.display().to_string());
    fact(
        "size",
        format!("{} chunks={}", bytes(capture.file_bytes), capture.chunks),
    );
    fact("api", capture.api.name().to_owned());
    fact("formatVersion", capture.stats.version.code().to_string());
    fact("origin", capture.environment.describe());
    if let Some(info) = &capture.info {
        fact("tool", format!("lampas {}", info.tool_version));
        fact("created", timestamp(info.started_unix_seconds));
        fact(
            "app",
            format!(
                "{} {}",
                quote(&identified(&info.app_name, "-")),
                info.app_version
            ),
        );
        if !info.engine_name.is_empty() {
            fact(
                "engine",
                format!("{} {}", quote(&info.engine_name), info.engine_version),
            );
        }
        if !info.executable.is_empty() {
            fact("exe", quote(&info.executable));
        }
        fact("pid", info.process_id.to_string());
    }
    if let Some(instance) = &capture.instance {
        fact("apiRequested", api_version(instance.api_version));
        fact(
            "extensions",
            format!(
                "instance={} device={}",
                instance.enabled_extensions.len(),
                capture
                    .devices
                    .first()
                    .map(|device| device.enabled_extensions.len())
                    .unwrap_or(0)
            ),
        );
    }
    for device in &capture.physical_devices {
        let mut gpu = format!(
            "{} {} {} driver={}",
            quote(&identified(&device.name, "-")),
            names::physical_device_type(device.device_type).unwrap_or("?"),
            api_version(device.api_version),
            device.driver_version
        );
        if device.device_uuid != [0; 16] {
            gpu.push_str(&format!(" uuid={}", hex_text(&device.device_uuid)));
        }
        fact("gpu", gpu);
        if !device.memory_heaps.is_empty() {
            let memory: u64 = device.memory_heaps.iter().map(|heap| heap.size).sum();
            fact(
                "vram",
                format!(
                    "{} heaps={} types={}",
                    bytes(memory),
                    device.memory_heaps.len(),
                    device.memory_types.len()
                ),
            );
        }
        if let Some(bank) = device.push_constant_bank {
            fact(
                "pushConstantBank",
                format!(
                    "graphicsConstants={} computeConstants={} graphicsData={} computeData={}",
                    bank.max_graphics_push_constant_banks,
                    bank.max_compute_push_constant_banks,
                    bank.max_graphics_push_data_banks,
                    bank.max_compute_push_data_banks
                ),
            );
        }
        if let Some(binary) = device.pipeline_binary {
            fact(
                "pipelineBinary",
                format!(
                    "internalCache={} control={} prefersInternalCache={} precompiledInternalCache={} compressed={}",
                    binary.internal_cache,
                    binary.internal_cache_control,
                    binary.prefers_internal_cache,
                    binary.precompiled_internal_cache,
                    binary.compressed_data
                ),
            );
        }
        if let Some(instrumentation) = device.shader_instrumentation {
            fact(
                "shaderInstrumentation",
                format!(
                    "numMetrics={} perBasicBlock={} described={}",
                    instrumentation.num_metrics,
                    instrumentation.per_basic_block_granularity,
                    device.shader_instrumentation_metrics.len()
                ),
            );
        }
        if let Some(external) = device.external_compute_queue {
            fact(
                "externalComputeQueue",
                format!(
                    "dataSize={} maxQueues={}",
                    external.external_data_size, external.max_external_queues
                ),
            );
        }
        if let Some(tile) = device.shader_tile_image {
            fact(
                "shaderTileImage",
                format!(
                    "coherentReadAccelerated={} readSampleFromPixelRateInvocation={} readFromHelperInvocation={}",
                    flag(tile.coherent_read_accelerated),
                    flag(tile.read_sample_from_pixel_rate_invocation),
                    flag(tile.read_from_helper_invocation)
                ),
            );
        }
        if let Some(reorder) = device.ray_tracing_invocation_reorder {
            fact(
                "rayTracingInvocationReorder",
                format!(
                    "hint={} maxSbtRecordIndex={}",
                    reorder.hint_name(),
                    reorder
                        .max_shader_binding_table_record_index
                        .map(|value| value.to_string())
                        .unwrap_or_else(|| "-".to_owned())
                ),
            );
        }
        if let Some(barrier) = device.shader_split_barrier {
            fact(
                "shaderSplitBarrier",
                format!("reservedSharedMemory={}", barrier.reserved_shared_memory),
            );
        }
        if let Some(abort) = device.shader_abort {
            fact(
                "shaderAbort",
                format!("maxAbortMessageSize={}", abort.max_message_size),
            );
        }
        if let Some(feature) = device.ycbcr_image_mipmaps {
            fact(
                "ycbcrImageMipmapsFeature",
                format!("supported={}", flag(feature.supported)),
            );
        }
        for entry in &device.ycbcr_image_mipmap_formats {
            let format = names::format(entry.format).map_or_else(
                || entry.format.to_string(),
                |name| format!("{name}({})", entry.format),
            );
            let pnext = entry
                .pnext
                .iter()
                .map(|word| format!("{word:#x}"))
                .collect::<Vec<_>>()
                .join(",");
            fact(
                "ycbcrImageMipmaps",
                format!(
                    "format={format} type={} tiling={} usage={} flags={} pnext={} multiLevelViews={} multiLevelYcbcrConversion={} preciseLevelDimensions={}",
                    names::image_type(entry.image_type).unwrap_or("?"),
                    names::image_tiling(entry.tiling).unwrap_or("?"),
                    names::image_usage(entry.usage),
                    names::image_create(entry.flags),
                    if pnext.is_empty() {
                        "-".to_owned()
                    } else {
                        pnext
                    },
                    flag(entry.multi_level_views),
                    flag(entry.multi_level_ycbcr_conversion),
                    flag(entry.precise_level_dimensions)
                ),
            );
        }
        for (index, metric) in device.shader_instrumentation_metrics.iter().enumerate() {
            fact(
                "instrumentationMetric",
                format!(
                    "index={index} name={} description={}",
                    quote(&metric.name),
                    quote(&metric.description)
                ),
            );
        }
        for family in &device.queue_families {
            fact(
                "queueFamily",
                format!(
                    "{} queues={} {} bits={}",
                    family.index,
                    family.queue_count,
                    names::queue_flag(family.flags),
                    family.timestamp_valid_bits
                ),
            );
        }
    }
    for state in capture.driver_states.values() {
        fact(
            "driverState",
            format!(
                "physical={} bytes={} uuid={}",
                state.physical_device,
                bytes(state.data.len() as u64),
                hex_text(&state.compat_uuid)
            ),
        );
    }
    let logical = capture.devices.len() > 1;
    for (device_index, device) in capture.devices.iter().enumerate() {
        let prefix = if logical {
            format!("d{device_index} ")
        } else {
            String::new()
        };
        for family in &device.queue_families {
            let flags = capture
                .physical_devices
                .get(device.physical_device as usize)
                .and_then(|physical| physical.queue_families.get(family.index as usize))
                .map(|entry| entry.flags)
                .unwrap_or(0);
            let mut detail = format!(
                "{prefix}{} queues={} {}",
                family.index,
                family.queue_count(),
                names::queue_flag(flags)
            );
            if family.flags != 0 {
                detail.push_str(&format!(
                    " create={}",
                    names::queue_create_flag(family.flags)
                ));
            }
            fact("family", detail);
        }
        fact(
            "features",
            format!(
                "{prefix}blocks={} values={} enabled={}",
                device.enabled_features.len(),
                device
                    .enabled_features
                    .iter()
                    .map(|block| block.values.len())
                    .sum::<usize>(),
                device
                    .enabled_features
                    .iter()
                    .map(|block| block.enabled().count())
                    .sum::<usize>()
            ),
        );
        if !device.group_physical_devices.is_empty() {
            fact(
                "deviceGroup",
                format!(
                    "{prefix}physical=[{}]",
                    device
                        .group_physical_devices
                        .iter()
                        .map(|index| index.to_string())
                        .collect::<Vec<_>>()
                        .join(",")
                ),
            );
        }
    }
    for queue in capture.queues.values() {
        fact(
            "queue",
            format!(
                "{} device={} family={} index={}",
                queue.id, queue.device, queue.family, queue.index
            ),
        );
    }
    for (target, handle) in &capture.internal_handles {
        let label = match target {
            lampas_model::vulkan::InternalHandleTarget::PhysicalDevice(index) => {
                format!("physical={index}")
            }
            lampas_model::vulkan::InternalHandleTarget::Device(index) => format!("device={index}"),
            lampas_model::vulkan::InternalHandleTarget::Queue(id) => format!("queue={id}"),
            lampas_model::vulkan::InternalHandleTarget::CommandBuffer(id) => {
                format!("commandBuffer={id}")
            }
        };
        fact("internalHandle", format!("{label} {handle:#x}"));
    }
    let mut indices = capture.frames.clone();
    indices.dedup();
    fact(
        if indices.len() == 1 {
            "frame"
        } else {
            "frames"
        },
        match indices.as_slice() {
            [] => "-".to_owned(),
            [single] => single.to_string(),
            [first, ..] => format!(
                "{}..{}",
                first,
                indices.last().expect("more than one frame index")
            ),
        },
    );
    fact(
        "events",
        format!(
            "{} draw={} dispatch={} copy={} clear={} pass={} barrier={} query={} marker={}",
            stats.events,
            stats.draws,
            stats.dispatches,
            stats.copies,
            stats.clears,
            stats.passes,
            stats.barriers,
            stats.queries,
            stats.markers
        ),
    );
    let mut counts: BTreeMap<&'static str, usize> = BTreeMap::new();
    for entry in capture.objects.iter() {
        *counts.entry(entry.object.kind().name()).or_insert(0) += 1;
    }
    fact(
        "objects",
        format!(
            "{} {}",
            capture.objects.len(),
            counts
                .iter()
                .map(|(kind, count)| format!("{}={count}", kind.replace(' ', "_")))
                .collect::<Vec<_>>()
                .join(" ")
        ),
    );
    let shader_bytes: usize = capture
        .objects
        .iter()
        .filter_map(|entry| match &entry.object {
            Object::Shader(shader) => Some(shader.code.len() * 4),
            _ => None,
        })
        .sum();
    fact(
        "shaders",
        format!(
            "{} {}",
            capture.objects.count_of(lampas_core::ObjectKind::Shader),
            bytes(shader_bytes as u64)
        ),
    );
    fact(
        "content",
        format!(
            "{} start={} end={} size={}",
            capture.content_count(),
            capture.content_stage_count(lampas_model::vulkan::ContentStage::Start),
            capture.content_stage_count(lampas_model::vulkan::ContentStage::End),
            bytes(capture.content_bytes())
        ),
    );
    let content_stats = capture.content_capture_stats();
    fact("contentCapture", content_stats.summary());
    fact(
        "contentDedup",
        capture.stats.stream.dedup_summary(capture.content_bytes()),
    );
    let lossy = capture.lossy_content(frame.frame);
    if !lossy.is_empty() {
        fact("fidelity", lossy_summary(&lossy));
    }
    if !capture.acceleration_builds.is_empty() {
        let builds: usize = capture.acceleration_builds.values().map(Vec::len).sum();
        fact(
            "acceleration",
            format!(
                "structures={} builds={builds}",
                capture.acceleration_builds.len()
            ),
        );
    }
    if !capture.descriptor_buffer_sets.is_empty() {
        let layouts: BTreeSet<u32> = capture
            .descriptor_buffer_sets
            .keys()
            .map(|(_, _, layout, _)| layout.raw())
            .collect();
        let buffers: BTreeSet<u32> = capture
            .descriptor_buffer_sets
            .keys()
            .map(|(buffer, _, _, _)| buffer.raw())
            .collect();
        fact(
            "descriptorBuffers",
            format!(
                "buffers={} layouts={} sets={}",
                buffers.len(),
                layouts.len(),
                capture.descriptor_buffer_sets.len()
            ),
        );
    }
    if let Some(overhead) = capture.overhead {
        fact(
            "overhead",
            format!(
                "session={} content={} snapshots={} read={} commands={} record={}",
                duration(overhead.session_nanos),
                duration(overhead.content_nanos),
                overhead.content_snapshots,
                bytes(overhead.readback_bytes),
                overhead.record_commands,
                duration(overhead.record_nanos)
            ),
        );
        fact(
            "overheadSegments",
            format!(
                "drain={} gate={} join={} finalize={}",
                duration(overhead.drain_nanos),
                duration(overhead.gate_nanos),
                duration(overhead.join_nanos),
                duration(overhead.finalize_nanos)
            ),
        );
        fact(
            "overheadCopies",
            format!(
                "copied={} of={} stitched={}",
                bytes(overhead.copied_bytes),
                bytes(overhead.copy_full_bytes),
                bytes(overhead.stitch_bytes)
            ),
        );
        if overhead.watch_scans > 0 {
            fact(
                "overheadWatch",
                format!(
                    "scans={} fastPages={} slowPages={} fastBytes={} slowBytes={} ns={}",
                    overhead.watch_scans,
                    overhead.watch_fast_pages,
                    overhead.watch_slow_pages,
                    bytes(overhead.watch_fast_bytes),
                    bytes(overhead.watch_slow_bytes),
                    duration(overhead.watch_nanos)
                ),
            );
        }
    }
    let submissions = capture
        .frame_ops_for(frame.frame)
        .filter(|operation| matches!(operation, FrameOp::Submit(_)))
        .count();
    let presents = capture
        .frame_ops_for(frame.frame)
        .filter(|operation| matches!(operation, FrameOp::Present(_)))
        .count();
    fact("submits", format!("{submissions} presents={presents}"));
    fact("warnings", capture.warnings.len().to_string());
    for warning in &capture.warnings {
        fact("w", quote(warning));
    }
    out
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

pub fn events(
    capture: &Capture,
    frame: &Frame,
    filter: &lampas_query::EventFilter,
    only_draws: bool,
    limit: Option<usize>,
) -> String {
    let query = lampas_query::adapter::vulkan::query_frame(capture, frame);
    let allowed: Option<BTreeSet<u32>> = (!filter.is_empty()).then(|| {
        query
            .events
            .iter()
            .filter(|event| filter.matches(event))
            .map(|event| event.id)
            .collect()
    });
    let matches = |event: &lampas_frame::Event| {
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
    filter: Option<&BTreeSet<lampas_core::ObjectId>>,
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

pub fn layout_summary(capture: &Capture, id: lampas_core::ObjectId) -> String {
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

fn sparse_image_detail(memory: &lampas_model::vulkan::SparseImageMemory) -> String {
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

fn device_group_binding_text(group: &lampas_model::vulkan::MemoryDeviceGroup) -> String {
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

fn image_compression_detail(compression: &lampas_model::vulkan::ImageCompressionControl) -> String {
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
        Object::Tensor(tensor) => format!(
            "tiling={} format={} dims={} usage={:#x} mem={}",
            if tensor.tiling == 1 {
                "linear"
            } else {
                "optimal"
            },
            names::format(tensor.format).unwrap_or("?"),
            tensor.dimensions.len(),
            tensor.usage,
            memory_label(capture, &tensor.memory)
        ),
        Object::TensorView(view) => format!(
            "tensor={} format={} flags={:#x}",
            label(capture, view.tensor),
            names::format(view.format).unwrap_or("?"),
            view.flags
        ),
        Object::DataGraphPipeline(pipeline) => format!(
            "source={} layout={} resources={} compiler={} engines={} neuralStatistics={} identifier={}",
            match &pipeline.source {
                lampas_model::vulkan::DataGraphPipelineSource::Shader(shader) => format!(
                    "shader {}:{}@{} constants={}",
                    quote(&shader.entry_point),
                    "graph",
                    label(capture, shader.module),
                    shader.constants.len()
                ),
                lampas_model::vulkan::DataGraphPipelineSource::Identifier(identifier) => {
                    format!("identifier {} bytes", identifier.len())
                }
                lampas_model::vulkan::DataGraphPipelineSource::SingleNode(node) => format!(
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

pub fn shader_usage(capture: &Capture, id: lampas_core::ObjectId) -> Vec<String> {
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

pub fn shaders(capture: &Capture) -> String {
    let mut out = String::from(
        "id words label entries bindings pushConstants usedBy language source lines\n",
    );
    let mut rows = 0usize;
    let mut line_rows = Vec::new();
    for entry in capture.objects.iter() {
        let (words, code, fallback_entry) = match &entry.object {
            Object::Shader(shader) => (shader.code.clone(), None, None),
            Object::ShaderObject(object) => {
                match lampas_query::adapter::vulkan::shader_object_words(object) {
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
        let used = shader_usage(capture, entry.id);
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
                            _ => format!("{}:{}", point.stage.name().replace(' ', "_"), point.name),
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
        let debug_info =
            (!words.is_empty()).then(|| lampas_shader::debug::spirv_debug_info(&words));
        let owner = if matches!(entry.object, Object::ShaderObject(_)) {
            format!("shaderObject:{}", entry.id.raw())
        } else {
            format!("shader:{}", entry.id.raw())
        };
        line_rows.extend(lampas_query::view::debug_line_rows(
            &owner,
            debug_info.as_ref(),
        ));
        out.push_str(&format!(
            "{} {} {} {} {} {} {} {}\n",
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
            lampas_query::view::debug_columns(debug_info.as_ref())
        ));
        rows += 1;
    }
    for row in line_rows {
        out.push_str(&row);
        out.push('\n');
    }
    if rows == 0 {
        out.push_str("shaders 0\n");
    }
    out
}

pub fn shaders_view(capture: &Capture) -> lampas_query::view::ShadersView {
    let mut shaders = Vec::new();
    for entry in capture.objects.iter() {
        let (words, code_bytes, fallback_entry) = match &entry.object {
            Object::Shader(shader) => (Some(shader.code.clone()), None, None),
            Object::ShaderObject(object) => {
                match lampas_query::adapter::vulkan::shader_object_words(object) {
                    Some(words) => (Some(words), Some(object.code.len() as u64), None),
                    None => (
                        None,
                        Some(object.code.len() as u64),
                        Some(lampas_query::view::ShaderEntryPointView {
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
        let mut view = lampas_query::view::ShaderView {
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
            .map(|words| lampas_shader::debug::spirv_debug_info(words));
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
                        .map(|point| lampas_query::view::ShaderEntryPointView {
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
                        .map(|binding| lampas_query::view::ShaderBindingView {
                            set: binding.group,
                            binding: binding.binding,
                            kind: binding.kind.name().replace(' ', "_"),
                        })
                        .collect();
                    view.heap_bindings = reflection
                        .heap_bindings
                        .iter()
                        .map(|binding| lampas_query::view::ShaderHeapBindingView {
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
    lampas_query::view::ShadersView { shaders }
}

pub fn vulkan_shader_disassembly(
    capture: &Capture,
) -> Result<Vec<lampas_query::adapter::ShaderText>, crate::Error> {
    let mut shaders = Vec::new();
    for entry in capture.objects.iter() {
        match &entry.object {
            Object::Shader(shader) => {
                let reflection = Reflection::parse(&shader.code).ok();
                let stages: Vec<lampas_shader::ShaderStage> = reflection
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
                    Disassembly::parse(&shader.code).map_err(|source| crate::Error::Shader {
                        id: entry.id.raw(),
                        source,
                    })?;
                shaders.push(lampas_query::adapter::ShaderText {
                    label: format!("shader:{}", entry.id.raw()),
                    stage,
                    stages,
                    text: disassembly.text(),
                });
            }
            Object::ShaderObject(object) => {
                if let Some(words) = lampas_query::adapter::vulkan::shader_object_words(object) {
                    let stage = lampas_shader::ShaderStage::from_vulkan_flag(object.stage);
                    let disassembly =
                        Disassembly::parse(&words).map_err(|source| crate::Error::Shader {
                            id: entry.id.raw(),
                            source,
                        })?;
                    shaders.push(lampas_query::adapter::ShaderText {
                        label: format!("shaderObject:{}", entry.id.raw()),
                        stage: stage
                            .map(|stage| stage.name().replace(' ', "_"))
                            .unwrap_or_else(|| "-".to_owned()),
                        stages: stage.into_iter().collect(),
                        text: disassembly.text(),
                    });
                }
            }
            _ => {}
        }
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
                let extension = if object.code_type == lampas_model::vulkan::SHADER_CODE_TYPE_SPIRV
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

pub fn issues(frame: &Frame) {
    for warning in &frame.warnings {
        crate::note(format!("w {warning}"));
    }
}

pub struct Validation {
    pub api: &'static str,
    pub format_version: lampas_format::FormatVersion,
    pub chunks: u64,
    pub raw_bytes: u64,
    pub stored_bytes: u64,
    pub compressed_chunks: u64,
    pub ratio: f64,
    pub resources: usize,
    pub content_bytes: u64,
    pub content_resources: usize,
    pub content_capture: lampas_model::ContentCaptureStats,
    pub dedup_blocks: u64,
    pub dedup_raw_bytes: u64,
    pub dedup_stored_bytes: u64,
    pub dedup_references: u64,
    pub dedup_reused_blocks: u64,
    pub dedup_reused_bytes: u64,
    pub events: usize,
    pub submissions: usize,
    pub presents: usize,
    pub warnings: usize,
    pub frame_warnings: usize,
    pub categories: Vec<(&'static str, u64)>,
    pub blockers: Vec<String>,
    pub warning_text: Vec<String>,
    pub unverifiable_features: usize,
}

impl Validation {
    pub fn of(capture: &Capture, frame: &Frame) -> Self {
        let stats = capture.stats;
        Self {
            api: stats.api.name(),
            format_version: stats.version,
            chunks: stats.chunks,
            raw_bytes: stats.stream.raw_bytes,
            stored_bytes: stats.stream.stored_bytes,
            compressed_chunks: stats.stream.compressed_chunks,
            ratio: stats.ratio(),
            resources: capture.objects.len(),
            content_bytes: capture.content_bytes(),
            content_resources: capture.content_count(),
            content_capture: capture.content_capture_stats(),
            dedup_blocks: stats.stream.dedup_blocks,
            dedup_raw_bytes: stats.stream.dedup_raw_bytes,
            dedup_stored_bytes: stats.stream.dedup_stored_bytes,
            dedup_references: stats.stream.dedup_references,
            dedup_reused_blocks: stats.stream.dedup_reused_blocks,
            dedup_reused_bytes: stats.stream.dedup_reused_bytes,
            events: frame.events.len(),
            submissions: capture
                .frame_ops
                .iter()
                .filter(|operation| matches!(operation, FrameOp::Submit(_)))
                .count(),
            presents: capture
                .frame_ops
                .iter()
                .filter(|operation| matches!(operation, FrameOp::Present(_)))
                .count(),
            warnings: capture.warnings.len(),
            frame_warnings: frame.warnings.len(),
            categories: lampas_format::Category::ALL
                .into_iter()
                .map(|category| (category.name(), stats.category(category)))
                .collect(),
            blockers: capture.blockers.clone(),
            warning_text: capture.warnings.clone(),
            unverifiable_features: capture.unknown_features().len(),
        }
    }
}

pub fn validate(validation: &Validation, path: &Path) -> String {
    let mut out = String::new();
    out.push_str(&format!("valid {}\n", path.display()));
    out.push_str(&format!("api {}\n", validation.api));
    out.push_str(&format!(
        "formatVersion {}\n",
        validation.format_version.code()
    ));
    out.push_str(&format!("chunks {}\n", validation.chunks));
    out.push_str(&format!(
        "raw {} stored {} ratio {}%\n",
        bytes(validation.raw_bytes),
        bytes(validation.stored_bytes),
        decimal(validation.ratio * 100.0, 1)
    ));
    out.push_str(&format!("compressed {}\n", validation.compressed_chunks));
    out.push_str(&format!("resources {}\n", validation.resources));
    out.push_str(&format!(
        "content {} {}\n",
        validation.content_resources,
        bytes(validation.content_bytes)
    ));
    out.push_str(&format!(
        "contentCapture {}\n",
        validation.content_capture.summary()
    ));
    out.push_str(&format!(
        "contentDedup blocks={} references={} reusedBlocks={} rawBytes={} storedBytes={} savedBytes={}\n",
        validation.dedup_blocks,
        validation.dedup_references,
        validation.dedup_reused_blocks,
        validation.dedup_raw_bytes,
        validation.dedup_stored_bytes,
        if validation.dedup_references > 0 {
            validation.dedup_reused_bytes
        } else if validation.dedup_blocks == 0 {
            0
        } else {
            validation
                .content_bytes
                .saturating_sub(validation.dedup_raw_bytes)
        }
    ));
    out.push_str(&format!("events {}\n", validation.events));
    out.push_str(&format!(
        "submits {} presents {}\n",
        validation.submissions, validation.presents
    ));
    out.push_str(&format!("warnings {}\n", validation.warnings));
    out.push_str(&format!("frameWarnings {}\n", validation.frame_warnings));
    if validation.unverifiable_features > 0 {
        out.push_str(&format!(
            "unverifiableFeatures {}\n",
            validation.unverifiable_features
        ));
    }
    out.push_str(&format!(
        "categories {}\n",
        validation
            .categories
            .iter()
            .map(|(category, chunks)| format!("{category}={chunks}"))
            .collect::<Vec<_>>()
            .join(" ")
    ));
    for blocker in &validation.blockers {
        out.push_str(&format!("blocker {}\n", quote(blocker)));
    }
    for warning in &validation.warning_text {
        out.push_str(&format!("warning {}\n", quote(warning)));
    }
    out
}

fn metric(value: f64) -> String {
    crate::format::decimal(value, 4)
}

pub(crate) fn image_lines(out: &mut String, prefix: &str, image: &lampas_image::ImageDifference) {
    out.push_str(&format!(
        "image {prefix} leftFormat={} rightFormat={} aspect={} extent={}x{}x{} pixels={} differingPixels={} differingRatio={} maxAbs={} maxRel={} meanAbs={} rmse={} psnr={} withinTolerance={}",
        image.left_format.name(),
        image.right_format.name(),
        image.aspect.name(),
        image.extent[0],
        image.extent[1],
        image.extent[2],
        image.pixels,
        image.differing_pixels,
        metric(image.differing_ratio),
        metric(image.max_absolute_error),
        image
            .max_relative_error
            .map_or_else(|| "-".to_owned(), metric),
        metric(image.mean_absolute_error),
        metric(image.rmse),
        image.psnr.map_or_else(|| "-".to_owned(), metric),
        crate::format::flag(image.within_tolerance)
    ));
    if let Some(first) = image.first_mismatch {
        out.push_str(&format!(
            " firstMismatch={},{},{}",
            first[0], first[1], first[2]
        ));
    }
    if let Some((minimum, maximum)) = image.bounds {
        out.push_str(&format!(
            " bounds={},{},{}..{},{},{}",
            minimum[0], minimum[1], minimum[2], maximum[0], maximum[1], maximum[2]
        ));
    }
    out.push('\n');
    for channel in &image.channel_differences {
        out.push_str(&format!(
            "imageChannel {prefix} name={} differing={} nonfinite={} maxAbs={} maxRel={} meanAbs={} rmse={} psnr={}\n",
            channel.name,
            channel.differing,
            channel.nonfinite_mismatches,
            metric(channel.max_absolute_error),
            channel
                .max_relative_error
                .map_or_else(|| "-".to_owned(), metric),
            metric(channel.mean_absolute_error),
            metric(channel.rmse),
            channel.psnr.map_or_else(|| "-".to_owned(), metric)
        ));
    }
}

pub fn diff(
    left_path: &Path,
    right_path: &Path,
    left_frame: u32,
    right_frame: u32,
    difference: &lampas_frame::diff::Difference,
) -> String {
    let mut out = format!(
        "left {}\nleftFrame {left_frame}\nright {}\nrightFrame {right_frame}\n",
        left_path.display(),
        right_path.display()
    );
    out.push_str(&format!("identical {}\n", flag(difference.identical)));
    let pair = |values: (usize, usize)| {
        (
            values.0.to_string(),
            values.1.to_string(),
            flag(values.0 == values.1),
        )
    };
    let mut row = |field: &str, values: (usize, usize)| {
        let (left, right, same) = pair(values);
        out.push_str(&format!("{field} {left} {right} {same}\n"));
    };
    row("events", difference.events);
    row("resources", difference.resources);
    row("operations", difference.operations);
    out.push_str(&format!(
        "eventDivergences {}\nmovedEvents {}\nonlyLeftEvents {}\nonlyRightEvents {}\nresourceDivergences {}\ncontentDivergences {}\n",
        difference.event_count,
        difference.moved_events.len(),
        difference.only_left_events.len(),
        difference.only_right_events.len(),
        difference.resource_count,
        difference.content_count
    ));
    for message in &difference.structure {
        out.push_str(&format!("structure {}\n", quote(message)));
    }
    if let Some(event) = &difference.first_event {
        out.push_str(&format!(
            "firstEvent {} {}\n",
            event.index,
            quote(&event.left)
        ));
        if event.right_index != event.index {
            out.push_str(&format!("rightEvent {}\n", event.right_index));
        }
        if event.left != event.right {
            out.push_str(&format!("rightLabel {}\n", quote(&event.right)));
        }
        for field in &event.fields {
            out.push_str(&format!(
                "field {} left={} right={}\n",
                field.field,
                quote(&field.left),
                quote(&field.right)
            ));
        }
    }
    for event in &difference.moved_events {
        out.push_str(&format!(
            "movedEvent {} {} left={} right={}\n",
            event.left_index,
            event.right_index,
            quote(&event.left),
            quote(&event.right)
        ));
        for field in &event.fields {
            out.push_str(&format!(
                "movedField {} left={} right={}\n",
                field.field,
                quote(&field.left),
                quote(&field.right)
            ));
        }
    }
    for event in &difference.only_left_events {
        out.push_str(&format!(
            "onlyLeftEvent {} {}\n",
            event.index,
            quote(&event.label)
        ));
    }
    for event in &difference.only_right_events {
        out.push_str(&format!(
            "onlyRightEvent {} {}\n",
            event.index,
            quote(&event.label)
        ));
    }
    for key in &difference.only_left {
        out.push_str(&format!("onlyLeft {}\n", quote(key)));
    }
    for key in &difference.only_right {
        out.push_str(&format!("onlyRight {}\n", quote(key)));
    }
    for resource in &difference.resource_divergences {
        out.push_str(&format!("resource {}\n", quote(&resource.key)));
        for field in &resource.fields {
            out.push_str(&format!(
                "field {} left={} right={}\n",
                field.field,
                quote(&field.left),
                quote(&field.right)
            ));
        }
    }
    for content in &difference.content_divergences {
        let Some(slot) = &content.slot else {
            out.push_str(&format!(
                "content {} {} absent left={} right={}\n",
                quote(&content.key),
                content.stage,
                content.left,
                content.right
            ));
            continue;
        };
        let (first, left, right) = match content.first_difference {
            Some((offset, left, right)) => (
                offset.to_string(),
                format!("0x{left:02x}"),
                format!("0x{right:02x}"),
            ),
            None => ("-".to_owned(), content.left.clone(), content.right.clone()),
        };
        out.push_str(&format!(
            "content {} {} {} firstByte={first} left={left} right={right}",
            quote(&content.key),
            content.stage,
            quote(slot),
        ));
        if let Some(differing) = content.differing_bytes {
            out.push_str(&format!(" diffBytes={differing}"));
        }
        out.push('\n');
        if let Some(image) = &content.image {
            image_lines(
                &mut out,
                &format!("{} {} {}", quote(&content.key), content.stage, quote(slot)),
                image,
            );
        }
        if let Some(error) = &content.image_error {
            out.push_str(&format!(
                "imageError {} {} {} {}\n",
                quote(&content.key),
                content.stage,
                quote(slot),
                quote(error)
            ));
        }
    }
    out
}

pub fn replay(report: &lampas_replay::Report, capture: &Capture, output: Option<&Path>) -> String {
    let mut out = String::new();
    out.push_str(&format!("device {}\n", quote(&report.device)));
    out.push_str(&format!(
        "image {} {}x{} {} {}\n",
        report.image.raw(),
        report.width,
        report.height,
        pixel_name(report.format),
        report.aspect.name()
    ));
    out.push_str(&format!(
        "replayed submits={} cbs={}\n",
        report.submissions, report.command_buffers
    ));
    if report.secondary.total() > 0 {
        out.push_str(&format!(
            "secondary executions={} recordings={} repeated={} reused={}\n",
            report.secondary.total(),
            report.secondary.recordings(),
            report.secondary.repeated(),
            report.secondary.reused()
        ));
    }
    if report.multisample.images > 0 {
        out.push_str(&format!(
            "multisample images={} sampleLayers={}\n",
            report.multisample.images, report.multisample.sample_layers
        ));
    }
    if report.content.realms() > 0 {
        let per_realm = report
            .content
            .bytes
            .iter()
            .map(|(realm, bytes)| format!("realm{realm}={bytes}"))
            .collect::<Vec<_>>()
            .join(" ");
        out.push_str(&format!(
            "transfers realms={} bytes={} {per_realm}\n",
            report.content.realms(),
            report.content.total()
        ));
    }
    for line in &report.overrides {
        out.push_str(&format!("override {line}\n"));
    }
    match &report.comparison {
        Some(comparison) => {
            let unresolved = comparison.unresolved_differing();
            if unresolved > 0 {
                let max_difference = comparison
                    .differences
                    .iter()
                    .map(|difference| difference.max_difference)
                    .max()
                    .unwrap_or(comparison.max_difference);
                out.push_str(&format!(
                    "compare differ={}/{} max={}\n",
                    unresolved, comparison.total_bytes, max_difference
                ));
                if comparison.tolerated_bytes > 0 {
                    out.push_str(&format!(
                        "compare tolerated={}/{}\n",
                        comparison.tolerated_bytes, comparison.total_bytes
                    ));
                }
            } else if comparison.proven {
                if comparison.differing_bytes == 0 {
                    out.push_str("compare identical\n");
                } else {
                    out.push_str(&format!(
                        "compare equivalent tolerated={}/{} max={}\n",
                        comparison.tolerated_bytes,
                        comparison.total_bytes,
                        comparison.max_difference
                    ));
                }
            } else {
                out.push_str("compare unproven\n");
            }
            out.push_str(&format!(
                "compare resources={} uncovered={}\n",
                comparison.compared_resources, comparison.uncovered_resources
            ));
            if comparison.total_bytes == 0 {
                out.push_str("compare comparedBytes=0\n");
                out.push_str(
                    "w replay compared zero bytes, so nothing is proven; the warnings below name the reason\n",
                );
            }
            if comparison.end_only_resources > 0 {
                out.push_str(&format!(
                    "compare endOnly={} endOnlyBytes={}\n",
                    comparison.end_only_resources, comparison.end_only_bytes
                ));
                out.push_str(&format!(
                    "w {} resource(s) hold the frame end content only, because the capture recorded them without frame start content and the frame never uses them, so replay left them out of the comparison\n",
                    comparison.end_only_resources
                ));
            }
            if comparison.unreadable_bytes > 0 {
                out.push_str(&format!(
                    "compare unreadable={}\n",
                    comparison.unreadable_bytes
                ));
            }
            if comparison.uncovered_resources > 0 {
                out.push_str(&format!(
                    "compare uncoveredBytes={}\n",
                    comparison.uncovered_bytes
                ));
                out.push_str(&format!(
                    "w {} resource(s) hold no complete frame end content, so replay could not compare them\n",
                    comparison.uncovered_resources
                ));
            }
            if comparison.uncaptured_resources > 0 {
                out.push_str(&format!(
                    "compare uncaptured={} uncapturedBytes={}\n",
                    comparison.uncaptured_resources, comparison.uncaptured_bytes
                ));
                out.push_str(&format!(
                    "w {} resource(s) are used by the frame but the capture holds no content for them, so replay could not compare them\n",
                    comparison.uncaptured_resources
                ));
            }
            if comparison.unverified_bytes > 0 {
                out.push_str(&format!(
                    "compare unverified={}\n",
                    comparison.unverified_bytes
                ));
                out.push_str(&format!(
                    "w {} byte(s) belong to multisampled content whose capture stored fewer samples than the image holds, so those samples were not compared\n",
                    comparison.unverified_bytes
                ));
            }
            if comparison.unproven_bytes > 0 {
                out.push_str(&format!("compare unproven={}\n", comparison.unproven_bytes));
                out.push_str(&format!(
                    "w {} byte(s) have no frame start content and no write the frame replays proves their value, so they were not compared\n",
                    comparison.unproven_bytes
                ));
            }
            if comparison.discarded_bytes > 0 {
                out.push_str(&format!(
                    "compare discarded={}\n",
                    comparison.discarded_bytes
                ));
                out.push_str(&format!(
                    "w {} byte(s) belong to attachments stored with VK_ATTACHMENT_STORE_OP_DONT_CARE, whose content Vulkan leaves undefined, so replay reported them without comparing them\n",
                    comparison.discarded_bytes
                ));
            }
            if comparison.nondeterministic_bytes > 0 {
                out.push_str(&format!(
                    "compare nondeterministic={}\n",
                    comparison.nondeterministic_bytes
                ));
                out.push_str(&format!(
                    "w {} byte(s) hold query results, descriptor heap descriptors or implementation-defined acceleration structure serialization data, which are device specific or differ by construction between the captured run and replay, so those bytes were excluded from the comparison\n",
                    comparison.nondeterministic_bytes
                ));
            }
            if comparison.relocated_bytes > 0 {
                out.push_str(&format!(
                    "compare relocated={}\n",
                    comparison.relocated_bytes
                ));
                out.push_str(&format!(
                    "w {} byte(s) hold acceleration structure addresses or shader group handles, which replay relocates to its own objects, so those bytes are device specific and were not compared\n",
                    comparison.relocated_bytes
                ));
            }
            if comparison.unordered_bytes > 0 {
                out.push_str(&format!(
                    "compare unorderedBytes={}\n",
                    comparison.unordered_bytes
                ));
                out.push_str(&format!(
                    "w {} byte(s) belong to spans the frame accesses without any ordering that the capture proves, so replay reported them without comparing them\n",
                    comparison.unordered_bytes
                ));
            }
            for difference in &comparison.differences {
                let id = difference.resource.raw();
                let resource = match capture.objects.name_of(difference.resource) {
                    Some(name) => format!("#{id}({})", quote(name)),
                    None => format!("#{id}"),
                };
                out.push_str(&format!(
                    "compare resource {resource} differing={} compared={} max={} firstDifference={}\n",
                    difference.differing,
                    difference.compared,
                    difference.max_difference,
                    difference.first_difference
                ));
            }
            if let Some((resource, offset)) = comparison.first_difference {
                out.push_str(&format!(
                    "compare firstDifference=#{}@{offset}\n",
                    resource.raw()
                ));
            }
            for record in &comparison.images {
                image_lines(
                    &mut out,
                    &format!(
                        "#{} {}",
                        record.resource,
                        quote(&crate::replay_image::slot(record))
                    ),
                    &record.difference,
                );
            }
            if !comparison.unordered.is_empty() {
                out.push_str(&format!(
                    "compare unordered={}\n",
                    comparison
                        .unordered
                        .iter()
                        .map(|span| span.describe())
                        .collect::<Vec<_>>()
                        .join(",")
                ));
            }
        }
        None => match report.boundary {
            Some(_) => out.push_str("compare notApplicable boundary\n"),
            None => out.push_str("compare unavailable\n"),
        },
    }
    match &report.validation {
        Some(validation) => {
            out.push_str(&format!(
                "validate active messages={}\n",
                validation.messages.len()
            ));
            for message in &validation.messages {
                out.push_str(&format!("v {}\n", quote(message)));
            }
        }
        None => out.push_str("validate inactive\n"),
    }
    if let Some(boundary) = report.boundary {
        out.push_str(&format!("boundary {boundary}\n"));
    }
    let queries = report.queries;
    if queries.verified + queries.mismatched + queries.unavailable + queries.skipped_commands > 0 {
        out.push_str(&format!(
            "queries verified={} unavailable={} mismatched={} superseded={} notReproducible={} skippedCommands={}\n",
            queries.verified,
            queries.unavailable,
            queries.mismatched,
            queries.superseded,
            queries.not_reproducible,
            queries.skipped_commands
        ));
    }
    if let Some(path) = output {
        out.push_str(&format!("output {}\n", path.display()));
    }
    if !report.capabilities.is_empty() {
        out.push_str(&format!("capabilities {}\n", report.capabilities.len()));
        for capability in &report.capabilities {
            out.push_str(&format!(
                "capability api={} severity={} code={} capability={} subject={} requirement={} action={} message={}\n",
                capability.api.name(),
                capability.severity.name(),
                quote(capability.code),
                quote(capability.capability),
                quote(&capability.subject),
                capability.requirement.name(),
                capability.action.name(),
                quote(&capability.message)
            ));
        }
    }
    out.push_str(&format!("warnings {}\n", report.warnings.len()));
    for warning in &report.warnings {
        out.push_str(&format!("w {}\n", quote(warning)));
    }
    out
}

pub fn validation(out: &mut String, validation: Option<&lampas_replay::ValidationReport>) -> usize {
    let Some(validation) = validation else {
        return 0;
    };
    out.push_str(&format!(
        "validate active messages={}\n",
        validation.messages.len()
    ));
    for message in &validation.messages {
        out.push_str(&format!("v {}\n", quote(message)));
    }
    validation.errors()
}

pub fn profile(profile: &lampas_replay::Profile) -> String {
    lampas_query::adapter::query_report::gpu_profile_text(profile)
}

pub fn messages(messages: &lampas_replay::message::Messages) -> String {
    messages_text_kind(
        messages.event,
        messages.pipeline,
        messages.shader_object,
        messages.group,
        &messages.sites,
        &messages.records,
        messages.capacity,
        messages.truncated,
    )
}

pub fn messages_text(
    event: u32,
    pipeline: lampas_core::ObjectId,
    sites: &[lampas_shader::message::MessageSite],
    records: &[lampas_shader::message::Message],
    capacity: u32,
    truncated: bool,
) -> String {
    messages_text_kind(
        event, pipeline, false, None, sites, records, capacity, truncated,
    )
}

fn messages_text_kind(
    event: u32,
    pipeline: lampas_core::ObjectId,
    shader_object: bool,
    group: Option<u32>,
    sites: &[lampas_shader::message::MessageSite],
    records: &[lampas_shader::message::Message],
    capacity: u32,
    truncated: bool,
) -> String {
    let group = group
        .map(|index| format!(" group={index}"))
        .unwrap_or_default();
    let mut out = if shader_object {
        format!(
            "messages event={} shaderObject={}{group} sites={} count={} capacity={} truncated {}\n",
            event,
            pipeline,
            sites.len(),
            records.len(),
            capacity,
            flag(truncated),
        )
    } else {
        format!(
            "messages event={} pipeline={}{group} sites={} count={} capacity={} truncated {}\n",
            event,
            pipeline,
            sites.len(),
            records.len(),
            capacity,
            flag(truncated),
        )
    };
    for (index, message) in records.iter().enumerate() {
        let source = sites
            .get(message.site as usize)
            .and_then(|site| site.source.as_ref())
            .map(|location| format!(" source={}", location.text()))
            .unwrap_or_default();
        out.push_str(&format!(
            "message {} site={} stage={} {}{source} text={}\n",
            index + 1,
            message.site,
            message.stage.name(),
            message.invocation.describe(),
            quote(&message.text),
        ));
    }
    out
}

pub fn shader_trace(trace: &lampas_replay::trace::Trace) -> String {
    shader_trace_filtered(trace, &[])
}

pub fn shader_trace_filtered(
    trace: &lampas_replay::trace::Trace,
    filters: &[lampas_shader::debug::SourceFilter],
) -> String {
    use lampas_shader::trace::TraceEvent;
    let group = trace
        .group
        .map(|index| format!(" group {index}"))
        .unwrap_or_default();
    let records: Vec<&lampas_shader::trace::TraceRecord> = trace
        .records
        .iter()
        .filter(|record| {
            if filters.is_empty() {
                return true;
            }
            match &record.event {
                TraceEvent::Point { point, .. } => trace
                    .points
                    .get(*point as usize)
                    .and_then(|point| point.source.as_ref())
                    .is_some_and(|source| filters.iter().any(|filter| filter.matches(source))),
                TraceEvent::Barrier { .. } => true,
            }
        })
        .collect();
    let workgroup = trace.scope.workgroup();
    let simulation = trace.simulate();
    let mut out = if let Some(workgroup) = workgroup {
        let phases = simulation
            .as_ref()
            .map_or(0, |simulation| simulation.phases.len());
        let consistent = simulation
            .as_ref()
            .is_some_and(|simulation| simulation.consistent);
        let invocations = simulation
            .as_ref()
            .map_or(0, |simulation| simulation.invocations.len());
        let header = format!(
            "stage {}{group} scope workgroup={},{},{} invocations {invocations} phases {phases} consistent {} records {} capacity {} truncated {}",
            trace.stage.name(),
            workgroup[0],
            workgroup[1],
            workgroup[2],
            flag(consistent),
            records.len(),
            trace.capacity,
            flag(trace.truncated),
        );
        if trace.shader_object {
            format!("trace shaderObject {} {header}\n", trace.pipeline)
        } else {
            format!(
                "trace pipeline {} shader {} {header}\n",
                trace.pipeline, trace.shader
            )
        }
    } else if trace.shader_object {
        format!(
            "trace shaderObject {} stage {}{group} invocation {} records {} capacity {} truncated {}\n",
            trace.pipeline,
            trace.stage.name(),
            trace
                .scope
                .invocation()
                .map(|invocation| invocation.describe())
                .unwrap_or_default(),
            records.len(),
            trace.capacity,
            flag(trace.truncated),
        )
    } else {
        format!(
            "trace pipeline {} shader {} stage {}{group} invocation {} records {} capacity {} truncated {}\n",
            trace.pipeline,
            trace.shader,
            trace.stage.name(),
            trace
                .scope
                .invocation()
                .map(|invocation| invocation.describe())
                .unwrap_or_default(),
            records.len(),
            trace.capacity,
            flag(trace.truncated),
        )
    };
    if let Some(simulation) = &simulation {
        for subgroup in &simulation.subgroups {
            let lanes = subgroup
                .lanes
                .iter()
                .map(|(invocation, lane)| format!("{invocation}:{lane}"))
                .collect::<Vec<_>>()
                .join(",");
            out.push_str(&format!(
                "simulation subgroup {} lanes {} operations {} verified {} consistent {}\n",
                subgroup.id,
                lanes,
                subgroup.operations,
                subgroup.verified,
                flag(subgroup.consistent)
            ));
        }
        for diagnostic in &simulation.diagnostics {
            out.push_str(&format!("simulation diagnostic {diagnostic}\n"));
        }
    }
    let multi = workgroup.is_some();
    for (ordinal, record) in records.iter().enumerate() {
        let prefix = if multi {
            format!("{} inv{}", ordinal + 1, record.invocation.unwrap_or(0))
        } else {
            (ordinal + 1).to_string()
        };
        match &record.event {
            TraceEvent::Point { point, values } => {
                let point = &trace.points[*point as usize];
                let values = values.iter().map(trace_value).collect::<Vec<_>>().join(",");
                let location = point
                    .source
                    .as_ref()
                    .map(|location| format!("{} ", location.text()))
                    .unwrap_or_default();
                let mut attributes = String::new();
                if point.memory != lampas_shader::trace::TraceMemory::Register {
                    attributes.push_str(&format!(" memory={}", point.memory.name()));
                }
                if point.access != lampas_shader::trace::TraceAccess::Value {
                    attributes.push_str(&format!(" access={}", point.access.name()));
                }
                out.push_str(&format!(
                    "{prefix} {location}{} => {values}{attributes}\n",
                    point.instruction
                ));
            }
            TraceEvent::Barrier { kind, signature } => {
                let details = if *signature == lampas_shader::trace::BarrierSignature::default() {
                    String::new()
                } else {
                    format!(
                        " execution={:?} memory={:?} semantics={:#x}",
                        signature.execution_scope, signature.memory_scope, signature.semantics
                    )
                };
                out.push_str(&format!("{prefix} barrier {}{details}\n", kind.name()));
            }
        }
    }
    out
}

fn trace_value(value: &lampas_shader::trace::ScalarValue) -> String {
    use lampas_shader::trace::ScalarValue;
    match value {
        ScalarValue::Bool(value) => value.to_string(),
        ScalarValue::Int16(value) => value.to_string(),
        ScalarValue::Uint16(value) => value.to_string(),
        ScalarValue::Int32(value) => value.to_string(),
        ScalarValue::Uint32(value) => value.to_string(),
        ScalarValue::Float16(value) => value.to_string(),
        ScalarValue::Float32(value) => value.to_string(),
        ScalarValue::Int64(value) => value.to_string(),
        ScalarValue::Uint64(value) => value.to_string(),
        ScalarValue::Float64(value) => value.to_string(),
    }
}

pub fn minimize(outcome: &lampas_minimize::Outcome, notes: &[String]) -> String {
    let mut out = String::new();
    out.push_str(&format!(
        "minimized {}
",
        outcome.path.display()
    ));
    out.push_str(&format!(
        "recordings {}/{}
",
        outcome.progress.kept, outcome.progress.total
    ));
    out.push_str(&format!(
        "commands {}/{}
",
        outcome.progress.units_kept, outcome.progress.units_total
    ));
    out.push_str(&format!(
        "bytes {} of {}
",
        bytes(outcome.progress.bytes),
        bytes(outcome.progress.original_bytes)
    ));
    out.push_str(&format!(
        "iterations {}
",
        outcome.progress.iterations
    ));
    for line in notes.iter().chain(outcome.progress.log.iter()) {
        out.push_str(&format!(
            "note {}
",
            quote(line)
        ));
    }
    out
}
