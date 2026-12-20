use std::collections::{BTreeMap, BTreeSet};
use std::ffi::c_void;
use std::sync::{Mutex, OnceLock};

use block2::{DynBlock, RcBlock};
use lampas_model::metal as md;
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, Imp, ProtocolObject, Sel};
use objc2::sel;
use objc2_foundation::{NSError, NSRange, NSURL};
use objc2_metal::{
    MTLCommandBuffer, MTLCommandBufferStatus, MTLLibrary, MTLRegion, MTLScissorRect,
    MTLStorageMode, MTLTextureDescriptor, MTLViewport,
};
use objc2_quartz_core::CAMetalDrawable;

use super::metadata;
use super::snapshot;
use super::state::{self, Capturer, IndirectTarget, ObjectKind, Pending};

struct Originals {
    by_class: BTreeMap<(usize, &'static str), usize>,
    by_name: BTreeMap<&'static str, usize>,
}

static ORIGINALS: OnceLock<Mutex<Originals>> = OnceLock::new();

fn originals() -> &'static Mutex<Originals> {
    ORIGINALS.get_or_init(|| {
        Mutex::new(Originals {
            by_class: BTreeMap::new(),
            by_name: BTreeMap::new(),
        })
    })
}

fn object_class(pointer: *mut AnyObject) -> usize {
    let object = unsafe { &*(pointer as *const AnyObject) };
    object.class() as *const AnyClass as usize
}

pub(super) fn original_imp(name: &'static str, this: *mut AnyObject) -> usize {
    let class = object_class(this);
    let originals = originals()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let imp = originals
        .by_class
        .get(&(class, name))
        .or_else(|| originals.by_name.get(name))
        .copied()
        .unwrap_or(0);
    if imp == 0 {
        unsafe { libc::abort() };
    }
    imp
}

macro_rules! original {
    ($name:literal, $this:expr, $ty:ty) => {{
        let imp = original_imp($name, $this);
        let call: $ty = unsafe { std::mem::transmute(imp) };
        call
    }};
}

fn note_missing_hook(selector: &'static str) {
    state::observe(|capturer| {
        capturer.note_blocker(format!(
            "Metal runtime object lacks selector {selector}, so capture cannot stay faithful"
        ));
    });
}

pub(super) fn install_optional(
    pointer: *mut AnyObject,
    selector: &'static str,
    sel: Sel,
    replacement: usize,
) -> bool {
    if pointer.is_null() {
        return false;
    }
    let class_pointer = object_class(pointer);
    let class = unsafe { &*(class_pointer as *const AnyClass) };
    if class.instance_method(sel).is_none() {
        return false;
    }
    install(pointer, selector, sel, replacement)
}

pub(super) fn install_class_method(
    class_name: &'static std::ffi::CStr,
    selector: &'static str,
    sel: Sel,
    replacement: usize,
) -> bool {
    let Some(class) = AnyClass::get(class_name) else {
        return false;
    };
    let Some(method) = class.instance_method(sel) else {
        return false;
    };
    let current = method.implementation() as usize;
    if current == replacement {
        return true;
    }
    let mut originals = originals()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    originals.by_name.entry(selector).or_insert(current);
    drop(originals);
    unsafe {
        method.set_implementation(std::mem::transmute::<usize, Imp>(replacement));
    }
    true
}

pub(super) fn install(
    pointer: *mut AnyObject,
    selector: &'static str,
    sel: Sel,
    replacement: usize,
) -> bool {
    if pointer.is_null() {
        return false;
    }
    let class_pointer = object_class(pointer);
    let class = unsafe { &*(class_pointer as *const AnyClass) };
    let Some(method) = class.instance_method(sel) else {
        note_missing_hook(selector);
        return false;
    };
    let current = method.implementation() as usize;
    if current == replacement {
        return true;
    }
    let mut originals = originals()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    originals
        .by_class
        .entry((class_pointer, selector))
        .or_insert(current);
    originals.by_name.entry(selector).or_insert(current);
    drop(originals);
    unsafe {
        method.set_implementation(std::mem::transmute::<usize, Imp>(replacement));
    }
    true
}

fn install_device(device: *mut AnyObject) {
    let _ = install(
        device,
        "newCommandQueue",
        sel!(newCommandQueue),
        replacement_new_command_queue as *const () as usize,
    );
    let _ = install(
        device,
        "newCommandQueueWithMaxCommandBufferCount:",
        sel!(newCommandQueueWithMaxCommandBufferCount:),
        replacement_new_command_queue_count as *const () as usize,
    );
    let _ = install(
        device,
        "newBufferWithLength:options:",
        sel!(newBufferWithLength:options:),
        replacement_new_buffer as *const () as usize,
    );
    let _ = install(
        device,
        "newBufferWithBytes:length:options:",
        sel!(newBufferWithBytes:length:options:),
        replacement_new_buffer_bytes as *const () as usize,
    );
    let _ = install(
        device,
        "newTextureWithDescriptor:",
        sel!(newTextureWithDescriptor:),
        replacement_new_texture as *const () as usize,
    );
    let _ = install(
        device,
        "newIndirectCommandBufferWithDescriptor:maxCommandCount:options:",
        sel!(newIndirectCommandBufferWithDescriptor:maxCommandCount:options:),
        replacement_new_indirect_command_buffer as *const () as usize,
    );
    let _ = install(
        device,
        "newLibraryWithSource:options:error:",
        sel!(newLibraryWithSource:options:error:),
        replacement_new_library_source as *const () as usize,
    );
    let _ = install_optional(
        device,
        "newLibraryWithSource:options:completionHandler:",
        sel!(newLibraryWithSource:options:completionHandler:),
        replacement_new_library_source_async as *const () as usize,
    );
    let _ = install(
        device,
        "newLibraryWithURL:error:",
        sel!(newLibraryWithURL:error:),
        replacement_new_library_url as *const () as usize,
    );
    let _ = install_optional(
        device,
        "newDynamicLibrary:error:",
        sel!(newDynamicLibrary:error:),
        replacement_new_dynamic_library as *const () as usize,
    );
    let _ = install_optional(
        device,
        "newDynamicLibraryWithURL:error:",
        sel!(newDynamicLibraryWithURL:error:),
        replacement_new_dynamic_library_url as *const () as usize,
    );
    let _ = install(
        device,
        "newDefaultLibrary",
        sel!(newDefaultLibrary),
        replacement_new_default_library as *const () as usize,
    );
    let _ = install(
        device,
        "newDefaultLibraryWithBundle:error:",
        sel!(newDefaultLibraryWithBundle:error:),
        replacement_new_default_library_bundle as *const () as usize,
    );
    let _ = install(
        device,
        "newRenderPipelineStateWithDescriptor:error:",
        sel!(newRenderPipelineStateWithDescriptor:error:),
        replacement_new_render_pipeline as *const () as usize,
    );
    let _ = install_optional(
        device,
        "newRenderPipelineStateWithDescriptor:options:reflection:error:",
        sel!(newRenderPipelineStateWithDescriptor:options:reflection:error:),
        replacement_new_render_pipeline_reflection as *const () as usize,
    );
    let _ = install_optional(
        device,
        "newRenderPipelineStateWithMeshDescriptor:options:reflection:error:",
        sel!(newRenderPipelineStateWithMeshDescriptor:options:reflection:error:),
        replacement_new_mesh_render_pipeline as *const () as usize,
    );
    let _ = install_optional(
        device,
        "newRenderPipelineStateWithTileDescriptor:options:reflection:error:",
        sel!(newRenderPipelineStateWithTileDescriptor:options:reflection:error:),
        replacement_new_tile_render_pipeline as *const () as usize,
    );
    let _ = install(
        device,
        "newComputePipelineStateWithFunction:error:",
        sel!(newComputePipelineStateWithFunction:error:),
        replacement_new_compute_pipeline as *const () as usize,
    );
    let _ = install_optional(
        device,
        "newComputePipelineStateWithFunction:options:reflection:error:",
        sel!(newComputePipelineStateWithFunction:options:reflection:error:),
        replacement_new_compute_pipeline_reflection as *const () as usize,
    );
    let _ = install_optional(
        device,
        "newComputePipelineStateWithDescriptor:options:reflection:error:",
        sel!(newComputePipelineStateWithDescriptor:options:reflection:error:),
        replacement_new_compute_pipeline_descriptor as *const () as usize,
    );
    let _ = install(
        device,
        "newDepthStencilStateWithDescriptor:",
        sel!(newDepthStencilStateWithDescriptor:),
        replacement_new_depth_stencil as *const () as usize,
    );
    let _ = install(
        device,
        "newSamplerStateWithDescriptor:",
        sel!(newSamplerStateWithDescriptor:),
        replacement_new_sampler as *const () as usize,
    );
    let _ = install_optional(
        device,
        "newAccelerationStructureWithSize:",
        sel!(newAccelerationStructureWithSize:),
        replacement_new_acceleration_structure_size as *const () as usize,
    );
    let _ = install_optional(
        device,
        "newAccelerationStructureWithDescriptor:",
        sel!(newAccelerationStructureWithDescriptor:),
        replacement_new_acceleration_structure_descriptor as *const () as usize,
    );
    let _ = install_optional(
        device,
        "functionHandleWithFunction:",
        sel!(functionHandleWithFunction:),
        replacement_device_function_handle as *const () as usize,
    );
    let _ = install_optional(
        device,
        "functionHandleWithBinaryFunction:",
        sel!(functionHandleWithBinaryFunction:),
        replacement_device_binary_function_handle as *const () as usize,
    );
    let _ = install_optional(
        device,
        "newFence",
        sel!(newFence),
        replacement_new_fence as *const () as usize,
    );
    let _ = install_optional(
        device,
        "newEvent",
        sel!(newEvent),
        replacement_new_event as *const () as usize,
    );
    let _ = install_optional(
        device,
        "newSharedEvent",
        sel!(newSharedEvent),
        replacement_new_shared_event as *const () as usize,
    );
    let _ = install_optional(
        device,
        "newSharedEventWithHandle:",
        sel!(newSharedEventWithHandle:),
        replacement_new_shared_event_handle as *const () as usize,
    );
    super::tensor::install_device(device);
    super::mtl4::install_device(device);
}

pub(super) fn install_label(pointer: *mut AnyObject) {
    let _ = install(
        pointer,
        "setLabel:",
        sel!(setLabel:),
        replacement_set_label as *const () as usize,
    );
}

pub(super) fn install_buffer_write_hooks(pointer: *mut AnyObject) {
    let _ = install_optional(
        pointer,
        "didModifyRange:",
        sel!(didModifyRange:),
        replacement_buffer_did_modify_range as *const () as usize,
    );
}

pub(super) fn install_texture_write_hooks(pointer: *mut AnyObject) {
    let _ = install_optional(
        pointer,
        "replaceRegion:mipmapLevel:withBytes:bytesPerRow:",
        sel!(replaceRegion:mipmapLevel:withBytes:bytesPerRow:),
        replacement_texture_replace_region as *const () as usize,
    );
    let _ = install_optional(
        pointer,
        "replaceRegion:mipmapLevel:slice:withBytes:bytesPerRow:bytesPerImage:",
        sel!(replaceRegion:mipmapLevel:slice:withBytes:bytesPerRow:bytesPerImage:),
        replacement_texture_replace_region_slice as *const () as usize,
    );
}

fn mark_cpu_content_write(resource: *mut AnyObject) {
    state::observe(|capturer| {
        let pointer = resource as usize;
        let Some((id, kind)) = capturer.objects.get(&pointer).copied() else {
            return;
        };
        if matches!(kind, ObjectKind::Buffer | ObjectKind::Texture) {
            capturer.bump_content_generation(id);
        }
    });
}

unsafe extern "C-unwind" fn replacement_buffer_did_modify_range(
    this: *mut AnyObject,
    sel: Sel,
    range: NSRange,
) {
    let call = original!(
        "didModifyRange:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, NSRange)
    );
    unsafe { call(this, sel, range) };
    mark_cpu_content_write(this);
}

unsafe extern "C-unwind" fn replacement_texture_replace_region(
    this: *mut AnyObject,
    sel: Sel,
    region: MTLRegion,
    mipmap_level: usize,
    bytes: *const c_void,
    bytes_per_row: usize,
) {
    let call = original!(
        "replaceRegion:mipmapLevel:withBytes:bytesPerRow:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, MTLRegion, usize, *const c_void, usize)
    );
    unsafe { call(this, sel, region, mipmap_level, bytes, bytes_per_row) };
    mark_cpu_content_write(this);
}

unsafe extern "C-unwind" fn replacement_texture_replace_region_slice(
    this: *mut AnyObject,
    sel: Sel,
    region: MTLRegion,
    mipmap_level: usize,
    slice: usize,
    bytes: *const c_void,
    bytes_per_row: usize,
    bytes_per_image: usize,
) {
    let call = original!(
        "replaceRegion:mipmapLevel:slice:withBytes:bytesPerRow:bytesPerImage:",
        this,
        unsafe extern "C-unwind" fn(
            *mut AnyObject,
            Sel,
            MTLRegion,
            usize,
            usize,
            *const c_void,
            usize,
            usize,
        )
    );
    unsafe {
        call(
            this,
            sel,
            region,
            mipmap_level,
            slice,
            bytes,
            bytes_per_row,
            bytes_per_image,
        )
    };
    mark_cpu_content_write(this);
}

unsafe extern "C-unwind" fn replacement_set_label(
    this: *mut AnyObject,
    sel: Sel,
    label: *mut AnyObject,
) {
    let call = original!(
        "setLabel:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject)
    );
    unsafe { call(this, sel, label) };
    let text = if label.is_null() {
        String::new()
    } else {
        unsafe { metadata::nsstring(label) }.to_string()
    };
    state::observe(|capturer| {
        let pointer = this as usize;
        let Some((id, kind)) = capturer.objects.get(&pointer).copied() else {
            return;
        };
        if matches!(
            kind,
            ObjectKind::Buffer
                | ObjectKind::Texture
                | ObjectKind::IndirectCommandBuffer
                | ObjectKind::AccelerationStructure
                | ObjectKind::VisibleFunctionTable
                | ObjectKind::IntersectionFunctionTable
                | ObjectKind::TextureViewPool
                | ObjectKind::ResidencySet
                | ObjectKind::Fence
                | ObjectKind::Event
        ) {
            capturer.record(md::Record::ObjectNamed { id, name: text });
        }
    });
}

unsafe extern "C-unwind" fn replacement_new_fence(
    this: *mut AnyObject,
    sel: Sel,
) -> *mut AnyObject {
    let call = original!(
        "newFence",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel) -> *mut AnyObject
    );
    let result = unsafe { call(this, sel) };
    if !result.is_null() {
        state::observe(|capturer| {
            metadata::register_fence(capturer, result);
        });
    }
    result
}

unsafe extern "C-unwind" fn replacement_new_event(
    this: *mut AnyObject,
    sel: Sel,
) -> *mut AnyObject {
    let call = original!(
        "newEvent",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel) -> *mut AnyObject
    );
    let result = unsafe { call(this, sel) };
    if !result.is_null() {
        state::observe(|capturer| {
            metadata::register_event(capturer, result, false);
        });
    }
    result
}

unsafe extern "C-unwind" fn replacement_new_shared_event(
    this: *mut AnyObject,
    sel: Sel,
) -> *mut AnyObject {
    let call = original!(
        "newSharedEvent",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel) -> *mut AnyObject
    );
    let result = unsafe { call(this, sel) };
    if !result.is_null() {
        state::observe(|capturer| {
            metadata::register_event(capturer, result, true);
        });
    }
    result
}

unsafe extern "C-unwind" fn replacement_new_shared_event_handle(
    this: *mut AnyObject,
    sel: Sel,
    handle: *mut AnyObject,
) -> *mut AnyObject {
    let call = original!(
        "newSharedEventWithHandle:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject) -> *mut AnyObject
    );
    let result = unsafe { call(this, sel, handle) };
    if !result.is_null() {
        state::observe(|capturer| {
            metadata::register_event(capturer, result, true);
        });
    }
    result
}

fn record_command_buffer_event(
    command_buffer: *mut AnyObject,
    event: *mut AnyObject,
    value: u64,
    signal: bool,
) {
    state::observe(|capturer| {
        if !capturer.pending.contains_key(&(command_buffer as usize)) {
            return;
        }
        let Some(event) = capturer.lookup(event as usize, ObjectKind::Event) else {
            capturer
                .note_blocker("Metal command buffer event was not created through a captured call");
            return;
        };
        let command = if signal {
            md::Command::SignalEvent { event, value }
        } else {
            md::Command::WaitEvent { event, value }
        };
        push_encoder_command(capturer, command_buffer as usize, command);
    });
}

unsafe extern "C-unwind" fn replacement_command_buffer_signal_event(
    this: *mut AnyObject,
    sel: Sel,
    event: *mut AnyObject,
    value: u64,
) {
    let call = original!(
        "encodeSignalEvent:value:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject, u64)
    );
    unsafe { call(this, sel, event, value) };
    record_command_buffer_event(this, event, value, true);
}

unsafe extern "C-unwind" fn replacement_command_buffer_wait_event(
    this: *mut AnyObject,
    sel: Sel,
    event: *mut AnyObject,
    value: u64,
) {
    let call = original!(
        "encodeWaitForEvent:value:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject, u64)
    );
    unsafe { call(this, sel, event, value) };
    record_command_buffer_event(this, event, value, false);
}

fn barrier_resource_ids(
    capturer: &mut Capturer,
    resources: *const *mut AnyObject,
    count: usize,
) -> Vec<lampas_core::ObjectId> {
    let mut ids = Vec::with_capacity(count.min(1 << 16));
    if resources.is_null() || count == 0 {
        return ids;
    }
    for &pointer in unsafe { std::slice::from_raw_parts(resources, count) } {
        match capturer.objects.get(&(pointer as usize)).copied() {
            Some((id, ObjectKind::Buffer | ObjectKind::Texture)) => ids.push(id),
            _ => capturer.note_blocker(
                "Metal memory barrier targets a resource not created through a captured call",
            ),
        }
    }
    ids
}

fn record_fence_command(
    encoder: *mut AnyObject,
    fence: *mut AnyObject,
    stages: Option<u64>,
    update: bool,
) {
    with_encoder(encoder, |capturer, owner| {
        let Some(fence) = capturer.lookup(fence as usize, ObjectKind::Fence) else {
            capturer.note_blocker("Metal encoder fence was not created through a captured call");
            return;
        };
        let command = if update {
            md::Command::UpdateFence { fence, stages }
        } else {
            md::Command::WaitForFence { fence, stages }
        };
        push_encoder_command(capturer, owner, command);
    });
}

unsafe extern "C-unwind" fn replacement_render_memory_barrier_scope(
    this: *mut AnyObject,
    sel: Sel,
    scope: usize,
    after: usize,
    before: usize,
) {
    let call = original!(
        "memoryBarrierWithScope:afterStages:beforeStages:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, usize, usize, usize)
    );
    unsafe { call(this, sel, scope, after, before) };
    with_encoder(this, |capturer, owner| {
        push_encoder_command(
            capturer,
            owner,
            md::Command::MemoryBarrier(md::MemoryBarrier {
                scope: scope as u64,
                after_stages: after as u64,
                before_stages: before as u64,
                resources: Vec::new(),
            }),
        );
    });
}

unsafe extern "C-unwind" fn replacement_render_memory_barrier_resources(
    this: *mut AnyObject,
    sel: Sel,
    resources: *const *mut AnyObject,
    count: usize,
    after: usize,
    before: usize,
) {
    let call = original!(
        "memoryBarrierWithResources:count:afterStages:beforeStages:",
        this,
        unsafe extern "C-unwind" fn(
            *mut AnyObject,
            Sel,
            *const *mut AnyObject,
            usize,
            usize,
            usize,
        )
    );
    unsafe { call(this, sel, resources, count, after, before) };
    with_encoder(this, |capturer, owner| {
        let resources = barrier_resource_ids(capturer, resources, count);
        push_encoder_command(
            capturer,
            owner,
            md::Command::MemoryBarrier(md::MemoryBarrier {
                scope: 0,
                after_stages: after as u64,
                before_stages: before as u64,
                resources,
            }),
        );
    });
}

unsafe extern "C-unwind" fn replacement_compute_memory_barrier_scope(
    this: *mut AnyObject,
    sel: Sel,
    scope: usize,
) {
    let call = original!(
        "memoryBarrierWithScope:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, usize)
    );
    unsafe { call(this, sel, scope) };
    with_encoder(this, |capturer, owner| {
        push_encoder_command(
            capturer,
            owner,
            md::Command::MemoryBarrier(md::MemoryBarrier {
                scope: scope as u64,
                after_stages: 0,
                before_stages: 0,
                resources: Vec::new(),
            }),
        );
    });
}

unsafe extern "C-unwind" fn replacement_compute_memory_barrier_resources(
    this: *mut AnyObject,
    sel: Sel,
    resources: *const *mut AnyObject,
    count: usize,
) {
    let call = original!(
        "memoryBarrierWithResources:count:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *const *mut AnyObject, usize)
    );
    unsafe { call(this, sel, resources, count) };
    with_encoder(this, |capturer, owner| {
        let resources = barrier_resource_ids(capturer, resources, count);
        push_encoder_command(
            capturer,
            owner,
            md::Command::MemoryBarrier(md::MemoryBarrier {
                scope: 0,
                after_stages: 0,
                before_stages: 0,
                resources,
            }),
        );
    });
}

unsafe extern "C-unwind" fn replacement_render_update_fence(
    this: *mut AnyObject,
    sel: Sel,
    fence: *mut AnyObject,
    stages: usize,
) {
    let call = original!(
        "updateFence:afterStages:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject, usize)
    );
    unsafe { call(this, sel, fence, stages) };
    record_fence_command(this, fence, Some(stages as u64), true);
}

unsafe extern "C-unwind" fn replacement_render_wait_for_fence(
    this: *mut AnyObject,
    sel: Sel,
    fence: *mut AnyObject,
    stages: usize,
) {
    let call = original!(
        "waitForFence:beforeStages:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject, usize)
    );
    unsafe { call(this, sel, fence, stages) };
    record_fence_command(this, fence, Some(stages as u64), false);
}

unsafe extern "C-unwind" fn replacement_encoder_update_fence(
    this: *mut AnyObject,
    sel: Sel,
    fence: *mut AnyObject,
) {
    let call = original!(
        "updateFence:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject)
    );
    unsafe { call(this, sel, fence) };
    record_fence_command(this, fence, None, true);
}

unsafe extern "C-unwind" fn replacement_encoder_wait_for_fence(
    this: *mut AnyObject,
    sel: Sel,
    fence: *mut AnyObject,
) {
    let call = original!(
        "waitForFence:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject)
    );
    unsafe { call(this, sel, fence) };
    record_fence_command(this, fence, None, false);
}

pub(super) fn install_queue(queue: *mut AnyObject) {
    let _ = install(
        queue,
        "commandBuffer",
        sel!(commandBuffer),
        replacement_command_buffer as *const () as usize,
    );
    let _ = install(
        queue,
        "commandBufferWithDescriptor:",
        sel!(commandBufferWithDescriptor:),
        replacement_command_buffer_descriptor as *const () as usize,
    );
    let _ = install(
        queue,
        "commandBufferWithUnretainedReferences",
        sel!(commandBufferWithUnretainedReferences),
        replacement_command_buffer_unretained as *const () as usize,
    );
    install_residency_queue_hooks(queue);
}

pub(super) fn install_residency_queue_hooks(queue: *mut AnyObject) {
    let _ = install_optional(
        queue,
        "addResidencySet:",
        sel!(addResidencySet:),
        replacement_queue_add_residency_set as *const () as usize,
    );
    let _ = install_optional(
        queue,
        "addResidencySets:count:",
        sel!(addResidencySets:count:),
        replacement_queue_add_residency_sets as *const () as usize,
    );
    let _ = install_optional(
        queue,
        "removeResidencySet:",
        sel!(removeResidencySet:),
        replacement_queue_remove_residency_set as *const () as usize,
    );
    let _ = install_optional(
        queue,
        "removeResidencySets:count:",
        sel!(removeResidencySets:count:),
        replacement_queue_remove_residency_sets as *const () as usize,
    );
}

fn residency_queue_set(capturer: &mut Capturer, pointer: *mut AnyObject, attached: bool) {
    if let Some(set) = capturer.lookup(pointer as usize, ObjectKind::ResidencySet) {
        metadata::record_residency_set_queue_binding(capturer, set, attached);
    } else {
        capturer.note_blocker("Metal residency set was not created through a captured call");
    }
}

unsafe extern "C-unwind" fn replacement_queue_add_residency_set(
    this: *mut AnyObject,
    sel: Sel,
    set: *mut AnyObject,
) {
    let call = original!(
        "addResidencySet:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject)
    );
    unsafe { call(this, sel, set) };
    state::observe(|capturer| residency_queue_set(capturer, set, true));
}

unsafe extern "C-unwind" fn replacement_queue_add_residency_sets(
    this: *mut AnyObject,
    sel: Sel,
    sets: *const *mut AnyObject,
    count: usize,
) {
    let call = original!(
        "addResidencySets:count:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *const *mut AnyObject, usize)
    );
    unsafe { call(this, sel, sets, count) };
    state::observe(|capturer| {
        if !sets.is_null() && count > 0 {
            for &set in unsafe { std::slice::from_raw_parts(sets, count) } {
                residency_queue_set(capturer, set, true);
            }
        }
    });
}

unsafe extern "C-unwind" fn replacement_queue_remove_residency_set(
    this: *mut AnyObject,
    sel: Sel,
    set: *mut AnyObject,
) {
    let call = original!(
        "removeResidencySet:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject)
    );
    unsafe { call(this, sel, set) };
    state::observe(|capturer| residency_queue_set(capturer, set, false));
}

unsafe extern "C-unwind" fn replacement_queue_remove_residency_sets(
    this: *mut AnyObject,
    sel: Sel,
    sets: *const *mut AnyObject,
    count: usize,
) {
    let call = original!(
        "removeResidencySets:count:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *const *mut AnyObject, usize)
    );
    unsafe { call(this, sel, sets, count) };
    state::observe(|capturer| {
        if !sets.is_null() && count > 0 {
            for &set in unsafe { std::slice::from_raw_parts(sets, count) } {
                residency_queue_set(capturer, set, false);
            }
        }
    });
}

pub(super) fn install_library(library: *mut AnyObject) {
    let _ = install(
        library,
        "newFunctionWithName:",
        sel!(newFunctionWithName:),
        replacement_new_function as *const () as usize,
    );
    let _ = install(
        library,
        "newFunctionWithName:constantValues:error:",
        sel!(newFunctionWithName:constantValues:error:),
        replacement_new_function_constants as *const () as usize,
    );
    let _ = install_optional(
        library,
        "newFunctionWithDescriptor:error:",
        sel!(newFunctionWithDescriptor:error:),
        replacement_new_function_descriptor as *const () as usize,
    );
    let _ = install_optional(
        library,
        "newIntersectionFunctionWithDescriptor:error:",
        sel!(newIntersectionFunctionWithDescriptor:error:),
        replacement_new_intersection_function_descriptor as *const () as usize,
    );
}

fn install_compute_pipeline_state(pipeline: *mut AnyObject) {
    let _ = install_optional(
        pipeline,
        "functionHandleWithName:",
        sel!(functionHandleWithName:),
        replacement_compute_pipeline_handle_name as *const () as usize,
    );
    let _ = install_optional(
        pipeline,
        "functionHandleWithFunction:",
        sel!(functionHandleWithFunction:),
        replacement_compute_pipeline_handle_function as *const () as usize,
    );
    let _ = install_optional(
        pipeline,
        "functionHandleWithBinaryFunction:",
        sel!(functionHandleWithBinaryFunction:),
        replacement_compute_pipeline_handle_binary as *const () as usize,
    );
    let _ = install_optional(
        pipeline,
        "newVisibleFunctionTableWithDescriptor:",
        sel!(newVisibleFunctionTableWithDescriptor:),
        replacement_new_visible_function_table_compute as *const () as usize,
    );
    let _ = install_optional(
        pipeline,
        "newIntersectionFunctionTableWithDescriptor:",
        sel!(newIntersectionFunctionTableWithDescriptor:),
        replacement_new_intersection_function_table_compute as *const () as usize,
    );
    let _ = install_optional(
        pipeline,
        "newComputePipelineStateWithAdditionalBinaryFunctions:error:",
        sel!(newComputePipelineStateWithAdditionalBinaryFunctions:error:),
        replacement_compute_pipeline_additional_binary as *const () as usize,
    );
}

fn install_render_pipeline_state(pipeline: *mut AnyObject) {
    let _ = install_optional(
        pipeline,
        "functionHandleWithName:stage:",
        sel!(functionHandleWithName:stage:),
        replacement_render_pipeline_handle_name as *const () as usize,
    );
    let _ = install_optional(
        pipeline,
        "functionHandleWithFunction:stage:",
        sel!(functionHandleWithFunction:stage:),
        replacement_render_pipeline_handle_function as *const () as usize,
    );
    let _ = install_optional(
        pipeline,
        "functionHandleWithBinaryFunction:stage:",
        sel!(functionHandleWithBinaryFunction:stage:),
        replacement_render_pipeline_handle_binary as *const () as usize,
    );
    let _ = install_optional(
        pipeline,
        "newVisibleFunctionTableWithDescriptor:stage:",
        sel!(newVisibleFunctionTableWithDescriptor:stage:),
        replacement_new_visible_function_table_render as *const () as usize,
    );
    let _ = install_optional(
        pipeline,
        "newIntersectionFunctionTableWithDescriptor:stage:",
        sel!(newIntersectionFunctionTableWithDescriptor:stage:),
        replacement_new_intersection_function_table_render as *const () as usize,
    );
    let _ = install_optional(
        pipeline,
        "newRenderPipelineStateWithAdditionalBinaryFunctions:error:",
        sel!(newRenderPipelineStateWithAdditionalBinaryFunctions:error:),
        replacement_render_pipeline_additional_binary as *const () as usize,
    );
}

fn install_command_buffer(command_buffer: *mut AnyObject) {
    let _ = install(
        command_buffer,
        "renderCommandEncoderWithDescriptor:",
        sel!(renderCommandEncoderWithDescriptor:),
        replacement_render_encoder as *const () as usize,
    );
    let _ = install(
        command_buffer,
        "computeCommandEncoder",
        sel!(computeCommandEncoder),
        replacement_compute_encoder as *const () as usize,
    );
    let _ = install(
        command_buffer,
        "blitCommandEncoder",
        sel!(blitCommandEncoder),
        replacement_blit_encoder as *const () as usize,
    );
    let _ = install_optional(
        command_buffer,
        "accelerationStructureCommandEncoder",
        sel!(accelerationStructureCommandEncoder),
        replacement_acceleration_encoder as *const () as usize,
    );
    let _ = install_optional(
        command_buffer,
        "accelerationStructureCommandEncoderWithDescriptor:",
        sel!(accelerationStructureCommandEncoderWithDescriptor:),
        replacement_acceleration_encoder_descriptor as *const () as usize,
    );
    let _ = install(
        command_buffer,
        "presentDrawable:",
        sel!(presentDrawable:),
        replacement_present_drawable as *const () as usize,
    );
    let _ = install(
        command_buffer,
        "presentDrawable:atTime:",
        sel!(presentDrawable:atTime:),
        replacement_present_drawable_time as *const () as usize,
    );
    let _ = install(
        command_buffer,
        "presentDrawable:afterMinimumDuration:",
        sel!(presentDrawable:afterMinimumDuration:),
        replacement_present_drawable_duration as *const () as usize,
    );
    let _ = install(
        command_buffer,
        "commit",
        sel!(commit),
        replacement_commit as *const () as usize,
    );
    let _ = install_optional(
        command_buffer,
        "encodeSignalEvent:value:",
        sel!(encodeSignalEvent:value:),
        replacement_command_buffer_signal_event as *const () as usize,
    );
    let _ = install_optional(
        command_buffer,
        "encodeWaitForEvent:value:",
        sel!(encodeWaitForEvent:value:),
        replacement_command_buffer_wait_event as *const () as usize,
    );
}

