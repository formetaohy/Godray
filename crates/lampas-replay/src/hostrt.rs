use ash::vk;
use lampas_core::ObjectId;
use lampas_frame::Capture;
use lampas_model::vulkan::HostEventKind;

use crate::context::Context;
use crate::error::{Error, check};
use crate::federation::Federation;
use crate::object::Scene;
use crate::patch::Patcher;

const ADDRESS_ALIGNMENT: u64 = 256;

fn serialized_kind(capture: &Capture, destination: ObjectId) -> u32 {
    match crate::acceleration::effective_acceleration_structure_kind(capture, destination) {
        Some(0) => 0,
        Some(1) => 1,
        Some(2) => 2,
        Some(lampas_model::vulkan::acceleration::ACCELERATION_STRUCTURE_TYPE_MID_LEVEL_AMDX) => 3,
        _ => 2,
    }
}

fn acceleration_barrier(device: &ash::Device, command_buffer: vk::CommandBuffer) {
    memory_barrier(
        device,
        command_buffer,
        vk::PipelineStageFlags2::ACCELERATION_STRUCTURE_COPY_KHR,
        vk::AccessFlags2::ACCELERATION_STRUCTURE_WRITE_KHR,
        vk::AccessFlags2::ACCELERATION_STRUCTURE_READ_KHR | vk::AccessFlags2::SHADER_READ,
    );
}

fn micromap_barrier(device: &ash::Device, command_buffer: vk::CommandBuffer) {
    memory_barrier(
        device,
        command_buffer,
        vk::PipelineStageFlags2::MICROMAP_BUILD_EXT,
        vk::AccessFlags2::MICROMAP_WRITE_EXT,
        vk::AccessFlags2::MICROMAP_READ_EXT | vk::AccessFlags2::SHADER_READ,
    );
}

fn memory_barrier(
    device: &ash::Device,
    command_buffer: vk::CommandBuffer,
    stage: vk::PipelineStageFlags2,
    source: vk::AccessFlags2,
    destination: vk::AccessFlags2,
) {
    let barrier = vk::MemoryBarrier::default()
        .src_access_mask(vk::AccessFlags::from_raw(source.as_raw() as u32))
        .dst_access_mask(vk::AccessFlags::from_raw(destination.as_raw() as u32));
    unsafe {
        device.cmd_pipeline_barrier(
            command_buffer,
            vk::PipelineStageFlags::from_raw(stage.as_raw() as u32),
            vk::PipelineStageFlags::ALL_COMMANDS,
            vk::DependencyFlags::empty(),
            std::slice::from_ref(&barrier),
            &[],
            &[],
        );
    }
}

struct TemporaryBytes {
    buffer: vk::Buffer,
    memory: vk::DeviceMemory,
    address: vk::DeviceAddress,
}

impl TemporaryBytes {
    fn create(context: &Context, bytes: &[u8], subject: &str) -> Result<Self, Error> {
        let content = u64::try_from(bytes.len())
            .map_err(|_| Error::UnsupportedCapture(format!("{subject} exceeds this host")))?;
        let size = content
            .checked_add(ADDRESS_ALIGNMENT - 1)
            .ok_or_else(|| Error::UnsupportedCapture(format!("{subject} size overflows")))?;
        let info = vk::BufferCreateInfo::default()
            .size(size.max(1))
            .usage(vk::BufferUsageFlags::TRANSFER_SRC | vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS)
            .sharing_mode(vk::SharingMode::EXCLUSIVE);
        let buffer = check("vkCreateBuffer", unsafe {
            context.device.create_buffer(&info, None)
        })?;
        let requirements = unsafe { context.device.get_buffer_memory_requirements(buffer) };
        let visible =
            vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT;
        let Some(memory_type) = context.find_memory_type(
            requirements.memory_type_bits,
            visible,
            vk::MemoryPropertyFlags::DEVICE_LOCAL,
        ) else {
            unsafe { context.device.destroy_buffer(buffer, None) };
            return Err(Error::MemoryType);
        };
        let allocation = requirements.size.max(size).max(1);
        let memory = match context.allocate_memory(allocation, memory_type, None, true) {
            Ok(memory) => memory,
            Err(error) => {
                unsafe { context.device.destroy_buffer(buffer, None) };
                return Err(error);
            }
        };
        if let Err(source) = unsafe { context.device.bind_buffer_memory(buffer, memory, 0) } {
            unsafe {
                context.device.destroy_buffer(buffer, None);
                context.device.free_memory(memory, None);
            }
            return Err(Error::Vulkan {
                call: "vkBindBufferMemory",
                source,
            });
        }
        let address_info = vk::BufferDeviceAddressInfo::default().buffer(buffer);
        let base = match context.buffer_address(&address_info) {
            Ok(address) => address,
            Err(error) => {
                unsafe {
                    context.device.destroy_buffer(buffer, None);
                    context.device.free_memory(memory, None);
                }
                return Err(Error::UnsupportedCapture(format!(
                    "{subject} needs a buffer device address, but replay could not query one: {error}"
                )));
            }
        };
        let padding = (ADDRESS_ALIGNMENT - base % ADDRESS_ALIGNMENT) % ADDRESS_ALIGNMENT;
        if padding + content > size {
            unsafe {
                context.device.destroy_buffer(buffer, None);
                context.device.free_memory(memory, None);
            }
            return Err(Error::UnsupportedCapture(format!(
                "{subject} could not be aligned for device addressing"
            )));
        }
        let pointer = match unsafe {
            context
                .device
                .map_memory(memory, 0, allocation, vk::MemoryMapFlags::empty())
        } {
            Ok(pointer) => pointer,
            Err(source) => {
                unsafe {
                    context.device.destroy_buffer(buffer, None);
                    context.device.free_memory(memory, None);
                }
                return Err(Error::Vulkan {
                    call: "vkMapMemory",
                    source,
                });
            }
        };
        if !bytes.is_empty() {
            unsafe {
                std::ptr::copy_nonoverlapping(
                    bytes.as_ptr(),
                    pointer.cast::<u8>().add(padding as usize),
                    bytes.len(),
                );
            }
        }
        unsafe { context.device.unmap_memory(memory) };
        Ok(Self {
            buffer,
            memory,
            address: base + padding,
        })
    }

