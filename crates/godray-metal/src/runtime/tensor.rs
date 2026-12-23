use objc2::runtime::{AnyObject, Sel};
use objc2::sel;

use godray_model::metal as md;

use super::hook;
use super::metadata;
use super::state::{self, ObjectKind};

macro_rules! orig {
    ($name:literal, $this:expr, $ty:ty) => {{
        let imp = hook::original_imp($name, $this);
        let call: $ty = unsafe { std::mem::transmute(imp) };
        call
    }};
}

pub(super) fn install_device(device: *mut AnyObject) {
    let _ = hook::install_optional(
        device,
        "newTensorWithDescriptor:error:",
        sel!(newTensorWithDescriptor:error:),
        replacement_new_tensor as *const () as usize,
    );
    let _ = hook::install_optional(
        device,
        "newHeapWithDescriptor:",
        sel!(newHeapWithDescriptor:),
        replacement_new_heap as *const () as usize,
    );
}

pub(super) fn install_buffer(buffer: *mut AnyObject) {
    let _ = hook::install_optional(
        buffer,
        "newTensorWithDescriptor:offset:error:",
        sel!(newTensorWithDescriptor:offset:error:),
        replacement_buffer_new_tensor as *const () as usize,
    );
}

fn install_heap(heap: *mut AnyObject) {
    let _ = hook::install_optional(
        heap,
        "newBufferWithLength:options:",
        sel!(newBufferWithLength:options:),
        replacement_heap_new_buffer as *const () as usize,
    );
    let _ = hook::install_optional(
        heap,
        "newBufferWithLength:options:offset:",
        sel!(newBufferWithLength:options:offset:),
        replacement_heap_new_buffer_offset as *const () as usize,
    );
    let _ = hook::install_optional(
        heap,
        "newTextureWithDescriptor:",
        sel!(newTextureWithDescriptor:),
        replacement_heap_new_texture as *const () as usize,
    );
    let _ = hook::install_optional(
        heap,
        "newTextureWithDescriptor:offset:",
        sel!(newTextureWithDescriptor:offset:),
        replacement_heap_new_texture_offset as *const () as usize,
    );
    let _ = hook::install_optional(
        heap,
        "newAccelerationStructureWithSize:",
        sel!(newAccelerationStructureWithSize:),
        replacement_heap_new_acceleration_size as *const () as usize,
    );
    let _ = hook::install_optional(
        heap,
        "newAccelerationStructureWithDescriptor:",
        sel!(newAccelerationStructureWithDescriptor:),
        replacement_heap_new_acceleration_descriptor as *const () as usize,
    );
    let _ = hook::install_optional(
        heap,
        "newAccelerationStructureWithSize:offset:",
        sel!(newAccelerationStructureWithSize:offset:),
        replacement_heap_new_acceleration_size_offset as *const () as usize,
    );
    let _ = hook::install_optional(
        heap,
        "newAccelerationStructureWithDescriptor:offset:",
        sel!(newAccelerationStructureWithDescriptor:offset:),
        replacement_heap_new_acceleration_descriptor_offset as *const () as usize,
    );
}

fn heap_id(capturer: &mut state::Capturer, heap: usize) -> Option<godray_core::ObjectId> {
    let id = capturer.lookup(heap, ObjectKind::Heap);
    if id.is_none() {
        capturer.note_blocker("Metal heap was not created through a captured call");
    }
    id
}

unsafe extern "C-unwind" fn replacement_new_tensor(
    this: *mut AnyObject,
    sel: Sel,
    descriptor: *mut AnyObject,
    error: *mut *mut AnyObject,
) -> *mut AnyObject {
    let call = orig!(
        "newTensorWithDescriptor:error:",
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
            match metadata::tensor_desc(capturer, result, descriptor, None) {
                Ok(desc) => {
                    metadata::register_tensor(capturer, result, desc);
                }
                Err(message) => {
                    capturer.note_blocker(format!("Metal tensor is not captured: {message}"))
                }
            }
        });
    }
    result
}

