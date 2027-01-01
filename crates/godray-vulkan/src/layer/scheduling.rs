use std::ffi::c_void;

use ash::vk;

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct ComputeOccupancyPriorityParametersNv {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub occupancy_priority: f32,
    pub occupancy_throttling: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct DispatchParametersArm {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub work_group_batch_size: u32,
    pub max_queued_work_group_batches: u32,
    pub max_warps_per_shader_core: u32,
}

pub type FnCmdSetComputeOccupancyPriorityNv =
    unsafe extern "system" fn(vk::CommandBuffer, *const ComputeOccupancyPriorityParametersNv);
pub type FnCmdSetDispatchParametersArm =
    unsafe extern "system" fn(vk::CommandBuffer, *const DispatchParametersArm);

const _: () = {
    assert!(std::mem::size_of::<ComputeOccupancyPriorityParametersNv>() == 24);
    assert!(std::mem::size_of::<DispatchParametersArm>() == 32);
};

pub unsafe extern "system" fn set_compute_occupancy_priority(
    command_buffer: vk::CommandBuffer,
    parameters: *const ComputeOccupancyPriorityParametersNv,
) {
    crate::layer::state::with_command_buffer(
        command_buffer,
        |next, entry| {
            let Some(set) = crate::layer::state::next_function(
                next.cmd_set_compute_occupancy_priority_nv,
                "vkCmdSetComputeOccupancyPriorityNV",
            ) else {
                return;
            };
            unsafe { set(command_buffer, parameters) };
            if parameters.is_null() {
                return;
            }
            let parameters = unsafe { &*parameters };
            crate::layer::emit::dynamic::set_compute_occupancy_priority(
                entry,
                parameters.occupancy_priority,
                parameters.occupancy_throttling,
            );
        },
        || {},
    );
}

pub unsafe extern "system" fn set_dispatch_parameters(
    command_buffer: vk::CommandBuffer,
    parameters: *const DispatchParametersArm,
) {
    crate::layer::state::with_command_buffer(
        command_buffer,
        |next, entry| {
            let Some(set) = crate::layer::state::next_function(
                next.cmd_set_dispatch_parameters_arm,
                "vkCmdSetDispatchParametersARM",
            ) else {
                return;
            };
            unsafe { set(command_buffer, parameters) };
            if parameters.is_null() {
                return;
            }
            let parameters = unsafe { &*parameters };
            crate::layer::emit::dynamic::set_dispatch_parameters(
                entry,
                parameters.work_group_batch_size,
                parameters.max_queued_work_group_batches,
                parameters.max_warps_per_shader_core,
            );
        },
        || {},
    );
}
