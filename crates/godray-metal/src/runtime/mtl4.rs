use std::collections::{BTreeMap, BTreeSet};
use std::ffi::c_void;
use std::ptr::NonNull;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use block2::{DynBlock, RcBlock};
use godray_core::ObjectId;
use godray_model::metal as md;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject, Sel};
use objc2::sel;
use objc2_foundation::{NSError, NSRange, NSURL};
use objc2_metal::{
    MTL4BinaryFunction, MTL4BufferRange, MTL4CommitFeedback, MTL4CommitOptions,
    MTL4MachineLearningPipelineState, MTL4RenderEncoderOptions, MTLComputePipelineState,
    MTLDynamicLibrary, MTLLibrary, MTLRenderPipelineState, MTLResourceID, MTLScissorRect,
    MTLSharedEvent, MTLSize, MTLTensorExtents, MTLViewport,
};
use objc2_quartz_core::CAMetalDrawable;

use super::hook;
use super::metadata;
use super::snapshot;
use super::state::{self, Capturer, FrameCapture, Mtl4EncoderBindings, ObjectKind, Pending};

macro_rules! orig {
    ($name:literal, $this:expr, $ty:ty) => {{
        let imp = hook::original_imp($name, $this);
        let call: $ty = unsafe { std::mem::transmute(imp) };
        call
    }};
}

pub(super) fn install_device(device: *mut AnyObject) {
    install_function_constant_hooks();
    let _ = hook::install_optional(
        device,
        "newMTL4CommandQueue",
        sel!(newMTL4CommandQueue),
        replacement_new_mtl4_queue as *const () as usize,
    );
    let _ = hook::install_optional(
        device,
        "newMTL4CommandQueueWithDescriptor:error:",
        sel!(newMTL4CommandQueueWithDescriptor:error:),
        replacement_new_mtl4_queue_descriptor as *const () as usize,
    );
    let _ = hook::install_optional(
        device,
        "newCommandBuffer",
        sel!(newCommandBuffer),
        replacement_new_command_buffer as *const () as usize,
    );
    let _ = hook::install_optional(
        device,
        "newArgumentTableWithDescriptor:error:",
        sel!(newArgumentTableWithDescriptor:error:),
        replacement_new_argument_table as *const () as usize,
    );
    let _ = hook::install_optional(
        device,
        "newCompilerWithDescriptor:error:",
        sel!(newCompilerWithDescriptor:error:),
        replacement_new_compiler as *const () as usize,
    );
    let _ = hook::install_optional(
        device,
        "newTextureViewPoolWithDescriptor:error:",
        sel!(newTextureViewPoolWithDescriptor:error:),
        replacement_new_texture_view_pool as *const () as usize,
    );
    let _ = hook::install_optional(
        device,
        "newResidencySetWithDescriptor:error:",
        sel!(newResidencySetWithDescriptor:error:),
        replacement_new_residency_set as *const () as usize,
    );
}

unsafe extern "C-unwind" fn replacement_new_mtl4_queue(
    this: *mut AnyObject,
    sel: Sel,
) -> *mut AnyObject {
    let call = orig!(
        "newMTL4CommandQueue",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel) -> *mut AnyObject
    );
    let result = unsafe { call(this, sel) };
    if !result.is_null() {
        install_queue(result);
    }
    result
}

unsafe extern "C-unwind" fn replacement_new_mtl4_queue_descriptor(
    this: *mut AnyObject,
    sel: Sel,
    descriptor: *mut AnyObject,
    error: *mut *mut AnyObject,
) -> *mut AnyObject {
    let call = orig!(
        "newMTL4CommandQueueWithDescriptor:error:",
        this,
        unsafe extern "C-unwind" fn(
            *mut AnyObject,
            Sel,
            *mut AnyObject,
            *mut *mut AnyObject,
        ) -> *mut AnyObject
    );
    let result = unsafe { call(this, sel, descriptor, error) };
    if !result.is_null() {
        install_queue(result);
    }
    result
}

unsafe extern "C-unwind" fn replacement_new_command_buffer(
    this: *mut AnyObject,
    sel: Sel,
) -> *mut AnyObject {
    let call = orig!(
        "newCommandBuffer",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel) -> *mut AnyObject
    );
    let result = unsafe { call(this, sel) };
    if !result.is_null() {
        state::observe(|capturer| {
            capturer.pending.insert(result as usize, Pending::default());
        });
        hook::install_label(result);
        install_command_buffer(result);
    }
    result
}

unsafe extern "C-unwind" fn replacement_new_argument_table(
    this: *mut AnyObject,
    sel: Sel,
    descriptor: *mut AnyObject,
    error: *mut *mut AnyObject,
) -> *mut AnyObject {
    let call = orig!(
        "newArgumentTableWithDescriptor:error:",
        this,
        unsafe extern "C-unwind" fn(
            *mut AnyObject,
            Sel,
            *mut AnyObject,
            *mut *mut AnyObject,
        ) -> *mut AnyObject
    );
    let result = unsafe { call(this, sel, descriptor, error) };
    if !result.is_null() {
        state::observe(|capturer| {
            let desc = metadata::argument_table_desc(descriptor);
            metadata::register_argument_table(capturer, result, desc);
        });
        install_argument_table(result);
    }
    result
}

unsafe extern "C-unwind" fn replacement_new_compiler(
    this: *mut AnyObject,
    sel: Sel,
    descriptor: *mut AnyObject,
    error: *mut *mut AnyObject,
) -> *mut AnyObject {
    let call = orig!(
        "newCompilerWithDescriptor:error:",
        this,
        unsafe extern "C-unwind" fn(
            *mut AnyObject,
            Sel,
            *mut AnyObject,
            *mut *mut AnyObject,
        ) -> *mut AnyObject
    );
    let result = unsafe { call(this, sel, descriptor, error) };
    if !result.is_null() {
        install_compiler(result);
    }
    result
}

unsafe extern "C-unwind" fn replacement_new_texture_view_pool(
    this: *mut AnyObject,
    sel: Sel,
    descriptor: *mut AnyObject,
    error: *mut *mut AnyObject,
) -> *mut AnyObject {
    let call = orig!(
        "newTextureViewPoolWithDescriptor:error:",
        this,
        unsafe extern "C-unwind" fn(
            *mut AnyObject,
            Sel,
            *mut AnyObject,
            *mut *mut AnyObject,
        ) -> *mut AnyObject
    );
    let result = unsafe { call(this, sel, descriptor, error) };
    if !result.is_null() {
        state::observe(|capturer| {
            let desc = if descriptor.is_null() {
                md::TextureViewPoolDesc {
                    resource_view_count: 0,
                }
            } else {
                metadata::texture_view_pool_descriptor_desc(descriptor)
            };
            metadata::register_texture_view_pool(capturer, result, desc);
        });
        hook::install_label(result);
        install_texture_view_pool(result);
    }
    result
}

unsafe extern "C-unwind" fn replacement_new_residency_set(
    this: *mut AnyObject,
    sel: Sel,
    descriptor: *mut AnyObject,
    error: *mut *mut AnyObject,
) -> *mut AnyObject {
    let call = orig!(
        "newResidencySetWithDescriptor:error:",
        this,
        unsafe extern "C-unwind" fn(
            *mut AnyObject,
            Sel,
            *mut AnyObject,
            *mut *mut AnyObject,
        ) -> *mut AnyObject
    );
    let result = unsafe { call(this, sel, descriptor, error) };
    if !result.is_null() {
        state::observe(|capturer| {
            let initial_capacity = if descriptor.is_null() {
                0
            } else {
                metadata::call_return_usize(descriptor, sel!(initialCapacity)).unwrap_or(0) as u64
            };
            metadata::register_residency_set(
                capturer,
                result,
                md::ResidencySetDesc { initial_capacity },
            );
        });
        hook::install_label(result);
        install_residency_set(result);
    }
    result
}

fn install_texture_view_pool(pool: *mut AnyObject) {
    let _ = hook::install_optional(
        pool,
        "setTextureView:atIndex:",
        sel!(setTextureView:atIndex:),
        replacement_texture_view_pool_texture as *const () as usize,
    );
    let _ = hook::install_optional(
        pool,
        "setTextureView:descriptor:atIndex:",
        sel!(setTextureView:descriptor:atIndex:),
        replacement_texture_view_pool_texture_descriptor as *const () as usize,
    );
    let _ = hook::install_optional(
        pool,
        "setTextureViewFromBuffer:descriptor:offset:bytesPerRow:atIndex:",
        sel!(setTextureViewFromBuffer:descriptor:offset:bytesPerRow:atIndex:),
        replacement_texture_view_pool_buffer as *const () as usize,
    );
    let _ = hook::install_optional(
        pool,
        "copyResourceViewsFromPool:sourceRange:destinationIndex:",
        sel!(copyResourceViewsFromPool:sourceRange:destinationIndex:),
        replacement_texture_view_pool_copy as *const () as usize,
    );
}

fn register_pool_texture_view(
    capturer: &mut Capturer,
    pool_pointer: *mut AnyObject,
    index: usize,
    source: md::TextureViewSource,
    result: MTLResourceID,
) {
    let Some(pool) = capturer.lookup(pool_pointer as usize, ObjectKind::TextureViewPool) else {
        capturer.note_blocker("Metal texture view pool was not created through a captured call");
        return;
    };
    let Ok(index) = u32::try_from(index) else {
        capturer.note_blocker("Metal texture view pool slot index exceeds u32");
        return;
    };
    if let Some(existing) = capturer.texture_view_pools.get(&pool)
        && index >= existing.resource_view_count
    {
        capturer.note_blocker(format!(
            "Metal texture view pool #{pool} set slot {index} outside its {} slots",
            existing.resource_view_count
        ));
        return;
    }
    metadata::register_texture_view(
        capturer,
        pool,
        index,
        source,
        metadata::resource_id_raw(result),
    );
}

unsafe extern "C-unwind" fn replacement_texture_view_pool_texture(
    this: *mut AnyObject,
    sel: Sel,
    texture: *mut AnyObject,
    index: usize,
) -> MTLResourceID {
    let call = orig!(
        "setTextureView:atIndex:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject, usize) -> MTLResourceID
    );
    let result = unsafe { call(this, sel, texture, index) };
    state::observe(|capturer| {
        if texture.is_null() {
            capturer.note_blocker("Metal texture view pool received a null texture");
            return;
        }
        let texture_id = metadata::register_texture(capturer, texture);
        register_pool_texture_view(
            capturer,
            this,
            index,
            md::TextureViewSource::Texture {
                texture: texture_id,
                descriptor: None,
            },
            result,
        );
    });
    result
}

unsafe extern "C-unwind" fn replacement_texture_view_pool_texture_descriptor(
    this: *mut AnyObject,
    sel: Sel,
    texture: *mut AnyObject,
    descriptor: *mut AnyObject,
    index: usize,
) -> MTLResourceID {
    let call = orig!(
        "setTextureView:descriptor:atIndex:",
        this,
        unsafe extern "C-unwind" fn(
            *mut AnyObject,
            Sel,
            *mut AnyObject,
            *mut AnyObject,
            usize,
        ) -> MTLResourceID
    );
    let result = unsafe { call(this, sel, texture, descriptor, index) };
    state::observe(|capturer| {
        if texture.is_null() {
            capturer.note_blocker("Metal texture view pool received a null texture");
            return;
        }
        let descriptor = if descriptor.is_null() {
            None
        } else {
            Some(metadata::texture_view_descriptor_desc(descriptor))
        };
        let texture_id = metadata::register_texture(capturer, texture);
        register_pool_texture_view(
            capturer,
            this,
            index,
            md::TextureViewSource::Texture {
                texture: texture_id,
                descriptor,
            },
            result,
        );
    });
    result
}

unsafe extern "C-unwind" fn replacement_texture_view_pool_buffer(
    this: *mut AnyObject,
    sel: Sel,
    buffer: *mut AnyObject,
    descriptor: *mut AnyObject,
    offset: usize,
    bytes_per_row: usize,
    index: usize,
) -> MTLResourceID {
    let call = orig!(
        "setTextureViewFromBuffer:descriptor:offset:bytesPerRow:atIndex:",
        this,
        unsafe extern "C-unwind" fn(
            *mut AnyObject,
            Sel,
            *mut AnyObject,
            *mut AnyObject,
            usize,
            usize,
            usize,
        ) -> MTLResourceID
    );
    let result = unsafe { call(this, sel, buffer, descriptor, offset, bytes_per_row, index) };
    state::observe(|capturer| {
        if buffer.is_null() || descriptor.is_null() {
            capturer.note_blocker(
                "Metal texture view pool received a null buffer or descriptor for a buffer view",
            );
            return;
        }
        let buffer_desc = metadata::buffer_desc(buffer);
        let buffer_id =
            metadata::register_buffer(capturer, buffer, buffer_desc.length, buffer_desc.options);
        let texture_desc = metadata::texture_descriptor_desc(descriptor);
        register_pool_texture_view(
            capturer,
            this,
            index,
            md::TextureViewSource::Buffer {
                buffer: buffer_id,
                descriptor: texture_desc,
                offset: offset as u64,
                bytes_per_row: bytes_per_row as u64,
            },
            result,
        );
    });
    result
}

unsafe extern "C-unwind" fn replacement_texture_view_pool_copy(
    this: *mut AnyObject,
    sel: Sel,
    source_pool: *mut AnyObject,
    source_range: NSRange,
    destination_index: usize,
) -> MTLResourceID {
    let call = orig!(
        "copyResourceViewsFromPool:sourceRange:destinationIndex:",
        this,
        unsafe extern "C-unwind" fn(
            *mut AnyObject,
            Sel,
            *mut AnyObject,
            NSRange,
            usize,
        ) -> MTLResourceID
    );
    let result = unsafe { call(this, sel, source_pool, source_range, destination_index) };
    state::observe(|capturer| {
        let Some(pool) = capturer.lookup(this as usize, ObjectKind::TextureViewPool) else {
            capturer
                .note_blocker("Metal texture view pool was not created through a captured call");
            return;
        };
        let Some(source) = capturer.lookup(source_pool as usize, ObjectKind::TextureViewPool)
        else {
            capturer.note_blocker(
                "Metal texture view pool copied views from an uncaptured source pool",
            );
            return;
        };
        if let Some(existing) = capturer.texture_view_pools.get(&source)
            && source_range
                .location
                .checked_add(source_range.length)
                .is_none_or(|end| end > existing.resource_view_count as usize)
        {
            capturer.note_blocker(format!(
                "Metal texture view pool copied range {}..+{} outside source pool #{} with {} slots",
                source_range.location,
                source_range.length,
                source,
                existing.resource_view_count
            ));
            return;
        }
        let base = metadata::resource_id_raw(result);
        for offset in 0..source_range.length {
            let Some(source_index) = source_range
                .location
                .checked_add(offset)
                .and_then(|value| u32::try_from(value).ok())
            else {
                capturer.note_blocker("Metal texture view pool copy source index exceeds u32");
                break;
            };
            let Some(desc) = metadata::texture_view_desc_for_slot(capturer, source, source_index)
            else {
                capturer.note_blocker(format!(
                    "Metal texture view pool #{source} copied uncaptured view slot {source_index}"
                ));
                break;
            };
            let Some(destination_index) = destination_index
                .checked_add(offset)
                .and_then(|value| u32::try_from(value).ok())
            else {
                capturer.note_blocker("Metal texture view pool copy destination index exceeds u32");
                break;
            };
            metadata::register_texture_view(
                capturer,
                pool,
                destination_index,
                desc.source,
                base.wrapping_add(offset as u64),
            );
        }
    });
    result
}

fn install_residency_set(set: *mut AnyObject) {
    let _ = hook::install_optional(
        set,
        "addAllocation:",
        sel!(addAllocation:),
        replacement_residency_add_allocation as *const () as usize,
    );
    let _ = hook::install_optional(
        set,
        "addAllocations:count:",
        sel!(addAllocations:count:),
        replacement_residency_add_allocations as *const () as usize,
    );
    let _ = hook::install_optional(
        set,
        "removeAllocation:",
        sel!(removeAllocation:),
        replacement_residency_remove_allocation as *const () as usize,
    );
    let _ = hook::install_optional(
        set,
        "removeAllocations:count:",
        sel!(removeAllocations:count:),
        replacement_residency_remove_allocations as *const () as usize,
    );
    let _ = hook::install_optional(
        set,
        "removeAllAllocations",
        sel!(removeAllAllocations),
        replacement_residency_remove_all as *const () as usize,
    );
    let _ = hook::install_optional(
        set,
        "commit",
        sel!(commit),
        replacement_residency_commit as *const () as usize,
    );
    let _ = hook::install_optional(
        set,
        "requestResidency",
        sel!(requestResidency),
        replacement_residency_request as *const () as usize,
    );
    let _ = hook::install_optional(
        set,
        "endResidency",
        sel!(endResidency),
        replacement_residency_end as *const () as usize,
    );
}

fn residency_set_id(capturer: &Capturer, pointer: *mut AnyObject) -> Option<ObjectId> {
    capturer.lookup(pointer as usize, ObjectKind::ResidencySet)
}

unsafe extern "C-unwind" fn replacement_residency_commit(this: *mut AnyObject, sel: Sel) {
    let call = orig!(
        "commit",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel)
    );
    unsafe { call(this, sel) };
    state::observe(|capturer| {
        let Some(set) = residency_set_id(capturer, this) else {
            capturer.note_blocker("Metal residency set was not created through a captured call");
            return;
        };
        if let Some(runtime) = capturer.residency_sets.get_mut(&set) {
            runtime.committed = true;
            metadata::record_residency_set(capturer, set);
        }
    });
}

unsafe extern "C-unwind" fn replacement_residency_request(this: *mut AnyObject, sel: Sel) {
    let call = orig!(
        "requestResidency",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel)
    );
    unsafe { call(this, sel) };
    state::observe(|capturer| {
        let Some(set) = residency_set_id(capturer, this) else {
            capturer.note_blocker("Metal residency set was not created through a captured call");
            return;
        };
        if let Some(runtime) = capturer.residency_sets.get_mut(&set) {
            runtime.requested = true;
            metadata::record_residency_set(capturer, set);
        }
    });
}

unsafe extern "C-unwind" fn replacement_residency_end(this: *mut AnyObject, sel: Sel) {
    let call = orig!(
        "endResidency",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel)
    );
    unsafe { call(this, sel) };
    state::observe(|capturer| {
        let Some(set) = residency_set_id(capturer, this) else {
            capturer.note_blocker("Metal residency set was not created through a captured call");
            return;
        };
        if let Some(runtime) = capturer.residency_sets.get_mut(&set) {
            runtime.requested = false;
            metadata::record_residency_set(capturer, set);
        }
    });
}

unsafe extern "C-unwind" fn replacement_residency_add_allocation(
    this: *mut AnyObject,
    sel: Sel,
    allocation: *mut AnyObject,
) {
    let call = orig!(
        "addAllocation:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject)
    );
    unsafe { call(this, sel, allocation) };
    state::observe(|capturer| {
        let Some(set) = residency_set_id(capturer, this) else {
            capturer.note_blocker("Metal residency set was not created through a captured call");
            return;
        };
        match metadata::residency_allocation(capturer, allocation) {
            Some(resource) => {
                if let Some(runtime) = capturer.residency_sets.get_mut(&set)
                    && runtime.resources.insert(resource)
                {
                    runtime.committed = false;
                    metadata::record_residency_set(capturer, set);
                }
            }
            None => capturer
                .note_blocker("Metal residency set added an allocation the capture does not hold"),
        }
    });
}

unsafe extern "C-unwind" fn replacement_residency_add_allocations(
    this: *mut AnyObject,
    sel: Sel,
    allocations: *const *mut AnyObject,
    count: usize,
) {
    let call = orig!(
        "addAllocations:count:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *const *mut AnyObject, usize)
    );
    unsafe { call(this, sel, allocations, count) };
    state::observe(|capturer| {
        let Some(set) = residency_set_id(capturer, this) else {
            capturer.note_blocker("Metal residency set was not created through a captured call");
            return;
        };
        let mut changed = false;
        if !allocations.is_null() && count > 0 {
            for &allocation in unsafe { std::slice::from_raw_parts(allocations, count) } {
                match metadata::residency_allocation(capturer, allocation) {
                    Some(resource) => {
                        if let Some(runtime) = capturer.residency_sets.get_mut(&set) {
                            changed |= runtime.resources.insert(resource);
                        }
                    }
                    None => capturer.note_blocker(
                        "Metal residency set added an allocation the capture does not hold",
                    ),
                }
            }
        }
        if changed && let Some(runtime) = capturer.residency_sets.get_mut(&set) {
            runtime.committed = false;
            metadata::record_residency_set(capturer, set);
        }
    });
}

unsafe extern "C-unwind" fn replacement_residency_remove_allocation(
    this: *mut AnyObject,
    sel: Sel,
    allocation: *mut AnyObject,
) {
    let call = orig!(
        "removeAllocation:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject)
    );
    unsafe { call(this, sel, allocation) };
    state::observe(|capturer| {
        let Some(set) = residency_set_id(capturer, this) else {
            capturer.note_blocker("Metal residency set was not created through a captured call");
            return;
        };
        if let Some(resource) = metadata::residency_allocation(capturer, allocation)
            && let Some(runtime) = capturer.residency_sets.get_mut(&set)
            && runtime.resources.remove(&resource)
        {
            runtime.committed = false;
            metadata::record_residency_set(capturer, set);
        }
    });
}

