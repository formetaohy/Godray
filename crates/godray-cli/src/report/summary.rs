use super::*;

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
    fact("origin", capture.environment.describe());
    if let Some(info) = &capture.info {
        fact("tool", format!("godray {}", info.tool_version));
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
                    names::image_usage(u64::from(entry.usage)),
                    names::image_create(u64::from(entry.flags)),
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
            godray_model::vulkan::InternalHandleTarget::PhysicalDevice(index) => {
                format!("physical={index}")
            }
            godray_model::vulkan::InternalHandleTarget::Device(index) => format!("device={index}"),
            godray_model::vulkan::InternalHandleTarget::Queue(id) => format!("queue={id}"),
            godray_model::vulkan::InternalHandleTarget::CommandBuffer(id) => {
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
    let mut event_detail = vec![
        ("draw", stats.draws),
        ("dispatch", stats.dispatches),
        ("copy", stats.copies),
        ("clear", stats.clears),
        ("pass", stats.passes),
        ("barrier", stats.barriers),
        ("query", stats.queries),
        ("marker", stats.markers),
    ]
    .into_iter()
    .filter(|(_, count)| *count > 0)
    .map(|(name, count)| format!("{name}={count}"))
    .collect::<Vec<_>>();
    event_detail.insert(0, stats.events.to_string());
    fact("events", event_detail.join(" "));
    let mut counts: BTreeMap<&'static str, usize> = BTreeMap::new();
    for entry in capture.objects.iter() {
        *counts.entry(entry.object.kind().name()).or_insert(0) += 1;
    }
    let mut objects = vec![capture.objects.len().to_string()];
    for (kind, count) in &counts {
        objects.push(format!("{}={count}", kind.replace(' ', "_")));
    }
    fact("objects", objects.join(" "));
    let shader_count = capture.objects.count_of(godray_core::ObjectKind::Shader);
    if shader_count > 0 {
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
            format!("{shader_count} {}", bytes(shader_bytes as u64)),
        );
    }
    if capture.content_count() > 0 || capture.content_bytes() > 0 {
        fact(
            "content",
            format!(
                "{} start={} end={} size={}",
                capture.content_count(),
                capture.content_stage_count(godray_model::vulkan::ContentStage::Start),
                capture.content_stage_count(godray_model::vulkan::ContentStage::End),
                bytes(capture.content_bytes())
            ),
        );
    }
    let content_stats = capture.content_capture_stats();
    if content_stats != godray_model::ContentCaptureStats::default() {
        fact("contentCapture", content_stats.summary());
    }
    let stream = capture.stats.stream;
    if stream.dedup_blocks > 0
        || stream.dedup_references > 0
        || stream.dedup_raw_bytes > 0
        || stream.dedup_stored_bytes > 0
        || stream.dedup_reused_blocks > 0
    {
        fact(
            "contentDedup",
            stream.dedup_summary(capture.content_bytes()),
        );
    }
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
    if submissions > 0 || presents > 0 {
        fact("submits", format!("{submissions} presents={presents}"));
    }
    if !capture.warnings.is_empty() {
        fact("warnings", capture.warnings.len().to_string());
        for warning in &capture.warnings {
            fact("w", quote(warning));
        }
    }
    out
}
