use std::fmt::Write as _;

use godray_direct3d::dxdmp as dump;
use godray_model::direct3d::{D3dAutoBreadcrumb, D3dDredAllocation, D3dFaultReport, D3dPageFault};
use serde::Serialize;

use super::fault::{self, FaultReportView};
use crate::adapter::format::quote;
use crate::adapter::names;

const FILETIME_UNIX_EPOCH: u64 = 116_444_736_000_000_000;

fn filetime_unix_seconds(filetime: u64) -> Option<u64> {
    filetime
        .checked_sub(FILETIME_UNIX_EPOCH)
        .map(|ticks| ticks / 10_000_000)
}

fn device_error_name(value: u32) -> &'static str {
    match value {
        0 => "none",
        7 => "device-hung",
        9 => "page-fault",
        0x8800_0000 => "unknown",
        _ => "unknown",
    }
}

fn live_debugging_name(value: u32) -> &'static str {
    match value {
        0 => "not-done",
        1 => "done",
        _ => "unknown",
    }
}

fn dred_version_name(value: u32) -> &'static str {
    match value {
        1 => "1.0",
        2 => "1.1",
        3 => "1.2",
        4 => "1.3",
        _ => "unknown",
    }
}

fn resource_heap_type_name(value: u32) -> &'static str {
    match value {
        0 => "placed",
        1 => "committed",
        2 => "api-heap",
        3 => "reserved",
        4 => "placed-texture",
        _ => "unknown",
    }
}

fn resource_dimension_name(value: u32) -> &'static str {
    match value {
        0 => "unknown",
        1 => "buffer",
        2 => "texture1d",
        3 => "texture2d",
        4 => "texture3d",
        _ => "unknown",
    }
}

fn descriptor_heap_type_name(value: u32) -> &'static str {
    match value {
        0 => "cbv-srv-uav",
        1 => "sampler",
        2 => "rtv",
        3 => "dsv",
        _ => "unknown",
    }
}

fn command_list_type_name(value: u32) -> &'static str {
    match value {
        0 => "direct",
        1 => "bundle",
        2 => "compute",
        3 => "copy",
        4 => "video-decode",
        5 => "video-process",
        6 => "video-encode",
        _ => "unknown",
    }
}

fn heap_type_name(value: u32) -> &'static str {
    match value {
        1 => "default",
        2 => "upload",
        3 => "readback",
        4 => "custom",
        5 => "gpu-upload",
        _ => "unknown",
    }
}

fn cpu_page_property_name(value: u32) -> &'static str {
    match value {
        0 => "unknown",
        1 => "not-available",
        2 => "write-combine",
        3 => "write-back",
        _ => "unknown",
    }
}

fn memory_pool_name(value: u32) -> &'static str {
    match value {
        0 => "unknown",
        1 => "l0",
        2 => "l1",
        _ => "unknown",
    }
}

fn generic_object_type_name(value: u32) -> &'static str {
    match value {
        0 => "graphics-command-queue",
        1 => "command-allocator",
        2 => "pipeline-state",
        3 => "graphics-command-list",
        4 => "video-decode-command-list",
        5 => "resource",
        6 => "descriptor-heap",
        7 => "root-signature",
        8 => "heap",
        9 => "fence",
        10 => "query-heap",
        11 => "command-signature",
        12 => "pipeline-library",
        13 => "video-decoder",
        14 => "video-decode-command-queue",
        15 => "video-processor",
        16 => "video-process-command-list",
        17 => "video-process-command-queue",
        18 => "crypto-session",
        19 => "crypto-session-policy",
        20 => "protected-resource-session",
        21 => "video-decoder-heap",
        22 => "state-object",
        23 => "meta-command",
        24 => "lifetime-tracker",
        25 => "tracked-workload",
        26 => "video-encode-command-list",
        27 => "video-encode-command-queue",
        28 => "video-motion-estimator",
        29 => "video-motion-vector-heap",
        30 => "video-extension-command",
        31 => "shader-cache-session",
        32 => "video-encoder",
        33 => "video-encoder-heap",
        34 => "software-command-queue",
        _ => "unknown",
    }
}

fn state_object_type_name(value: u32) -> &'static str {
    match value {
        0 => "collection",
        3 => "raytracing-pipeline",
        4 => "executable",
        u32::MAX => "unknown",
        _ => "unknown",
    }
}

fn name_text(name: &Option<String>) -> String {
    quote(name.as_deref().unwrap_or(""))
}

