use ash::vk::{self, Handle};
use godray_core::{ObjectId, ObjectKind};
use godray_model::vulkan::command::{put_buffer_slice, put_object, put_sbt_region, tag};
use godray_model::vulkan::{
    AccelerationStructureBuild, BufferSlice, BuildGeometry, BuildRange, BuildRanges, IndirectBuild,
    SbtRegion,
};

use crate::layer::emit::{emit_command, handle_of, note_geometry_resources, note_query};
use crate::layer::state::{self, tables};

pub(crate) fn buffer_slice(address: vk::DeviceAddress, subject: &str) -> Option<BufferSlice> {
    if address == 0 {
        return None;
    }
    let Some((buffer, offset)) = state::buffer_at_address(address) else {
        state::blocker_now(format!(
            "{subject} uses device address 0x{address:x}, which does not belong to a buffer whose address the capture saw, so the build cannot be replayed"
        ));
        return Some(BufferSlice {
            buffer: ObjectId::NONE,
            offset: 0,
        });
    };
    Some(BufferSlice { buffer, offset })
}

fn sbt_region(region: *const vk::StridedDeviceAddressRegionKHR) -> SbtRegion {
    let Some(region) = (unsafe { region.as_ref() }) else {
        return SbtRegion {
            buffer: ObjectId::NONE,
            offset: 0,
            stride: 0,
            size: 0,
        };
    };
    let empty = SbtRegion {
        buffer: ObjectId::NONE,
        offset: 0,
        stride: region.stride,
        size: region.size,
    };
    if region.device_address == 0 || region.size == 0 {
        return empty;
    }
    let Some((buffer, offset)) = state::buffer_at_address(region.device_address) else {
        state::blocker_now(format!(
            "a shader binding table region at device address 0x{:x} does not belong to a buffer whose address the capture saw, so the table cannot be rebuilt",
            region.device_address
        ));
        return empty;
    };
    SbtRegion {
        buffer,
        offset,
        stride: region.stride,
        size: region.size,
    }
}

fn micromap_geometry(
    triangles: &vk::AccelerationStructureGeometryTrianglesDataKHR<'_>,
) -> Option<godray_model::vulkan::MicromapGeometry> {
    let khr_type = godray_model::vulkan::acceleration::STRUCTURE_TYPE_ACCELERATION_STRUCTURE_TRIANGLES_OPACITY_MICROMAP_KHR;
    let ext_type =
        vk::StructureType::ACCELERATION_STRUCTURE_TRIANGLES_OPACITY_MICROMAP_EXT.as_raw();
    let mut has_khr = false;
    let mut has_ext = false;
    unsafe {
        crate::layer::ffi::chain_each(triangles.p_next, |kind| {
            if kind == khr_type {
                has_khr = true;
            } else if kind == ext_type {
                has_ext = true;
            } else {
                state::blocker_now(format!(
                    "an acceleration structure triangle geometry carried pNext structure {kind}, which godray does not model"
                ));
            }
        });
    }
    if has_khr && has_ext {
        state::blocker_now(
            "an acceleration structure triangle geometry carried both KHR and EXT opacity micromap structures"
                .to_owned(),
        );
        return None;
    }
    if has_khr {
        let pointer = unsafe {
            crate::layer::ffi::chain_find::<
                crate::layer::address::AccelerationStructureTrianglesOpacityMicromapKhr,
            >(triangles.p_next, khr_type)
        }?;
        let micromap = unsafe { &*pointer };
        if !micromap.p_next.is_null() {
            state::blocker_now(
                "an acceleration structure opacity micromap carried pNext structures, which godray does not model"
                    .to_owned(),
            );
        }
        let id = if micromap.micromap.is_null() {
            ObjectId::NONE
        } else {
            let id = state::object_id_of(
                ObjectKind::AccelerationStructure,
                handle_of(micromap.micromap),
            );
            if id.is_none() {
                state::blocker_now(
                    "an acceleration structure geometry referenced a micromap acceleration structure the capture never created"
                        .to_owned(),
                );
            }
            id
        };
        return Some(godray_model::vulkan::MicromapGeometry {
            micromap: id,
            index_type: micromap.index_type as u32,
            index_buffer: buffer_slice(
                micromap.index_buffer,
                "acceleration structure micromap indices",
            ),
            index_stride: micromap.index_stride,
            base_triangle: micromap.base_triangle,
            usage_counts: Vec::new(),
            khr: true,
        });
    }
    let pointer = unsafe {
        crate::layer::ffi::chain_find::<vk::AccelerationStructureTrianglesOpacityMicromapEXT<'_>>(
            triangles.p_next,
            ext_type,
        )
    }?;
    let micromap = unsafe { &*pointer };
    if !micromap.p_next.is_null() {
        state::blocker_now(
            "an acceleration structure opacity micromap carried pNext structures, which godray does not model"
                .to_owned(),
        );
    }
    let id = state::object_id_of(ObjectKind::Micromap, handle_of(micromap.micromap));
    if id.is_none() {
        state::blocker_now(
            "an acceleration structure geometry referenced a micromap the capture never created"
                .to_owned(),
        );
    }
    let index_buffer = crate::layer::emit::micromap::micromap_slice(
        micromap.index_buffer,
        "acceleration structure micromap indices",
    );
    Some(godray_model::vulkan::MicromapGeometry {
        micromap: id,
        index_type: micromap.index_type.as_raw() as u32,
        index_buffer,
        index_stride: micromap.index_stride,
        base_triangle: micromap.base_triangle,
        usage_counts: crate::layer::emit::micromap::micromap_usages(
            micromap.usage_counts_count,
            micromap.p_usage_counts,
            micromap.pp_usage_counts,
        ),
        khr: false,
    })
}