unsafe extern "C-unwind" fn replacement_buffer_new_tensor(
    this: *mut AnyObject,
    sel: Sel,
    descriptor: *mut AnyObject,
    offset: usize,
    error: *mut *mut AnyObject,
) -> *mut AnyObject {
    let call = orig!(
        "newTensorWithDescriptor:offset:error:",
        this,
        unsafe extern "C-unwind" fn(
            *mut AnyObject,
            Sel,
            *mut AnyObject,
            usize,
            *mut *mut AnyObject,
        ) -> *mut AnyObject
    );
    let result = unsafe { call(this, sel, descriptor, offset, error) };
    if !result.is_null() {
        state::observe(|capturer| {
            match metadata::tensor_desc(
                capturer,
                result,
                descriptor,
                Some((this as usize, offset as u64)),
            ) {
                Ok(desc) => {
                    metadata::register_tensor(capturer, result, desc);
                }
                Err(message) => {
                    capturer.note_blocker(format!("Metal tensor is not captured: {message}"))
                }
            }
        });
    }
    result
}

unsafe extern "C-unwind" fn replacement_new_heap(
    this: *mut AnyObject,
    sel: Sel,
    descriptor: *mut AnyObject,
) -> *mut AnyObject {
    let call = orig!(
        "newHeapWithDescriptor:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject) -> *mut AnyObject
    );
    let result = unsafe { call(this, sel, descriptor) };
    if !result.is_null() {
        state::observe(|capturer| {
            let desc = metadata::heap_desc(descriptor);
            metadata::register_heap(capturer, result, desc);
        });
        install_heap(result);
    }
    result
}

unsafe extern "C-unwind" fn replacement_heap_new_buffer(
    this: *mut AnyObject,
    sel: Sel,
    length: usize,
    options: usize,
) -> *mut AnyObject {
    let call = orig!(
        "newBufferWithLength:options:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, usize, usize) -> *mut AnyObject
    );
    let result = unsafe { call(this, sel, length, options) };
    if !result.is_null() {
        state::observe(|capturer| {
            let desc = metadata::buffer_desc(result);
            let resource = metadata::register_buffer(capturer, result, desc.length, desc.options);
            if let Some(heap) = heap_id(capturer, this as usize) {
                metadata::register_heap_placement(capturer, resource, heap, None);
            }
        });
    }
    result
}

unsafe extern "C-unwind" fn replacement_heap_new_buffer_offset(
    this: *mut AnyObject,
    sel: Sel,
    length: usize,
    options: usize,
    offset: usize,
) -> *mut AnyObject {
    let call = orig!(
        "newBufferWithLength:options:offset:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, usize, usize, usize) -> *mut AnyObject
    );
    let result = unsafe { call(this, sel, length, options, offset) };
    if !result.is_null() {
        state::observe(|capturer| {
            let desc = metadata::buffer_desc(result);
            let resource = metadata::register_buffer(capturer, result, desc.length, desc.options);
            if let Some(heap) = heap_id(capturer, this as usize) {
                metadata::register_heap_placement(capturer, resource, heap, Some(offset as u64));
            }
        });
    }
    result
}

unsafe extern "C-unwind" fn replacement_heap_new_texture(
    this: *mut AnyObject,
    sel: Sel,
    descriptor: *mut AnyObject,
) -> *mut AnyObject {
    let call = orig!(
        "newTextureWithDescriptor:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject) -> *mut AnyObject
    );
    let result = unsafe { call(this, sel, descriptor) };
    if !result.is_null() {
        state::observe(|capturer| {
            let resource = metadata::register_texture(capturer, result);
            if let Some(heap) = heap_id(capturer, this as usize) {
                metadata::register_heap_placement(capturer, resource, heap, None);
            }
        });
    }
    result
}