fn dump_fault_report(data: &dump::DxDump) -> Option<D3dFaultReport> {
    let info = data.dred.as_ref();
    if info.is_none()
        && data.breadcrumbs.is_empty()
        && data.page_fault.is_none()
        && data.existing_allocations.is_empty()
        && data.freed_allocations.is_empty()
    {
        return None;
    }
    let breadcrumbs = data
        .breadcrumbs
        .iter()
        .map(|breadcrumb| D3dAutoBreadcrumb {
            command_list: breadcrumb.command_list.clone().unwrap_or_default(),
            command_queue: breadcrumb.command_queue.clone().unwrap_or_default(),
            breadcrumb_count: breadcrumb.breadcrumb_count,
            last_breadcrumb: breadcrumb.last_breadcrumb,
            operations: breadcrumb.operations.clone(),
        })
        .collect();
    let allocations = |nodes: &[dump::AllocationNode]| {
        nodes
            .iter()
            .map(|node| D3dDredAllocation {
                name: node.name.clone().unwrap_or_default(),
                allocation_type: node.allocation_type,
            })
            .collect::<Vec<_>>()
    };
    let page_fault = (data.page_fault.is_some()
        || !data.existing_allocations.is_empty()
        || !data.freed_allocations.is_empty())
    .then(|| D3dPageFault {
        address: data.page_fault.as_ref().map_or(0, |fault| fault.address),
        flags: data.page_fault.as_ref().map_or(0, |fault| fault.flags),
        existing_allocations: allocations(&data.existing_allocations),
        recent_freed_allocations: allocations(&data.freed_allocations),
    });
    Some(D3dFaultReport {
        frame: None,
        event: None,
        operation: "DxDump".to_owned(),
        reason: info.map_or(0, |info| info.device_removed_reason),
        device_state: info.map_or(0, |info| info.device_state),
        breadcrumbs,
        page_fault,
        debug_messages: Vec::new(),
        call_stack: Default::default(),
    })
}