pub(super) fn install_debug_groups(encoder: *mut AnyObject) {
    let _ = install_optional(
        encoder,
        "pushDebugGroup:",
        sel!(pushDebugGroup:),
        replacement_push_debug_group as *const () as usize,
    );
    let _ = install_optional(
        encoder,
        "popDebugGroup",
        sel!(popDebugGroup),
        replacement_pop_debug_group as *const () as usize,
    );
}

unsafe extern "C-unwind" fn replacement_push_debug_group(
    this: *mut AnyObject,
    sel: Sel,
    label: *mut AnyObject,
) {
    let call = original!(
        "pushDebugGroup:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject)
    );
    unsafe { call(this, sel, label) };
    let text = if label.is_null() {
        String::new()
    } else {
        unsafe { metadata::nsstring(label) }.to_string()
    };
    with_encoder(this, |capturer, owner| {
        push_encoder_command(capturer, owner, md::Command::PushDebugGroup { label: text });
    });
}

unsafe extern "C-unwind" fn replacement_pop_debug_group(this: *mut AnyObject, sel: Sel) {
    let call = original!(
        "popDebugGroup",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel)
    );
    unsafe { call(this, sel) };
    with_encoder(this, |capturer, owner| {
        push_encoder_command(capturer, owner, md::Command::PopDebugGroup);
    });
}

pub(super) fn install_render_attachment_hooks(encoder: *mut AnyObject) {
    let _ = install_optional(
        encoder,
        "setColorAttachmentMap:",
        sel!(setColorAttachmentMap:),
        replacement_set_color_attachment_map as *const () as usize,
    );
    let _ = install_optional(
        encoder,
        "setColorStoreAction:atIndex:",
        sel!(setColorStoreAction:atIndex:),
        replacement_set_color_store_action as *const () as usize,
    );
    let _ = install_optional(
        encoder,
        "setDepthStoreAction:",
        sel!(setDepthStoreAction:),
        replacement_set_depth_store_action as *const () as usize,
    );
    let _ = install_optional(
        encoder,
        "setStencilStoreAction:",
        sel!(setStencilStoreAction:),
        replacement_set_stencil_store_action as *const () as usize,
    );
}

unsafe extern "C-unwind" fn replacement_set_color_attachment_map(
    this: *mut AnyObject,
    sel: Sel,
    mapping: *mut AnyObject,
) {
    let call = original!(
        "setColorAttachmentMap:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject)
    );
    unsafe { call(this, sel, mapping) };
    with_encoder(
        this,
        |capturer, owner| match metadata::color_attachment_mapping(mapping) {
            Ok(mapping) => {
                push_encoder_command(capturer, owner, md::Command::SetColorAttachmentMap(mapping))
            }
            Err(message) => capturer.note_blocker(message),
        },
    );
}

unsafe extern "C-unwind" fn replacement_set_color_store_action(
    this: *mut AnyObject,
    sel: Sel,
    action: usize,
    index: usize,
) {
    let call = original!(
        "setColorStoreAction:atIndex:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, usize, usize)
    );
    unsafe { call(this, sel, action, index) };
    with_encoder(this, |capturer, owner| {
        push_encoder_command(
            capturer,
            owner,
            md::Command::SetColorStoreAction {
                action: action as u32,
                index: index as u32,
            },
        );
    });
}

unsafe extern "C-unwind" fn replacement_set_depth_store_action(
    this: *mut AnyObject,
    sel: Sel,
    action: usize,
) {
    let call = original!(
        "setDepthStoreAction:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, usize)
    );
    unsafe { call(this, sel, action) };
    with_encoder(this, |capturer, owner| {
        push_encoder_command(
            capturer,
            owner,
            md::Command::SetDepthStoreAction(action as u32),
        );
    });
}

unsafe extern "C-unwind" fn replacement_set_stencil_store_action(
    this: *mut AnyObject,
    sel: Sel,
    action: usize,
) {
    let call = original!(
        "setStencilStoreAction:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, usize)
    );
    unsafe { call(this, sel, action) };
    with_encoder(this, |capturer, owner| {
        push_encoder_command(
            capturer,
            owner,
            md::Command::SetStencilStoreAction(action as u32),
        );
    });
}

fn install_render_encoder(encoder: *mut AnyObject) {
    install_debug_groups(encoder);
    install_render_attachment_hooks(encoder);
    let _ = install_optional(
        encoder,
        "memoryBarrierWithScope:afterStages:beforeStages:",
        sel!(memoryBarrierWithScope:afterStages:beforeStages:),
        replacement_render_memory_barrier_scope as *const () as usize,
    );
    let _ = install_optional(
        encoder,
        "memoryBarrierWithResources:count:afterStages:beforeStages:",
        sel!(memoryBarrierWithResources:count:afterStages:beforeStages:),
        replacement_render_memory_barrier_resources as *const () as usize,
    );
    let _ = install_optional(
        encoder,
        "updateFence:afterStages:",
        sel!(updateFence:afterStages:),
        replacement_render_update_fence as *const () as usize,
    );
    let _ = install_optional(
        encoder,
        "waitForFence:beforeStages:",
        sel!(waitForFence:beforeStages:),
        replacement_render_wait_for_fence as *const () as usize,
    );
    let _ = install(
        encoder,
        "setRenderPipelineState:",
        sel!(setRenderPipelineState:),
        replacement_set_render_pipeline as *const () as usize,
    );
    let _ = install(
        encoder,
        "setVertexBuffer:offset:atIndex:",
        sel!(setVertexBuffer:offset:atIndex:),
        replacement_set_vertex_buffer as *const () as usize,
    );
    let _ = install(
        encoder,
        "setFragmentBuffer:offset:atIndex:",
        sel!(setFragmentBuffer:offset:atIndex:),
        replacement_set_fragment_buffer as *const () as usize,
    );
    let _ = install(
        encoder,
        "setVertexBytes:length:atIndex:",
        sel!(setVertexBytes:length:atIndex:),
        replacement_set_vertex_bytes as *const () as usize,
    );
    let _ = install(
        encoder,
        "setFragmentBytes:length:atIndex:",
        sel!(setFragmentBytes:length:atIndex:),
        replacement_set_fragment_bytes as *const () as usize,
    );
    let _ = install(
        encoder,
        "setVertexTexture:atIndex:",
        sel!(setVertexTexture:atIndex:),
        replacement_set_vertex_texture as *const () as usize,
    );
    let _ = install(
        encoder,
        "setFragmentTexture:atIndex:",
        sel!(setFragmentTexture:atIndex:),
        replacement_set_fragment_texture as *const () as usize,
    );
    let _ = install(
        encoder,
        "setVertexSamplerState:atIndex:",
        sel!(setVertexSamplerState:atIndex:),
        replacement_set_vertex_sampler as *const () as usize,
    );
    let _ = install(
        encoder,
        "setFragmentSamplerState:atIndex:",
        sel!(setFragmentSamplerState:atIndex:),
        replacement_set_fragment_sampler as *const () as usize,
    );
    let _ = install_optional(
        encoder,
        "setObjectBuffer:offset:atIndex:",
        sel!(setObjectBuffer:offset:atIndex:),
        replacement_set_object_buffer as *const () as usize,
    );
    let _ = install_optional(
        encoder,
        "setMeshBuffer:offset:atIndex:",
        sel!(setMeshBuffer:offset:atIndex:),
        replacement_set_mesh_buffer as *const () as usize,
    );
    let _ = install_optional(
        encoder,
        "setTileBuffer:offset:atIndex:",
        sel!(setTileBuffer:offset:atIndex:),
        replacement_set_tile_buffer as *const () as usize,
    );
    let _ = install_optional(
        encoder,
        "setObjectBytes:length:atIndex:",
        sel!(setObjectBytes:length:atIndex:),
        replacement_set_object_bytes as *const () as usize,
    );
    let _ = install_optional(
        encoder,
        "setMeshBytes:length:atIndex:",
        sel!(setMeshBytes:length:atIndex:),
        replacement_set_mesh_bytes as *const () as usize,
    );
    let _ = install_optional(
        encoder,
        "setTileBytes:length:atIndex:",
        sel!(setTileBytes:length:atIndex:),
        replacement_set_tile_bytes as *const () as usize,
    );
    let _ = install_optional(
        encoder,
        "setObjectTexture:atIndex:",
        sel!(setObjectTexture:atIndex:),
        replacement_set_object_texture as *const () as usize,
    );
    let _ = install_optional(
        encoder,
        "setMeshTexture:atIndex:",
        sel!(setMeshTexture:atIndex:),
        replacement_set_mesh_texture as *const () as usize,
    );
    let _ = install_optional(
        encoder,
        "setTileTexture:atIndex:",
        sel!(setTileTexture:atIndex:),
        replacement_set_tile_texture as *const () as usize,
    );
    let _ = install_optional(
        encoder,
        "setObjectSamplerState:atIndex:",
        sel!(setObjectSamplerState:atIndex:),
        replacement_set_object_sampler as *const () as usize,
    );
    let _ = install_optional(
        encoder,
        "setMeshSamplerState:atIndex:",
        sel!(setMeshSamplerState:atIndex:),
        replacement_set_mesh_sampler as *const () as usize,
    );
    let _ = install_optional(
        encoder,
        "setTileSamplerState:atIndex:",
        sel!(setTileSamplerState:atIndex:),
        replacement_set_tile_sampler as *const () as usize,
    );
    let _ = install_optional(
        encoder,
        "setObjectThreadgroupMemoryLength:atIndex:",
        sel!(setObjectThreadgroupMemoryLength:atIndex:),
        replacement_set_object_threadgroup_memory as *const () as usize,
    );
    let _ = install_optional(
        encoder,
        "setThreadgroupMemoryLength:offset:atIndex:",
        sel!(setThreadgroupMemoryLength:offset:atIndex:),
        replacement_set_render_threadgroup_memory as *const () as usize,
    );
    let _ = install_optional(
        encoder,
        "drawMeshThreadgroups:threadsPerObjectThreadgroup:threadsPerMeshThreadgroup:",
        sel!(drawMeshThreadgroups:threadsPerObjectThreadgroup:threadsPerMeshThreadgroup:),
        replacement_draw_mesh_threadgroups as *const () as usize,
    );
    let _ = install_optional(
        encoder,
        "drawMeshThreads:threadsPerObjectThreadgroup:threadsPerMeshThreadgroup:",
        sel!(drawMeshThreads:threadsPerObjectThreadgroup:threadsPerMeshThreadgroup:),
        replacement_draw_mesh_threads as *const () as usize,
    );
    let _ = install_optional(
        encoder,
        "drawMeshThreadgroupsWithIndirectBuffer:indirectBufferOffset:threadsPerObjectThreadgroup:threadsPerMeshThreadgroup:",
        sel!(
            drawMeshThreadgroupsWithIndirectBuffer:indirectBufferOffset:threadsPerObjectThreadgroup:threadsPerMeshThreadgroup:
        ),
        replacement_draw_mesh_threadgroups_indirect as *const () as usize,
    );
    let _ = install_optional(
        encoder,
        "dispatchThreadsPerTile:",
        sel!(dispatchThreadsPerTile:),
        replacement_dispatch_threads_per_tile as *const () as usize,
    );
    let _ = install_optional(
        encoder,
        "setVertexAccelerationStructure:atBufferIndex:",
        sel!(setVertexAccelerationStructure:atBufferIndex:),
        replacement_set_vertex_acceleration as *const () as usize,
    );
    let _ = install_optional(
        encoder,
        "setFragmentAccelerationStructure:atBufferIndex:",
        sel!(setFragmentAccelerationStructure:atBufferIndex:),
        replacement_set_fragment_acceleration as *const () as usize,
    );
    let _ = install_optional(
        encoder,
        "setTileAccelerationStructure:atBufferIndex:",
        sel!(setTileAccelerationStructure:atBufferIndex:),
        replacement_set_tile_acceleration as *const () as usize,
    );
    let _ = install_optional(
        encoder,
        "setVertexVisibleFunctionTable:atBufferIndex:",
        sel!(setVertexVisibleFunctionTable:atBufferIndex:),
        replacement_set_vertex_visible_function_table as *const () as usize,
    );
    let _ = install_optional(
        encoder,
        "setFragmentVisibleFunctionTable:atBufferIndex:",
        sel!(setFragmentVisibleFunctionTable:atBufferIndex:),
        replacement_set_fragment_visible_function_table as *const () as usize,
    );
    let _ = install_optional(
        encoder,
        "setTileVisibleFunctionTable:atBufferIndex:",
        sel!(setTileVisibleFunctionTable:atBufferIndex:),
        replacement_set_tile_visible_function_table as *const () as usize,
    );
    let _ = install_optional(
        encoder,
        "setVertexIntersectionFunctionTable:atBufferIndex:",
        sel!(setVertexIntersectionFunctionTable:atBufferIndex:),
        replacement_set_vertex_intersection_function_table as *const () as usize,
    );
    let _ = install_optional(
        encoder,
        "setFragmentIntersectionFunctionTable:atBufferIndex:",
        sel!(setFragmentIntersectionFunctionTable:atBufferIndex:),
        replacement_set_fragment_intersection_function_table as *const () as usize,
    );
    let _ = install_optional(
        encoder,
        "setTileIntersectionFunctionTable:atBufferIndex:",
        sel!(setTileIntersectionFunctionTable:atBufferIndex:),
        replacement_set_tile_intersection_function_table as *const () as usize,
    );
    let _ = install(
        encoder,
        "setViewport:",
        sel!(setViewport:),
        replacement_set_viewport as *const () as usize,
    );
    let _ = install(
        encoder,
        "setScissorRect:",
        sel!(setScissorRect:),
        replacement_set_scissor as *const () as usize,
    );
    let _ = install(
        encoder,
        "setDepthStencilState:",
        sel!(setDepthStencilState:),
        replacement_set_depth_stencil as *const () as usize,
    );
    let _ = install(
        encoder,
        "setBlendColorRed:green:blue:alpha:",
        sel!(setBlendColorRed:green:blue:alpha:),
        replacement_set_blend_color as *const () as usize,
    );
    let _ = install(
        encoder,
        "setCullMode:",
        sel!(setCullMode:),
        replacement_set_cull_mode as *const () as usize,
    );
    let _ = install(
        encoder,
        "setFrontFacingWinding:",
        sel!(setFrontFacingWinding:),
        replacement_set_front_facing as *const () as usize,
    );
    let _ = install_optional(
        encoder,
        "setDepthBias:slopeScale:clamp:",
        sel!(setDepthBias:slopeScale:clamp:),
        replacement_set_depth_bias as *const () as usize,
    );
    let _ = install_optional(
        encoder,
        "setDepthClipMode:",
        sel!(setDepthClipMode:),
        replacement_set_depth_clip_mode as *const () as usize,
    );
    let _ = install_optional(
        encoder,
        "setStencilReferenceValue:",
        sel!(setStencilReferenceValue:),
        replacement_set_stencil_reference as *const () as usize,
    );
    let _ = install_optional(
        encoder,
        "setStencilFrontReferenceValue:backReferenceValue:",
        sel!(setStencilFrontReferenceValue:backReferenceValue:),
        replacement_set_stencil_front_back_reference as *const () as usize,
    );
    let _ = install(
        encoder,
        "setTriangleFillMode:",
        sel!(setTriangleFillMode:),
        replacement_set_fill_mode as *const () as usize,
    );
    let _ = install_optional(
        encoder,
        "setVisibilityResultMode:offset:",
        sel!(setVisibilityResultMode:offset:),
        replacement_set_visibility_result_mode as *const () as usize,
    );
    let _ = install_optional(
        encoder,
        "setTessellationFactorBuffer:offset:instanceStride:",
        sel!(setTessellationFactorBuffer:offset:instanceStride:),
        replacement_set_tessellation_factor_buffer as *const () as usize,
    );
    let _ = install_optional(
        encoder,
        "setTessellationFactorScale:",
        sel!(setTessellationFactorScale:),
        replacement_set_tessellation_factor_scale as *const () as usize,
    );
    let _ = install_optional(
        encoder,
        "drawPatches:patchStart:patchCount:patchIndexBuffer:patchIndexBufferOffset:instanceCount:baseInstance:",
        sel!(drawPatches:patchStart:patchCount:patchIndexBuffer:patchIndexBufferOffset:instanceCount:baseInstance:),
        replacement_draw_patches as *const () as usize,
    );
    let _ = install_optional(
        encoder,
        "drawIndexedPatches:patchStart:patchCount:patchIndexBuffer:patchIndexBufferOffset:controlPointIndexBuffer:controlPointIndexBufferOffset:instanceCount:baseInstance:",
        sel!(drawIndexedPatches:patchStart:patchCount:patchIndexBuffer:patchIndexBufferOffset:controlPointIndexBuffer:controlPointIndexBufferOffset:instanceCount:baseInstance:),
        replacement_draw_indexed_patches as *const () as usize,
    );
    let _ = install(
        encoder,
        "drawPrimitives:vertexStart:vertexCount:",
        sel!(drawPrimitives:vertexStart:vertexCount:),
        replacement_draw_simple as *const () as usize,
    );
    let _ = install(
        encoder,
        "drawPrimitives:vertexStart:vertexCount:instanceCount:",
        sel!(drawPrimitives:vertexStart:vertexCount:instanceCount:),
        replacement_draw_instanced as *const () as usize,
    );
    let _ = install(
        encoder,
        "drawPrimitives:vertexStart:vertexCount:instanceCount:baseInstance:",
        sel!(drawPrimitives:vertexStart:vertexCount:instanceCount:baseInstance:),
        replacement_draw_instanced_base as *const () as usize,
    );
    let _ = install(
        encoder,
        "drawIndexedPrimitives:indexCount:indexType:indexBuffer:indexBufferOffset:",
        sel!(drawIndexedPrimitives:indexCount:indexType:indexBuffer:indexBufferOffset:),
        replacement_draw_indexed as *const () as usize,
    );
    let _ = install(
        encoder,
        "drawIndexedPrimitives:indexCount:indexType:indexBuffer:indexBufferOffset:instanceCount:",
        sel!(drawIndexedPrimitives:indexCount:indexType:indexBuffer:indexBufferOffset:instanceCount:),
        replacement_draw_indexed_instanced as *const () as usize,
    );
    let _ = install(
        encoder,
        "drawIndexedPrimitives:indexCount:indexType:indexBuffer:indexBufferOffset:instanceCount:baseVertex:baseInstance:",
        sel!(drawIndexedPrimitives:indexCount:indexType:indexBuffer:indexBufferOffset:instanceCount:baseVertex:baseInstance:),
        replacement_draw_indexed_full as *const () as usize,
    );
    let _ = install(
        encoder,
        "drawPrimitives:indirectBuffer:indirectBufferOffset:",
        sel!(drawPrimitives:indirectBuffer:indirectBufferOffset:),
        replacement_draw_indirect as *const () as usize,
    );
    let _ = install(
        encoder,
        "drawIndexedPrimitives:indexType:indexBuffer:indexBufferOffset:indirectBuffer:indirectBufferOffset:",
        sel!(drawIndexedPrimitives:indexType:indexBuffer:indexBufferOffset:indirectBuffer:indirectBufferOffset:),
        replacement_draw_indexed_indirect as *const () as usize,
    );
    let _ = install(
        encoder,
        "executeCommandsInBuffer:withRange:",
        sel!(executeCommandsInBuffer:withRange:),
        replacement_execute_indirect_range as *const () as usize,
    );
    let _ = install(
        encoder,
        "executeCommandsInBuffer:indirectBuffer:indirectBufferOffset:",
        sel!(executeCommandsInBuffer:indirectBuffer:indirectBufferOffset:),
        replacement_execute_indirect_buffer as *const () as usize,
    );
    let _ = install(
        encoder,
        "endEncoding",
        sel!(endEncoding),
        replacement_end_encoding as *const () as usize,
    );
}

fn install_compute_encoder(encoder: *mut AnyObject) {
    install_debug_groups(encoder);
    let _ = install_optional(
        encoder,
        "memoryBarrierWithScope:",
        sel!(memoryBarrierWithScope:),
        replacement_compute_memory_barrier_scope as *const () as usize,
    );
    let _ = install_optional(
        encoder,
        "memoryBarrierWithResources:count:",
        sel!(memoryBarrierWithResources:count:),
        replacement_compute_memory_barrier_resources as *const () as usize,
    );
    let _ = install_optional(
        encoder,
        "updateFence:",
        sel!(updateFence:),
        replacement_encoder_update_fence as *const () as usize,
    );
    let _ = install_optional(
        encoder,
        "waitForFence:",
        sel!(waitForFence:),
        replacement_encoder_wait_for_fence as *const () as usize,
    );
    let _ = install(
        encoder,
        "setComputePipelineState:",
        sel!(setComputePipelineState:),
        replacement_set_compute_pipeline as *const () as usize,
    );
    let _ = install_optional(
        encoder,
        "setAccelerationStructure:atBufferIndex:",
        sel!(setAccelerationStructure:atBufferIndex:),
        replacement_set_compute_acceleration as *const () as usize,
    );
    let _ = install_optional(
        encoder,
        "setVisibleFunctionTable:atBufferIndex:",
        sel!(setVisibleFunctionTable:atBufferIndex:),
        replacement_set_compute_visible_function_table as *const () as usize,
    );
    let _ = install_optional(
        encoder,
        "setIntersectionFunctionTable:atBufferIndex:",
        sel!(setIntersectionFunctionTable:atBufferIndex:),
        replacement_set_compute_intersection_function_table as *const () as usize,
    );
    let _ = install(
        encoder,
        "setBuffer:offset:atIndex:",
        sel!(setBuffer:offset:atIndex:),
        replacement_set_compute_buffer as *const () as usize,
    );
    let _ = install(
        encoder,
        "setBytes:length:atIndex:",
        sel!(setBytes:length:atIndex:),
        replacement_set_compute_bytes as *const () as usize,
    );
    let _ = install(
        encoder,
        "setTexture:atIndex:",
        sel!(setTexture:atIndex:),
        replacement_set_compute_texture as *const () as usize,
    );
    let _ = install(
        encoder,
        "setSamplerState:atIndex:",
        sel!(setSamplerState:atIndex:),
        replacement_set_compute_sampler as *const () as usize,
    );
    let _ = install(
        encoder,
        "dispatchThreadgroups:threadsPerThreadgroup:",
        sel!(dispatchThreadgroups:threadsPerThreadgroup:),
        replacement_dispatch_threadgroups as *const () as usize,
    );
    let _ = install(
        encoder,
        "dispatchThreads:threadsPerThreadgroup:",
        sel!(dispatchThreads:threadsPerThreadgroup:),
        replacement_dispatch_threads as *const () as usize,
    );
    let _ = install(
        encoder,
        "dispatchThreadgroupsWithIndirectBuffer:indirectBufferOffset:threadsPerThreadgroup:",
        sel!(dispatchThreadgroupsWithIndirectBuffer:indirectBufferOffset:threadsPerThreadgroup:),
        replacement_dispatch_threadgroups_indirect as *const () as usize,
    );
    let _ = install(
        encoder,
        "executeCommandsInBuffer:withRange:",
        sel!(executeCommandsInBuffer:withRange:),
        replacement_execute_indirect_range as *const () as usize,
    );
    let _ = install(
        encoder,
        "executeCommandsInBuffer:indirectBuffer:indirectBufferOffset:",
        sel!(executeCommandsInBuffer:indirectBuffer:indirectBufferOffset:),
        replacement_execute_indirect_buffer as *const () as usize,
    );
    let _ = install(
        encoder,
        "endEncoding",
        sel!(endEncoding),
        replacement_end_encoding as *const () as usize,
    );
}

fn install_blit_encoder(encoder: *mut AnyObject) {
    install_debug_groups(encoder);
    let _ = install_optional(
        encoder,
        "updateFence:",
        sel!(updateFence:),
        replacement_encoder_update_fence as *const () as usize,
    );
    let _ = install_optional(
        encoder,
        "waitForFence:",
        sel!(waitForFence:),
        replacement_encoder_wait_for_fence as *const () as usize,
    );
    let _ = install(
        encoder,
        "copyFromBuffer:sourceOffset:toBuffer:destinationOffset:size:",
        sel!(copyFromBuffer:sourceOffset:toBuffer:destinationOffset:size:),
        replacement_copy_buffer as *const () as usize,
    );
    let _ = install(
        encoder,
        "fillBuffer:range:value:",
        sel!(fillBuffer:range:value:),
        replacement_fill_buffer as *const () as usize,
    );
    install_blit_texture_hooks(encoder);
    let _ = install(
        encoder,
        "endEncoding",
        sel!(endEncoding),
        replacement_end_encoding as *const () as usize,
    );
}

pub(super) fn install_blit_texture_hooks(encoder: *mut AnyObject) {
    let _ = install_optional(
        encoder,
        "copyFromTexture:sourceSlice:sourceLevel:sourceOrigin:sourceSize:toTexture:destinationSlice:destinationLevel:destinationOrigin:",
        sel!(copyFromTexture:sourceSlice:sourceLevel:sourceOrigin:sourceSize:toTexture:destinationSlice:destinationLevel:destinationOrigin:),
        replacement_copy_texture_to_texture as *const () as usize,
    );
    let _ = install_optional(
        encoder,
        "copyFromTexture:sourceSlice:sourceLevel:sourceOrigin:sourceSize:toBuffer:destinationOffset:destinationBytesPerRow:destinationBytesPerImage:",
        sel!(copyFromTexture:sourceSlice:sourceLevel:sourceOrigin:sourceSize:toBuffer:destinationOffset:destinationBytesPerRow:destinationBytesPerImage:),
        replacement_copy_texture_to_buffer as *const () as usize,
    );
    let _ = install_optional(
        encoder,
        "copyFromTexture:sourceSlice:sourceLevel:sourceOrigin:sourceSize:toBuffer:destinationOffset:destinationBytesPerRow:destinationBytesPerImage:options:",
        sel!(copyFromTexture:sourceSlice:sourceLevel:sourceOrigin:sourceSize:toBuffer:destinationOffset:destinationBytesPerRow:destinationBytesPerImage:options:),
        replacement_copy_texture_to_buffer_options as *const () as usize,
    );
    let _ = install_optional(
        encoder,
        "copyFromBuffer:sourceOffset:sourceBytesPerRow:sourceBytesPerImage:sourceSize:toTexture:destinationSlice:destinationLevel:destinationOrigin:",
        sel!(copyFromBuffer:sourceOffset:sourceBytesPerRow:sourceBytesPerImage:sourceSize:toTexture:destinationSlice:destinationLevel:destinationOrigin:),
        replacement_copy_buffer_to_texture as *const () as usize,
    );
    let _ = install_optional(
        encoder,
        "copyFromBuffer:sourceOffset:sourceBytesPerRow:sourceBytesPerImage:sourceSize:toTexture:destinationSlice:destinationLevel:destinationOrigin:options:",
        sel!(copyFromBuffer:sourceOffset:sourceBytesPerRow:sourceBytesPerImage:sourceSize:toTexture:destinationSlice:destinationLevel:destinationOrigin:options:),
        replacement_copy_buffer_to_texture_options as *const () as usize,
    );
    let _ = install_optional(
        encoder,
        "copyFromTexture:toTexture:",
        sel!(copyFromTexture:toTexture:),
        replacement_copy_texture_whole as *const () as usize,
    );
    let _ = install_optional(
        encoder,
        "copyFromTexture:sourceSlice:sourceLevel:toTexture:destinationSlice:destinationLevel:sliceCount:levelCount:",
        sel!(copyFromTexture:sourceSlice:sourceLevel:toTexture:destinationSlice:destinationLevel:sliceCount:levelCount:),
        replacement_copy_texture_slices as *const () as usize,
    );
    let _ = install_optional(
        encoder,
        "generateMipmapsForTexture:",
        sel!(generateMipmapsForTexture:),
        replacement_generate_mipmaps as *const () as usize,
    );
}

fn install_acceleration_encoder(encoder: *mut AnyObject) {
    install_debug_groups(encoder);
    let _ = install_optional(
        encoder,
        "buildAccelerationStructure:descriptor:scratchBuffer:scratchBufferOffset:",
        sel!(buildAccelerationStructure:descriptor:scratchBuffer:scratchBufferOffset:),
        replacement_build_acceleration_structure as *const () as usize,
    );
    let _ = install_optional(
        encoder,
        "refitAccelerationStructure:descriptor:destination:scratchBuffer:scratchBufferOffset:",
        sel!(refitAccelerationStructure:descriptor:destination:scratchBuffer:scratchBufferOffset:),
        replacement_refit_acceleration_structure as *const () as usize,
    );
    let _ = install_optional(
        encoder,
        "refitAccelerationStructure:descriptor:destination:scratchBuffer:scratchBufferOffset:options:",
        sel!(refitAccelerationStructure:descriptor:destination:scratchBuffer:scratchBufferOffset:options:),
        replacement_refit_acceleration_structure_options as *const () as usize,
    );
    let _ = install_optional(
        encoder,
        "copyAccelerationStructure:toAccelerationStructure:",
        sel!(copyAccelerationStructure:toAccelerationStructure:),
        replacement_copy_acceleration_structure as *const () as usize,
    );
    let _ = install_optional(
        encoder,
        "copyAndCompactAccelerationStructure:toAccelerationStructure:",
        sel!(copyAndCompactAccelerationStructure:toAccelerationStructure:),
        replacement_copy_and_compact_acceleration_structure as *const () as usize,
    );
    let _ = install_optional(
        encoder,
        "writeCompactedAccelerationStructureSize:toBuffer:offset:",
        sel!(writeCompactedAccelerationStructureSize:toBuffer:offset:),
        replacement_write_compacted_size as *const () as usize,
    );
    let _ = install_optional(
        encoder,
        "writeCompactedAccelerationStructureSize:toBuffer:offset:sizeDataType:",
        sel!(writeCompactedAccelerationStructureSize:toBuffer:offset:sizeDataType:),
        replacement_write_compacted_size_type as *const () as usize,
    );
    let _ = install(
        encoder,
        "endEncoding",
        sel!(endEncoding),
        replacement_end_encoding as *const () as usize,
    );
}

fn install_indirect_command_buffer(buffer: *mut AnyObject) {
    let _ = install(
        buffer,
        "indirectRenderCommandAtIndex:",
        sel!(indirectRenderCommandAtIndex:),
        replacement_indirect_render_at_index as *const () as usize,
    );
    let _ = install(
        buffer,
        "indirectComputeCommandAtIndex:",
        sel!(indirectComputeCommandAtIndex:),
        replacement_indirect_compute_at_index as *const () as usize,
    );
    let _ = install(
        buffer,
        "resetWithRange:",
        sel!(resetWithRange:),
        replacement_indirect_reset_range as *const () as usize,
    );
}

