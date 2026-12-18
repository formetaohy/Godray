use lampas_core::ObjectId;
use lampas_model::vulkan::command::{put_object, tag};

use crate::emit::emit_command;
use crate::state::tables;

pub fn launch(
    entry: &crate::state::RecordingEntry,
    cu: bool,
    function: ObjectId,
    grid: [u32; 3],
    block: [u32; 3],
    shared_mem_bytes: u32,
    params: &[Vec<u8>],
    extras: Option<&lampas_model::vulkan::CudaExtras>,
    resources: &[ObjectId],
) {
    if !tables().capturing() {
        return;
    }
    emit_command(entry, |state, writer| {
        writer.u8(if cu {
            tag::CU_LAUNCH_KERNEL
        } else {
            tag::CUDA_LAUNCH_KERNEL
        });
        put_object(writer, function);
        for value in grid {
            writer.u32(value);
        }
        for value in block {
            writer.u32(value);
        }
        writer.u32(shared_mem_bytes);
        writer
            .count(params.len())
            .expect("lampas CUDA parameter count fits the capture format");
        for param in params {
            writer
                .count(param.len())
                .expect("lampas CUDA parameter size fits the capture format");
            writer.bytes(param);
        }
        lampas_model::vulkan::command::put_cuda_extras(writer, extras)
            .expect("lampas CUDA extras fit the capture format");
        writer
            .count(resources.len())
            .expect("lampas CUDA resource count fits the capture format");
        for resource in resources {
            put_object(writer, *resource);
        }
        for resource in resources {
            state.use_resource(*resource);
            state.storage_targets.push(*resource);
        }
        state.note_conservative_shader_writes();
    });
}