pub fn dump_text(data: &dump::DxDump) -> String {
    let mut out = String::new();
    let header = &data.header;
    let creation_unix = filetime_unix_seconds(header.creation_time);
    let _ = writeln!(
        out,
        "dump version={} guid={} deviceError={} description={} creationTime={} creationUnixSeconds={} uploadedToWatson={} liveDebugging={} processId={} kernelModeDeviceHandle=0x{:x} wnfChangeStamp={} sections={} strings={}",
        header.version,
        header.guid,
        header.device_error_code,
        device_error_name(header.device_error_code),
        header.creation_time,
        creation_unix.map_or_else(|| "-".to_owned(), |value| value.to_string()),
        header.uploaded_to_watson,
        live_debugging_name(header.live_debugging_end_status),
        header.process_id,
        header.kernel_mode_device_handle,
        header.wnf_change_stamp,
        data.sections.len(),
        data.strings.len()
    );
    for (index, section) in data.sections.iter().enumerate() {
        let _ = writeln!(
            out,
            "dump-section index={index} kind={} offset={} size={}",
            section.kind, section.offset, section.size
        );
    }
    if let Some(application) = &data.application {
        let _ = writeln!(
            out,
            "dump-application exe={} name={} version={} engine={} engineVersion={} appId={}",
            name_text(&application.exe_filename),
            name_text(&application.name),
            application.version,
            name_text(&application.engine_name),
            application.engine_version,
            application.app_id
        );
    }
    if let Some(caps) = &data.caps {
        let _ = writeln!(
            out,
            "dump-caps supportedByOs={} tier={} optionsMask=0x{:x} driverOptions=0x{:x} supportedByKmd={}",
            caps.supported_by_os,
            caps.driver_tier,
            caps.driver_options_mask,
            caps.driver_options,
            caps.supported_by_kmd
        );
    }
    if let Some(configuration) = &data.device_configuration {
        let _ = writeln!(
            out,
            "dump-configuration flags=0x{:x} gpuBasedValidationFlags=0x{:x} sdkVersion={} experimentalFeatures={}",
            configuration.flags,
            configuration.gpu_based_validation_flags,
            configuration.sdk_version,
            configuration.num_enabled_experimental_features
        );
    }
    if let Some(adapter) = &data.adapter {
        let _ = writeln!(
            out,
            "dump-adapter name={} vendorId=0x{:04x} deviceId=0x{:04x} subSysId=0x{:08x} revision={} dedicatedVideoMemory={} dedicatedSystemMemory={} sharedSystemMemory={} luid=0x{:x} flags=0x{:x} graphicsPreemption={} computePreemption={} driverVersion=0x{:016x} dedicatedUsed={} dedicatedBudget={} systemUsed={} systemBudget={} minFeatureLevel=0x{:x}",
            quote(&adapter.name),
            adapter.vendor_id,
            adapter.device_id,
            adapter.subsys_id,
            adapter.revision,
            adapter.dedicated_video_memory,
            adapter.dedicated_system_memory,
            adapter.shared_system_memory,
            adapter.luid,
            adapter.flags,
            adapter.graphics_preemption,
            adapter.compute_preemption,
            adapter.driver_version,
            adapter.dedicated_used,
            adapter.dedicated_budget,
            adapter.system_used,
            adapter.system_budget,
            adapter.minimum_feature_level
        );
    }
    if let Some(os) = &data.os {
        let _ = write!(
            out,
            "dump-os major={} minor={} build={} platformId={} servicePack={}.{} suiteMask=0x{:x} productType={} productEdition={} developerMode={} description={}",
            os.major_version,
            os.minor_version,
            os.build_number,
            os.platform_id,
            os.service_pack_major,
            os.service_pack_minor,
            os.suite_mask,
            os.product_type,
            os.product_edition,
            os.developer_mode_enabled,
            name_text(&os.description)
        );
        if let Some(revision) = os.update_build_revision {
            let _ = write!(out, " updateBuildRevision={revision}");
        }
        out.push('\n');
    }
    if let Some(memory) = &data.system_memory {
        let _ = writeln!(
            out,
            "dump-memory totalPhysical={} availablePhysical={} totalPageFile={} availablePageFile={} totalVirtual={} availableVirtual={} load={} type={} speed={}",
            memory.total_physical_memory,
            memory.available_physical_memory,
            memory.total_page_file,
            memory.available_page_file,
            memory.total_virtual_memory,
            memory.available_virtual_memory,
            memory.memory_load,
            memory.memory_type,
            memory.memory_speed_mts
        );
    }
    if let Some(cpu) = &data.cpu {
        let _ = writeln!(
            out,
            "dump-cpu packages={} architecture={} logical={} pageSize={} virtualization={} timestampFrequency={}",
            cpu.processor_package_count,
            cpu.processor_architecture,
            cpu.total_logical_processors,
            cpu.page_size,
            cpu.virtualization_enabled,
            cpu.timestamp_clock_frequency_hz
        );
        for (index, package) in cpu.packages.iter().enumerate() {
            let _ = writeln!(
                out,
                "dump-cpu-package index={index} processor={} physicalCores={} logicalCores={} maxClockMhz={} name={} vendor={} device={}",
                package.processor_index,
                package.physical_core_count,
                package.logical_core_count,
                package.max_clock_mhz,
                name_text(&package.processor_name),
                name_text(&package.vendor_string),
                name_text(&package.device_string)
            );
        }
    }
    let report = dump_fault_report(data);
    if let Some(info) = &data.dred {
        let _ = writeln!(
            out,
            "dump-dred version={}({}) deviceState={} reason=0x{:08x} description={}",
            info.version,
            dred_version_name(info.version),
            fault::device_state_name(info.device_state),
            info.device_removed_reason as u32,
            fault::reason_name(info.device_removed_reason)
        );
    }
    if let Some(report) = &report {
        out.push_str(&fault::fault_report_text(std::slice::from_ref(report)));
        for (breadcrumb_index, breadcrumb) in data.breadcrumbs.iter().enumerate() {
            for (context_index, context) in breadcrumb.contexts.iter().enumerate() {
                let _ = writeln!(
                    out,
                    "fault-breadcrumb-context fault=0 breadcrumb={breadcrumb_index} index={context_index} breadcrumbIndex={} context={}",
                    context.index,
                    name_text(&context.context)
                );
            }
        }
    }
    for (index, entry) in data.journal.iter().enumerate() {
        let _ = write!(
            out,
            "dump-journal index={index} code={} thread={} tick={} stack=0x{:x},0x{:x},0x{:x} entryPoint=0x{:x} caller=0x{:x}",
            entry.code,
            entry.thread_id,
            entry.tick_count,
            entry.stack_capture_address[0],
            entry.stack_capture_address[1],
            entry.stack_capture_address[2],
            entry.entry_point_address,
            entry.caller_address
        );
        if let Some(message) = &entry.message {
            let _ = write!(out, " message={}", quote(message));
        }
        out.push('\n');
    }
    for (index, annotation) in data.annotations.iter().enumerate() {
        let _ = writeln!(
            out,
            "dump-annotation index={index} id={} metadata={} type={}",
            annotation.id, annotation.metadata, annotation.annotation_type
        );
    }
    for (index, blob) in data.annotation_data.iter().enumerate() {
        let _ = writeln!(
            out,
            "dump-annotation-data index={index} id={} size={}",
            blob.id, blob.size
        );
    }
    for (index, map) in data.annotation_maps.iter().enumerate() {
        let _ = writeln!(
            out,
            "dump-annotation-map index={index} kind={} ddiHandle=0x{:x} ids={}",
            map.kind.name(),
            map.ddi_handle,
            map.annotation_ids
                .iter()
                .map(u64::to_string)
                .collect::<Vec<_>>()
                .join(",")
        );
    }
    for (index, blob) in data.blobs.iter().enumerate() {
        let _ = writeln!(
            out,
            "dump-blob index={index} kind={} key={} size={}",
            blob.kind.name(),
            blob.key,
            blob.size
        );
    }
    for (index, device) in data.objects.devices.iter().enumerate() {
        let _ = writeln!(
            out,
            "dump-device index={index} minFeatureLevel=0x{:x} name={}",
            device.minimum_feature_level,
            name_text(&device.name)
        );
    }
    for (index, resource) in data.objects.resources.iter().enumerate() {
        let _ = writeln!(
            out,
            "dump-resource index={index} address=0x{:x} name={} ddiHandle=0x{:x} gpuVirtualAddress=0x{:x} heapAddress=0x{:x} heapType={} dimension={} width={} height={} depthOrArraySize={} mipLevels={} format={} sampleCount={} sampleQuality={} layout={} flags=0x{:x} layoutGuid={}",
            resource.address,
            name_text(&resource.name),
            resource.ddi_handle,
            resource.gpu_virtual_address,
            resource.heap_address,
            resource_heap_type_name(resource.heap_type),
            resource_dimension_name(resource.dimension),
            resource.width,
            resource.height,
            resource.depth_or_array_size,
            resource.mip_levels,
            names::dxgi_format(resource.format),
            resource.sample_count,
            resource.sample_quality,
            resource.layout,
            resource.flags,
            resource.layout_guid
        );
    }
    for (index, root_signature) in data.objects.root_signatures.iter().enumerate() {
        let _ = writeln!(
            out,
            "dump-root-signature index={index} address=0x{:x} name={} ddiHandle=0x{:x} offset={} size={}",
            root_signature.address,
            name_text(&root_signature.name),
            root_signature.ddi_handle,
            root_signature.offset,
            root_signature.size
        );
    }
    for (index, heap) in data.objects.descriptor_heaps.iter().enumerate() {
        let _ = writeln!(
            out,
            "dump-descriptor-heap index={index} address=0x{:x} name={} ddiHandle=0x{:x} type={} numDescriptors={} flags=0x{:x} nodeMask=0x{:x}",
            heap.address,
            name_text(&heap.name),
            heap.ddi_handle,
            descriptor_heap_type_name(heap.heap_type),
            heap.num_descriptors,
            heap.flags,
            heap.node_mask
        );
    }
    for (index, heap) in data.objects.heaps.iter().enumerate() {
        let _ = writeln!(
            out,
            "dump-heap index={index} address=0x{:x} name={} ddiHandle=0x{:x} sizeInBytes={} heapType={} cpuPageProperty={} memoryPool={} creationNodeMask=0x{:x} visibleNodeMask=0x{:x} alignment={} flags=0x{:x}",
            heap.address,
            name_text(&heap.name),
            heap.ddi_handle,
            heap.size_in_bytes,
            heap_type_name(heap.heap_type),
            cpu_page_property_name(heap.cpu_page_property),
            memory_pool_name(heap.memory_pool),
            heap.creation_node_mask,
            heap.visible_node_mask,
            heap.alignment,
            heap.flags
        );
    }
    for (index, fence) in data.objects.fences.iter().enumerate() {
        let _ = writeln!(
            out,
            "dump-fence index={index} address=0x{:x} name={} ddiHandle=0x{:x} flags=0x{:x} completedValue={}",
            fence.address,
            name_text(&fence.name),
            fence.ddi_handle,
            fence.flags,
            fence.completed_value
        );
    }
    for (index, queue) in data.objects.command_queues.iter().enumerate() {
        let _ = writeln!(
            out,
            "dump-command-queue index={index} address=0x{:x} name={} ddiHandle=0x{:x} type={} priority={} flags=0x{:x} nodeMask=0x{:x}",
            queue.address,
            name_text(&queue.name),
            queue.ddi_handle,
            command_list_type_name(queue.queue_type),
            queue.priority,
            queue.flags,
            queue.node_mask
        );
    }
    for (index, list) in data.objects.command_lists.iter().enumerate() {
        let _ = writeln!(
            out,
            "dump-command-list index={index} address=0x{:x} name={} ddiHandle=0x{:x} type={} nodeMask=0x{:x}",
            list.address,
            name_text(&list.name),
            list.ddi_handle,
            command_list_type_name(list.list_type),
            list.node_mask
        );
    }
    for (index, allocator) in data.objects.command_allocators.iter().enumerate() {
        let _ = writeln!(
            out,
            "dump-command-allocator index={index} address=0x{:x} name={} ddiHandle=0x{:x} type={}",
            allocator.address,
            name_text(&allocator.name),
            allocator.ddi_handle,
            command_list_type_name(allocator.list_type)
        );
    }
    for (index, pipeline) in data.objects.legacy_pipelines.iter().enumerate() {
        let _ = writeln!(
            out,
            "dump-pipeline index={index} kind=legacy address=0x{:x} name={} ddiHandle=0x{:x} subobjects={} subobjectOffset={} subobjectSize={}",
            pipeline.address,
            name_text(&pipeline.name),
            pipeline.ddi_handle,
            pipeline.subobject_count,
            pipeline.subobject_offset,
            pipeline.subobject_size
        );
    }
    for (index, pipeline) in data.objects.state_objects.iter().enumerate() {
        let _ = writeln!(
            out,
            "dump-pipeline index={index} kind=state-object address=0x{:x} name={} ddiHandle=0x{:x} type={} subobjects={} subobjectOffset={} subobjectSize={}",
            pipeline.address,
            name_text(&pipeline.name),
            pipeline.ddi_handle,
            state_object_type_name(pipeline.object_type),
            pipeline.subobject_count,
            pipeline.subobject_offset,
            pipeline.subobject_size
        );
    }
    for (index, object) in data.objects.generics.iter().enumerate() {
        let _ = writeln!(
            out,
            "dump-object index={index} address=0x{:x} name={} type={}",
            object.address,
            name_text(&object.name),
            generic_object_type_name(object.object_type)
        );
    }
    for (index, memory) in data.unknown_memory.iter().enumerate() {
        let _ = writeln!(
            out,
            "dump-memory-section index={index} type={} key={} size={}",
            memory.mem_type, memory.key, memory.size
        );
    }
    out
}
#[derive(Clone, Debug, Serialize)]
pub struct DxDumpView {
    pub header: HeaderView,
    pub sections: Vec<SectionView>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub application: Option<ApplicationView>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub caps: Option<CapsView>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub device_configuration: Option<DeviceConfigurationView>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub adapter: Option<AdapterView>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub os: Option<OsView>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub system_memory: Option<SystemMemoryView>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cpu: Option<CpuView>,
    pub faults: Vec<FaultReportView>,
    pub journal: Vec<JournalView>,
    pub annotations: Vec<AnnotationView>,
    pub annotation_data: Vec<AnnotationBlobView>,
    pub annotation_maps: Vec<AnnotationMapView>,
    pub blobs: Vec<BlobView>,
    pub objects: ObjectsView,
    pub unknown_memory: Vec<MemorySectionView>,
}