fn install_indirect_render_command(command: *mut AnyObject) {
    macro_rules! hook_sel {
        ($sel:expr, $selector:literal, $replacement:ident) => {
            let _ = install(command, $selector, $sel, $replacement as *const () as usize);
        };
    }
    hook_sel!(
        sel!(setRenderPipelineState:),
        "setRenderPipelineState:",
        replacement_indirect_set_render_pipeline
    );
    hook_sel!(
        sel!(setVertexBuffer:offset:atIndex:),
        "setVertexBuffer:offset:atIndex:",
        replacement_indirect_set_vertex_buffer
    );
    hook_sel!(
        sel!(setFragmentBuffer:offset:atIndex:),
        "setFragmentBuffer:offset:atIndex:",
        replacement_indirect_set_fragment_buffer
    );
    hook_sel!(
        sel!(setObjectBuffer:offset:atIndex:),
        "setObjectBuffer:offset:atIndex:",
        replacement_indirect_set_object_buffer
    );
    hook_sel!(
        sel!(setMeshBuffer:offset:atIndex:),
        "setMeshBuffer:offset:atIndex:",
        replacement_indirect_set_mesh_buffer
    );
    hook_sel!(
        sel!(setObjectThreadgroupMemoryLength:atIndex:),
        "setObjectThreadgroupMemoryLength:atIndex:",
        replacement_indirect_set_object_threadgroup_memory
    );
    hook_sel!(
        sel!(drawPrimitives:vertexStart:vertexCount:instanceCount:baseInstance:),
        "drawPrimitives:vertexStart:vertexCount:instanceCount:baseInstance:",
        replacement_indirect_draw_primitives
    );
    hook_sel!(
        sel!(drawIndexedPrimitives:indexCount:indexType:indexBuffer:indexBufferOffset:instanceCount:baseVertex:baseInstance:),
        "drawIndexedPrimitives:indexCount:indexType:indexBuffer:indexBufferOffset:instanceCount:baseVertex:baseInstance:",
        replacement_indirect_draw_indexed
    );
    hook_sel!(
        sel!(setBarrier),
        "setBarrier",
        replacement_indirect_set_barrier
    );
    hook_sel!(
        sel!(clearBarrier),
        "clearBarrier",
        replacement_indirect_clear_barrier
    );
    hook_sel!(
        sel!(setDepthStencilState:),
        "setDepthStencilState:",
        replacement_indirect_set_depth_stencil
    );
    hook_sel!(
        sel!(setDepthBias:slopeScale:clamp:),
        "setDepthBias:slopeScale:clamp:",
        replacement_indirect_set_depth_bias
    );
    hook_sel!(
        sel!(setDepthClipMode:),
        "setDepthClipMode:",
        replacement_indirect_set_depth_clip_mode
    );
    hook_sel!(
        sel!(setCullMode:),
        "setCullMode:",
        replacement_indirect_set_cull_mode
    );
    hook_sel!(
        sel!(setFrontFacingWinding:),
        "setFrontFacingWinding:",
        replacement_indirect_set_front_facing
    );
    hook_sel!(
        sel!(setTriangleFillMode:),
        "setTriangleFillMode:",
        replacement_indirect_set_fill_mode
    );
    hook_sel!(sel!(reset), "reset", replacement_indirect_reset_command);
    hook_sel!(
        sel!(setVertexBuffer:offset:attributeStride:atIndex:),
        "setVertexBuffer:offset:attributeStride:atIndex:",
        replacement_indirect_set_vertex_buffer_stride
    );
    hook_sel!(
        sel!(drawPatches:patchStart:patchCount:patchIndexBuffer:patchIndexBufferOffset:instanceCount:baseInstance:tessellationFactorBuffer:tessellationFactorBufferOffset:tessellationFactorBufferInstanceStride:),
        "drawPatches:patchStart:patchCount:patchIndexBuffer:patchIndexBufferOffset:instanceCount:baseInstance:tessellationFactorBuffer:tessellationFactorBufferOffset:tessellationFactorBufferInstanceStride:",
        replacement_indirect_draw_patches
    );
    hook_sel!(
        sel!(drawIndexedPatches:patchStart:patchCount:patchIndexBuffer:patchIndexBufferOffset:controlPointIndexBuffer:controlPointIndexBufferOffset:instanceCount:baseInstance:tessellationFactorBuffer:tessellationFactorBufferOffset:tessellationFactorBufferInstanceStride:),
        "drawIndexedPatches:patchStart:patchCount:patchIndexBuffer:patchIndexBufferOffset:controlPointIndexBuffer:controlPointIndexBufferOffset:instanceCount:baseInstance:tessellationFactorBuffer:tessellationFactorBufferOffset:tessellationFactorBufferInstanceStride:",
        replacement_indirect_draw_indexed_patches
    );
    hook_sel!(
        sel!(drawMeshThreadgroups:threadsPerObjectThreadgroup:threadsPerMeshThreadgroup:),
        "drawMeshThreadgroups:threadsPerObjectThreadgroup:threadsPerMeshThreadgroup:",
        replacement_indirect_draw_mesh_threadgroups
    );
    hook_sel!(
        sel!(drawMeshThreads:threadsPerObjectThreadgroup:threadsPerMeshThreadgroup:),
        "drawMeshThreads:threadsPerObjectThreadgroup:threadsPerMeshThreadgroup:",
        replacement_indirect_draw_mesh_threads
    );
}

fn install_indirect_compute_command(command: *mut AnyObject) {
    let _ = install(
        command,
        "setComputePipelineState:",
        sel!(setComputePipelineState:),
        replacement_indirect_set_compute_pipeline as *const () as usize,
    );
    let _ = install(
        command,
        "setKernelBuffer:offset:atIndex:",
        sel!(setKernelBuffer:offset:atIndex:),
        replacement_indirect_set_kernel_buffer as *const () as usize,
    );
    let _ = install(
        command,
        "concurrentDispatchThreadgroups:threadsPerThreadgroup:",
        sel!(concurrentDispatchThreadgroups:threadsPerThreadgroup:),
        replacement_indirect_dispatch_threadgroups as *const () as usize,
    );
    let _ = install(
        command,
        "concurrentDispatchThreads:threadsPerThreadgroup:",
        sel!(concurrentDispatchThreads:threadsPerThreadgroup:),
        replacement_indirect_dispatch_threads as *const () as usize,
    );
    let _ = install(
        command,
        "setBarrier",
        sel!(setBarrier),
        replacement_indirect_set_barrier as *const () as usize,
    );
    let _ = install(
        command,
        "clearBarrier",
        sel!(clearBarrier),
        replacement_indirect_clear_barrier as *const () as usize,
    );
    let _ = install(
        command,
        "setImageblockWidth:height:",
        sel!(setImageblockWidth:height:),
        replacement_indirect_set_imageblock as *const () as usize,
    );
    let _ = install(
        command,
        "reset",
        sel!(reset),
        replacement_indirect_reset_command as *const () as usize,
    );
    let _ = install(
        command,
        "setThreadgroupMemoryLength:atIndex:",
        sel!(setThreadgroupMemoryLength:atIndex:),
        replacement_indirect_set_threadgroup_memory as *const () as usize,
    );
    let _ = install(
        command,
        "setKernelBuffer:offset:attributeStride:atIndex:",
        sel!(setKernelBuffer:offset:attributeStride:atIndex:),
        replacement_indirect_compute_set_kernel_buffer_stride as *const () as usize,
    );
    let _ = install(
        command,
        "setStageInRegion:",
        sel!(setStageInRegion:),
        replacement_indirect_set_stage_region as *const () as usize,
    );
}

pub(super) fn push_encoder_command(capturer: &mut Capturer, owner: usize, command: md::Command) {
    let stack = capturer.capture_stack();
    if let Some(pending) = capturer.pending.get_mut(&owner) {
        pending.commands.push(command);
        pending.command_stacks.push(stack);
    }
}

pub(super) fn with_encoder(encoder: *mut AnyObject, action: impl FnOnce(&mut Capturer, usize)) {
    state::observe(|capturer| {
        let Some(owner) = capturer.encoder_owner.get(&(encoder as usize)).copied() else {
            return;
        };
        action(capturer, owner);
    });
}

pub(super) fn resource_option(
    capturer: &mut Capturer,
    pointer: *mut AnyObject,
    kind: ObjectKind,
    label: &str,
) -> Option<lampas_core::ObjectId> {
    if pointer.is_null() {
        return None;
    }
    let id = capturer.lookup(pointer as usize, kind);
    if id.is_none() {
        capturer.note_blocker(format!(
            "Metal {label} used by a captured frame was not created through a captured call"
        ));
    }
    id
}

pub(super) fn nullable_resource(
    capturer: &mut Capturer,
    pointer: *mut AnyObject,
    kind: ObjectKind,
    label: &str,
) -> Result<Option<lampas_core::ObjectId>, ()> {
    if pointer.is_null() {
        return Ok(None);
    }
    match capturer.lookup(pointer as usize, kind) {
        Some(id) => Ok(Some(id)),
        None => {
            capturer.note_blocker(format!(
                "Metal {label} used by a captured frame was not created through a captured call"
            ));
            Err(())
        }
    }
}

pub(super) fn collect_descriptor_resources(
    descriptor: &md::AccelerationStructureDescriptor,
    out: &mut BTreeSet<lampas_core::ObjectId>,
) {
    match descriptor {
        md::AccelerationStructureDescriptor::Primitive(primitive) => {
            for geometry in &primitive.geometries {
                if let Some(slice) = geometry.primitive_data_buffer {
                    out.insert(slice.buffer);
                }
                match &geometry.geometry {
                    md::GeometryKind::Triangles(triangles) => {
                        for slice in &triangles.vertex_buffers {
                            out.insert(slice.buffer);
                        }
                        for slice in [triangles.index_buffer, triangles.transformation_matrix]
                            .into_iter()
                            .flatten()
                        {
                            out.insert(slice.buffer);
                        }
                    }
                    md::GeometryKind::BoundingBoxes(boxes) => {
                        for slice in &boxes.bounding_box_buffers {
                            out.insert(slice.buffer);
                        }
                    }
                }
            }
        }
        md::AccelerationStructureDescriptor::Instance(instance) => {
            if let Some(slice) = instance.instance_descriptor_buffer {
                out.insert(slice.buffer);
            }
            if let md::InstanceCount::Indirect {
                buffer: Some(slice),
                ..
            } = &instance.count
            {
                out.insert(slice.buffer);
            }
            if let Some(motion) = &instance.motion_transforms {
                if let Some(slice) = motion.buffer {
                    out.insert(slice.buffer);
                }
                if let Some(slice) = motion.count_buffer {
                    out.insert(slice.buffer);
                }
            }
            for structure in &instance.instanced_acceleration_structures {
                out.insert(*structure);
            }
            for structure in instance.resource_structures.values() {
                out.insert(*structure);
            }
        }
    }
}

pub(super) fn collect_resource_ids(
    command: &md::Command,
    out: &mut BTreeSet<lampas_core::ObjectId>,
) {
    match command {
        md::Command::BeginRenderPass(desc) => {
            for attachment in desc.color_attachments.iter().flatten() {
                out.insert(attachment.texture);
                if let Some(resolve) = attachment.resolve_texture {
                    out.insert(resolve);
                }
            }
            if let Some(attachment) = &desc.depth_attachment {
                out.insert(attachment.texture);
                if let Some(resolve) = attachment.resolve_texture {
                    out.insert(resolve);
                }
            }
            if let Some(attachment) = &desc.stencil_attachment {
                out.insert(attachment.texture);
                if let Some(resolve) = attachment.resolve_texture {
                    out.insert(resolve);
                }
            }
            if let Some(buffer) = desc.visibility_result_buffer {
                out.insert(buffer);
            }
        }
        md::Command::SetVertexBuffer {
            resource: Some(resource),
            ..
        }
        | md::Command::SetFragmentBuffer {
            resource: Some(resource),
            ..
        }
        | md::Command::SetObjectBuffer {
            resource: Some(resource),
            ..
        }
        | md::Command::SetMeshBuffer {
            resource: Some(resource),
            ..
        }
        | md::Command::SetTileBuffer {
            resource: Some(resource),
            ..
        }
        | md::Command::SetComputeBuffer {
            resource: Some(resource),
            ..
        } => {
            out.insert(*resource);
        }
        md::Command::SetRenderAccelerationStructure {
            acceleration_structure: Some(resource),
            ..
        }
        | md::Command::SetComputeAccelerationStructure {
            acceleration_structure: Some(resource),
            ..
        }
        | md::Command::SetRenderVisibleFunctionTable {
            table: Some(resource),
            ..
        }
        | md::Command::SetRenderIntersectionFunctionTable {
            table: Some(resource),
            ..
        }
        | md::Command::SetComputeVisibleFunctionTable {
            table: Some(resource),
            ..
        }
        | md::Command::SetComputeIntersectionFunctionTable {
            table: Some(resource),
            ..
        } => {
            out.insert(*resource);
        }
        md::Command::SetVertexTexture {
            texture: Some(texture),
            ..
        }
        | md::Command::SetFragmentTexture {
            texture: Some(texture),
            ..
        }
        | md::Command::SetObjectTexture {
            texture: Some(texture),
            ..
        }
        | md::Command::SetMeshTexture {
            texture: Some(texture),
            ..
        }
        | md::Command::SetTileTexture {
            texture: Some(texture),
            ..
        }
        | md::Command::SetComputeTexture {
            texture: Some(texture),
            ..
        } => {
            out.insert(*texture);
        }
        md::Command::DrawIndexedPrimitives(draw) => {
            if let Some(buffer) = draw.index_buffer {
                out.insert(buffer);
            }
        }
        md::Command::DrawPatches(draw) => {
            if let Some(buffer) = draw.patch_index_buffer {
                out.insert(buffer);
            }
            if draw.tessellation_factor_buffer != lampas_core::ObjectId::NONE {
                out.insert(draw.tessellation_factor_buffer);
            }
        }
        md::Command::DrawIndexedPatches(draw) => {
            if let Some(buffer) = draw.patch_index_buffer {
                out.insert(buffer);
            }
            if draw.control_point_index_buffer != lampas_core::ObjectId::NONE {
                out.insert(draw.control_point_index_buffer);
            }
            if draw.tessellation_factor_buffer != lampas_core::ObjectId::NONE {
                out.insert(draw.tessellation_factor_buffer);
            }
        }
        md::Command::CopyBufferToBuffer {
            source,
            destination,
            ..
        } => {
            out.insert(*source);
            out.insert(*destination);
        }
        md::Command::CopyTextureToTexture {
            source,
            destination,
            ..
        }
        | md::Command::CopyTextureWhole {
            source,
            destination,
        }
        | md::Command::CopyTextureSlices {
            source,
            destination,
            ..
        } => {
            out.insert(*source);
            out.insert(*destination);
        }
        md::Command::CopyTextureToBuffer {
            source,
            destination,
            ..
        } => {
            out.insert(*source);
            out.insert(*destination);
        }
        md::Command::CopyBufferToTexture {
            source,
            destination,
            ..
        } => {
            out.insert(*source);
            out.insert(*destination);
        }
        md::Command::GenerateMipmaps { texture } => {
            out.insert(*texture);
        }
        md::Command::FillBuffer { buffer, .. } => {
            out.insert(*buffer);
        }
        md::Command::DrawPrimitivesIndirect {
            indirect_buffer, ..
        } => {
            out.insert(*indirect_buffer);
        }
        md::Command::DrawIndexedPrimitivesIndirect {
            index_buffer,
            indirect_buffer,
            ..
        } => {
            if let Some(buffer) = index_buffer {
                out.insert(*buffer);
            }
            out.insert(*indirect_buffer);
        }
        md::Command::DispatchThreadgroupsIndirect {
            indirect_buffer, ..
        } => {
            out.insert(*indirect_buffer);
        }
        md::Command::ExecuteIndirect { buffer, range } => {
            out.insert(*buffer);
            if let md::IndirectRange::Buffer {
                buffer: range_buffer,
                ..
            } = range
            {
                out.insert(*range_buffer);
            }
        }
        md::Command::DispatchNetwork { intermediates_heap } => {
            out.insert(*intermediates_heap);
        }
        md::Command::CopyTensor {
            source,
            destination,
            ..
        } => {
            out.insert(*source);
            out.insert(*destination);
        }
        md::Command::SetArgumentTableState { state, .. } => {
            for (_, binding) in &state.buffers {
                match binding {
                    md::ArgumentBufferBinding::Cleared => {}
                    md::ArgumentBufferBinding::Resource { resource }
                    | md::ArgumentBufferBinding::Address {
                        buffer: resource, ..
                    } => {
                        out.insert(*resource);
                    }
                }
            }
            for (_, texture) in &state.textures {
                if let Some(texture) = texture {
                    out.insert(*texture);
                }
            }
        }
        md::Command::DrawMeshThreadgroupsIndirect {
            indirect_buffer, ..
        }
        | md::Command::DispatchThreadsIndirect {
            indirect_buffer, ..
        } => {
            out.insert(*indirect_buffer);
        }
        md::Command::BuildAccelerationStructure {
            destination,
            descriptor,
            scratch_buffer,
            ..
        } => {
            out.insert(*destination);
            out.insert(*scratch_buffer);
            collect_descriptor_resources(descriptor, out);
        }
        md::Command::RefitAccelerationStructure {
            source,
            descriptor,
            destination,
            scratch_buffer,
            ..
        } => {
            out.insert(*source);
            if let Some(destination) = destination {
                out.insert(*destination);
            }
            if let Some(scratch_buffer) = scratch_buffer {
                out.insert(*scratch_buffer);
            }
            collect_descriptor_resources(descriptor, out);
        }
        md::Command::CopyAccelerationStructure {
            source,
            destination,
        }
        | md::Command::CopyAndCompactAccelerationStructure {
            source,
            destination,
        } => {
            out.insert(*source);
            out.insert(*destination);
        }
        md::Command::WriteCompactedAccelerationStructureSize {
            acceleration_structure,
            buffer,
            ..
        } => {
            out.insert(*acceleration_structure);
            out.insert(*buffer);
        }
        md::Command::MemoryBarrier(barrier) => {
            for resource in &barrier.resources {
                out.insert(*resource);
            }
        }
        _ => {}
    }
}

pub(super) fn collect_indirect_resources(
    command: &md::IndirectCommand,
    out: &mut BTreeSet<lampas_core::ObjectId>,
) {
    match command {
        md::IndirectCommand::Render(command) => match command {
            md::IndirectRenderCommand::SetVertexBuffer {
                resource: Some(resource),
                ..
            }
            | md::IndirectRenderCommand::SetFragmentBuffer {
                resource: Some(resource),
                ..
            }
            | md::IndirectRenderCommand::SetObjectBuffer {
                resource: Some(resource),
                ..
            }
            | md::IndirectRenderCommand::SetMeshBuffer {
                resource: Some(resource),
                ..
            } => {
                out.insert(*resource);
            }
            md::IndirectRenderCommand::DrawIndexedPrimitives(draw) => {
                if let Some(buffer) = draw.index_buffer {
                    out.insert(buffer);
                }
            }
            _ => {}
        },
        md::IndirectCommand::Compute(command) => {
            if let md::IndirectComputeCommand::SetKernelBuffer {
                resource: Some(resource),
                ..
            } = command
            {
                out.insert(*resource);
            }
        }
    }
}

fn unix_seconds() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

#[repr(C)]
struct Interpose {
    replacement: unsafe extern "C-unwind" fn() -> *mut AnyObject,
    replacee: unsafe extern "C" fn() -> *mut AnyObject,
}

unsafe extern "C" {
    fn MTLCreateSystemDefaultDevice() -> *mut AnyObject;
}

#[used]
#[unsafe(link_section = "__DATA,__interpose")]
static INTERPOSE_DEFAULT_DEVICE: Interpose = Interpose {
    replacement: lampas_create_system_default_device,
    replacee: MTLCreateSystemDefaultDevice,
};

unsafe extern "C-unwind" fn lampas_create_system_default_device() -> *mut AnyObject {
    let symbol = unsafe { libc::dlsym(libc::RTLD_NEXT, c"MTLCreateSystemDefaultDevice".as_ptr()) };
    if symbol.is_null() {
        unsafe { libc::abort() };
    }
    let call: unsafe extern "C-unwind" fn() -> *mut AnyObject =
        unsafe { std::mem::transmute(symbol) };
    let device = unsafe { call() };
    if !device.is_null() && state::state().is_some() {
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            install_device(device);
            state::observe(|capturer| {
                if capturer.device_ptr == 0 {
                    capturer.device_ptr = device as usize;
                    let (name, registry_id) = metadata::device_info(device);
                    capturer.record(md::Record::CaptureInfo(md::CaptureInfo {
                        tool_version: lampas_core::VERSION.to_owned(),
                        executable: std::env::args().next().unwrap_or_default(),
                        started_unix_seconds: unix_seconds(),
                        process_id: std::process::id(),
                    }));
                    capturer.record(md::Record::CaptureEnvironment(
                        lampas_core::CaptureEnvironment::current(),
                    ));
                    capturer.record(md::Record::Device(md::DeviceInfo { name, registry_id }));
                }
            });
        }));
        if outcome.is_err() {
            state::fail_all("Metal capture device interception panicked");
        }
    }
    device
}

unsafe extern "C-unwind" fn replacement_new_command_queue(
    this: *mut AnyObject,
    sel: Sel,
) -> *mut AnyObject {
    let call = original!(
        "newCommandQueue",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel) -> *mut AnyObject
    );
    let result = unsafe { call(this, sel) };
    if !result.is_null() {
        install_queue(result);
    }
    result
}

unsafe extern "C-unwind" fn replacement_new_command_queue_count(
    this: *mut AnyObject,
    sel: Sel,
    count: usize,
) -> *mut AnyObject {
    let call = original!(
        "newCommandQueueWithMaxCommandBufferCount:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, usize) -> *mut AnyObject
    );
    let result = unsafe { call(this, sel, count) };
    if !result.is_null() {
        install_queue(result);
    }
    result
}

unsafe extern "C-unwind" fn replacement_new_buffer(
    this: *mut AnyObject,
    sel: Sel,
    length: usize,
    options: usize,
) -> *mut AnyObject {
    let call = original!(
        "newBufferWithLength:options:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, usize, usize) -> *mut AnyObject
    );
    let result = unsafe { call(this, sel, length, options) };
    if !result.is_null() {
        state::observe(|capturer| {
            let desc = metadata::buffer_desc(result);
            metadata::register_buffer(capturer, result, desc.length, desc.options);
        });
    }
    result
}

unsafe extern "C-unwind" fn replacement_new_buffer_bytes(
    this: *mut AnyObject,
    sel: Sel,
    bytes: *const c_void,
    length: usize,
    options: usize,
) -> *mut AnyObject {
    let call = original!(
        "newBufferWithBytes:length:options:",
        this,
        unsafe extern "C-unwind" fn(
            *mut AnyObject,
            Sel,
            *const c_void,
            usize,
            usize,
        ) -> *mut AnyObject
    );
    let result = unsafe { call(this, sel, bytes, length, options) };
    if !result.is_null() {
        state::observe(|capturer| {
            let desc = metadata::buffer_desc(result);
            metadata::register_buffer(capturer, result, desc.length, desc.options);
        });
    }
    result
}

unsafe extern "C-unwind" fn replacement_new_texture(
    this: *mut AnyObject,
    sel: Sel,
    descriptor: *mut AnyObject,
) -> *mut AnyObject {
    let call = original!(
        "newTextureWithDescriptor:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject) -> *mut AnyObject
    );
    let mut restore_storage = None;
    if !descriptor.is_null() && state::state().is_some() {
        let descriptor = unsafe { &*(descriptor as *const MTLTextureDescriptor) };
        if descriptor.sampleCount() > 1 {
            restore_storage = Some(descriptor.storageMode());
            descriptor.setStorageMode(MTLStorageMode::Shared);
        }
    }
    let result = unsafe { call(this, sel, descriptor) };
    if let Some(storage) = restore_storage
        && !descriptor.is_null()
    {
        let descriptor = unsafe { &*(descriptor as *const MTLTextureDescriptor) };
        descriptor.setStorageMode(storage);
    }
    if !result.is_null() {
        state::observe(|capturer| {
            metadata::register_texture(capturer, result);
        });
    }
    result
}

unsafe extern "C-unwind" fn replacement_new_indirect_command_buffer(
    this: *mut AnyObject,
    sel: Sel,
    descriptor: *mut AnyObject,
    max_command_count: usize,
    options: usize,
) -> *mut AnyObject {
    let call = original!(
        "newIndirectCommandBufferWithDescriptor:maxCommandCount:options:",
        this,
        unsafe extern "C-unwind" fn(
            *mut AnyObject,
            Sel,
            *mut AnyObject,
            usize,
            usize,
        ) -> *mut AnyObject
    );
    let result = unsafe { call(this, sel, descriptor, max_command_count, options) };
    if !result.is_null() {
        state::observe(|capturer| {
            let count = u32::try_from(max_command_count).unwrap_or(u32::MAX);
            let desc = if descriptor.is_null() {
                md::IndirectCommandBufferDesc {
                    command_types: 0,
                    inherit_pipeline_state: false,
                    inherit_buffers: false,
                    inherit_depth_stencil_state: false,
                    inherit_depth_bias: false,
                    inherit_depth_clip_mode: false,
                    inherit_cull_mode: false,
                    inherit_front_facing_winding: false,
                    inherit_triangle_fill_mode: false,
                    max_command_count: count,
                    max_vertex_buffer_bind_count: 0,
                    max_fragment_buffer_bind_count: 0,
                    max_kernel_buffer_bind_count: 0,
                    max_kernel_threadgroup_memory_bind_count: 0,
                    max_object_buffer_bind_count: 0,
                    max_mesh_buffer_bind_count: 0,
                    max_object_threadgroup_memory_bind_count: 0,
                    support_ray_tracing: false,
                    support_dynamic_attribute_stride: false,
                    support_color_attachment_mapping: false,
                    options: options as u64,
                }
            } else {
                metadata::indirect_command_buffer_desc(descriptor, count, options as u64)
            };
            metadata::register_indirect_command_buffer(capturer, result, desc);
        });
        install_indirect_command_buffer(result);
    }
    result
}

fn error_details(error: *mut *mut AnyObject) -> Option<(String, String)> {
    if error.is_null() {
        return None;
    }
    let value = unsafe { *error };
    if value.is_null() {
        return None;
    }
    let error = unsafe { &*(value as *const NSError) };
    Some((
        error.code().to_string(),
        error.localizedDescription().to_string(),
    ))
}

fn note_diagnostic(capturer: &mut state::Capturer, id: String, message: String) {
    capturer.record(md::Record::Diagnostic(lampas_model::DiagnosticMessage {
        frame: capturer.frame_capture.as_ref().map(|active| active.frame),
        event: None,
        recording: None,
        command: None,
        severity: lampas_model::DiagnosticSeverity::Error,
        category: "metal-api".to_owned(),
        id,
        message,
    }));
}

fn note_error(capturer: &mut state::Capturer, error: *mut *mut AnyObject) {
    let Some((id, message)) = error_details(error) else {
        return;
    };
    note_diagnostic(capturer, id, message);
}

fn note_ns_error(capturer: &mut state::Capturer, error: *mut NSError) {
    if error.is_null() {
        return;
    }
    let error = unsafe { &*error };
    note_diagnostic(
        capturer,
        error.code().to_string(),
        error.localizedDescription().to_string(),
    );
}

unsafe extern "C-unwind" fn replacement_new_library_source(
    this: *mut AnyObject,
    sel: Sel,
    source: *mut AnyObject,
    options: *mut AnyObject,
    error: *mut *mut AnyObject,
) -> *mut AnyObject {
    let call = original!(
        "newLibraryWithSource:options:error:",
        this,
        unsafe extern "C-unwind" fn(
            *mut AnyObject,
            Sel,
            *mut AnyObject,
            *mut AnyObject,
            *mut *mut AnyObject,
        ) -> *mut AnyObject
    );
    let result = unsafe { call(this, sel, source, options, error) };
    if result.is_null() {
        state::observe(|capturer| note_error(capturer, error));
    }
    if !result.is_null() {
        let text = unsafe { metadata::nsstring(source) }.to_string();
        state::observe(|capturer| {
            let captured = match metadata::compile_options_capture(capturer, options) {
                Ok(captured) => captured,
                Err(message) => {
                    capturer.note_blocker(message);
                    metadata::CompileOptionsCapture {
                        dynamic_libraries: Vec::new(),
                        compile_options: md::CompileOptions::default(),
                    }
                }
            };
            metadata::register_library(
                capturer,
                result,
                true,
                text.into_bytes(),
                captured.dynamic_libraries,
                captured.compile_options,
            );
        });
        install_library(result);
    }
    result
}

type DeviceLibraryCompletion = RcBlock<dyn Fn(*mut ProtocolObject<dyn MTLLibrary>, *mut NSError)>;

unsafe extern "C-unwind" fn replacement_new_library_source_async(
    this: *mut AnyObject,
    sel: Sel,
    source: *mut AnyObject,
    options: *mut AnyObject,
    completion: *mut c_void,
) {
    let call = original!(
        "newLibraryWithSource:options:completionHandler:",
        this,
        unsafe extern "C-unwind" fn(
            *mut AnyObject,
            Sel,
            *mut AnyObject,
            *mut AnyObject,
            *mut c_void,
        )
    );
    let text = unsafe { metadata::nsstring(source) }.to_string();
    let mut captured = None;
    state::observe(|capturer| {
        captured = Some(match metadata::compile_options_capture(capturer, options) {
            Ok(captured) => captured,
            Err(message) => {
                capturer.note_blocker(message);
                metadata::CompileOptionsCapture {
                    dynamic_libraries: Vec::new(),
                    compile_options: md::CompileOptions::default(),
                }
            }
        });
    });
    let Some(original) = (unsafe {
        RcBlock::copy(
            completion as *mut DynBlock<dyn Fn(*mut ProtocolObject<dyn MTLLibrary>, *mut NSError)>,
        )
    }) else {
        unsafe { call(this, sel, source, options, completion) };
        return;
    };
    let wrapper: DeviceLibraryCompletion = RcBlock::new(
        move |result: *mut ProtocolObject<dyn MTLLibrary>, error: *mut NSError| {
            if result.is_null() {
                state::observe(|capturer| note_ns_error(capturer, error));
            } else {
                let pointer = result as *mut AnyObject;
                let data = text.clone().into_bytes();
                let dynamic_libraries = captured
                    .as_ref()
                    .map(|capture| capture.dynamic_libraries.clone())
                    .unwrap_or_default();
                let compile_options = captured
                    .as_ref()
                    .map(|capture| capture.compile_options.clone())
                    .unwrap_or_default();
                state::observe(|capturer| {
                    metadata::register_library(
                        capturer,
                        pointer,
                        true,
                        data,
                        dynamic_libraries,
                        compile_options,
                    );
                });
                install_library(pointer);
            }
            original.call((result, error));
        },
    );
    unsafe {
        call(
            this,
            sel,
            source,
            options,
            RcBlock::as_ptr(&wrapper) as *mut c_void,
        )
    };
}

unsafe extern "C-unwind" fn replacement_new_library_url(
    this: *mut AnyObject,
    sel: Sel,
    url: *mut AnyObject,
    error: *mut *mut AnyObject,
) -> *mut AnyObject {
    let call = original!(
        "newLibraryWithURL:error:",
        this,
        unsafe extern "C-unwind" fn(
            *mut AnyObject,
            Sel,
            *mut AnyObject,
            *mut *mut AnyObject,
        ) -> *mut AnyObject
    );
    let result = unsafe { call(this, sel, url, error) };
    if result.is_null() {
        state::observe(|capturer| note_error(capturer, error));
    }
    if !result.is_null() {
        let path = unsafe { &*(url as *const NSURL) }
            .path()
            .map(|path| path.to_string());
        let data = path.and_then(|path| std::fs::read(path).ok());
        state::observe(|capturer| match data {
            Some(data) => {
                metadata::register_library(
                    capturer,
                    result,
                    false,
                    data,
                    Vec::new(),
                    md::CompileOptions::default(),
                );
            }
            None => capturer
                .note_blocker("Metal library was loaded from a URL whose bytes could not be read"),
        });
        install_library(result);
    }
    result
}