unsafe extern "C-unwind" fn replacement_residency_remove_allocations(
    this: *mut AnyObject,
    sel: Sel,
    allocations: *const *mut AnyObject,
    count: usize,
) {
    let call = orig!(
        "removeAllocations:count:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *const *mut AnyObject, usize)
    );
    unsafe { call(this, sel, allocations, count) };
    state::observe(|capturer| {
        let Some(set) = residency_set_id(capturer, this) else {
            capturer.note_blocker("Metal residency set was not created through a captured call");
            return;
        };
        let mut changed = false;
        if !allocations.is_null() && count > 0 {
            for &allocation in unsafe { std::slice::from_raw_parts(allocations, count) } {
                if let Some(resource) = metadata::residency_allocation(capturer, allocation)
                    && let Some(runtime) = capturer.residency_sets.get_mut(&set)
                {
                    changed |= runtime.resources.remove(&resource);
                }
            }
        }
        if changed && let Some(runtime) = capturer.residency_sets.get_mut(&set) {
            runtime.committed = false;
            metadata::record_residency_set(capturer, set);
        }
    });
}

unsafe extern "C-unwind" fn replacement_residency_remove_all(this: *mut AnyObject, sel: Sel) {
    let call = orig!(
        "removeAllAllocations",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel)
    );
    unsafe { call(this, sel) };
    state::observe(|capturer| {
        let Some(set) = residency_set_id(capturer, this) else {
            capturer.note_blocker("Metal residency set was not created through a captured call");
            return;
        };
        if let Some(runtime) = capturer.residency_sets.get_mut(&set)
            && !runtime.resources.is_empty()
        {
            runtime.resources.clear();
            runtime.committed = false;
            metadata::record_residency_set(capturer, set);
        }
    });
}

fn install_mtl4_barrier_hooks(encoder: *mut AnyObject) {
    let _ = hook::install_optional(
        encoder,
        "barrierAfterQueueStages:beforeStages:visibilityOptions:",
        sel!(barrierAfterQueueStages:beforeStages:visibilityOptions:),
        replacement_mtl4_barrier_consumer as *const () as usize,
    );
    let _ = hook::install_optional(
        encoder,
        "barrierAfterStages:beforeQueueStages:visibilityOptions:",
        sel!(barrierAfterStages:beforeQueueStages:visibilityOptions:),
        replacement_mtl4_barrier_producer as *const () as usize,
    );
    let _ = hook::install_optional(
        encoder,
        "barrierAfterEncoderStages:beforeEncoderStages:visibilityOptions:",
        sel!(barrierAfterEncoderStages:beforeEncoderStages:visibilityOptions:),
        replacement_mtl4_barrier_encoder as *const () as usize,
    );
}

unsafe extern "C-unwind" fn replacement_mtl4_barrier_consumer(
    this: *mut AnyObject,
    sel: Sel,
    after_stages: usize,
    before_stages: usize,
    visibility: usize,
) {
    let call = orig!(
        "barrierAfterQueueStages:beforeStages:visibilityOptions:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, usize, usize, usize)
    );
    unsafe { call(this, sel, after_stages, before_stages, visibility) };
    hook::with_encoder(this, |capturer, owner| {
        hook::push_encoder_command(
            capturer,
            owner,
            md::Command::Barrier(md::Barrier {
                kind: md::BARRIER_CONSUMER,
                after_stages: after_stages as u64,
                before_stages: before_stages as u64,
                visibility: visibility as u64,
            }),
        );
    });
}

unsafe extern "C-unwind" fn replacement_mtl4_barrier_producer(
    this: *mut AnyObject,
    sel: Sel,
    after_stages: usize,
    before_queue_stages: usize,
    visibility: usize,
) {
    let call = orig!(
        "barrierAfterStages:beforeQueueStages:visibilityOptions:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, usize, usize, usize)
    );
    unsafe { call(this, sel, after_stages, before_queue_stages, visibility) };
    hook::with_encoder(this, |capturer, owner| {
        hook::push_encoder_command(
            capturer,
            owner,
            md::Command::Barrier(md::Barrier {
                kind: md::BARRIER_PRODUCER,
                after_stages: after_stages as u64,
                before_stages: before_queue_stages as u64,
                visibility: visibility as u64,
            }),
        );
    });
}

unsafe extern "C-unwind" fn replacement_mtl4_barrier_encoder(
    this: *mut AnyObject,
    sel: Sel,
    after_stages: usize,
    before_stages: usize,
    visibility: usize,
) {
    let call = orig!(
        "barrierAfterEncoderStages:beforeEncoderStages:visibilityOptions:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, usize, usize, usize)
    );
    unsafe { call(this, sel, after_stages, before_stages, visibility) };
    hook::with_encoder(this, |capturer, owner| {
        hook::push_encoder_command(
            capturer,
            owner,
            md::Command::Barrier(md::Barrier {
                kind: md::BARRIER_ENCODER,
                after_stages: after_stages as u64,
                before_stages: before_stages as u64,
                visibility: visibility as u64,
            }),
        );
    });
}

fn install_queue(queue: *mut AnyObject) {
    let _ = hook::install_optional(
        queue,
        "commit:count:",
        sel!(commit:count:),
        replacement_mtl4_commit as *const () as usize,
    );
    let _ = hook::install_optional(
        queue,
        "commit:count:options:",
        sel!(commit:count:options:),
        replacement_mtl4_commit_options as *const () as usize,
    );
    let _ = hook::install_optional(
        queue,
        "signalDrawable:",
        sel!(signalDrawable:),
        replacement_mtl4_signal_drawable as *const () as usize,
    );
    let _ = hook::install_optional(
        queue,
        "signalEvent:value:",
        sel!(signalEvent:value:),
        replacement_mtl4_queue_signal_event as *const () as usize,
    );
    let _ = hook::install_optional(
        queue,
        "waitForEvent:value:",
        sel!(waitForEvent:value:),
        replacement_mtl4_queue_wait_event as *const () as usize,
    );
    hook::install_residency_queue_hooks(queue);
}

fn install_command_buffer(command_buffer: *mut AnyObject) {
    let _ = hook::install_optional(
        command_buffer,
        "beginCommandBufferWithAllocator:",
        sel!(beginCommandBufferWithAllocator:),
        replacement_begin_command_buffer as *const () as usize,
    );
    let _ = hook::install_optional(
        command_buffer,
        "beginCommandBufferWithAllocator:options:",
        sel!(beginCommandBufferWithAllocator:options:),
        replacement_begin_command_buffer_options as *const () as usize,
    );
    let _ = hook::install_optional(
        command_buffer,
        "endCommandBuffer",
        sel!(endCommandBuffer),
        replacement_end_command_buffer as *const () as usize,
    );
    let _ = hook::install_optional(
        command_buffer,
        "renderCommandEncoderWithDescriptor:",
        sel!(renderCommandEncoderWithDescriptor:),
        replacement_mtl4_render_encoder as *const () as usize,
    );
    let _ = hook::install_optional(
        command_buffer,
        "renderCommandEncoderWithDescriptor:options:",
        sel!(renderCommandEncoderWithDescriptor:options:),
        replacement_mtl4_render_encoder_options as *const () as usize,
    );
    let _ = hook::install_optional(
        command_buffer,
        "computeCommandEncoder",
        sel!(computeCommandEncoder),
        replacement_mtl4_compute_encoder as *const () as usize,
    );
    let _ = hook::install_optional(
        command_buffer,
        "machineLearningCommandEncoder",
        sel!(machineLearningCommandEncoder),
        replacement_mtl4_machine_learning_encoder as *const () as usize,
    );
}

fn install_function_constant_hooks() {
    let _ = hook::install_class_method(
        c"MTLFunctionConstantValues",
        "setConstantValue:type:atIndex:",
        sel!(setConstantValue:type:atIndex:),
        replacement_constant_value_at_index as *const () as usize,
    );
    let _ = hook::install_class_method(
        c"MTLFunctionConstantValues",
        "setConstantValues:type:withRange:",
        sel!(setConstantValues:type:withRange:),
        replacement_constant_values_range as *const () as usize,
    );
    let _ = hook::install_class_method(
        c"MTLFunctionConstantValues",
        "setConstantValue:type:withName:",
        sel!(setConstantValue:type:withName:),
        replacement_constant_value_named as *const () as usize,
    );
    let _ = hook::install_class_method(
        c"MTLFunctionConstantValues",
        "reset",
        sel!(reset),
        replacement_constant_reset as *const () as usize,
    );
}

fn record_function_constant(
    capturer: &mut Capturer,
    values: usize,
    constant: md::FunctionConstant,
) {
    let list = capturer.function_constants.entry(values).or_default();
    list.retain(|existing| existing.location != constant.location);
    list.push(constant);
}

fn copy_constant_bytes(pointer: *mut c_void, data_type: u32, count: usize) -> Option<Vec<u8>> {
    let size = md::function_constant_data_size(data_type)?;
    let total = size.checked_mul(count)?;
    if pointer.is_null() || total == 0 {
        return Some(Vec::new());
    }
    let bytes = unsafe { std::slice::from_raw_parts(pointer as *const u8, total) };
    Some(bytes.to_vec())
}

unsafe extern "C-unwind" fn replacement_constant_value_at_index(
    this: *mut AnyObject,
    sel: Sel,
    value: *mut c_void,
    data_type: usize,
    index: usize,
) {
    let call = orig!(
        "setConstantValue:type:atIndex:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut c_void, usize, usize)
    );
    let data_type = data_type as u32;
    let data = copy_constant_bytes(value, data_type, 1).unwrap_or_default();
    unsafe { call(this, sel, value, data_type as usize, index) };
    state::observe(|capturer| {
        record_function_constant(
            capturer,
            this as usize,
            md::FunctionConstant {
                location: md::FunctionConstantLocation::Index(index as u64),
                data_type,
                data,
            },
        );
    });
}

unsafe extern "C-unwind" fn replacement_constant_values_range(
    this: *mut AnyObject,
    sel: Sel,
    values: *mut c_void,
    data_type: usize,
    range: NSRange,
) {
    let call = orig!(
        "setConstantValues:type:withRange:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut c_void, usize, NSRange)
    );
    let data_type = data_type as u32;
    let count = range.length;
    let size = md::function_constant_data_size(data_type);
    let bytes = if count <= 1 << 16 {
        size.and_then(|size| {
            let total = size.checked_mul(count)?;
            if values.is_null() || total == 0 {
                Some(Vec::new())
            } else {
                Some(unsafe { std::slice::from_raw_parts(values as *const u8, total) }.to_vec())
            }
        })
    } else {
        None
    };
    unsafe { call(this, sel, values, data_type as usize, range) };
    state::observe(|capturer| {
        if let Some(bytes) = bytes {
            if let Some(size) = size {
                for index in 0..count {
                    let start = index * size;
                    let data = bytes[start..start + size].to_vec();
                    record_function_constant(
                        capturer,
                        this as usize,
                        md::FunctionConstant {
                            location: md::FunctionConstantLocation::Index(
                                (range.location + index) as u64,
                            ),
                            data_type,
                            data,
                        },
                    );
                }
            } else {
                record_function_constant(
                    capturer,
                    this as usize,
                    md::FunctionConstant {
                        location: md::FunctionConstantLocation::Index(range.location as u64),
                        data_type,
                        data: Vec::new(),
                    },
                );
            }
        }
    });
}

unsafe extern "C-unwind" fn replacement_constant_value_named(
    this: *mut AnyObject,
    sel: Sel,
    value: *mut c_void,
    data_type: usize,
    name: *mut AnyObject,
) {
    let call = orig!(
        "setConstantValue:type:withName:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut c_void, usize, *mut AnyObject)
    );
    let data_type = data_type as u32;
    let data = copy_constant_bytes(value, data_type, 1).unwrap_or_default();
    unsafe { call(this, sel, value, data_type as usize, name) };
    if name.is_null() {
        return;
    }
    let name = unsafe { metadata::nsstring(name) }.to_string();
    state::observe(|capturer| {
        record_function_constant(
            capturer,
            this as usize,
            md::FunctionConstant {
                location: md::FunctionConstantLocation::Name(name),
                data_type,
                data,
            },
        );
    });
}

unsafe extern "C-unwind" fn replacement_constant_reset(this: *mut AnyObject, sel: Sel) {
    let call = orig!(
        "reset",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel)
    );
    unsafe { call(this, sel) };
    state::observe(|capturer| {
        capturer.function_constants.remove(&(this as usize));
    });
}

unsafe extern "C-unwind" fn replacement_begin_command_buffer(
    this: *mut AnyObject,
    sel: Sel,
    allocator: *mut AnyObject,
) {
    let call = orig!(
        "beginCommandBufferWithAllocator:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject)
    );
    unsafe { call(this, sel, allocator) };
    state::observe(|capturer| {
        capturer.pending.insert(this as usize, Pending::default());
        capturer
            .mtl4_bindings
            .retain(|key, _| capturer.encoder_owner.get(key) != Some(&(this as usize)));
    });
}

unsafe extern "C-unwind" fn replacement_begin_command_buffer_options(
    this: *mut AnyObject,
    sel: Sel,
    allocator: *mut AnyObject,
    options: *mut AnyObject,
) {
    let call = orig!(
        "beginCommandBufferWithAllocator:options:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject, *mut AnyObject)
    );
    unsafe { call(this, sel, allocator, options) };
    state::observe(|capturer| {
        capturer.pending.insert(this as usize, Pending::default());
        capturer
            .mtl4_bindings
            .retain(|key, _| capturer.encoder_owner.get(key) != Some(&(this as usize)));
    });
}

unsafe extern "C-unwind" fn replacement_end_command_buffer(this: *mut AnyObject, sel: Sel) {
    let call = orig!(
        "endCommandBuffer",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel)
    );
    unsafe { call(this, sel) };
}

unsafe extern "C-unwind" fn replacement_mtl4_render_encoder(
    this: *mut AnyObject,
    sel: Sel,
    descriptor: *mut AnyObject,
) -> *mut AnyObject {
    let call = orig!(
        "renderCommandEncoderWithDescriptor:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject) -> *mut AnyObject
    );
    let result = unsafe { call(this, sel, descriptor) };
    if !result.is_null() {
        state::observe(|capturer| {
            if capturer.pending.contains_key(&(this as usize)) {
                let pass = metadata::mtl4_render_pass_desc(capturer, descriptor);
                hook::push_encoder_command(
                    capturer,
                    this as usize,
                    md::Command::BeginRenderPass(pass),
                );
                capturer
                    .encoder_owner
                    .insert(result as usize, this as usize);
                capturer
                    .mtl4_bindings
                    .insert(result as usize, Mtl4EncoderBindings::default());
            } else {
                capturer
                    .note_blocker("Metal 4 command buffer was not created through a captured call");
            }
        });
        install_mtl4_render_encoder(result);
    }
    result
}

unsafe extern "C-unwind" fn replacement_mtl4_render_encoder_options(
    this: *mut AnyObject,
    sel: Sel,
    descriptor: *mut AnyObject,
    options: MTL4RenderEncoderOptions,
) -> *mut AnyObject {
    let call = orig!(
        "renderCommandEncoderWithDescriptor:options:",
        this,
        unsafe extern "C-unwind" fn(
            *mut AnyObject,
            Sel,
            *mut AnyObject,
            MTL4RenderEncoderOptions,
        ) -> *mut AnyObject
    );
    let result = unsafe { call(this, sel, descriptor, options) };
    if !result.is_null() {
        state::observe(|capturer| {
            if capturer.pending.contains_key(&(this as usize)) {
                let mut pass = metadata::mtl4_render_pass_desc(capturer, descriptor);
                if let Err(message) = metadata::mtl4_render_encoder_options(&mut pass, options.0) {
                    capturer.note_blocker(message);
                }
                hook::push_encoder_command(
                    capturer,
                    this as usize,
                    md::Command::BeginRenderPass(pass),
                );
                capturer
                    .encoder_owner
                    .insert(result as usize, this as usize);
                capturer
                    .mtl4_bindings
                    .insert(result as usize, Mtl4EncoderBindings::default());
            } else {
                capturer
                    .note_blocker("Metal 4 command buffer was not created through a captured call");
            }
        });
        install_mtl4_render_encoder(result);
    }
    result
}

unsafe extern "C-unwind" fn replacement_mtl4_compute_encoder(
    this: *mut AnyObject,
    sel: Sel,
) -> *mut AnyObject {
    let call = orig!(
        "computeCommandEncoder",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel) -> *mut AnyObject
    );
    let result = unsafe { call(this, sel) };
    if !result.is_null() {
        state::observe(|capturer| {
            if capturer.pending.contains_key(&(this as usize)) {
                hook::push_encoder_command(capturer, this as usize, md::Command::BeginCompute);
                capturer
                    .encoder_owner
                    .insert(result as usize, this as usize);
                capturer
                    .mtl4_bindings
                    .insert(result as usize, Mtl4EncoderBindings::default());
            } else {
                capturer
                    .note_blocker("Metal 4 command buffer was not created through a captured call");
            }
        });
        install_mtl4_compute_encoder(result);
    }
    result
}

unsafe extern "C-unwind" fn replacement_mtl4_machine_learning_encoder(
    this: *mut AnyObject,
    sel: Sel,
) -> *mut AnyObject {
    let call = orig!(
        "machineLearningCommandEncoder",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel) -> *mut AnyObject
    );
    let result = unsafe { call(this, sel) };
    if !result.is_null() {
        state::observe(|capturer| {
            if capturer.pending.contains_key(&(this as usize)) {
                hook::push_encoder_command(
                    capturer,
                    this as usize,
                    md::Command::BeginMachineLearning,
                );
                capturer
                    .encoder_owner
                    .insert(result as usize, this as usize);
                capturer
                    .mtl4_bindings
                    .insert(result as usize, Mtl4EncoderBindings::default());
            } else {
                capturer
                    .note_blocker("Metal 4 command buffer was not created through a captured call");
            }
        });
        install_mtl4_machine_learning_encoder(result);
    }
    result
}

unsafe extern "C-unwind" fn replacement_mtl4_end_encoding(this: *mut AnyObject, sel: Sel) {
    let call = orig!(
        "endEncoding",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel)
    );
    unsafe { call(this, sel) };
    state::observe(|capturer| {
        if let Some(owner) = capturer.encoder_owner.remove(&(this as usize)) {
            hook::push_encoder_command(capturer, owner, md::Command::EndEncoding);
        }
        capturer.mtl4_bindings.remove(&(this as usize));
    });
}

fn install_argument_table(table: *mut AnyObject) {
    let _ = hook::install_optional(
        table,
        "setResource:atBufferIndex:",
        sel!(setResource:atBufferIndex:),
        replacement_argument_buffer as *const () as usize,
    );
    let _ = hook::install_optional(
        table,
        "setAddress:atIndex:",
        sel!(setAddress:atIndex:),
        replacement_argument_address as *const () as usize,
    );
    let _ = hook::install_optional(
        table,
        "setAddress:attributeStride:atIndex:",
        sel!(setAddress:attributeStride:atIndex:),
        replacement_argument_address_stride as *const () as usize,
    );
    let _ = hook::install_optional(
        table,
        "setTexture:atIndex:",
        sel!(setTexture:atIndex:),
        replacement_argument_texture as *const () as usize,
    );
    let _ = hook::install_optional(
        table,
        "setSamplerState:atIndex:",
        sel!(setSamplerState:atIndex:),
        replacement_argument_sampler as *const () as usize,
    );
}

unsafe extern "C-unwind" fn replacement_argument_buffer(
    this: *mut AnyObject,
    sel: Sel,
    resource_id: MTLResourceID,
    index: usize,
) {
    let call = orig!(
        "setResource:atBufferIndex:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, MTLResourceID, usize)
    );
    unsafe { call(this, sel, resource_id, index) };
    let raw = metadata::resource_id_raw(resource_id);
    state::observe(|capturer| {
        let Some(table) = capturer.lookup(this as usize, ObjectKind::ArgumentTable) else {
            capturer.note_blocker("Metal 4 argument table was not created through a captured call");
            return;
        };
        let binding = if raw == 0 {
            md::ArgumentBufferBinding::Cleared
        } else {
            match metadata::resolve_resource_id(capturer, raw) {
                Some((
                    resource,
                    ObjectKind::Buffer
                    | ObjectKind::IndirectCommandBuffer
                    | ObjectKind::AccelerationStructure
                    | ObjectKind::VisibleFunctionTable
                    | ObjectKind::IntersectionFunctionTable
                    | ObjectKind::Tensor,
                )) => md::ArgumentBufferBinding::Resource { resource },
                Some((resource, kind)) => {
                    capturer.note_blocker(format!(
                        "Metal 4 argument table #{table} bound resource {resource} of unsupported kind {kind:?}"
                    ));
                    md::ArgumentBufferBinding::Cleared
                }
                None => {
                    capturer.note_blocker(format!(
                        "Metal 4 argument table #{table} bound uncaptured resource id 0x{raw:x}"
                    ));
                    md::ArgumentBufferBinding::Cleared
                }
            }
        };
        if let Ok(index) = u32::try_from(index)
            && let Some(runtime) = capturer.argument_table_runtime.get_mut(&table)
        {
            runtime.buffers.insert(index, binding);
        }
    });
}

