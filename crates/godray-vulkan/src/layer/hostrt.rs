use ash::vk::{self, Handle};
use godray_core::{ObjectId, ObjectKind};
use godray_model::vulkan::{DeferredOperationKind, HostEventKind, HostSerializedStructure};

use crate::layer::deferred::{self, Effect, SubmissionOutcome};
use crate::layer::ffi::DeviceNext;
use crate::layer::state;

fn handle_of<H: Handle>(handle: H) -> usize {
    handle.as_raw() as usize
}

fn serialization_size(
    next: &DeviceNext,
    device: vk::Device,
    structure: vk::AccelerationStructureKHR,
    subject: &str,
) -> Result<u64, String> {
    let Some(query) = next.write_acceleration_structures_properties else {
        return Err(format!(
            "{subject} requires vkWriteAccelerationStructuresPropertiesKHR to query the serialized result size, which the driver does not expose"
        ));
    };
    let mut size = 0u64;
    let result = unsafe {
        query(
            device,
            1,
            &structure,
            vk::QueryType::ACCELERATION_STRUCTURE_SERIALIZATION_SIZE_KHR,
            std::mem::size_of::<u64>(),
            std::ptr::from_mut(&mut size).cast(),
            std::mem::size_of::<u64>(),
        )
    };
    if result != vk::Result::SUCCESS || size == 0 {
        return Err(format!(
            "{subject} could not query the serialized acceleration structure size: {result:?}"
        ));
    }
    Ok(size)
}

fn serialize_acceleration_structure(
    next: &DeviceNext,
    device: vk::Device,
    structure: vk::AccelerationStructureKHR,
) -> Result<Vec<u8>, String> {
    let Some(copy) = next.copy_acceleration_structure_to_memory else {
        return Err(
            "the driver exposes no vkCopyAccelerationStructureToMemoryKHR to capture the host build result"
                .to_owned(),
        );
    };
    let size = serialization_size(next, device, structure, "host acceleration structure build")?;
    let length = usize::try_from(size)
        .map_err(|_| "serialized acceleration structure size exceeds this host".to_owned())?;
    let mut buffer = vec![0u128; length.div_ceil(16).max(1)];
    let info = vk::CopyAccelerationStructureToMemoryInfoKHR::default()
        .src(structure)
        .dst(vk::DeviceOrHostAddressKHR {
            host_address: buffer.as_mut_ptr().cast(),
        })
        .mode(vk::CopyAccelerationStructureModeKHR::SERIALIZE);
    let result = unsafe { copy(device, vk::DeferredOperationKHR::null(), &info) };
    if result != vk::Result::SUCCESS {
        return Err(format!(
            "vkCopyAccelerationStructureToMemoryKHR failed while capturing a host build result: {result:?}"
        ));
    }
    let bytes = unsafe { std::slice::from_raw_parts(buffer.as_ptr().cast::<u8>(), length) };
    Ok(bytes.to_vec())
}

fn micromap_serialization_size(
    next: &DeviceNext,
    device: vk::Device,
    micromap: vk::MicromapEXT,
) -> Result<u64, String> {
    let Some(query) = next.write_micromaps_properties else {
        return Err(
            "host micromap build capture requires vkWriteMicromapsPropertiesEXT to query the serialized result size, which the driver does not expose"
                .to_owned(),
        );
    };
    let mut size = 0u64;
    let result = unsafe {
        query(
            device,
            1,
            &micromap,
            vk::QueryType::MICROMAP_SERIALIZATION_SIZE_EXT,
            std::mem::size_of::<u64>(),
            std::ptr::from_mut(&mut size).cast(),
            std::mem::size_of::<u64>(),
        )
    };
    if result != vk::Result::SUCCESS || size == 0 {
        return Err(format!(
            "host micromap build capture could not query the serialized micromap size: {result:?}"
        ));
    }
    Ok(size)
}