#[derive(Clone, Debug, Serialize)]
pub struct HeaderView {
    pub version: u32,
    pub guid: String,
    pub device_error_code: u32,
    pub device_error_name: &'static str,
    pub creation_time: u64,
    pub creation_unix_seconds: Option<u64>,
    pub uploaded_to_watson: bool,
    pub live_debugging_end_status: u32,
    pub live_debugging_name: &'static str,
    pub process_id: u32,
    pub kernel_mode_device_handle: u32,
    pub wnf_change_stamp: u32,
}

#[derive(Clone, Debug, Serialize)]
pub struct SectionView {
    pub kind: String,
    pub offset: u64,
    pub size: u64,
}

#[derive(Clone, Debug, Serialize)]
pub struct ApplicationView {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exe_filename: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub version: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub engine_name: Option<String>,
    pub engine_version: String,
    pub app_id: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct CapsView {
    pub supported_by_os: bool,
    pub driver_tier: u32,
    pub driver_options_mask: u32,
    pub driver_options: u32,
    pub supported_by_kmd: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct DeviceConfigurationView {
    pub flags: u32,
    pub gpu_based_validation_flags: u32,
    pub sdk_version: u32,
    pub num_enabled_experimental_features: u32,
}

#[derive(Clone, Debug, Serialize)]
pub struct AdapterView {
    pub name: String,
    pub vendor_id: u32,
    pub device_id: u32,
    pub subsys_id: u32,
    pub revision: u32,
    pub dedicated_video_memory: u64,
    pub dedicated_system_memory: u64,
    pub shared_system_memory: u64,
    pub luid: u64,
    pub flags: u32,
    pub graphics_preemption: u32,
    pub compute_preemption: u32,
    pub driver_version: u64,
    pub dedicated_used: u64,
    pub dedicated_budget: u64,
    pub system_used: u64,
    pub system_budget: u64,
    pub minimum_feature_level: u32,
}

#[derive(Clone, Debug, Serialize)]
pub struct OsView {
    pub major_version: u32,
    pub minor_version: u32,
    pub build_number: u32,
    pub platform_id: u32,
    pub service_pack_major: u16,
    pub service_pack_minor: u16,
    pub suite_mask: u16,
    pub product_type: u8,
    pub product_edition: u32,
    pub developer_mode_enabled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub update_build_revision: Option<u32>,
}

#[derive(Clone, Debug, Serialize)]
pub struct SystemMemoryView {
    pub total_physical_memory: u64,
    pub available_physical_memory: u64,
    pub total_page_file: u64,
    pub available_page_file: u64,
    pub total_virtual_memory: u64,
    pub available_virtual_memory: u64,
    pub memory_load: u32,
    pub memory_type: u16,
    pub memory_speed_mts: u16,
}

#[derive(Clone, Debug, Serialize)]
pub struct CpuPackageView {
    pub processor_index: u32,
    pub physical_core_count: u32,
    pub logical_core_count: u32,
    pub max_clock_mhz: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub processor_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vendor_string: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub device_string: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct CpuView {
    pub processor_package_count: u32,
    pub processor_architecture: u32,
    pub total_logical_processors: u32,
    pub page_size: u32,
    pub virtualization_enabled: bool,
    pub timestamp_clock_frequency_hz: u64,
    pub packages: Vec<CpuPackageView>,
}

#[derive(Clone, Debug, Serialize)]
pub struct JournalView {
    pub code: u32,
    pub thread_id: u32,
    pub tick_count: u32,
    pub stack_capture_address: [u64; 3],
    pub entry_point_address: u64,
    pub caller_address: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct AnnotationView {
    pub id: u64,
    pub metadata: u32,
    pub annotation_type: u8,
}

#[derive(Clone, Debug, Serialize)]
pub struct AnnotationBlobView {
    pub id: u64,
    pub size: u64,
}

#[derive(Clone, Debug, Serialize)]
pub struct AnnotationMapView {
    pub kind: &'static str,
    pub ddi_handle: u64,
    pub annotation_ids: Vec<u64>,
}

#[derive(Clone, Debug, Serialize)]
pub struct BlobView {
    pub kind: &'static str,
    pub key: u64,
    pub size: u64,
}

#[derive(Clone, Debug, Serialize)]
pub struct MemorySectionView {
    pub mem_type: String,
    pub key: u64,
    pub size: u64,
}

#[derive(Clone, Debug, Serialize)]
pub struct ObjectsView {
    pub devices: Vec<DeviceSnapshotView>,
    pub resources: Vec<ResourceSnapshotView>,
    pub root_signatures: Vec<RootSignatureSnapshotView>,
    pub descriptor_heaps: Vec<DescriptorHeapSnapshotView>,
    pub heaps: Vec<HeapSnapshotView>,
    pub fences: Vec<FenceSnapshotView>,
    pub command_queues: Vec<CommandQueueSnapshotView>,
    pub command_lists: Vec<CommandListSnapshotView>,
    pub command_allocators: Vec<CommandAllocatorSnapshotView>,
    pub generics: Vec<GenericObjectSnapshotView>,
    pub legacy_pipelines: Vec<PipelineSnapshotView>,
    pub state_objects: Vec<PipelineSnapshotView>,
}

#[derive(Clone, Debug, Serialize)]
pub struct DeviceSnapshotView {
    pub minimum_feature_level: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct ResourceSnapshotView {
    pub address: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub ddi_handle: u64,
    pub gpu_virtual_address: u64,
    pub heap_address: u64,
    pub heap_type: u32,
    pub heap_type_name: &'static str,
    pub dimension: u32,
    pub dimension_name: &'static str,
    pub width: u64,
    pub height: u32,
    pub depth_or_array_size: u16,
    pub mip_levels: u16,
    pub format: String,
    pub sample_count: u32,
    pub sample_quality: u32,
    pub layout: u32,
    pub flags: u32,
    pub layout_guid: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct RootSignatureSnapshotView {
    pub address: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub ddi_handle: u64,
    pub offset: u64,
    pub size: u64,
}

#[derive(Clone, Debug, Serialize)]
pub struct DescriptorHeapSnapshotView {
    pub address: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub ddi_handle: u64,
    pub heap_type: u32,
    pub heap_type_name: &'static str,
    pub num_descriptors: u32,
    pub flags: u32,
    pub node_mask: u32,
}

#[derive(Clone, Debug, Serialize)]
pub struct HeapSnapshotView {
    pub address: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub ddi_handle: u64,
    pub size_in_bytes: u64,
    pub heap_type: u32,
    pub heap_type_name: &'static str,
    pub cpu_page_property: u32,
    pub cpu_page_property_name: &'static str,
    pub memory_pool: u32,
    pub memory_pool_name: &'static str,
    pub creation_node_mask: u32,
    pub visible_node_mask: u32,
    pub alignment: u64,
    pub flags: u32,
}

#[derive(Clone, Debug, Serialize)]
pub struct FenceSnapshotView {
    pub address: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub ddi_handle: u64,
    pub flags: u32,
    pub completed_value: u64,
}

#[derive(Clone, Debug, Serialize)]
pub struct CommandQueueSnapshotView {
    pub address: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub ddi_handle: u64,
    pub queue_type: u32,
    pub queue_type_name: &'static str,
    pub priority: i32,
    pub flags: u32,
    pub node_mask: u32,
}

#[derive(Clone, Debug, Serialize)]
pub struct CommandListSnapshotView {
    pub address: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub ddi_handle: u64,
    pub list_type: u32,
    pub list_type_name: &'static str,
    pub node_mask: u32,
}

#[derive(Clone, Debug, Serialize)]
pub struct CommandAllocatorSnapshotView {
    pub address: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub ddi_handle: u64,
    pub list_type: u32,
    pub list_type_name: &'static str,
}

#[derive(Clone, Debug, Serialize)]
pub struct GenericObjectSnapshotView {
    pub address: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub object_type: u32,
    pub object_type_name: &'static str,
}

#[derive(Clone, Debug, Serialize)]
pub struct PipelineSnapshotView {
    pub address: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub ddi_handle: u64,
    pub type_name: &'static str,
    pub subobject_count: u32,
    pub subobject_offset: u64,
    pub subobject_size: u64,
}

pub fn dump_view(data: &dump::DxDump) -> DxDumpView {
    let header = &data.header;
    let faults = dump_fault_report(data)
        .as_ref()
        .map(|report| fault::fault_view(std::slice::from_ref(report)).faults)
        .unwrap_or_default();
    DxDumpView {
        header: HeaderView {
            version: header.version,
            guid: header.guid.to_string(),
            device_error_code: header.device_error_code,
            device_error_name: device_error_name(header.device_error_code),
            creation_time: header.creation_time,
            creation_unix_seconds: filetime_unix_seconds(header.creation_time),
            uploaded_to_watson: header.uploaded_to_watson,
            live_debugging_end_status: header.live_debugging_end_status,
            live_debugging_name: live_debugging_name(header.live_debugging_end_status),
            process_id: header.process_id,
            kernel_mode_device_handle: header.kernel_mode_device_handle,
            wnf_change_stamp: header.wnf_change_stamp,
        },
        sections: data
            .sections
            .iter()
            .map(|section| SectionView {
                kind: section.kind.to_string(),
                offset: section.offset,
                size: section.size,
            })
            .collect(),
        application: data
            .application
            .as_ref()
            .map(|application| ApplicationView {
                exe_filename: application.exe_filename.clone(),
                name: application.name.clone(),
                version: application.version.to_string(),
                engine_name: application.engine_name.clone(),
                engine_version: application.engine_version.to_string(),
                app_id: application.app_id.to_string(),
            }),
        caps: data.caps.as_ref().map(|caps| CapsView {
            supported_by_os: caps.supported_by_os,
            driver_tier: caps.driver_tier,
            driver_options_mask: caps.driver_options_mask,
            driver_options: caps.driver_options,
            supported_by_kmd: caps.supported_by_kmd,
        }),
        device_configuration: data.device_configuration.as_ref().map(|configuration| {
            DeviceConfigurationView {
                flags: configuration.flags,
                gpu_based_validation_flags: configuration.gpu_based_validation_flags,
                sdk_version: configuration.sdk_version,
                num_enabled_experimental_features: configuration.num_enabled_experimental_features,
            }
        }),
        adapter: data.adapter.as_ref().map(|adapter| AdapterView {
            name: adapter.name.clone(),
            vendor_id: adapter.vendor_id,
            device_id: adapter.device_id,
            subsys_id: adapter.subsys_id,
            revision: adapter.revision,
            dedicated_video_memory: adapter.dedicated_video_memory,
            dedicated_system_memory: adapter.dedicated_system_memory,
            shared_system_memory: adapter.shared_system_memory,
            luid: adapter.luid,
            flags: adapter.flags,
            graphics_preemption: adapter.graphics_preemption,
            compute_preemption: adapter.compute_preemption,
            driver_version: adapter.driver_version,
            dedicated_used: adapter.dedicated_used,
            dedicated_budget: adapter.dedicated_budget,
            system_used: adapter.system_used,
            system_budget: adapter.system_budget,
            minimum_feature_level: adapter.minimum_feature_level,
        }),
        os: data.os.as_ref().map(|os| OsView {
            major_version: os.major_version,
            minor_version: os.minor_version,
            build_number: os.build_number,
            platform_id: os.platform_id,
            service_pack_major: os.service_pack_major,
            service_pack_minor: os.service_pack_minor,
            suite_mask: os.suite_mask,
            product_type: os.product_type,
            product_edition: os.product_edition,
            developer_mode_enabled: os.developer_mode_enabled,
            description: os.description.clone(),
            update_build_revision: os.update_build_revision,
        }),
        system_memory: data.system_memory.as_ref().map(|memory| SystemMemoryView {
            total_physical_memory: memory.total_physical_memory,
            available_physical_memory: memory.available_physical_memory,
            total_page_file: memory.total_page_file,
            available_page_file: memory.available_page_file,
            total_virtual_memory: memory.total_virtual_memory,
            available_virtual_memory: memory.available_virtual_memory,
            memory_load: memory.memory_load,
            memory_type: memory.memory_type,
            memory_speed_mts: memory.memory_speed_mts,
        }),
        cpu: data.cpu.as_ref().map(|cpu| CpuView {
            processor_package_count: cpu.processor_package_count,
            processor_architecture: cpu.processor_architecture,
            total_logical_processors: cpu.total_logical_processors,
            page_size: cpu.page_size,
            virtualization_enabled: cpu.virtualization_enabled,
            timestamp_clock_frequency_hz: cpu.timestamp_clock_frequency_hz,
            packages: cpu
                .packages
                .iter()
                .map(|package| CpuPackageView {
                    processor_index: package.processor_index,
                    physical_core_count: package.physical_core_count,
                    logical_core_count: package.logical_core_count,
                    max_clock_mhz: package.max_clock_mhz,
                    processor_name: package.processor_name.clone(),
                    vendor_string: package.vendor_string.clone(),
                    device_string: package.device_string.clone(),
                })
                .collect(),
        }),
        faults,
        journal: data
            .journal
            .iter()
            .map(|entry| JournalView {
                code: entry.code,
                thread_id: entry.thread_id,
                tick_count: entry.tick_count,
                stack_capture_address: entry.stack_capture_address,
                entry_point_address: entry.entry_point_address,
                caller_address: entry.caller_address,
                message: entry.message.clone(),
            })
            .collect(),
        annotations: data
            .annotations
            .iter()
            .map(|annotation| AnnotationView {
                id: annotation.id,
                metadata: annotation.metadata,
                annotation_type: annotation.annotation_type,
            })
            .collect(),
        annotation_data: data
            .annotation_data
            .iter()
            .map(|blob| AnnotationBlobView {
                id: blob.id,
                size: blob.size,
            })
            .collect(),
        annotation_maps: data
            .annotation_maps
            .iter()
            .map(|map| AnnotationMapView {
                kind: map.kind.name(),
                ddi_handle: map.ddi_handle,
                annotation_ids: map.annotation_ids.clone(),
            })
            .collect(),
        blobs: data
            .blobs
            .iter()
            .map(|blob| BlobView {
                kind: blob.kind.name(),
                key: blob.key,
                size: blob.size,
            })
            .collect(),
        objects: ObjectsView {
            devices: data
                .objects
                .devices
                .iter()
                .map(|device| DeviceSnapshotView {
                    minimum_feature_level: device.minimum_feature_level,
                    name: device.name.clone(),
                })
                .collect(),
            resources: data
                .objects
                .resources
                .iter()
                .map(|resource| ResourceSnapshotView {
                    address: resource.address,
                    name: resource.name.clone(),
                    ddi_handle: resource.ddi_handle,
                    gpu_virtual_address: resource.gpu_virtual_address,
                    heap_address: resource.heap_address,
                    heap_type: resource.heap_type,
                    heap_type_name: resource_heap_type_name(resource.heap_type),
                    dimension: resource.dimension,
                    dimension_name: resource_dimension_name(resource.dimension),
                    width: resource.width,
                    height: resource.height,
                    depth_or_array_size: resource.depth_or_array_size,
                    mip_levels: resource.mip_levels,
                    format: names::dxgi_format(resource.format),
                    sample_count: resource.sample_count,
                    sample_quality: resource.sample_quality,
                    layout: resource.layout,
                    flags: resource.flags,
                    layout_guid: resource.layout_guid.to_string(),
                })
                .collect(),
            root_signatures: data
                .objects
                .root_signatures
                .iter()
                .map(|root_signature| RootSignatureSnapshotView {
                    address: root_signature.address,
                    name: root_signature.name.clone(),
                    ddi_handle: root_signature.ddi_handle,
                    offset: root_signature.offset,
                    size: root_signature.size,
                })
                .collect(),
            descriptor_heaps: data
                .objects
                .descriptor_heaps
                .iter()
                .map(|heap| DescriptorHeapSnapshotView {
                    address: heap.address,
                    name: heap.name.clone(),
                    ddi_handle: heap.ddi_handle,
                    heap_type: heap.heap_type,
                    heap_type_name: descriptor_heap_type_name(heap.heap_type),
                    num_descriptors: heap.num_descriptors,
                    flags: heap.flags,
                    node_mask: heap.node_mask,
                })
                .collect(),
            heaps: data
                .objects
                .heaps
                .iter()
                .map(|heap| HeapSnapshotView {
                    address: heap.address,
                    name: heap.name.clone(),
                    ddi_handle: heap.ddi_handle,
                    size_in_bytes: heap.size_in_bytes,
                    heap_type: heap.heap_type,
                    heap_type_name: heap_type_name(heap.heap_type),
                    cpu_page_property: heap.cpu_page_property,
                    cpu_page_property_name: cpu_page_property_name(heap.cpu_page_property),
                    memory_pool: heap.memory_pool,
                    memory_pool_name: memory_pool_name(heap.memory_pool),
                    creation_node_mask: heap.creation_node_mask,
                    visible_node_mask: heap.visible_node_mask,
                    alignment: heap.alignment,
                    flags: heap.flags,
                })
                .collect(),
            fences: data
                .objects
                .fences
                .iter()
                .map(|fence| FenceSnapshotView {
                    address: fence.address,
                    name: fence.name.clone(),
                    ddi_handle: fence.ddi_handle,
                    flags: fence.flags,
                    completed_value: fence.completed_value,
                })
                .collect(),
            command_queues: data
                .objects
                .command_queues
                .iter()
                .map(|queue| CommandQueueSnapshotView {
                    address: queue.address,
                    name: queue.name.clone(),
                    ddi_handle: queue.ddi_handle,
                    queue_type: queue.queue_type,
                    queue_type_name: command_list_type_name(queue.queue_type),
                    priority: queue.priority,
                    flags: queue.flags,
                    node_mask: queue.node_mask,
                })
                .collect(),
            command_lists: data
                .objects
                .command_lists
                .iter()
                .map(|list| CommandListSnapshotView {
                    address: list.address,
                    name: list.name.clone(),
                    ddi_handle: list.ddi_handle,
                    list_type: list.list_type,
                    list_type_name: command_list_type_name(list.list_type),
                    node_mask: list.node_mask,
                })
                .collect(),
            command_allocators: data
                .objects
                .command_allocators
                .iter()
                .map(|allocator| CommandAllocatorSnapshotView {
                    address: allocator.address,
                    name: allocator.name.clone(),
                    ddi_handle: allocator.ddi_handle,
                    list_type: allocator.list_type,
                    list_type_name: command_list_type_name(allocator.list_type),
                })
                .collect(),
            generics: data
                .objects
                .generics
                .iter()
                .map(|object| GenericObjectSnapshotView {
                    address: object.address,
                    name: object.name.clone(),
                    object_type: object.object_type,
                    object_type_name: generic_object_type_name(object.object_type),
                })
                .collect(),
            legacy_pipelines: data
                .objects
                .legacy_pipelines
                .iter()
                .map(|pipeline| PipelineSnapshotView {
                    address: pipeline.address,
                    name: pipeline.name.clone(),
                    ddi_handle: pipeline.ddi_handle,
                    type_name: "legacy",
                    subobject_count: pipeline.subobject_count,
                    subobject_offset: pipeline.subobject_offset,
                    subobject_size: pipeline.subobject_size,
                })
                .collect(),
            state_objects: data
                .objects
                .state_objects
                .iter()
                .map(|pipeline| PipelineSnapshotView {
                    address: pipeline.address,
                    name: pipeline.name.clone(),
                    ddi_handle: pipeline.ddi_handle,
                    type_name: state_object_type_name(pipeline.object_type),
                    subobject_count: pipeline.subobject_count,
                    subobject_offset: pipeline.subobject_offset,
                    subobject_size: pipeline.subobject_size,
                })
                .collect(),
        },
        unknown_memory: data
            .unknown_memory
            .iter()
            .map(|memory| MemorySectionView {
                mem_type: memory.mem_type.to_string(),
                key: memory.key,
                size: memory.size,
            })
            .collect(),
    }
}