unsafe extern "C-unwind" fn replacement_argument_address(
    this: *mut AnyObject,
    sel: Sel,
    address: u64,
    index: usize,
) {
    let call = orig!(
        "setAddress:atIndex:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, u64, usize)
    );
    unsafe { call(this, sel, address, index) };
    state::observe(|capturer| {
        let Some(table) = capturer.lookup(this as usize, ObjectKind::ArgumentTable) else {
            capturer.note_blocker("Metal 4 argument table was not created through a captured call");
            return;
        };
        let binding = if address == 0 {
            md::ArgumentBufferBinding::Cleared
        } else {
            match metadata::resolve_buffer_address(capturer, address) {
                Some((buffer, offset)) => md::ArgumentBufferBinding::Address {
                    buffer,
                    offset,
                    attribute_stride: None,
                },
                None => {
                    capturer.note_blocker(format!(
                        "Metal 4 argument table #{table} bound GPU address 0x{address:x} outside captured buffers"
                    ));
                    md::ArgumentBufferBinding::Cleared
                }
            }
        };
        if let Ok(index) = u32::try_from(index)
            && let Some(runtime) = capturer.argument_table_runtime.get_mut(&table)
        {
            runtime.buffers.insert(index, binding);
        }
    });
}

unsafe extern "C-unwind" fn replacement_argument_address_stride(
    this: *mut AnyObject,
    sel: Sel,
    address: u64,
    stride: usize,
    index: usize,
) {
    let call = orig!(
        "setAddress:attributeStride:atIndex:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, u64, usize, usize)
    );
    unsafe { call(this, sel, address, stride, index) };
    state::observe(|capturer| {
        let Some(table) = capturer.lookup(this as usize, ObjectKind::ArgumentTable) else {
            capturer.note_blocker("Metal 4 argument table was not created through a captured call");
            return;
        };
        let binding = if address == 0 {
            md::ArgumentBufferBinding::Cleared
        } else {
            match metadata::resolve_buffer_address(capturer, address) {
                Some((buffer, offset)) => md::ArgumentBufferBinding::Address {
                    buffer,
                    offset,
                    attribute_stride: Some(stride as u64),
                },
                None => {
                    capturer.note_blocker(format!(
                        "Metal 4 argument table #{table} bound GPU address 0x{address:x} outside captured buffers"
                    ));
                    md::ArgumentBufferBinding::Cleared
                }
            }
        };
        if let Ok(index) = u32::try_from(index)
            && let Some(runtime) = capturer.argument_table_runtime.get_mut(&table)
        {
            runtime.buffers.insert(index, binding);
        }
    });
}

unsafe extern "C-unwind" fn replacement_argument_texture(
    this: *mut AnyObject,
    sel: Sel,
    resource_id: MTLResourceID,
    index: usize,
) {
    let call = orig!(
        "setTexture:atIndex:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, MTLResourceID, usize)
    );
    unsafe { call(this, sel, resource_id, index) };
    let raw = metadata::resource_id_raw(resource_id);
    state::observe(|capturer| {
        let Some(table) = capturer.lookup(this as usize, ObjectKind::ArgumentTable) else {
            capturer.note_blocker("Metal 4 argument table was not created through a captured call");
            return;
        };
        let texture = if raw == 0 {
            None
        } else {
            match metadata::resolve_resource_id(capturer, raw) {
                Some((texture, ObjectKind::Texture | ObjectKind::TextureView)) => Some(texture),
                Some(_) => {
                    capturer.note_blocker(format!(
                        "Metal 4 argument table #{table} bound texture id 0x{raw:x} which is not a texture"
                    ));
                    None
                }
                None => {
                    capturer.note_blocker(format!(
                        "Metal 4 argument table #{table} bound uncaptured texture id 0x{raw:x}"
                    ));
                    None
                }
            }
        };
        if let Ok(index) = u32::try_from(index)
            && let Some(runtime) = capturer.argument_table_runtime.get_mut(&table)
        {
            runtime.textures.insert(index, texture);
        }
    });
}

unsafe extern "C-unwind" fn replacement_argument_sampler(
    this: *mut AnyObject,
    sel: Sel,
    resource_id: MTLResourceID,
    index: usize,
) {
    let call = orig!(
        "setSamplerState:atIndex:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, MTLResourceID, usize)
    );
    unsafe { call(this, sel, resource_id, index) };
    let raw = metadata::resource_id_raw(resource_id);
    state::observe(|capturer| {
        let Some(table) = capturer.lookup(this as usize, ObjectKind::ArgumentTable) else {
            capturer.note_blocker("Metal 4 argument table was not created through a captured call");
            return;
        };
        let sampler = if raw == 0 {
            None
        } else {
            match metadata::resolve_resource_id(capturer, raw) {
                Some((sampler, ObjectKind::Sampler)) => Some(sampler),
                Some(_) => {
                    capturer.note_blocker(format!(
                        "Metal 4 argument table #{table} bound sampler id 0x{raw:x} which is not a sampler"
                    ));
                    None
                }
                None => {
                    capturer.note_blocker(format!(
                        "Metal 4 argument table #{table} bound uncaptured sampler id 0x{raw:x}"
                    ));
                    None
                }
            }
        };
        if let Ok(index) = u32::try_from(index)
            && let Some(runtime) = capturer.argument_table_runtime.get_mut(&table)
        {
            runtime.samplers.insert(index, sampler);
        }
    });
}

fn install_pipeline_state(pipeline: *mut AnyObject) {
    let _ = hook::install_optional(
        pipeline,
        "newRenderPipelineStateWithBinaryFunctions:error:",
        sel!(newRenderPipelineStateWithBinaryFunctions:error:),
        replacement_render_pipeline_binary_functions as *const () as usize,
    );
    let _ = hook::install_optional(
        pipeline,
        "newComputePipelineStateWithBinaryFunctions:error:",
        sel!(newComputePipelineStateWithBinaryFunctions:error:),
        replacement_compute_pipeline_binary_functions as *const () as usize,
    );
}

fn register_render_pipeline_capture(
    capturer: &mut Capturer,
    result: *mut AnyObject,
    descriptor: *mut AnyObject,
    linking: *mut AnyObject,
) -> Result<(), String> {
    let capture = metadata::mtl4_render_pipeline_capture(capturer, descriptor, linking)?;
    let id = metadata::register_render_pipeline(capturer, result, capture.desc);
    metadata::register_pipeline_linking(capturer, id, capture.linking);
    install_pipeline_state(result);
    Ok(())
}

fn register_compute_pipeline_capture(
    capturer: &mut Capturer,
    result: *mut AnyObject,
    descriptor: *mut AnyObject,
    linking: *mut AnyObject,
) -> Result<(), String> {
    let capture = metadata::mtl4_compute_pipeline_capture(capturer, descriptor, linking)?;
    let id = metadata::register_compute_pipeline(capturer, result, capture.desc.function);
    metadata::register_pipeline_linking(capturer, id, capture.linking);
    install_pipeline_state(result);
    Ok(())
}

unsafe extern "C-unwind" fn replacement_render_pipeline_binary_functions(
    this: *mut AnyObject,
    sel: Sel,
    descriptor: *mut AnyObject,
    error: *mut *mut AnyObject,
) -> *mut AnyObject {
    let call = orig!(
        "newRenderPipelineStateWithBinaryFunctions:error:",
        this,
        unsafe extern "C-unwind" fn(
            *mut AnyObject,
            Sel,
            *mut AnyObject,
            *mut *mut AnyObject,
        ) -> *mut AnyObject
    );
    let result = unsafe { call(this, sel, descriptor, error) };
    if !result.is_null() {
        state::observe(|capturer| {
            let Some(base) = capturer.lookup(this as usize, ObjectKind::RenderPipeline) else {
                capturer
                    .note_blocker("Metal 4 derived render pipeline base pipeline was not captured");
                return;
            };
            let Some(desc) = capturer.render_pipeline_descs.get(&base).cloned() else {
                capturer.note_blocker(
                    "Metal 4 derived render pipeline base pipeline has no captured descriptor",
                );
                return;
            };
            match metadata::mtl4_render_pipeline_binary_functions_desc(capturer, descriptor) {
                Ok(additions) => {
                    let id = metadata::register_render_pipeline(capturer, result, desc);
                    metadata::register_pipeline_linking(
                        capturer,
                        id,
                        md::PipelineLinkingDesc::DerivedRender {
                            base,
                            vertex: additions.vertex,
                            fragment: additions.fragment,
                            tile: additions.tile,
                            object: additions.object,
                            mesh: additions.mesh,
                        },
                    );
                    install_pipeline_state(result);
                }
                Err(message) => capturer.note_blocker(format!(
                    "Metal 4 derived render pipeline is not captured: {message}"
                )),
            }
        });
    }
    result
}

unsafe extern "C-unwind" fn replacement_compute_pipeline_binary_functions(
    this: *mut AnyObject,
    sel: Sel,
    descriptor: *mut AnyObject,
    error: *mut *mut AnyObject,
) -> *mut AnyObject {
    let call = orig!(
        "newComputePipelineStateWithBinaryFunctions:error:",
        this,
        unsafe extern "C-unwind" fn(
            *mut AnyObject,
            Sel,
            *mut AnyObject,
            *mut *mut AnyObject,
        ) -> *mut AnyObject
    );
    let result = unsafe { call(this, sel, descriptor, error) };
    if !result.is_null() {
        state::observe(|capturer| {
            let Some(base) = capturer.lookup(this as usize, ObjectKind::ComputePipeline) else {
                capturer.note_blocker(
                    "Metal 4 derived compute pipeline base pipeline was not captured",
                );
                return;
            };
            let Some(desc) = capturer.compute_pipeline_descs.get(&base).cloned() else {
                capturer.note_blocker(
                    "Metal 4 derived compute pipeline base pipeline has no captured descriptor",
                );
                return;
            };
            match metadata::mtl4_compute_pipeline_binary_functions(capturer, descriptor) {
                Ok(binary_functions) => {
                    let id = metadata::register_compute_pipeline(capturer, result, desc.function);
                    metadata::register_pipeline_linking(
                        capturer,
                        id,
                        md::PipelineLinkingDesc::DerivedCompute {
                            base,
                            binary_functions,
                        },
                    );
                    install_pipeline_state(result);
                }
                Err(message) => capturer.note_blocker(format!(
                    "Metal 4 derived compute pipeline is not captured: {message}"
                )),
            }
        });
    }
    result
}

fn install_compiler(compiler: *mut AnyObject) {
    let _ = hook::install_optional(
        compiler,
        "newMachineLearningPipelineStateWithDescriptor:error:",
        sel!(newMachineLearningPipelineStateWithDescriptor:error:),
        replacement_compiler_machine_learning_pipeline as *const () as usize,
    );
    let _ = hook::install_optional(
        compiler,
        "newMachineLearningPipelineStateWithDescriptor:completionHandler:",
        sel!(newMachineLearningPipelineStateWithDescriptor:completionHandler:),
        replacement_compiler_machine_learning_pipeline_async as *const () as usize,
    );
    let _ = hook::install_optional(
        compiler,
        "newLibraryWithDescriptor:error:",
        sel!(newLibraryWithDescriptor:error:),
        replacement_compiler_library as *const () as usize,
    );
    let _ = hook::install_optional(
        compiler,
        "newDynamicLibrary:error:",
        sel!(newDynamicLibrary:error:),
        replacement_compiler_dynamic_library as *const () as usize,
    );
    let _ = hook::install_optional(
        compiler,
        "newDynamicLibraryWithURL:error:",
        sel!(newDynamicLibraryWithURL:error:),
        replacement_compiler_dynamic_library_url as *const () as usize,
    );
    let _ = hook::install_optional(
        compiler,
        "newBinaryFunctionWithDescriptor:compilerTaskOptions:error:",
        sel!(newBinaryFunctionWithDescriptor:compilerTaskOptions:error:),
        replacement_compiler_binary_function as *const () as usize,
    );
    let _ = hook::install_optional(
        compiler,
        "newRenderPipelineStateWithDescriptor:compilerTaskOptions:error:",
        sel!(newRenderPipelineStateWithDescriptor:compilerTaskOptions:error:),
        replacement_compiler_render_pipeline as *const () as usize,
    );
    let _ = hook::install_optional(
        compiler,
        "newRenderPipelineStateWithDescriptor:dynamicLinkingDescriptor:compilerTaskOptions:error:",
        sel!(newRenderPipelineStateWithDescriptor:dynamicLinkingDescriptor:compilerTaskOptions:error:),
        replacement_compiler_render_pipeline_linking as *const () as usize,
    );
    let _ = hook::install_optional(
        compiler,
        "newComputePipelineStateWithDescriptor:compilerTaskOptions:error:",
        sel!(newComputePipelineStateWithDescriptor:compilerTaskOptions:error:),
        replacement_compiler_compute_pipeline as *const () as usize,
    );
    let _ = hook::install_optional(
        compiler,
        "newComputePipelineStateWithDescriptor:dynamicLinkingDescriptor:compilerTaskOptions:error:",
        sel!(newComputePipelineStateWithDescriptor:dynamicLinkingDescriptor:compilerTaskOptions:error:),
        replacement_compiler_compute_pipeline_linking as *const () as usize,
    );
    let _ = hook::install_optional(
        compiler,
        "newRenderPipelineStateBySpecializationWithDescriptor:pipeline:error:",
        sel!(newRenderPipelineStateBySpecializationWithDescriptor:pipeline:error:),
        replacement_compiler_specialized_pipeline as *const () as usize,
    );
    let _ = hook::install_optional(
        compiler,
        "newLibraryWithDescriptor:completionHandler:",
        sel!(newLibraryWithDescriptor:completionHandler:),
        replacement_compiler_library_async as *const () as usize,
    );
    let _ = hook::install_optional(
        compiler,
        "newDynamicLibrary:completionHandler:",
        sel!(newDynamicLibrary:completionHandler:),
        replacement_compiler_dynamic_library_async as *const () as usize,
    );
    let _ = hook::install_optional(
        compiler,
        "newDynamicLibraryWithURL:completionHandler:",
        sel!(newDynamicLibraryWithURL:completionHandler:),
        replacement_compiler_dynamic_library_url_async as *const () as usize,
    );
    let _ = hook::install_optional(
        compiler,
        "newRenderPipelineStateWithDescriptor:compilerTaskOptions:completionHandler:",
        sel!(newRenderPipelineStateWithDescriptor:compilerTaskOptions:completionHandler:),
        replacement_compiler_render_pipeline_async as *const () as usize,
    );
    let _ = hook::install_optional(
        compiler,
        "newComputePipelineStateWithDescriptor:compilerTaskOptions:completionHandler:",
        sel!(newComputePipelineStateWithDescriptor:compilerTaskOptions:completionHandler:),
        replacement_compiler_compute_pipeline_async as *const () as usize,
    );
    let _ = hook::install_optional(
        compiler,
        "newBinaryFunctionWithDescriptor:compilerTaskOptions:completionHandler:",
        sel!(newBinaryFunctionWithDescriptor:compilerTaskOptions:completionHandler:),
        replacement_compiler_binary_function_async as *const () as usize,
    );
    let _ = hook::install_optional(
        compiler,
        "newRenderPipelineStateWithDescriptor:dynamicLinkingDescriptor:compilerTaskOptions:completionHandler:",
        sel!(newRenderPipelineStateWithDescriptor:dynamicLinkingDescriptor:compilerTaskOptions:completionHandler:),
        replacement_compiler_render_pipeline_linking_async as *const () as usize,
    );
    let _ = hook::install_optional(
        compiler,
        "newComputePipelineStateWithDescriptor:dynamicLinkingDescriptor:compilerTaskOptions:completionHandler:",
        sel!(newComputePipelineStateWithDescriptor:dynamicLinkingDescriptor:compilerTaskOptions:completionHandler:),
        replacement_compiler_compute_pipeline_linking_async as *const () as usize,
    );
    let _ = hook::install_optional(
        compiler,
        "newRenderPipelineStateBySpecializationWithDescriptor:pipeline:completionHandler:",
        sel!(newRenderPipelineStateBySpecializationWithDescriptor:pipeline:completionHandler:),
        replacement_compiler_specialized_pipeline_async as *const () as usize,
    );
}

unsafe extern "C-unwind" fn replacement_compiler_machine_learning_pipeline(
    this: *mut AnyObject,
    sel: Sel,
    descriptor: *mut AnyObject,
    error: *mut *mut AnyObject,
) -> *mut AnyObject {
    let call = orig!(
        "newMachineLearningPipelineStateWithDescriptor:error:",
        this,
        unsafe extern "C-unwind" fn(
            *mut AnyObject,
            Sel,
            *mut AnyObject,
            *mut *mut AnyObject,
        ) -> *mut AnyObject
    );
    let result = unsafe { call(this, sel, descriptor, error) };
    if !result.is_null() {
        state::observe(|capturer| {
            match metadata::mtl4_machine_learning_pipeline_capture(capturer, result, descriptor) {
                Ok(desc) => {
                    metadata::register_machine_learning_pipeline(capturer, result, desc);
                }
                Err(message) => capturer.note_blocker(format!(
                    "Metal 4 machine learning pipeline is not captured: {message}"
                )),
            }
        });
    }
    result
}

unsafe extern "C-unwind" fn replacement_compiler_machine_learning_pipeline_async(
    this: *mut AnyObject,
    sel: Sel,
    descriptor: *mut AnyObject,
    completion: *mut c_void,
) -> *mut AnyObject {
    let call = orig!(
        "newMachineLearningPipelineStateWithDescriptor:completionHandler:",
        this,
        unsafe extern "C-unwind" fn(
            *mut AnyObject,
            Sel,
            *mut AnyObject,
            *mut c_void,
        ) -> *mut AnyObject
    );
    let mut captured: Option<metadata::MachineLearningPipelineCapture> = None;
    state::observe(|capturer| {
        match metadata::mtl4_machine_learning_pipeline_descriptor_capture(capturer, descriptor) {
            Ok(capture) => captured = Some(capture),
            Err(message) => capturer.note_blocker(format!(
                "Metal 4 machine learning pipeline is not captured: {message}"
            )),
        }
    });
    let Some(original) = (unsafe {
        RcBlock::copy(
            completion
                as *mut DynBlock<
                    dyn Fn(*mut ProtocolObject<dyn MTL4MachineLearningPipelineState>, *mut NSError),
                >,
        )
    }) else {
        return unsafe { call(this, sel, descriptor, completion) };
    };
    let wrapper: MachineLearningCompletion = RcBlock::new(
        move |result: *mut ProtocolObject<dyn MTL4MachineLearningPipelineState>,
              error: *mut NSError| {
            if !result.is_null()
                && let Some(capture) = captured.as_ref()
            {
                let pointer = result as *mut AnyObject;
                state::observe(|capturer| {
                    match metadata::mtl4_machine_learning_pipeline_state_capture(
                        capture.clone(),
                        pointer,
                    ) {
                        Ok(desc) => {
                            metadata::register_machine_learning_pipeline(capturer, pointer, desc);
                        }
                        Err(message) => capturer.note_blocker(format!(
                            "Metal 4 machine learning pipeline is not captured: {message}"
                        )),
                    }
                });
            }
            original.call((result, error));
        },
    );
    unsafe {
        call(
            this,
            sel,
            descriptor,
            RcBlock::as_ptr(&wrapper) as *mut c_void,
        )
    }
}

unsafe extern "C-unwind" fn replacement_compiler_binary_function(
    this: *mut AnyObject,
    sel: Sel,
    descriptor: *mut AnyObject,
    task_options: *mut AnyObject,
    error: *mut *mut AnyObject,
) -> *mut AnyObject {
    let call = orig!(
        "newBinaryFunctionWithDescriptor:compilerTaskOptions:error:",
        this,
        unsafe extern "C-unwind" fn(
            *mut AnyObject,
            Sel,
            *mut AnyObject,
            *mut AnyObject,
            *mut *mut AnyObject,
        ) -> *mut AnyObject
    );
    let result = unsafe { call(this, sel, descriptor, task_options, error) };
    if !result.is_null() {
        state::observe(|capturer| {
            match metadata::mtl4_binary_function_desc(capturer, descriptor) {
                Ok(binary) => {
                    metadata::register_binary_function(capturer, result, binary);
                }
                Err(message) => capturer.note_blocker(format!(
                    "Metal 4 binary function is not captured: {message}"
                )),
            }
        });
    }
    result
}

type BinaryCompletion = RcBlock<dyn Fn(*mut ProtocolObject<dyn MTL4BinaryFunction>, *mut NSError)>;
type LibraryCompletion = RcBlock<dyn Fn(*mut ProtocolObject<dyn MTLLibrary>, *mut NSError)>;
type DynamicLibraryCompletion =
    RcBlock<dyn Fn(*mut ProtocolObject<dyn MTLDynamicLibrary>, *mut NSError)>;
type RenderCompletion =
    RcBlock<dyn Fn(*mut ProtocolObject<dyn MTLRenderPipelineState>, *mut NSError)>;
type ComputeCompletion =
    RcBlock<dyn Fn(*mut ProtocolObject<dyn MTLComputePipelineState>, *mut NSError)>;
type MachineLearningCompletion =
    RcBlock<dyn Fn(*mut ProtocolObject<dyn MTL4MachineLearningPipelineState>, *mut NSError)>;

