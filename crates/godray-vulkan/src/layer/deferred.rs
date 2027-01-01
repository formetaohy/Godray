use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use ash::vk::{self, Handle};
use godray_core::{ObjectId, ObjectKind};
use godray_model::vulkan::{
    DataGraphPipeline, DeferredOperationKind, HostEventKind, Object, RayTracingPipeline,
};

use crate::layer::state::{self, ResourceEntry};

fn handle_key(operation: vk::DeferredOperationKHR) -> usize {
    operation.as_raw() as usize
}

pub(crate) enum Effect {
    HostEvent {
        kind: HostEventKind,
        referenced: Vec<ObjectId>,
    },
    BuildAccelerationStructures {
        destinations: Vec<(ObjectId, vk::AccelerationStructureKHR)>,
    },
    AccelerationStructureToMemory {
        source: ObjectId,
        source_handle: vk::AccelerationStructureKHR,
        mode: u32,
        destination: usize,
    },
    BuildMicromaps {
        destinations: Vec<(ObjectId, vk::MicromapEXT)>,
    },
    MicromapToMemory {
        source: ObjectId,
        source_handle: vk::MicromapEXT,
        mode: u32,
        destination: usize,
    },
    RayTracingPipelines {
        models: Vec<Option<RayTracingPipeline>>,
        pipelines: usize,
        count: usize,
    },
    DataGraphPipelines {
        models: Vec<Option<DataGraphPipeline>>,
        creation_identifiers: Vec<Option<Vec<u8>>>,
        pipelines: usize,
        count: usize,
    },
}

struct Operation {
    device: vk::Device,
    id: ObjectId,
    pending: Option<Effect>,
}

fn operations() -> &'static Mutex<HashMap<usize, Operation>> {
    static OPERATIONS: OnceLock<Mutex<HashMap<usize, Operation>>> = OnceLock::new();
    OPERATIONS.get_or_init(|| Mutex::new(HashMap::new()))
}

pub(crate) enum SubmissionOutcome {
    Complete,
    Deferred,
}

pub(crate) fn outcome(result: vk::Result, subject: &str) -> Option<SubmissionOutcome> {
    if matches!(
        result,
        vk::Result::SUCCESS | vk::Result::OPERATION_NOT_DEFERRED_KHR
    ) {
        Some(SubmissionOutcome::Complete)
    } else if result == vk::Result::OPERATION_DEFERRED_KHR {
        Some(SubmissionOutcome::Deferred)
    } else {
        state::warning_now(format!(
            "{subject} returned {result:?}, so the operation was not recorded"
        ));
        None
    }
}

fn operation_id(operation: vk::DeferredOperationKHR) -> Option<ObjectId> {
    operations()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&handle_key(operation))
        .map(|entry| entry.id)
}

pub(crate) fn defer(
    device: vk::Device,
    operation: vk::DeferredOperationKHR,
    kind: DeferredOperationKind,
    count: u32,
    effect: Effect,
) {
    if operation.is_null() {
        state::blocker_now(format!(
            "a deferred {} completed asynchronously without a deferred operation handle",
            kind.name()
        ));
        return;
    }
    let id = {
        let mut map = operations()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        match map.get_mut(&handle_key(operation)) {
            Some(entry) => {
                if entry.device != device {
                    state::blocker_now(format!(
                        "deferred operation #{} received a deferred command on a different device than it was created with",
                        entry.id.raw()
                    ));
                    return;
                }
                if entry.pending.is_some() {
                    state::blocker_now(format!(
                        "deferred operation #{} received a second deferred command before its first command completed",
                        entry.id.raw()
                    ));
                    return;
                }
                entry.pending = Some(effect);
                entry.id
            }
            None => {
                state::blocker_now(format!(
                    "a deferred {} used a deferred operation handle the capture did not create",
                    kind.name()
                ));
                return;
            }
        }
    };
    state::layer().record_host_wait(HostEventKind::DeferredOperationSubmit {
        operation: id,
        kind,
        count,
    });
}