fn serialize_micromap(
    next: &DeviceNext,
    device: vk::Device,
    micromap: vk::MicromapEXT,
) -> Result<Vec<u8>, String> {
    let Some(copy) = next.copy_micromap_to_memory else {
        return Err(
            "the driver exposes no vkCopyMicromapToMemoryEXT to capture the host build result"
                .to_owned(),
        );
    };
    let size = micromap_serialization_size(next, device, micromap)?;
    let length = usize::try_from(size)
        .map_err(|_| "serialized micromap size exceeds this host".to_owned())?;
    let mut buffer = vec![0u128; length.div_ceil(16).max(1)];
    let info = vk::CopyMicromapToMemoryInfoEXT::default()
        .src(micromap)
        .dst(vk::DeviceOrHostAddressKHR {
            host_address: buffer.as_mut_ptr().cast(),
        })
        .mode(vk::CopyMicromapModeEXT::SERIALIZE);
    let result = unsafe { copy(device, vk::DeferredOperationKHR::null(), &info) };
    if result != vk::Result::SUCCESS {
        return Err(format!(
            "vkCopyMicromapToMemoryEXT failed while capturing a host build result: {result:?}"
        ));
    }
    let bytes = unsafe { std::slice::from_raw_parts(buffer.as_ptr().cast::<u8>(), length) };
    Ok(bytes.to_vec())
}

fn read_host_bytes(pointer: u64, length: u64, subject: &str) -> Option<Vec<u8>> {
    if length == 0 {
        return Some(Vec::new());
    }
    if pointer == 0 {
        state::blocker_now(format!(
            "{subject} supplied a null host pointer for {length} bytes"
        ));
        return None;
    }
    if let Some(available) = state::mapped_bytes_from_pointer(pointer as usize)
        && length > available
    {
        state::blocker_now(format!(
            "{subject} reads {length} bytes from a mapped range that holds only {available} bytes"
        ));
        return None;
    }
    let length = match usize::try_from(length) {
        Ok(length) => length,
        Err(_) => {
            state::blocker_now(format!(
                "{subject} size {length} exceeds this host address space"
            ));
            return None;
        }
    };
    let mut bytes = Vec::new();
    if bytes.try_reserve_exact(length).is_err() {
        state::blocker_now(format!("{subject} could not allocate {length} bytes"));
        return None;
    }
    bytes.resize(length, 0);
    unsafe {
        std::ptr::copy_nonoverlapping(pointer as *const u8, bytes.as_mut_ptr(), length);
    }
    Some(bytes)
}

fn serialized_input_size(pointer: u64, fallback: u64, header: bool) -> Option<u64> {
    if pointer == 0 {
        return None;
    }
    if let Some(size) = state::serialized_host_span(pointer as usize) {
        return Some(size);
    }
    let available = state::mapped_bytes_from_pointer(pointer as usize);
    if header {
        if available.is_some_and(|available| available < 56) {
            return None;
        }
        let mut bytes = [0u8; 56];
        unsafe {
            std::ptr::copy_nonoverlapping(pointer as *const u8, bytes.as_mut_ptr(), bytes.len());
        }
        let total = u64::from_le_bytes(bytes[32..40].try_into().expect("eight bytes"));
        let deserialized = u64::from_le_bytes(bytes[40..48].try_into().expect("eight bytes"));
        if (56..=(1 << 31)).contains(&total)
            && deserialized != 0
            && available.is_none_or(|available| total <= available)
        {
            return Some(total);
        }
        return None;
    }
    let size = available.map_or(fallback, |available| fallback.min(available));
    (size != 0).then_some(size)
}

fn destination_size(id: ObjectId) -> u64 {
    match state::object_clone_of(id) {
        Some(godray_model::vulkan::Object::AccelerationStructure(structure)) => structure.size,
        Some(godray_model::vulkan::Object::Micromap(micromap)) => micromap.size,
        _ => 0,
    }
}