unsafe extern "C-unwind" fn replacement_compiler_binary_function_async(
    this: *mut AnyObject,
    sel: Sel,
    descriptor: *mut AnyObject,
    task_options: *mut AnyObject,
    completion: *mut c_void,
) -> *mut AnyObject {
    let call = orig!(
        "newBinaryFunctionWithDescriptor:compilerTaskOptions:completionHandler:",
        this,
        unsafe extern "C-unwind" fn(
            *mut AnyObject,
            Sel,
            *mut AnyObject,
            *mut AnyObject,
            *mut c_void,
        ) -> *mut AnyObject
    );
    let mut captured: Option<md::BinaryFunction> = None;
    state::observe(
        |capturer| match metadata::mtl4_binary_function_desc(capturer, descriptor) {
            Ok(binary) => captured = Some(binary),
            Err(message) => capturer.note_blocker(format!(
                "Metal 4 binary function is not captured: {message}"
            )),
        },
    );
    let Some(original) = (unsafe {
        RcBlock::copy(
            completion
                as *mut DynBlock<dyn Fn(*mut ProtocolObject<dyn MTL4BinaryFunction>, *mut NSError)>,
        )
    }) else {
        return unsafe { call(this, sel, descriptor, task_options, completion) };
    };
    let wrapper: BinaryCompletion = RcBlock::new(
        move |result: *mut ProtocolObject<dyn MTL4BinaryFunction>, error: *mut NSError| {
            if !result.is_null()
                && let Some(binary) = captured.as_ref()
            {
                let pointer = result as *mut AnyObject;
                state::observe(|capturer| {
                    metadata::register_binary_function(capturer, pointer, binary.clone());
                });
            }
            original.call((result, error));
        },
    );
    unsafe {
        call(
            this,
            sel,
            descriptor,
            task_options,
            RcBlock::as_ptr(&wrapper) as *mut c_void,
        )
    }
}

unsafe extern "C-unwind" fn replacement_compiler_library(
    this: *mut AnyObject,
    sel: Sel,
    descriptor: *mut AnyObject,
    error: *mut *mut AnyObject,
) -> *mut AnyObject {
    let call = orig!(
        "newLibraryWithDescriptor:error:",
        this,
        unsafe extern "C-unwind" fn(
            *mut AnyObject,
            Sel,
            *mut AnyObject,
            *mut *mut AnyObject,
        ) -> *mut AnyObject
    );
    let result = unsafe { call(this, sel, descriptor, error) };
    if !result.is_null() {
        state::observe(
            |capturer| match metadata::mtl4_library_capture(capturer, descriptor) {
                Ok(capture) => {
                    metadata::register_library(
                        capturer,
                        result,
                        capture.source,
                        capture.data,
                        capture.dynamic_libraries,
                        capture.compile_options,
                    );
                }
                Err(message) => capturer.note_blocker(format!(
                    "Metal 4 compiler library is not captured: {message}"
                )),
            },
        );
        hook::install_library(result);
    }
    result
}

unsafe extern "C-unwind" fn replacement_compiler_dynamic_library(
    this: *mut AnyObject,
    sel: Sel,
    library: *mut AnyObject,
    error: *mut *mut AnyObject,
) -> *mut AnyObject {
    let call = orig!(
        "newDynamicLibrary:error:",
        this,
        unsafe extern "C-unwind" fn(
            *mut AnyObject,
            Sel,
            *mut AnyObject,
            *mut *mut AnyObject,
        ) -> *mut AnyObject
    );
    let result = unsafe { call(this, sel, library, error) };
    if !result.is_null() {
        state::observe(
            |capturer| match capturer.lookup(library as usize, ObjectKind::Library) {
                Some(library) => {
                    metadata::register_dynamic_library(
                        capturer,
                        result,
                        md::DynamicLibrarySource::Library(library),
                    );
                }
                None => capturer.note_blocker(
                    "Metal dynamic library was created from a library that was not captured",
                ),
            },
        );
    }
    result
}

unsafe extern "C-unwind" fn replacement_compiler_dynamic_library_url(
    this: *mut AnyObject,
    sel: Sel,
    url: *mut AnyObject,
    error: *mut *mut AnyObject,
) -> *mut AnyObject {
    let call = orig!(
        "newDynamicLibraryWithURL:error:",
        this,
        unsafe extern "C-unwind" fn(
            *mut AnyObject,
            Sel,
            *mut AnyObject,
            *mut *mut AnyObject,
        ) -> *mut AnyObject
    );
    let result = unsafe { call(this, sel, url, error) };
    if !result.is_null() {
        let path = unsafe { &*(url as *const NSURL) }
            .path()
            .map(|path| path.to_string());
        let data = path.and_then(|path| std::fs::read(path).ok());
        state::observe(|capturer| match data {
            Some(data) => {
                metadata::register_dynamic_library(
                    capturer,
                    result,
                    md::DynamicLibrarySource::Binary(data),
                );
            }
            None => capturer.note_blocker(
                "Metal dynamic library was loaded from a URL whose bytes could not be read",
            ),
        });
    }
    result
}

unsafe extern "C-unwind" fn replacement_compiler_render_pipeline(
    this: *mut AnyObject,
    sel: Sel,
    descriptor: *mut AnyObject,
    task_options: *mut AnyObject,
    error: *mut *mut AnyObject,
) -> *mut AnyObject {
    let call = orig!(
        "newRenderPipelineStateWithDescriptor:compilerTaskOptions:error:",
        this,
        unsafe extern "C-unwind" fn(
            *mut AnyObject,
            Sel,
            *mut AnyObject,
            *mut AnyObject,
            *mut *mut AnyObject,
        ) -> *mut AnyObject
    );
    let result = unsafe { call(this, sel, descriptor, task_options, error) };
    if !result.is_null() {
        state::observe(|capturer| {
            if let Err(message) =
                register_render_pipeline_capture(capturer, result, descriptor, std::ptr::null_mut())
            {
                capturer.note_blocker(format!(
                    "Metal 4 render pipeline is not captured: {message}"
                ));
            }
        });
    }
    result
}

unsafe extern "C-unwind" fn replacement_compiler_render_pipeline_linking(
    this: *mut AnyObject,
    sel: Sel,
    descriptor: *mut AnyObject,
    linking: *mut AnyObject,
    task_options: *mut AnyObject,
    error: *mut *mut AnyObject,
) -> *mut AnyObject {
    let call = orig!(
        "newRenderPipelineStateWithDescriptor:dynamicLinkingDescriptor:compilerTaskOptions:error:",
        this,
        unsafe extern "C-unwind" fn(
            *mut AnyObject,
            Sel,
            *mut AnyObject,
            *mut AnyObject,
            *mut AnyObject,
            *mut *mut AnyObject,
        ) -> *mut AnyObject
    );
    let result = unsafe { call(this, sel, descriptor, linking, task_options, error) };
    if !result.is_null() {
        state::observe(|capturer| {
            if let Err(message) =
                register_render_pipeline_capture(capturer, result, descriptor, linking)
            {
                capturer.note_blocker(format!(
                    "Metal 4 render pipeline is not captured: {message}"
                ));
            }
        });
    }
    result
}

unsafe extern "C-unwind" fn replacement_compiler_compute_pipeline(
    this: *mut AnyObject,
    sel: Sel,
    descriptor: *mut AnyObject,
    task_options: *mut AnyObject,
    error: *mut *mut AnyObject,
) -> *mut AnyObject {
    let call = orig!(
        "newComputePipelineStateWithDescriptor:compilerTaskOptions:error:",
        this,
        unsafe extern "C-unwind" fn(
            *mut AnyObject,
            Sel,
            *mut AnyObject,
            *mut AnyObject,
            *mut *mut AnyObject,
        ) -> *mut AnyObject
    );
    let result = unsafe { call(this, sel, descriptor, task_options, error) };
    if !result.is_null() {
        state::observe(|capturer| {
            if let Err(message) = register_compute_pipeline_capture(
                capturer,
                result,
                descriptor,
                std::ptr::null_mut(),
            ) {
                capturer.note_blocker(format!(
                    "Metal 4 compute pipeline is not captured: {message}"
                ));
            }
        });
    }
    result
}

unsafe extern "C-unwind" fn replacement_compiler_compute_pipeline_linking(
    this: *mut AnyObject,
    sel: Sel,
    descriptor: *mut AnyObject,
    linking: *mut AnyObject,
    task_options: *mut AnyObject,
    error: *mut *mut AnyObject,
) -> *mut AnyObject {
    let call = orig!(
        "newComputePipelineStateWithDescriptor:dynamicLinkingDescriptor:compilerTaskOptions:error:",
        this,
        unsafe extern "C-unwind" fn(
            *mut AnyObject,
            Sel,
            *mut AnyObject,
            *mut AnyObject,
            *mut AnyObject,
            *mut *mut AnyObject,
        ) -> *mut AnyObject
    );
    let result = unsafe { call(this, sel, descriptor, linking, task_options, error) };
    if !result.is_null() {
        state::observe(|capturer| {
            if let Err(message) =
                register_compute_pipeline_capture(capturer, result, descriptor, linking)
            {
                capturer.note_blocker(format!(
                    "Metal 4 compute pipeline is not captured: {message}"
                ));
            }
        });
    }
    result
}

unsafe extern "C-unwind" fn replacement_compiler_specialized_pipeline(
    this: *mut AnyObject,
    sel: Sel,
    descriptor: *mut AnyObject,
    pipeline: *mut AnyObject,
    error: *mut *mut AnyObject,
) -> *mut AnyObject {
    let call = orig!(
        "newRenderPipelineStateBySpecializationWithDescriptor:pipeline:error:",
        this,
        unsafe extern "C-unwind" fn(
            *mut AnyObject,
            Sel,
            *mut AnyObject,
            *mut AnyObject,
            *mut *mut AnyObject,
        ) -> *mut AnyObject
    );
    let result = unsafe { call(this, sel, descriptor, pipeline, error) };
    if !result.is_null() {
        state::observe(|capturer| {
            let Some(base) = capturer.lookup(pipeline as usize, ObjectKind::RenderPipeline) else {
                capturer.note_blocker(
                    "Metal 4 specialized render pipeline base pipeline was not captured",
                );
                return;
            };
            let Some(base_desc) = capturer.render_pipeline_descs.get(&base).cloned() else {
                capturer.note_blocker(
                    "Metal 4 specialized render pipeline base pipeline has no captured descriptor",
                );
                return;
            };
            match metadata::mtl4_render_pipeline_specialization_capture(
                base, &base_desc, descriptor,
            ) {
                Ok(capture) => {
                    let id = metadata::register_render_pipeline(capturer, result, capture.desc);
                    metadata::register_pipeline_specialization(
                        capturer,
                        id,
                        capture.specialization,
                    );
                    install_pipeline_state(result);
                }
                Err(message) => capturer.note_blocker(format!(
                    "Metal 4 specialized render pipeline is not captured: {message}"
                )),
            }
        });
    }
    result
}

unsafe extern "C-unwind" fn replacement_compiler_library_async(
    this: *mut AnyObject,
    sel: Sel,
    descriptor: *mut AnyObject,
    completion: *mut c_void,
) -> *mut AnyObject {
    let call = orig!(
        "newLibraryWithDescriptor:completionHandler:",
        this,
        unsafe extern "C-unwind" fn(
            *mut AnyObject,
            Sel,
            *mut AnyObject,
            *mut c_void,
        ) -> *mut AnyObject
    );
    let mut captured: Option<metadata::LibraryCapture> = None;
    state::observe(
        |capturer| match metadata::mtl4_library_capture(capturer, descriptor) {
            Ok(capture) => captured = Some(capture),
            Err(message) => capturer.note_blocker(format!(
                "Metal 4 compiler library is not captured: {message}"
            )),
        },
    );
    let Some(original) = (unsafe {
        RcBlock::copy(
            completion as *mut DynBlock<dyn Fn(*mut ProtocolObject<dyn MTLLibrary>, *mut NSError)>,
        )
    }) else {
        return unsafe { call(this, sel, descriptor, completion) };
    };
    let wrapper: LibraryCompletion = RcBlock::new(
        move |result: *mut ProtocolObject<dyn MTLLibrary>, error: *mut NSError| {
            if !result.is_null()
                && let Some(capture) = captured.as_ref()
            {
                let pointer = result as *mut AnyObject;
                let source = capture.source;
                let data = capture.data.clone();
                let dynamic_libraries = capture.dynamic_libraries.clone();
                let compile_options = capture.compile_options.clone();
                state::observe(|capturer| {
                    metadata::register_library(
                        capturer,
                        pointer,
                        source,
                        data,
                        dynamic_libraries,
                        compile_options,
                    );
                });
                hook::install_library(pointer);
            }
            original.call((result, error));
        },
    );
    unsafe {
        call(
            this,
            sel,
            descriptor,
            RcBlock::as_ptr(&wrapper) as *mut c_void,
        )
    }
}

unsafe extern "C-unwind" fn replacement_compiler_dynamic_library_async(
    this: *mut AnyObject,
    sel: Sel,
    library: *mut AnyObject,
    completion: *mut c_void,
) -> *mut AnyObject {
    let call = orig!(
        "newDynamicLibrary:completionHandler:",
        this,
        unsafe extern "C-unwind" fn(
            *mut AnyObject,
            Sel,
            *mut AnyObject,
            *mut c_void,
        ) -> *mut AnyObject
    );
    let mut library_id = None;
    state::observe(
        |capturer| match capturer.lookup(library as usize, ObjectKind::Library) {
            Some(id) => library_id = Some(id),
            None => capturer.note_blocker(
                "Metal dynamic library was created from a library that was not captured",
            ),
        },
    );
    let Some(original) = (unsafe {
        RcBlock::copy(
            completion
                as *mut DynBlock<dyn Fn(*mut ProtocolObject<dyn MTLDynamicLibrary>, *mut NSError)>,
        )
    }) else {
        return unsafe { call(this, sel, library, completion) };
    };
    let wrapper: DynamicLibraryCompletion = RcBlock::new(
        move |result: *mut ProtocolObject<dyn MTLDynamicLibrary>, error: *mut NSError| {
            if !result.is_null()
                && let Some(library) = library_id
            {
                let pointer = result as *mut AnyObject;
                state::observe(|capturer| {
                    metadata::register_dynamic_library(
                        capturer,
                        pointer,
                        md::DynamicLibrarySource::Library(library),
                    );
                });
            }
            original.call((result, error));
        },
    );
    unsafe { call(this, sel, library, RcBlock::as_ptr(&wrapper) as *mut c_void) }
}

unsafe extern "C-unwind" fn replacement_compiler_dynamic_library_url_async(
    this: *mut AnyObject,
    sel: Sel,
    url: *mut AnyObject,
    completion: *mut c_void,
) -> *mut AnyObject {
    let call = orig!(
        "newDynamicLibraryWithURL:completionHandler:",
        this,
        unsafe extern "C-unwind" fn(
            *mut AnyObject,
            Sel,
            *mut AnyObject,
            *mut c_void,
        ) -> *mut AnyObject
    );
    let path = unsafe { &*(url as *const NSURL) }
        .path()
        .map(|path| path.to_string());
    let data = path.and_then(|path| std::fs::read(path).ok());
    if data.is_none() {
        state::observe(|capturer| {
            capturer.note_blocker(
                "Metal dynamic library was loaded from a URL whose bytes could not be read",
            );
        });
    }
    let Some(original) = (unsafe {
        RcBlock::copy(
            completion
                as *mut DynBlock<dyn Fn(*mut ProtocolObject<dyn MTLDynamicLibrary>, *mut NSError)>,
        )
    }) else {
        return unsafe { call(this, sel, url, completion) };
    };
    let wrapper: DynamicLibraryCompletion = RcBlock::new(
        move |result: *mut ProtocolObject<dyn MTLDynamicLibrary>, error: *mut NSError| {
            if !result.is_null()
                && let Some(data) = data.as_ref()
            {
                let pointer = result as *mut AnyObject;
                let data = data.clone();
                state::observe(|capturer| {
                    metadata::register_dynamic_library(
                        capturer,
                        pointer,
                        md::DynamicLibrarySource::Binary(data),
                    );
                });
            }
            original.call((result, error));
        },
    );
    unsafe { call(this, sel, url, RcBlock::as_ptr(&wrapper) as *mut c_void) }
}

unsafe extern "C-unwind" fn replacement_compiler_render_pipeline_async(
    this: *mut AnyObject,
    sel: Sel,
    descriptor: *mut AnyObject,
    task_options: *mut AnyObject,
    completion: *mut c_void,
) -> *mut AnyObject {
    let call = orig!(
        "newRenderPipelineStateWithDescriptor:compilerTaskOptions:completionHandler:",
        this,
        unsafe extern "C-unwind" fn(
            *mut AnyObject,
            Sel,
            *mut AnyObject,
            *mut AnyObject,
            *mut c_void,
        ) -> *mut AnyObject
    );
    let mut captured: Option<metadata::RenderPipelineCapture> = None;
    state::observe(|capturer| {
        match metadata::mtl4_render_pipeline_capture(capturer, descriptor, std::ptr::null_mut()) {
            Ok(value) => captured = Some(value),
            Err(message) => capturer.note_blocker(format!(
                "Metal 4 render pipeline is not captured: {message}"
            )),
        }
    });
    let Some(original) = (unsafe {
        RcBlock::copy(
            completion
                as *mut DynBlock<
                    dyn Fn(*mut ProtocolObject<dyn MTLRenderPipelineState>, *mut NSError),
                >,
        )
    }) else {
        return unsafe { call(this, sel, descriptor, task_options, completion) };
    };
    let wrapper: RenderCompletion = RcBlock::new(
        move |result: *mut ProtocolObject<dyn MTLRenderPipelineState>, error: *mut NSError| {
            if !result.is_null()
                && let Some(capture) = captured.as_ref()
            {
                let pointer = result as *mut AnyObject;
                state::observe(|capturer| {
                    let id =
                        metadata::register_render_pipeline(capturer, pointer, capture.desc.clone());
                    metadata::register_pipeline_linking(capturer, id, capture.linking.clone());
                });
                install_pipeline_state(pointer);
            }
            original.call((result, error));
        },
    );
    unsafe {
        call(
            this,
            sel,
            descriptor,
            task_options,
            RcBlock::as_ptr(&wrapper) as *mut c_void,
        )
    }
}

unsafe extern "C-unwind" fn replacement_compiler_compute_pipeline_async(
    this: *mut AnyObject,
    sel: Sel,
    descriptor: *mut AnyObject,
    task_options: *mut AnyObject,
    completion: *mut c_void,
) -> *mut AnyObject {
    let call = orig!(
        "newComputePipelineStateWithDescriptor:compilerTaskOptions:completionHandler:",
        this,
        unsafe extern "C-unwind" fn(
            *mut AnyObject,
            Sel,
            *mut AnyObject,
            *mut AnyObject,
            *mut c_void,
        ) -> *mut AnyObject
    );
    let mut captured: Option<metadata::ComputePipelineCapture> = None;
    state::observe(|capturer| {
        match metadata::mtl4_compute_pipeline_capture(capturer, descriptor, std::ptr::null_mut()) {
            Ok(value) => captured = Some(value),
            Err(message) => capturer.note_blocker(format!(
                "Metal 4 compute pipeline is not captured: {message}"
            )),
        }
    });
    let Some(original) = (unsafe {
        RcBlock::copy(
            completion
                as *mut DynBlock<
                    dyn Fn(*mut ProtocolObject<dyn MTLComputePipelineState>, *mut NSError),
                >,
        )
    }) else {
        return unsafe { call(this, sel, descriptor, task_options, completion) };
    };
    let wrapper: ComputeCompletion = RcBlock::new(
        move |result: *mut ProtocolObject<dyn MTLComputePipelineState>, error: *mut NSError| {
            if !result.is_null()
                && let Some(capture) = captured.as_ref()
            {
                let pointer = result as *mut AnyObject;
                state::observe(|capturer| {
                    let id = metadata::register_compute_pipeline(
                        capturer,
                        pointer,
                        capture.desc.function,
                    );
                    metadata::register_pipeline_linking(capturer, id, capture.linking.clone());
                });
                install_pipeline_state(pointer);
            }
            original.call((result, error));
        },
    );
    unsafe {
        call(
            this,
            sel,
            descriptor,
            task_options,
            RcBlock::as_ptr(&wrapper) as *mut c_void,
        )
    }
}

unsafe extern "C-unwind" fn replacement_compiler_render_pipeline_linking_async(
    this: *mut AnyObject,
    sel: Sel,
    descriptor: *mut AnyObject,
    linking: *mut AnyObject,
    task_options: *mut AnyObject,
    completion: *mut c_void,
) -> *mut AnyObject {
    let call = orig!(
        "newRenderPipelineStateWithDescriptor:dynamicLinkingDescriptor:compilerTaskOptions:completionHandler:",
        this,
        unsafe extern "C-unwind" fn(
            *mut AnyObject,
            Sel,
            *mut AnyObject,
            *mut AnyObject,
            *mut AnyObject,
            *mut c_void,
        ) -> *mut AnyObject
    );
    let mut captured: Option<metadata::RenderPipelineCapture> = None;
    state::observe(|capturer| {
        match metadata::mtl4_render_pipeline_capture(capturer, descriptor, linking) {
            Ok(value) => captured = Some(value),
            Err(message) => capturer.note_blocker(format!(
                "Metal 4 render pipeline is not captured: {message}"
            )),
        }
    });
    let Some(original) = (unsafe {
        RcBlock::copy(
            completion
                as *mut DynBlock<
                    dyn Fn(*mut ProtocolObject<dyn MTLRenderPipelineState>, *mut NSError),
                >,
        )
    }) else {
        return unsafe { call(this, sel, descriptor, linking, task_options, completion) };
    };
    let wrapper: RenderCompletion = RcBlock::new(
        move |result: *mut ProtocolObject<dyn MTLRenderPipelineState>, error: *mut NSError| {
            if !result.is_null()
                && let Some(capture) = captured.as_ref()
            {
                let pointer = result as *mut AnyObject;
                state::observe(|capturer| {
                    let id =
                        metadata::register_render_pipeline(capturer, pointer, capture.desc.clone());
                    metadata::register_pipeline_linking(capturer, id, capture.linking.clone());
                });
                install_pipeline_state(pointer);
            }
            original.call((result, error));
        },
    );
    unsafe {
        call(
            this,
            sel,
            descriptor,
            linking,
            task_options,
            RcBlock::as_ptr(&wrapper) as *mut c_void,
        )
    }
}