pub(crate) fn complete(
    device: vk::Device,
    operation: vk::DeferredOperationKHR,
    result: vk::Result,
) {
    let effect = {
        let mut map = operations()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(entry) = map.get_mut(&handle_key(operation)) else {
            return;
        };
        if entry.device != device {
            state::blocker_now(format!(
                "deferred operation #{} completed on a different device than it was created with",
                entry.id.raw()
            ));
            return;
        }
        entry.pending.take()
    };
    let Some(effect) = effect else {
        return;
    };
    if result != vk::Result::SUCCESS {
        state::warning_now(format!(
            "a deferred operation completed with {result:?}, so its result was not recorded"
        ));
        return;
    }
    finalize(device, effect);
}

fn finalize(device: vk::Device, effect: Effect) {
    let Some(next) = state::device_next(device) else {
        state::warning_now(
            "a deferred operation completed after its device was destroyed, so its result was not recorded"
                .to_owned(),
        );
        return;
    };
    match effect {
        Effect::HostEvent { kind, referenced } => {
            state::layer().record_host_acceleration(kind, &referenced);
        }
        Effect::BuildAccelerationStructures { destinations } => {
            crate::layer::hostrt::finish_build_acceleration_structures(device, &next, destinations);
        }
        Effect::AccelerationStructureToMemory {
            source,
            source_handle,
            mode,
            destination,
        } => {
            crate::layer::hostrt::finish_copy_acceleration_structure_to_memory(
                device,
                &next,
                source,
                source_handle,
                mode,
                destination,
            );
        }
        Effect::BuildMicromaps { destinations } => {
            crate::layer::hostrt::finish_build_micromaps(device, &next, destinations);
        }
        Effect::MicromapToMemory {
            source,
            source_handle,
            mode,
            destination,
        } => {
            crate::layer::hostrt::finish_copy_micromap_to_memory(
                device,
                &next,
                source,
                source_handle,
                mode,
                destination,
            );
        }
        Effect::RayTracingPipelines {
            models,
            pipelines,
            count,
        } => {
            unsafe {
                crate::layer::object::finish_deferred_ray_tracing_pipelines(
                    device, models, pipelines, count,
                )
            };
        }
        Effect::DataGraphPipelines {
            models,
            creation_identifiers,
            pipelines,
            count,
        } => {
            unsafe {
                crate::layer::object::finish_deferred_data_graph_pipelines(
                    device,
                    &next,
                    models,
                    creation_identifiers,
                    pipelines,
                    count,
                )
            };
        }
    }
}

pub(crate) fn check_completion(
    result: vk::Result,
    operation: vk::DeferredOperationKHR,
    subject: &str,
) -> Option<SubmissionOutcome> {
    match outcome(result, subject)? {
        SubmissionOutcome::Complete => Some(SubmissionOutcome::Complete),
        SubmissionOutcome::Deferred => {
            if operation.is_null() {
                state::blocker_now(format!(
                    "{subject} returned OPERATION_DEFERRED_KHR without a deferred operation handle"
                ));
                return None;
            }
            Some(SubmissionOutcome::Deferred)
        }
    }
}