fn micromap_build_geometry(
    geometry: &vk::AccelerationStructureGeometryKHR<'_>,
) -> Option<BuildGeometry> {
    let data_type = godray_model::vulkan::acceleration::STRUCTURE_TYPE_ACCELERATION_STRUCTURE_GEOMETRY_MICROMAP_DATA_KHR;
    let mut has_data = false;
    unsafe {
        crate::layer::ffi::chain_each(geometry.p_next, |kind| {
            if kind == data_type {
                has_data = true;
            } else {
                state::blocker_now(format!(
                    "an acceleration structure micromap geometry carried pNext structure {kind}, which godray does not model"
                ));
            }
        });
    }
    if !has_data {
        state::blocker_now(
            "an acceleration structure micromap geometry carried no VkAccelerationStructureGeometryMicromapDataKHR structure"
                .to_owned(),
        );
        return None;
    }
    let pointer = unsafe {
        crate::layer::ffi::chain_find::<
            crate::layer::address::AccelerationStructureGeometryMicromapDataKhr,
        >(geometry.p_next, data_type)
    }?;
    let data = unsafe { &*pointer };
    if !data.p_next.is_null() {
        state::blocker_now(
            "a micromap geometry data structure carried pNext structures, which godray does not model"
                .to_owned(),
        );
    }
    Some(BuildGeometry::Micromap {
        flags: geometry.flags.as_raw(),
        usage_counts: crate::layer::emit::micromap::micromap_usages(
            data.usage_counts_count,
            data.p_usage_counts,
            data.pp_usage_counts,
        ),
        data: buffer_slice(data.data, "acceleration structure micromap data").unwrap_or(
            BufferSlice {
                buffer: ObjectId::NONE,
                offset: 0,
            },
        ),
        triangle_array: buffer_slice(
            data.triangle_array,
            "acceleration structure micromap triangles",
        )
        .unwrap_or(BufferSlice {
            buffer: ObjectId::NONE,
            offset: 0,
        }),
        triangle_stride: data.triangle_array_stride,
    })
}

fn chain_single<T>(
    geometry: &vk::AccelerationStructureGeometryKHR<'_>,
    expected: i32,
    subject: &str,
) -> Option<*const T> {
    let mut found = 0usize;
    unsafe {
        crate::layer::ffi::chain_each(geometry.p_next, |kind| {
            if kind == expected {
                found += 1;
            } else {
                state::blocker_now(format!(
                    "an acceleration structure {subject} geometry carried pNext structure {kind}, which godray does not model"
                ));
            }
        });
    }
    if found == 0 {
        state::blocker_now(format!(
            "an acceleration structure {subject} geometry carried no matching geometry data structure, so the build cannot be replayed"
        ));
        return None;
    }
    if found > 1 {
        state::blocker_now(format!(
            "an acceleration structure {subject} geometry carried {found} geometry data structures, so the build cannot be replayed"
        ));
        return None;
    }
    unsafe { crate::layer::ffi::chain_find::<T>(geometry.p_next, expected) }
}

fn spheres_build_geometry(
    geometry: &vk::AccelerationStructureGeometryKHR<'_>,
) -> Option<BuildGeometry> {
    let data_type = godray_model::vulkan::acceleration::STRUCTURE_TYPE_ACCELERATION_STRUCTURE_GEOMETRY_SPHERES_DATA_NV;
    let pointer = chain_single::<crate::layer::address::AccelerationStructureGeometrySpheresDataNv>(
        geometry, data_type, "spheres",
    )?;
    let data = unsafe { &*pointer };
    Some(BuildGeometry::Spheres {
        flags: geometry.flags.as_raw(),
        vertex_format: data.vertex_format as u32,
        vertex: buffer_slice(data.vertex_data, "acceleration structure sphere vertices").unwrap_or(
            BufferSlice {
                buffer: ObjectId::NONE,
                offset: 0,
            },
        ),
        vertex_stride: data.vertex_stride,
        radius_format: data.radius_format as u32,
        radius: buffer_slice(data.radius_data, "acceleration structure sphere radii").unwrap_or(
            BufferSlice {
                buffer: ObjectId::NONE,
                offset: 0,
            },
        ),
        radius_stride: data.radius_stride,
        index: buffer_slice(data.index_data, "acceleration structure sphere indices"),
        index_type: data.index_type as u32,
        index_stride: data.index_stride,
    })
}

fn lss_build_geometry(
    geometry: &vk::AccelerationStructureGeometryKHR<'_>,
) -> Option<BuildGeometry> {
    let data_type = godray_model::vulkan::acceleration::STRUCTURE_TYPE_ACCELERATION_STRUCTURE_GEOMETRY_LINEAR_SWEPT_SPHERES_DATA_NV;
    let pointer = chain_single::<
        crate::layer::address::AccelerationStructureGeometryLinearSweptSpheresDataNv,
    >(geometry, data_type, "linear swept spheres")?;
    let data = unsafe { &*pointer };
    Some(BuildGeometry::LinearSweptSpheres {
        flags: geometry.flags.as_raw(),
        vertex_format: data.vertex_format as u32,
        vertex: buffer_slice(
            data.vertex_data,
            "acceleration structure linear swept sphere vertices",
        )
        .unwrap_or(BufferSlice {
            buffer: ObjectId::NONE,
            offset: 0,
        }),
        vertex_stride: data.vertex_stride,
        radius_format: data.radius_format as u32,
        radius: buffer_slice(
            data.radius_data,
            "acceleration structure linear swept sphere radii",
        )
        .unwrap_or(BufferSlice {
            buffer: ObjectId::NONE,
            offset: 0,
        }),
        radius_stride: data.radius_stride,
        index: buffer_slice(
            data.index_data,
            "acceleration structure linear swept sphere indices",
        ),
        index_type: data.index_type as u32,
        index_stride: data.index_stride,
        indexing_mode: data.indexing_mode as u32,
        end_caps_mode: data.end_caps_mode as u32,
    })
}