    fn destroy(self, context: &Context) {
        unsafe {
            context.device.destroy_buffer(self.buffer, None);
            context.device.free_memory(self.memory, None);
        }
    }
}

pub fn apply(
    scene: &mut Scene,
    federation: &Federation,
    capture: &Capture,
    frame: u32,
    patcher: &mut Patcher,
    kind: &HostEventKind,
    warnings: &mut Vec<String>,
) -> Result<(), Error> {
    match kind {
        HostEventKind::BuildAccelerationStructures { builds } => {
            for build in builds {
                let mut data = build.data.clone();
                let kind_code = serialized_kind(capture, build.destination);
                patcher.patch_serialized(build.destination, kind_code, &mut data)?;
                let realm = scene.owner(build.destination)?;
                let context = federation.realm(realm);
                deserialize_acceleration_structure(
                    scene,
                    context,
                    capture,
                    frame,
                    build.destination,
                    &data,
                )?;
            }
        }
        HostEventKind::CopyAccelerationStructure {
            source,
            destination,
            mode,
        } => {
            let realm = scene.owner(*destination)?;
            let context = federation.realm(realm);
            let source_handle = scene.acceleration_structure(*source)?.handle;
            let destination_handle = scene.acceleration_structure(*destination)?.handle;
            let info = vk::CopyAccelerationStructureInfoKHR::default()
                .src(source_handle)
                .dst(destination_handle)
                .mode(vk::CopyAccelerationStructureModeKHR::from_raw(*mode as i32));
            let (queue, family) = context.upload_queue(capture, frame)?;
            let recorded = context.one_shot(queue, family, |command_buffer| {
                unsafe {
                    context
                        .acceleration
                        .cmd_copy_acceleration_structure(command_buffer, &info)
                };
                acceleration_barrier(&context.device, command_buffer);
                Ok::<(), Error>(())
            });
            recorded??;
        }
        HostEventKind::CopyAccelerationStructureToMemory { .. }
        | HostEventKind::CopyMicromapToMemory { .. } => {}
        HostEventKind::CopyMemoryToAccelerationStructure {
            destination,
            mode,
            data,
        } => {
            let mut data = data.clone();
            let kind_code = serialized_kind(capture, *destination);
            patcher.patch_serialized(*destination, kind_code, &mut data)?;
            let realm = scene.owner(*destination)?;
            let context = federation.realm(realm);
            let destination_handle = scene.acceleration_structure(*destination)?.handle;
            let temporary = TemporaryBytes::create(context, &data, "host acceleration structure")?;
            let info = vk::CopyMemoryToAccelerationStructureInfoKHR::default()
                .src(vk::DeviceOrHostAddressConstKHR {
                    device_address: temporary.address,
                })
                .dst(destination_handle)
                .mode(vk::CopyAccelerationStructureModeKHR::from_raw(*mode as i32));
            let (queue, family) = context.upload_queue(capture, frame)?;
            let recorded = context.one_shot(queue, family, |command_buffer| {
                unsafe {
                    context
                        .acceleration
                        .cmd_copy_memory_to_acceleration_structure(command_buffer, &info)
                };
                acceleration_barrier(&context.device, command_buffer);
                Ok::<(), Error>(())
            });
            temporary.destroy(context);
            recorded??;
        }
        HostEventKind::BuildMicromaps { micromaps } => {
            for micromap in micromaps {
                let realm = scene.owner(micromap.destination)?;
                let context = federation.realm(realm);
                let destination_handle = scene.micromap(micromap.destination)?.handle;
                let Some(copy) = context.optional.cmd_copy_memory_to_micromap else {
                    return Err(Error::MissingExtension(
                        "VK_EXT_opacity_micromap, which the capture deserializes a micromap with",
                    ));
                };
                let temporary = TemporaryBytes::create(context, &micromap.data, "host micromap")?;
                let info = vk::CopyMemoryToMicromapInfoEXT::default()
                    .src(vk::DeviceOrHostAddressConstKHR {
                        device_address: temporary.address,
                    })
                    .dst(destination_handle)
                    .mode(vk::CopyMicromapModeEXT::DESERIALIZE);
                let (queue, family) = context.upload_queue(capture, frame)?;
                let recorded = context.one_shot(queue, family, |command_buffer| {
                    unsafe { copy(command_buffer, &info) };
                    micromap_barrier(&context.device, command_buffer);
                    Ok::<(), Error>(())
                });
                temporary.destroy(context);
                recorded??;
            }
        }
        HostEventKind::CopyMicromap {
            source,
            destination,
            mode,
        } => {
            let realm = scene.owner(*destination)?;
            let context = federation.realm(realm);
            let Some(copy) = context.optional.cmd_copy_micromap else {
                return Err(Error::MissingExtension(
                    "VK_EXT_opacity_micromap, which the capture copies a micromap with",
                ));
            };
            let info = vk::CopyMicromapInfoEXT::default()
                .src(scene.micromap(*source)?.handle)
                .dst(scene.micromap(*destination)?.handle)
                .mode(vk::CopyMicromapModeEXT::from_raw(*mode as i32));
            let (queue, family) = context.upload_queue(capture, frame)?;
            let recorded = context.one_shot(queue, family, |command_buffer| {
                unsafe { copy(command_buffer, &info) };
                micromap_barrier(&context.device, command_buffer);
                Ok::<(), Error>(())
            });
            recorded??;
        }
        HostEventKind::CopyMemoryToMicromap {
            destination,
            mode,
            data,
        } => {
            let realm = scene.owner(*destination)?;
            let context = federation.realm(realm);
            let Some(copy) = context.optional.cmd_copy_memory_to_micromap else {
                return Err(Error::MissingExtension(
                    "VK_EXT_opacity_micromap, which the capture deserializes a micromap with",
                ));
            };
            let destination_handle = scene.micromap(*destination)?.handle;
            let temporary = TemporaryBytes::create(context, data, "host micromap")?;
            let info = vk::CopyMemoryToMicromapInfoEXT::default()
                .src(vk::DeviceOrHostAddressConstKHR {
                    device_address: temporary.address,
                })
                .dst(destination_handle)
                .mode(vk::CopyMicromapModeEXT::from_raw(*mode as i32));
            let (queue, family) = context.upload_queue(capture, frame)?;
            let recorded = context.one_shot(queue, family, |command_buffer| {
                unsafe { copy(command_buffer, &info) };
                micromap_barrier(&context.device, command_buffer);
                Ok::<(), Error>(())
            });
            temporary.destroy(context);
            recorded??;
        }
        HostEventKind::WriteAccelerationStructuresProperties {
            structures,
            query_type,
            values,
        } => {
            let realm = scene.owner(structures.first().copied().ok_or(Error::MissingObject(0))?)?;
            let context = federation.realm(realm);
            let write = context
                .optional
                .write_acceleration_structures_properties
                .ok_or(Error::MissingExtension(
                    "VK_KHR_acceleration_structure, which the capture queries acceleration structure properties with",
                ))?;
            let handles = structures
                .iter()
                .map(|structure| scene.acceleration_structure(*structure))
                .collect::<Result<Vec<_>, _>>()?
                .into_iter()
                .map(|structure| structure.handle)
                .collect::<Vec<_>>();
            if handles.len() != values.len() {
                return Err(Error::UnsupportedCapture(
                    "a captured acceleration structure property query holds a different number of values than structures"
                        .to_owned(),
                ));
            }
            let query_type = vk::QueryType::from_raw(*query_type as i32);
            let results = query_properties(
                context,
                capture,
                frame,
                query_type,
                handles.len(),
                |command_buffer, query_pool| {
                    unsafe {
                        write(
                            command_buffer,
                            handles.len() as u32,
                            handles.as_ptr(),
                            query_type,
                            query_pool,
                            0,
                        )
                    };
                },
            )?;
            if results != *values {
                warnings.push(format!(
                    "host acceleration structure property query replayed {results:?} but the capture recorded {values:?}"
                ));
            }
        }
        HostEventKind::WriteMicromapsProperties {
            micromaps,
            query_type,
            values,
        } => {
            let realm = match micromaps.first().copied() {
                Some(micromap) => scene.owner(micromap)?,
                None => return Err(Error::MissingObject(0)),
            };
            let context = federation.realm(realm);
            let write = context.optional.cmd_write_micromaps_properties.ok_or(
                Error::MissingExtension(
                    "VK_EXT_opacity_micromap, which the capture queries micromap properties with",
                ),
            )?;
            let handles = micromaps
                .iter()
                .map(|micromap| scene.micromap(*micromap))
                .collect::<Result<Vec<_>, _>>()?
                .into_iter()
                .map(|micromap| micromap.handle)
                .collect::<Vec<_>>();
            if handles.len() != values.len() {
                return Err(Error::UnsupportedCapture(
                    "a captured micromap property query holds a different number of values than micromaps"
                        .to_owned(),
                ));
            }
            let query_type = vk::QueryType::from_raw(*query_type as i32);
            let results = query_properties(
                context,
                capture,
                frame,
                query_type,
                handles.len(),
                |command_buffer, query_pool| {
                    unsafe {
                        write(
                            command_buffer,
                            handles.len() as u32,
                            handles.as_ptr(),
                            query_type,
                            query_pool,
                            0,
                        )
                    };
                },
            )?;
            if results != *values {
                warnings.push(format!(
                    "host micromap property query replayed {results:?} but the capture recorded {values:?}"
                ));
            }
        }
        _ => {
            return Err(Error::UnsupportedCapture(
                "host acceleration replay received a host event that is not an acceleration operation"
                    .to_owned(),
            ));
        }
    }
    Ok(())
}