pub(crate) fn finish_build_acceleration_structures(
    device: vk::Device,
    next: &DeviceNext,
    destinations: Vec<(ObjectId, vk::AccelerationStructureKHR)>,
) {
    let mut builds = Vec::with_capacity(destinations.len());
    for (destination, structure) in destinations {
        let data = match serialize_acceleration_structure(next, device, structure) {
            Ok(data) => data,
            Err(message) => {
                state::blocker_now(message);
                return;
            }
        };
        builds.push(HostSerializedStructure { destination, data });
    }
    let referenced: Vec<ObjectId> = builds.iter().map(|build| build.destination).collect();
    state::layer().record_host_acceleration(
        HostEventKind::BuildAccelerationStructures { builds },
        &referenced,
    );
}

pub(crate) fn finish_copy_acceleration_structure_to_memory(
    device: vk::Device,
    next: &DeviceNext,
    source: ObjectId,
    source_handle: vk::AccelerationStructureKHR,
    mode: u32,
    destination: usize,
) {
    let size = match serialization_size(
        next,
        device,
        source_handle,
        "host acceleration structure serialization",
    ) {
        Ok(size) => size,
        Err(message) => {
            state::blocker_now(message);
            return;
        }
    };
    if destination != 0 {
        state::note_serialized_host_span(destination, size);
    }
    state::layer().record_host_acceleration(
        HostEventKind::CopyAccelerationStructureToMemory { source, mode, size },
        &[source],
    );
}

pub(crate) fn finish_build_micromaps(
    device: vk::Device,
    next: &DeviceNext,
    destinations: Vec<(ObjectId, vk::MicromapEXT)>,
) {
    let mut micromaps = Vec::with_capacity(destinations.len());
    for (destination, micromap) in destinations {
        let data = match serialize_micromap(next, device, micromap) {
            Ok(data) => data,
            Err(message) => {
                state::blocker_now(message);
                return;
            }
        };
        micromaps.push(HostSerializedStructure { destination, data });
    }
    let referenced: Vec<ObjectId> = micromaps
        .iter()
        .map(|micromap| micromap.destination)
        .collect();
    state::layer()
        .record_host_acceleration(HostEventKind::BuildMicromaps { micromaps }, &referenced);
}

pub(crate) fn finish_copy_micromap_to_memory(
    device: vk::Device,
    next: &DeviceNext,
    source: ObjectId,
    source_handle: vk::MicromapEXT,
    mode: u32,
    destination: usize,
) {
    let size = match micromap_serialization_size(next, device, source_handle) {
        Ok(size) => size,
        Err(message) => {
            state::blocker_now(message);
            return;
        }
    };
    if destination != 0 {
        state::note_serialized_host_span(destination, size);
    }
    state::layer().record_host_acceleration(
        HostEventKind::CopyMicromapToMemory { source, mode, size },
        &[source],
    );
}

fn prepare_build_acceleration_structures(
    build_count: u32,
    build_infos: *const vk::AccelerationStructureBuildGeometryInfoKHR<'_>,
) -> Option<Vec<(ObjectId, vk::AccelerationStructureKHR)>> {
    if build_infos.is_null() || build_count == 0 {
        state::blocker_now(
            "vkBuildAccelerationStructuresKHR returned success without build infos".to_owned(),
        );
        return None;
    }
    let infos = unsafe { std::slice::from_raw_parts(build_infos, build_count as usize) };
    let mut destinations = Vec::with_capacity(infos.len());
    for info in infos {
        let destination = state::object_id_of(
            ObjectKind::AccelerationStructure,
            handle_of(info.dst_acceleration_structure),
        );
        if destination.is_none() {
            state::blocker_now(
                "vkBuildAccelerationStructuresKHR built an acceleration structure the capture never created"
                    .to_owned(),
            );
            return None;
        }
        destinations.push((destination, info.dst_acceleration_structure));
    }
    Some(destinations)
}