fn dense_geometry_format_triangles_build_geometry(
    geometry: &vk::AccelerationStructureGeometryKHR<'_>,
) -> Option<BuildGeometry> {
    let data_type = godray_model::vulkan::acceleration::STRUCTURE_TYPE_ACCELERATION_STRUCTURE_DENSE_GEOMETRY_FORMAT_TRIANGLES_DATA_AMDX;
    let pointer = chain_single::<
        crate::layer::address::AccelerationStructureDenseGeometryFormatTrianglesDataAmdx,
    >(geometry, data_type, "dense geometry format triangles")?;
    let data = unsafe { &*pointer };
    if !data.p_next.is_null() {
        state::blocker_now(
            "an acceleration structure dense geometry format triangles data structure carried pNext structures, which godray does not model"
                .to_owned(),
        );
    }
    Some(BuildGeometry::DenseGeometryFormatTriangles {
        flags: geometry.flags.as_raw(),
        compressed_data: buffer_slice(
            data.compressed_data,
            "acceleration structure dense geometry format triangles data",
        )
        .unwrap_or(BufferSlice {
            buffer: ObjectId::NONE,
            offset: 0,
        }),
        data_size: data.data_size,
        num_triangles: data.num_triangles,
        num_vertices: data.num_vertices,
        max_primitive_index: data.max_primitive_index,
        max_geometry_index: data.max_geometry_index,
        format: data.format as u32,
    })
}

fn build_geometry(geometry: &vk::AccelerationStructureGeometryKHR<'_>) -> Option<BuildGeometry> {
    let flags = geometry.flags.as_raw();
    let geometry_type = geometry.geometry_type.as_raw() as u32;
    if geometry_type == godray_model::vulkan::acceleration::GEOMETRY_TYPE_MICROMAP_KHR {
        return micromap_build_geometry(geometry);
    }
    if geometry_type == godray_model::vulkan::acceleration::GEOMETRY_TYPE_SPHERES_NV {
        return spheres_build_geometry(geometry);
    }
    if geometry_type == godray_model::vulkan::acceleration::GEOMETRY_TYPE_LINEAR_SWEPT_SPHERES_NV {
        return lss_build_geometry(geometry);
    }
    if geometry_type
        == godray_model::vulkan::acceleration::GEOMETRY_TYPE_DENSE_GEOMETRY_FORMAT_TRIANGLES_AMDX
    {
        return dense_geometry_format_triangles_build_geometry(geometry);
    }
    if !geometry.p_next.is_null() {
        state::blocker_now(
            "an acceleration structure geometry carried pNext structures, which godray does not model"
                .to_owned(),
        );
    }
    Some(match geometry.geometry_type {
        vk::GeometryTypeKHR::TRIANGLES => {
            let triangles = unsafe { geometry.geometry.triangles };
            BuildGeometry::Triangles {
                micromap: micromap_geometry(&triangles),
                flags,
                vertex: buffer_slice(
                    unsafe { triangles.vertex_data.device_address },
                    "acceleration structure triangle vertices",
                )
                .unwrap_or(BufferSlice {
                    buffer: ObjectId::NONE,
                    offset: 0,
                }),
                vertex_format: triangles.vertex_format.as_raw() as u32,
                vertex_stride: triangles.vertex_stride,
                max_vertex: triangles.max_vertex,
                index: buffer_slice(
                    unsafe { triangles.index_data.device_address },
                    "acceleration structure triangle indices",
                ),
                index_type: triangles.index_type.as_raw() as u32,
                transform: buffer_slice(
                    unsafe { triangles.transform_data.device_address },
                    "acceleration structure triangle transforms",
                ),
            }
        }
        vk::GeometryTypeKHR::AABBS => {
            let aabbs = unsafe { geometry.geometry.aabbs };
            BuildGeometry::Aabbs {
                flags,
                aabbs: buffer_slice(
                    unsafe { aabbs.data.device_address },
                    "acceleration structure bounding boxes",
                )
                .unwrap_or(BufferSlice {
                    buffer: ObjectId::NONE,
                    offset: 0,
                }),
                stride: aabbs.stride,
            }
        }
        vk::GeometryTypeKHR::INSTANCES => {
            let instances = unsafe { geometry.geometry.instances };
            BuildGeometry::Instances {
                flags,
                array_of_pointers: instances.array_of_pointers == vk::TRUE,
                instances: buffer_slice(
                    unsafe { instances.data.device_address },
                    "acceleration structure instances",
                )
                .unwrap_or(BufferSlice {
                    buffer: ObjectId::NONE,
                    offset: 0,
                }),
            }
        }
        other => {
            state::blocker_now(format!(
                "an acceleration structure build used geometry type {}, which godray does not model",
                other.as_raw()
            ));
            return None;
        }
    })
}