unsafe extern "C-unwind" fn replacement_compiler_compute_pipeline_linking_async(
    this: *mut AnyObject,
    sel: Sel,
    descriptor: *mut AnyObject,
    linking: *mut AnyObject,
    task_options: *mut AnyObject,
    completion: *mut c_void,
) -> *mut AnyObject {
    let call = orig!(
        "newComputePipelineStateWithDescriptor:dynamicLinkingDescriptor:compilerTaskOptions:completionHandler:",
        this,
        unsafe extern "C-unwind" fn(
            *mut AnyObject,
            Sel,
            *mut AnyObject,
            *mut AnyObject,
            *mut AnyObject,
            *mut c_void,
        ) -> *mut AnyObject
    );
    let mut captured: Option<metadata::ComputePipelineCapture> = None;
    state::observe(|capturer| {
        match metadata::mtl4_compute_pipeline_capture(capturer, descriptor, linking) {
            Ok(value) => captured = Some(value),
            Err(message) => capturer.note_blocker(format!(
                "Metal 4 compute pipeline is not captured: {message}"
            )),
        }
    });
    let Some(original) = (unsafe {
        RcBlock::copy(
            completion
                as *mut DynBlock<
                    dyn Fn(*mut ProtocolObject<dyn MTLComputePipelineState>, *mut NSError),
                >,
        )
    }) else {
        return unsafe { call(this, sel, descriptor, linking, task_options, completion) };
    };
    let wrapper: ComputeCompletion = RcBlock::new(
        move |result: *mut ProtocolObject<dyn MTLComputePipelineState>, error: *mut NSError| {
            if !result.is_null()
                && let Some(capture) = captured.as_ref()
            {
                let pointer = result as *mut AnyObject;
                state::observe(|capturer| {
                    let id = metadata::register_compute_pipeline(
                        capturer,
                        pointer,
                        capture.desc.function,
                    );
                    metadata::register_pipeline_linking(capturer, id, capture.linking.clone());
                });
                install_pipeline_state(pointer);
            }
            original.call((result, error));
        },
    );
    unsafe {
        call(
            this,
            sel,
            descriptor,
            linking,
            task_options,
            RcBlock::as_ptr(&wrapper) as *mut c_void,
        )
    }
}

unsafe extern "C-unwind" fn replacement_compiler_specialized_pipeline_async(
    this: *mut AnyObject,
    sel: Sel,
    descriptor: *mut AnyObject,
    pipeline: *mut AnyObject,
    completion: *mut c_void,
) -> *mut AnyObject {
    let call = orig!(
        "newRenderPipelineStateBySpecializationWithDescriptor:pipeline:completionHandler:",
        this,
        unsafe extern "C-unwind" fn(
            *mut AnyObject,
            Sel,
            *mut AnyObject,
            *mut AnyObject,
            *mut c_void,
        ) -> *mut AnyObject
    );
    let mut captured: Option<metadata::PipelineSpecializationCapture> = None;
    state::observe(|capturer| {
        let Some(base) = capturer.lookup(pipeline as usize, ObjectKind::RenderPipeline) else {
            capturer
                .note_blocker("Metal 4 specialized render pipeline base pipeline was not captured");
            return;
        };
        let Some(base_desc) = capturer.render_pipeline_descs.get(&base).cloned() else {
            capturer.note_blocker(
                "Metal 4 specialized render pipeline base pipeline has no captured descriptor",
            );
            return;
        };
        match metadata::mtl4_render_pipeline_specialization_capture(base, &base_desc, descriptor) {
            Ok(capture) => captured = Some(capture),
            Err(message) => capturer.note_blocker(format!(
                "Metal 4 specialized render pipeline is not captured: {message}"
            )),
        }
    });
    let Some(original) = (unsafe {
        RcBlock::copy(
            completion
                as *mut DynBlock<
                    dyn Fn(*mut ProtocolObject<dyn MTLRenderPipelineState>, *mut NSError),
                >,
        )
    }) else {
        return unsafe { call(this, sel, descriptor, pipeline, completion) };
    };
    let wrapper: RenderCompletion = RcBlock::new(
        move |result: *mut ProtocolObject<dyn MTLRenderPipelineState>, error: *mut NSError| {
            if !result.is_null()
                && let Some(capture) = captured.as_ref()
            {
                let pointer = result as *mut AnyObject;
                state::observe(|capturer| {
                    let id =
                        metadata::register_render_pipeline(capturer, pointer, capture.desc.clone());
                    metadata::register_pipeline_specialization(
                        capturer,
                        id,
                        capture.specialization.clone(),
                    );
                });
                install_pipeline_state(pointer);
            }
            original.call((result, error));
        },
    );
    unsafe {
        call(
            this,
            sel,
            descriptor,
            pipeline,
            RcBlock::as_ptr(&wrapper) as *mut c_void,
        )
    }
}

fn flush_argument_tables(capturer: &mut Capturer, owner: usize, encoder: usize) {
    let Some(bindings) = capturer.mtl4_bindings.get(&encoder).copied() else {
        return;
    };
    let mut seen = BTreeSet::new();
    let mut tables = Vec::new();
    for table in bindings
        .render
        .into_iter()
        .flatten()
        .chain(bindings.compute)
        .chain(bindings.machine_learning)
    {
        if seen.insert(table) {
            tables.push(table);
        }
    }
    for table in tables {
        if let Some(state) = capturer.argument_table_state(table) {
            hook::push_encoder_command(
                capturer,
                owner,
                md::Command::SetArgumentTableState { table, state },
            );
        }
    }
}

fn resolve_index_buffer(capturer: &mut Capturer, address: u64) -> (Option<ObjectId>, u64) {
    if address == 0 {
        return (None, 0);
    }
    match metadata::resolve_buffer_address(capturer, address) {
        Some((buffer, offset)) => (Some(buffer), offset),
        None => {
            capturer.note_blocker(format!(
                "Metal 4 indexed draw used GPU address 0x{address:x} outside captured buffers"
            ));
            (None, 0)
        }
    }
}

fn resolve_indirect_buffer(
    capturer: &mut Capturer,
    address: u64,
    label: &str,
) -> Option<(ObjectId, u64)> {
    if address == 0 {
        capturer.note_blocker(format!(
            "Metal 4 {label} used a null indirect buffer address"
        ));
        return None;
    }
    match metadata::resolve_buffer_address(capturer, address) {
        Some(resolved) => Some(resolved),
        None => {
            capturer.note_blocker(format!(
                "Metal 4 {label} used GPU address 0x{address:x} outside captured buffers"
            ));
            None
        }
    }
}

unsafe extern "C-unwind" fn replacement_mtl4_commit(
    this: *mut AnyObject,
    _sel: Sel,
    buffers: *const *mut AnyObject,
    count: usize,
) {
    let call = orig!(
        "commit:count:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *const *mut AnyObject, usize)
    );
    let call_options = orig!(
        "commit:count:options:",
        this,
        unsafe extern "C-unwind" fn(
            *mut AnyObject,
            Sel,
            *const *mut AnyObject,
            usize,
            *mut AnyObject,
        )
    );
    mtl4_commit(
        this,
        buffers,
        count,
        None,
        |this, buffers, count, options| match options {
            Some(options) => unsafe {
                call_options(this, sel!(commit:count:options:), buffers, count, options)
            },
            None => unsafe { call(this, sel!(commit:count:), buffers, count) },
        },
    );
}

unsafe extern "C-unwind" fn replacement_mtl4_commit_options(
    this: *mut AnyObject,
    _sel: Sel,
    buffers: *const *mut AnyObject,
    count: usize,
    options: *mut AnyObject,
) {
    let call = orig!(
        "commit:count:options:",
        this,
        unsafe extern "C-unwind" fn(
            *mut AnyObject,
            Sel,
            *const *mut AnyObject,
            usize,
            *mut AnyObject,
        )
    );
    mtl4_commit(
        this,
        buffers,
        count,
        (!options.is_null()).then_some(options),
        |this, buffers, count, options| unsafe {
            call(
                this,
                sel!(commit:count:options:),
                buffers,
                count,
                options.unwrap_or(std::ptr::null_mut()),
            )
        },
    );
}

type FinishFrame = (u32, usize, Vec<(ObjectId, md::ResourceKind, usize)>);
type FeedbackState = Arc<(Mutex<Option<Result<(f64, f64), String>>>, Condvar)>;
type CommitFeedbackBlock = RcBlock<dyn Fn(NonNull<ProtocolObject<dyn MTL4CommitFeedback>>)>;

struct CommitPlan {
    frame: u32,
    device: usize,
    commands: Vec<md::Command>,
    command_stacks: Vec<u32>,
    indirect_commands: Vec<(ObjectId, Vec<Vec<md::IndirectCommand>>)>,
    new_resources: Vec<(ObjectId, md::ResourceKind, usize)>,
    reused_resources: Vec<(ObjectId, md::ResourceKind, usize, state::ContentBaseline)>,
}

fn mtl4_commit(
    this: *mut AnyObject,
    buffers: *const *mut AnyObject,
    count: usize,
    mut options: Option<*mut AnyObject>,
    call: impl FnOnce(*mut AnyObject, *const *mut AnyObject, usize, Option<*mut AnyObject>),
) {
    let pointers: Vec<usize> = if buffers.is_null() || count == 0 {
        Vec::new()
    } else {
        unsafe { std::slice::from_raw_parts(buffers, count) }
            .iter()
            .map(|pointer| *pointer as usize)
            .collect()
    };
    let mut plan: Option<CommitPlan> = None;
    state::observe(|capturer| {
        if pointers.is_empty() {
            return;
        }
        capturer.poll_trigger();
        let mut commands = Vec::new();
        let mut command_stacks = Vec::new();
        let mut saw_pending = false;
        for pointer in &pointers {
            if let Some(pending) = capturer.pending.get(pointer).cloned() {
                saw_pending = true;
                commands.extend(pending.commands);
                command_stacks.extend(pending.command_stacks);
            }
        }
        if !saw_pending || commands.is_empty() {
            return;
        }
        let frame = capturer.frames_presented.saturating_add(1);
        if frame < capturer.first_frame || frame > capturer.last_frame {
            capturer.queue_events.clear();
            return;
        }
        let queued = std::mem::take(&mut capturer.queue_events);
        if !queued.is_empty() {
            let mut combined_commands = Vec::with_capacity(queued.len() + commands.len());
            let mut combined_stacks = Vec::with_capacity(queued.len() + command_stacks.len());
            for (command, stack) in queued {
                combined_commands.push(command);
                combined_stacks.push(stack);
            }
            combined_commands.append(&mut commands);
            combined_stacks.append(&mut command_stacks);
            commands = combined_commands;
            command_stacks = combined_stacks;
        }
        let mut ids = BTreeSet::new();
        for command in &commands {
            metadata::collect_command_resource_ids(capturer, command, &mut ids);
        }
        let mut indirect_commands = Vec::new();
        for command in &commands {
            let md::Command::ExecuteIndirect { buffer, .. } = command else {
                continue;
            };
            if indirect_commands
                .iter()
                .any(|(id, _): &(ObjectId, Vec<Vec<md::IndirectCommand>>)| id == buffer)
            {
                continue;
            }
            let slots = capturer
                .indirect_commands
                .get(buffer)
                .map(|commands| {
                    let max_slot = commands.keys().next_back().copied();
                    let mut slots = max_slot
                        .map(|max| vec![Vec::new(); max as usize + 1])
                        .unwrap_or_default();
                    for (slot, commands) in commands {
                        for command in commands {
                            hook::collect_indirect_resources(command, &mut ids);
                        }
                        if let Some(entry) = slots.get_mut(*slot as usize) {
                            *entry = commands.clone();
                        }
                    }
                    slots
                })
                .unwrap_or_default();
            indirect_commands.push((*buffer, slots));
        }
        let mut new_resources = Vec::new();
        let mut reused_resources = Vec::new();
        for id in ids {
            let (Some(kind), Some(pointer)) = (
                capturer.resource_kinds.get(&id).cloned(),
                capturer.resource_ptrs.get(&id).copied(),
            ) else {
                continue;
            };
            let already = capturer
                .frame_capture
                .as_ref()
                .is_some_and(|active| active.resource_ids.contains(&id));
            if already {
                continue;
            }
            metadata::refresh_shared_buffer_baseline(capturer, id, pointer);
            if let Some(baseline) = capturer.reusable_baseline(id) {
                reused_resources.push((id, kind, pointer, baseline));
            } else {
                new_resources.push((id, kind, pointer));
            }
        }
        plan = Some(CommitPlan {
            frame,
            device: capturer.device_ptr,
            commands,
            command_stacks,
            indirect_commands,
            new_resources,
            reused_resources,
        });
    });
    let mut start_snapshot: Option<snapshot::Snapshot> = None;
    let mut start_failed = false;
    if let Some(plan_ref) = plan.as_ref()
        && !plan_ref.new_resources.is_empty()
    {
        let queue = snapshot_queue();
        if queue.is_null() {
            state::fail_all(
                "Metal 4 capture could not create a legacy snapshot queue on this device",
            );
            start_failed = true;
        } else {
            match snapshot::snapshot(
                plan_ref.device as *mut AnyObject,
                queue,
                &plan_ref.new_resources,
            ) {
                Ok(snapshot) => start_snapshot = Some(snapshot),
                Err(message) => {
                    state::fail_all(&format!("Metal capture start snapshot failed: {message}"));
                    start_failed = true;
                }
            }
        }
    }
    let mut feedback_block: Option<CommitFeedbackBlock> = None;
    let mut feedback_state: Option<FeedbackState> = None;
    let mut created_options: Option<Retained<MTL4CommitOptions>> = None;
    if plan.is_some() {
        let options_object = match options {
            Some(pointer) if !pointer.is_null() => pointer,
            _ => {
                let created = MTL4CommitOptions::new();
                let pointer = Retained::as_ptr(&created) as *mut AnyObject;
                created_options = Some(created);
                options = Some(pointer);
                pointer
            }
        };
        let slot: FeedbackState = Arc::new((Mutex::new(None), Condvar::new()));
        let signal = Arc::clone(&slot);
        let block = RcBlock::new(
            move |feedback: NonNull<ProtocolObject<dyn MTL4CommitFeedback>>| {
                let feedback = unsafe { feedback.as_ref() };
                let outcome = match feedback.error() {
                    Some(error) => Err(error.localizedDescription().to_string()),
                    None => Ok((feedback.GPUStartTime(), feedback.GPUEndTime())),
                };
                let (lock, condition) = &*signal;
                let mut state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                *state = Some(outcome);
                condition.notify_all();
            },
        );
        let handler: objc2_metal::MTL4CommitFeedbackHandler = RcBlock::as_ptr(&block);
        let options_ref = unsafe { &*(options_object as *const MTL4CommitOptions) };
        unsafe { options_ref.addFeedbackHandler(handler) };
        feedback_block = Some(block);
        feedback_state = Some(slot);
    }
    call(this, buffers, count, options);
    let mut feedback_result: Option<Result<(f64, f64), String>> = None;
    if let Some(plan_ref) = plan.as_ref()
        && !start_failed
    {
        if let Err(message) = wait_queue_completion(this, plan_ref.device) {
            state::fail_all(&format!("Metal 4 capture wait failed: {message}"));
        }
        if let Some(slot) = feedback_state.as_ref() {
            let (lock, condition) = &**slot;
            let deadline = Instant::now() + Duration::from_secs(5);
            let mut state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            let mut remaining = deadline.saturating_duration_since(Instant::now());
            while state.is_none() && !remaining.is_zero() {
                let (guard, _) = condition
                    .wait_timeout(state, remaining)
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                state = guard;
                remaining = deadline.saturating_duration_since(Instant::now());
            }
            feedback_result = state.take();
        }
        let gpu_timing = match feedback_result {
            Some(Ok((start, end))) => super::hook::gpu_command_buffer_timing(start, end),
            Some(Err(message)) => {
                state::observe(|capturer| {
                    capturer.note_blocker(format!("Metal 4 commit feedback reported: {message}"));
                });
                None
            }
            None => None,
        };
        let snapshot = start_snapshot.take();
        let commands = plan_ref.commands.clone();
        let command_stacks = plan_ref.command_stacks.clone();
        let indirect_commands = plan_ref.indirect_commands.clone();
        let new_resources = plan_ref.new_resources.clone();
        let reused_resources = plan_ref.reused_resources.clone();
        let frame = plan_ref.frame;
        state::observe(|capturer| {
            let (blockers, contents) = match snapshot {
                Some(snapshot) => (snapshot.blockers, snapshot.contents),
                None => (Vec::new(), BTreeMap::new()),
            };
            for blocker in blockers {
                capturer.note_blocker(blocker);
            }
            let existing_frame = capturer.frame_capture.as_ref().map(|active| active.frame);
            if let Some(existing_frame) = existing_frame
                && existing_frame != frame
            {
                capturer.fail(format!(
                    "Metal capture mixed command buffers of frame {existing_frame} into frame {frame}"
                ));
                return;
            }
            let current_tables = capturer.function_table_states.clone();
            let mut changed_tables = Vec::new();
            let mut changed = Vec::new();
            let mut writes = BTreeSet::new();
            metadata::collect_command_writes(capturer, &contents, &commands, &mut writes);
            for resource in &writes {
                capturer.bump_content_generation(*resource);
            }
            let active = capturer.frame_capture.get_or_insert_with(|| FrameCapture {
                frame,
                ..FrameCapture::default()
            });
            let command_count = u32::try_from(commands.len()).unwrap_or(u32::MAX);
            if let Some((start_nanoseconds, end_nanoseconds)) = gpu_timing
                && command_count > 0
                && let Ok(first_event) =
                    u32::try_from(active.commands.len()).map(|count| count.saturating_add(1))
                && let Some(last_event) = first_event.checked_add(command_count.saturating_sub(1))
            {
                active.gpu_timings.push(md::GpuTiming {
                    first_event,
                    last_event,
                    start_nanoseconds,
                    end_nanoseconds,
                });
            }
            active.commands.extend(commands);
            active.command_stacks.extend(command_stacks);
            active.start_contents.extend(contents);
            active.writes.extend(writes);
            for entry in new_resources {
                active.resource_ids.insert(entry.0);
                active.resources.push(entry);
            }
            for (resource, kind, pointer, baseline) in reused_resources {
                active.resource_ids.insert(resource);
                active.resources.push((resource, kind, pointer));
                active.start_reused.insert(resource, baseline);
            }
            for (buffer, slots) in indirect_commands {
                if active
                    .indirect_commands
                    .get(&buffer)
                    .is_some_and(|existing| *existing != slots)
                {
                    changed.push(buffer);
                }
                active.indirect_commands.insert(buffer, slots);
            }
            for (table, table_state) in &current_tables {
                if active
                    .function_tables
                    .get(table)
                    .is_some_and(|existing| existing != table_state)
                {
                    changed_tables.push(*table);
                }
            }
            active.function_tables = current_tables;
            for buffer in changed {
                capturer.note_blocker(format!(
                    "Metal indirect command buffer {} changed between command buffers of frame {frame}; replay uses the last encoded contents",
                    buffer.raw()
                ));
            }
            for table in changed_tables {
                capturer.note_blocker(format!(
                    "Metal function table {} changed between command buffers of frame {frame}; replay uses the final table state",
                    table.raw()
                ));
            }
        });
    }
    state::observe(|capturer| {
        for pointer in &pointers {
            capturer.pending.remove(pointer);
        }
    });
    drop(feedback_block);
    drop(created_options);
}

fn snapshot_queue() -> *mut AnyObject {
    let mut queue = 0usize;
    state::observe(|capturer| {
        if capturer.snapshot_queue == 0 && capturer.device_ptr != 0 {
            let device = capturer.device_ptr as *mut AnyObject;
            let imp = hook::original_imp("newCommandQueue", device);
            let call: unsafe extern "C-unwind" fn(*mut AnyObject, Sel) -> *mut AnyObject =
                unsafe { std::mem::transmute(imp) };
            let created = unsafe { call(device, sel!(newCommandQueue)) };
            if !created.is_null() {
                hook::install_queue(created);
                metadata::retain(capturer, created);
                capturer.snapshot_queue = created as usize;
            }
        }
        queue = capturer.snapshot_queue;
    });
    queue as *mut AnyObject
}