pub(crate) unsafe fn build_acceleration_structures(
    device: vk::Device,
    next: &DeviceNext,
    deferred_operation: vk::DeferredOperationKHR,
    result: vk::Result,
    build_count: u32,
    build_infos: *const vk::AccelerationStructureBuildGeometryInfoKHR<'_>,
) {
    if !state::tables().capturing() {
        return;
    }
    let Some(outcome) = deferred::check_completion(
        result,
        deferred_operation,
        "vkBuildAccelerationStructuresKHR",
    ) else {
        return;
    };
    let Some(destinations) = prepare_build_acceleration_structures(build_count, build_infos) else {
        return;
    };
    match outcome {
        SubmissionOutcome::Complete => {
            finish_build_acceleration_structures(device, next, destinations);
        }
        SubmissionOutcome::Deferred => {
            deferred::defer(
                device,
                deferred_operation,
                DeferredOperationKind::BuildAccelerationStructures,
                build_count,
                Effect::BuildAccelerationStructures { destinations },
            );
        }
    }
}

pub(crate) unsafe fn copy_acceleration_structure(
    device: vk::Device,
    _next: &DeviceNext,
    deferred_operation: vk::DeferredOperationKHR,
    result: vk::Result,
    info: *const vk::CopyAccelerationStructureInfoKHR<'_>,
) {
    if !state::tables().capturing() {
        return;
    }
    let Some(outcome) =
        deferred::check_completion(result, deferred_operation, "vkCopyAccelerationStructureKHR")
    else {
        return;
    };
    let Some(info) = (unsafe { info.as_ref() }) else {
        return;
    };
    let source = state::object_id_of(ObjectKind::AccelerationStructure, handle_of(info.src));
    let destination = state::object_id_of(ObjectKind::AccelerationStructure, handle_of(info.dst));
    if source.is_none() || destination.is_none() {
        state::blocker_now(
            "vkCopyAccelerationStructureKHR copied an acceleration structure the capture never created"
                .to_owned(),
        );
        return;
    }
    let kind = HostEventKind::CopyAccelerationStructure {
        source,
        destination,
        mode: info.mode.as_raw() as u32,
    };
    let referenced = [source, destination];
    match outcome {
        SubmissionOutcome::Complete => {
            state::layer().record_host_acceleration(kind, &referenced);
        }
        SubmissionOutcome::Deferred => {
            deferred::defer(
                device,
                deferred_operation,
                DeferredOperationKind::CopyAccelerationStructure,
                1,
                Effect::HostEvent {
                    kind,
                    referenced: referenced.to_vec(),
                },
            );
        }
    }
}

pub(crate) unsafe fn copy_acceleration_structure_to_memory(
    device: vk::Device,
    next: &DeviceNext,
    deferred_operation: vk::DeferredOperationKHR,
    result: vk::Result,
    info: *const vk::CopyAccelerationStructureToMemoryInfoKHR<'_>,
) {
    if !state::tables().capturing() {
        return;
    }
    let Some(outcome) = deferred::check_completion(
        result,
        deferred_operation,
        "vkCopyAccelerationStructureToMemoryKHR",
    ) else {
        return;
    };
    let Some(info) = (unsafe { info.as_ref() }) else {
        return;
    };
    let source = state::object_id_of(ObjectKind::AccelerationStructure, handle_of(info.src));
    if source.is_none() {
        state::blocker_now(
            "vkCopyAccelerationStructureToMemoryKHR serialized an acceleration structure the capture never created"
                .to_owned(),
        );
        return;
    }
    let mode = info.mode.as_raw() as u32;
    let destination = unsafe { info.dst.host_address } as usize;
    match outcome {
        SubmissionOutcome::Complete => {
            finish_copy_acceleration_structure_to_memory(
                device,
                next,
                source,
                info.src,
                mode,
                destination,
            );
        }
        SubmissionOutcome::Deferred => {
            deferred::defer(
                device,
                deferred_operation,
                DeferredOperationKind::CopyAccelerationStructureToMemory,
                1,
                Effect::AccelerationStructureToMemory {
                    source,
                    source_handle: info.src,
                    mode,
                    destination,
                },
            );
        }
    }
}