fn deserialize_acceleration_structure(
    scene: &Scene,
    context: &Context,
    capture: &Capture,
    frame: u32,
    destination: ObjectId,
    data: &[u8],
) -> Result<(), Error> {
    let destination_handle = scene.acceleration_structure(destination)?.handle;
    let temporary = TemporaryBytes::create(context, data, "host acceleration structure")?;
    let info = vk::CopyMemoryToAccelerationStructureInfoKHR::default()
        .src(vk::DeviceOrHostAddressConstKHR {
            device_address: temporary.address,
        })
        .dst(destination_handle)
        .mode(vk::CopyAccelerationStructureModeKHR::DESERIALIZE);
    let (queue, family) = context.upload_queue(capture, frame)?;
    let recorded = context.one_shot(queue, family, |command_buffer| {
        unsafe {
            context
                .acceleration
                .cmd_copy_memory_to_acceleration_structure(command_buffer, &info)
        };
        acceleration_barrier(&context.device, command_buffer);
        Ok::<(), Error>(())
    });
    temporary.destroy(context);
    recorded??;
    Ok(())
}

fn query_properties(
    context: &Context,
    capture: &Capture,
    frame: u32,
    query_type: vk::QueryType,
    count: usize,
    record: impl FnOnce(vk::CommandBuffer, vk::QueryPool),
) -> Result<Vec<u64>, Error> {
    let query_count = u32::try_from(count)
        .map_err(|_| Error::UnsupportedCapture("property query count exceeds u32".to_owned()))?;
    if query_count == 0 {
        return Err(Error::UnsupportedCapture(
            "a captured property query names no structures".to_owned(),
        ));
    }
    let create = vk::QueryPoolCreateInfo::default()
        .query_type(query_type)
        .query_count(query_count);
    let query_pool = check("vkCreateQueryPool", unsafe {
        context.device.create_query_pool(&create, None)
    })?;
    let (queue, family) = match context.upload_queue(capture, frame) {
        Ok(selected) => selected,
        Err(error) => {
            unsafe { context.device.destroy_query_pool(query_pool, None) };
            return Err(error);
        }
    };
    let outcome = context.one_shot(queue, family, |command_buffer| {
        unsafe {
            context
                .device
                .cmd_reset_query_pool(command_buffer, query_pool, 0, query_count)
        };
        record(command_buffer, query_pool);
        Ok::<(), Error>(())
    });
    let mut results = vec![0u64; count];
    let read = if outcome.as_ref().is_ok_and(Result::is_ok) {
        unsafe {
            (context.device.fp_v1_0().get_query_pool_results)(
                context.device.handle(),
                query_pool,
                0,
                query_count,
                results.len() * std::mem::size_of::<u64>(),
                results.as_mut_ptr().cast(),
                std::mem::size_of::<u64>() as u64,
                vk::QueryResultFlags::TYPE_64 | vk::QueryResultFlags::WAIT,
            )
        }
    } else {
        vk::Result::SUCCESS
    };
    unsafe {
        context.device.destroy_query_pool(query_pool, None);
    }
    outcome??;
    if read != vk::Result::SUCCESS {
        return Err(Error::Vulkan {
            call: "vkGetQueryPoolResults",
            source: read,
        });
    }
    Ok(results)
}