unsafe extern "C-unwind" fn replacement_heap_new_texture_offset(
    this: *mut AnyObject,
    sel: Sel,
    descriptor: *mut AnyObject,
    offset: usize,
) -> *mut AnyObject {
    let call = orig!(
        "newTextureWithDescriptor:offset:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject, usize) -> *mut AnyObject
    );
    let result = unsafe { call(this, sel, descriptor, offset) };
    if !result.is_null() {
        state::observe(|capturer| {
            let resource = metadata::register_texture(capturer, result);
            if let Some(heap) = heap_id(capturer, this as usize) {
                metadata::register_heap_placement(capturer, resource, heap, Some(offset as u64));
            }
        });
    }
    result
}

fn register_heap_acceleration(
    capturer: &mut state::Capturer,
    heap: usize,
    result: *mut AnyObject,
    size: u64,
    descriptor: Option<md::AccelerationStructureDescriptor>,
    offset: Option<u64>,
) {
    let resource = metadata::register_acceleration_structure(
        capturer,
        result,
        md::AccelerationStructureDesc { size, descriptor },
    );
    if let Some(heap) = heap_id(capturer, heap) {
        metadata::register_heap_placement(capturer, resource, heap, offset);
    }
}

unsafe extern "C-unwind" fn replacement_heap_new_acceleration_size(
    this: *mut AnyObject,
    sel: Sel,
    size: usize,
) -> *mut AnyObject {
    let call = orig!(
        "newAccelerationStructureWithSize:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, usize) -> *mut AnyObject
    );
    let result = unsafe { call(this, sel, size) };
    if !result.is_null() {
        state::observe(|capturer| {
            register_heap_acceleration(capturer, this as usize, result, size as u64, None, None);
        });
    }
    result
}

unsafe extern "C-unwind" fn replacement_heap_new_acceleration_size_offset(
    this: *mut AnyObject,
    sel: Sel,
    size: usize,
    offset: usize,
) -> *mut AnyObject {
    let call = orig!(
        "newAccelerationStructureWithSize:offset:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, usize, usize) -> *mut AnyObject
    );
    let result = unsafe { call(this, sel, size, offset) };
    if !result.is_null() {
        state::observe(|capturer| {
            register_heap_acceleration(
                capturer,
                this as usize,
                result,
                size as u64,
                None,
                Some(offset as u64),
            );
        });
    }
    result
}

unsafe extern "C-unwind" fn replacement_heap_new_acceleration_descriptor(
    this: *mut AnyObject,
    sel: Sel,
    descriptor: *mut AnyObject,
) -> *mut AnyObject {
    let call = orig!(
        "newAccelerationStructureWithDescriptor:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject) -> *mut AnyObject
    );
    let result = unsafe { call(this, sel, descriptor) };
    if !result.is_null() {
        state::observe(|capturer| {
            let size = metadata::call_return_usize(result, sel!(size)).unwrap_or(0) as u64;
            let descriptor = metadata::acceleration_structure_descriptor(capturer, descriptor);
            register_heap_acceleration(capturer, this as usize, result, size, descriptor, None);
        });
    }
    result
}

unsafe extern "C-unwind" fn replacement_heap_new_acceleration_descriptor_offset(
    this: *mut AnyObject,
    sel: Sel,
    descriptor: *mut AnyObject,
    offset: usize,
) -> *mut AnyObject {
    let call = orig!(
        "newAccelerationStructureWithDescriptor:offset:",
        this,
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject, usize) -> *mut AnyObject
    );
    let result = unsafe { call(this, sel, descriptor, offset) };
    if !result.is_null() {
        state::observe(|capturer| {
            let size = metadata::call_return_usize(result, sel!(size)).unwrap_or(0) as u64;
            let descriptor = metadata::acceleration_structure_descriptor(capturer, descriptor);
            register_heap_acceleration(
                capturer,
                this as usize,
                result,
                size,
                descriptor,
                Some(offset as u64),
            );
        });
    }
    result
}