pub(crate) unsafe fn copy_memory_to_acceleration_structure(
    device: vk::Device,
    _next: &DeviceNext,
    deferred_operation: vk::DeferredOperationKHR,
    result: vk::Result,
    info: *const vk::CopyMemoryToAccelerationStructureInfoKHR<'_>,
) {
    if !state::tables().capturing() {
        return;
    }
    let Some(outcome) = deferred::check_completion(
        result,
        deferred_operation,
        "vkCopyMemoryToAccelerationStructureKHR",
    ) else {
        return;
    };
    let Some(info) = (unsafe { info.as_ref() }) else {
        return;
    };
    let destination = state::object_id_of(ObjectKind::AccelerationStructure, handle_of(info.dst));
    if destination.is_none() {
        state::blocker_now(
            "vkCopyMemoryToAccelerationStructureKHR deserialized an acceleration structure the capture never created"
                .to_owned(),
        );
        return;
    }
    let source = unsafe { info.src.host_address } as u64;
    let fallback = destination_size(destination);
    let Some(size) = serialized_input_size(source, fallback, true) else {
        state::blocker_now(
            "vkCopyMemoryToAccelerationStructureKHR could not determine the serialized acceleration structure length"
                .to_owned(),
        );
        return;
    };
    let Some(data) = read_host_bytes(
        source,
        size,
        "vkCopyMemoryToAccelerationStructureKHR serialized input",
    ) else {
        return;
    };
    let kind = HostEventKind::CopyMemoryToAccelerationStructure {
        destination,
        mode: info.mode.as_raw() as u32,
        data,
    };
    match outcome {
        SubmissionOutcome::Complete => {
            state::layer().record_host_acceleration(kind, &[destination]);
        }
        SubmissionOutcome::Deferred => {
            deferred::defer(
                device,
                deferred_operation,
                DeferredOperationKind::CopyMemoryToAccelerationStructure,
                1,
                Effect::HostEvent {
                    kind,
                    referenced: vec![destination],
                },
            );
        }
    }
}

fn prepare_build_micromaps(
    info_count: u32,
    infos: *const vk::MicromapBuildInfoEXT<'_>,
) -> Option<Vec<(ObjectId, vk::MicromapEXT)>> {
    if infos.is_null() || info_count == 0 {
        state::blocker_now("vkBuildMicromapsEXT returned success without build infos".to_owned());
        return None;
    }
    let infos = unsafe { std::slice::from_raw_parts(infos, info_count as usize) };
    let mut destinations = Vec::with_capacity(infos.len());
    for info in infos {
        let destination = state::object_id_of(ObjectKind::Micromap, handle_of(info.dst_micromap));
        if destination.is_none() {
            state::blocker_now(
                "vkBuildMicromapsEXT built a micromap the capture never created".to_owned(),
            );
            return None;
        }
        destinations.push((destination, info.dst_micromap));
    }
    Some(destinations)
}

pub(crate) unsafe fn build_micromaps(
    device: vk::Device,
    next: &DeviceNext,
    deferred_operation: vk::DeferredOperationKHR,
    result: vk::Result,
    info_count: u32,
    infos: *const vk::MicromapBuildInfoEXT<'_>,
) {
    if !state::tables().capturing() {
        return;
    }
    let Some(outcome) =
        deferred::check_completion(result, deferred_operation, "vkBuildMicromapsEXT")
    else {
        return;
    };
    let Some(destinations) = prepare_build_micromaps(info_count, infos) else {
        return;
    };
    match outcome {
        SubmissionOutcome::Complete => finish_build_micromaps(device, next, destinations),
        SubmissionOutcome::Deferred => {
            deferred::defer(
                device,
                deferred_operation,
                DeferredOperationKind::BuildMicromaps,
                info_count,
                Effect::BuildMicromaps { destinations },
            );
        }
    }
}