fn wait_queue_completion(queue: *mut AnyObject, device: usize) -> Result<(), String> {
    if device == 0 {
        return Err("Metal 4 capture has no device pointer".to_owned());
    }
    let device_pointer = device as *mut AnyObject;
    let new_shared_event_imp = hook::original_imp("newSharedEvent", device_pointer);
    let new_shared_event: unsafe extern "C-unwind" fn(*mut AnyObject, Sel) -> *mut AnyObject =
        unsafe { std::mem::transmute(new_shared_event_imp) };
    let event_pointer = unsafe { new_shared_event(device_pointer, sel!(newSharedEvent)) };
    if event_pointer.is_null() {
        return Err("Metal 4 capture could not create a shared event".to_owned());
    }
    let event = unsafe {
        Retained::from_raw(event_pointer as *mut ProtocolObject<dyn MTLSharedEvent>)
            .ok_or_else(|| "Metal 4 capture could not create a shared event".to_owned())?
    };
    let signal_imp = hook::original_imp("signalEvent:value:", queue);
    let signal: unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject, u64) =
        unsafe { std::mem::transmute(signal_imp) };
    unsafe { signal(queue, sel!(signalEvent:value:), event_pointer, 1) };
    if !event.waitUntilSignaledValue_timeoutMS(1, 60_000) {
        return Err("Metal 4 queue completion timed out".to_owned());
    }
    Ok(())
}

fn record_mtl4_queue_event(event: *mut AnyObject, value: u64, signal: bool) {
    state::observe(|capturer| {
        let Some(event) = capturer.lookup(event as usize, ObjectKind::Event) else {
            capturer.note_blocker("Metal 4 queue event was not created through a captured call");
            return;
        };
        let stack = capturer.capture_stack();
        let command = if signal {
            md::Command::SignalEvent { event, value }
        } else {
            md::Command::WaitEvent { event, value }
        };
        capturer.queue_events.push((command, stack));
    });
}

unsafe extern "C-unwind" fn replacement_mtl4_queue_signal_event(
    this: *mut AnyObject,
    sel: Sel,
    event: *mut AnyObject,
    value: u64,
) {
    let call = orig!(
        "signalEvent:value:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject, u64)
    );
    unsafe { call(this, sel, event, value) };
    record_mtl4_queue_event(event, value, true);
}

unsafe extern "C-unwind" fn replacement_mtl4_queue_wait_event(
    this: *mut AnyObject,
    sel: Sel,
    event: *mut AnyObject,
    value: u64,
) {
    let call = orig!(
        "waitForEvent:value:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject, u64)
    );
    unsafe { call(this, sel, event, value) };
    record_mtl4_queue_event(event, value, false);
}

unsafe extern "C-unwind" fn replacement_mtl4_signal_drawable(
    this: *mut AnyObject,
    sel: Sel,
    drawable: *mut AnyObject,
) {
    let call = orig!(
        "signalDrawable:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject)
    );
    unsafe { call(this, sel, drawable) };
    let mut needs_finish = false;
    state::observe(|capturer| {
        if drawable.is_null() {
            return;
        }
        capturer.poll_trigger();
        let frame = capturer.frames_presented.saturating_add(1);
        if frame < capturer.first_frame || frame > capturer.last_frame {
            capturer.frames_presented = frame;
            capturer.queue_events.clear();
            return;
        }
        let drawable_object = unsafe { &*(drawable as *const ProtocolObject<dyn CAMetalDrawable>) };
        let texture = drawable_object.texture();
        let texture_pointer = metadata::raw_pointer(&*texture);
        let texture_id = metadata::register_texture(capturer, texture_pointer);
        if capturer
            .frame_capture
            .as_ref()
            .is_some_and(|active| active.frame != frame)
        {
            let found = capturer
                .frame_capture
                .as_ref()
                .map(|active| active.frame)
                .unwrap_or(frame);
            capturer.fail(format!(
                "Metal 4 capture expected frame {frame} but found frame {found}"
            ));
            return;
        }
        let active = capturer.frame_capture.get_or_insert_with(|| FrameCapture {
            frame,
            ..FrameCapture::default()
        });
        active.present_texture = Some(texture_id);
        active.writes.insert(texture_id);
        capturer.bump_content_generation(texture_id);
        needs_finish = true;
    });
    if !needs_finish {
        return;
    }
    let mut finish: Option<FinishFrame> = None;
    state::observe(|capturer| {
        if let Some(active) = capturer.frame_capture.as_ref()
            && active.present_texture.is_some()
        {
            finish = Some((active.frame, capturer.device_ptr, active.end_resources()));
        }
    });
    let Some((frame, device, resources)) = finish else {
        state::fail_all("Metal 4 capture lost the active frame before its end snapshot");
        return;
    };
    let queue = snapshot_queue();
    if queue.is_null() {
        state::fail_all("Metal 4 capture could not create a snapshot queue");
        return;
    }
    match snapshot::snapshot(device as *mut AnyObject, queue, &resources) {
        Ok(end_snapshot) => {
            state::observe(|capturer| {
                for blocker in &end_snapshot.blockers {
                    capturer.note_blocker(blocker.clone());
                }
                let Some(mut active) = capturer.frame_capture.take() else {
                    capturer.fail("Metal 4 capture lost the active frame while emitting it");
                    return;
                };
                let Some(present) = active.present_texture else {
                    capturer.fail("Metal 4 capture frame has no presented texture");
                    return;
                };
                let queued = std::mem::take(&mut capturer.queue_events);
                for (command, stack) in queued {
                    active.commands.push(command);
                    active.command_stacks.push(stack);
                }
                capturer.record(md::Record::FrameBegin(frame));
                let table_states: Vec<(ObjectId, md::FunctionTableState)> = capturer
                    .function_table_states
                    .iter()
                    .map(|(&table, state)| (table, state.clone()))
                    .collect();
                for (table, state) in table_states {
                    capturer.record(md::Record::FunctionTableState {
                        frame,
                        table,
                        state,
                    });
                }
                capturer.record(md::Record::Commands {
                    frame,
                    commands: std::mem::take(&mut active.commands),
                });
                for timing in std::mem::take(&mut active.gpu_timings) {
                    capturer.record(md::Record::GpuTiming { frame, timing });
                }
                if active.command_stacks.iter().any(|stack| *stack != 0) {
                    capturer.record(md::Record::EventStacks {
                        frame,
                        first: 1,
                        stacks: std::mem::take(&mut active.command_stacks),
                    });
                }
                for (buffer, slots) in std::mem::take(&mut active.indirect_commands) {
                    capturer.record(md::Record::IndirectCommands {
                        frame,
                        buffer,
                        slots,
                    });
                }
                capturer.record(md::Record::Present {
                    frame,
                    texture: present,
                });
                capturer.emit_frame_content(&mut active, frame, &end_snapshot.contents);
                capturer.record(md::Record::FrameEnd(frame));
                capturer.frames_presented = frame;
                if frame == capturer.last_frame {
                    let _ = capturer.flush();
                }
            });
        }
        Err(message) => {
            state::fail_all(&format!("Metal 4 capture end snapshot failed: {message}"));
        }
    }
}

fn install_mtl4_render_encoder(encoder: *mut AnyObject) {
    hook::install_debug_groups(encoder);
    install_mtl4_barrier_hooks(encoder);
    hook::install_render_attachment_hooks(encoder);
    let _ = hook::install_optional(
        encoder,
        "endEncoding",
        sel!(endEncoding),
        replacement_mtl4_end_encoding as *const () as usize,
    );
    let _ = hook::install_optional(
        encoder,
        "setRenderPipelineState:",
        sel!(setRenderPipelineState:),
        replacement_mtl4_set_render_pipeline as *const () as usize,
    );
    let _ = hook::install_optional(
        encoder,
        "setViewport:",
        sel!(setViewport:),
        replacement_mtl4_set_viewport as *const () as usize,
    );
    let _ = hook::install_optional(
        encoder,
        "setScissorRect:",
        sel!(setScissorRect:),
        replacement_mtl4_set_scissor as *const () as usize,
    );
    let _ = hook::install_optional(
        encoder,
        "setDepthStencilState:",
        sel!(setDepthStencilState:),
        replacement_mtl4_set_depth_stencil as *const () as usize,
    );
    let _ = hook::install_optional(
        encoder,
        "setBlendColorRed:green:blue:alpha:",
        sel!(setBlendColorRed:green:blue:alpha:),
        replacement_mtl4_set_blend_color as *const () as usize,
    );
    let _ = hook::install_optional(
        encoder,
        "setCullMode:",
        sel!(setCullMode:),
        replacement_mtl4_set_cull_mode as *const () as usize,
    );
    let _ = hook::install_optional(
        encoder,
        "setFrontFacingWinding:",
        sel!(setFrontFacingWinding:),
        replacement_mtl4_set_winding as *const () as usize,
    );
    let _ = hook::install_optional(
        encoder,
        "setTriangleFillMode:",
        sel!(setTriangleFillMode:),
        replacement_mtl4_set_fill_mode as *const () as usize,
    );
    let _ = hook::install_optional(
        encoder,
        "setDepthClipMode:",
        sel!(setDepthClipMode:),
        replacement_mtl4_set_depth_clip as *const () as usize,
    );
    let _ = hook::install_optional(
        encoder,
        "setDepthBias:slopeScale:clamp:",
        sel!(setDepthBias:slopeScale:clamp:),
        replacement_mtl4_set_depth_bias as *const () as usize,
    );
    let _ = hook::install_optional(
        encoder,
        "setStencilReferenceValue:",
        sel!(setStencilReferenceValue:),
        replacement_mtl4_set_stencil_reference as *const () as usize,
    );
    let _ = hook::install_optional(
        encoder,
        "setStencilFrontReferenceValue:backReferenceValue:",
        sel!(setStencilFrontReferenceValue:backReferenceValue:),
        replacement_mtl4_set_stencil_front_back as *const () as usize,
    );
    let _ = hook::install_optional(
        encoder,
        "setVisibilityResultMode:offset:",
        sel!(setVisibilityResultMode:offset:),
        replacement_mtl4_set_visibility as *const () as usize,
    );
    let _ = hook::install_optional(
        encoder,
        "setArgumentTable:atStages:",
        sel!(setArgumentTable:atStages:),
        replacement_mtl4_render_argument_table as *const () as usize,
    );
    let _ = hook::install_optional(
        encoder,
        "drawPrimitives:vertexStart:vertexCount:",
        sel!(drawPrimitives:vertexStart:vertexCount:),
        replacement_mtl4_draw as *const () as usize,
    );
    let _ = hook::install_optional(
        encoder,
        "drawPrimitives:vertexStart:vertexCount:instanceCount:",
        sel!(drawPrimitives:vertexStart:vertexCount:instanceCount:),
        replacement_mtl4_draw_instanced as *const () as usize,
    );
    let _ = hook::install_optional(
        encoder,
        "drawPrimitives:vertexStart:vertexCount:instanceCount:baseInstance:",
        sel!(drawPrimitives:vertexStart:vertexCount:instanceCount:baseInstance:),
        replacement_mtl4_draw_base as *const () as usize,
    );
    let _ = hook::install_optional(
        encoder,
        "drawIndexedPrimitives:indexCount:indexType:indexBuffer:indexBufferLength:",
        sel!(drawIndexedPrimitives:indexCount:indexType:indexBuffer:indexBufferLength:),
        replacement_mtl4_draw_indexed as *const () as usize,
    );
    let _ = hook::install_optional(
        encoder,
        "drawIndexedPrimitives:indexCount:indexType:indexBuffer:indexBufferLength:instanceCount:",
        sel!(drawIndexedPrimitives:indexCount:indexType:indexBuffer:indexBufferLength:instanceCount:),
        replacement_mtl4_draw_indexed_instanced as *const () as usize,
    );
    let _ = hook::install_optional(
        encoder,
        "drawIndexedPrimitives:indexCount:indexType:indexBuffer:indexBufferLength:instanceCount:baseVertex:baseInstance:",
        sel!(drawIndexedPrimitives:indexCount:indexType:indexBuffer:indexBufferLength:instanceCount:baseVertex:baseInstance:),
        replacement_mtl4_draw_indexed_base as *const () as usize,
    );
    let _ = hook::install_optional(
        encoder,
        "drawPrimitives:indirectBuffer:",
        sel!(drawPrimitives:indirectBuffer:),
        replacement_mtl4_draw_indirect as *const () as usize,
    );
    let _ = hook::install_optional(
        encoder,
        "drawIndexedPrimitives:indexType:indexBuffer:indexBufferLength:indirectBuffer:",
        sel!(drawIndexedPrimitives:indexType:indexBuffer:indexBufferLength:indirectBuffer:),
        replacement_mtl4_draw_indexed_indirect as *const () as usize,
    );
    let _ = hook::install_optional(
        encoder,
        "drawMeshThreadgroups:threadsPerObjectThreadgroup:threadsPerMeshThreadgroup:",
        sel!(drawMeshThreadgroups:threadsPerObjectThreadgroup:threadsPerMeshThreadgroup:),
        replacement_mtl4_draw_mesh_threadgroups as *const () as usize,
    );
    let _ = hook::install_optional(
        encoder,
        "drawMeshThreads:threadsPerObjectThreadgroup:threadsPerMeshThreadgroup:",
        sel!(drawMeshThreads:threadsPerObjectThreadgroup:threadsPerMeshThreadgroup:),
        replacement_mtl4_draw_mesh_threads as *const () as usize,
    );
    let _ = hook::install_optional(
        encoder,
        "drawMeshThreadgroupsWithIndirectBuffer:threadsPerObjectThreadgroup:threadsPerMeshThreadgroup:",
        sel!(drawMeshThreadgroupsWithIndirectBuffer:threadsPerObjectThreadgroup:threadsPerMeshThreadgroup:),
        replacement_mtl4_draw_mesh_indirect as *const () as usize,
    );
    let _ = hook::install_optional(
        encoder,
        "setObjectThreadgroupMemoryLength:atIndex:",
        sel!(setObjectThreadgroupMemoryLength:atIndex:),
        replacement_mtl4_object_threadgroup_memory as *const () as usize,
    );
    let _ = hook::install_optional(
        encoder,
        "dispatchThreadsPerTile:",
        sel!(dispatchThreadsPerTile:),
        replacement_mtl4_dispatch_tile as *const () as usize,
    );
    let _ = hook::install_optional(
        encoder,
        "executeCommandsInBuffer:withRange:",
        sel!(executeCommandsInBuffer:withRange:),
        replacement_mtl4_execute_range as *const () as usize,
    );
    let _ = hook::install_optional(
        encoder,
        "executeCommandsInBuffer:indirectBuffer:",
        sel!(executeCommandsInBuffer:indirectBuffer:),
        replacement_mtl4_execute_buffer as *const () as usize,
    );
}

fn install_mtl4_machine_learning_encoder(encoder: *mut AnyObject) {
    hook::install_debug_groups(encoder);
    install_mtl4_barrier_hooks(encoder);
    let _ = hook::install_optional(
        encoder,
        "endEncoding",
        sel!(endEncoding),
        replacement_mtl4_end_encoding as *const () as usize,
    );
    let _ = hook::install_optional(
        encoder,
        "setPipelineState:",
        sel!(setPipelineState:),
        replacement_mtl4_machine_learning_set_pipeline as *const () as usize,
    );
    let _ = hook::install_optional(
        encoder,
        "setArgumentTable:",
        sel!(setArgumentTable:),
        replacement_mtl4_machine_learning_argument_table as *const () as usize,
    );
    let _ = hook::install_optional(
        encoder,
        "dispatchNetworkWithIntermediatesHeap:",
        sel!(dispatchNetworkWithIntermediatesHeap:),
        replacement_mtl4_machine_learning_dispatch as *const () as usize,
    );
}

fn install_mtl4_compute_encoder(encoder: *mut AnyObject) {
    hook::install_debug_groups(encoder);
    install_mtl4_barrier_hooks(encoder);
    let _ = hook::install_optional(
        encoder,
        "endEncoding",
        sel!(endEncoding),
        replacement_mtl4_end_encoding as *const () as usize,
    );
    let _ = hook::install_optional(
        encoder,
        "setComputePipelineState:",
        sel!(setComputePipelineState:),
        replacement_mtl4_set_compute_pipeline as *const () as usize,
    );
    let _ = hook::install_optional(
        encoder,
        "setArgumentTable:",
        sel!(setArgumentTable:),
        replacement_mtl4_compute_argument_table as *const () as usize,
    );
    let _ = hook::install_optional(
        encoder,
        "copyFromTensor:sourceOrigin:sourceDimensions:toTensor:destinationOrigin:destinationDimensions:",
        sel!(copyFromTensor:sourceOrigin:sourceDimensions:toTensor:destinationOrigin:destinationDimensions:),
        replacement_mtl4_copy_tensor as *const () as usize,
    );
    let _ = hook::install_optional(
        encoder,
        "setThreadgroupMemoryLength:atIndex:",
        sel!(setThreadgroupMemoryLength:atIndex:),
        replacement_mtl4_threadgroup_memory as *const () as usize,
    );
    let _ = hook::install_optional(
        encoder,
        "dispatchThreadgroups:threadsPerThreadgroup:",
        sel!(dispatchThreadgroups:threadsPerThreadgroup:),
        replacement_mtl4_dispatch_threadgroups as *const () as usize,
    );
    let _ = hook::install_optional(
        encoder,
        "dispatchThreads:threadsPerThreadgroup:",
        sel!(dispatchThreads:threadsPerThreadgroup:),
        replacement_mtl4_dispatch_threads as *const () as usize,
    );
    let _ = hook::install_optional(
        encoder,
        "dispatchThreadgroupsWithIndirectBuffer:threadsPerThreadgroup:",
        sel!(dispatchThreadgroupsWithIndirectBuffer:threadsPerThreadgroup:),
        replacement_mtl4_dispatch_threadgroups_indirect as *const () as usize,
    );
    let _ = hook::install_optional(
        encoder,
        "dispatchThreadsWithIndirectBuffer:",
        sel!(dispatchThreadsWithIndirectBuffer:),
        replacement_mtl4_dispatch_threads_indirect as *const () as usize,
    );
    let _ = hook::install_optional(
        encoder,
        "copyFromBuffer:sourceOffset:toBuffer:destinationOffset:size:",
        sel!(copyFromBuffer:sourceOffset:toBuffer:destinationOffset:size:),
        replacement_mtl4_copy_buffer as *const () as usize,
    );
    let _ = hook::install_optional(
        encoder,
        "fillBuffer:range:value:",
        sel!(fillBuffer:range:value:),
        replacement_mtl4_fill_buffer as *const () as usize,
    );
    hook::install_blit_texture_hooks(encoder);
    let _ = hook::install_optional(
        encoder,
        "executeCommandsInBuffer:withRange:",
        sel!(executeCommandsInBuffer:withRange:),
        replacement_mtl4_execute_range as *const () as usize,
    );
    let _ = hook::install_optional(
        encoder,
        "executeCommandsInBuffer:indirectBuffer:",
        sel!(executeCommandsInBuffer:indirectBuffer:),
        replacement_mtl4_execute_buffer as *const () as usize,
    );
    let _ = hook::install_optional(
        encoder,
        "buildAccelerationStructure:descriptor:scratchBuffer:",
        sel!(buildAccelerationStructure:descriptor:scratchBuffer:),
        replacement_mtl4_build_acceleration as *const () as usize,
    );
    let _ = hook::install_optional(
        encoder,
        "refitAccelerationStructure:descriptor:destination:scratchBuffer:",
        sel!(refitAccelerationStructure:descriptor:destination:scratchBuffer:),
        replacement_mtl4_refit_acceleration as *const () as usize,
    );
    let _ = hook::install_optional(
        encoder,
        "refitAccelerationStructure:descriptor:destination:scratchBuffer:options:",
        sel!(refitAccelerationStructure:descriptor:destination:scratchBuffer:options:),
        replacement_mtl4_refit_acceleration_options as *const () as usize,
    );
    let _ = hook::install_optional(
        encoder,
        "copyAccelerationStructure:toAccelerationStructure:",
        sel!(copyAccelerationStructure:toAccelerationStructure:),
        replacement_mtl4_acceleration_copy as *const () as usize,
    );
    let _ = hook::install_optional(
        encoder,
        "writeCompactedAccelerationStructureSize:toBuffer:",
        sel!(writeCompactedAccelerationStructureSize:toBuffer:),
        replacement_mtl4_acceleration_size as *const () as usize,
    );
    let _ = hook::install_optional(
        encoder,
        "copyAndCompactAccelerationStructure:toAccelerationStructure:",
        sel!(copyAndCompactAccelerationStructure:toAccelerationStructure:),
        replacement_mtl4_acceleration_copy as *const () as usize,
    );
}

fn required_mtl4_buffer_range(
    capturer: &mut Capturer,
    range: MTL4BufferRange,
    label: &str,
) -> Option<(ObjectId, u64)> {
    match metadata::resolve_mtl4_buffer_range(capturer, range, label) {
        Ok(Some(slice)) => Some((slice.buffer, slice.offset)),
        Ok(None) => {
            capturer.note_blocker(format!("Metal 4 {label} address is null"));
            None
        }
        Err(()) => None,
    }
}