fn acceleration_structure_build(
    info: &vk::AccelerationStructureBuildGeometryInfoKHR<'_>,
) -> AccelerationStructureBuild {
    let destination = state::object_id_of(
        ObjectKind::AccelerationStructure,
        handle_of(info.dst_acceleration_structure),
    );
    let source = if info.src_acceleration_structure.is_null() {
        None
    } else {
        Some(state::object_id_of(
            ObjectKind::AccelerationStructure,
            handle_of(info.src_acceleration_structure),
        ))
    };
    let geometries = if !info.p_geometries.is_null() {
        unsafe { std::slice::from_raw_parts(info.p_geometries, info.geometry_count as usize) }
            .iter()
            .map(|geometry| geometry as *const vk::AccelerationStructureGeometryKHR<'_>)
            .collect::<Vec<_>>()
    } else if !info.pp_geometries.is_null() {
        unsafe {
            std::slice::from_raw_parts(info.pp_geometries, info.geometry_count as usize).to_vec()
        }
    } else {
        Vec::new()
    };
    if !info.p_next.is_null() {
        state::blocker_now(
            "an acceleration structure build carried pNext structures, which godray does not model"
                .to_owned(),
        );
    }
    let geometries = geometries
        .iter()
        .filter_map(|geometry| {
            let geometry = unsafe { geometry.as_ref() }?;
            build_geometry(geometry)
        })
        .collect();
    let scratch = buffer_slice(
        unsafe { info.scratch_data.device_address },
        "acceleration structure build scratch memory",
    )
    .unwrap_or(BufferSlice {
        buffer: ObjectId::NONE,
        offset: 0,
    });
    AccelerationStructureBuild {
        destination,
        source,
        ty: info.ty.as_raw() as u32,
        flags: info.flags.as_raw(),
        mode: info.mode.as_raw() as u32,
        geometries,
        ranges: BuildRanges::Direct(Vec::new()),
        scratch,
    }
}

fn note_build_resources(
    state: &mut crate::layer::state::RecordingState,
    build: &AccelerationStructureBuild,
) {
    if !build.destination.is_none() {
        state.use_resource(build.destination);
    }
    if let Some(source) = build.source.filter(|source| !source.is_none()) {
        state.use_resource(source);
    }
    for geometry in &build.geometries {
        note_geometry_resources(state, geometry);
    }
    if let Some((indirect, _)) = build.ranges.indirect()
        && !indirect.address.buffer.is_none()
    {
        state.use_resource(indirect.address.buffer);
    }
}

fn emit_build_acceleration_structures(
    entry: &crate::layer::state::RecordingEntry,
    builds: &[AccelerationStructureBuild],
) {
    emit_command(entry, |state, writer| {
        writer.u8(tag::BUILD_ACCELERATION_STRUCTURES);
        writer
            .count(builds.len())
            .expect("godray build count fits the capture format");
        for build in builds {
            godray_model::vulkan::command::put_build(writer, build)
                .expect("godray acceleration structure build fits the capture format");
        }
        for build in builds {
            if let Some((indirect, _)) = build.ranges.indirect()
                && !indirect.address.buffer.is_none()
            {
                let size =
                    u64::from(indirect.geometry_count).saturating_mul(u64::from(indirect.stride));
                state
                    .range_arrays
                    .push((indirect.address.buffer, indirect.address.offset, size));
            }
            for (index, geometry) in build.geometries.iter().enumerate() {
                let BuildGeometry::Instances {
                    instances,
                    array_of_pointers: true,
                    ..
                } = geometry
                else {
                    continue;
                };
                if instances.buffer.is_none() {
                    continue;
                }
                let direct = build.ranges.direct().and_then(|ranges| ranges.get(index));
                let (start, size) = match direct {
                    Some(range) => (
                        instances
                            .offset
                            .saturating_add(u64::from(range.primitive_offset).saturating_mul(8)),
                        u64::from(range.primitive_count).saturating_mul(8),
                    ),
                    None => (instances.offset, 0),
                };
                state
                    .instance_pointers
                    .push((instances.buffer, start, size));
            }
        }
        for build in builds {
            note_build_resources(state, build);
            if !build.scratch.buffer.is_none() {
                state
                    .transfer_writes
                    .push(crate::layer::state::WriteNote::bytes(
                        build.scratch.buffer,
                        0,
                        u64::MAX,
                    ));
            }
            if let Some((backing, backing_offset)) =
                crate::layer::state::acceleration_backing(build.destination)
            {
                state
                    .transfer_writes
                    .push(crate::layer::state::WriteNote::bytes(
                        backing,
                        backing_offset,
                        u64::MAX,
                    ));
            }
        }
    });
}

pub fn build_acceleration_structures(
    entry: &crate::layer::state::RecordingEntry,
    build_count: u32,
    build_infos: *const vk::AccelerationStructureBuildGeometryInfoKHR<'_>,
    ranges: *const *const vk::AccelerationStructureBuildRangeInfoKHR,
) {
    if !tables().capturing() {
        return;
    }
    if build_infos.is_null() {
        state::warning_now(
            "vkCmdBuildAccelerationStructuresKHR was recorded with no build infos, so nothing was captured"
                .to_owned(),
        );
        return;
    }
    let infos = unsafe { std::slice::from_raw_parts(build_infos, build_count as usize) };
    let range_pointers = if ranges.is_null() {
        Vec::new()
    } else {
        unsafe { std::slice::from_raw_parts(ranges, build_count as usize) }.to_vec()
    };
    let builds: Vec<AccelerationStructureBuild> = infos
        .iter()
        .enumerate()
        .map(|(index, info)| {
            let range = range_pointers
                .get(index)
                .copied()
                .unwrap_or(std::ptr::null());
            let mut build = acceleration_structure_build(info);
            let dense = build
                .geometries
                .iter()
                .any(BuildGeometry::is_dense_geometry_format);
            let ranges = if info.ty.as_raw()
                == godray_model::vulkan::acceleration::ACCELERATION_STRUCTURE_TYPE_OPACITY_MICROMAP_KHR
                    as i32
                || dense
            {
                vec![BuildRange::default(); info.geometry_count as usize]
            } else if range.is_null() {
                state::blocker_now(
                    "a vkCmdBuildAccelerationStructuresKHR build omitted its range info, so the build cannot be replayed"
                        .to_owned(),
                );
                Vec::new()
            } else {
                unsafe { std::slice::from_raw_parts(range, info.geometry_count as usize) }
                    .iter()
                    .map(build_range_of)
                    .collect()
            };
            build.ranges = BuildRanges::Direct(ranges);
            build
        })
        .collect();
    for build in &builds {
        state::note_acceleration_build(build);
    }
    emit_build_acceleration_structures(entry, &builds);
}

fn build_range_of(range: &vk::AccelerationStructureBuildRangeInfoKHR) -> BuildRange {
    BuildRange {
        primitive_count: range.primitive_count,
        primitive_offset: range.primitive_offset,
        first_vertex: range.first_vertex,
        transform_offset: range.transform_offset,
    }
}

pub fn build_acceleration_structures_indirect(
    entry: &crate::layer::state::RecordingEntry,
    build_count: u32,
    build_infos: *const vk::AccelerationStructureBuildGeometryInfoKHR<'_>,
    addresses: *const vk::DeviceAddress,
    strides: *const u32,
    counts: *const *const u32,
) {
    if !tables().capturing() {
        return;
    }
    if build_infos.is_null() {
        state::warning_now(
            "vkCmdBuildAccelerationStructuresIndirectKHR was recorded with no build infos, so nothing was captured"
                .to_owned(),
        );
        return;
    }
    if addresses.is_null() || strides.is_null() || counts.is_null() {
        state::blocker_now(
            "vkCmdBuildAccelerationStructuresIndirectKHR was recorded without its indirect addresses, strides or primitive counts, so the build cannot be replayed"
                .to_owned(),
        );
        return;
    }
    let infos = unsafe { std::slice::from_raw_parts(build_infos, build_count as usize) };
    let addresses = unsafe { std::slice::from_raw_parts(addresses, build_count as usize) };
    let strides = unsafe { std::slice::from_raw_parts(strides, build_count as usize) };
    let counts = unsafe { std::slice::from_raw_parts(counts, build_count as usize) };
    let mut builds = Vec::with_capacity(infos.len());
    for (index, info) in infos.iter().enumerate() {
        if info.ty.as_raw()
            == godray_model::vulkan::acceleration::ACCELERATION_STRUCTURE_TYPE_OPACITY_MICROMAP_KHR
                as i32
        {
            state::blocker_now(
                "vkCmdBuildAccelerationStructuresIndirectKHR cannot build opacity micromaps"
                    .to_owned(),
            );
            return;
        }
        let mut build = acceleration_structure_build(info);
        let address = addresses[index];
        let count = counts[index];
        if count.is_null() {
            state::blocker_now(
                "vkCmdBuildAccelerationStructuresIndirectKHR carried no primitive count bound, so the build cannot be replayed"
                    .to_owned(),
            );
            return;
        }
        let max_primitive_counts =
            unsafe { std::slice::from_raw_parts(count, info.geometry_count as usize).to_vec() };
        let address = buffer_slice(
            address,
            "vkCmdBuildAccelerationStructuresIndirectKHR build range",
        )
        .unwrap_or(BufferSlice {
            buffer: ObjectId::NONE,
            offset: 0,
        });
        build.ranges = BuildRanges::Indirect {
            indirect: IndirectBuild {
                address,
                stride: strides[index],
                geometry_count: info.geometry_count,
            },
            max_primitive_counts,
        };
        builds.push(build);
    }
    for build in &builds {
        state::note_acceleration_build(build);
    }
    emit_build_acceleration_structures(entry, &builds);
}

pub fn copy_acceleration_structure(
    entry: &crate::layer::state::RecordingEntry,
    info: &vk::CopyAccelerationStructureInfoKHR<'_>,
) {
    if !tables().capturing() {
        return;
    }
    let source = state::object_id_of(ObjectKind::AccelerationStructure, handle_of(info.src));
    let destination = state::object_id_of(ObjectKind::AccelerationStructure, handle_of(info.dst));
    if info.mode == vk::CopyAccelerationStructureModeKHR::CLONE
        || info.mode == vk::CopyAccelerationStructureModeKHR::COMPACT
    {
        state::note_acceleration_clone(
            source,
            destination,
            info.mode == vk::CopyAccelerationStructureModeKHR::COMPACT,
        );
    }
    let mode = info.mode.as_raw() as u32;
    emit_command(entry, |state, writer| {
        writer.u8(tag::COPY_ACCELERATION_STRUCTURE);
        put_object(writer, source);
        put_object(writer, destination);
        writer.u32(mode);
        state.use_resource(source);
        state.use_resource(destination);
        if let Some((backing, backing_offset)) =
            crate::layer::state::acceleration_backing(destination)
        {
            state
                .transfer_writes
                .push(crate::layer::state::WriteNote::bytes(
                    backing,
                    backing_offset,
                    u64::MAX,
                ));
        }
    });
}

pub fn copy_acceleration_structure_to_memory(
    entry: &crate::layer::state::RecordingEntry,
    info: &vk::CopyAccelerationStructureToMemoryInfoKHR<'_>,
) {
    if !tables().capturing() {
        return;
    }
    let source = state::object_id_of(ObjectKind::AccelerationStructure, handle_of(info.src));
    let destination = buffer_slice(
        unsafe { info.dst.device_address },
        "vkCmdCopyAccelerationStructureToMemoryKHR destination",
    )
    .unwrap_or(BufferSlice {
        buffer: ObjectId::NONE,
        offset: 0,
    });
    let mode = info.mode.as_raw() as u32;
    emit_command(entry, |state, writer| {
        writer.u8(tag::COPY_ACCELERATION_STRUCTURE_TO_MEMORY);
        put_object(writer, source);
        put_buffer_slice(writer, &destination);
        writer.u32(mode);
        state.use_resource(source);
        if !destination.buffer.is_none() {
            state.use_resource(destination.buffer);
            state
                .transfer_writes
                .push(crate::layer::state::WriteNote::bytes(
                    destination.buffer,
                    destination.offset,
                    u64::MAX,
                ));
        }
    });
}

pub fn copy_memory_to_acceleration_structure(
    entry: &crate::layer::state::RecordingEntry,
    info: &vk::CopyMemoryToAccelerationStructureInfoKHR<'_>,
) {
    if !tables().capturing() {
        return;
    }
    let source = buffer_slice(
        unsafe { info.src.device_address },
        "vkCmdCopyMemoryToAccelerationStructureKHR source",
    )
    .unwrap_or(BufferSlice {
        buffer: ObjectId::NONE,
        offset: 0,
    });
    let destination = state::object_id_of(ObjectKind::AccelerationStructure, handle_of(info.dst));
    let mode = info.mode.as_raw() as u32;
    emit_command(entry, |state, writer| {
        writer.u8(tag::COPY_MEMORY_TO_ACCELERATION_STRUCTURE);
        put_buffer_slice(writer, &source);
        put_object(writer, destination);
        writer.u32(mode);
        if !source.buffer.is_none() {
            state.use_resource(source.buffer);
        }
        state.use_resource(destination);
        if let Some((backing, backing_offset)) =
            crate::layer::state::acceleration_backing(destination)
        {
            state
                .transfer_writes
                .push(crate::layer::state::WriteNote::bytes(
                    backing,
                    backing_offset,
                    u64::MAX,
                ));
        }
    });
}

pub fn trace_rays(
    entry: &crate::layer::state::RecordingEntry,
    raygen: *const vk::StridedDeviceAddressRegionKHR,
    miss: *const vk::StridedDeviceAddressRegionKHR,
    hit: *const vk::StridedDeviceAddressRegionKHR,
    callable: *const vk::StridedDeviceAddressRegionKHR,
    width: u32,
    height: u32,
    depth: u32,
) {
    if !tables().capturing() {
        return;
    }
    let raygen = sbt_region(raygen);
    let miss = sbt_region(miss);
    let hit = sbt_region(hit);
    let callable = sbt_region(callable);
    emit_command(entry, |state, writer| {
        writer.u8(tag::TRACE_RAYS);
        put_sbt_region(writer, &raygen);
        put_sbt_region(writer, &miss);
        put_sbt_region(writer, &hit);
        put_sbt_region(writer, &callable);
        writer.u32(width);
        writer.u32(height);
        writer.u32(depth);
        for region in [&raygen, &miss, &hit, &callable] {
            if !region.buffer.is_none() {
                state.use_resource(region.buffer);
            }
        }
        state.note_conservative_shader_writes();
    });
}

pub fn trace_rays_indirect(
    entry: &crate::layer::state::RecordingEntry,
    raygen: *const vk::StridedDeviceAddressRegionKHR,
    miss: *const vk::StridedDeviceAddressRegionKHR,
    hit: *const vk::StridedDeviceAddressRegionKHR,
    callable: *const vk::StridedDeviceAddressRegionKHR,
    address: vk::DeviceAddress,
) {
    if !tables().capturing() {
        return;
    }
    let dispatch =
        buffer_slice(address, "vkCmdTraceRaysIndirectKHR dispatch").unwrap_or(BufferSlice {
            buffer: ObjectId::NONE,
            offset: 0,
        });
    let raygen = sbt_region(raygen);
    let miss = sbt_region(miss);
    let hit = sbt_region(hit);
    let callable = sbt_region(callable);
    emit_command(entry, |state, writer| {
        writer.u8(tag::TRACE_RAYS_INDIRECT);
        put_sbt_region(writer, &raygen);
        put_sbt_region(writer, &miss);
        put_sbt_region(writer, &hit);
        put_sbt_region(writer, &callable);
        put_buffer_slice(writer, &dispatch);
        if !dispatch.buffer.is_none() {
            state.use_resource(dispatch.buffer);
        }
        for region in [&raygen, &miss, &hit, &callable] {
            if !region.buffer.is_none() {
                state.use_resource(region.buffer);
            }
        }
        state.note_conservative_shader_writes();
    });
}

pub fn trace_rays_indirect2(
    entry: &crate::layer::state::RecordingEntry,
    address: vk::DeviceAddress,
) {
    if !tables().capturing() {
        return;
    }
    let Some(dispatch) = buffer_slice(address, "vkCmdTraceRaysIndirect2KHR dispatch") else {
        state::blocker_now(
            "vkCmdTraceRaysIndirect2KHR read its dispatch size and shader binding table addresses from a null device address, so the call cannot be replayed"
                .to_owned(),
        );
        return;
    };
    emit_command(entry, |state, writer| {
        writer.u8(tag::TRACE_RAYS_INDIRECT2);
        put_buffer_slice(writer, &dispatch);
        if !dispatch.buffer.is_none() {
            state.indirect2.push((state.commands, dispatch));
        }
        if !dispatch.buffer.is_none() {
            state.use_resource(dispatch.buffer);
        }
        state.note_conservative_shader_writes();
    });
}

pub fn set_ray_tracing_pipeline_stack_size(entry: &crate::layer::state::RecordingEntry, size: u32) {
    if !tables().capturing() {
        return;
    }
    emit_command(entry, |_state, writer| {
        writer.u8(tag::SET_RAY_TRACING_PIPELINE_STACK_SIZE);
        writer.u32(size);
    });
}

pub fn write_acceleration_structures_properties(
    entry: &crate::layer::state::RecordingEntry,
    count: u32,
    structures: *const vk::AccelerationStructureKHR,
    query_type: vk::QueryType,
    query_pool: vk::QueryPool,
    first: u32,
) {
    if !tables().capturing() {
        return;
    }
    let handles: &[vk::AccelerationStructureKHR] = if structures.is_null() {
        &[]
    } else {
        unsafe { std::slice::from_raw_parts(structures, count as usize) }
    };
    let structures = handles
        .iter()
        .map(|structure| {
            state::object_id_of(ObjectKind::AccelerationStructure, handle_of(*structure))
        })
        .collect();
    emit_write_acceleration_structures_properties(entry, structures, query_type, query_pool, first);
}

fn emit_write_acceleration_structures_properties(
    entry: &crate::layer::state::RecordingEntry,
    structures: Vec<ObjectId>,
    query_type: vk::QueryType,
    query_pool: vk::QueryPool,
    first: u32,
) {
    let pool = state::object_id_of(ObjectKind::QueryPool, handle_of(query_pool));
    let query_type = query_type.as_raw() as u32;
    emit_command(entry, |state, writer| {
        writer.u8(tag::WRITE_ACCELERATION_STRUCTURES_PROPERTIES);
        writer
            .count(structures.len())
            .expect("godray structure count fits the capture format");
        for structure in &structures {
            writer.u32(structure.raw());
        }
        writer.u32(query_type);
        put_object(writer, pool);
        writer.u32(first);
        for structure in structures.iter().copied().filter(|id| !id.is_none()) {
            state.use_resource(structure);
        }
        state.use_resource(pool);
        let end = first.saturating_add(structures.len() as u32);
        note_query(state, pool, first..end);
    });
}

pub fn write_acceleration_structures_properties_nv(
    entry: &crate::layer::state::RecordingEntry,
    count: u32,
    structures: *const vk::AccelerationStructureNV,
    query_type: vk::QueryType,
    query_pool: vk::QueryPool,
    first: u32,
) {
    if !tables().capturing() {
        return;
    }
    let handles: &[vk::AccelerationStructureNV] = if structures.is_null() {
        &[]
    } else {
        unsafe { std::slice::from_raw_parts(structures, count as usize) }
    };
    let structures = handles
        .iter()
        .map(|structure| {
            state::object_id_of(ObjectKind::AccelerationStructure, handle_of(*structure))
        })
        .collect();
    emit_write_acceleration_structures_properties(entry, structures, query_type, query_pool, first);
}

fn buffer_slice_of_handle(buffer: vk::Buffer, offset: u64, subject: &str) -> Option<BufferSlice> {
    if buffer.is_null() {
        return None;
    }
    let id = state::object_id_of(ObjectKind::Buffer, handle_of(buffer));
    if id.is_none() {
        state::blocker_now(format!(
            "{subject} references a buffer handle that the capture never created, so the acceleration structure cannot be replayed"
        ));
        return Some(BufferSlice {
            buffer: ObjectId::NONE,
            offset: 0,
        });
    }
    Some(BufferSlice { buffer: id, offset })
}

pub fn build_acceleration_structure_nv(
    entry: &crate::layer::state::RecordingEntry,
    info: *const vk::AccelerationStructureInfoNV<'_>,
    instance_data: vk::Buffer,
    instance_offset: vk::DeviceSize,
    update: vk::Bool32,
    destination: vk::AccelerationStructureNV,
    source: vk::AccelerationStructureNV,
    scratch: vk::Buffer,
    scratch_offset: vk::DeviceSize,
) {
    if !tables().capturing() {
        return;
    }
    let Some(info) = (unsafe { info.as_ref() }) else {
        state::blocker_now(
            "vkCmdBuildAccelerationStructureNV was recorded with no build info, so the build cannot be replayed"
                .to_owned(),
        );
        return;
    };
    let destination =
        state::object_id_of(ObjectKind::AccelerationStructure, handle_of(destination));
    let source = if source.is_null() {
        None
    } else {
        Some(state::object_id_of(
            ObjectKind::AccelerationStructure,
            handle_of(source),
        ))
    };
    let mut geometries = Vec::new();
    let mut ranges = Vec::new();
    if info.ty == vk::AccelerationStructureTypeKHR::TOP_LEVEL {
        let instances = buffer_slice_of_handle(
            instance_data,
            instance_offset,
            "vkCmdBuildAccelerationStructureNV instance data",
        )
        .unwrap_or(BufferSlice {
            buffer: ObjectId::NONE,
            offset: 0,
        });
        geometries.push(BuildGeometry::Instances {
            flags: 0,
            instances,
            array_of_pointers: false,
        });
        ranges.push(BuildRange {
            primitive_count: info.instance_count,
            primitive_offset: 0,
            first_vertex: 0,
            transform_offset: 0,
        });
    } else {
        if info.geometry_count != 0 && info.p_geometries.is_null() {
            state::blocker_now(
                "vkCmdBuildAccelerationStructureNV declared geometries with a null geometry pointer, so the build cannot be replayed"
                    .to_owned(),
            );
            return;
        }
        let input = if info.p_geometries.is_null() {
            &[][..]
        } else {
            unsafe { std::slice::from_raw_parts(info.p_geometries, info.geometry_count as usize) }
        };
        for geometry in input {
            if let Some((geometry, range)) = crate::layer::translate::nv_geometry(geometry) {
                geometries.push(geometry);
                ranges.push(range);
            }
        }
    }
    let scratch = buffer_slice_of_handle(
        scratch,
        scratch_offset,
        "vkCmdBuildAccelerationStructureNV scratch buffer",
    )
    .unwrap_or(BufferSlice {
        buffer: ObjectId::NONE,
        offset: 0,
    });
    let build = AccelerationStructureBuild {
        destination,
        source,
        ty: info.ty.as_raw() as u32,
        flags: info.flags.as_raw(),
        mode: if update == vk::TRUE { 1 } else { 0 },
        geometries,
        ranges: BuildRanges::Direct(ranges),
        scratch,
    };
    state::note_acceleration_build(&build);
    emit_build_acceleration_structures(entry, &[build]);
}

pub fn copy_acceleration_structure_nv(
    entry: &crate::layer::state::RecordingEntry,
    destination: vk::AccelerationStructureNV,
    source: vk::AccelerationStructureNV,
    mode: vk::CopyAccelerationStructureModeKHR,
) {
    if !tables().capturing() {
        return;
    }
    let source = state::object_id_of(ObjectKind::AccelerationStructure, handle_of(source));
    let destination =
        state::object_id_of(ObjectKind::AccelerationStructure, handle_of(destination));
    if mode == vk::CopyAccelerationStructureModeKHR::CLONE
        || mode == vk::CopyAccelerationStructureModeKHR::COMPACT
    {
        state::note_acceleration_clone(
            source,
            destination,
            mode == vk::CopyAccelerationStructureModeKHR::COMPACT,
        );
    }
    let mode = mode.as_raw() as u32;
    emit_command(entry, |state, writer| {
        writer.u8(tag::COPY_ACCELERATION_STRUCTURE);
        put_object(writer, source);
        put_object(writer, destination);
        writer.u32(mode);
        state.use_resource(source);
        state.use_resource(destination);
    });
}

fn nv_sbt_region(buffer: vk::Buffer, offset: u64, stride: u64, subject: &str) -> SbtRegion {
    if buffer.is_null() {
        return SbtRegion::default();
    }
    let id = state::object_id_of(ObjectKind::Buffer, handle_of(buffer));
    if id.is_none() {
        state::blocker_now(format!(
            "{subject} uses a buffer the capture never created, so the shader binding table cannot be rebuilt"
        ));
        return SbtRegion::default();
    }
    let size = state::buffer_size(id).unwrap_or(0);
    SbtRegion {
        buffer: id,
        offset,
        stride,
        size: size.saturating_sub(offset),
    }
}

pub fn trace_rays_nv(
    entry: &crate::layer::state::RecordingEntry,
    raygen_buffer: vk::Buffer,
    raygen_offset: vk::DeviceSize,
    miss_buffer: vk::Buffer,
    miss_offset: vk::DeviceSize,
    miss_stride: vk::DeviceSize,
    hit_buffer: vk::Buffer,
    hit_offset: vk::DeviceSize,
    hit_stride: vk::DeviceSize,
    callable_buffer: vk::Buffer,
    callable_offset: vk::DeviceSize,
    callable_stride: vk::DeviceSize,
    width: u32,
    height: u32,
    depth: u32,
) {
    if !tables().capturing() {
        return;
    }
    let raygen = nv_sbt_region(
        raygen_buffer,
        raygen_offset,
        0,
        "vkCmdTraceRaysNV raygen table",
    );
    let miss = nv_sbt_region(
        miss_buffer,
        miss_offset,
        miss_stride,
        "vkCmdTraceRaysNV miss table",
    );
    let hit = nv_sbt_region(
        hit_buffer,
        hit_offset,
        hit_stride,
        "vkCmdTraceRaysNV hit table",
    );
    let callable = nv_sbt_region(
        callable_buffer,
        callable_offset,
        callable_stride,
        "vkCmdTraceRaysNV callable table",
    );
    emit_command(entry, |state, writer| {
        writer.u8(tag::TRACE_RAYS_NV);
        put_sbt_region(writer, &raygen);
        put_sbt_region(writer, &miss);
        put_sbt_region(writer, &hit);
        put_sbt_region(writer, &callable);
        writer.u32(width);
        writer.u32(height);
        writer.u32(depth);
        for region in [&raygen, &miss, &hit, &callable] {
            if !region.buffer.is_none() {
                state.use_resource(region.buffer);
            }
        }
        state.note_conservative_shader_writes();
    });
}