unsafe extern "C-unwind" fn replacement_new_dynamic_library(
    this: *mut AnyObject,
    sel: Sel,
    library: *mut AnyObject,
    error: *mut *mut AnyObject,
) -> *mut AnyObject {
    let call = original!(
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
    if result.is_null() {
        state::observe(|capturer| note_error(capturer, error));
    }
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

unsafe extern "C-unwind" fn replacement_new_dynamic_library_url(
    this: *mut AnyObject,
    sel: Sel,
    url: *mut AnyObject,
    error: *mut *mut AnyObject,
) -> *mut AnyObject {
    let call = original!(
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
    if result.is_null() {
        state::observe(|capturer| note_error(capturer, error));
    }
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

unsafe extern "C-unwind" fn replacement_new_default_library(
    this: *mut AnyObject,
    sel: Sel,
) -> *mut AnyObject {
    let call = original!(
        "newDefaultLibrary",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel) -> *mut AnyObject
    );
    let result = unsafe { call(this, sel) };
    if !result.is_null() {
        state::observe(|capturer| match metadata::default_library_data(None) {
            Ok(data) => {
                metadata::register_library(
                    capturer,
                    result,
                    false,
                    data,
                    Vec::new(),
                    md::CompileOptions::default(),
                );
            }
            Err(message) => capturer.note_blocker(message),
        });
        install_library(result);
    }
    result
}

unsafe extern "C-unwind" fn replacement_new_default_library_bundle(
    this: *mut AnyObject,
    sel: Sel,
    bundle: *mut AnyObject,
    error: *mut *mut AnyObject,
) -> *mut AnyObject {
    let call = original!(
        "newDefaultLibraryWithBundle:error:",
        this,
        unsafe extern "C-unwind" fn(
            *mut AnyObject,
            Sel,
            *mut AnyObject,
            *mut *mut AnyObject,
        ) -> *mut AnyObject
    );
    let result = unsafe { call(this, sel, bundle, error) };
    if result.is_null() {
        state::observe(|capturer| note_error(capturer, error));
    }
    if !result.is_null() {
        state::observe(
            |capturer| match metadata::default_library_data(Some(bundle)) {
                Ok(data) => {
                    metadata::register_library(
                        capturer,
                        result,
                        false,
                        data,
                        Vec::new(),
                        md::CompileOptions::default(),
                    );
                }
                Err(message) => capturer.note_blocker(message),
            },
        );
        install_library(result);
    }
    result
}

unsafe extern "C-unwind" fn replacement_new_render_pipeline(
    this: *mut AnyObject,
    sel: Sel,
    descriptor: *mut AnyObject,
    error: *mut *mut AnyObject,
) -> *mut AnyObject {
    let call = original!(
        "newRenderPipelineStateWithDescriptor:error:",
        this,
        unsafe extern "C-unwind" fn(
            *mut AnyObject,
            Sel,
            *mut AnyObject,
            *mut *mut AnyObject,
        ) -> *mut AnyObject
    );
    let result = unsafe { call(this, sel, descriptor, error) };
    if result.is_null() {
        state::observe(|capturer| note_error(capturer, error));
    }
    if !result.is_null() {
        state::observe(
            |capturer| match metadata::render_pipeline_desc(capturer, descriptor) {
                Ok(desc) => {
                    let id = metadata::register_render_pipeline(capturer, result, desc);
                    match metadata::render_pipeline_linking_desc(capturer, descriptor) {
                        Ok(Some(linking)) => {
                            metadata::register_pipeline_linking(capturer, id, linking);
                        }
                        Ok(None) => {}
                        Err(message) => capturer.note_blocker(format!(
                            "Metal render pipeline linking is not captured: {message}"
                        )),
                    }
                }
                Err(message) => {
                    capturer
                        .note_blocker(format!("Metal render pipeline is not captured: {message}"));
                }
            },
        );
        install_render_pipeline_state(result);
    }
    result
}

unsafe extern "C-unwind" fn replacement_new_render_pipeline_reflection(
    this: *mut AnyObject,
    sel: Sel,
    descriptor: *mut AnyObject,
    options: usize,
    reflection: *mut *mut AnyObject,
    error: *mut *mut AnyObject,
) -> *mut AnyObject {
    let call = original!(
        "newRenderPipelineStateWithDescriptor:options:reflection:error:",
        this,
        unsafe extern "C-unwind" fn(
            *mut AnyObject,
            Sel,
            *mut AnyObject,
            usize,
            *mut *mut AnyObject,
            *mut *mut AnyObject,
        ) -> *mut AnyObject
    );
    let result = unsafe { call(this, sel, descriptor, options, reflection, error) };
    if result.is_null() {
        state::observe(|capturer| note_error(capturer, error));
    }
    if !result.is_null() {
        state::observe(
            |capturer| match metadata::render_pipeline_desc(capturer, descriptor) {
                Ok(desc) => {
                    let id = metadata::register_render_pipeline(capturer, result, desc);
                    match metadata::render_pipeline_linking_desc(capturer, descriptor) {
                        Ok(Some(linking)) => {
                            metadata::register_pipeline_linking(capturer, id, linking);
                        }
                        Ok(None) => {}
                        Err(message) => capturer.note_blocker(format!(
                            "Metal render pipeline linking is not captured: {message}"
                        )),
                    }
                }
                Err(message) => {
                    capturer
                        .note_blocker(format!("Metal render pipeline is not captured: {message}"));
                }
            },
        );
        install_render_pipeline_state(result);
    }
    result
}

unsafe extern "C-unwind" fn replacement_new_mesh_render_pipeline(
    this: *mut AnyObject,
    sel: Sel,
    descriptor: *mut AnyObject,
    options: usize,
    reflection: *mut *mut AnyObject,
    error: *mut *mut AnyObject,
) -> *mut AnyObject {
    let call = original!(
        "newRenderPipelineStateWithMeshDescriptor:options:reflection:error:",
        this,
        unsafe extern "C-unwind" fn(
            *mut AnyObject,
            Sel,
            *mut AnyObject,
            usize,
            *mut *mut AnyObject,
            *mut *mut AnyObject,
        ) -> *mut AnyObject
    );
    let result = unsafe { call(this, sel, descriptor, options, reflection, error) };
    if result.is_null() {
        state::observe(|capturer| note_error(capturer, error));
    }
    if !result.is_null() {
        state::observe(|capturer| {
            match metadata::mesh_render_pipeline_desc(capturer, descriptor) {
                Ok(desc) => {
                    let id = metadata::register_render_pipeline(capturer, result, desc);
                    match metadata::mesh_render_pipeline_linking_desc(capturer, descriptor) {
                        Ok(Some(linking)) => {
                            metadata::register_pipeline_linking(capturer, id, linking);
                        }
                        Ok(None) => {}
                        Err(message) => capturer.note_blocker(format!(
                            "Metal mesh render pipeline linking is not captured: {message}"
                        )),
                    }
                }
                Err(message) => {
                    capturer.note_blocker(format!(
                        "Metal mesh render pipeline is not captured: {message}"
                    ));
                }
            }
        });
        install_render_pipeline_state(result);
    }
    result
}

unsafe extern "C-unwind" fn replacement_new_tile_render_pipeline(
    this: *mut AnyObject,
    sel: Sel,
    descriptor: *mut AnyObject,
    options: usize,
    reflection: *mut *mut AnyObject,
    error: *mut *mut AnyObject,
) -> *mut AnyObject {
    let call = original!(
        "newRenderPipelineStateWithTileDescriptor:options:reflection:error:",
        this,
        unsafe extern "C-unwind" fn(
            *mut AnyObject,
            Sel,
            *mut AnyObject,
            usize,
            *mut *mut AnyObject,
            *mut *mut AnyObject,
        ) -> *mut AnyObject
    );
    let result = unsafe { call(this, sel, descriptor, options, reflection, error) };
    if result.is_null() {
        state::observe(|capturer| note_error(capturer, error));
    }
    if !result.is_null() {
        state::observe(|capturer| {
            match metadata::tile_render_pipeline_desc(capturer, descriptor) {
                Ok(desc) => {
                    let id = metadata::register_render_pipeline(capturer, result, desc);
                    match metadata::tile_render_pipeline_linking_desc(capturer, descriptor) {
                        Ok(Some(linking)) => {
                            metadata::register_pipeline_linking(capturer, id, linking);
                        }
                        Ok(None) => {}
                        Err(message) => capturer.note_blocker(format!(
                            "Metal tile render pipeline linking is not captured: {message}"
                        )),
                    }
                }
                Err(message) => {
                    capturer.note_blocker(format!(
                        "Metal tile render pipeline is not captured: {message}"
                    ));
                }
            }
        });
        install_render_pipeline_state(result);
    }
    result
}

unsafe extern "C-unwind" fn replacement_new_compute_pipeline(
    this: *mut AnyObject,
    sel: Sel,
    function: *mut AnyObject,
    error: *mut *mut AnyObject,
) -> *mut AnyObject {
    let call = original!(
        "newComputePipelineStateWithFunction:error:",
        this,
        unsafe extern "C-unwind" fn(
            *mut AnyObject,
            Sel,
            *mut AnyObject,
            *mut *mut AnyObject,
        ) -> *mut AnyObject
    );
    let result = unsafe { call(this, sel, function, error) };
    if result.is_null() {
        state::observe(|capturer| note_error(capturer, error));
    }
    if !result.is_null() {
        state::observe(|capturer| {
            if let Some(function_id) = metadata::function_id(capturer, function) {
                metadata::register_compute_pipeline(capturer, result, function_id);
            } else {
                capturer.note_blocker(
                    "Metal compute pipeline function is not captured by the Metal backend yet",
                );
            }
        });
        install_compute_pipeline_state(result);
    }
    result
}

unsafe extern "C-unwind" fn replacement_new_compute_pipeline_reflection(
    this: *mut AnyObject,
    sel: Sel,
    function: *mut AnyObject,
    options: usize,
    reflection: *mut *mut AnyObject,
    error: *mut *mut AnyObject,
) -> *mut AnyObject {
    let call = original!(
        "newComputePipelineStateWithFunction:options:reflection:error:",
        this,
        unsafe extern "C-unwind" fn(
            *mut AnyObject,
            Sel,
            *mut AnyObject,
            usize,
            *mut *mut AnyObject,
            *mut *mut AnyObject,
        ) -> *mut AnyObject
    );
    let result = unsafe { call(this, sel, function, options, reflection, error) };
    if result.is_null() {
        state::observe(|capturer| note_error(capturer, error));
    }
    if !result.is_null() {
        state::observe(|capturer| {
            if let Some(function_id) = metadata::function_id(capturer, function) {
                metadata::register_compute_pipeline(capturer, result, function_id);
            } else {
                capturer.note_blocker(
                    "Metal compute pipeline function is not captured by the Metal backend yet",
                );
            }
        });
        install_compute_pipeline_state(result);
    }
    result
}

unsafe extern "C-unwind" fn replacement_new_compute_pipeline_descriptor(
    this: *mut AnyObject,
    sel: Sel,
    descriptor: *mut AnyObject,
    options: usize,
    reflection: *mut *mut AnyObject,
    error: *mut *mut AnyObject,
) -> *mut AnyObject {
    let call = original!(
        "newComputePipelineStateWithDescriptor:options:reflection:error:",
        this,
        unsafe extern "C-unwind" fn(
            *mut AnyObject,
            Sel,
            *mut AnyObject,
            usize,
            *mut *mut AnyObject,
            *mut *mut AnyObject,
        ) -> *mut AnyObject
    );
    let result = unsafe { call(this, sel, descriptor, options, reflection, error) };
    if result.is_null() {
        state::observe(|capturer| note_error(capturer, error));
    }
    if !result.is_null() {
        state::observe(|capturer| {
            match metadata::compute_pipeline_capture(capturer, descriptor, result) {
                Ok(()) => {}
                Err(message) => {
                    capturer
                        .note_blocker(format!("Metal compute pipeline is not captured: {message}"));
                }
            }
        });
        install_compute_pipeline_state(result);
    }
    result
}

unsafe extern "C-unwind" fn replacement_compute_pipeline_additional_binary(
    this: *mut AnyObject,
    sel: Sel,
    functions: *mut AnyObject,
    error: *mut *mut AnyObject,
) -> *mut AnyObject {
    let call = original!(
        "newComputePipelineStateWithAdditionalBinaryFunctions:error:",
        this,
        unsafe extern "C-unwind" fn(
            *mut AnyObject,
            Sel,
            *mut AnyObject,
            *mut *mut AnyObject,
        ) -> *mut AnyObject
    );
    let result = unsafe { call(this, sel, functions, error) };
    if result.is_null() {
        state::observe(|capturer| note_error(capturer, error));
    }
    if !result.is_null() {
        state::observe(|capturer| {
            match metadata::compute_binary_pipeline_capture(capturer, this, result, functions) {
                Ok(()) => {}
                Err(message) => {
                    capturer.note_blocker(format!(
                        "Metal compute pipeline additional binary functions are not captured: {message}"
                    ));
                }
            }
        });
        install_compute_pipeline_state(result);
    }
    result
}

unsafe extern "C-unwind" fn replacement_render_pipeline_additional_binary(
    this: *mut AnyObject,
    sel: Sel,
    descriptor: *mut AnyObject,
    error: *mut *mut AnyObject,
) -> *mut AnyObject {
    let call = original!(
        "newRenderPipelineStateWithAdditionalBinaryFunctions:error:",
        this,
        unsafe extern "C-unwind" fn(
            *mut AnyObject,
            Sel,
            *mut AnyObject,
            *mut *mut AnyObject,
        ) -> *mut AnyObject
    );
    let result = unsafe { call(this, sel, descriptor, error) };
    if result.is_null() {
        state::observe(|capturer| note_error(capturer, error));
    }
    if !result.is_null() {
        state::observe(|capturer| {
            match metadata::render_binary_pipeline_capture(capturer, this, result, descriptor) {
                Ok(()) => {}
                Err(message) => {
                    capturer.note_blocker(format!(
                        "Metal render pipeline additional binary functions are not captured: {message}"
                    ));
                }
            }
        });
        install_render_pipeline_state(result);
    }
    result
}

unsafe extern "C-unwind" fn replacement_new_depth_stencil(
    this: *mut AnyObject,
    sel: Sel,
    descriptor: *mut AnyObject,
) -> *mut AnyObject {
    let call = original!(
        "newDepthStencilStateWithDescriptor:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject) -> *mut AnyObject
    );
    let result = unsafe { call(this, sel, descriptor) };
    if !result.is_null() {
        state::observe(|capturer| {
            let desc = metadata::depth_stencil_desc(descriptor);
            metadata::register_depth_stencil(capturer, result, desc);
        });
    }
    result
}

unsafe extern "C-unwind" fn replacement_new_sampler(
    this: *mut AnyObject,
    sel: Sel,
    descriptor: *mut AnyObject,
) -> *mut AnyObject {
    let call = original!(
        "newSamplerStateWithDescriptor:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject) -> *mut AnyObject
    );
    let result = unsafe { call(this, sel, descriptor) };
    if !result.is_null() {
        state::observe(|capturer| {
            let desc = metadata::sampler_desc(descriptor);
            metadata::register_sampler(capturer, result, desc);
        });
    }
    result
}

unsafe extern "C-unwind" fn replacement_new_acceleration_structure_size(
    this: *mut AnyObject,
    sel: Sel,
    size: usize,
) -> *mut AnyObject {
    let call = original!(
        "newAccelerationStructureWithSize:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, usize) -> *mut AnyObject
    );
    let result = unsafe { call(this, sel, size) };
    if !result.is_null() {
        state::observe(|capturer| {
            metadata::register_acceleration_structure(
                capturer,
                result,
                md::AccelerationStructureDesc {
                    size: u64::try_from(size).unwrap_or(u64::MAX),
                    descriptor: None,
                },
            );
        });
    }
    result
}

unsafe extern "C-unwind" fn replacement_new_acceleration_structure_descriptor(
    this: *mut AnyObject,
    sel: Sel,
    descriptor: *mut AnyObject,
) -> *mut AnyObject {
    let call = original!(
        "newAccelerationStructureWithDescriptor:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject) -> *mut AnyObject
    );
    let result = unsafe { call(this, sel, descriptor) };
    if !result.is_null() {
        state::observe(|capturer| {
            let size = metadata::call_return_usize(result, sel!(size)).unwrap_or(0) as u64;
            let descriptor = metadata::acceleration_structure_descriptor(capturer, descriptor);
            metadata::register_acceleration_structure(
                capturer,
                result,
                md::AccelerationStructureDesc { size, descriptor },
            );
        });
    }
    result
}

unsafe extern "C-unwind" fn replacement_new_function(
    this: *mut AnyObject,
    sel: Sel,
    name: *mut AnyObject,
) -> *mut AnyObject {
    let call = original!(
        "newFunctionWithName:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject) -> *mut AnyObject
    );
    let result = unsafe { call(this, sel, name) };
    if !result.is_null() {
        let name = unsafe { metadata::nsstring(name) }.to_string();
        state::observe(|capturer| {
            if let Some(library) = capturer.lookup(this as usize, ObjectKind::Library) {
                metadata::register_library_function(capturer, result, library, name);
            } else {
                capturer.note_blocker("Metal function was created from an uncaptured library");
            }
        });
    }
    result
}

unsafe extern "C-unwind" fn replacement_new_function_constants(
    this: *mut AnyObject,
    sel: Sel,
    name: *mut AnyObject,
    values: *mut AnyObject,
    error: *mut *mut AnyObject,
) -> *mut AnyObject {
    let call = original!(
        "newFunctionWithName:constantValues:error:",
        this,
        unsafe extern "C-unwind" fn(
            *mut AnyObject,
            Sel,
            *mut AnyObject,
            *mut AnyObject,
            *mut *mut AnyObject,
        ) -> *mut AnyObject
    );
    let result = unsafe { call(this, sel, name, values, error) };
    if result.is_null() {
        state::observe(|capturer| note_error(capturer, error));
    }
    if !result.is_null() {
        let name = unsafe { metadata::nsstring(name) }.to_string();
        state::observe(|capturer| {
            if let Some(library) = capturer.lookup(this as usize, ObjectKind::Library) {
                if let Err(message) = metadata::register_function_with_constants(
                    capturer, result, library, name, values,
                ) {
                    capturer.note_blocker(message);
                }
            } else {
                capturer.note_blocker("Metal function was created from an uncaptured library");
            }
        });
    }
    result
}

unsafe extern "C-unwind" fn replacement_new_function_descriptor(
    this: *mut AnyObject,
    sel: Sel,
    descriptor: *mut AnyObject,
    error: *mut *mut AnyObject,
) -> *mut AnyObject {
    let call = original!(
        "newFunctionWithDescriptor:error:",
        this,
        unsafe extern "C-unwind" fn(
            *mut AnyObject,
            Sel,
            *mut AnyObject,
            *mut *mut AnyObject,
        ) -> *mut AnyObject
    );
    let result = unsafe { call(this, sel, descriptor, error) };
    if result.is_null() {
        state::observe(|capturer| note_error(capturer, error));
    }
    if !result.is_null() {
        state::observe(|capturer| {
            if let Some(library) = capturer.lookup(this as usize, ObjectKind::Library) {
                if let Err(message) = metadata::register_legacy_function_descriptor(
                    capturer, result, library, descriptor, false,
                ) {
                    capturer.note_blocker(message);
                }
            } else {
                capturer.note_blocker("Metal function was created from an uncaptured library");
            }
        });
    }
    result
}

unsafe extern "C-unwind" fn replacement_new_intersection_function_descriptor(
    this: *mut AnyObject,
    sel: Sel,
    descriptor: *mut AnyObject,
    error: *mut *mut AnyObject,
) -> *mut AnyObject {
    let call = original!(
        "newIntersectionFunctionWithDescriptor:error:",
        this,
        unsafe extern "C-unwind" fn(
            *mut AnyObject,
            Sel,
            *mut AnyObject,
            *mut *mut AnyObject,
        ) -> *mut AnyObject
    );
    let result = unsafe { call(this, sel, descriptor, error) };
    if result.is_null() {
        state::observe(|capturer| note_error(capturer, error));
    }
    if !result.is_null() {
        state::observe(|capturer| {
            if let Some(library) = capturer.lookup(this as usize, ObjectKind::Library) {
                if let Err(message) = metadata::register_legacy_function_descriptor(
                    capturer, result, library, descriptor, true,
                ) {
                    capturer.note_blocker(message);
                }
            } else {
                capturer.note_blocker("Metal function was created from an uncaptured library");
            }
        });
    }
    result
}

fn register_pending_command_buffer(
    capturer: &mut Capturer,
    queue: *mut AnyObject,
    result: *mut AnyObject,
) {
    capturer.pending.insert(
        result as usize,
        Pending {
            queue: queue as usize,
            commands: Vec::new(),
            command_stacks: Vec::new(),
            present_texture: None,
        },
    );
}

unsafe extern "C-unwind" fn replacement_command_buffer(
    this: *mut AnyObject,
    sel: Sel,
) -> *mut AnyObject {
    let call = original!(
        "commandBuffer",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel) -> *mut AnyObject
    );
    let result = unsafe { call(this, sel) };
    if !result.is_null() {
        state::observe(|capturer| register_pending_command_buffer(capturer, this, result));
        install_command_buffer(result);
    }
    result
}

unsafe extern "C-unwind" fn replacement_command_buffer_descriptor(
    this: *mut AnyObject,
    sel: Sel,
    descriptor: *mut AnyObject,
) -> *mut AnyObject {
    let call = original!(
        "commandBufferWithDescriptor:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject) -> *mut AnyObject
    );
    let result = unsafe { call(this, sel, descriptor) };
    if !result.is_null() {
        state::observe(|capturer| register_pending_command_buffer(capturer, this, result));
        install_command_buffer(result);
    }
    result
}

unsafe extern "C-unwind" fn replacement_command_buffer_unretained(
    this: *mut AnyObject,
    sel: Sel,
) -> *mut AnyObject {
    let call = original!(
        "commandBufferWithUnretainedReferences",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel) -> *mut AnyObject
    );
    let result = unsafe { call(this, sel) };
    if !result.is_null() {
        state::observe(|capturer| register_pending_command_buffer(capturer, this, result));
        install_command_buffer(result);
    }
    result
}

unsafe extern "C-unwind" fn replacement_render_encoder(
    this: *mut AnyObject,
    sel: Sel,
    descriptor: *mut AnyObject,
) -> *mut AnyObject {
    let call = original!(
        "renderCommandEncoderWithDescriptor:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject) -> *mut AnyObject
    );
    let result = unsafe { call(this, sel, descriptor) };
    if !result.is_null() {
        state::observe(|capturer| {
            if capturer.pending.contains_key(&(this as usize)) {
                let pass = metadata::render_pass_desc(capturer, descriptor);
                push_encoder_command(capturer, this as usize, md::Command::BeginRenderPass(pass));
                capturer
                    .encoder_owner
                    .insert(result as usize, this as usize);
            }
        });
        install_render_encoder(result);
    }
    result
}

unsafe extern "C-unwind" fn replacement_compute_encoder(
    this: *mut AnyObject,
    sel: Sel,
) -> *mut AnyObject {
    let call = original!(
        "computeCommandEncoder",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel) -> *mut AnyObject
    );
    let result = unsafe { call(this, sel) };
    if !result.is_null() {
        state::observe(|capturer| {
            if capturer.pending.contains_key(&(this as usize)) {
                push_encoder_command(capturer, this as usize, md::Command::BeginCompute);
                capturer
                    .encoder_owner
                    .insert(result as usize, this as usize);
            }
        });
        install_compute_encoder(result);
    }
    result
}

unsafe extern "C-unwind" fn replacement_blit_encoder(
    this: *mut AnyObject,
    sel: Sel,
) -> *mut AnyObject {
    let call = original!(
        "blitCommandEncoder",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel) -> *mut AnyObject
    );
    let result = unsafe { call(this, sel) };
    if !result.is_null() {
        state::observe(|capturer| {
            if capturer.pending.contains_key(&(this as usize)) {
                push_encoder_command(capturer, this as usize, md::Command::BeginBlit);
                capturer
                    .encoder_owner
                    .insert(result as usize, this as usize);
            }
        });
        install_blit_encoder(result);
    }
    result
}

unsafe extern "C-unwind" fn replacement_acceleration_encoder(
    this: *mut AnyObject,
    sel: Sel,
) -> *mut AnyObject {
    let call = original!(
        "accelerationStructureCommandEncoder",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel) -> *mut AnyObject
    );
    let result = unsafe { call(this, sel) };
    if !result.is_null() {
        state::observe(|capturer| {
            if capturer.pending.contains_key(&(this as usize)) {
                push_encoder_command(
                    capturer,
                    this as usize,
                    md::Command::BeginAccelerationStructure,
                );
                capturer
                    .encoder_owner
                    .insert(result as usize, this as usize);
            }
        });
        install_acceleration_encoder(result);
    }
    result
}

unsafe extern "C-unwind" fn replacement_acceleration_encoder_descriptor(
    this: *mut AnyObject,
    sel: Sel,
    descriptor: *mut AnyObject,
) -> *mut AnyObject {
    let call = original!(
        "accelerationStructureCommandEncoderWithDescriptor:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject) -> *mut AnyObject
    );
    let result = unsafe { call(this, sel, descriptor) };
    if !result.is_null() {
        state::observe(|capturer| {
            if capturer.pending.contains_key(&(this as usize)) {
                push_encoder_command(
                    capturer,
                    this as usize,
                    md::Command::BeginAccelerationStructure,
                );
                capturer
                    .encoder_owner
                    .insert(result as usize, this as usize);
            }
        });
        install_acceleration_encoder(result);
    }
    result
}

unsafe extern "C-unwind" fn replacement_build_acceleration_structure(
    this: *mut AnyObject,
    sel: Sel,
    acceleration_structure: *mut AnyObject,
    descriptor: *mut AnyObject,
    scratch_buffer: *mut AnyObject,
    scratch_buffer_offset: usize,
) {
    let call = original!(
        "buildAccelerationStructure:descriptor:scratchBuffer:scratchBufferOffset:",
        this,
        unsafe extern "C-unwind" fn(
            *mut AnyObject,
            Sel,
            *mut AnyObject,
            *mut AnyObject,
            *mut AnyObject,
            usize,
        )
    );
    unsafe {
        call(
            this,
            sel,
            acceleration_structure,
            descriptor,
            scratch_buffer,
            scratch_buffer_offset,
        )
    };
    with_encoder(this, |capturer, owner| {
        let Some(destination) = resource_option(
            capturer,
            acceleration_structure,
            ObjectKind::AccelerationStructure,
            "acceleration structure",
        ) else {
            return;
        };
        let Some(scratch) = resource_option(
            capturer,
            scratch_buffer,
            ObjectKind::Buffer,
            "scratch buffer",
        ) else {
            return;
        };
        let Some(descriptor) = metadata::acceleration_structure_descriptor(capturer, descriptor)
        else {
            return;
        };
        push_encoder_command(
            capturer,
            owner,
            md::Command::BuildAccelerationStructure {
                destination,
                descriptor,
                scratch_buffer: scratch,
                scratch_offset: u64::try_from(scratch_buffer_offset).unwrap_or(u64::MAX),
            },
        );
    });
}

unsafe extern "C-unwind" fn replacement_refit_acceleration_structure(
    this: *mut AnyObject,
    sel: Sel,
    source: *mut AnyObject,
    descriptor: *mut AnyObject,
    destination: *mut AnyObject,
    scratch_buffer: *mut AnyObject,
    scratch_buffer_offset: usize,
) {
    let call = original!(
        "refitAccelerationStructure:descriptor:destination:scratchBuffer:scratchBufferOffset:",
        this,
        unsafe extern "C-unwind" fn(
            *mut AnyObject,
            Sel,
            *mut AnyObject,
            *mut AnyObject,
            *mut AnyObject,
            *mut AnyObject,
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
            scratch_buffer_offset,
        )
    };
    record_refit(
        this,
        source,
        descriptor,
        destination,
        scratch_buffer,
        scratch_buffer_offset,
        None,
    );
}

unsafe extern "C-unwind" fn replacement_refit_acceleration_structure_options(
    this: *mut AnyObject,
    sel: Sel,
    source: *mut AnyObject,
    descriptor: *mut AnyObject,
    destination: *mut AnyObject,
    scratch_buffer: *mut AnyObject,
    scratch_buffer_offset: usize,
    options: usize,
) {
    let call = original!(
        "refitAccelerationStructure:descriptor:destination:scratchBuffer:scratchBufferOffset:options:",
        this,
        unsafe extern "C-unwind" fn(
            *mut AnyObject,
            Sel,
            *mut AnyObject,
            *mut AnyObject,
            *mut AnyObject,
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
            descriptor,
            destination,
            scratch_buffer,
            scratch_buffer_offset,
            options,
        )
    };
    record_refit(
        this,
        source,
        descriptor,
        destination,
        scratch_buffer,
        scratch_buffer_offset,
        Some(options as u64),
    );
}

fn record_refit(
    this: *mut AnyObject,
    source: *mut AnyObject,
    descriptor: *mut AnyObject,
    destination: *mut AnyObject,
    scratch_buffer: *mut AnyObject,
    scratch_buffer_offset: usize,
    options: Option<u64>,
) {
    with_encoder(this, |capturer, owner| {
        let Some(source) = resource_option(
            capturer,
            source,
            ObjectKind::AccelerationStructure,
            "acceleration structure",
        ) else {
            return;
        };
        let destination = match nullable_resource(
            capturer,
            destination,
            ObjectKind::AccelerationStructure,
            "acceleration structure",
        ) {
            Ok(destination) => destination,
            Err(()) => return,
        };
        let scratch_buffer = match nullable_resource(
            capturer,
            scratch_buffer,
            ObjectKind::Buffer,
            "scratch buffer",
        ) {
            Ok(scratch_buffer) => scratch_buffer,
            Err(()) => return,
        };
        let Some(descriptor) = metadata::acceleration_structure_descriptor(capturer, descriptor)
        else {
            return;
        };
        push_encoder_command(
            capturer,
            owner,
            md::Command::RefitAccelerationStructure {
                source,
                descriptor,
                destination,
                scratch_buffer,
                scratch_offset: u64::try_from(scratch_buffer_offset).unwrap_or(u64::MAX),
                options,
            },
        );
    });
}

unsafe extern "C-unwind" fn replacement_copy_acceleration_structure(
    this: *mut AnyObject,
    sel: Sel,
    source: *mut AnyObject,
    destination: *mut AnyObject,
) {
    let call = original!(
        "copyAccelerationStructure:toAccelerationStructure:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject, *mut AnyObject)
    );
    unsafe { call(this, sel, source, destination) };
    with_encoder(this, |capturer, owner| {
        let Some(source) = resource_option(
            capturer,
            source,
            ObjectKind::AccelerationStructure,
            "acceleration structure",
        ) else {
            return;
        };
        let Some(destination) = resource_option(
            capturer,
            destination,
            ObjectKind::AccelerationStructure,
            "acceleration structure",
        ) else {
            return;
        };
        push_encoder_command(
            capturer,
            owner,
            md::Command::CopyAccelerationStructure {
                source,
                destination,
            },
        );
    });
}