unsafe extern "C-unwind" fn replacement_mtl4_build_acceleration(
    this: *mut AnyObject,
    sel: Sel,
    acceleration_structure: *mut AnyObject,
    descriptor: *mut AnyObject,
    scratch_buffer: MTL4BufferRange,
) {
    let call = orig!(
        "buildAccelerationStructure:descriptor:scratchBuffer:",
        this,
        unsafe extern "C-unwind" fn(
            *mut AnyObject,
            Sel,
            *mut AnyObject,
            *mut AnyObject,
            MTL4BufferRange,
        )
    );
    unsafe {
        call(
            this,
            sel,
            acceleration_structure,
            descriptor,
            scratch_buffer,
        )
    };
    hook::with_encoder(this, |capturer, owner| {
        let Some(destination) = hook::resource_option(
            capturer,
            acceleration_structure,
            ObjectKind::AccelerationStructure,
            "acceleration structure",
        ) else {
            return;
        };
        let Some((scratch, scratch_offset)) =
            required_mtl4_buffer_range(capturer, scratch_buffer, "scratch buffer")
        else {
            return;
        };
        let Some(descriptor) =
            metadata::mtl4_acceleration_structure_descriptor(capturer, descriptor)
        else {
            return;
        };
        hook::push_encoder_command(
            capturer,
            owner,
            md::Command::BuildAccelerationStructure {
                destination,
                descriptor,
                scratch_buffer: scratch,
                scratch_offset,
            },
        );
    });
}

unsafe extern "C-unwind" fn replacement_mtl4_refit_acceleration(
    this: *mut AnyObject,
    sel: Sel,
    source: *mut AnyObject,
    descriptor: *mut AnyObject,
    destination: *mut AnyObject,
    scratch_buffer: MTL4BufferRange,
) {
    let call = orig!(
        "refitAccelerationStructure:descriptor:destination:scratchBuffer:",
        this,
        unsafe extern "C-unwind" fn(
            *mut AnyObject,
            Sel,
            *mut AnyObject,
            *mut AnyObject,
            *mut AnyObject,
            MTL4BufferRange,
        )
    );
    unsafe { call(this, sel, source, descriptor, destination, scratch_buffer) };
    record_mtl4_refit(this, source, descriptor, destination, scratch_buffer, None);
}

unsafe extern "C-unwind" fn replacement_mtl4_refit_acceleration_options(
    this: *mut AnyObject,
    sel: Sel,
    source: *mut AnyObject,
    descriptor: *mut AnyObject,
    destination: *mut AnyObject,
    scratch_buffer: MTL4BufferRange,
    options: usize,
) {
    let call = orig!(
        "refitAccelerationStructure:descriptor:destination:scratchBuffer:options:",
        this,
        unsafe extern "C-unwind" fn(
            *mut AnyObject,
            Sel,
            *mut AnyObject,
            *mut AnyObject,
            *mut AnyObject,
            MTL4BufferRange,
            usize,
        )
    );
    unsafe {
        call(
            this,
            sel,
            source,
            descriptor,
            destination,
            scratch_buffer,
            options,
        )
    };
    record_mtl4_refit(
        this,
        source,
        descriptor,
        destination,
        scratch_buffer,
        Some(options as u64),
    );
}

fn record_mtl4_refit(
    this: *mut AnyObject,
    source: *mut AnyObject,
    descriptor: *mut AnyObject,
    destination: *mut AnyObject,
    scratch_buffer: MTL4BufferRange,
    options: Option<u64>,
) {
    hook::with_encoder(this, |capturer, owner| {
        let Some(source) = hook::resource_option(
            capturer,
            source,
            ObjectKind::AccelerationStructure,
            "acceleration structure",
        ) else {
            return;
        };
        let destination = match hook::nullable_resource(
            capturer,
            destination,
            ObjectKind::AccelerationStructure,
            "acceleration structure",
        ) {
            Ok(destination) => destination,
            Err(()) => return,
        };
        let scratch =
            match metadata::resolve_mtl4_buffer_range(capturer, scratch_buffer, "scratch buffer") {
                Ok(scratch) => scratch,
                Err(()) => return,
            };
        let Some(descriptor) =
            metadata::mtl4_acceleration_structure_descriptor(capturer, descriptor)
        else {
            return;
        };
        hook::push_encoder_command(
            capturer,
            owner,
            md::Command::RefitAccelerationStructure {
                source,
                descriptor,
                destination,
                scratch_buffer: scratch.map(|slice| slice.buffer),
                scratch_offset: scratch.map_or(0, |slice| slice.offset),
                options,
            },
        );
    });
}

unsafe extern "C-unwind" fn replacement_mtl4_acceleration_copy(
    this: *mut AnyObject,
    sel: Sel,
    source: *mut AnyObject,
    destination: *mut AnyObject,
) {
    let compact = sel != sel!(copyAccelerationStructure:toAccelerationStructure:);
    if compact {
        let call = orig!(
            "copyAndCompactAccelerationStructure:toAccelerationStructure:",
            this,
            unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject, *mut AnyObject)
        );
        unsafe { call(this, sel, source, destination) };
    } else {
        let call = orig!(
            "copyAccelerationStructure:toAccelerationStructure:",
            this,
            unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject, *mut AnyObject)
        );
        unsafe { call(this, sel, source, destination) };
    }
    hook::with_encoder(this, |capturer, owner| {
        let Some(source) = hook::resource_option(
            capturer,
            source,
            ObjectKind::AccelerationStructure,
            "acceleration structure",
        ) else {
            return;
        };
        let Some(destination) = hook::resource_option(
            capturer,
            destination,
            ObjectKind::AccelerationStructure,
            "acceleration structure",
        ) else {
            return;
        };
        let command = if compact {
            md::Command::CopyAndCompactAccelerationStructure {
                source,
                destination,
            }
        } else {
            md::Command::CopyAccelerationStructure {
                source,
                destination,
            }
        };
        hook::push_encoder_command(capturer, owner, command);
    });
}

unsafe extern "C-unwind" fn replacement_mtl4_acceleration_size(
    this: *mut AnyObject,
    sel: Sel,
    acceleration_structure: *mut AnyObject,
    buffer: MTL4BufferRange,
) {
    let call = orig!(
        "writeCompactedAccelerationStructureSize:toBuffer:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject, MTL4BufferRange)
    );
    unsafe { call(this, sel, acceleration_structure, buffer) };
    hook::with_encoder(this, |capturer, owner| {
        let Some(acceleration_structure) = hook::resource_option(
            capturer,
            acceleration_structure,
            ObjectKind::AccelerationStructure,
            "acceleration structure",
        ) else {
            return;
        };
        let Some((buffer, offset)) =
            required_mtl4_buffer_range(capturer, buffer, "compacted size buffer")
        else {
            return;
        };
        hook::push_encoder_command(
            capturer,
            owner,
            md::Command::WriteCompactedAccelerationStructureSize {
                acceleration_structure,
                buffer,
                offset,
                size_data_type: None,
            },
        );
    });
}

unsafe extern "C-unwind" fn replacement_mtl4_set_render_pipeline(
    this: *mut AnyObject,
    sel: Sel,
    pipeline: *mut AnyObject,
) {
    let call = orig!(
        "setRenderPipelineState:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject)
    );
    unsafe { call(this, sel, pipeline) };
    hook::with_encoder(this, |capturer, owner| {
        let resource = hook::resource_option(
            capturer,
            pipeline,
            ObjectKind::RenderPipeline,
            "render pipeline state",
        );
        hook::push_encoder_command(
            capturer,
            owner,
            md::Command::SetRenderPipelineState(resource),
        );
    });
}

unsafe extern "C-unwind" fn replacement_mtl4_set_compute_pipeline(
    this: *mut AnyObject,
    sel: Sel,
    pipeline: *mut AnyObject,
) {
    let call = orig!(
        "setComputePipelineState:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject)
    );
    unsafe { call(this, sel, pipeline) };
    hook::with_encoder(this, |capturer, owner| {
        let resource = hook::resource_option(
            capturer,
            pipeline,
            ObjectKind::ComputePipeline,
            "compute pipeline state",
        );
        hook::push_encoder_command(
            capturer,
            owner,
            md::Command::SetComputePipelineState(resource),
        );
    });
}

unsafe extern "C-unwind" fn replacement_mtl4_set_viewport(
    this: *mut AnyObject,
    sel: Sel,
    viewport: MTLViewport,
) {
    let call = orig!(
        "setViewport:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, MTLViewport)
    );
    unsafe { call(this, sel, viewport) };
    hook::with_encoder(this, |capturer, owner| {
        hook::push_encoder_command(
            capturer,
            owner,
            md::Command::SetViewport(md::Viewport {
                origin_x: viewport.originX,
                origin_y: viewport.originY,
                width: viewport.width,
                height: viewport.height,
                znear: viewport.znear,
                zfar: viewport.zfar,
            }),
        );
    });
}

unsafe extern "C-unwind" fn replacement_mtl4_set_scissor(
    this: *mut AnyObject,
    sel: Sel,
    rect: MTLScissorRect,
) {
    let call = orig!(
        "setScissorRect:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, MTLScissorRect)
    );
    unsafe { call(this, sel, rect) };
    hook::with_encoder(this, |capturer, owner| {
        hook::push_encoder_command(
            capturer,
            owner,
            md::Command::SetScissorRect(md::ScissorRect {
                x: rect.x as u64,
                y: rect.y as u64,
                width: rect.width as u64,
                height: rect.height as u64,
            }),
        );
    });
}

unsafe extern "C-unwind" fn replacement_mtl4_set_depth_stencil(
    this: *mut AnyObject,
    sel: Sel,
    state: *mut AnyObject,
) {
    let call = orig!(
        "setDepthStencilState:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject)
    );
    unsafe { call(this, sel, state) };
    hook::with_encoder(this, |capturer, owner| {
        let id = hook::resource_option(
            capturer,
            state,
            ObjectKind::DepthStencilState,
            "depth stencil state",
        );
        hook::push_encoder_command(capturer, owner, md::Command::SetDepthStencilState(id));
    });
}

unsafe extern "C-unwind" fn replacement_mtl4_set_blend_color(
    this: *mut AnyObject,
    sel: Sel,
    red: f32,
    green: f32,
    blue: f32,
    alpha: f32,
) {
    let call = orig!(
        "setBlendColorRed:green:blue:alpha:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, f32, f32, f32, f32)
    );
    unsafe { call(this, sel, red, green, blue, alpha) };
    hook::with_encoder(this, |capturer, owner| {
        hook::push_encoder_command(
            capturer,
            owner,
            md::Command::SetBlendColor([red, green, blue, alpha]),
        );
    });
}

unsafe extern "C-unwind" fn replacement_mtl4_set_cull_mode(
    this: *mut AnyObject,
    sel: Sel,
    mode: usize,
) {
    let call = orig!(
        "setCullMode:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, usize)
    );
    unsafe { call(this, sel, mode) };
    hook::with_encoder(this, |capturer, owner| {
        hook::push_encoder_command(capturer, owner, md::Command::SetCullMode(mode as u32));
    });
}

unsafe extern "C-unwind" fn replacement_mtl4_set_winding(
    this: *mut AnyObject,
    sel: Sel,
    winding: usize,
) {
    let call = orig!(
        "setFrontFacingWinding:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, usize)
    );
    unsafe { call(this, sel, winding) };
    hook::with_encoder(this, |capturer, owner| {
        hook::push_encoder_command(
            capturer,
            owner,
            md::Command::SetFrontFacingWinding(winding as u32),
        );
    });
}

unsafe extern "C-unwind" fn replacement_mtl4_set_fill_mode(
    this: *mut AnyObject,
    sel: Sel,
    mode: usize,
) {
    let call = orig!(
        "setTriangleFillMode:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, usize)
    );
    unsafe { call(this, sel, mode) };
    hook::with_encoder(this, |capturer, owner| {
        hook::push_encoder_command(
            capturer,
            owner,
            md::Command::SetTriangleFillMode(mode as u32),
        );
    });
}

unsafe extern "C-unwind" fn replacement_mtl4_set_depth_clip(
    this: *mut AnyObject,
    sel: Sel,
    mode: usize,
) {
    let call = orig!(
        "setDepthClipMode:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, usize)
    );
    unsafe { call(this, sel, mode) };
    hook::with_encoder(this, |capturer, owner| {
        hook::push_encoder_command(capturer, owner, md::Command::SetDepthClipMode(mode as u32));
    });
}

unsafe extern "C-unwind" fn replacement_mtl4_set_depth_bias(
    this: *mut AnyObject,
    sel: Sel,
    depth_bias: f32,
    slope_scale: f32,
    clamp: f32,
) {
    let call = orig!(
        "setDepthBias:slopeScale:clamp:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, f32, f32, f32)
    );
    unsafe { call(this, sel, depth_bias, slope_scale, clamp) };
    hook::with_encoder(this, |capturer, owner| {
        hook::push_encoder_command(
            capturer,
            owner,
            md::Command::SetDepthBias {
                depth_bias,
                slope_scale,
                clamp,
            },
        );
    });
}

unsafe extern "C-unwind" fn replacement_mtl4_set_stencil_reference(
    this: *mut AnyObject,
    sel: Sel,
    value: u32,
) {
    let call = orig!(
        "setStencilReferenceValue:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, u32)
    );
    unsafe { call(this, sel, value) };
    hook::with_encoder(this, |capturer, owner| {
        hook::push_encoder_command(
            capturer,
            owner,
            md::Command::SetStencilReferenceValue(value),
        );
    });
}

unsafe extern "C-unwind" fn replacement_mtl4_set_stencil_front_back(
    this: *mut AnyObject,
    sel: Sel,
    front: u32,
    back: u32,
) {
    let call = orig!(
        "setStencilFrontReferenceValue:backReferenceValue:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, u32, u32)
    );
    unsafe { call(this, sel, front, back) };
    hook::with_encoder(this, |capturer, owner| {
        hook::push_encoder_command(
            capturer,
            owner,
            md::Command::SetStencilFrontBackReferenceValue { front, back },
        );
    });
}

unsafe extern "C-unwind" fn replacement_mtl4_set_visibility(
    this: *mut AnyObject,
    sel: Sel,
    mode: usize,
    offset: usize,
) {
    let call = orig!(
        "setVisibilityResultMode:offset:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, usize, usize)
    );
    unsafe { call(this, sel, mode, offset) };
    hook::with_encoder(this, |capturer, owner| {
        hook::push_encoder_command(
            capturer,
            owner,
            md::Command::SetVisibilityResultMode {
                mode: mode as u32,
                offset: offset as u64,
            },
        );
    });
}

unsafe extern "C-unwind" fn replacement_mtl4_render_argument_table(
    this: *mut AnyObject,
    sel: Sel,
    table: *mut AnyObject,
    stages: usize,
) {
    let call = orig!(
        "setArgumentTable:atStages:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject, usize)
    );
    unsafe { call(this, sel, table, stages) };
    hook::with_encoder(this, |capturer, owner| {
        let table_id = hook::resource_option(
            capturer,
            table,
            ObjectKind::ArgumentTable,
            "render argument table",
        );
        let Some(table_id) = table_id else {
            return;
        };
        if let Some(bindings) = capturer.mtl4_bindings.get_mut(&(this as usize)) {
            for (bit, slot) in bindings.render.iter_mut().enumerate() {
                if stages & (1 << bit) != 0 {
                    *slot = Some(table_id);
                }
            }
        }
        hook::push_encoder_command(
            capturer,
            owner,
            md::Command::SetRenderArgumentTable {
                stages: stages as u32,
                table: table_id,
            },
        );
    });
}

unsafe extern "C-unwind" fn replacement_mtl4_compute_argument_table(
    this: *mut AnyObject,
    sel: Sel,
    table: *mut AnyObject,
) {
    let call = orig!(
        "setArgumentTable:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject)
    );
    unsafe { call(this, sel, table) };
    hook::with_encoder(this, |capturer, owner| {
        let table_id = if table.is_null() {
            None
        } else {
            hook::resource_option(
                capturer,
                table,
                ObjectKind::ArgumentTable,
                "compute argument table",
            )
        };
        if let Some(bindings) = capturer.mtl4_bindings.get_mut(&(this as usize)) {
            bindings.compute = table_id;
        }
        hook::push_encoder_command(
            capturer,
            owner,
            md::Command::SetComputeArgumentTable(table_id),
        );
    });
}

unsafe extern "C-unwind" fn replacement_mtl4_machine_learning_argument_table(
    this: *mut AnyObject,
    sel: Sel,
    table: *mut AnyObject,
) {
    let call = orig!(
        "setArgumentTable:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject)
    );
    unsafe { call(this, sel, table) };
    hook::with_encoder(this, |capturer, owner| {
        let table_id = if table.is_null() {
            None
        } else {
            hook::resource_option(
                capturer,
                table,
                ObjectKind::ArgumentTable,
                "machine learning argument table",
            )
        };
        if let Some(bindings) = capturer.mtl4_bindings.get_mut(&(this as usize)) {
            bindings.machine_learning = table_id;
        }
        hook::push_encoder_command(
            capturer,
            owner,
            md::Command::SetMachineLearningArgumentTable(table_id),
        );
    });
}

unsafe extern "C-unwind" fn replacement_mtl4_machine_learning_set_pipeline(
    this: *mut AnyObject,
    sel: Sel,
    pipeline: *mut AnyObject,
) {
    let call = orig!(
        "setPipelineState:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject)
    );
    unsafe { call(this, sel, pipeline) };
    hook::with_encoder(this, |capturer, owner| {
        let resource = hook::resource_option(
            capturer,
            pipeline,
            ObjectKind::MachineLearningPipeline,
            "machine learning pipeline state",
        );
        hook::push_encoder_command(
            capturer,
            owner,
            md::Command::SetMachineLearningPipelineState(resource),
        );
    });
}

unsafe extern "C-unwind" fn replacement_mtl4_machine_learning_dispatch(
    this: *mut AnyObject,
    sel: Sel,
    heap: *mut AnyObject,
) {
    let call = orig!(
        "dispatchNetworkWithIntermediatesHeap:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject)
    );
    unsafe { call(this, sel, heap) };
    hook::with_encoder(this, |capturer, owner| {
        if heap.is_null() {
            capturer
                .note_blocker("Metal 4 machine learning dispatch has a null intermediates heap");
            return;
        }
        let Some(heap) = hook::resource_option(
            capturer,
            heap,
            ObjectKind::Heap,
            "machine learning intermediates heap",
        ) else {
            return;
        };
        flush_argument_tables(capturer, owner, this as usize);
        hook::push_encoder_command(
            capturer,
            owner,
            md::Command::DispatchNetwork {
                intermediates_heap: heap,
            },
        );
    });
}

fn tensor_extents(pointer: *mut AnyObject, label: &str) -> Option<Vec<u64>> {
    if pointer.is_null() {
        state::observe(|capturer| {
            capturer.note_blocker(format!("Metal 4 {label} tensor extents are null"));
        });
        return None;
    }
    let extents = unsafe { &*(pointer as *const MTLTensorExtents) };
    match metadata::tensor_extents_values(extents) {
        Ok(values) => Some(values),
        Err(message) => {
            state::observe(|capturer| {
                capturer.note_blocker(format!(
                    "Metal 4 {label} tensor extents are invalid: {message}"
                ));
            });
            None
        }
    }
}

unsafe extern "C-unwind" fn replacement_mtl4_copy_tensor(
    this: *mut AnyObject,
    sel: Sel,
    source_tensor: *mut AnyObject,
    source_origin: *mut AnyObject,
    source_dimensions: *mut AnyObject,
    destination_tensor: *mut AnyObject,
    destination_origin: *mut AnyObject,
    destination_dimensions: *mut AnyObject,
) {
    let call = orig!(
        "copyFromTensor:sourceOrigin:sourceDimensions:toTensor:destinationOrigin:destinationDimensions:",
        this,
        unsafe extern "C-unwind" fn(
            *mut AnyObject,
            Sel,
            *mut AnyObject,
            *mut AnyObject,
            *mut AnyObject,
            *mut AnyObject,
            *mut AnyObject,
            *mut AnyObject,
        )
    );
    unsafe {
        call(
            this,
            sel,
            source_tensor,
            source_origin,
            source_dimensions,
            destination_tensor,
            destination_origin,
            destination_dimensions,
        )
    };
    hook::with_encoder(this, |capturer, owner| {
        let Some(source) = hook::resource_option(
            capturer,
            source_tensor,
            ObjectKind::Tensor,
            "tensor copy source",
        ) else {
            return;
        };
        let Some(destination) = hook::resource_option(
            capturer,
            destination_tensor,
            ObjectKind::Tensor,
            "tensor copy destination",
        ) else {
            return;
        };
        let (Some(source_origin), Some(source_dimensions)) = (
            tensor_extents(source_origin, "tensor copy source origin"),
            tensor_extents(source_dimensions, "tensor copy source dimensions"),
        ) else {
            return;
        };
        let (Some(destination_origin), Some(destination_dimensions)) = (
            tensor_extents(destination_origin, "tensor copy destination origin"),
            tensor_extents(destination_dimensions, "tensor copy destination dimensions"),
        ) else {
            return;
        };
        hook::push_encoder_command(
            capturer,
            owner,
            md::Command::CopyTensor {
                source,
                source_origin,
                source_dimensions,
                destination,
                destination_origin,
                destination_dimensions,
            },
        );
    });
}

fn push_draw(this: *mut AnyObject, command: md::Command) {
    hook::with_encoder(this, |capturer, owner| {
        flush_argument_tables(capturer, owner, this as usize);
        hook::push_encoder_command(capturer, owner, command);
    });
}