pub(crate) unsafe fn copy_micromap(
    device: vk::Device,
    _next: &DeviceNext,
    deferred_operation: vk::DeferredOperationKHR,
    result: vk::Result,
    info: *const vk::CopyMicromapInfoEXT<'_>,
) {
    if !state::tables().capturing() {
        return;
    }
    let Some(outcome) = deferred::check_completion(result, deferred_operation, "vkCopyMicromapEXT")
    else {
        return;
    };
    let Some(info) = (unsafe { info.as_ref() }) else {
        return;
    };
    let source = state::object_id_of(ObjectKind::Micromap, handle_of(info.src));
    let destination = state::object_id_of(ObjectKind::Micromap, handle_of(info.dst));
    if source.is_none() || destination.is_none() {
        state::blocker_now(
            "vkCopyMicromapEXT copied a micromap the capture never created".to_owned(),
        );
        return;
    }
    let kind = HostEventKind::CopyMicromap {
        source,
        destination,
        mode: info.mode.as_raw() as u32,
    };
    let referenced = [source, destination];
    match outcome {
        SubmissionOutcome::Complete => {
            state::layer().record_host_acceleration(kind, &referenced);
        }
        SubmissionOutcome::Deferred => {
            deferred::defer(
                device,
                deferred_operation,
                DeferredOperationKind::CopyMicromap,
                1,
                Effect::HostEvent {
                    kind,
                    referenced: referenced.to_vec(),
                },
            );
        }
    }
}

pub(crate) unsafe fn copy_micromap_to_memory(
    device: vk::Device,
    next: &DeviceNext,
    deferred_operation: vk::DeferredOperationKHR,
    result: vk::Result,
    info: *const vk::CopyMicromapToMemoryInfoEXT<'_>,
) {
    if !state::tables().capturing() {
        return;
    }
    let Some(outcome) =
        deferred::check_completion(result, deferred_operation, "vkCopyMicromapToMemoryEXT")
    else {
        return;
    };
    let Some(info) = (unsafe { info.as_ref() }) else {
        return;
    };
    let source = state::object_id_of(ObjectKind::Micromap, handle_of(info.src));
    if source.is_none() {
        state::blocker_now(
            "vkCopyMicromapToMemoryEXT serialized a micromap the capture never created".to_owned(),
        );
        return;
    }
    let mode = info.mode.as_raw() as u32;
    let destination = unsafe { info.dst.host_address } as usize;
    match outcome {
        SubmissionOutcome::Complete => {
            finish_copy_micromap_to_memory(device, next, source, info.src, mode, destination);
        }
        SubmissionOutcome::Deferred => {
            deferred::defer(
                device,
                deferred_operation,
                DeferredOperationKind::CopyMicromapToMemory,
                1,
                Effect::MicromapToMemory {
                    source,
                    source_handle: info.src,
                    mode,
                    destination,
                },
            );
        }
    }
}

pub(crate) unsafe fn copy_memory_to_micromap(
    device: vk::Device,
    _next: &DeviceNext,
    deferred_operation: vk::DeferredOperationKHR,
    result: vk::Result,
    info: *const vk::CopyMemoryToMicromapInfoEXT<'_>,
) {
    if !state::tables().capturing() {
        return;
    }
    let Some(outcome) =
        deferred::check_completion(result, deferred_operation, "vkCopyMemoryToMicromapEXT")
    else {
        return;
    };
    let Some(info) = (unsafe { info.as_ref() }) else {
        return;
    };
    let destination = state::object_id_of(ObjectKind::Micromap, handle_of(info.dst));
    if destination.is_none() {
        state::blocker_now(
            "vkCopyMemoryToMicromapEXT deserialized a micromap the capture never created"
                .to_owned(),
        );
        return;
    }
    let source = unsafe { info.src.host_address } as u64;
    let fallback = destination_size(destination);
    let Some(size) = serialized_input_size(source, fallback, false) else {
        state::blocker_now(
            "vkCopyMemoryToMicromapEXT could not determine the serialized micromap length"
                .to_owned(),
        );
        return;
    };
    let Some(data) = read_host_bytes(source, size, "vkCopyMemoryToMicromapEXT serialized input")
    else {
        return;
    };
    let kind = HostEventKind::CopyMemoryToMicromap {
        destination,
        mode: info.mode.as_raw() as u32,
        data,
    };
    match outcome {
        SubmissionOutcome::Complete => {
            state::layer().record_host_acceleration(kind, &[destination]);
        }
        SubmissionOutcome::Deferred => {
            deferred::defer(
                device,
                deferred_operation,
                DeferredOperationKind::CopyMemoryToMicromap,
                1,
                Effect::HostEvent {
                    kind,
                    referenced: vec![destination],
                },
            );
        }
    }
}