pub unsafe extern "system" fn create_deferred_operation(
    device: vk::Device,
    allocator: *const vk::AllocationCallbacks<'_>,
    operation: *mut vk::DeferredOperationKHR,
) -> vk::Result {
    let Some(next) = state::device_next(device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let Some(create) = state::next_function(
        next.create_deferred_operation_khr,
        "vkCreateDeferredOperationKHR",
    ) else {
        return vk::Result::ERROR_EXTENSION_NOT_PRESENT;
    };
    let result = unsafe { create(device, allocator, operation) };
    if result != vk::Result::SUCCESS || operation.is_null() {
        return result;
    }
    let created = unsafe { *operation };
    if created.is_null() {
        return result;
    }
    if !state::tables().capturing() {
        return result;
    }
    let id = state::register_object_shared(
        device,
        ObjectKind::DeferredOperation,
        handle_key(created),
        Object::DeferredOperation,
        ResourceEntry::Other,
    );
    operations()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(
            handle_key(created),
            Operation {
                device,
                id,
                pending: None,
            },
        );
    state::layer().record_host_wait(HostEventKind::DeferredOperationCreate { operation: id });
    result
}

pub unsafe extern "system" fn destroy_deferred_operation(
    device: vk::Device,
    operation: vk::DeferredOperationKHR,
    allocator: *const vk::AllocationCallbacks<'_>,
) {
    let Some(next) = state::device_next(device) else {
        return;
    };
    let Some(destroy) = state::next_function(
        next.destroy_deferred_operation_khr,
        "vkDestroyDeferredOperationKHR",
    ) else {
        return;
    };
    unsafe { destroy(device, operation, allocator) };
    let key = handle_key(operation);
    let removed = operations()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&key);
    if let Some(entry) = removed {
        if entry.pending.is_some() {
            state::warning_now(format!(
                "deferred operation #{} was destroyed while a captured deferred command was still pending",
                entry.id.raw()
            ));
        }
        if state::tables().capturing() {
            state::layer().record_host_wait(HostEventKind::DeferredOperationDestroy {
                operation: entry.id,
            });
        }
    }
    state::destroy_object_shared(ObjectKind::DeferredOperation, key);
}

pub unsafe extern "system" fn get_deferred_operation_max_concurrency(
    device: vk::Device,
    operation: vk::DeferredOperationKHR,
) -> u32 {
    let Some(next) = state::device_next(device) else {
        return 0;
    };
    let Some(query) = state::next_function(
        next.get_deferred_operation_max_concurrency_khr,
        "vkGetDeferredOperationMaxConcurrencyKHR",
    ) else {
        return 0;
    };
    let concurrency = unsafe { query(device, operation) };
    if state::tables().capturing()
        && let Some(id) = operation_id(operation)
    {
        state::layer().record_host_wait(HostEventKind::DeferredOperationMaxConcurrency {
            operation: id,
            concurrency,
        });
    }
    concurrency
}

pub unsafe extern "system" fn get_deferred_operation_result(
    device: vk::Device,
    operation: vk::DeferredOperationKHR,
) -> vk::Result {
    let Some(next) = state::device_next(device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let Some(query) = state::next_function(
        next.get_deferred_operation_result_khr,
        "vkGetDeferredOperationResultKHR",
    ) else {
        return vk::Result::ERROR_EXTENSION_NOT_PRESENT;
    };
    let result = unsafe { query(device, operation) };
    if state::tables().capturing()
        && let Some(id) = operation_id(operation)
    {
        state::layer().record_host_wait(HostEventKind::DeferredOperationResult {
            operation: id,
            result: result.as_raw(),
        });
    }
    if result != vk::Result::NOT_READY {
        complete(device, operation, result);
    }
    result
}

pub unsafe extern "system" fn deferred_operation_join(
    device: vk::Device,
    operation: vk::DeferredOperationKHR,
) -> vk::Result {
    let Some(next) = state::device_next(device) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    let Some(join) = state::next_function(
        next.deferred_operation_join_khr,
        "vkDeferredOperationJoinKHR",
    ) else {
        return vk::Result::ERROR_EXTENSION_NOT_PRESENT;
    };
    let result = unsafe { join(device, operation) };
    if state::tables().capturing()
        && let Some(id) = operation_id(operation)
    {
        state::layer().record_host_wait(HostEventKind::DeferredOperationJoin {
            operation: id,
            result: result.as_raw(),
        });
    }
    let completed = if result == vk::Result::SUCCESS {
        Some(
            next.get_deferred_operation_result_khr
                .map(|query| unsafe { query(device, operation) })
                .filter(|result| *result != vk::Result::NOT_READY)
                .unwrap_or(vk::Result::SUCCESS),
        )
    } else if result == vk::Result::THREAD_DONE_KHR {
        next.get_deferred_operation_result_khr
            .map(|query| unsafe { query(device, operation) })
            .filter(|result| *result != vk::Result::NOT_READY)
    } else if result == vk::Result::THREAD_IDLE_KHR {
        None
    } else {
        Some(result)
    };
    if let Some(completed) = completed {
        complete(device, operation, completed);
    }
    result
}