unsafe extern "C-unwind" fn replacement_mtl4_draw(
    this: *mut AnyObject,
    sel: Sel,
    primitive_type: usize,
    vertex_start: usize,
    vertex_count: usize,
) {
    let call = orig!(
        "drawPrimitives:vertexStart:vertexCount:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, usize, usize, usize)
    );
    unsafe { call(this, sel, primitive_type, vertex_start, vertex_count) };
    push_draw(
        this,
        md::Command::DrawPrimitives(md::DrawArguments {
            primitive_type: primitive_type as u32,
            vertex_start: vertex_start as u32,
            vertex_count: vertex_count as u32,
            instance_count: 1,
            base_instance: 0,
        }),
    );
}

unsafe extern "C-unwind" fn replacement_mtl4_draw_instanced(
    this: *mut AnyObject,
    sel: Sel,
    primitive_type: usize,
    vertex_start: usize,
    vertex_count: usize,
    instance_count: usize,
) {
    let call = orig!(
        "drawPrimitives:vertexStart:vertexCount:instanceCount:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, usize, usize, usize, usize)
    );
    unsafe {
        call(
            this,
            sel,
            primitive_type,
            vertex_start,
            vertex_count,
            instance_count,
        )
    };
    push_draw(
        this,
        md::Command::DrawPrimitives(md::DrawArguments {
            primitive_type: primitive_type as u32,
            vertex_start: vertex_start as u32,
            vertex_count: vertex_count as u32,
            instance_count: instance_count as u32,
            base_instance: 0,
        }),
    );
}

unsafe extern "C-unwind" fn replacement_mtl4_draw_base(
    this: *mut AnyObject,
    sel: Sel,
    primitive_type: usize,
    vertex_start: usize,
    vertex_count: usize,
    instance_count: usize,
    base_instance: usize,
) {
    let call = orig!(
        "drawPrimitives:vertexStart:vertexCount:instanceCount:baseInstance:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, usize, usize, usize, usize, usize)
    );
    unsafe {
        call(
            this,
            sel,
            primitive_type,
            vertex_start,
            vertex_count,
            instance_count,
            base_instance,
        )
    };
    push_draw(
        this,
        md::Command::DrawPrimitives(md::DrawArguments {
            primitive_type: primitive_type as u32,
            vertex_start: vertex_start as u32,
            vertex_count: vertex_count as u32,
            instance_count: instance_count as u32,
            base_instance: base_instance as u32,
        }),
    );
}

fn draw_indexed_command(
    capturer: &mut Capturer,
    primitive_type: usize,
    index_count: usize,
    index_type: usize,
    index_buffer: u64,
    instance_count: usize,
    base_vertex: isize,
    base_instance: usize,
) -> md::Command {
    let (index_buffer, index_buffer_offset) = resolve_index_buffer(capturer, index_buffer);
    md::Command::DrawIndexedPrimitives(md::DrawIndexedArguments {
        primitive_type: primitive_type as u32,
        index_count: index_count as u32,
        index_type: index_type as u32,
        index_buffer,
        index_buffer_offset,
        instance_count: instance_count as u32,
        base_vertex: base_vertex as i32,
        base_instance: base_instance as u32,
    })
}

unsafe extern "C-unwind" fn replacement_mtl4_draw_indexed(
    this: *mut AnyObject,
    sel: Sel,
    primitive_type: usize,
    index_count: usize,
    index_type: usize,
    index_buffer: u64,
    index_buffer_length: usize,
) {
    let call = orig!(
        "drawIndexedPrimitives:indexCount:indexType:indexBuffer:indexBufferLength:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, usize, usize, usize, u64, usize)
    );
    unsafe {
        call(
            this,
            sel,
            primitive_type,
            index_count,
            index_type,
            index_buffer,
            index_buffer_length,
        )
    };
    hook::with_encoder(this, |capturer, owner| {
        let command = draw_indexed_command(
            capturer,
            primitive_type,
            index_count,
            index_type,
            index_buffer,
            1,
            0,
            0,
        );
        flush_argument_tables(capturer, owner, this as usize);
        hook::push_encoder_command(capturer, owner, command);
    });
}

unsafe extern "C-unwind" fn replacement_mtl4_draw_indexed_instanced(
    this: *mut AnyObject,
    sel: Sel,
    primitive_type: usize,
    index_count: usize,
    index_type: usize,
    index_buffer: u64,
    index_buffer_length: usize,
    instance_count: usize,
) {
    let call = orig!(
        "drawIndexedPrimitives:indexCount:indexType:indexBuffer:indexBufferLength:instanceCount:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, usize, usize, usize, u64, usize, usize)
    );
    unsafe {
        call(
            this,
            sel,
            primitive_type,
            index_count,
            index_type,
            index_buffer,
            index_buffer_length,
            instance_count,
        )
    };
    hook::with_encoder(this, |capturer, owner| {
        let command = draw_indexed_command(
            capturer,
            primitive_type,
            index_count,
            index_type,
            index_buffer,
            instance_count,
            0,
            0,
        );
        flush_argument_tables(capturer, owner, this as usize);
        hook::push_encoder_command(capturer, owner, command);
    });
}

unsafe extern "C-unwind" fn replacement_mtl4_draw_indexed_base(
    this: *mut AnyObject,
    sel: Sel,
    primitive_type: usize,
    index_count: usize,
    index_type: usize,
    index_buffer: u64,
    index_buffer_length: usize,
    instance_count: usize,
    base_vertex: isize,
    base_instance: usize,
) {
    let call = orig!(
        "drawIndexedPrimitives:indexCount:indexType:indexBuffer:indexBufferLength:instanceCount:baseVertex:baseInstance:",
        this,
        unsafe extern "C-unwind" fn(
            *mut AnyObject,
            Sel,
            usize,
            usize,
            usize,
            u64,
            usize,
            usize,
            isize,
            usize,
        )
    );
    unsafe {
        call(
            this,
            sel,
            primitive_type,
            index_count,
            index_type,
            index_buffer,
            index_buffer_length,
            instance_count,
            base_vertex,
            base_instance,
        )
    };
    hook::with_encoder(this, |capturer, owner| {
        let command = draw_indexed_command(
            capturer,
            primitive_type,
            index_count,
            index_type,
            index_buffer,
            instance_count,
            base_vertex,
            base_instance,
        );
        flush_argument_tables(capturer, owner, this as usize);
        hook::push_encoder_command(capturer, owner, command);
    });
}

unsafe extern "C-unwind" fn replacement_mtl4_draw_indirect(
    this: *mut AnyObject,
    sel: Sel,
    primitive_type: usize,
    indirect_buffer: u64,
) {
    let call = orig!(
        "drawPrimitives:indirectBuffer:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, usize, u64)
    );
    unsafe { call(this, sel, primitive_type, indirect_buffer) };
    hook::with_encoder(this, |capturer, owner| {
        let Some((indirect_buffer, indirect_buffer_offset)) =
            resolve_indirect_buffer(capturer, indirect_buffer, "indirect draw")
        else {
            return;
        };
        flush_argument_tables(capturer, owner, this as usize);
        hook::push_encoder_command(
            capturer,
            owner,
            md::Command::DrawPrimitivesIndirect {
                primitive_type: primitive_type as u32,
                indirect_buffer,
                indirect_buffer_offset,
            },
        );
    });
}

unsafe extern "C-unwind" fn replacement_mtl4_draw_indexed_indirect(
    this: *mut AnyObject,
    sel: Sel,
    primitive_type: usize,
    index_type: usize,
    index_buffer: u64,
    index_buffer_length: usize,
    indirect_buffer: u64,
) {
    let call = orig!(
        "drawIndexedPrimitives:indexType:indexBuffer:indexBufferLength:indirectBuffer:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, usize, usize, u64, usize, u64)
    );
    unsafe {
        call(
            this,
            sel,
            primitive_type,
            index_type,
            index_buffer,
            index_buffer_length,
            indirect_buffer,
        )
    };
    hook::with_encoder(this, |capturer, owner| {
        let (index_buffer, index_buffer_offset) = resolve_index_buffer(capturer, index_buffer);
        let Some((indirect_buffer, indirect_buffer_offset)) =
            resolve_indirect_buffer(capturer, indirect_buffer, "indirect indexed draw")
        else {
            return;
        };
        flush_argument_tables(capturer, owner, this as usize);
        hook::push_encoder_command(
            capturer,
            owner,
            md::Command::DrawIndexedPrimitivesIndirect {
                primitive_type: primitive_type as u32,
                index_type: index_type as u32,
                index_buffer,
                index_buffer_offset,
                indirect_buffer,
                indirect_buffer_offset,
            },
        );
    });
}

unsafe extern "C-unwind" fn replacement_mtl4_draw_mesh_threadgroups(
    this: *mut AnyObject,
    sel: Sel,
    threadgroups: MTLSize,
    threads_per_object: MTLSize,
    threads_per_mesh: MTLSize,
) {
    let call = orig!(
        "drawMeshThreadgroups:threadsPerObjectThreadgroup:threadsPerMeshThreadgroup:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, MTLSize, MTLSize, MTLSize)
    );
    unsafe {
        call(
            this,
            sel,
            threadgroups,
            threads_per_object,
            threads_per_mesh,
        )
    };
    push_draw(
        this,
        md::Command::DrawMeshThreadgroups {
            threadgroups: [
                threadgroups.width as u32,
                threadgroups.height as u32,
                threadgroups.depth as u32,
            ],
            threads_per_object: [
                threads_per_object.width as u32,
                threads_per_object.height as u32,
                threads_per_object.depth as u32,
            ],
            threads_per_mesh: [
                threads_per_mesh.width as u32,
                threads_per_mesh.height as u32,
                threads_per_mesh.depth as u32,
            ],
        },
    );
}

unsafe extern "C-unwind" fn replacement_mtl4_draw_mesh_threads(
    this: *mut AnyObject,
    sel: Sel,
    threads: MTLSize,
    threads_per_object: MTLSize,
    threads_per_mesh: MTLSize,
) {
    let call = orig!(
        "drawMeshThreads:threadsPerObjectThreadgroup:threadsPerMeshThreadgroup:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, MTLSize, MTLSize, MTLSize)
    );
    unsafe { call(this, sel, threads, threads_per_object, threads_per_mesh) };
    push_draw(
        this,
        md::Command::DrawMeshThreads {
            threads: [
                threads.width as u32,
                threads.height as u32,
                threads.depth as u32,
            ],
            threads_per_object: [
                threads_per_object.width as u32,
                threads_per_object.height as u32,
                threads_per_object.depth as u32,
            ],
            threads_per_mesh: [
                threads_per_mesh.width as u32,
                threads_per_mesh.height as u32,
                threads_per_mesh.depth as u32,
            ],
        },
    );
}

unsafe extern "C-unwind" fn replacement_mtl4_draw_mesh_indirect(
    this: *mut AnyObject,
    sel: Sel,
    indirect_buffer: u64,
    threads_per_object: MTLSize,
    threads_per_mesh: MTLSize,
) {
    let call = orig!(
        "drawMeshThreadgroupsWithIndirectBuffer:threadsPerObjectThreadgroup:threadsPerMeshThreadgroup:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, u64, MTLSize, MTLSize)
    );
    unsafe {
        call(
            this,
            sel,
            indirect_buffer,
            threads_per_object,
            threads_per_mesh,
        )
    };
    hook::with_encoder(this, |capturer, owner| {
        let Some((indirect_buffer, indirect_buffer_offset)) =
            resolve_indirect_buffer(capturer, indirect_buffer, "indirect mesh draw")
        else {
            return;
        };
        flush_argument_tables(capturer, owner, this as usize);
        hook::push_encoder_command(
            capturer,
            owner,
            md::Command::DrawMeshThreadgroupsIndirect {
                indirect_buffer,
                indirect_buffer_offset,
                threads_per_object: [
                    threads_per_object.width as u32,
                    threads_per_object.height as u32,
                    threads_per_object.depth as u32,
                ],
                threads_per_mesh: [
                    threads_per_mesh.width as u32,
                    threads_per_mesh.height as u32,
                    threads_per_mesh.depth as u32,
                ],
            },
        );
    });
}

unsafe extern "C-unwind" fn replacement_mtl4_object_threadgroup_memory(
    this: *mut AnyObject,
    sel: Sel,
    length: usize,
    index: usize,
) {
    let call = orig!(
        "setObjectThreadgroupMemoryLength:atIndex:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, usize, usize)
    );
    unsafe { call(this, sel, length, index) };
    hook::with_encoder(this, |capturer, owner| {
        hook::push_encoder_command(
            capturer,
            owner,
            md::Command::SetObjectThreadgroupMemoryLength {
                length: length as u64,
                index: index as u32,
            },
        );
    });
}

unsafe extern "C-unwind" fn replacement_mtl4_dispatch_tile(
    this: *mut AnyObject,
    sel: Sel,
    threads_per_tile: MTLSize,
) {
    let call = orig!(
        "dispatchThreadsPerTile:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, MTLSize)
    );
    unsafe { call(this, sel, threads_per_tile) };
    push_draw(
        this,
        md::Command::DispatchThreadsPerTile {
            threads_per_tile: [
                threads_per_tile.width as u32,
                threads_per_tile.height as u32,
                threads_per_tile.depth as u32,
            ],
        },
    );
}

unsafe extern "C-unwind" fn replacement_mtl4_threadgroup_memory(
    this: *mut AnyObject,
    sel: Sel,
    length: usize,
    index: usize,
) {
    let call = orig!(
        "setThreadgroupMemoryLength:atIndex:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, usize, usize)
    );
    unsafe { call(this, sel, length, index) };
    hook::with_encoder(this, |capturer, owner| {
        hook::push_encoder_command(
            capturer,
            owner,
            md::Command::SetThreadgroupMemoryLength {
                length: length as u64,
                index: index as u32,
            },
        );
    });
}

unsafe extern "C-unwind" fn replacement_mtl4_dispatch_threadgroups(
    this: *mut AnyObject,
    sel: Sel,
    groups: MTLSize,
    threads: MTLSize,
) {
    let call = orig!(
        "dispatchThreadgroups:threadsPerThreadgroup:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, MTLSize, MTLSize)
    );
    unsafe { call(this, sel, groups, threads) };
    push_draw(
        this,
        md::Command::DispatchThreadgroups {
            groups: [
                groups.width as u32,
                groups.height as u32,
                groups.depth as u32,
            ],
            threads_per_threadgroup: [
                threads.width as u32,
                threads.height as u32,
                threads.depth as u32,
            ],
        },
    );
}

unsafe extern "C-unwind" fn replacement_mtl4_dispatch_threads(
    this: *mut AnyObject,
    sel: Sel,
    threads: MTLSize,
    threads_per_threadgroup: MTLSize,
) {
    let call = orig!(
        "dispatchThreads:threadsPerThreadgroup:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, MTLSize, MTLSize)
    );
    unsafe { call(this, sel, threads, threads_per_threadgroup) };
    push_draw(
        this,
        md::Command::DispatchThreads {
            threads: [
                threads.width as u32,
                threads.height as u32,
                threads.depth as u32,
            ],
            threads_per_threadgroup: [
                threads_per_threadgroup.width as u32,
                threads_per_threadgroup.height as u32,
                threads_per_threadgroup.depth as u32,
            ],
        },
    );
}

unsafe extern "C-unwind" fn replacement_mtl4_dispatch_threadgroups_indirect(
    this: *mut AnyObject,
    sel: Sel,
    indirect_buffer: u64,
    threads: MTLSize,
) {
    let call = orig!(
        "dispatchThreadgroupsWithIndirectBuffer:threadsPerThreadgroup:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, u64, MTLSize)
    );
    unsafe { call(this, sel, indirect_buffer, threads) };
    hook::with_encoder(this, |capturer, owner| {
        let Some((indirect_buffer, indirect_buffer_offset)) =
            resolve_indirect_buffer(capturer, indirect_buffer, "indirect dispatch")
        else {
            return;
        };
        flush_argument_tables(capturer, owner, this as usize);
        hook::push_encoder_command(
            capturer,
            owner,
            md::Command::DispatchThreadgroupsIndirect {
                indirect_buffer,
                indirect_buffer_offset,
                threads_per_threadgroup: [
                    threads.width as u32,
                    threads.height as u32,
                    threads.depth as u32,
                ],
            },
        );
    });
}

unsafe extern "C-unwind" fn replacement_mtl4_dispatch_threads_indirect(
    this: *mut AnyObject,
    sel: Sel,
    indirect_buffer: u64,
) {
    let call = orig!(
        "dispatchThreadsWithIndirectBuffer:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, u64)
    );
    unsafe { call(this, sel, indirect_buffer) };
    hook::with_encoder(this, |capturer, owner| {
        let Some((indirect_buffer, indirect_buffer_offset)) =
            resolve_indirect_buffer(capturer, indirect_buffer, "indirect dispatch")
        else {
            return;
        };
        flush_argument_tables(capturer, owner, this as usize);
        hook::push_encoder_command(
            capturer,
            owner,
            md::Command::DispatchThreadsIndirect {
                indirect_buffer,
                indirect_buffer_offset,
            },
        );
    });
}

unsafe extern "C-unwind" fn replacement_mtl4_copy_buffer(
    this: *mut AnyObject,
    sel: Sel,
    source: *mut AnyObject,
    source_offset: usize,
    destination: *mut AnyObject,
    destination_offset: usize,
    size: usize,
) {
    let call = orig!(
        "copyFromBuffer:sourceOffset:toBuffer:destinationOffset:size:",
        this,
        unsafe extern "C-unwind" fn(
            *mut AnyObject,
            Sel,
            *mut AnyObject,
            usize,
            *mut AnyObject,
            usize,
            usize,
        )
    );
    unsafe {
        call(
            this,
            sel,
            source,
            source_offset,
            destination,
            destination_offset,
            size,
        )
    };
    hook::with_encoder(this, |capturer, owner| {
        let source_id =
            hook::resource_option(capturer, source, ObjectKind::Buffer, "copy source buffer");
        let destination_id = hook::resource_option(
            capturer,
            destination,
            ObjectKind::Buffer,
            "copy destination buffer",
        );
        if let (Some(source), Some(destination)) = (source_id, destination_id) {
            hook::push_encoder_command(
                capturer,
                owner,
                md::Command::CopyBufferToBuffer {
                    source,
                    source_offset: source_offset as u64,
                    destination,
                    destination_offset: destination_offset as u64,
                    size: size as u64,
                },
            );
        }
    });
}

unsafe extern "C-unwind" fn replacement_mtl4_fill_buffer(
    this: *mut AnyObject,
    sel: Sel,
    buffer: *mut AnyObject,
    range: NSRange,
    value: u8,
) {
    let call = orig!(
        "fillBuffer:range:value:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject, NSRange, u8)
    );
    unsafe { call(this, sel, buffer, range, value) };
    hook::with_encoder(this, |capturer, owner| {
        if let Some(buffer_id) =
            hook::resource_option(capturer, buffer, ObjectKind::Buffer, "fill buffer")
        {
            hook::push_encoder_command(
                capturer,
                owner,
                md::Command::FillBuffer {
                    buffer: buffer_id,
                    location: range.location as u64,
                    length: range.length as u64,
                    value,
                },
            );
        }
    });
}

unsafe extern "C-unwind" fn replacement_mtl4_execute_range(
    this: *mut AnyObject,
    sel: Sel,
    buffer: *mut AnyObject,
    range: NSRange,
) {
    let call = orig!(
        "executeCommandsInBuffer:withRange:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject, NSRange)
    );
    unsafe { call(this, sel, buffer, range) };
    hook::with_encoder(this, |capturer, owner| {
        let buffer_id = hook::resource_option(
            capturer,
            buffer,
            ObjectKind::IndirectCommandBuffer,
            "indirect command buffer",
        );
        if let Some(buffer) = buffer_id {
            flush_argument_tables(capturer, owner, this as usize);
            hook::push_encoder_command(
                capturer,
                owner,
                md::Command::ExecuteIndirect {
                    buffer,
                    range: md::IndirectRange::Range {
                        location: u32::try_from(range.location).unwrap_or(u32::MAX),
                        length: u32::try_from(range.length).unwrap_or(u32::MAX),
                    },
                },
            );
        }
    });
}

unsafe extern "C-unwind" fn replacement_mtl4_execute_buffer(
    this: *mut AnyObject,
    sel: Sel,
    buffer: *mut AnyObject,
    range_buffer: u64,
) {
    let call = orig!(
        "executeCommandsInBuffer:indirectBuffer:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject, u64)
    );
    unsafe { call(this, sel, buffer, range_buffer) };
    hook::with_encoder(this, |capturer, owner| {
        let buffer_id = hook::resource_option(
            capturer,
            buffer,
            ObjectKind::IndirectCommandBuffer,
            "indirect command buffer",
        );
        let Some(buffer) = buffer_id else {
            return;
        };
        let Some((range_buffer, offset)) =
            resolve_indirect_buffer(capturer, range_buffer, "indirect command range")
        else {
            return;
        };
        flush_argument_tables(capturer, owner, this as usize);
        hook::push_encoder_command(
            capturer,
            owner,
            md::Command::ExecuteIndirect {
                buffer,
                range: md::IndirectRange::Buffer {
                    buffer: range_buffer,
                    offset,
                },
            },
        );
    });
}