unsafe extern "C-unwind" fn replacement_copy_and_compact_acceleration_structure(
    this: *mut AnyObject,
    sel: Sel,
    source: *mut AnyObject,
    destination: *mut AnyObject,
) {
    let call = original!(
        "copyAndCompactAccelerationStructure:toAccelerationStructure:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject, *mut AnyObject)
    );
    unsafe { call(this, sel, source, destination) };
    with_encoder(this, |capturer, owner| {
        let Some(source) = resource_option(
            capturer,
            source,
            ObjectKind::AccelerationStructure,
            "acceleration structure",
        ) else {
            return;
        };
        let Some(destination) = resource_option(
            capturer,
            destination,
            ObjectKind::AccelerationStructure,
            "acceleration structure",
        ) else {
            return;
        };
        push_encoder_command(
            capturer,
            owner,
            md::Command::CopyAndCompactAccelerationStructure {
                source,
                destination,
            },
        );
    });
}

unsafe extern "C-unwind" fn replacement_write_compacted_size(
    this: *mut AnyObject,
    sel: Sel,
    acceleration_structure: *mut AnyObject,
    buffer: *mut AnyObject,
    offset: usize,
) {
    let call = original!(
        "writeCompactedAccelerationStructureSize:toBuffer:offset:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject, *mut AnyObject, usize)
    );
    unsafe { call(this, sel, acceleration_structure, buffer, offset) };
    record_write_compacted(this, acceleration_structure, buffer, offset, None);
}

unsafe extern "C-unwind" fn replacement_write_compacted_size_type(
    this: *mut AnyObject,
    sel: Sel,
    acceleration_structure: *mut AnyObject,
    buffer: *mut AnyObject,
    offset: usize,
    size_data_type: usize,
) {
    let call = original!(
        "writeCompactedAccelerationStructureSize:toBuffer:offset:sizeDataType:",
        this,
        unsafe extern "C-unwind" fn(
            *mut AnyObject,
            Sel,
            *mut AnyObject,
            *mut AnyObject,
            usize,
            usize,
        )
    );
    unsafe {
        call(
            this,
            sel,
            acceleration_structure,
            buffer,
            offset,
            size_data_type,
        )
    };
    record_write_compacted(
        this,
        acceleration_structure,
        buffer,
        offset,
        Some(size_data_type as u64),
    );
}

fn record_write_compacted(
    this: *mut AnyObject,
    acceleration_structure: *mut AnyObject,
    buffer: *mut AnyObject,
    offset: usize,
    size_data_type: Option<u64>,
) {
    with_encoder(this, |capturer, owner| {
        let Some(acceleration_structure) = resource_option(
            capturer,
            acceleration_structure,
            ObjectKind::AccelerationStructure,
            "acceleration structure",
        ) else {
            return;
        };
        let Some(buffer) = resource_option(capturer, buffer, ObjectKind::Buffer, "size buffer")
        else {
            return;
        };
        push_encoder_command(
            capturer,
            owner,
            md::Command::WriteCompactedAccelerationStructureSize {
                acceleration_structure,
                buffer,
                offset: u64::try_from(offset).unwrap_or(u64::MAX),
                size_data_type,
            },
        );
    });
}

fn record_present(command_buffer: *mut AnyObject, drawable: *mut AnyObject) {
    if drawable.is_null() {
        return;
    }
    let drawable = unsafe { &*(drawable as *const ProtocolObject<dyn CAMetalDrawable>) };
    let texture: Retained<ProtocolObject<dyn objc2_metal::MTLTexture>> = drawable.texture();
    let texture_pointer = metadata::raw_pointer(&*texture);
    state::observe(|capturer| {
        if !capturer.pending.contains_key(&(command_buffer as usize)) {
            return;
        }
        let texture_id = metadata::register_texture(capturer, texture_pointer);
        if let Some(pending) = capturer.pending.get_mut(&(command_buffer as usize)) {
            pending.present_texture = Some(texture_id);
        }
    });
}

unsafe extern "C-unwind" fn replacement_present_drawable(
    this: *mut AnyObject,
    sel: Sel,
    drawable: *mut AnyObject,
) {
    let call = original!(
        "presentDrawable:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject)
    );
    unsafe { call(this, sel, drawable) };
    record_present(this, drawable);
}

unsafe extern "C-unwind" fn replacement_present_drawable_time(
    this: *mut AnyObject,
    sel: Sel,
    drawable: *mut AnyObject,
    time: f64,
) {
    let call = original!(
        "presentDrawable:atTime:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject, f64)
    );
    unsafe { call(this, sel, drawable, time) };
    record_present(this, drawable);
}

unsafe extern "C-unwind" fn replacement_present_drawable_duration(
    this: *mut AnyObject,
    sel: Sel,
    drawable: *mut AnyObject,
    duration: f64,
) {
    let call = original!(
        "presentDrawable:afterMinimumDuration:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject, f64)
    );
    unsafe { call(this, sel, drawable, duration) };
    record_present(this, drawable);
}

pub(super) fn gpu_command_buffer_timing(start: f64, end: f64) -> Option<(u64, u64)> {
    if !start.is_finite() || !end.is_finite() || start <= 0.0 || end < start {
        return None;
    }
    let start_nanoseconds = (start * 1_000_000_000.0).round();
    let end_nanoseconds = (end * 1_000_000_000.0).round();
    if start_nanoseconds > u64::MAX as f64 || end_nanoseconds > u64::MAX as f64 {
        return None;
    }
    Some((start_nanoseconds as u64, end_nanoseconds as u64))
}

struct CommitPlan {
    frame: u32,
    queue: usize,
    device: usize,
    commands: Vec<md::Command>,
    command_stacks: Vec<u32>,
    indirect_commands: Vec<(lampas_core::ObjectId, Vec<Vec<md::IndirectCommand>>)>,
    present_texture: Option<lampas_core::ObjectId>,
    new_resources: Vec<(lampas_core::ObjectId, md::ResourceKind, usize)>,
    reused_resources: Vec<(
        lampas_core::ObjectId,
        md::ResourceKind,
        usize,
        state::ContentBaseline,
    )>,
}

type CapturedResource = (lampas_core::ObjectId, md::ResourceKind, usize);