pub(crate) unsafe fn write_acceleration_structures_properties(
    result: vk::Result,
    count: u32,
    structures: *const vk::AccelerationStructureKHR,
    query_type: vk::QueryType,
    data_size: usize,
    data: *mut std::ffi::c_void,
    stride: usize,
) {
    if !state::tables().capturing() || result != vk::Result::SUCCESS || count == 0 {
        return;
    }
    if structures.is_null() || data.is_null() || stride < std::mem::size_of::<u64>() {
        state::warning_now(
            "vkWriteAccelerationStructuresPropertiesKHR supplied invalid result storage, so its results were not recorded"
                .to_owned(),
        );
        return;
    }
    let required = (count as usize).saturating_mul(stride);
    if data_size < required {
        state::warning_now(
            "vkWriteAccelerationStructuresPropertiesKHR result buffer is smaller than count times stride, so its results were not recorded"
                .to_owned(),
        );
        return;
    }
    let handles = unsafe { std::slice::from_raw_parts(structures, count as usize) };
    let ids: Vec<ObjectId> = handles
        .iter()
        .map(|structure| {
            state::object_id_of(ObjectKind::AccelerationStructure, handle_of(*structure))
        })
        .collect();
    if ids.iter().any(|id| id.is_none()) {
        state::blocker_now(
            "vkWriteAccelerationStructuresPropertiesKHR queried an acceleration structure the capture never created"
                .to_owned(),
        );
        return;
    }
    let values: Vec<u64> = (0..count as usize)
        .map(|index| unsafe {
            std::ptr::read_unaligned((data as *const u8).add(index * stride).cast::<u64>())
        })
        .collect();
    state::layer().record_host_acceleration(
        HostEventKind::WriteAccelerationStructuresProperties {
            structures: ids.clone(),
            query_type: query_type.as_raw() as u32,
            values,
        },
        &ids,
    );
}

pub(crate) unsafe fn write_micromaps_properties(
    result: vk::Result,
    count: u32,
    micromaps: *const vk::MicromapEXT,
    query_type: vk::QueryType,
    data_size: usize,
    data: *mut std::ffi::c_void,
    stride: usize,
) {
    if !state::tables().capturing() || result != vk::Result::SUCCESS || count == 0 {
        return;
    }
    if micromaps.is_null() || data.is_null() || stride < std::mem::size_of::<u64>() {
        state::warning_now(
            "vkWriteMicromapsPropertiesEXT supplied invalid result storage, so its results were not recorded"
                .to_owned(),
        );
        return;
    }
    let required = (count as usize).saturating_mul(stride);
    if data_size < required {
        state::warning_now(
            "vkWriteMicromapsPropertiesEXT result buffer is smaller than count times stride, so its results were not recorded"
                .to_owned(),
        );
        return;
    }
    let handles = unsafe { std::slice::from_raw_parts(micromaps, count as usize) };
    let ids: Vec<ObjectId> = handles
        .iter()
        .map(|micromap| state::object_id_of(ObjectKind::Micromap, handle_of(*micromap)))
        .collect();
    if ids.iter().any(|id| id.is_none()) {
        state::blocker_now(
            "vkWriteMicromapsPropertiesEXT queried a micromap the capture never created".to_owned(),
        );
        return;
    }
    let values: Vec<u64> = (0..count as usize)
        .map(|index| unsafe {
            std::ptr::read_unaligned((data as *const u8).add(index * stride).cast::<u64>())
        })
        .collect();
    state::layer().record_host_acceleration(
        HostEventKind::WriteMicromapsProperties {
            micromaps: ids.clone(),
            query_type: query_type.as_raw() as u32,
            values,
        },
        &ids,
    );
}
