use std::ffi::c_void;

use ash::vk;
use godray_model::vulkan::indirect::{
    GeneratedCommandsInfoExt, IndirectCommandsLayoutCreateInfo, IndirectExecutionSetCreateInfo,
    WriteIndirectExecutionSetPipeline, WriteIndirectExecutionSetShader,
};

pub type FnCreateLayout = unsafe extern "system" fn(
    u64,
    *const IndirectCommandsLayoutCreateInfo,
    *const c_void,
    *mut u64,
) -> i32;
pub type FnDestroyLayout = unsafe extern "system" fn(u64, u64, *const c_void);
pub type FnCreateLayoutNv = unsafe extern "system" fn(
    u64,
    *const vk::IndirectCommandsLayoutCreateInfoNV<'_>,
    *const c_void,
    *mut u64,
) -> i32;
pub type FnDestroyLayoutNv = unsafe extern "system" fn(u64, u64, *const c_void);
pub type FnCreateExecutionSet = unsafe extern "system" fn(
    u64,
    *const IndirectExecutionSetCreateInfo,
    *const c_void,
    *mut u64,
) -> i32;
pub type FnDestroyExecutionSet = unsafe extern "system" fn(u64, u64, *const c_void);
pub type FnUpdateExecutionSetPipeline =
    unsafe extern "system" fn(u64, u64, u32, *const WriteIndirectExecutionSetPipeline);
pub type FnUpdateExecutionSetShader =
    unsafe extern "system" fn(u64, u64, u32, *const WriteIndirectExecutionSetShader);
pub type FnExecute =
    unsafe extern "system" fn(vk::CommandBuffer, u32, *const GeneratedCommandsInfoExt);
pub type FnExecuteNv =
    unsafe extern "system" fn(vk::CommandBuffer, u32, *const vk::GeneratedCommandsInfoNV<'_>);
pub type FnPreprocess = unsafe extern "system" fn(
    vk::CommandBuffer,
    *const GeneratedCommandsInfoExt,
    vk::CommandBuffer,
);
pub type FnPreprocessNv =
    unsafe extern "system" fn(vk::CommandBuffer, *const vk::GeneratedCommandsInfoNV<'_>);

#[derive(Clone, Copy, Default)]
pub struct Device {
    pub create_layout: Option<FnCreateLayout>,
    pub destroy_layout: Option<FnDestroyLayout>,
    pub create_layout_nv: Option<FnCreateLayoutNv>,
    pub destroy_layout_nv: Option<FnDestroyLayoutNv>,
    pub create_execution_set: Option<FnCreateExecutionSet>,
    pub destroy_execution_set: Option<FnDestroyExecutionSet>,
    pub update_execution_set_pipeline: Option<FnUpdateExecutionSetPipeline>,
    pub update_execution_set_shader: Option<FnUpdateExecutionSetShader>,
    pub execute: Option<FnExecute>,
    pub execute_nv: Option<FnExecuteNv>,
    pub preprocess: Option<FnPreprocess>,
    pub preprocess_nv: Option<FnPreprocessNv>,
}

impl Device {
    pub fn load(instance: &ash::Instance, device: &ash::Device) -> Self {
        Self {
            create_layout: crate::load_device_proc(
                instance,
                device,
                c"vkCreateIndirectCommandsLayoutEXT",
            ),
            destroy_layout: crate::load_device_proc(
                instance,
                device,
                c"vkDestroyIndirectCommandsLayoutEXT",
            ),
            create_layout_nv: crate::load_device_proc(
                instance,
                device,
                c"vkCreateIndirectCommandsLayoutNV",
            ),
            destroy_layout_nv: crate::load_device_proc(
                instance,
                device,
                c"vkDestroyIndirectCommandsLayoutNV",
            ),
            create_execution_set: crate::load_device_proc(
                instance,
                device,
                c"vkCreateIndirectExecutionSetEXT",
            ),
            destroy_execution_set: crate::load_device_proc(
                instance,
                device,
                c"vkDestroyIndirectExecutionSetEXT",
            ),
            update_execution_set_pipeline: crate::load_device_proc(
                instance,
                device,
                c"vkUpdateIndirectExecutionSetPipelineEXT",
            ),
            update_execution_set_shader: crate::load_device_proc(
                instance,
                device,
                c"vkUpdateIndirectExecutionSetShaderEXT",
            ),
            execute: crate::load_device_proc(instance, device, c"vkCmdExecuteGeneratedCommandsEXT"),
            execute_nv: crate::load_device_proc(
                instance,
                device,
                c"vkCmdExecuteGeneratedCommandsNV",
            ),
            preprocess: crate::load_device_proc(
                instance,
                device,
                c"vkCmdPreprocessGeneratedCommandsEXT",
            ),
            preprocess_nv: crate::load_device_proc(
                instance,
                device,
                c"vkCmdPreprocessGeneratedCommandsNV",
            ),
        }
    }
}