unsafe extern "C-unwind" fn replacement_commit(this: *mut AnyObject, sel: Sel) {
    let mut plan: Option<CommitPlan> = None;
    state::observe(|capturer| {
        capturer.poll_trigger();
        let Some(pending) = capturer.pending.get(&(this as usize)).cloned() else {
            return;
        };
        if pending.commands.is_empty() && pending.present_texture.is_none() {
            return;
        }
        let frame = capturer.frames_presented.saturating_add(1);
        if frame < capturer.first_frame || frame > capturer.last_frame {
            if pending.present_texture.is_some() {
                capturer.frames_presented = frame;
            }
            return;
        }
        let mut ids = BTreeSet::new();
        for command in &pending.commands {
            metadata::collect_command_resource_ids(capturer, command, &mut ids);
        }
        let mut indirect_commands = Vec::new();
        for command in &pending.commands {
            let md::Command::ExecuteIndirect { buffer, .. } = command else {
                continue;
            };
            if indirect_commands.iter().any(
                |(id, _): &(lampas_core::ObjectId, Vec<Vec<md::IndirectCommand>>)| id == buffer,
            ) {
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
                            collect_indirect_resources(command, &mut ids);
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
        if let Some(present) = pending.present_texture {
            ids.insert(present);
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
            queue: pending.queue,
            device: capturer.device_ptr,
            commands: pending.commands,
            command_stacks: pending.command_stacks,
            indirect_commands,
            present_texture: pending.present_texture,
            new_resources,
            reused_resources,
        });
    });
    let mut start_snapshot: Option<snapshot::Snapshot> = None;
    let mut start_failed = false;
    if let Some(plan_ref) = plan.as_ref()
        && !plan_ref.new_resources.is_empty()
    {
        match snapshot::snapshot(
            plan_ref.device as *mut AnyObject,
            plan_ref.queue as *mut AnyObject,
            &plan_ref.new_resources,
        ) {
            Ok(snapshot) => start_snapshot = Some(snapshot),
            Err(message) => {
                state::fail_all(&format!("Metal capture start snapshot failed: {message}"));
                start_failed = true;
            }
        }
    }
    let call = original!(
        "commit",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel)
    );
    unsafe { call(this, sel) };
    if let Some(plan_ref) = plan.as_ref()
        && !start_failed
    {
        let command_buffer = unsafe { &*(this as *const ProtocolObject<dyn MTLCommandBuffer>) };
        command_buffer.waitUntilCompleted();
        if command_buffer.status() != MTLCommandBufferStatus::Completed {
            let error = command_buffer.error();
            let code = error
                .as_ref()
                .map(|error| error.code().to_string())
                .unwrap_or_default();
            let detail = error
                .as_ref()
                .map(|error| error.localizedDescription().to_string())
                .unwrap_or_else(|| format!("status {}", command_buffer.status().0));
            let frame = plan_ref.frame;
            state::observe(|capturer| {
                capturer.note_blocker(format!("Metal captured command buffer failed: {detail}"));
                capturer.record(md::Record::Diagnostic(lampas_model::DiagnosticMessage {
                    frame: Some(frame),
                    event: None,
                    recording: None,
                    command: None,
                    severity: lampas_model::DiagnosticSeverity::Error,
                    category: "command-buffer".to_owned(),
                    id: code.clone(),
                    message: detail.clone(),
                }));
            });
        }
        let gpu_timing = if command_buffer.status() == MTLCommandBufferStatus::Completed {
            gpu_command_buffer_timing(command_buffer.GPUStartTime(), command_buffer.GPUEndTime())
        } else {
            None
        };
        let snapshot = start_snapshot.take();
        let commands = plan_ref.commands.clone();
        let command_stacks = plan_ref.command_stacks.clone();
        let indirect_commands = plan_ref.indirect_commands.clone();
        let new_resources = plan_ref.new_resources.clone();
        let reused_resources = plan_ref.reused_resources.clone();
        let present_texture = plan_ref.present_texture;
        let frame = plan_ref.frame;
        let command_count = u32::try_from(commands.len()).unwrap_or(u32::MAX);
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
            if let Some(present) = present_texture {
                writes.insert(present);
            }
            for resource in &writes {
                capturer.bump_content_generation(*resource);
            }
            let active = capturer
                .frame_capture
                .get_or_insert_with(|| state::FrameCapture {
                    frame,
                    ..state::FrameCapture::default()
                });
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
            if present_texture.is_some() {
                active.present_texture = present_texture;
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
        if plan_ref.present_texture.is_some() {
            let mut finish: Option<(u32, usize, Vec<CapturedResource>)> = None;
            state::observe(|capturer| {
                if let Some(active) = capturer.frame_capture.as_ref() {
                    finish = Some((active.frame, capturer.device_ptr, active.end_resources()));
                }
            });
            let Some((_, device, resources)) = finish else {
                state::fail_all("Metal capture lost the active frame before taking its snapshot");
                return;
            };
            match snapshot::snapshot(
                device as *mut AnyObject,
                plan_ref.queue as *mut AnyObject,
                &resources,
            ) {
                Ok(end_snapshot) => {
                    state::observe(|capturer| {
                        for blocker in &end_snapshot.blockers {
                            capturer.note_blocker(blocker.clone());
                        }
                        let Some(mut active) = capturer.frame_capture.take() else {
                            capturer.fail("Metal capture lost the active frame while emitting it");
                            return;
                        };
                        let frame = active.frame;
                        let Some(present) = active.present_texture else {
                            capturer.fail("Metal capture frame has no presented texture");
                            return;
                        };
                        capturer.record(md::Record::FrameBegin(frame));
                        let table_states: Vec<(lampas_core::ObjectId, md::FunctionTableState)> =
                            capturer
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
                    state::fail_all(&format!("Metal capture end snapshot failed: {message}"));
                }
            }
        }
    }
    state::observe(|capturer| {
        capturer.pending.remove(&(this as usize));
    });
}

unsafe extern "C-unwind" fn replacement_set_render_pipeline(
    this: *mut AnyObject,
    sel: Sel,
    pipeline: *mut AnyObject,
) {
    let call = original!(
        "setRenderPipelineState:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject)
    );
    unsafe { call(this, sel, pipeline) };
    with_encoder(this, |capturer, owner| {
        let resource = resource_option(
            capturer,
            pipeline,
            ObjectKind::RenderPipeline,
            "render pipeline state",
        );
        push_encoder_command(
            capturer,
            owner,
            md::Command::SetRenderPipelineState(resource),
        );
    });
}

unsafe extern "C-unwind" fn replacement_set_compute_pipeline(
    this: *mut AnyObject,
    sel: Sel,
    pipeline: *mut AnyObject,
) {
    let call = original!(
        "setComputePipelineState:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject)
    );
    unsafe { call(this, sel, pipeline) };
    with_encoder(this, |capturer, owner| {
        let resource = resource_option(
            capturer,
            pipeline,
            ObjectKind::ComputePipeline,
            "compute pipeline state",
        );
        push_encoder_command(
            capturer,
            owner,
            md::Command::SetComputePipelineState(resource),
        );
    });
}

unsafe extern "C-unwind" fn replacement_set_vertex_buffer(
    this: *mut AnyObject,
    sel: Sel,
    buffer: *mut AnyObject,
    offset: usize,
    index: usize,
) {
    let call = original!(
        "setVertexBuffer:offset:atIndex:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject, usize, usize)
    );
    unsafe { call(this, sel, buffer, offset, index) };
    with_encoder(this, |capturer, owner| {
        let resource = resource_option(capturer, buffer, ObjectKind::Buffer, "vertex buffer");
        push_encoder_command(
            capturer,
            owner,
            md::Command::SetVertexBuffer {
                index: index as u32,
                resource,
                offset: offset as u64,
            },
        );
    });
}

unsafe extern "C-unwind" fn replacement_set_fragment_buffer(
    this: *mut AnyObject,
    sel: Sel,
    buffer: *mut AnyObject,
    offset: usize,
    index: usize,
) {
    let call = original!(
        "setFragmentBuffer:offset:atIndex:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject, usize, usize)
    );
    unsafe { call(this, sel, buffer, offset, index) };
    with_encoder(this, |capturer, owner| {
        let resource = resource_option(capturer, buffer, ObjectKind::Buffer, "fragment buffer");
        push_encoder_command(
            capturer,
            owner,
            md::Command::SetFragmentBuffer {
                index: index as u32,
                resource,
                offset: offset as u64,
            },
        );
    });
}

macro_rules! stage_buffer_replacement {
    ($function:ident, $selector:literal, $label:literal, $variant:ident) => {
        unsafe extern "C-unwind" fn $function(
            this: *mut AnyObject,
            sel: Sel,
            buffer: *mut AnyObject,
            offset: usize,
            index: usize,
        ) {
            let call = original!(
                $selector,
                this,
                unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject, usize, usize)
            );
            unsafe { call(this, sel, buffer, offset, index) };
            with_encoder(this, |capturer, owner| {
                let resource = resource_option(capturer, buffer, ObjectKind::Buffer, $label);
                push_encoder_command(
                    capturer,
                    owner,
                    md::Command::$variant {
                        index: index as u32,
                        resource,
                        offset: offset as u64,
                    },
                );
            });
        }
    };
}

stage_buffer_replacement!(
    replacement_set_object_buffer,
    "setObjectBuffer:offset:atIndex:",
    "object buffer",
    SetObjectBuffer
);
stage_buffer_replacement!(
    replacement_set_mesh_buffer,
    "setMeshBuffer:offset:atIndex:",
    "mesh buffer",
    SetMeshBuffer
);
stage_buffer_replacement!(
    replacement_set_tile_buffer,
    "setTileBuffer:offset:atIndex:",
    "tile buffer",
    SetTileBuffer
);

macro_rules! stage_bytes_replacement {
    ($function:ident, $selector:literal, $variant:ident) => {
        unsafe extern "C-unwind" fn $function(
            this: *mut AnyObject,
            sel: Sel,
            bytes: *const c_void,
            length: usize,
            index: usize,
        ) {
            let call = original!(
                $selector,
                this,
                unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *const c_void, usize, usize)
            );
            unsafe { call(this, sel, bytes, length, index) };
            let data = read_bytes(bytes, length);
            with_encoder(this, |capturer, owner| {
                push_encoder_command(
                    capturer,
                    owner,
                    md::Command::$variant {
                        index: index as u32,
                        data,
                    },
                );
            });
        }
    };
}

stage_bytes_replacement!(
    replacement_set_object_bytes,
    "setObjectBytes:length:atIndex:",
    SetObjectBytes
);
stage_bytes_replacement!(
    replacement_set_mesh_bytes,
    "setMeshBytes:length:atIndex:",
    SetMeshBytes
);
stage_bytes_replacement!(
    replacement_set_tile_bytes,
    "setTileBytes:length:atIndex:",
    SetTileBytes
);

unsafe extern "C-unwind" fn replacement_set_object_threadgroup_memory(
    this: *mut AnyObject,
    sel: Sel,
    length: usize,
    index: usize,
) {
    let call = original!(
        "setObjectThreadgroupMemoryLength:atIndex:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, usize, usize)
    );
    unsafe { call(this, sel, length, index) };
    with_encoder(this, |capturer, owner| {
        push_encoder_command(
            capturer,
            owner,
            md::Command::SetObjectThreadgroupMemoryLength {
                length: length as u64,
                index: index as u32,
            },
        );
    });
}

unsafe extern "C-unwind" fn replacement_set_render_threadgroup_memory(
    this: *mut AnyObject,
    sel: Sel,
    length: usize,
    offset: usize,
    index: usize,
) {
    let call = original!(
        "setThreadgroupMemoryLength:offset:atIndex:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, usize, usize, usize)
    );
    unsafe { call(this, sel, length, offset, index) };
    with_encoder(this, |capturer, owner| {
        push_encoder_command(
            capturer,
            owner,
            md::Command::SetRenderThreadgroupMemoryLength {
                length: length as u64,
                offset: offset as u64,
                index: index as u32,
            },
        );
    });
}

unsafe extern "C-unwind" fn replacement_draw_mesh_threadgroups(
    this: *mut AnyObject,
    sel: Sel,
    threadgroups: objc2_metal::MTLSize,
    threads_per_object: objc2_metal::MTLSize,
    threads_per_mesh: objc2_metal::MTLSize,
) {
    let call = original!(
        "drawMeshThreadgroups:threadsPerObjectThreadgroup:threadsPerMeshThreadgroup:",
        this,
        unsafe extern "C-unwind" fn(
            *mut AnyObject,
            Sel,
            objc2_metal::MTLSize,
            objc2_metal::MTLSize,
            objc2_metal::MTLSize,
        )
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
    with_encoder(this, |capturer, owner| {
        push_encoder_command(
            capturer,
            owner,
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
    });
}

unsafe extern "C-unwind" fn replacement_draw_mesh_threads(
    this: *mut AnyObject,
    sel: Sel,
    threads: objc2_metal::MTLSize,
    threads_per_object: objc2_metal::MTLSize,
    threads_per_mesh: objc2_metal::MTLSize,
) {
    let call = original!(
        "drawMeshThreads:threadsPerObjectThreadgroup:threadsPerMeshThreadgroup:",
        this,
        unsafe extern "C-unwind" fn(
            *mut AnyObject,
            Sel,
            objc2_metal::MTLSize,
            objc2_metal::MTLSize,
            objc2_metal::MTLSize,
        )
    );
    unsafe { call(this, sel, threads, threads_per_object, threads_per_mesh) };
    with_encoder(this, |capturer, owner| {
        push_encoder_command(
            capturer,
            owner,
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
    });
}

unsafe extern "C-unwind" fn replacement_draw_mesh_threadgroups_indirect(
    this: *mut AnyObject,
    sel: Sel,
    indirect_buffer: *mut AnyObject,
    indirect_buffer_offset: usize,
    threads_per_object: objc2_metal::MTLSize,
    threads_per_mesh: objc2_metal::MTLSize,
) {
    let call = original!(
        "drawMeshThreadgroupsWithIndirectBuffer:indirectBufferOffset:threadsPerObjectThreadgroup:threadsPerMeshThreadgroup:",
        this,
        unsafe extern "C-unwind" fn(
            *mut AnyObject,
            Sel,
            *mut AnyObject,
            usize,
            objc2_metal::MTLSize,
            objc2_metal::MTLSize,
        )
    );
    unsafe {
        call(
            this,
            sel,
            indirect_buffer,
            indirect_buffer_offset,
            threads_per_object,
            threads_per_mesh,
        )
    };
    with_encoder(this, |capturer, owner| {
        let buffer = resource_option(
            capturer,
            indirect_buffer,
            ObjectKind::Buffer,
            "mesh indirect buffer",
        );
        if let Some(buffer) = buffer {
            push_encoder_command(
                capturer,
                owner,
                md::Command::DrawMeshThreadgroupsIndirect {
                    indirect_buffer: buffer,
                    indirect_buffer_offset: indirect_buffer_offset as u64,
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
    });
}

unsafe extern "C-unwind" fn replacement_dispatch_threads_per_tile(
    this: *mut AnyObject,
    sel: Sel,
    threads_per_tile: objc2_metal::MTLSize,
) {
    let call = original!(
        "dispatchThreadsPerTile:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, objc2_metal::MTLSize)
    );
    unsafe { call(this, sel, threads_per_tile) };
    with_encoder(this, |capturer, owner| {
        push_encoder_command(
            capturer,
            owner,
            md::Command::DispatchThreadsPerTile {
                threads_per_tile: [
                    threads_per_tile.width as u32,
                    threads_per_tile.height as u32,
                    threads_per_tile.depth as u32,
                ],
            },
        );
    });
}

unsafe extern "C-unwind" fn replacement_set_compute_buffer(
    this: *mut AnyObject,
    sel: Sel,
    buffer: *mut AnyObject,
    offset: usize,
    index: usize,
) {
    let call = original!(
        "setBuffer:offset:atIndex:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject, usize, usize)
    );
    unsafe { call(this, sel, buffer, offset, index) };
    with_encoder(this, |capturer, owner| {
        let resource = resource_option(capturer, buffer, ObjectKind::Buffer, "compute buffer");
        push_encoder_command(
            capturer,
            owner,
            md::Command::SetComputeBuffer {
                index: index as u32,
                resource,
                offset: offset as u64,
            },
        );
    });
}

fn read_bytes(pointer: *const c_void, length: usize) -> Vec<u8> {
    if pointer.is_null() || length == 0 {
        return Vec::new();
    }
    unsafe { std::slice::from_raw_parts(pointer as *const u8, length) }.to_vec()
}

unsafe extern "C-unwind" fn replacement_set_vertex_bytes(
    this: *mut AnyObject,
    sel: Sel,
    bytes: *const c_void,
    length: usize,
    index: usize,
) {
    let call = original!(
        "setVertexBytes:length:atIndex:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *const c_void, usize, usize)
    );
    unsafe { call(this, sel, bytes, length, index) };
    let data = read_bytes(bytes, length);
    with_encoder(this, |capturer, owner| {
        push_encoder_command(
            capturer,
            owner,
            md::Command::SetVertexBytes {
                index: index as u32,
                data,
            },
        );
    });
}

unsafe extern "C-unwind" fn replacement_set_fragment_bytes(
    this: *mut AnyObject,
    sel: Sel,
    bytes: *const c_void,
    length: usize,
    index: usize,
) {
    let call = original!(
        "setFragmentBytes:length:atIndex:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *const c_void, usize, usize)
    );
    unsafe { call(this, sel, bytes, length, index) };
    let data = read_bytes(bytes, length);
    with_encoder(this, |capturer, owner| {
        push_encoder_command(
            capturer,
            owner,
            md::Command::SetFragmentBytes {
                index: index as u32,
                data,
            },
        );
    });
}

unsafe extern "C-unwind" fn replacement_set_compute_bytes(
    this: *mut AnyObject,
    sel: Sel,
    bytes: *const c_void,
    length: usize,
    index: usize,
) {
    let call = original!(
        "setBytes:length:atIndex:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *const c_void, usize, usize)
    );
    unsafe { call(this, sel, bytes, length, index) };
    let data = read_bytes(bytes, length);
    with_encoder(this, |capturer, owner| {
        push_encoder_command(
            capturer,
            owner,
            md::Command::SetComputeBytes {
                index: index as u32,
                data,
            },
        );
    });
}

macro_rules! resource_binding_replacement {
    ($function:ident, $selector:literal, $label:literal, $kind:ident, $command:ident, $field:ident) => {
        unsafe extern "C-unwind" fn $function(
            this: *mut AnyObject,
            sel: Sel,
            resource: *mut AnyObject,
            index: usize,
        ) {
            let call = original!(
                $selector,
                this,
                unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject, usize)
            );
            unsafe { call(this, sel, resource, index) };
            with_encoder(this, |capturer, owner| {
                let id = resource_option(capturer, resource, ObjectKind::$kind, $label);
                push_encoder_command(
                    capturer,
                    owner,
                    md::Command::$command {
                        index: index as u32,
                        $field: id,
                    },
                );
            });
        }
    };
}

resource_binding_replacement!(
    replacement_set_vertex_texture,
    "setVertexTexture:atIndex:",
    "vertex texture",
    Texture,
    SetVertexTexture,
    texture
);
resource_binding_replacement!(
    replacement_set_fragment_texture,
    "setFragmentTexture:atIndex:",
    "fragment texture",
    Texture,
    SetFragmentTexture,
    texture
);
resource_binding_replacement!(
    replacement_set_compute_texture,
    "setTexture:atIndex:",
    "compute texture",
    Texture,
    SetComputeTexture,
    texture
);
resource_binding_replacement!(
    replacement_set_object_texture,
    "setObjectTexture:atIndex:",
    "object texture",
    Texture,
    SetObjectTexture,
    texture
);
resource_binding_replacement!(
    replacement_set_mesh_texture,
    "setMeshTexture:atIndex:",
    "mesh texture",
    Texture,
    SetMeshTexture,
    texture
);
resource_binding_replacement!(
    replacement_set_tile_texture,
    "setTileTexture:atIndex:",
    "tile texture",
    Texture,
    SetTileTexture,
    texture
);
resource_binding_replacement!(
    replacement_set_vertex_sampler,
    "setVertexSamplerState:atIndex:",
    "vertex sampler",
    Sampler,
    SetVertexSampler,
    sampler
);
resource_binding_replacement!(
    replacement_set_fragment_sampler,
    "setFragmentSamplerState:atIndex:",
    "fragment sampler",
    Sampler,
    SetFragmentSampler,
    sampler
);
resource_binding_replacement!(
    replacement_set_compute_sampler,
    "setSamplerState:atIndex:",
    "compute sampler",
    Sampler,
    SetComputeSampler,
    sampler
);
resource_binding_replacement!(
    replacement_set_object_sampler,
    "setObjectSamplerState:atIndex:",
    "object sampler",
    Sampler,
    SetObjectSampler,
    sampler
);
resource_binding_replacement!(
    replacement_set_mesh_sampler,
    "setMeshSamplerState:atIndex:",
    "mesh sampler",
    Sampler,
    SetMeshSampler,
    sampler
);
resource_binding_replacement!(
    replacement_set_tile_sampler,
    "setTileSamplerState:atIndex:",
    "tile sampler",
    Sampler,
    SetTileSampler,
    sampler
);

unsafe extern "C-unwind" fn replacement_set_visibility_result_mode(
    this: *mut AnyObject,
    sel: Sel,
    mode: usize,
    offset: usize,
) {
    let call = original!(
        "setVisibilityResultMode:offset:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, usize, usize)
    );
    unsafe { call(this, sel, mode, offset) };
    with_encoder(this, |capturer, owner| {
        push_encoder_command(
            capturer,
            owner,
            md::Command::SetVisibilityResultMode {
                mode: mode as u32,
                offset: offset as u64,
            },
        );
    });
}

unsafe extern "C-unwind" fn replacement_set_viewport(
    this: *mut AnyObject,
    sel: Sel,
    viewport: MTLViewport,
) {
    let call = original!(
        "setViewport:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, MTLViewport)
    );
    unsafe { call(this, sel, viewport) };
    with_encoder(this, |capturer, owner| {
        push_encoder_command(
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

unsafe extern "C-unwind" fn replacement_set_scissor(
    this: *mut AnyObject,
    sel: Sel,
    rect: MTLScissorRect,
) {
    let call = original!(
        "setScissorRect:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, MTLScissorRect)
    );
    unsafe { call(this, sel, rect) };
    with_encoder(this, |capturer, owner| {
        push_encoder_command(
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

unsafe extern "C-unwind" fn replacement_set_depth_stencil(
    this: *mut AnyObject,
    sel: Sel,
    state: *mut AnyObject,
) {
    let call = original!(
        "setDepthStencilState:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject)
    );
    unsafe { call(this, sel, state) };
    with_encoder(this, |capturer, owner| {
        let id = resource_option(
            capturer,
            state,
            ObjectKind::DepthStencilState,
            "depth stencil state",
        );
        push_encoder_command(capturer, owner, md::Command::SetDepthStencilState(id));
    });
}

unsafe extern "C-unwind" fn replacement_set_blend_color(
    this: *mut AnyObject,
    sel: Sel,
    red: f32,
    green: f32,
    blue: f32,
    alpha: f32,
) {
    let call = original!(
        "setBlendColorRed:green:blue:alpha:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, f32, f32, f32, f32)
    );
    unsafe { call(this, sel, red, green, blue, alpha) };
    with_encoder(this, |capturer, owner| {
        push_encoder_command(
            capturer,
            owner,
            md::Command::SetBlendColor([red, green, blue, alpha]),
        );
    });
}

unsafe extern "C-unwind" fn replacement_set_depth_bias(
    this: *mut AnyObject,
    sel: Sel,
    depth_bias: f32,
    slope_scale: f32,
    clamp: f32,
) {
    let call = original!(
        "setDepthBias:slopeScale:clamp:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, f32, f32, f32)
    );
    unsafe { call(this, sel, depth_bias, slope_scale, clamp) };
    with_encoder(this, |capturer, owner| {
        push_encoder_command(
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

unsafe extern "C-unwind" fn replacement_set_depth_clip_mode(
    this: *mut AnyObject,
    sel: Sel,
    mode: usize,
) {
    let call = original!(
        "setDepthClipMode:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, usize)
    );
    unsafe { call(this, sel, mode) };
    with_encoder(this, |capturer, owner| {
        push_encoder_command(capturer, owner, md::Command::SetDepthClipMode(mode as u32));
    });
}

unsafe extern "C-unwind" fn replacement_set_stencil_reference(
    this: *mut AnyObject,
    sel: Sel,
    value: u32,
) {
    let call = original!(
        "setStencilReferenceValue:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, u32)
    );
    unsafe { call(this, sel, value) };
    with_encoder(this, |capturer, owner| {
        push_encoder_command(
            capturer,
            owner,
            md::Command::SetStencilReferenceValue(value),
        );
    });
}

unsafe extern "C-unwind" fn replacement_set_stencil_front_back_reference(
    this: *mut AnyObject,
    sel: Sel,
    front: u32,
    back: u32,
) {
    let call = original!(
        "setStencilFrontReferenceValue:backReferenceValue:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, u32, u32)
    );
    unsafe { call(this, sel, front, back) };
    with_encoder(this, |capturer, owner| {
        push_encoder_command(
            capturer,
            owner,
            md::Command::SetStencilFrontBackReferenceValue { front, back },
        );
    });
}

unsafe extern "C-unwind" fn replacement_set_cull_mode(this: *mut AnyObject, sel: Sel, mode: usize) {
    let call = original!(
        "setCullMode:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, usize)
    );
    unsafe { call(this, sel, mode) };
    with_encoder(this, |capturer, owner| {
        push_encoder_command(capturer, owner, md::Command::SetCullMode(mode as u32));
    });
}

unsafe extern "C-unwind" fn replacement_set_front_facing(
    this: *mut AnyObject,
    sel: Sel,
    winding: usize,
) {
    let call = original!(
        "setFrontFacingWinding:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, usize)
    );
    unsafe { call(this, sel, winding) };
    with_encoder(this, |capturer, owner| {
        push_encoder_command(
            capturer,
            owner,
            md::Command::SetFrontFacingWinding(winding as u32),
        );
    });
}

unsafe extern "C-unwind" fn replacement_set_fill_mode(this: *mut AnyObject, sel: Sel, mode: usize) {
    let call = original!(
        "setTriangleFillMode:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, usize)
    );
    unsafe { call(this, sel, mode) };
    with_encoder(this, |capturer, owner| {
        push_encoder_command(
            capturer,
            owner,
            md::Command::SetTriangleFillMode(mode as u32),
        );
    });
}

unsafe extern "C-unwind" fn replacement_draw_simple(
    this: *mut AnyObject,
    sel: Sel,
    primitive_type: usize,
    vertex_start: usize,
    vertex_count: usize,
) {
    let call = original!(
        "drawPrimitives:vertexStart:vertexCount:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, usize, usize, usize)
    );
    unsafe { call(this, sel, primitive_type, vertex_start, vertex_count) };
    with_encoder(this, |capturer, owner| {
        push_encoder_command(
            capturer,
            owner,
            md::Command::DrawPrimitives(md::DrawArguments {
                primitive_type: primitive_type as u32,
                vertex_start: vertex_start as u32,
                vertex_count: vertex_count as u32,
                instance_count: 1,
                base_instance: 0,
            }),
        );
    });
}

unsafe extern "C-unwind" fn replacement_draw_instanced(
    this: *mut AnyObject,
    sel: Sel,
    primitive_type: usize,
    vertex_start: usize,
    vertex_count: usize,
    instance_count: usize,
) {
    let call = original!(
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
    with_encoder(this, |capturer, owner| {
        push_encoder_command(
            capturer,
            owner,
            md::Command::DrawPrimitives(md::DrawArguments {
                primitive_type: primitive_type as u32,
                vertex_start: vertex_start as u32,
                vertex_count: vertex_count as u32,
                instance_count: instance_count as u32,
                base_instance: 0,
            }),
        );
    });
}

unsafe extern "C-unwind" fn replacement_draw_instanced_base(
    this: *mut AnyObject,
    sel: Sel,
    primitive_type: usize,
    vertex_start: usize,
    vertex_count: usize,
    instance_count: usize,
    base_instance: usize,
) {
    let call = original!(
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
    with_encoder(this, |capturer, owner| {
        push_encoder_command(
            capturer,
            owner,
            md::Command::DrawPrimitives(md::DrawArguments {
                primitive_type: primitive_type as u32,
                vertex_start: vertex_start as u32,
                vertex_count: vertex_count as u32,
                instance_count: instance_count as u32,
                base_instance: base_instance as u32,
            }),
        );
    });
}

unsafe extern "C-unwind" fn replacement_draw_indexed(
    this: *mut AnyObject,
    sel: Sel,
    primitive_type: usize,
    index_count: usize,
    index_type: usize,
    index_buffer: *mut AnyObject,
    index_buffer_offset: usize,
) {
    let call = original!(
        "drawIndexedPrimitives:indexCount:indexType:indexBuffer:indexBufferOffset:",
        this,
        unsafe extern "C-unwind" fn(
            *mut AnyObject,
            Sel,
            usize,
            usize,
            usize,
            *mut AnyObject,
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
            index_buffer_offset,
        )
    };
    with_encoder(this, |capturer, owner| {
        let buffer = resource_option(capturer, index_buffer, ObjectKind::Buffer, "index buffer");
        push_encoder_command(
            capturer,
            owner,
            md::Command::DrawIndexedPrimitives(md::DrawIndexedArguments {
                primitive_type: primitive_type as u32,
                index_count: index_count as u32,
                index_type: index_type as u32,
                index_buffer: buffer,
                index_buffer_offset: index_buffer_offset as u64,
                instance_count: 1,
                base_vertex: 0,
                base_instance: 0,
            }),
        );
    });
}

unsafe extern "C-unwind" fn replacement_draw_indexed_instanced(
    this: *mut AnyObject,
    sel: Sel,
    primitive_type: usize,
    index_count: usize,
    index_type: usize,
    index_buffer: *mut AnyObject,
    index_buffer_offset: usize,
    instance_count: usize,
) {
    let call = original!(
        "drawIndexedPrimitives:indexCount:indexType:indexBuffer:indexBufferOffset:instanceCount:",
        this,
        unsafe extern "C-unwind" fn(
            *mut AnyObject,
            Sel,
            usize,
            usize,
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
            primitive_type,
            index_count,
            index_type,
            index_buffer,
            index_buffer_offset,
            instance_count,
        )
    };
    with_encoder(this, |capturer, owner| {
        let buffer = resource_option(capturer, index_buffer, ObjectKind::Buffer, "index buffer");
        push_encoder_command(
            capturer,
            owner,
            md::Command::DrawIndexedPrimitives(md::DrawIndexedArguments {
                primitive_type: primitive_type as u32,
                index_count: index_count as u32,
                index_type: index_type as u32,
                index_buffer: buffer,
                index_buffer_offset: index_buffer_offset as u64,
                instance_count: instance_count as u32,
                base_vertex: 0,
                base_instance: 0,
            }),
        );
    });
}

unsafe extern "C-unwind" fn replacement_draw_indexed_full(
    this: *mut AnyObject,
    sel: Sel,
    primitive_type: usize,
    index_count: usize,
    index_type: usize,
    index_buffer: *mut AnyObject,
    index_buffer_offset: usize,
    instance_count: usize,
    base_vertex: isize,
    base_instance: usize,
) {
    let call = original!(
        "drawIndexedPrimitives:indexCount:indexType:indexBuffer:indexBufferOffset:instanceCount:baseVertex:baseInstance:",
        this,
        unsafe extern "C-unwind" fn(
            *mut AnyObject,
            Sel,
            usize,
            usize,
            usize,
            *mut AnyObject,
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
            index_buffer_offset,
            instance_count,
            base_vertex,
            base_instance,
        )
    };
    with_encoder(this, |capturer, owner| {
        let buffer = resource_option(capturer, index_buffer, ObjectKind::Buffer, "index buffer");
        push_encoder_command(
            capturer,
            owner,
            md::Command::DrawIndexedPrimitives(md::DrawIndexedArguments {
                primitive_type: primitive_type as u32,
                index_count: index_count as u32,
                index_type: index_type as u32,
                index_buffer: buffer,
                index_buffer_offset: index_buffer_offset as u64,
                instance_count: instance_count as u32,
                base_vertex: base_vertex as i32,
                base_instance: base_instance as u32,
            }),
        );
    });
}

unsafe extern "C-unwind" fn replacement_draw_indirect(
    this: *mut AnyObject,
    sel: Sel,
    primitive_type: usize,
    indirect_buffer: *mut AnyObject,
    indirect_buffer_offset: usize,
) {
    let call = original!(
        "drawPrimitives:indirectBuffer:indirectBufferOffset:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, usize, *mut AnyObject, usize)
    );
    unsafe {
        call(
            this,
            sel,
            primitive_type,
            indirect_buffer,
            indirect_buffer_offset,
        )
    };
    with_encoder(this, |capturer, owner| {
        let buffer = resource_option(
            capturer,
            indirect_buffer,
            ObjectKind::Buffer,
            "indirect buffer",
        );
        if let Some(indirect_buffer) = buffer {
            push_encoder_command(
                capturer,
                owner,
                md::Command::DrawPrimitivesIndirect {
                    primitive_type: primitive_type as u32,
                    indirect_buffer,
                    indirect_buffer_offset: indirect_buffer_offset as u64,
                },
            );
        }
    });
}

unsafe extern "C-unwind" fn replacement_draw_indexed_indirect(
    this: *mut AnyObject,
    sel: Sel,
    primitive_type: usize,
    index_type: usize,
    index_buffer: *mut AnyObject,
    index_buffer_offset: usize,
    indirect_buffer: *mut AnyObject,
    indirect_buffer_offset: usize,
) {
    let call = original!(
        "drawIndexedPrimitives:indexType:indexBuffer:indexBufferOffset:indirectBuffer:indirectBufferOffset:",
        this,
        unsafe extern "C-unwind" fn(
            *mut AnyObject,
            Sel,
            usize,
            usize,
            *mut AnyObject,
            usize,
            *mut AnyObject,
            usize,
        )
    );
    unsafe {
        call(
            this,
            sel,
            primitive_type,
            index_type,
            index_buffer,
            index_buffer_offset,
            indirect_buffer,
            indirect_buffer_offset,
        )
    };
    with_encoder(this, |capturer, owner| {
        let index = resource_option(capturer, index_buffer, ObjectKind::Buffer, "index buffer");
        let buffer = resource_option(
            capturer,
            indirect_buffer,
            ObjectKind::Buffer,
            "indirect buffer",
        );
        if let Some(indirect_buffer) = buffer {
            push_encoder_command(
                capturer,
                owner,
                md::Command::DrawIndexedPrimitivesIndirect {
                    primitive_type: primitive_type as u32,
                    index_type: index_type as u32,
                    index_buffer: index,
                    index_buffer_offset: index_buffer_offset as u64,
                    indirect_buffer,
                    indirect_buffer_offset: indirect_buffer_offset as u64,
                },
            );
        }
    });
}

unsafe extern "C-unwind" fn replacement_dispatch_threadgroups(
    this: *mut AnyObject,
    sel: Sel,
    groups: objc2_metal::MTLSize,
    threads: objc2_metal::MTLSize,
) {
    let call = original!(
        "dispatchThreadgroups:threadsPerThreadgroup:",
        this,
        unsafe extern "C-unwind" fn(
            *mut AnyObject,
            Sel,
            objc2_metal::MTLSize,
            objc2_metal::MTLSize,
        )
    );
    unsafe { call(this, sel, groups, threads) };
    with_encoder(this, |capturer, owner| {
        push_encoder_command(
            capturer,
            owner,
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
    });
}

unsafe extern "C-unwind" fn replacement_dispatch_threads(
    this: *mut AnyObject,
    sel: Sel,
    threads: objc2_metal::MTLSize,
    threads_per_threadgroup: objc2_metal::MTLSize,
) {
    let call = original!(
        "dispatchThreads:threadsPerThreadgroup:",
        this,
        unsafe extern "C-unwind" fn(
            *mut AnyObject,
            Sel,
            objc2_metal::MTLSize,
            objc2_metal::MTLSize,
        )
    );
    unsafe { call(this, sel, threads, threads_per_threadgroup) };
    with_encoder(this, |capturer, owner| {
        push_encoder_command(
            capturer,
            owner,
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
    });
}

unsafe extern "C-unwind" fn replacement_dispatch_threadgroups_indirect(
    this: *mut AnyObject,
    sel: Sel,
    indirect_buffer: *mut AnyObject,
    indirect_buffer_offset: usize,
    threads: objc2_metal::MTLSize,
) {
    let call = original!(
        "dispatchThreadgroupsWithIndirectBuffer:indirectBufferOffset:threadsPerThreadgroup:",
        this,
        unsafe extern "C-unwind" fn(
            *mut AnyObject,
            Sel,
            *mut AnyObject,
            usize,
            objc2_metal::MTLSize,
        )
    );
    unsafe { call(this, sel, indirect_buffer, indirect_buffer_offset, threads) };
    with_encoder(this, |capturer, owner| {
        let buffer = resource_option(
            capturer,
            indirect_buffer,
            ObjectKind::Buffer,
            "indirect buffer",
        );
        if let Some(indirect_buffer) = buffer {
            push_encoder_command(
                capturer,
                owner,
                md::Command::DispatchThreadgroupsIndirect {
                    indirect_buffer,
                    indirect_buffer_offset: indirect_buffer_offset as u64,
                    threads_per_threadgroup: [
                        threads.width as u32,
                        threads.height as u32,
                        threads.depth as u32,
                    ],
                },
            );
        }
    });
}

unsafe extern "C-unwind" fn replacement_copy_buffer(
    this: *mut AnyObject,
    sel: Sel,
    source: *mut AnyObject,
    source_offset: usize,
    destination: *mut AnyObject,
    destination_offset: usize,
    size: usize,
) {
    let call = original!(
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
    with_encoder(this, |capturer, owner| {
        let source_id = resource_option(capturer, source, ObjectKind::Buffer, "copy source buffer");
        let destination_id = resource_option(
            capturer,
            destination,
            ObjectKind::Buffer,
            "copy destination buffer",
        );
        if let (Some(source), Some(destination)) = (source_id, destination_id) {
            push_encoder_command(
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

unsafe extern "C-unwind" fn replacement_fill_buffer(
    this: *mut AnyObject,
    sel: Sel,
    buffer: *mut AnyObject,
    range: objc2_foundation::NSRange,
    value: u8,
) {
    let call = original!(
        "fillBuffer:range:value:",
        this,
        unsafe extern "C-unwind" fn(
            *mut AnyObject,
            Sel,
            *mut AnyObject,
            objc2_foundation::NSRange,
            u8,
        )
    );
    unsafe { call(this, sel, buffer, range, value) };
    with_encoder(this, |capturer, owner| {
        if let Some(buffer_id) =
            resource_option(capturer, buffer, ObjectKind::Buffer, "fill buffer")
        {
            push_encoder_command(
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

fn origin_parts(origin: objc2_metal::MTLOrigin) -> [u32; 3] {
    [origin.x as u32, origin.y as u32, origin.z as u32]
}

fn size_parts(size: objc2_metal::MTLSize) -> [u32; 3] {
    [size.width as u32, size.height as u32, size.depth as u32]
}

unsafe extern "C-unwind" fn replacement_copy_texture_to_texture(
    this: *mut AnyObject,
    sel: Sel,
    source: *mut AnyObject,
    source_slice: usize,
    source_level: usize,
    source_origin: objc2_metal::MTLOrigin,
    source_size: objc2_metal::MTLSize,
    destination: *mut AnyObject,
    destination_slice: usize,
    destination_level: usize,
    destination_origin: objc2_metal::MTLOrigin,
) {
    let call = original!(
        "copyFromTexture:sourceSlice:sourceLevel:sourceOrigin:sourceSize:toTexture:destinationSlice:destinationLevel:destinationOrigin:",
        this,
        unsafe extern "C-unwind" fn(
            *mut AnyObject,
            Sel,
            *mut AnyObject,
            usize,
            usize,
            objc2_metal::MTLOrigin,
            objc2_metal::MTLSize,
            *mut AnyObject,
            usize,
            usize,
            objc2_metal::MTLOrigin,
        )
    );
    unsafe {
        call(
            this,
            sel,
            source,
            source_slice,
            source_level,
            source_origin,
            source_size,
            destination,
            destination_slice,
            destination_level,
            destination_origin,
        )
    };
    with_encoder(this, |capturer, owner| {
        let source_id =
            resource_option(capturer, source, ObjectKind::Texture, "copy source texture");
        let destination_id = resource_option(
            capturer,
            destination,
            ObjectKind::Texture,
            "copy destination texture",
        );
        if let (Some(source), Some(destination)) = (source_id, destination_id) {
            push_encoder_command(
                capturer,
                owner,
                md::Command::CopyTextureToTexture {
                    source,
                    source_slice: source_slice as u32,
                    source_level: source_level as u32,
                    source_origin: origin_parts(source_origin),
                    source_size: size_parts(source_size),
                    destination,
                    destination_slice: destination_slice as u32,
                    destination_level: destination_level as u32,
                    destination_origin: origin_parts(destination_origin),
                },
            );
        }
    });
}

unsafe extern "C-unwind" fn replacement_copy_texture_to_buffer(
    this: *mut AnyObject,
    sel: Sel,
    source: *mut AnyObject,
    source_slice: usize,
    source_level: usize,
    source_origin: objc2_metal::MTLOrigin,
    source_size: objc2_metal::MTLSize,
    destination: *mut AnyObject,
    destination_offset: usize,
    destination_bytes_per_row: usize,
    destination_bytes_per_image: usize,
) {
    let call = original!(
        "copyFromTexture:sourceSlice:sourceLevel:sourceOrigin:sourceSize:toBuffer:destinationOffset:destinationBytesPerRow:destinationBytesPerImage:",
        this,
        unsafe extern "C-unwind" fn(
            *mut AnyObject,
            Sel,
            *mut AnyObject,
            usize,
            usize,
            objc2_metal::MTLOrigin,
            objc2_metal::MTLSize,
            *mut AnyObject,
            usize,
            usize,
            usize,
        )
    );
    unsafe {
        call(
            this,
            sel,
            source,
            source_slice,
            source_level,
            source_origin,
            source_size,
            destination,
            destination_offset,
            destination_bytes_per_row,
            destination_bytes_per_image,
        )
    };
    record_copy_texture_to_buffer(
        this,
        source,
        source_slice,
        source_level,
        source_origin,
        source_size,
        destination,
        destination_offset,
        destination_bytes_per_row,
        destination_bytes_per_image,
        0,
    );
}

unsafe extern "C-unwind" fn replacement_copy_texture_to_buffer_options(
    this: *mut AnyObject,
    sel: Sel,
    source: *mut AnyObject,
    source_slice: usize,
    source_level: usize,
    source_origin: objc2_metal::MTLOrigin,
    source_size: objc2_metal::MTLSize,
    destination: *mut AnyObject,
    destination_offset: usize,
    destination_bytes_per_row: usize,
    destination_bytes_per_image: usize,
    options: usize,
) {
    let call = original!(
        "copyFromTexture:sourceSlice:sourceLevel:sourceOrigin:sourceSize:toBuffer:destinationOffset:destinationBytesPerRow:destinationBytesPerImage:options:",
        this,
        unsafe extern "C-unwind" fn(
            *mut AnyObject,
            Sel,
            *mut AnyObject,
            usize,
            usize,
            objc2_metal::MTLOrigin,
            objc2_metal::MTLSize,
            *mut AnyObject,
            usize,
            usize,
            usize,
            usize,
        )
    );
    unsafe {
        call(
            this,
            sel,
            source,
            source_slice,
            source_level,
            source_origin,
            source_size,
            destination,
            destination_offset,
            destination_bytes_per_row,
            destination_bytes_per_image,
            options,
        )
    };
    record_copy_texture_to_buffer(
        this,
        source,
        source_slice,
        source_level,
        source_origin,
        source_size,
        destination,
        destination_offset,
        destination_bytes_per_row,
        destination_bytes_per_image,
        options as u64,
    );
}

fn record_copy_texture_to_buffer(
    this: *mut AnyObject,
    source: *mut AnyObject,
    source_slice: usize,
    source_level: usize,
    source_origin: objc2_metal::MTLOrigin,
    source_size: objc2_metal::MTLSize,
    destination: *mut AnyObject,
    destination_offset: usize,
    destination_bytes_per_row: usize,
    destination_bytes_per_image: usize,
    options: u64,
) {
    with_encoder(this, |capturer, owner| {
        let source_id =
            resource_option(capturer, source, ObjectKind::Texture, "copy source texture");
        let destination_id = resource_option(
            capturer,
            destination,
            ObjectKind::Buffer,
            "copy destination buffer",
        );
        if let (Some(source), Some(destination)) = (source_id, destination_id) {
            push_encoder_command(
                capturer,
                owner,
                md::Command::CopyTextureToBuffer {
                    source,
                    source_slice: source_slice as u32,
                    source_level: source_level as u32,
                    source_origin: origin_parts(source_origin),
                    source_size: size_parts(source_size),
                    destination,
                    destination_offset: destination_offset as u64,
                    destination_bytes_per_row: destination_bytes_per_row as u64,
                    destination_bytes_per_image: destination_bytes_per_image as u64,
                    options,
                },
            );
        }
    });
}

unsafe extern "C-unwind" fn replacement_copy_buffer_to_texture(
    this: *mut AnyObject,
    sel: Sel,
    source: *mut AnyObject,
    source_offset: usize,
    source_bytes_per_row: usize,
    source_bytes_per_image: usize,
    source_size: objc2_metal::MTLSize,
    destination: *mut AnyObject,
    destination_slice: usize,
    destination_level: usize,
    destination_origin: objc2_metal::MTLOrigin,
) {
    let call = original!(
        "copyFromBuffer:sourceOffset:sourceBytesPerRow:sourceBytesPerImage:sourceSize:toTexture:destinationSlice:destinationLevel:destinationOrigin:",
        this,
        unsafe extern "C-unwind" fn(
            *mut AnyObject,
            Sel,
            *mut AnyObject,
            usize,
            usize,
            usize,
            objc2_metal::MTLSize,
            *mut AnyObject,
            usize,
            usize,
            objc2_metal::MTLOrigin,
        )
    );
    unsafe {
        call(
            this,
            sel,
            source,
            source_offset,
            source_bytes_per_row,
            source_bytes_per_image,
            source_size,
            destination,
            destination_slice,
            destination_level,
            destination_origin,
        )
    };
    record_copy_buffer_to_texture(
        this,
        source,
        source_offset,
        source_bytes_per_row,
        source_bytes_per_image,
        source_size,
        destination,
        destination_slice,
        destination_level,
        destination_origin,
        0,
    );
}

unsafe extern "C-unwind" fn replacement_copy_buffer_to_texture_options(
    this: *mut AnyObject,
    sel: Sel,
    source: *mut AnyObject,
    source_offset: usize,
    source_bytes_per_row: usize,
    source_bytes_per_image: usize,
    source_size: objc2_metal::MTLSize,
    destination: *mut AnyObject,
    destination_slice: usize,
    destination_level: usize,
    destination_origin: objc2_metal::MTLOrigin,
    options: usize,
) {
    let call = original!(
        "copyFromBuffer:sourceOffset:sourceBytesPerRow:sourceBytesPerImage:sourceSize:toTexture:destinationSlice:destinationLevel:destinationOrigin:options:",
        this,
        unsafe extern "C-unwind" fn(
            *mut AnyObject,
            Sel,
            *mut AnyObject,
            usize,
            usize,
            usize,
            objc2_metal::MTLSize,
            *mut AnyObject,
            usize,
            usize,
            objc2_metal::MTLOrigin,
            usize,
        )
    );
    unsafe {
        call(
            this,
            sel,
            source,
            source_offset,
            source_bytes_per_row,
            source_bytes_per_image,
            source_size,
            destination,
            destination_slice,
            destination_level,
            destination_origin,
            options,
        )
    };
    record_copy_buffer_to_texture(
        this,
        source,
        source_offset,
        source_bytes_per_row,
        source_bytes_per_image,
        source_size,
        destination,
        destination_slice,
        destination_level,
        destination_origin,
        options as u64,
    );
}

fn record_copy_buffer_to_texture(
    this: *mut AnyObject,
    source: *mut AnyObject,
    source_offset: usize,
    source_bytes_per_row: usize,
    source_bytes_per_image: usize,
    source_size: objc2_metal::MTLSize,
    destination: *mut AnyObject,
    destination_slice: usize,
    destination_level: usize,
    destination_origin: objc2_metal::MTLOrigin,
    options: u64,
) {
    with_encoder(this, |capturer, owner| {
        let source_id = resource_option(capturer, source, ObjectKind::Buffer, "copy source buffer");
        let destination_id = resource_option(
            capturer,
            destination,
            ObjectKind::Texture,
            "copy destination texture",
        );
        if let (Some(source), Some(destination)) = (source_id, destination_id) {
            push_encoder_command(
                capturer,
                owner,
                md::Command::CopyBufferToTexture {
                    source,
                    source_offset: source_offset as u64,
                    source_bytes_per_row: source_bytes_per_row as u64,
                    source_bytes_per_image: source_bytes_per_image as u64,
                    source_size: size_parts(source_size),
                    destination,
                    destination_slice: destination_slice as u32,
                    destination_level: destination_level as u32,
                    destination_origin: origin_parts(destination_origin),
                    options,
                },
            );
        }
    });
}

unsafe extern "C-unwind" fn replacement_copy_texture_whole(
    this: *mut AnyObject,
    sel: Sel,
    source: *mut AnyObject,
    destination: *mut AnyObject,
) {
    let call = original!(
        "copyFromTexture:toTexture:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject, *mut AnyObject)
    );
    unsafe { call(this, sel, source, destination) };
    with_encoder(this, |capturer, owner| {
        let source_id =
            resource_option(capturer, source, ObjectKind::Texture, "copy source texture");
        let destination_id = resource_option(
            capturer,
            destination,
            ObjectKind::Texture,
            "copy destination texture",
        );
        if let (Some(source), Some(destination)) = (source_id, destination_id) {
            push_encoder_command(
                capturer,
                owner,
                md::Command::CopyTextureWhole {
                    source,
                    destination,
                },
            );
        }
    });
}

unsafe extern "C-unwind" fn replacement_copy_texture_slices(
    this: *mut AnyObject,
    sel: Sel,
    source: *mut AnyObject,
    source_slice: usize,
    source_level: usize,
    destination: *mut AnyObject,
    destination_slice: usize,
    destination_level: usize,
    slice_count: usize,
    level_count: usize,
) {
    let call = original!(
        "copyFromTexture:sourceSlice:sourceLevel:toTexture:destinationSlice:destinationLevel:sliceCount:levelCount:",
        this,
        unsafe extern "C-unwind" fn(
            *mut AnyObject,
            Sel,
            *mut AnyObject,
            usize,
            usize,
            *mut AnyObject,
            usize,
            usize,
            usize,
            usize,
        )
    );
    unsafe {
        call(
            this,
            sel,
            source,
            source_slice,
            source_level,
            destination,
            destination_slice,
            destination_level,
            slice_count,
            level_count,
        )
    };
    with_encoder(this, |capturer, owner| {
        let source_id =
            resource_option(capturer, source, ObjectKind::Texture, "copy source texture");
        let destination_id = resource_option(
            capturer,
            destination,
            ObjectKind::Texture,
            "copy destination texture",
        );
        if let (Some(source), Some(destination)) = (source_id, destination_id) {
            push_encoder_command(
                capturer,
                owner,
                md::Command::CopyTextureSlices {
                    source,
                    source_slice: source_slice as u32,
                    source_level: source_level as u32,
                    destination,
                    destination_slice: destination_slice as u32,
                    destination_level: destination_level as u32,
                    slice_count: slice_count as u32,
                    level_count: level_count as u32,
                },
            );
        }
    });
}

unsafe extern "C-unwind" fn replacement_generate_mipmaps(
    this: *mut AnyObject,
    sel: Sel,
    texture: *mut AnyObject,
) {
    let call = original!(
        "generateMipmapsForTexture:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject)
    );
    unsafe { call(this, sel, texture) };
    with_encoder(this, |capturer, owner| {
        if let Some(texture) =
            resource_option(capturer, texture, ObjectKind::Texture, "mipmap texture")
        {
            push_encoder_command(capturer, owner, md::Command::GenerateMipmaps { texture });
        }
    });
}

fn push_indirect_command(
    capturer: &mut Capturer,
    this: *mut AnyObject,
    command: md::IndirectCommand,
) {
    let Some(target) = capturer.indirect_targets.get(&(this as usize)).copied() else {
        capturer.note_blocker(
            "Metal indirect command was encoded on an indirect command buffer that capture did not create",
        );
        return;
    };
    capturer
        .indirect_commands
        .entry(target.buffer)
        .or_default()
        .entry(target.slot)
        .or_default()
        .push(command);
}

unsafe extern "C-unwind" fn replacement_indirect_render_at_index(
    this: *mut AnyObject,
    sel: Sel,
    index: usize,
) -> *mut AnyObject {
    let call = original!(
        "indirectRenderCommandAtIndex:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, usize) -> *mut AnyObject
    );
    let result = unsafe { call(this, sel, index) };
    if !result.is_null() {
        install_indirect_render_command(result);
        state::observe(|capturer| {
            if let Some(buffer) = capturer.lookup(this as usize, ObjectKind::IndirectCommandBuffer)
            {
                capturer.indirect_targets.insert(
                    result as usize,
                    IndirectTarget {
                        buffer,
                        slot: index as u32,
                        compute: false,
                    },
                );
            }
        });
    }
    result
}

unsafe extern "C-unwind" fn replacement_indirect_compute_at_index(
    this: *mut AnyObject,
    sel: Sel,
    index: usize,
) -> *mut AnyObject {
    let call = original!(
        "indirectComputeCommandAtIndex:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, usize) -> *mut AnyObject
    );
    let result = unsafe { call(this, sel, index) };
    if !result.is_null() {
        install_indirect_compute_command(result);
        state::observe(|capturer| {
            if let Some(buffer) = capturer.lookup(this as usize, ObjectKind::IndirectCommandBuffer)
            {
                capturer.indirect_targets.insert(
                    result as usize,
                    IndirectTarget {
                        buffer,
                        slot: index as u32,
                        compute: true,
                    },
                );
            }
        });
    }
    result
}

unsafe extern "C-unwind" fn replacement_indirect_reset_range(
    this: *mut AnyObject,
    sel: Sel,
    range: NSRange,
) {
    let call = original!(
        "resetWithRange:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, NSRange)
    );
    unsafe { call(this, sel, range) };
    state::observe(|capturer| {
        if let Some(buffer) = capturer.lookup(this as usize, ObjectKind::IndirectCommandBuffer)
            && let Some(slots) = capturer.indirect_commands.get_mut(&buffer)
        {
            let start = range.location;
            let end = start.saturating_add(range.length);
            slots.retain(|slot, _| {
                let slot = *slot as usize;
                slot < start || slot >= end
            });
        }
    });
}

unsafe extern "C-unwind" fn replacement_indirect_reset_command(this: *mut AnyObject, sel: Sel) {
    let call = original!(
        "reset",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel)
    );
    unsafe { call(this, sel) };
    state::observe(|capturer| {
        if let Some(target) = capturer.indirect_targets.get(&(this as usize)).copied()
            && let Some(slots) = capturer.indirect_commands.get_mut(&target.buffer)
        {
            slots.remove(&target.slot);
        }
    });
}

unsafe extern "C-unwind" fn replacement_indirect_set_render_pipeline(
    this: *mut AnyObject,
    sel: Sel,
    pipeline: *mut AnyObject,
) {
    let call = original!(
        "setRenderPipelineState:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject)
    );
    unsafe { call(this, sel, pipeline) };
    state::observe(|capturer| {
        let pipeline = resource_option(
            capturer,
            pipeline,
            ObjectKind::RenderPipeline,
            "indirect render pipeline state",
        );
        push_indirect_command(
            capturer,
            this,
            md::IndirectCommand::Render(md::IndirectRenderCommand::SetRenderPipelineState(
                pipeline,
            )),
        );
    });
}

unsafe extern "C-unwind" fn replacement_indirect_set_compute_pipeline(
    this: *mut AnyObject,
    sel: Sel,
    pipeline: *mut AnyObject,
) {
    let call = original!(
        "setComputePipelineState:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject)
    );
    unsafe { call(this, sel, pipeline) };
    state::observe(|capturer| {
        let pipeline = resource_option(
            capturer,
            pipeline,
            ObjectKind::ComputePipeline,
            "indirect compute pipeline state",
        );
        push_indirect_command(
            capturer,
            this,
            md::IndirectCommand::Compute(md::IndirectComputeCommand::SetComputePipelineState(
                pipeline,
            )),
        );
    });
}

macro_rules! indirect_buffer_replacement {
    ($function:ident, $selector:literal, $label:literal, $variant:ident) => {
        unsafe extern "C-unwind" fn $function(
            this: *mut AnyObject,
            sel: Sel,
            buffer: *mut AnyObject,
            offset: usize,
            index: usize,
        ) {
            let call = original!(
                $selector,
                this,
                unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject, usize, usize)
            );
            unsafe { call(this, sel, buffer, offset, index) };
            state::observe(|capturer| {
                let resource = resource_option(capturer, buffer, ObjectKind::Buffer, $label);
                push_indirect_command(
                    capturer,
                    this,
                    md::IndirectCommand::Render(md::IndirectRenderCommand::$variant {
                        index: index as u32,
                        resource,
                        offset: offset as u64,
                    }),
                );
            });
        }
    };
}

indirect_buffer_replacement!(
    replacement_indirect_set_vertex_buffer,
    "setVertexBuffer:offset:atIndex:",
    "indirect vertex buffer",
    SetVertexBuffer
);
indirect_buffer_replacement!(
    replacement_indirect_set_fragment_buffer,
    "setFragmentBuffer:offset:atIndex:",
    "indirect fragment buffer",
    SetFragmentBuffer
);
indirect_buffer_replacement!(
    replacement_indirect_set_object_buffer,
    "setObjectBuffer:offset:atIndex:",
    "indirect object buffer",
    SetObjectBuffer
);
indirect_buffer_replacement!(
    replacement_indirect_set_mesh_buffer,
    "setMeshBuffer:offset:atIndex:",
    "indirect mesh buffer",
    SetMeshBuffer
);

unsafe extern "C-unwind" fn replacement_indirect_set_kernel_buffer(
    this: *mut AnyObject,
    sel: Sel,
    buffer: *mut AnyObject,
    offset: usize,
    index: usize,
) {
    let call = original!(
        "setKernelBuffer:offset:atIndex:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject, usize, usize)
    );
    unsafe { call(this, sel, buffer, offset, index) };
    state::observe(|capturer| {
        let resource = resource_option(
            capturer,
            buffer,
            ObjectKind::Buffer,
            "indirect kernel buffer",
        );
        push_indirect_command(
            capturer,
            this,
            md::IndirectCommand::Compute(md::IndirectComputeCommand::SetKernelBuffer {
                index: index as u32,
                resource,
                offset: offset as u64,
            }),
        );
    });
}

unsafe extern "C-unwind" fn replacement_indirect_set_object_threadgroup_memory(
    this: *mut AnyObject,
    sel: Sel,
    length: usize,
    index: usize,
) {
    let call = original!(
        "setObjectThreadgroupMemoryLength:atIndex:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, usize, usize)
    );
    unsafe { call(this, sel, length, index) };
    state::observe(|capturer| {
        push_indirect_command(
            capturer,
            this,
            md::IndirectCommand::Render(
                md::IndirectRenderCommand::SetObjectThreadgroupMemoryLength {
                    length: length as u64,
                    index: index as u32,
                },
            ),
        );
    });
}

unsafe extern "C-unwind" fn replacement_indirect_set_threadgroup_memory(
    this: *mut AnyObject,
    sel: Sel,
    length: usize,
    index: usize,
) {
    let call = original!(
        "setThreadgroupMemoryLength:atIndex:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, usize, usize)
    );
    unsafe { call(this, sel, length, index) };
    state::observe(|capturer| {
        push_indirect_command(
            capturer,
            this,
            md::IndirectCommand::Compute(md::IndirectComputeCommand::SetThreadgroupMemoryLength {
                length: length as u64,
                index: index as u32,
            }),
        );
    });
}

unsafe extern "C-unwind" fn replacement_indirect_draw_primitives(
    this: *mut AnyObject,
    sel: Sel,
    primitive_type: usize,
    vertex_start: usize,
    vertex_count: usize,
    instance_count: usize,
    base_instance: usize,
) {
    let call = original!(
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
    state::observe(|capturer| {
        push_indirect_command(
            capturer,
            this,
            md::IndirectCommand::Render(md::IndirectRenderCommand::DrawPrimitives(
                md::DrawArguments {
                    primitive_type: primitive_type as u32,
                    vertex_start: vertex_start as u32,
                    vertex_count: vertex_count as u32,
                    instance_count: instance_count as u32,
                    base_instance: base_instance as u32,
                },
            )),
        );
    });
}

unsafe extern "C-unwind" fn replacement_indirect_draw_indexed(
    this: *mut AnyObject,
    sel: Sel,
    primitive_type: usize,
    index_count: usize,
    index_type: usize,
    index_buffer: *mut AnyObject,
    index_buffer_offset: usize,
    instance_count: usize,
    base_vertex: isize,
    base_instance: usize,
) {
    let call = original!(
        "drawIndexedPrimitives:indexCount:indexType:indexBuffer:indexBufferOffset:instanceCount:baseVertex:baseInstance:",
        this,
        unsafe extern "C-unwind" fn(
            *mut AnyObject,
            Sel,
            usize,
            usize,
            usize,
            *mut AnyObject,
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
            index_buffer_offset,
            instance_count,
            base_vertex,
            base_instance,
        )
    };
    state::observe(|capturer| {
        let buffer = resource_option(
            capturer,
            index_buffer,
            ObjectKind::Buffer,
            "indirect index buffer",
        );
        push_indirect_command(
            capturer,
            this,
            md::IndirectCommand::Render(md::IndirectRenderCommand::DrawIndexedPrimitives(
                md::DrawIndexedArguments {
                    primitive_type: primitive_type as u32,
                    index_count: index_count as u32,
                    index_type: index_type as u32,
                    index_buffer: buffer,
                    index_buffer_offset: index_buffer_offset as u64,
                    instance_count: instance_count as u32,
                    base_vertex: base_vertex as i32,
                    base_instance: base_instance as u32,
                },
            )),
        );
    });
}

unsafe extern "C-unwind" fn replacement_indirect_set_barrier(this: *mut AnyObject, sel: Sel) {
    let call = original!(
        "setBarrier",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel)
    );
    unsafe { call(this, sel) };
    state::observe(|capturer| {
        let compute = capturer
            .indirect_targets
            .get(&(this as usize))
            .is_some_and(|target| target.compute);
        let command = if compute {
            md::IndirectCommand::Compute(md::IndirectComputeCommand::SetBarrier)
        } else {
            md::IndirectCommand::Render(md::IndirectRenderCommand::SetBarrier)
        };
        push_indirect_command(capturer, this, command);
    });
}

unsafe extern "C-unwind" fn replacement_indirect_clear_barrier(this: *mut AnyObject, sel: Sel) {
    let call = original!(
        "clearBarrier",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel)
    );
    unsafe { call(this, sel) };
    state::observe(|capturer| {
        let compute = capturer
            .indirect_targets
            .get(&(this as usize))
            .is_some_and(|target| target.compute);
        let command = if compute {
            md::IndirectCommand::Compute(md::IndirectComputeCommand::ClearBarrier)
        } else {
            md::IndirectCommand::Render(md::IndirectRenderCommand::ClearBarrier)
        };
        push_indirect_command(capturer, this, command);
    });
}

unsafe extern "C-unwind" fn replacement_indirect_set_depth_stencil(
    this: *mut AnyObject,
    sel: Sel,
    state: *mut AnyObject,
) {
    let call = original!(
        "setDepthStencilState:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject)
    );
    unsafe { call(this, sel, state) };
    state::observe(|capturer| {
        let id = resource_option(
            capturer,
            state,
            ObjectKind::DepthStencilState,
            "indirect depth stencil state",
        );
        push_indirect_command(
            capturer,
            this,
            md::IndirectCommand::Render(md::IndirectRenderCommand::SetDepthStencilState(id)),
        );
    });
}

unsafe extern "C-unwind" fn replacement_indirect_set_depth_bias(
    this: *mut AnyObject,
    sel: Sel,
    depth_bias: f32,
    slope_scale: f32,
    clamp: f32,
) {
    let call = original!(
        "setDepthBias:slopeScale:clamp:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, f32, f32, f32)
    );
    unsafe { call(this, sel, depth_bias, slope_scale, clamp) };
    state::observe(|capturer| {
        push_indirect_command(
            capturer,
            this,
            md::IndirectCommand::Render(md::IndirectRenderCommand::SetDepthBias {
                depth_bias,
                slope_scale,
                clamp,
            }),
        );
    });
}

unsafe extern "C-unwind" fn replacement_indirect_set_depth_clip_mode(
    this: *mut AnyObject,
    sel: Sel,
    mode: usize,
) {
    let call = original!(
        "setDepthClipMode:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, usize)
    );
    unsafe { call(this, sel, mode) };
    state::observe(|capturer| {
        push_indirect_command(
            capturer,
            this,
            md::IndirectCommand::Render(md::IndirectRenderCommand::SetDepthClipMode(mode as u32)),
        );
    });
}

unsafe extern "C-unwind" fn replacement_indirect_set_cull_mode(
    this: *mut AnyObject,
    sel: Sel,
    mode: usize,
) {
    let call = original!(
        "setCullMode:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, usize)
    );
    unsafe { call(this, sel, mode) };
    state::observe(|capturer| {
        push_indirect_command(
            capturer,
            this,
            md::IndirectCommand::Render(md::IndirectRenderCommand::SetCullMode(mode as u32)),
        );
    });
}

unsafe extern "C-unwind" fn replacement_indirect_set_front_facing(
    this: *mut AnyObject,
    sel: Sel,
    winding: usize,
) {
    let call = original!(
        "setFrontFacingWinding:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, usize)
    );
    unsafe { call(this, sel, winding) };
    state::observe(|capturer| {
        push_indirect_command(
            capturer,
            this,
            md::IndirectCommand::Render(md::IndirectRenderCommand::SetFrontFacingWinding(
                winding as u32,
            )),
        );
    });
}

unsafe extern "C-unwind" fn replacement_indirect_set_fill_mode(
    this: *mut AnyObject,
    sel: Sel,
    mode: usize,
) {
    let call = original!(
        "setTriangleFillMode:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, usize)
    );
    unsafe { call(this, sel, mode) };
    state::observe(|capturer| {
        push_indirect_command(
            capturer,
            this,
            md::IndirectCommand::Render(md::IndirectRenderCommand::SetTriangleFillMode(
                mode as u32,
            )),
        );
    });
}

unsafe extern "C-unwind" fn replacement_indirect_dispatch_threadgroups(
    this: *mut AnyObject,
    sel: Sel,
    groups: objc2_metal::MTLSize,
    threads: objc2_metal::MTLSize,
) {
    let call = original!(
        "concurrentDispatchThreadgroups:threadsPerThreadgroup:",
        this,
        unsafe extern "C-unwind" fn(
            *mut AnyObject,
            Sel,
            objc2_metal::MTLSize,
            objc2_metal::MTLSize,
        )
    );
    unsafe { call(this, sel, groups, threads) };
    state::observe(|capturer| {
        push_indirect_command(
            capturer,
            this,
            md::IndirectCommand::Compute(md::IndirectComputeCommand::DispatchThreadgroups {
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
            }),
        );
    });
}

unsafe extern "C-unwind" fn replacement_indirect_dispatch_threads(
    this: *mut AnyObject,
    sel: Sel,
    threads: objc2_metal::MTLSize,
    threads_per_threadgroup: objc2_metal::MTLSize,
) {
    let call = original!(
        "concurrentDispatchThreads:threadsPerThreadgroup:",
        this,
        unsafe extern "C-unwind" fn(
            *mut AnyObject,
            Sel,
            objc2_metal::MTLSize,
            objc2_metal::MTLSize,
        )
    );
    unsafe { call(this, sel, threads, threads_per_threadgroup) };
    state::observe(|capturer| {
        push_indirect_command(
            capturer,
            this,
            md::IndirectCommand::Compute(md::IndirectComputeCommand::DispatchThreads {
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
            }),
        );
    });
}

unsafe extern "C-unwind" fn replacement_indirect_set_imageblock(
    this: *mut AnyObject,
    sel: Sel,
    width: usize,
    height: usize,
) {
    let call = original!(
        "setImageblockWidth:height:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, usize, usize)
    );
    unsafe { call(this, sel, width, height) };
    state::observe(|capturer| {
        push_indirect_command(
            capturer,
            this,
            md::IndirectCommand::Compute(md::IndirectComputeCommand::SetImageblockWidthHeight {
                width: width as u32,
                height: height as u32,
            }),
        );
    });
}

unsafe extern "C-unwind" fn replacement_indirect_set_vertex_buffer_stride(
    this: *mut AnyObject,
    sel: Sel,
    buffer: *mut AnyObject,
    offset: usize,
    stride: usize,
    index: usize,
) {
    let call = original!(
        "setVertexBuffer:offset:attributeStride:atIndex:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject, usize, usize, usize)
    );
    unsafe { call(this, sel, buffer, offset, stride, index) };
    state::observe(|capturer| {
        let resource = resource_option(
            capturer,
            buffer,
            ObjectKind::Buffer,
            "indirect vertex buffer",
        );
        push_indirect_command(
            capturer,
            this,
            md::IndirectCommand::Render(md::IndirectRenderCommand::SetVertexBufferStride {
                index: index as u32,
                resource,
                offset: offset as u64,
                attribute_stride: stride as u64,
            }),
        );
    });
}

unsafe extern "C-unwind" fn replacement_indirect_compute_set_kernel_buffer_stride(
    this: *mut AnyObject,
    sel: Sel,
    buffer: *mut AnyObject,
    offset: usize,
    stride: usize,
    index: usize,
) {
    let call = original!(
        "setKernelBuffer:offset:attributeStride:atIndex:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject, usize, usize, usize)
    );
    unsafe { call(this, sel, buffer, offset, stride, index) };
    state::observe(|capturer| {
        let resource = resource_option(
            capturer,
            buffer,
            ObjectKind::Buffer,
            "indirect kernel buffer",
        );
        push_indirect_command(
            capturer,
            this,
            md::IndirectCommand::Compute(md::IndirectComputeCommand::SetKernelBufferStride {
                index: index as u32,
                resource,
                offset: offset as u64,
                attribute_stride: stride as u64,
            }),
        );
    });
}

unsafe extern "C-unwind" fn replacement_indirect_draw_patches(
    this: *mut AnyObject,
    sel: Sel,
    control_points: usize,
    patch_start: usize,
    patch_count: usize,
    patch_index_buffer: *mut AnyObject,
    patch_index_buffer_offset: usize,
    instance_count: usize,
    base_instance: usize,
    factor_buffer: *mut AnyObject,
    factor_offset: usize,
    factor_stride: usize,
) {
    let call = original!(
        "drawPatches:patchStart:patchCount:patchIndexBuffer:patchIndexBufferOffset:instanceCount:baseInstance:tessellationFactorBuffer:tessellationFactorBufferOffset:tessellationFactorBufferInstanceStride:",
        this,
        unsafe extern "C-unwind" fn(
            *mut AnyObject,
            Sel,
            usize,
            usize,
            usize,
            *mut AnyObject,
            usize,
            usize,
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
            control_points,
            patch_start,
            patch_count,
            patch_index_buffer,
            patch_index_buffer_offset,
            instance_count,
            base_instance,
            factor_buffer,
            factor_offset,
            factor_stride,
        )
    };
    state::observe(|capturer| {
        let patch_index_buffer = resource_option(
            capturer,
            patch_index_buffer,
            ObjectKind::Buffer,
            "indirect patch index buffer",
        );
        let factor_buffer = resource_option(
            capturer,
            factor_buffer,
            ObjectKind::Buffer,
            "indirect tessellation factor buffer",
        )
        .unwrap_or(lampas_core::ObjectId::NONE);
        push_indirect_command(
            capturer,
            this,
            md::IndirectCommand::Render(md::IndirectRenderCommand::DrawPatches(
                md::PatchDrawArguments {
                    control_points: control_points as u32,
                    patch_start: patch_start as u32,
                    patch_count: patch_count as u32,
                    patch_index_buffer,
                    patch_index_buffer_offset: patch_index_buffer_offset as u64,
                    instance_count: instance_count as u32,
                    base_instance: base_instance as u32,
                    tessellation_factor_buffer: factor_buffer,
                    tessellation_factor_buffer_offset: factor_offset as u64,
                    tessellation_factor_buffer_instance_stride: factor_stride as u64,
                },
            )),
        );
    });
}

unsafe extern "C-unwind" fn replacement_indirect_draw_indexed_patches(
    this: *mut AnyObject,
    sel: Sel,
    control_points: usize,
    patch_start: usize,
    patch_count: usize,
    patch_index_buffer: *mut AnyObject,
    patch_index_buffer_offset: usize,
    control_point_index_buffer: *mut AnyObject,
    control_point_index_buffer_offset: usize,
    instance_count: usize,
    base_instance: usize,
    factor_buffer: *mut AnyObject,
    factor_offset: usize,
    factor_stride: usize,
) {
    let call = original!(
        "drawIndexedPatches:patchStart:patchCount:patchIndexBuffer:patchIndexBufferOffset:controlPointIndexBuffer:controlPointIndexBufferOffset:instanceCount:baseInstance:tessellationFactorBuffer:tessellationFactorBufferOffset:tessellationFactorBufferInstanceStride:",
        this,
        unsafe extern "C-unwind" fn(
            *mut AnyObject,
            Sel,
            usize,
            usize,
            usize,
            *mut AnyObject,
            usize,
            *mut AnyObject,
            usize,
            usize,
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
            control_points,
            patch_start,
            patch_count,
            patch_index_buffer,
            patch_index_buffer_offset,
            control_point_index_buffer,
            control_point_index_buffer_offset,
            instance_count,
            base_instance,
            factor_buffer,
            factor_offset,
            factor_stride,
        )
    };
    state::observe(|capturer| {
        let patch_index_buffer = resource_option(
            capturer,
            patch_index_buffer,
            ObjectKind::Buffer,
            "indirect patch index buffer",
        );
        let control_point_index_buffer = resource_option(
            capturer,
            control_point_index_buffer,
            ObjectKind::Buffer,
            "indirect control point index buffer",
        )
        .unwrap_or(lampas_core::ObjectId::NONE);
        let factor_buffer = resource_option(
            capturer,
            factor_buffer,
            ObjectKind::Buffer,
            "indirect tessellation factor buffer",
        )
        .unwrap_or(lampas_core::ObjectId::NONE);
        push_indirect_command(
            capturer,
            this,
            md::IndirectCommand::Render(md::IndirectRenderCommand::DrawIndexedPatches(
                md::IndexedPatchDrawArguments {
                    control_points: control_points as u32,
                    patch_start: patch_start as u32,
                    patch_count: patch_count as u32,
                    patch_index_buffer,
                    patch_index_buffer_offset: patch_index_buffer_offset as u64,
                    control_point_index_buffer,
                    control_point_index_buffer_offset: control_point_index_buffer_offset as u64,
                    instance_count: instance_count as u32,
                    base_instance: base_instance as u32,
                    tessellation_factor_buffer: factor_buffer,
                    tessellation_factor_buffer_offset: factor_offset as u64,
                    tessellation_factor_buffer_instance_stride: factor_stride as u64,
                },
            )),
        );
    });
}

unsafe extern "C-unwind" fn replacement_indirect_draw_mesh_threadgroups(
    this: *mut AnyObject,
    sel: Sel,
    groups: objc2_metal::MTLSize,
    object_threads: objc2_metal::MTLSize,
    mesh_threads: objc2_metal::MTLSize,
) {
    let call = original!(
        "drawMeshThreadgroups:threadsPerObjectThreadgroup:threadsPerMeshThreadgroup:",
        this,
        unsafe extern "C-unwind" fn(
            *mut AnyObject,
            Sel,
            objc2_metal::MTLSize,
            objc2_metal::MTLSize,
            objc2_metal::MTLSize,
        )
    );
    unsafe { call(this, sel, groups, object_threads, mesh_threads) };
    state::observe(|capturer| {
        push_indirect_command(
            capturer,
            this,
            md::IndirectCommand::Render(md::IndirectRenderCommand::DrawMeshThreadgroups {
                threadgroups: [
                    groups.width as u32,
                    groups.height as u32,
                    groups.depth as u32,
                ],
                threads_per_object: [
                    object_threads.width as u32,
                    object_threads.height as u32,
                    object_threads.depth as u32,
                ],
                threads_per_mesh: [
                    mesh_threads.width as u32,
                    mesh_threads.height as u32,
                    mesh_threads.depth as u32,
                ],
            }),
        );
    });
}

unsafe extern "C-unwind" fn replacement_indirect_draw_mesh_threads(
    this: *mut AnyObject,
    sel: Sel,
    threads: objc2_metal::MTLSize,
    object_threads: objc2_metal::MTLSize,
    mesh_threads: objc2_metal::MTLSize,
) {
    let call = original!(
        "drawMeshThreads:threadsPerObjectThreadgroup:threadsPerMeshThreadgroup:",
        this,
        unsafe extern "C-unwind" fn(
            *mut AnyObject,
            Sel,
            objc2_metal::MTLSize,
            objc2_metal::MTLSize,
            objc2_metal::MTLSize,
        )
    );
    unsafe { call(this, sel, threads, object_threads, mesh_threads) };
    state::observe(|capturer| {
        push_indirect_command(
            capturer,
            this,
            md::IndirectCommand::Render(md::IndirectRenderCommand::DrawMeshThreads {
                threads: [
                    threads.width as u32,
                    threads.height as u32,
                    threads.depth as u32,
                ],
                threads_per_object: [
                    object_threads.width as u32,
                    object_threads.height as u32,
                    object_threads.depth as u32,
                ],
                threads_per_mesh: [
                    mesh_threads.width as u32,
                    mesh_threads.height as u32,
                    mesh_threads.depth as u32,
                ],
            }),
        );
    });
}

unsafe extern "C-unwind" fn replacement_indirect_set_stage_region(
    this: *mut AnyObject,
    sel: Sel,
    region: MTLRegion,
) {
    let call = original!(
        "setStageInRegion:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, MTLRegion)
    );
    unsafe { call(this, sel, region) };
    state::observe(|capturer| {
        push_indirect_command(
            capturer,
            this,
            md::IndirectCommand::Compute(md::IndirectComputeCommand::SetStageInRegion {
                origin: [
                    region.origin.x as u64,
                    region.origin.y as u64,
                    region.origin.z as u64,
                ],
                size: [
                    region.size.width as u64,
                    region.size.height as u64,
                    region.size.depth as u64,
                ],
            }),
        );
    });
}

unsafe extern "C-unwind" fn replacement_execute_indirect_range(
    this: *mut AnyObject,
    sel: Sel,
    buffer: *mut AnyObject,
    range: NSRange,
) {
    let call = original!(
        "executeCommandsInBuffer:withRange:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject, NSRange)
    );
    unsafe { call(this, sel, buffer, range) };
    with_encoder(this, |capturer, owner| {
        let buffer = resource_option(
            capturer,
            buffer,
            ObjectKind::IndirectCommandBuffer,
            "indirect command buffer",
        );
        if let Some(buffer) = buffer {
            push_encoder_command(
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

unsafe extern "C-unwind" fn replacement_execute_indirect_buffer(
    this: *mut AnyObject,
    sel: Sel,
    buffer: *mut AnyObject,
    range_buffer: *mut AnyObject,
    offset: usize,
) {
    let call = original!(
        "executeCommandsInBuffer:indirectBuffer:indirectBufferOffset:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject, *mut AnyObject, usize)
    );
    unsafe { call(this, sel, buffer, range_buffer, offset) };
    with_encoder(this, |capturer, owner| {
        let buffer = resource_option(
            capturer,
            buffer,
            ObjectKind::IndirectCommandBuffer,
            "indirect command buffer",
        );
        let range_buffer = resource_option(
            capturer,
            range_buffer,
            ObjectKind::Buffer,
            "indirect range buffer",
        );
        if let (Some(buffer), Some(range_buffer)) = (buffer, range_buffer) {
            push_encoder_command(
                capturer,
                owner,
                md::Command::ExecuteIndirect {
                    buffer,
                    range: md::IndirectRange::Buffer {
                        buffer: range_buffer,
                        offset: offset as u64,
                    },
                },
            );
        }
    });
}

unsafe extern "C-unwind" fn replacement_end_encoding(this: *mut AnyObject, sel: Sel) {
    let call = original!(
        "endEncoding",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel)
    );
    unsafe { call(this, sel) };
    state::observe(|capturer| {
        if let Some(owner) = capturer.encoder_owner.remove(&(this as usize)) {
            capturer
                .encoder_tessellation_factor
                .remove(&(this as usize));
            push_encoder_command(capturer, owner, md::Command::EndEncoding);
        }
    });
}

unsafe extern "C-unwind" fn replacement_set_tessellation_factor_buffer(
    this: *mut AnyObject,
    sel: Sel,
    buffer: *mut AnyObject,
    offset: usize,
    instance_stride: usize,
) {
    let call = original!(
        "setTessellationFactorBuffer:offset:instanceStride:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject, usize, usize)
    );
    unsafe { call(this, sel, buffer, offset, instance_stride) };
    with_encoder(this, |capturer, _owner| {
        let resource = resource_option(
            capturer,
            buffer,
            ObjectKind::Buffer,
            "tessellation factor buffer",
        );
        capturer.encoder_tessellation_factor.insert(
            this as usize,
            (resource, offset as u64, instance_stride as u64),
        );
    });
}

unsafe extern "C-unwind" fn replacement_set_tessellation_factor_scale(
    this: *mut AnyObject,
    sel: Sel,
    scale: f32,
) {
    let call = original!(
        "setTessellationFactorScale:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, f32)
    );
    unsafe { call(this, sel, scale) };
    with_encoder(this, |capturer, owner| {
        push_encoder_command(
            capturer,
            owner,
            md::Command::SetTessellationFactorScale(scale),
        );
    });
}

unsafe extern "C-unwind" fn replacement_draw_patches(
    this: *mut AnyObject,
    sel: Sel,
    control_points: usize,
    patch_start: usize,
    patch_count: usize,
    patch_index_buffer: *mut AnyObject,
    patch_index_buffer_offset: usize,
    instance_count: usize,
    base_instance: usize,
) {
    let call = original!(
        "drawPatches:patchStart:patchCount:patchIndexBuffer:patchIndexBufferOffset:instanceCount:baseInstance:",
        this,
        unsafe extern "C-unwind" fn(
            *mut AnyObject,
            Sel,
            usize,
            usize,
            usize,
            *mut AnyObject,
            usize,
            usize,
            usize,
        )
    );
    unsafe {
        call(
            this,
            sel,
            control_points,
            patch_start,
            patch_count,
            patch_index_buffer,
            patch_index_buffer_offset,
            instance_count,
            base_instance,
        )
    };
    with_encoder(this, |capturer, owner| {
        let patch_buffer = resource_option(
            capturer,
            patch_index_buffer,
            ObjectKind::Buffer,
            "patch index buffer",
        );
        let (factor_buffer, factor_offset, factor_stride) = capturer
            .encoder_tessellation_factor
            .get(&(this as usize))
            .copied()
            .unwrap_or((None, 0, 0));
        push_encoder_command(
            capturer,
            owner,
            md::Command::DrawPatches(md::PatchDrawArguments {
                control_points: control_points as u32,
                patch_start: patch_start as u32,
                patch_count: patch_count as u32,
                patch_index_buffer: patch_buffer,
                patch_index_buffer_offset: patch_index_buffer_offset as u64,
                instance_count: instance_count as u32,
                base_instance: base_instance as u32,
                tessellation_factor_buffer: factor_buffer.unwrap_or(lampas_core::ObjectId::NONE),
                tessellation_factor_buffer_offset: factor_offset,
                tessellation_factor_buffer_instance_stride: factor_stride,
            }),
        );
    });
}

unsafe extern "C-unwind" fn replacement_draw_indexed_patches(
    this: *mut AnyObject,
    sel: Sel,
    control_points: usize,
    patch_start: usize,
    patch_count: usize,
    patch_index_buffer: *mut AnyObject,
    patch_index_buffer_offset: usize,
    control_point_index_buffer: *mut AnyObject,
    control_point_index_buffer_offset: usize,
    instance_count: usize,
    base_instance: usize,
) {
    let call = original!(
        "drawIndexedPatches:patchStart:patchCount:patchIndexBuffer:patchIndexBufferOffset:controlPointIndexBuffer:controlPointIndexBufferOffset:instanceCount:baseInstance:",
        this,
        unsafe extern "C-unwind" fn(
            *mut AnyObject,
            Sel,
            usize,
            usize,
            usize,
            *mut AnyObject,
            usize,
            *mut AnyObject,
            usize,
            usize,
            usize,
        )
    );
    unsafe {
        call(
            this,
            sel,
            control_points,
            patch_start,
            patch_count,
            patch_index_buffer,
            patch_index_buffer_offset,
            control_point_index_buffer,
            control_point_index_buffer_offset,
            instance_count,
            base_instance,
        )
    };
    with_encoder(this, |capturer, owner| {
        let patch_buffer = resource_option(
            capturer,
            patch_index_buffer,
            ObjectKind::Buffer,
            "patch index buffer",
        );
        let control_buffer = resource_option(
            capturer,
            control_point_index_buffer,
            ObjectKind::Buffer,
            "control point index buffer",
        )
        .unwrap_or(lampas_core::ObjectId::NONE);
        let (factor_buffer, factor_offset, factor_stride) = capturer
            .encoder_tessellation_factor
            .get(&(this as usize))
            .copied()
            .unwrap_or((None, 0, 0));
        push_encoder_command(
            capturer,
            owner,
            md::Command::DrawIndexedPatches(md::IndexedPatchDrawArguments {
                control_points: control_points as u32,
                patch_start: patch_start as u32,
                patch_count: patch_count as u32,
                patch_index_buffer: patch_buffer,
                patch_index_buffer_offset: patch_index_buffer_offset as u64,
                control_point_index_buffer: control_buffer,
                control_point_index_buffer_offset: control_point_index_buffer_offset as u64,
                instance_count: instance_count as u32,
                base_instance: base_instance as u32,
                tessellation_factor_buffer: factor_buffer.unwrap_or(lampas_core::ObjectId::NONE),
                tessellation_factor_buffer_offset: factor_offset,
                tessellation_factor_buffer_instance_stride: factor_stride,
            }),
        );
    });
}

fn object_option(
    capturer: &mut Capturer,
    pointer: *mut AnyObject,
    kind: ObjectKind,
    label: &str,
) -> Option<Option<lampas_core::ObjectId>> {
    if pointer.is_null() {
        return Some(None);
    }
    match capturer.lookup(pointer as usize, kind) {
        Some(id) => Some(Some(id)),
        None => {
            capturer.note_blocker(format!(
                "Metal {label} used by a captured call was not created through a captured call"
            ));
            None
        }
    }
}

unsafe extern "C-unwind" fn replacement_device_function_handle(
    this: *mut AnyObject,
    sel: Sel,
    function: *mut AnyObject,
) -> *mut AnyObject {
    let call = original!(
        "functionHandleWithFunction:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject) -> *mut AnyObject
    );
    let result = unsafe { call(this, sel, function) };
    if !result.is_null() {
        state::observe(|capturer| {
            if let Some(function) = capturer.lookup(function as usize, ObjectKind::Function) {
                metadata::register_function_handle(
                    capturer,
                    result,
                    md::FunctionHandle::Function { function },
                );
            } else {
                capturer.note_blocker(
                    "Metal function handle references a function that was not captured",
                );
            }
        });
    }
    result
}

unsafe extern "C-unwind" fn replacement_device_binary_function_handle(
    this: *mut AnyObject,
    sel: Sel,
    function: *mut AnyObject,
) -> *mut AnyObject {
    let call = original!(
        "functionHandleWithBinaryFunction:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject) -> *mut AnyObject
    );
    let result = unsafe { call(this, sel, function) };
    if !result.is_null() {
        state::observe(|capturer| {
            if let Some(binary) = capturer.lookup(function as usize, ObjectKind::BinaryFunction) {
                metadata::register_function_handle(
                    capturer,
                    result,
                    md::FunctionHandle::BinaryFunction { binary },
                );
            } else {
                capturer.note_blocker(
                    "Metal function handle references a binary function that was not captured",
                );
            }
        });
    }
    result
}

unsafe extern "C-unwind" fn replacement_compute_pipeline_handle_name(
    this: *mut AnyObject,
    sel: Sel,
    name: *mut AnyObject,
) -> *mut AnyObject {
    let call = original!(
        "functionHandleWithName:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject) -> *mut AnyObject
    );
    let result = unsafe { call(this, sel, name) };
    if !result.is_null() {
        let name = if name.is_null() {
            String::new()
        } else {
            unsafe { metadata::nsstring(name) }.to_string()
        };
        state::observe(|capturer| {
            if let Some(pipeline) = capturer.lookup(this as usize, ObjectKind::ComputePipeline) {
                metadata::register_function_handle(
                    capturer,
                    result,
                    md::FunctionHandle::ComputePipelineName { pipeline, name },
                );
            } else {
                capturer.note_blocker(
                    "Metal function handle comes from a compute pipeline that was not captured",
                );
            }
        });
    }
    result
}

unsafe extern "C-unwind" fn replacement_compute_pipeline_handle_function(
    this: *mut AnyObject,
    sel: Sel,
    function: *mut AnyObject,
) -> *mut AnyObject {
    let call = original!(
        "functionHandleWithFunction:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject) -> *mut AnyObject
    );
    let result = unsafe { call(this, sel, function) };
    if !result.is_null() {
        state::observe(|capturer| {
            let Some(pipeline) = capturer.lookup(this as usize, ObjectKind::ComputePipeline) else {
                capturer.note_blocker(
                    "Metal function handle comes from a compute pipeline that was not captured",
                );
                return;
            };
            let Some(function) = capturer.lookup(function as usize, ObjectKind::Function) else {
                capturer.note_blocker(
                    "Metal function handle references a function that was not captured",
                );
                return;
            };
            metadata::register_function_handle(
                capturer,
                result,
                md::FunctionHandle::ComputePipelineFunction { pipeline, function },
            );
        });
    }
    result
}

unsafe extern "C-unwind" fn replacement_compute_pipeline_handle_binary(
    this: *mut AnyObject,
    sel: Sel,
    function: *mut AnyObject,
) -> *mut AnyObject {
    let call = original!(
        "functionHandleWithBinaryFunction:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject) -> *mut AnyObject
    );
    let result = unsafe { call(this, sel, function) };
    if !result.is_null() {
        state::observe(|capturer| {
            let Some(pipeline) = capturer.lookup(this as usize, ObjectKind::ComputePipeline) else {
                capturer.note_blocker(
                    "Metal function handle comes from a compute pipeline that was not captured",
                );
                return;
            };
            let Some(binary) = capturer.lookup(function as usize, ObjectKind::BinaryFunction)
            else {
                capturer.note_blocker(
                    "Metal function handle references a binary function that was not captured",
                );
                return;
            };
            metadata::register_function_handle(
                capturer,
                result,
                md::FunctionHandle::ComputePipelineBinary { pipeline, binary },
            );
        });
    }
    result
}

unsafe extern "C-unwind" fn replacement_render_pipeline_handle_name(
    this: *mut AnyObject,
    sel: Sel,
    name: *mut AnyObject,
    stage: usize,
) -> *mut AnyObject {
    let call = original!(
        "functionHandleWithName:stage:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject, usize) -> *mut AnyObject
    );
    let result = unsafe { call(this, sel, name, stage) };
    if !result.is_null() {
        let name = if name.is_null() {
            String::new()
        } else {
            unsafe { metadata::nsstring(name) }.to_string()
        };
        state::observe(|capturer| {
            if let Some(pipeline) = capturer.lookup(this as usize, ObjectKind::RenderPipeline) {
                metadata::register_function_handle(
                    capturer,
                    result,
                    md::FunctionHandle::RenderPipelineName {
                        pipeline,
                        name,
                        stage: stage as u32,
                    },
                );
            } else {
                capturer.note_blocker(
                    "Metal function handle comes from a render pipeline that was not captured",
                );
            }
        });
    }
    result
}

unsafe extern "C-unwind" fn replacement_render_pipeline_handle_function(
    this: *mut AnyObject,
    sel: Sel,
    function: *mut AnyObject,
    stage: usize,
) -> *mut AnyObject {
    let call = original!(
        "functionHandleWithFunction:stage:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject, usize) -> *mut AnyObject
    );
    let result = unsafe { call(this, sel, function, stage) };
    if !result.is_null() {
        state::observe(|capturer| {
            let Some(pipeline) = capturer.lookup(this as usize, ObjectKind::RenderPipeline) else {
                capturer.note_blocker(
                    "Metal function handle comes from a render pipeline that was not captured",
                );
                return;
            };
            let Some(function) = capturer.lookup(function as usize, ObjectKind::Function) else {
                capturer.note_blocker(
                    "Metal function handle references a function that was not captured",
                );
                return;
            };
            metadata::register_function_handle(
                capturer,
                result,
                md::FunctionHandle::RenderPipelineFunction {
                    pipeline,
                    function,
                    stage: stage as u32,
                },
            );
        });
    }
    result
}

unsafe extern "C-unwind" fn replacement_render_pipeline_handle_binary(
    this: *mut AnyObject,
    sel: Sel,
    function: *mut AnyObject,
    stage: usize,
) -> *mut AnyObject {
    let call = original!(
        "functionHandleWithBinaryFunction:stage:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject, usize) -> *mut AnyObject
    );
    let result = unsafe { call(this, sel, function, stage) };
    if !result.is_null() {
        state::observe(|capturer| {
            let Some(pipeline) = capturer.lookup(this as usize, ObjectKind::RenderPipeline) else {
                capturer.note_blocker(
                    "Metal function handle comes from a render pipeline that was not captured",
                );
                return;
            };
            let Some(binary) = capturer.lookup(function as usize, ObjectKind::BinaryFunction)
            else {
                capturer.note_blocker(
                    "Metal function handle references a binary function that was not captured",
                );
                return;
            };
            metadata::register_function_handle(
                capturer,
                result,
                md::FunctionHandle::RenderPipelineBinary {
                    pipeline,
                    binary,
                    stage: stage as u32,
                },
            );
        });
    }
    result
}

fn install_visible_function_table(table: *mut AnyObject) {
    let _ = install_optional(
        table,
        "setFunction:atIndex:",
        sel!(setFunction:atIndex:),
        replacement_visible_set_function as *const () as usize,
    );
    let _ = install_optional(
        table,
        "setFunctions:withRange:",
        sel!(setFunctions:withRange:),
        replacement_visible_set_functions_range as *const () as usize,
    );
}

fn install_intersection_function_table(table: *mut AnyObject) {
    let _ = install_optional(
        table,
        "setBuffer:offset:atIndex:",
        sel!(setBuffer:offset:atIndex:),
        replacement_intersection_set_buffer as *const () as usize,
    );
    let _ = install_optional(
        table,
        "setBuffers:offsets:withRange:",
        sel!(setBuffers:offsets:withRange:),
        replacement_intersection_set_buffers_range as *const () as usize,
    );
    let _ = install_optional(
        table,
        "setFunction:atIndex:",
        sel!(setFunction:atIndex:),
        replacement_intersection_set_function as *const () as usize,
    );
    let _ = install_optional(
        table,
        "setFunctions:withRange:",
        sel!(setFunctions:withRange:),
        replacement_intersection_set_functions_range as *const () as usize,
    );
    let _ = install_optional(
        table,
        "setOpaqueTriangleIntersectionFunctionWithSignature:atIndex:",
        sel!(setOpaqueTriangleIntersectionFunctionWithSignature:atIndex:),
        replacement_intersection_set_opaque_triangle as *const () as usize,
    );
    let _ = install_optional(
        table,
        "setOpaqueTriangleIntersectionFunctionWithSignature:withRange:",
        sel!(setOpaqueTriangleIntersectionFunctionWithSignature:withRange:),
        replacement_intersection_set_opaque_triangles_range as *const () as usize,
    );
    let _ = install_optional(
        table,
        "setOpaqueCurveIntersectionFunctionWithSignature:atIndex:",
        sel!(setOpaqueCurveIntersectionFunctionWithSignature:atIndex:),
        replacement_intersection_set_opaque_curve as *const () as usize,
    );
    let _ = install_optional(
        table,
        "setOpaqueCurveIntersectionFunctionWithSignature:withRange:",
        sel!(setOpaqueCurveIntersectionFunctionWithSignature:withRange:),
        replacement_intersection_set_opaque_curves_range as *const () as usize,
    );
    let _ = install_optional(
        table,
        "setVisibleFunctionTable:atBufferIndex:",
        sel!(setVisibleFunctionTable:atBufferIndex:),
        replacement_intersection_set_visible_table as *const () as usize,
    );
    let _ = install_optional(
        table,
        "setVisibleFunctionTables:withBufferRange:",
        sel!(setVisibleFunctionTables:withBufferRange:),
        replacement_intersection_set_visible_tables_range as *const () as usize,
    );
}

unsafe extern "C-unwind" fn replacement_new_visible_function_table_compute(
    this: *mut AnyObject,
    sel: Sel,
    descriptor: *mut AnyObject,
) -> *mut AnyObject {
    let call = original!(
        "newVisibleFunctionTableWithDescriptor:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject) -> *mut AnyObject
    );
    let result = unsafe { call(this, sel, descriptor) };
    if !result.is_null() {
        state::observe(|capturer| {
            let Some(pipeline) = capturer.lookup(this as usize, ObjectKind::ComputePipeline) else {
                capturer.note_blocker(
                    "Metal visible function table comes from a compute pipeline that was not captured",
                );
                return;
            };
            metadata::register_function_table(
                capturer,
                result,
                md::ResourceKind::VisibleFunctionTable(md::FunctionTableDesc {
                    pipeline,
                    stage: 0,
                    function_count: metadata::visible_function_table_count(descriptor),
                }),
            );
        });
        install_visible_function_table(result);
    }
    result
}

unsafe extern "C-unwind" fn replacement_new_visible_function_table_render(
    this: *mut AnyObject,
    sel: Sel,
    descriptor: *mut AnyObject,
    stage: usize,
) -> *mut AnyObject {
    let call = original!(
        "newVisibleFunctionTableWithDescriptor:stage:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject, usize) -> *mut AnyObject
    );
    let result = unsafe { call(this, sel, descriptor, stage) };
    if !result.is_null() {
        state::observe(|capturer| {
            let Some(pipeline) = capturer.lookup(this as usize, ObjectKind::RenderPipeline) else {
                capturer.note_blocker(
                    "Metal visible function table comes from a render pipeline that was not captured",
                );
                return;
            };
            metadata::register_function_table(
                capturer,
                result,
                md::ResourceKind::VisibleFunctionTable(md::FunctionTableDesc {
                    pipeline,
                    stage: stage as u32,
                    function_count: metadata::visible_function_table_count(descriptor),
                }),
            );
        });
        install_visible_function_table(result);
    }
    result
}

unsafe extern "C-unwind" fn replacement_new_intersection_function_table_compute(
    this: *mut AnyObject,
    sel: Sel,
    descriptor: *mut AnyObject,
) -> *mut AnyObject {
    let call = original!(
        "newIntersectionFunctionTableWithDescriptor:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject) -> *mut AnyObject
    );
    let result = unsafe { call(this, sel, descriptor) };
    if !result.is_null() {
        state::observe(|capturer| {
            let Some(pipeline) = capturer.lookup(this as usize, ObjectKind::ComputePipeline) else {
                capturer.note_blocker(
                    "Metal intersection function table comes from a compute pipeline that was not captured",
                );
                return;
            };
            metadata::register_function_table(
                capturer,
                result,
                md::ResourceKind::IntersectionFunctionTable(md::FunctionTableDesc {
                    pipeline,
                    stage: 0,
                    function_count: metadata::intersection_function_table_count(descriptor),
                }),
            );
        });
        install_intersection_function_table(result);
    }
    result
}

unsafe extern "C-unwind" fn replacement_new_intersection_function_table_render(
    this: *mut AnyObject,
    sel: Sel,
    descriptor: *mut AnyObject,
    stage: usize,
) -> *mut AnyObject {
    let call = original!(
        "newIntersectionFunctionTableWithDescriptor:stage:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject, usize) -> *mut AnyObject
    );
    let result = unsafe { call(this, sel, descriptor, stage) };
    if !result.is_null() {
        state::observe(|capturer| {
            let Some(pipeline) = capturer.lookup(this as usize, ObjectKind::RenderPipeline) else {
                capturer.note_blocker(
                    "Metal intersection function table comes from a render pipeline that was not captured",
                );
                return;
            };
            metadata::register_function_table(
                capturer,
                result,
                md::ResourceKind::IntersectionFunctionTable(md::FunctionTableDesc {
                    pipeline,
                    stage: stage as u32,
                    function_count: metadata::intersection_function_table_count(descriptor),
                }),
            );
        });
        install_intersection_function_table(result);
    }
    result
}

unsafe extern "C-unwind" fn replacement_visible_set_function(
    this: *mut AnyObject,
    sel: Sel,
    function: *mut AnyObject,
    index: usize,
) {
    let call = original!(
        "setFunction:atIndex:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject, usize)
    );
    unsafe { call(this, sel, function, index) };
    state::observe(|capturer| {
        let Some(table) = capturer.lookup(this as usize, ObjectKind::VisibleFunctionTable) else {
            capturer.note_blocker(
                "Metal visible function table was modified through an uncaptured object",
            );
            return;
        };
        let Some(value) = object_option(
            capturer,
            function,
            ObjectKind::FunctionHandle,
            "function handle",
        ) else {
            return;
        };
        if let Some(md::FunctionTableState::Visible { functions }) =
            capturer.function_table_states.get_mut(&table)
        {
            functions.insert(index as u32, value);
        }
    });
}

unsafe extern "C-unwind" fn replacement_visible_set_functions_range(
    this: *mut AnyObject,
    sel: Sel,
    functions: *const *mut AnyObject,
    range: NSRange,
) {
    let call = original!(
        "setFunctions:withRange:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *const *mut AnyObject, NSRange)
    );
    unsafe { call(this, sel, functions, range) };
    state::observe(|capturer| {
        let Some(table) = capturer.lookup(this as usize, ObjectKind::VisibleFunctionTable) else {
            capturer.note_blocker(
                "Metal visible function table was modified through an uncaptured object",
            );
            return;
        };
        if functions.is_null() {
            if range.length != 0 {
                capturer.note_blocker(
                    "Metal visible function table range setter received a null array",
                );
            }
            return;
        }
        let pointers = unsafe { std::slice::from_raw_parts(functions, range.length) };
        let mut updates = Vec::with_capacity(range.length);
        for (offset, pointer) in pointers.iter().enumerate() {
            let Some(value) = object_option(
                capturer,
                *pointer,
                ObjectKind::FunctionHandle,
                "function handle",
            ) else {
                return;
            };
            let index = range.location + offset;
            let Ok(index) = u32::try_from(index) else {
                capturer.note_blocker("Metal visible function table index exceeds u32");
                return;
            };
            updates.push((index, value));
        }
        if let Some(md::FunctionTableState::Visible { functions }) =
            capturer.function_table_states.get_mut(&table)
        {
            for (index, value) in updates {
                functions.insert(index, value);
            }
        }
    });
}

unsafe extern "C-unwind" fn replacement_intersection_set_buffer(
    this: *mut AnyObject,
    sel: Sel,
    buffer: *mut AnyObject,
    offset: usize,
    index: usize,
) {
    let call = original!(
        "setBuffer:offset:atIndex:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject, usize, usize)
    );
    unsafe { call(this, sel, buffer, offset, index) };
    state::observe(|capturer| {
        let Some(table) = capturer.lookup(this as usize, ObjectKind::IntersectionFunctionTable)
        else {
            capturer.note_blocker(
                "Metal intersection function table was modified through an uncaptured object",
            );
            return;
        };
        let Some(buffer) = object_option(
            capturer,
            buffer,
            ObjectKind::Buffer,
            "function table buffer",
        ) else {
            return;
        };
        if let Some(md::FunctionTableState::Intersection { buffers, .. }) =
            capturer.function_table_states.get_mut(&table)
        {
            buffers.insert(
                index as u32,
                md::FunctionBufferBinding {
                    buffer,
                    offset: offset as u64,
                },
            );
        }
    });
}

unsafe extern "C-unwind" fn replacement_intersection_set_buffers_range(
    this: *mut AnyObject,
    sel: Sel,
    buffers: *const *mut AnyObject,
    offsets: *const usize,
    range: NSRange,
) {
    let call = original!(
        "setBuffers:offsets:withRange:",
        this,
        unsafe extern "C-unwind" fn(
            *mut AnyObject,
            Sel,
            *const *mut AnyObject,
            *const usize,
            NSRange,
        )
    );
    unsafe { call(this, sel, buffers, offsets, range) };
    state::observe(|capturer| {
        let Some(table) = capturer.lookup(this as usize, ObjectKind::IntersectionFunctionTable)
        else {
            capturer.note_blocker(
                "Metal intersection function table was modified through an uncaptured object",
            );
            return;
        };
        if buffers.is_null() || offsets.is_null() {
            if range.length != 0 {
                capturer.note_blocker(
                    "Metal intersection function table range buffer setter received a null array",
                );
            }
            return;
        }
        let buffer_pointers = unsafe { std::slice::from_raw_parts(buffers, range.length) };
        let offset_values = unsafe { std::slice::from_raw_parts(offsets, range.length) };
        let mut updates = Vec::with_capacity(range.length);
        for offset in 0..range.length {
            let Some(buffer) = object_option(
                capturer,
                buffer_pointers[offset],
                ObjectKind::Buffer,
                "function table buffer",
            ) else {
                return;
            };
            let index = range.location + offset;
            let Ok(index) = u32::try_from(index) else {
                capturer.note_blocker("Metal intersection function table index exceeds u32");
                return;
            };
            updates.push((
                index,
                md::FunctionBufferBinding {
                    buffer,
                    offset: offset_values[offset] as u64,
                },
            ));
        }
        if let Some(md::FunctionTableState::Intersection { buffers, .. }) =
            capturer.function_table_states.get_mut(&table)
        {
            for (index, binding) in updates {
                buffers.insert(index, binding);
            }
        }
    });
}

unsafe extern "C-unwind" fn replacement_intersection_set_function(
    this: *mut AnyObject,
    sel: Sel,
    function: *mut AnyObject,
    index: usize,
) {
    let call = original!(
        "setFunction:atIndex:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject, usize)
    );
    unsafe { call(this, sel, function, index) };
    state::observe(|capturer| {
        let Some(table) = capturer.lookup(this as usize, ObjectKind::IntersectionFunctionTable)
        else {
            capturer.note_blocker(
                "Metal intersection function table was modified through an uncaptured object",
            );
            return;
        };
        let Some(value) = object_option(
            capturer,
            function,
            ObjectKind::FunctionHandle,
            "function handle",
        ) else {
            return;
        };
        if let Some(md::FunctionTableState::Intersection { functions, .. }) =
            capturer.function_table_states.get_mut(&table)
        {
            functions.insert(index as u32, value);
        }
    });
}

unsafe extern "C-unwind" fn replacement_intersection_set_functions_range(
    this: *mut AnyObject,
    sel: Sel,
    functions: *const *mut AnyObject,
    range: NSRange,
) {
    let call = original!(
        "setFunctions:withRange:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *const *mut AnyObject, NSRange)
    );
    unsafe { call(this, sel, functions, range) };
    state::observe(|capturer| {
        let Some(table) = capturer.lookup(this as usize, ObjectKind::IntersectionFunctionTable)
        else {
            capturer.note_blocker(
                "Metal intersection function table was modified through an uncaptured object",
            );
            return;
        };
        if functions.is_null() {
            if range.length != 0 {
                capturer.note_blocker(
                    "Metal intersection function table range function setter received a null array",
                );
            }
            return;
        }
        let pointers = unsafe { std::slice::from_raw_parts(functions, range.length) };
        let mut updates = Vec::with_capacity(range.length);
        for (offset, pointer) in pointers.iter().enumerate() {
            let Some(value) = object_option(
                capturer,
                *pointer,
                ObjectKind::FunctionHandle,
                "function handle",
            ) else {
                return;
            };
            let index = range.location + offset;
            let Ok(index) = u32::try_from(index) else {
                capturer.note_blocker("Metal intersection function table index exceeds u32");
                return;
            };
            updates.push((index, value));
        }
        if let Some(md::FunctionTableState::Intersection { functions, .. }) =
            capturer.function_table_states.get_mut(&table)
        {
            for (index, value) in updates {
                functions.insert(index, value);
            }
        }
    });
}

unsafe extern "C-unwind" fn replacement_intersection_set_opaque_triangle(
    this: *mut AnyObject,
    sel: Sel,
    signature: usize,
    index: usize,
) {
    let call = original!(
        "setOpaqueTriangleIntersectionFunctionWithSignature:atIndex:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, usize, usize)
    );
    unsafe { call(this, sel, signature, index) };
    state::observe(|capturer| {
        let Some(table) = capturer.lookup(this as usize, ObjectKind::IntersectionFunctionTable)
        else {
            capturer.note_blocker(
                "Metal intersection function table was modified through an uncaptured object",
            );
            return;
        };
        if let Some(md::FunctionTableState::Intersection {
            opaque_triangles, ..
        }) = capturer.function_table_states.get_mut(&table)
        {
            opaque_triangles.insert(index as u32, signature as u64);
        }
    });
}

unsafe extern "C-unwind" fn replacement_intersection_set_opaque_triangles_range(
    this: *mut AnyObject,
    sel: Sel,
    signature: usize,
    range: NSRange,
) {
    let call = original!(
        "setOpaqueTriangleIntersectionFunctionWithSignature:withRange:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, usize, NSRange)
    );
    unsafe { call(this, sel, signature, range) };
    state::observe(|capturer| {
        let Some(table) = capturer.lookup(this as usize, ObjectKind::IntersectionFunctionTable)
        else {
            capturer.note_blocker(
                "Metal intersection function table was modified through an uncaptured object",
            );
            return;
        };
        if let Some(md::FunctionTableState::Intersection {
            opaque_triangles, ..
        }) = capturer.function_table_states.get_mut(&table)
        {
            for offset in 0..range.length {
                let Ok(index) = u32::try_from(range.location + offset) else {
                    break;
                };
                opaque_triangles.insert(index, signature as u64);
            }
        }
    });
}

unsafe extern "C-unwind" fn replacement_intersection_set_opaque_curve(
    this: *mut AnyObject,
    sel: Sel,
    signature: usize,
    index: usize,
) {
    let call = original!(
        "setOpaqueCurveIntersectionFunctionWithSignature:atIndex:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, usize, usize)
    );
    unsafe { call(this, sel, signature, index) };
    state::observe(|capturer| {
        let Some(table) = capturer.lookup(this as usize, ObjectKind::IntersectionFunctionTable)
        else {
            capturer.note_blocker(
                "Metal intersection function table was modified through an uncaptured object",
            );
            return;
        };
        if let Some(md::FunctionTableState::Intersection { opaque_curves, .. }) =
            capturer.function_table_states.get_mut(&table)
        {
            opaque_curves.insert(index as u32, signature as u64);
        }
    });
}

unsafe extern "C-unwind" fn replacement_intersection_set_opaque_curves_range(
    this: *mut AnyObject,
    sel: Sel,
    signature: usize,
    range: NSRange,
) {
    let call = original!(
        "setOpaqueCurveIntersectionFunctionWithSignature:withRange:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, usize, NSRange)
    );
    unsafe { call(this, sel, signature, range) };
    state::observe(|capturer| {
        let Some(table) = capturer.lookup(this as usize, ObjectKind::IntersectionFunctionTable)
        else {
            capturer.note_blocker(
                "Metal intersection function table was modified through an uncaptured object",
            );
            return;
        };
        if let Some(md::FunctionTableState::Intersection { opaque_curves, .. }) =
            capturer.function_table_states.get_mut(&table)
        {
            for offset in 0..range.length {
                let Ok(index) = u32::try_from(range.location + offset) else {
                    break;
                };
                opaque_curves.insert(index, signature as u64);
            }
        }
    });
}

unsafe extern "C-unwind" fn replacement_intersection_set_visible_table(
    this: *mut AnyObject,
    sel: Sel,
    table: *mut AnyObject,
    buffer_index: usize,
) {
    let call = original!(
        "setVisibleFunctionTable:atBufferIndex:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject, usize)
    );
    unsafe { call(this, sel, table, buffer_index) };
    state::observe(|capturer| {
        let Some(owner) = capturer.lookup(this as usize, ObjectKind::IntersectionFunctionTable)
        else {
            capturer.note_blocker(
                "Metal intersection function table was modified through an uncaptured object",
            );
            return;
        };
        let Some(value) = object_option(
            capturer,
            table,
            ObjectKind::VisibleFunctionTable,
            "visible function table",
        ) else {
            return;
        };
        if let Some(md::FunctionTableState::Intersection {
            visible_function_tables,
            ..
        }) = capturer.function_table_states.get_mut(&owner)
        {
            visible_function_tables.insert(buffer_index as u32, value);
        }
    });
}

unsafe extern "C-unwind" fn replacement_intersection_set_visible_tables_range(
    this: *mut AnyObject,
    sel: Sel,
    tables: *const *mut AnyObject,
    range: NSRange,
) {
    let call = original!(
        "setVisibleFunctionTables:withBufferRange:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *const *mut AnyObject, NSRange)
    );
    unsafe { call(this, sel, tables, range) };
    state::observe(|capturer| {
        let Some(owner) = capturer.lookup(this as usize, ObjectKind::IntersectionFunctionTable)
        else {
            capturer.note_blocker(
                "Metal intersection function table was modified through an uncaptured object",
            );
            return;
        };
        if tables.is_null() {
            if range.length != 0 {
                capturer.note_blocker(
                    "Metal intersection function table range visible table setter received a null array",
                );
            }
            return;
        }
        let pointers = unsafe { std::slice::from_raw_parts(tables, range.length) };
        let mut updates = Vec::with_capacity(range.length);
        for (offset, pointer) in pointers.iter().enumerate() {
            let Some(value) = object_option(
                capturer,
                *pointer,
                ObjectKind::VisibleFunctionTable,
                "visible function table",
            ) else {
                return;
            };
            let index = range.location + offset;
            let Ok(index) = u32::try_from(index) else {
                capturer.note_blocker("Metal intersection function table index exceeds u32");
                return;
            };
            updates.push((index, value));
        }
        if let Some(md::FunctionTableState::Intersection {
            visible_function_tables,
            ..
        }) = capturer.function_table_states.get_mut(&owner)
        {
            for (index, value) in updates {
                visible_function_tables.insert(index, value);
            }
        }
    });
}

macro_rules! render_ray_binding_replacement {
    ($function:ident, $selector:literal, $stage:expr, $command:ident, $kind:ident, $field:ident, $label:literal) => {
        unsafe extern "C-unwind" fn $function(
            this: *mut AnyObject,
            sel: Sel,
            object: *mut AnyObject,
            index: usize,
        ) {
            let call = original!(
                $selector,
                this,
                unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject, usize)
            );
            unsafe { call(this, sel, object, index) };
            with_encoder(this, |capturer, owner| {
                let value = resource_option(capturer, object, ObjectKind::$kind, $label);
                push_encoder_command(
                    capturer,
                    owner,
                    md::Command::$command {
                        stage: $stage,
                        index: index as u32,
                        $field: value,
                    },
                );
            });
        }
    };
}

render_ray_binding_replacement!(
    replacement_set_vertex_acceleration,
    "setVertexAccelerationStructure:atBufferIndex:",
    md::RENDER_STAGE_VERTEX,
    SetRenderAccelerationStructure,
    AccelerationStructure,
    acceleration_structure,
    "vertex acceleration structure"
);
render_ray_binding_replacement!(
    replacement_set_fragment_acceleration,
    "setFragmentAccelerationStructure:atBufferIndex:",
    md::RENDER_STAGE_FRAGMENT,
    SetRenderAccelerationStructure,
    AccelerationStructure,
    acceleration_structure,
    "fragment acceleration structure"
);
render_ray_binding_replacement!(
    replacement_set_tile_acceleration,
    "setTileAccelerationStructure:atBufferIndex:",
    md::RENDER_STAGE_TILE,
    SetRenderAccelerationStructure,
    AccelerationStructure,
    acceleration_structure,
    "tile acceleration structure"
);
render_ray_binding_replacement!(
    replacement_set_vertex_visible_function_table,
    "setVertexVisibleFunctionTable:atBufferIndex:",
    md::RENDER_STAGE_VERTEX,
    SetRenderVisibleFunctionTable,
    VisibleFunctionTable,
    table,
    "vertex visible function table"
);
render_ray_binding_replacement!(
    replacement_set_fragment_visible_function_table,
    "setFragmentVisibleFunctionTable:atBufferIndex:",
    md::RENDER_STAGE_FRAGMENT,
    SetRenderVisibleFunctionTable,
    VisibleFunctionTable,
    table,
    "fragment visible function table"
);
render_ray_binding_replacement!(
    replacement_set_tile_visible_function_table,
    "setTileVisibleFunctionTable:atBufferIndex:",
    md::RENDER_STAGE_TILE,
    SetRenderVisibleFunctionTable,
    VisibleFunctionTable,
    table,
    "tile visible function table"
);
render_ray_binding_replacement!(
    replacement_set_vertex_intersection_function_table,
    "setVertexIntersectionFunctionTable:atBufferIndex:",
    md::RENDER_STAGE_VERTEX,
    SetRenderIntersectionFunctionTable,
    IntersectionFunctionTable,
    table,
    "vertex intersection function table"
);
render_ray_binding_replacement!(
    replacement_set_fragment_intersection_function_table,
    "setFragmentIntersectionFunctionTable:atBufferIndex:",
    md::RENDER_STAGE_FRAGMENT,
    SetRenderIntersectionFunctionTable,
    IntersectionFunctionTable,
    table,
    "fragment intersection function table"
);
render_ray_binding_replacement!(
    replacement_set_tile_intersection_function_table,
    "setTileIntersectionFunctionTable:atBufferIndex:",
    md::RENDER_STAGE_TILE,
    SetRenderIntersectionFunctionTable,
    IntersectionFunctionTable,
    table,
    "tile intersection function table"
);

macro_rules! compute_ray_binding_replacement {
    ($function:ident, $selector:literal, $command:ident, $kind:ident, $field:ident, $label:literal) => {
        unsafe extern "C-unwind" fn $function(
            this: *mut AnyObject,
            sel: Sel,
            object: *mut AnyObject,
            index: usize,
        ) {
            let call = original!(
                $selector,
                this,
                unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject, usize)
            );
            unsafe { call(this, sel, object, index) };
            with_encoder(this, |capturer, owner| {
                let value = resource_option(capturer, object, ObjectKind::$kind, $label);
                push_encoder_command(
                    capturer,
                    owner,
                    md::Command::$command {
                        index: index as u32,
                        $field: value,
                    },
                );
            });
        }
    };
}

compute_ray_binding_replacement!(
    replacement_set_compute_acceleration,
    "setAccelerationStructure:atBufferIndex:",
    SetComputeAccelerationStructure,
    AccelerationStructure,
    acceleration_structure,
    "compute acceleration structure"
);
compute_ray_binding_replacement!(
    replacement_set_compute_visible_function_table,
    "setVisibleFunctionTable:atBufferIndex:",
    SetComputeVisibleFunctionTable,
    VisibleFunctionTable,
    table,
    "compute visible function table"
);
compute_ray_binding_replacement!(
    replacement_set_compute_intersection_function_table,
    "setIntersectionFunctionTable:atBufferIndex:",
    SetComputeIntersectionFunctionTable,
    IntersectionFunctionTable,
    table,
    "compute intersection function table"
);
