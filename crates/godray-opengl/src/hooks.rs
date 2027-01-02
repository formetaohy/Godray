use std::ffi::{CStr, c_void};
use std::sync::atomic::{AtomicUsize, Ordering};

use godray_model::opengl as md;

use crate::state::{ParamValue, internal, record};

macro_rules! gl_hooks {
    (
        $(
            $name:literal : $orig:ident, $wrapper:ident : fn($($arg:ident: $ty:ty),*) -> $ret:ty
                { |$state:ident| $body:expr }
        )*
    ) => {
        $(
            pub(crate) static $orig: AtomicUsize = AtomicUsize::new(0);
            #[allow(non_snake_case)]
            pub(crate) unsafe extern "system" fn $wrapper($($arg: $ty),*) -> $ret {
                let original: unsafe extern "system" fn($($ty),*) -> $ret =
                    unsafe { std::mem::transmute($orig.load(Ordering::Acquire)) };
                if internal() {
                    return unsafe { original($($arg),*) };
                }
                record(|$state| $body);
                unsafe { original($($arg),*) }
            }
        )*

        pub(crate) fn lookup(name: &[u8]) -> Option<(usize, &'static AtomicUsize)> {
            $(
                if name == $name.as_bytes() {
                    return Some(($wrapper as *const () as usize, &$orig));
                }
            )*
            None
        }
    };
}

fn f32_bytes(pointer: *const f32, count: usize) -> Vec<u8> {
    if pointer.is_null() || count == 0 {
        return Vec::new();
    }
    let slice = unsafe { std::slice::from_raw_parts(pointer, count) };
    let mut bytes = Vec::with_capacity(count * 4);
    for value in slice {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes
}

fn i32_bytes(pointer: *const i32, count: usize) -> Vec<u8> {
    if pointer.is_null() || count == 0 {
        return Vec::new();
    }
    let slice = unsafe { std::slice::from_raw_parts(pointer, count) };
    let mut bytes = Vec::with_capacity(count * 4);
    for value in slice {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes
}

fn u32_bytes(pointer: *const u32, count: usize) -> Vec<u8> {
    if pointer.is_null() || count == 0 {
        return Vec::new();
    }
    let slice = unsafe { std::slice::from_raw_parts(pointer, count) };
    let mut bytes = Vec::with_capacity(count * 4);
    for value in slice {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes
}

fn c_string(pointer: *const i8) -> String {
    if pointer.is_null() {
        return String::new();
    }
    unsafe { CStr::from_ptr(pointer) }
        .to_string_lossy()
        .into_owned()
}

fn sized_string(pointer: *const i8, length: i32) -> String {
    if pointer.is_null() {
        return String::new();
    }
    if length < 0 {
        return c_string(pointer);
    }
    let bytes = unsafe { std::slice::from_raw_parts(pointer.cast::<u8>(), length as usize) };
    String::from_utf8_lossy(bytes).into_owned()
}

gl_hooks! {
    "glViewport": ORIG_VIEWPORT, hook_viewport : fn(x: i32, y: i32, width: i32, height: i32) -> () {
        |s| s.set_viewport(x, y, width, height)
    }
    "glScissor": ORIG_SCISSOR, hook_scissor : fn(x: i32, y: i32, width: i32, height: i32) -> () {
        |s| s.set_scissor(x, y, width, height)
    }
    "glEnable": ORIG_ENABLE, hook_enable : fn(cap: u32) -> () { |s| s.enable(cap) }
    "glDisable": ORIG_DISABLE, hook_disable : fn(cap: u32) -> () { |s| s.disable(cap) }
    "glDepthFunc": ORIG_DEPTH_FUNC, hook_depth_func : fn(function: u32) -> () {
        |s| s.set_depth_func(function)
    }
    "glDepthMask": ORIG_DEPTH_MASK, hook_depth_mask : fn(flag: u8) -> () {
        |s| s.set_depth_mask(flag != 0)
    }
    "glDepthRange": ORIG_DEPTH_RANGE, hook_depth_range : fn(near: f64, far: f64) -> () {
        |s| s.set_depth_range(near, far)
    }
    "glDepthRangef": ORIG_DEPTH_RANGE_F, hook_depth_range_f : fn(near: f32, far: f32) -> () {
        |s| s.set_depth_range(f64::from(near), f64::from(far))
    }
    "glClearColor": ORIG_CLEAR_COLOR, hook_clear_color : fn(r: f32, g: f32, b: f32, a: f32) -> () {
        |s| s.set_clear_color(r, g, b, a)
    }
    "glClearDepth": ORIG_CLEAR_DEPTH, hook_clear_depth : fn(depth: f64) -> () {
        |s| s.set_clear_depth(depth)
    }
    "glClearDepthf": ORIG_CLEAR_DEPTH_F, hook_clear_depth_f : fn(depth: f32) -> () {
        |s| s.set_clear_depth(f64::from(depth))
    }
    "glClearStencil": ORIG_CLEAR_STENCIL, hook_clear_stencil : fn(stencil: i32) -> () {
        |s| s.set_clear_stencil(stencil)
    }
    "glClear": ORIG_CLEAR, hook_clear : fn(mask: u32) -> () { |s| s.clear(mask) }
    "glClearBufferfv": ORIG_CLEAR_BUFFER_FV, hook_clear_buffer_fv : fn(buffer: u32, drawbuffer: i32, value: *const f32) -> () {
        |s| {
            let mut values = [0f32; 4];
            if !value.is_null() {
                unsafe { std::ptr::copy_nonoverlapping(value, values.as_mut_ptr(), 4) };
            }
            s.clear_buffer(buffer, drawbuffer, md::ClearValues::Float(values))
        }
    }
    "glClearBufferiv": ORIG_CLEAR_BUFFER_IV, hook_clear_buffer_iv : fn(buffer: u32, drawbuffer: i32, value: *const i32) -> () {
        |s| {
            let mut values = [0i32; 4];
            if !value.is_null() {
                unsafe { std::ptr::copy_nonoverlapping(value, values.as_mut_ptr(), 4) };
            }
            s.clear_buffer(buffer, drawbuffer, md::ClearValues::Int(values))
        }
    }
    "glClearBufferuiv": ORIG_CLEAR_BUFFER_UIV, hook_clear_buffer_uiv : fn(buffer: u32, drawbuffer: i32, value: *const u32) -> () {
        |s| {
            let mut values = [0u32; 4];
            if !value.is_null() {
                unsafe { std::ptr::copy_nonoverlapping(value, values.as_mut_ptr(), 4) };
            }
            s.clear_buffer(buffer, drawbuffer, md::ClearValues::Uint(values))
        }
    }
    "glClearBufferfi": ORIG_CLEAR_BUFFER_FI, hook_clear_buffer_fi : fn(buffer: u32, drawbuffer: i32, depth: f32, stencil: i32) -> () {
        |s| {
            s.clear_buffer(buffer, drawbuffer, md::ClearValues::Depth(depth));
            s.clear_buffer(buffer, drawbuffer, md::ClearValues::Stencil(stencil));
        }
    }
    "glBlendFunc": ORIG_BLEND_FUNC, hook_blend_func : fn(source: u32, destination: u32) -> () {
        |s| s.blend_func(source, destination)
    }
    "glBlendFuncSeparate": ORIG_BLEND_FUNC_SEPARATE, hook_blend_func_separate : fn(source_rgb: u32, destination_rgb: u32, source_alpha: u32, destination_alpha: u32) -> () {
        |s| s.blend_func_separate(source_rgb, destination_rgb, source_alpha, destination_alpha)
    }
    "glBlendEquation": ORIG_BLEND_EQUATION, hook_blend_equation : fn(equation: u32) -> () {
        |s| s.blend_equation(equation)
    }
    "glBlendEquationSeparate": ORIG_BLEND_EQUATION_SEPARATE, hook_blend_equation_separate : fn(rgb: u32, alpha: u32) -> () {
        |s| s.blend_equation_separate(rgb, alpha)
    }
    "glBlendFuncSeparatei": ORIG_BLEND_FUNC_SEPARATE_I, hook_blend_func_separate_i : fn(buffer: u32, source_rgb: u32, destination_rgb: u32, source_alpha: u32, destination_alpha: u32) -> () {
        |s| s.blend_func_separate_indexed(buffer, source_rgb, destination_rgb, source_alpha, destination_alpha)
    }
    "glBlendEquationSeparatei": ORIG_BLEND_EQUATION_SEPARATE_I, hook_blend_equation_separate_i : fn(buffer: u32, rgb: u32, alpha: u32) -> () {
        |s| s.blend_equation_separate_indexed(buffer, rgb, alpha)
    }
    "glBlendColor": ORIG_BLEND_COLOR, hook_blend_color : fn(r: f32, g: f32, b: f32, a: f32) -> () {
        |s| s.blend_color(r, g, b, a)
    }
    "glColorMask": ORIG_COLOR_MASK, hook_color_mask : fn(red: u8, green: u8, blue: u8, alpha: u8) -> () {
        |s| s.color_mask(red != 0, green != 0, blue != 0, alpha != 0)
    }
    "glCullFace": ORIG_CULL_FACE, hook_cull_face : fn(mode: u32) -> () { |s| s.cull_face(mode) }
    "glFrontFace": ORIG_FRONT_FACE, hook_front_face : fn(mode: u32) -> () { |s| s.front_face(mode) }
    "glPolygonMode": ORIG_POLYGON_MODE, hook_polygon_mode : fn(face: u32, mode: u32) -> () {
        |s| s.polygon_mode(face, mode)
    }
    "glPolygonOffset": ORIG_POLYGON_OFFSET, hook_polygon_offset : fn(factor: f32, units: f32) -> () {
        |s| s.polygon_offset(factor, units)
    }
    "glLineWidth": ORIG_LINE_WIDTH, hook_line_width : fn(width: f32) -> () {
        |s| s.line_width(width)
    }
    "glPointSize": ORIG_POINT_SIZE, hook_point_size : fn(size: f32) -> () {
        |s| s.point_size(size)
    }
    "glStencilFunc": ORIG_STENCIL_FUNC, hook_stencil_func : fn(function: u32, reference: i32, mask: u32) -> () {
        |s| s.stencil_func(function, reference, mask)
    }
    "glStencilFuncSeparate": ORIG_STENCIL_FUNC_SEPARATE, hook_stencil_func_separate : fn(face: u32, function: u32, reference: i32, mask: u32) -> () {
        |s| s.stencil_func_separate(face, function, reference, mask)
    }
    "glStencilOp": ORIG_STENCIL_OP, hook_stencil_op : fn(fail: u32, depth_fail: u32, pass: u32) -> () {
        |s| s.stencil_op(fail, depth_fail, pass)
    }
    "glStencilOpSeparate": ORIG_STENCIL_OP_SEPARATE, hook_stencil_op_separate : fn(face: u32, fail: u32, depth_fail: u32, pass: u32) -> () {
        |s| s.stencil_op_separate(face, fail, depth_fail, pass)
    }
    "glStencilMask": ORIG_STENCIL_MASK, hook_stencil_mask : fn(mask: u32) -> () {
        |s| s.stencil_mask(mask)
    }
    "glStencilMaskSeparate": ORIG_STENCIL_MASK_SEPARATE, hook_stencil_mask_separate : fn(face: u32, mask: u32) -> () {
        |s| s.stencil_mask_separate(face, mask)
    }
    "glLogicOp": ORIG_LOGIC_OP, hook_logic_op : fn(op: u32) -> () { |s| s.logic_op(op) }
    "glClipControl": ORIG_CLIP_CONTROL, hook_clip_control : fn(origin: u32, depth: u32) -> () {
        |s| s.clip_control(origin, depth)
    }
    "glProvokingVertex": ORIG_PROVOKING_VERTEX, hook_provoking_vertex : fn(mode: u32) -> () {
        |s| s.provoking_vertex(mode)
    }
    "glSampleMaski": ORIG_SAMPLE_MASKI, hook_sample_maski : fn(index: u32, mask: u32) -> () {
        |s| if index == 0 { s.sample_mask(mask) }
    }
    "glSampleCoverage": ORIG_SAMPLE_COVERAGE, hook_sample_coverage : fn(value: f32, invert: u8) -> () {
        |s| s.sample_coverage(value, invert != 0)
    }
    "glPrimitiveRestartIndex": ORIG_PRIMITIVE_RESTART_INDEX, hook_primitive_restart_index : fn(index: u32) -> () {
        |s| s.primitive_restart_index(index)
    }
    "glPixelStorei": ORIG_PIXEL_STOREI, hook_pixel_storei : fn(pname: u32, param: i32) -> () {
        |s| s.pixel_store(pname, param)
    }
    "glBindTexture": ORIG_BIND_TEXTURE, hook_bind_texture : fn(target: u32, texture: u32) -> () {
        |s| s.bind_texture(target, texture)
    }
    "glActiveTexture": ORIG_ACTIVE_TEXTURE, hook_active_texture : fn(texture: u32) -> () {
        |s| s.active_texture(texture)
    }
    "glDeleteTextures": ORIG_DELETE_TEXTURES, hook_delete_textures : fn(count: i32, names: *const u32) -> () {
        |s| if !names.is_null() && count > 0 {
            let names = unsafe { std::slice::from_raw_parts(names, count as usize) }.to_vec();
            s.delete_textures(&names);
        }
    }
    "glTexParameteri": ORIG_TEX_PARAMETER_I, hook_tex_parameter_i : fn(target: u32, pname: u32, param: i32) -> () {
        |s| s.texture_parameter(target, pname, ParamValue::Int(i64::from(param)))
    }
    "glTexParameterf": ORIG_TEX_PARAMETER_F, hook_tex_parameter_f : fn(target: u32, pname: u32, param: f32) -> () {
        |s| s.texture_parameter(target, pname, ParamValue::Float(param))
    }
    "glTexParameteriv": ORIG_TEX_PARAMETER_IV, hook_tex_parameter_iv : fn(target: u32, pname: u32, params: *const i32) -> () {
        |s| if !params.is_null() {
            let values = unsafe { std::slice::from_raw_parts(params, 4) };
            if pname == md::gl::TEXTURE_SWIZZLE_RGBA {
                for (index, value) in values.iter().enumerate() {
                    let pname = md::gl::TEXTURE_SWIZZLE_R + index as u32;
                    s.texture_parameter(target, pname, ParamValue::Int(i64::from(*value)));
                }
            } else {
                s.texture_parameter(target, pname, ParamValue::Int(i64::from(values[0])));
            }
        }
    }
    "glTexParameterfv": ORIG_TEX_PARAMETER_FV, hook_tex_parameter_fv : fn(target: u32, pname: u32, params: *const f32) -> () {
        |s| if !params.is_null() {
            let values = unsafe { std::slice::from_raw_parts(params, 4) };
            if pname == md::gl::TEXTURE_BORDER_COLOR {
                s.texture_parameter(target, pname, ParamValue::Floats([values[0], values[1], values[2], values[3]]));
            } else {
                s.texture_parameter(target, pname, ParamValue::Float(values[0]));
            }
        }
    }
    "glTexImage1D": ORIG_TEX_IMAGE_1D, hook_tex_image_1d : fn(target: u32, level: i32, internal_format: i32, width: i32, border: i32, format: u32, kind: u32, pixels: *const c_void) -> () {
        |s| s.tex_image(target, level, internal_format as u32, width, 1, 1, border, format, kind, pixels)
    }
    "glTexImage2D": ORIG_TEX_IMAGE_2D, hook_tex_image_2d : fn(target: u32, level: i32, internal_format: i32, width: i32, height: i32, border: i32, format: u32, kind: u32, pixels: *const c_void) -> () {
        |s| s.tex_image(target, level, internal_format as u32, width, height, 1, border, format, kind, pixels)
    }
    "glTexImage3D": ORIG_TEX_IMAGE_3D, hook_tex_image_3d : fn(target: u32, level: i32, internal_format: i32, width: i32, height: i32, depth: i32, border: i32, format: u32, kind: u32, pixels: *const c_void) -> () {
        |s| s.tex_image(target, level, internal_format as u32, width, height, depth, border, format, kind, pixels)
    }
    "glTexSubImage1D": ORIG_TEX_SUB_IMAGE_1D, hook_tex_sub_image_1d : fn(target: u32, level: i32, x: i32, width: i32, format: u32, kind: u32, pixels: *const c_void) -> () {
        |s| s.tex_sub_image(target, level, x, 0, 0, width, 1, 1, format, kind, pixels)
    }
    "glTexSubImage2D": ORIG_TEX_SUB_IMAGE_2D, hook_tex_sub_image_2d : fn(target: u32, level: i32, x: i32, y: i32, width: i32, height: i32, format: u32, kind: u32, pixels: *const c_void) -> () {
        |s| s.tex_sub_image(target, level, x, y, 0, width, height, 1, format, kind, pixels)
    }
    "glTexSubImage3D": ORIG_TEX_SUB_IMAGE_3D, hook_tex_sub_image_3d : fn(target: u32, level: i32, x: i32, y: i32, z: i32, width: i32, height: i32, depth: i32, format: u32, kind: u32, pixels: *const c_void) -> () {
        |s| s.tex_sub_image(target, level, x, y, z, width, height, depth, format, kind, pixels)
    }
    "glTexStorage1D": ORIG_TEX_STORAGE_1D, hook_tex_storage_1d : fn(target: u32, levels: i32, internal_format: u32, width: i32) -> () {
        |s| s.tex_storage(target, levels, internal_format, width, 1, 1)
    }
    "glTexStorage2D": ORIG_TEX_STORAGE_2D, hook_tex_storage_2d : fn(target: u32, levels: i32, internal_format: u32, width: i32, height: i32) -> () {
        |s| s.tex_storage(target, levels, internal_format, width, height, 1)
    }
    "glTexStorage3D": ORIG_TEX_STORAGE_3D, hook_tex_storage_3d : fn(target: u32, levels: i32, internal_format: u32, width: i32, height: i32, depth: i32) -> () {
        |s| s.tex_storage(target, levels, internal_format, width, height, depth)
    }
    "glCompressedTexImage2D": ORIG_COMPRESSED_TEX_IMAGE_2D, hook_compressed_tex_image_2d : fn(target: u32, level: i32, internal_format: u32, width: i32, height: i32, border: i32, image_size: i32, data: *const c_void) -> () {
        |s| s.compressed_tex_image(target, level, internal_format, width, height, 1, border, image_size, data)
    }
    "glCompressedTexImage3D": ORIG_COMPRESSED_TEX_IMAGE_3D, hook_compressed_tex_image_3d : fn(target: u32, level: i32, internal_format: u32, width: i32, height: i32, depth: i32, border: i32, image_size: i32, data: *const c_void) -> () {
        |s| s.compressed_tex_image(target, level, internal_format, width, height, depth, border, image_size, data)
    }
    "glCompressedTexSubImage2D": ORIG_COMPRESSED_TEX_SUB_IMAGE_2D, hook_compressed_tex_sub_image_2d : fn(target: u32, level: i32, x: i32, y: i32, width: i32, height: i32, format: u32, image_size: i32, data: *const c_void) -> () {
        |s| s.compressed_tex_sub_image(target, level, x, y, 0, width, height, 1, format, image_size, data)
    }
    "glCompressedTexSubImage3D": ORIG_COMPRESSED_TEX_SUB_IMAGE_3D, hook_compressed_tex_sub_image_3d : fn(target: u32, level: i32, x: i32, y: i32, z: i32, width: i32, height: i32, depth: i32, format: u32, image_size: i32, data: *const c_void) -> () {
        |s| s.compressed_tex_sub_image(target, level, x, y, z, width, height, depth, format, image_size, data)
    }
    "glGenerateMipmap": ORIG_GENERATE_MIPMAP, hook_generate_mipmap : fn(target: u32) -> () {
        |s| s.generate_mipmap(target)
    }
    "glTexBuffer": ORIG_TEX_BUFFER, hook_tex_buffer : fn(target: u32, internal_format: u32, buffer: u32) -> () {
        |s| s.tex_buffer(target, internal_format, buffer)
    }
    "glCopyTexSubImage2D": ORIG_COPY_TEX_SUB_IMAGE_2D, hook_copy_tex_sub_image_2d : fn(target: u32, level: i32, x: i32, y: i32, xoffset: i32, yoffset: i32, width: i32, height: i32) -> () {
        |s| s.copy_tex_sub_image_2d(target, level, xoffset, yoffset, width, height, x, y)
    }
    "glBindBuffer": ORIG_BIND_BUFFER, hook_bind_buffer : fn(target: u32, buffer: u32) -> () {
        |s| s.bind_buffer(target, buffer)
    }
    "glBindBufferBase": ORIG_BIND_BUFFER_BASE, hook_bind_buffer_base : fn(target: u32, index: u32, buffer: u32) -> () {
        |s| s.bind_buffer_base(target, index, buffer)
    }
    "glBindBufferRange": ORIG_BIND_BUFFER_RANGE, hook_bind_buffer_range : fn(target: u32, index: u32, buffer: u32, offset: isize, size: isize) -> () {
        |s| s.bind_buffer_range(target, index, buffer, offset as i64, size as i64)
    }
    "glBufferData": ORIG_BUFFER_DATA, hook_buffer_data : fn(target: u32, size: isize, data: *const c_void, usage: u32) -> () {
        |s| s.buffer_data(target, size as i64, data, usage)
    }
    "glBufferSubData": ORIG_BUFFER_SUB_DATA, hook_buffer_sub_data : fn(target: u32, offset: isize, size: isize, data: *const c_void) -> () {
        |s| s.buffer_sub_data(target, offset as i64, size as i64, data)
    }
    "glBufferStorage": ORIG_BUFFER_STORAGE, hook_buffer_storage : fn(target: u32, size: isize, data: *const c_void, flags: u32) -> () {
        |s| s.buffer_storage(target, size as i64, data, flags)
    }
    "glUnmapBuffer": ORIG_UNMAP_BUFFER, hook_unmap_buffer : fn(target: u32) -> u8 {
        |s| s.unmap_buffer(target)
    }
    "glFlushMappedBufferRange": ORIG_FLUSH_MAPPED_BUFFER_RANGE, hook_flush_mapped_buffer_range : fn(target: u32, offset: isize, length: isize) -> () {
        |s| s.flush_mapped_buffer_range(target, offset as i64, length as i64)
    }
    "glCopyBufferSubData": ORIG_COPY_BUFFER_SUB_DATA, hook_copy_buffer_sub_data : fn(read_target: u32, write_target: u32, read_offset: isize, write_offset: isize, size: isize) -> () {
        |s| s.copy_buffer_sub_data(read_target, write_target, read_offset as i64, write_offset as i64, size as i64)
    }
    "glDeleteBuffers": ORIG_DELETE_BUFFERS, hook_delete_buffers : fn(count: i32, names: *const u32) -> () {
        |s| if !names.is_null() && count > 0 {
            let names = unsafe { std::slice::from_raw_parts(names, count as usize) }.to_vec();
            s.delete_buffers(&names);
        }
    }
    "glBindVertexArray": ORIG_BIND_VERTEX_ARRAY, hook_bind_vertex_array : fn(array: u32) -> () {
        |s| s.bind_vertex_array(array)
    }
    "glDeleteVertexArrays": ORIG_DELETE_VERTEX_ARRAYS, hook_delete_vertex_arrays : fn(count: i32, names: *const u32) -> () {
        |s| if !names.is_null() && count > 0 {
            let names = unsafe { std::slice::from_raw_parts(names, count as usize) }.to_vec();
            s.delete_vaos(&names);
        }
    }
    "glEnableVertexAttribArray": ORIG_ENABLE_VERTEX_ATTRIB_ARRAY, hook_enable_vertex_attrib_array : fn(index: u32) -> () {
        |s| s.enable_vertex_attrib_array(index)
    }
    "glDisableVertexAttribArray": ORIG_DISABLE_VERTEX_ATTRIB_ARRAY, hook_disable_vertex_attrib_array : fn(index: u32) -> () {
        |s| s.disable_vertex_attrib_array(index)
    }
    "glVertexAttribPointer": ORIG_VERTEX_ATTRIB_POINTER, hook_vertex_attrib_pointer : fn(index: u32, size: i32, kind: u32, normalized: u8, stride: i32, pointer: *const c_void) -> () {
        |s| s.vertex_attrib_pointer(index, size, kind, normalized != 0, stride, pointer)
    }
    "glVertexAttribIPointer": ORIG_VERTEX_ATTRIB_I_POINTER, hook_vertex_attrib_i_pointer : fn(index: u32, size: i32, kind: u32, stride: i32, pointer: *const c_void) -> () {
        |s| s.vertex_attrib_i_pointer(index, size, kind, stride, pointer)
    }
    "glVertexAttribDivisor": ORIG_VERTEX_ATTRIB_DIVISOR, hook_vertex_attrib_divisor : fn(index: u32, divisor: u32) -> () {
        |s| s.vertex_attrib_divisor(index, divisor)
    }
    "glVertexAttrib1f": ORIG_VERTEX_ATTRIB_1F, hook_vertex_attrib_1f : fn(index: u32, x: f32) -> () {
        |s| s.vertex_attrib_float(index, [x, 0.0, 0.0, 1.0])
    }
    "glVertexAttrib2f": ORIG_VERTEX_ATTRIB_2F, hook_vertex_attrib_2f : fn(index: u32, x: f32, y: f32) -> () {
        |s| s.vertex_attrib_float(index, [x, y, 0.0, 1.0])
    }
    "glVertexAttrib3f": ORIG_VERTEX_ATTRIB_3F, hook_vertex_attrib_3f : fn(index: u32, x: f32, y: f32, z: f32) -> () {
        |s| s.vertex_attrib_float(index, [x, y, z, 1.0])
    }
    "glVertexAttrib4f": ORIG_VERTEX_ATTRIB_4F, hook_vertex_attrib_4f : fn(index: u32, x: f32, y: f32, z: f32, w: f32) -> () {
        |s| s.vertex_attrib_float(index, [x, y, z, w])
    }
    "glVertexAttrib4fv": ORIG_VERTEX_ATTRIB_4FV, hook_vertex_attrib_4fv : fn(index: u32, value: *const f32) -> () {
        |s| if !value.is_null() {
            let values = unsafe { std::slice::from_raw_parts(value, 4) };
            s.vertex_attrib_float(index, [values[0], values[1], values[2], values[3]]);
        }
    }
    "glVertexAttribI4i": ORIG_VERTEX_ATTRIB_I4I, hook_vertex_attrib_i4i : fn(index: u32, x: i32, y: i32, z: i32, w: i32) -> () {
        |s| s.vertex_attrib_int(index, [x, y, z, w])
    }
    "glVertexAttribI4iv": ORIG_VERTEX_ATTRIB_I4IV, hook_vertex_attrib_i4iv : fn(index: u32, value: *const i32) -> () {
        |s| if !value.is_null() {
            let values = unsafe { std::slice::from_raw_parts(value, 4) };
            s.vertex_attrib_int(index, [values[0], values[1], values[2], values[3]]);
        }
    }
    "glVertexAttribI4ui": ORIG_VERTEX_ATTRIB_I4UI, hook_vertex_attrib_i4ui : fn(index: u32, x: u32, y: u32, z: u32, w: u32) -> () {
        |s| s.vertex_attrib_uint(index, [x, y, z, w])
    }
    "glVertexAttribI4uiv": ORIG_VERTEX_ATTRIB_I4UIV, hook_vertex_attrib_i4uiv : fn(index: u32, value: *const u32) -> () {
        |s| if !value.is_null() {
            let values = unsafe { std::slice::from_raw_parts(value, 4) };
            s.vertex_attrib_uint(index, [values[0], values[1], values[2], values[3]]);
        }
    }
    "glVertexAttribFormat": ORIG_VERTEX_ATTRIB_FORMAT, hook_vertex_attrib_format : fn(index: u32, size: i32, kind: u32, normalized: u8, relative_offset: u32) -> () {
        |s| s.vertex_attrib_format(index, size, kind, normalized != 0, relative_offset)
    }
    "glVertexAttribIFormat": ORIG_VERTEX_ATTRIB_I_FORMAT, hook_vertex_attrib_i_format : fn(index: u32, size: i32, kind: u32, relative_offset: u32) -> () {
        |s| s.vertex_attrib_i_format(index, size, kind, relative_offset)
    }
    "glVertexAttribBinding": ORIG_VERTEX_ATTRIB_BINDING, hook_vertex_attrib_binding : fn(index: u32, binding: u32) -> () {
        |s| s.vertex_attrib_binding(index, binding)
    }
    "glBindVertexBuffer": ORIG_BIND_VERTEX_BUFFER, hook_bind_vertex_buffer : fn(binding: u32, buffer: u32, offset: isize, stride: i32) -> () {
        |s| s.bind_vertex_buffer(binding, buffer, offset as i64, stride)
    }
    "glVertexBindingDivisor": ORIG_VERTEX_BINDING_DIVISOR, hook_vertex_binding_divisor : fn(binding: u32, divisor: u32) -> () {
        |s| s.vertex_binding_divisor(binding, divisor)
    }
    "glBindFramebuffer": ORIG_BIND_FRAMEBUFFER, hook_bind_framebuffer : fn(target: u32, framebuffer: u32) -> () {
        |s| s.bind_framebuffer(target, framebuffer)
    }
    "glDeleteFramebuffers": ORIG_DELETE_FRAMEBUFFERS, hook_delete_framebuffers : fn(count: i32, names: *const u32) -> () {
        |s| if !names.is_null() && count > 0 {
            let names = unsafe { std::slice::from_raw_parts(names, count as usize) }.to_vec();
            s.delete_framebuffers(&names);
        }
    }
    "glFramebufferTexture2D": ORIG_FRAMEBUFFER_TEXTURE_2D, hook_framebuffer_texture_2d : fn(target: u32, attachment: u32, textarget: u32, texture: u32, level: i32) -> () {
        |s| s.framebuffer_texture_2d(target, attachment, textarget, texture, level)
    }
    "glFramebufferTexture": ORIG_FRAMEBUFFER_TEXTURE, hook_framebuffer_texture : fn(target: u32, attachment: u32, texture: u32, level: i32) -> () {
        |s| s.framebuffer_texture(target, attachment, texture, level)
    }
    "glFramebufferTextureLayer": ORIG_FRAMEBUFFER_TEXTURE_LAYER, hook_framebuffer_texture_layer : fn(target: u32, attachment: u32, texture: u32, level: i32, layer: i32) -> () {
        |s| s.framebuffer_texture_layer(target, attachment, texture, level, layer)
    }
    "glFramebufferRenderbuffer": ORIG_FRAMEBUFFER_RENDERBUFFER, hook_framebuffer_renderbuffer : fn(target: u32, attachment: u32, renderbuffer_target: u32, renderbuffer: u32) -> () {
        |s| {
            let _ = renderbuffer_target;
            s.framebuffer_renderbuffer(target, attachment, renderbuffer);
        }
    }
    "glDrawBuffers": ORIG_DRAW_BUFFERS, hook_draw_buffers : fn(count: i32, buffers: *const u32) -> () {
        |s| if !buffers.is_null() && count > 0 {
            let buffers = unsafe { std::slice::from_raw_parts(buffers, count as usize) }.to_vec();
            s.draw_buffers(&buffers);
        }
    }
    "glReadBuffer": ORIG_READ_BUFFER, hook_read_buffer : fn(mode: u32) -> () {
        |s| s.read_buffer(mode)
    }
    "glFramebufferParameteri": ORIG_FRAMEBUFFER_PARAMETER_I, hook_framebuffer_parameter_i : fn(target: u32, pname: u32, param: i32) -> () {
        |s| s.framebuffer_parameter(target, pname, param)
    }
    "glBlitFramebuffer": ORIG_BLIT_FRAMEBUFFER, hook_blit_framebuffer : fn(src_x0: i32, src_y0: i32, src_x1: i32, src_y1: i32, dst_x0: i32, dst_y0: i32, dst_x1: i32, dst_y1: i32, mask: u32, filter: u32) -> () {
        |s| s.blit_framebuffer([src_x0, src_y0, src_x1, src_y1], [dst_x0, dst_y0, dst_x1, dst_y1], mask, filter)
    }
    "glBindRenderbuffer": ORIG_BIND_RENDERBUFFER, hook_bind_renderbuffer : fn(target: u32, renderbuffer: u32) -> () {
        |s| {
            let _ = target;
            s.bind_renderbuffer(renderbuffer);
        }
    }
    "glDeleteRenderbuffers": ORIG_DELETE_RENDERBUFFERS, hook_delete_renderbuffers : fn(count: i32, names: *const u32) -> () {
        |s| if !names.is_null() && count > 0 {
            let names = unsafe { std::slice::from_raw_parts(names, count as usize) }.to_vec();
            s.delete_renderbuffers(&names);
        }
    }
    "glRenderbufferStorage": ORIG_RENDERBUFFER_STORAGE, hook_renderbuffer_storage : fn(target: u32, internal_format: u32, width: i32, height: i32) -> () {
        |s| s.renderbuffer_storage(target, 0, internal_format, width, height)
    }
    "glRenderbufferStorageMultisample": ORIG_RENDERBUFFER_STORAGE_MULTISAMPLE, hook_renderbuffer_storage_multisample : fn(target: u32, samples: i32, internal_format: u32, width: i32, height: i32) -> () {
        |s| s.renderbuffer_storage(target, samples.max(0) as u32, internal_format, width, height)
    }
    "glShaderSource": ORIG_SHADER_SOURCE, hook_shader_source : fn(shader: u32, count: i32, strings: *const *const i8, lengths: *const i32) -> () {
        |s| if !strings.is_null() && count > 0 {
            let count = count as usize;
            let pointers = unsafe { std::slice::from_raw_parts(strings, count) };
            let values = if lengths.is_null() {
                Vec::new()
            } else {
                unsafe { std::slice::from_raw_parts(lengths, count) }.to_vec()
            };
            s.shader_source(shader, pointers, &values);
        }
    }
    "glDeleteShader": ORIG_DELETE_SHADER, hook_delete_shader : fn(shader: u32) -> () {
        |s| s.delete_shaders(&[shader])
    }
    "glDeleteProgram": ORIG_DELETE_PROGRAM, hook_delete_program : fn(program: u32) -> () {
        |s| s.delete_programs(&[program])
    }
    "glAttachShader": ORIG_ATTACH_SHADER, hook_attach_shader : fn(program: u32, shader: u32) -> () {
        |s| s.attach_shader(program, shader)
    }
    "glDetachShader": ORIG_DETACH_SHADER, hook_detach_shader : fn(program: u32, shader: u32) -> () {
        |s| s.detach_shader(program, shader)
    }
    "glUseProgram": ORIG_USE_PROGRAM, hook_use_program : fn(program: u32) -> () {
        |s| s.use_program(program)
    }
    "glBindAttribLocation": ORIG_BIND_ATTRIB_LOCATION, hook_bind_attrib_location : fn(program: u32, index: u32, name: *const i8) -> () {
        |s| s.bind_attrib_location(program, index, name)
    }
    "glTransformFeedbackVaryings": ORIG_TRANSFORM_FEEDBACK_VARYINGS, hook_transform_feedback_varyings : fn(program: u32, count: i32, varyings: *const *const i8, buffer_mode: u32) -> () {
        |s| if !varyings.is_null() && count > 0 {
            let varyings = unsafe { std::slice::from_raw_parts(varyings, count as usize) };
            s.transform_feedback_varyings(program, varyings, buffer_mode);
        }
    }
    "glUniform1f": ORIG_UNIFORM_1F, hook_uniform_1f : fn(location: i32, v0: f32) -> () {
        |s| s.uniform(location, md::UniformKind::Float, 1, v0.to_le_bytes().to_vec())
    }
    "glUniform2f": ORIG_UNIFORM_2F, hook_uniform_2f : fn(location: i32, v0: f32, v1: f32) -> () {
        |s| {
            let mut data = Vec::with_capacity(8);
            data.extend_from_slice(&v0.to_le_bytes());
            data.extend_from_slice(&v1.to_le_bytes());
            s.uniform(location, md::UniformKind::Float2, 1, data)
        }
    }
    "glUniform3f": ORIG_UNIFORM_3F, hook_uniform_3f : fn(location: i32, v0: f32, v1: f32, v2: f32) -> () {
        |s| {
            let mut data = Vec::with_capacity(12);
            data.extend_from_slice(&v0.to_le_bytes());
            data.extend_from_slice(&v1.to_le_bytes());
            data.extend_from_slice(&v2.to_le_bytes());
            s.uniform(location, md::UniformKind::Float3, 1, data)
        }
    }
    "glUniform4f": ORIG_UNIFORM_4F, hook_uniform_4f : fn(location: i32, v0: f32, v1: f32, v2: f32, v3: f32) -> () {
        |s| {
            let mut data = Vec::with_capacity(16);
            data.extend_from_slice(&v0.to_le_bytes());
            data.extend_from_slice(&v1.to_le_bytes());
            data.extend_from_slice(&v2.to_le_bytes());
            data.extend_from_slice(&v3.to_le_bytes());
            s.uniform(location, md::UniformKind::Float4, 1, data)
        }
    }
    "glUniform1i": ORIG_UNIFORM_1I, hook_uniform_1i : fn(location: i32, v0: i32) -> () {
        |s| s.uniform(location, md::UniformKind::Int, 1, v0.to_le_bytes().to_vec())
    }
    "glUniform2i": ORIG_UNIFORM_2I, hook_uniform_2i : fn(location: i32, v0: i32, v1: i32) -> () {
        |s| {
            let mut data = Vec::with_capacity(8);
            data.extend_from_slice(&v0.to_le_bytes());
            data.extend_from_slice(&v1.to_le_bytes());
            s.uniform(location, md::UniformKind::Int2, 1, data)
        }
    }
    "glUniform3i": ORIG_UNIFORM_3I, hook_uniform_3i : fn(location: i32, v0: i32, v1: i32, v2: i32) -> () {
        |s| {
            let mut data = Vec::with_capacity(12);
            data.extend_from_slice(&v0.to_le_bytes());
            data.extend_from_slice(&v1.to_le_bytes());
            data.extend_from_slice(&v2.to_le_bytes());
            s.uniform(location, md::UniformKind::Int3, 1, data)
        }
    }
    "glUniform4i": ORIG_UNIFORM_4I, hook_uniform_4i : fn(location: i32, v0: i32, v1: i32, v2: i32, v3: i32) -> () {
        |s| {
            let mut data = Vec::with_capacity(16);
            data.extend_from_slice(&v0.to_le_bytes());
            data.extend_from_slice(&v1.to_le_bytes());
            data.extend_from_slice(&v2.to_le_bytes());
            data.extend_from_slice(&v3.to_le_bytes());
            s.uniform(location, md::UniformKind::Int4, 1, data)
        }
    }
    "glUniform1ui": ORIG_UNIFORM_1UI, hook_uniform_1ui : fn(location: i32, v0: u32) -> () {
        |s| s.uniform(location, md::UniformKind::Uint, 1, v0.to_le_bytes().to_vec())
    }
    "glUniform2ui": ORIG_UNIFORM_2UI, hook_uniform_2ui : fn(location: i32, v0: u32, v1: u32) -> () {
        |s| {
            let mut data = Vec::with_capacity(8);
            data.extend_from_slice(&v0.to_le_bytes());
            data.extend_from_slice(&v1.to_le_bytes());
            s.uniform(location, md::UniformKind::Uint2, 1, data)
        }
    }
    "glUniform3ui": ORIG_UNIFORM_3UI, hook_uniform_3ui : fn(location: i32, v0: u32, v1: u32, v2: u32) -> () {
        |s| {
            let mut data = Vec::with_capacity(12);
            data.extend_from_slice(&v0.to_le_bytes());
            data.extend_from_slice(&v1.to_le_bytes());
            data.extend_from_slice(&v2.to_le_bytes());
            s.uniform(location, md::UniformKind::Uint3, 1, data)
        }
    }
    "glUniform4ui": ORIG_UNIFORM_4UI, hook_uniform_4ui : fn(location: i32, v0: u32, v1: u32, v2: u32, v3: u32) -> () {
        |s| {
            let mut data = Vec::with_capacity(16);
            data.extend_from_slice(&v0.to_le_bytes());
            data.extend_from_slice(&v1.to_le_bytes());
            data.extend_from_slice(&v2.to_le_bytes());
            data.extend_from_slice(&v3.to_le_bytes());
            s.uniform(location, md::UniformKind::Uint4, 1, data)
        }
    }
    "glUniform1fv": ORIG_UNIFORM_1FV, hook_uniform_1fv : fn(location: i32, count: i32, value: *const f32) -> () {
        |s| if count >= 0 {
            s.uniform(location, md::UniformKind::Float, count as u32, f32_bytes(value, count as usize));
        }
    }
    "glUniform2fv": ORIG_UNIFORM_2FV, hook_uniform_2fv : fn(location: i32, count: i32, value: *const f32) -> () {
        |s| if count >= 0 {
            s.uniform(location, md::UniformKind::Float2, count as u32, f32_bytes(value, count as usize * 2));
        }
    }
    "glUniform3fv": ORIG_UNIFORM_3FV, hook_uniform_3fv : fn(location: i32, count: i32, value: *const f32) -> () {
        |s| if count >= 0 {
            s.uniform(location, md::UniformKind::Float3, count as u32, f32_bytes(value, count as usize * 3));
        }
    }
    "glUniform4fv": ORIG_UNIFORM_4FV, hook_uniform_4fv : fn(location: i32, count: i32, value: *const f32) -> () {
        |s| if count >= 0 {
            s.uniform(location, md::UniformKind::Float4, count as u32, f32_bytes(value, count as usize * 4));
        }
    }
    "glUniform1iv": ORIG_UNIFORM_1IV, hook_uniform_1iv : fn(location: i32, count: i32, value: *const i32) -> () {
        |s| if count >= 0 {
            s.uniform(location, md::UniformKind::Int, count as u32, i32_bytes(value, count as usize));
        }
    }
    "glUniform2iv": ORIG_UNIFORM_2IV, hook_uniform_2iv : fn(location: i32, count: i32, value: *const i32) -> () {
        |s| if count >= 0 {
            s.uniform(location, md::UniformKind::Int2, count as u32, i32_bytes(value, count as usize * 2));
        }
    }
    "glUniform3iv": ORIG_UNIFORM_3IV, hook_uniform_3iv : fn(location: i32, count: i32, value: *const i32) -> () {
        |s| if count >= 0 {
            s.uniform(location, md::UniformKind::Int3, count as u32, i32_bytes(value, count as usize * 3));
        }
    }
    "glUniform4iv": ORIG_UNIFORM_4IV, hook_uniform_4iv : fn(location: i32, count: i32, value: *const i32) -> () {
        |s| if count >= 0 {
            s.uniform(location, md::UniformKind::Int4, count as u32, i32_bytes(value, count as usize * 4));
        }
    }
    "glUniform1uiv": ORIG_UNIFORM_1UIV, hook_uniform_1uiv : fn(location: i32, count: i32, value: *const u32) -> () {
        |s| if count >= 0 {
            s.uniform(location, md::UniformKind::Uint, count as u32, u32_bytes(value, count as usize));
        }
    }
    "glUniform2uiv": ORIG_UNIFORM_2UIV, hook_uniform_2uiv : fn(location: i32, count: i32, value: *const u32) -> () {
        |s| if count >= 0 {
            s.uniform(location, md::UniformKind::Uint2, count as u32, u32_bytes(value, count as usize * 2));
        }
    }
    "glUniform3uiv": ORIG_UNIFORM_3UIV, hook_uniform_3uiv : fn(location: i32, count: i32, value: *const u32) -> () {
        |s| if count >= 0 {
            s.uniform(location, md::UniformKind::Uint3, count as u32, u32_bytes(value, count as usize * 3));
        }
    }
    "glUniform4uiv": ORIG_UNIFORM_4UIV, hook_uniform_4uiv : fn(location: i32, count: i32, value: *const u32) -> () {
        |s| if count >= 0 {
            s.uniform(location, md::UniformKind::Uint4, count as u32, u32_bytes(value, count as usize * 4));
        }
    }
    "glUniformMatrix2fv": ORIG_UNIFORM_MATRIX_2FV, hook_uniform_matrix_2fv : fn(location: i32, count: i32, transpose: u8, value: *const f32) -> () {
        |s| if count >= 0 {
            let _ = transpose;
            s.uniform(location, md::UniformKind::Matrix2, count as u32, f32_bytes(value, count as usize * 4));
        }
    }
    "glUniformMatrix3fv": ORIG_UNIFORM_MATRIX_3FV, hook_uniform_matrix_3fv : fn(location: i32, count: i32, transpose: u8, value: *const f32) -> () {
        |s| if count >= 0 {
            let _ = transpose;
            s.uniform(location, md::UniformKind::Matrix3, count as u32, f32_bytes(value, count as usize * 9));
        }
    }
    "glUniformMatrix4fv": ORIG_UNIFORM_MATRIX_4FV, hook_uniform_matrix_4fv : fn(location: i32, count: i32, transpose: u8, value: *const f32) -> () {
        |s| if count >= 0 {
            let _ = transpose;
            s.uniform(location, md::UniformKind::Matrix4, count as u32, f32_bytes(value, count as usize * 16));
        }
    }
    "glUniformMatrix2x3fv": ORIG_UNIFORM_MATRIX_2X3FV, hook_uniform_matrix_2x3fv : fn(location: i32, count: i32, transpose: u8, value: *const f32) -> () {
        |s| if count >= 0 {
            let _ = transpose;
            s.uniform(location, md::UniformKind::Matrix2x3, count as u32, f32_bytes(value, count as usize * 6));
        }
    }
    "glUniformMatrix2x4fv": ORIG_UNIFORM_MATRIX_2X4FV, hook_uniform_matrix_2x4fv : fn(location: i32, count: i32, transpose: u8, value: *const f32) -> () {
        |s| if count >= 0 {
            let _ = transpose;
            s.uniform(location, md::UniformKind::Matrix2x4, count as u32, f32_bytes(value, count as usize * 8));
        }
    }
    "glUniformMatrix3x2fv": ORIG_UNIFORM_MATRIX_3X2FV, hook_uniform_matrix_3x2fv : fn(location: i32, count: i32, transpose: u8, value: *const f32) -> () {
        |s| if count >= 0 {
            let _ = transpose;
            s.uniform(location, md::UniformKind::Matrix3x2, count as u32, f32_bytes(value, count as usize * 6));
        }
    }
    "glUniformMatrix3x4fv": ORIG_UNIFORM_MATRIX_3X4FV, hook_uniform_matrix_3x4fv : fn(location: i32, count: i32, transpose: u8, value: *const f32) -> () {
        |s| if count >= 0 {
            let _ = transpose;
            s.uniform(location, md::UniformKind::Matrix3x4, count as u32, f32_bytes(value, count as usize * 12));
        }
    }
    "glUniformMatrix4x2fv": ORIG_UNIFORM_MATRIX_4X2FV, hook_uniform_matrix_4x2fv : fn(location: i32, count: i32, transpose: u8, value: *const f32) -> () {
        |s| if count >= 0 {
            let _ = transpose;
            s.uniform(location, md::UniformKind::Matrix4x2, count as u32, f32_bytes(value, count as usize * 8));
        }
    }
    "glUniformMatrix4x3fv": ORIG_UNIFORM_MATRIX_4X3FV, hook_uniform_matrix_4x3fv : fn(location: i32, count: i32, transpose: u8, value: *const f32) -> () {
        |s| if count >= 0 {
            let _ = transpose;
            s.uniform(location, md::UniformKind::Matrix4x3, count as u32, f32_bytes(value, count as usize * 12));
        }
    }
    "glUniformBlockBinding": ORIG_UNIFORM_BLOCK_BINDING, hook_uniform_block_binding : fn(program: u32, index: u32, binding: u32) -> () {
        |s| s.uniform_block_binding(program, index, binding)
    }
    "glBindImageTexture": ORIG_BIND_IMAGE_TEXTURE, hook_bind_image_texture : fn(unit: u32, texture: u32, level: i32, layered: u8, layer: i32, access: u32, format: u32) -> () {
        |s| s.bind_image_texture(unit, texture, level, layered != 0, layer, access, format)
    }
    "glDispatchCompute": ORIG_DISPATCH_COMPUTE, hook_dispatch_compute : fn(x: u32, y: u32, z: u32) -> () {
        |s| s.dispatch_compute(x, y, z)
    }
    "glDispatchComputeIndirect": ORIG_DISPATCH_COMPUTE_INDIRECT, hook_dispatch_compute_indirect : fn(offset: isize) -> () {
        |s| s.dispatch_compute_indirect(offset as i64)
    }
    "glMemoryBarrier": ORIG_MEMORY_BARRIER, hook_memory_barrier : fn(barriers: u32) -> () {
        |s| s.memory_barrier(barriers)
    }
    "glTextureBarrier": ORIG_TEXTURE_BARRIER, hook_texture_barrier : fn() -> () {
        |s| s.texture_barrier()
    }
    "glFinish": ORIG_FINISH, hook_finish : fn() -> () { |s| s.finish() }
    "glBeginTransformFeedback": ORIG_BEGIN_TRANSFORM_FEEDBACK, hook_begin_transform_feedback : fn(mode: u32) -> () {
        |s| s.begin_transform_feedback(mode)
    }
    "glEndTransformFeedback": ORIG_END_TRANSFORM_FEEDBACK, hook_end_transform_feedback : fn() -> () {
        |s| s.end_transform_feedback()
    }
    "glBeginQuery": ORIG_BEGIN_QUERY, hook_begin_query : fn(target: u32, id: u32) -> () {
        |s| s.begin_query(target, id)
    }
    "glEndQuery": ORIG_END_QUERY, hook_end_query : fn(target: u32) -> () {
        |s| s.end_query(target)
    }
    "glQueryCounter": ORIG_QUERY_COUNTER, hook_query_counter : fn(id: u32, target: u32) -> () {
        |s| s.query_counter(id, target)
    }
    "glBindSampler": ORIG_BIND_SAMPLER, hook_bind_sampler : fn(unit: u32, sampler: u32) -> () {
        |s| s.bind_sampler(unit, sampler)
    }
    "glDeleteSamplers": ORIG_DELETE_SAMPLERS, hook_delete_samplers : fn(count: i32, samplers: *const u32) -> () {
        |s| if !samplers.is_null() && count > 0 {
            let samplers = unsafe { std::slice::from_raw_parts(samplers, count as usize) }.to_vec();
            s.delete_samplers(&samplers);
        }
    }
    "glSamplerParameteri": ORIG_SAMPLER_PARAMETER_I, hook_sampler_parameter_i : fn(sampler: u32, pname: u32, param: i32) -> () {
        |s| s.sampler_parameter(sampler, pname, ParamValue::Int(i64::from(param)))
    }
    "glSamplerParameterf": ORIG_SAMPLER_PARAMETER_F, hook_sampler_parameter_f : fn(sampler: u32, pname: u32, param: f32) -> () {
        |s| s.sampler_parameter(sampler, pname, ParamValue::Float(param))
    }
    "glSamplerParameteriv": ORIG_SAMPLER_PARAMETER_IV, hook_sampler_parameter_iv : fn(sampler: u32, pname: u32, params: *const i32) -> () {
        |s| if !params.is_null() {
            let values = unsafe { std::slice::from_raw_parts(params, 4) };
            s.sampler_parameter(sampler, pname, ParamValue::Int(i64::from(values[0])));
        }
    }
    "glSamplerParameterfv": ORIG_SAMPLER_PARAMETER_FV, hook_sampler_parameter_fv : fn(sampler: u32, pname: u32, params: *const f32) -> () {
        |s| if !params.is_null() {
            let values = unsafe { std::slice::from_raw_parts(params, 4) };
            if pname == md::gl::TEXTURE_BORDER_COLOR {
                s.sampler_parameter(sampler, pname, ParamValue::Floats([values[0], values[1], values[2], values[3]]));
            } else {
                s.sampler_parameter(sampler, pname, ParamValue::Float(values[0]));
            }
        }
    }
    "glObjectLabel": ORIG_OBJECT_LABEL, hook_object_label : fn(identifier: u32, name: u32, length: i32, label: *const i8) -> () {
        |s| {
            let text = sized_string(label, length);
            s.label(identifier, name, &text);
        }
    }
    "glPushDebugGroup": ORIG_PUSH_DEBUG_GROUP, hook_push_debug_group : fn(source: u32, id: u32, length: i32, message: *const i8) -> () {
        |s| {
            let _ = (source, id);
            let text = sized_string(message, length);
            s.debug_marker(text);
        }
    }
    "glDrawArrays": ORIG_DRAW_ARRAYS, hook_draw_arrays : fn(mode: u32, first: i32, count: i32) -> () {
        |s| s.draw_arrays(mode, first, count, 1, 0)
    }
    "glDrawElements": ORIG_DRAW_ELEMENTS, hook_draw_elements : fn(mode: u32, count: i32, kind: u32, indices: *const c_void) -> () {
        |s| s.draw_elements(mode, count, kind, indices, 1, 0, 0)
    }
    "glDrawArraysInstanced": ORIG_DRAW_ARRAYS_INSTANCED, hook_draw_arrays_instanced : fn(mode: u32, first: i32, count: i32, instance_count: i32) -> () {
        |s| s.draw_arrays(mode, first, count, instance_count.max(0) as u32, 0)
    }
    "glDrawElementsInstanced": ORIG_DRAW_ELEMENTS_INSTANCED, hook_draw_elements_instanced : fn(mode: u32, count: i32, kind: u32, indices: *const c_void, instance_count: i32) -> () {
        |s| s.draw_elements(mode, count, kind, indices, instance_count.max(0) as u32, 0, 0)
    }
    "glDrawRangeElements": ORIG_DRAW_RANGE_ELEMENTS, hook_draw_range_elements : fn(mode: u32, start: u32, end: u32, count: i32, kind: u32, indices: *const c_void) -> () {
        |s| {
            let _ = (start, end);
            s.draw_elements(mode, count, kind, indices, 1, 0, 0);
        }
    }
    "glDrawElementsBaseVertex": ORIG_DRAW_ELEMENTS_BASE_VERTEX, hook_draw_elements_base_vertex : fn(mode: u32, count: i32, kind: u32, indices: *const c_void, base_vertex: i32) -> () {
        |s| s.draw_elements(mode, count, kind, indices, 1, base_vertex, 0)
    }
    "glDrawElementsInstancedBaseVertex": ORIG_DRAW_ELEMENTS_INSTANCED_BASE_VERTEX, hook_draw_elements_instanced_base_vertex : fn(mode: u32, count: i32, kind: u32, indices: *const c_void, instance_count: i32, base_vertex: i32) -> () {
        |s| s.draw_elements(mode, count, kind, indices, instance_count.max(0) as u32, base_vertex, 0)
    }
    "glDrawArraysInstancedBaseInstance": ORIG_DRAW_ARRAYS_INSTANCED_BASE_INSTANCE, hook_draw_arrays_instanced_base_instance : fn(mode: u32, first: i32, count: i32, instance_count: i32, base_instance: u32) -> () {
        |s| s.draw_arrays(mode, first, count, instance_count.max(0) as u32, base_instance)
    }
    "glDrawElementsInstancedBaseVertexBaseInstance": ORIG_DRAW_ELEMENTS_INSTANCED_BASE_VERTEX_BASE_INSTANCE, hook_draw_elements_instanced_base_vertex_base_instance : fn(mode: u32, count: i32, kind: u32, indices: *const c_void, instance_count: i32, base_vertex: i32, base_instance: u32) -> () {
        |s| s.draw_elements(mode, count, kind, indices, instance_count.max(0) as u32, base_vertex, base_instance)
    }
    "glDrawArraysIndirect": ORIG_DRAW_ARRAYS_INDIRECT, hook_draw_arrays_indirect : fn(mode: u32, indirect: *const c_void) -> () {
        |s| s.draw_arrays_indirect(mode, indirect, 1)
    }
    "glDrawElementsIndirect": ORIG_DRAW_ELEMENTS_INDIRECT, hook_draw_elements_indirect : fn(mode: u32, kind: u32, indirect: *const c_void) -> () {
        |s| s.draw_elements_indirect(mode, kind, indirect, 1)
    }
    "glMultiDrawArrays": ORIG_MULTI_DRAW_ARRAYS, hook_multi_draw_arrays : fn(mode: u32, first: *const i32, count: *const i32, drawcount: i32) -> () {
        |s| if !first.is_null() && !count.is_null() && drawcount > 0 {
            let first = unsafe { std::slice::from_raw_parts(first, drawcount as usize) }.to_vec();
            let count = unsafe { std::slice::from_raw_parts(count, drawcount as usize) }.to_vec();
            for index in 0..drawcount as usize {
                s.draw_arrays(mode, first[index], count[index], 1, 0);
            }
        }
    }
    "glMultiDrawElements": ORIG_MULTI_DRAW_ELEMENTS, hook_multi_draw_elements : fn(mode: u32, count: *const i32, kind: u32, indices: *const *const c_void, drawcount: i32) -> () {
        |s| if !count.is_null() && !indices.is_null() && drawcount > 0 {
            let count = unsafe { std::slice::from_raw_parts(count, drawcount as usize) }.to_vec();
            let indices = unsafe { std::slice::from_raw_parts(indices, drawcount as usize) }.to_vec();
            for index in 0..drawcount as usize {
                s.draw_elements(mode, count[index], kind, indices[index], 1, 0, 0);
            }
        }
    }
    "glMultiDrawArraysIndirect": ORIG_MULTI_DRAW_ARRAYS_INDIRECT, hook_multi_draw_arrays_indirect : fn(mode: u32, indirect: *const c_void, drawcount: i32, stride: i32) -> () {
        |s| if drawcount > 0 {
            s.multi_draw_arrays_indirect(mode, indirect, drawcount as u32, stride.max(0) as u32);
        }
    }
    "glMultiDrawElementsIndirect": ORIG_MULTI_DRAW_ELEMENTS_INDIRECT, hook_multi_draw_elements_indirect : fn(mode: u32, kind: u32, indirect: *const c_void, drawcount: i32, stride: i32) -> () {
        |s| if drawcount > 0 {
            s.multi_draw_elements_indirect(mode, kind, indirect, drawcount as u32, stride.max(0) as u32);
        }
    }
    "glMultiDrawArraysIndirectCount": ORIG_MULTI_DRAW_ARRAYS_INDIRECT_COUNT, hook_multi_draw_arrays_indirect_count : fn(mode: u32, indirect: *const c_void, drawcount: isize, maxdrawcount: i32, stride: i32) -> () {
        |s| if drawcount >= 0 && maxdrawcount > 0 {
            s.multi_draw_arrays_indirect_count(mode, indirect, drawcount as u64, maxdrawcount as u32, stride.max(0) as u32);
        }
    }
    "glMultiDrawElementsIndirectCount": ORIG_MULTI_DRAW_ELEMENTS_INDIRECT_COUNT, hook_multi_draw_elements_indirect_count : fn(mode: u32, kind: u32, indirect: *const c_void, drawcount: isize, maxdrawcount: i32, stride: i32) -> () {
        |s| if drawcount >= 0 && maxdrawcount > 0 {
            s.multi_draw_elements_indirect_count(mode, kind, indirect, drawcount as u64, maxdrawcount as u32, stride.max(0) as u32);
        }
    }
}

pub(crate) static ORIG_WGL_GET_PROC_ADDRESS: AtomicUsize = AtomicUsize::new(0);
pub(crate) static ORIG_WGL_SWAP_BUFFERS: AtomicUsize = AtomicUsize::new(0);
pub(crate) static ORIG_SWAP_BUFFERS: AtomicUsize = AtomicUsize::new(0);
static ORIG_CREATE_SHADER: AtomicUsize = AtomicUsize::new(0);
static ORIG_CREATE_PROGRAM: AtomicUsize = AtomicUsize::new(0);
static ORIG_LINK_PROGRAM: AtomicUsize = AtomicUsize::new(0);
static ORIG_PROGRAM_BINARY: AtomicUsize = AtomicUsize::new(0);
static ORIG_FENCE_SYNC: AtomicUsize = AtomicUsize::new(0);
static ORIG_DELETE_SYNC: AtomicUsize = AtomicUsize::new(0);
static ORIG_MAP_BUFFER: AtomicUsize = AtomicUsize::new(0);
static ORIG_MAP_BUFFER_RANGE: AtomicUsize = AtomicUsize::new(0);

#[allow(non_snake_case)]
pub(crate) unsafe extern "system" fn hook_wgl_get_proc_address(name: *const i8) -> *const c_void {
    let original: unsafe extern "system" fn(*const i8) -> *const c_void =
        unsafe { std::mem::transmute(ORIG_WGL_GET_PROC_ADDRESS.load(Ordering::Acquire)) };
    let result = unsafe { original(name) };
    if internal() || name.is_null() {
        return result;
    }
    let text = unsafe { CStr::from_ptr(name) }.to_bytes();
    if let Some((wrapper, slot)) = lookup(text).or_else(|| extra_lookup(text)) {
        let value = result as usize;
        if !matches!(value, 0..=4) {
            slot.store(value, Ordering::Release);
            return wrapper as *const c_void;
        }
    }
    result
}

unsafe fn swap_impl(original: &AtomicUsize, dc: *mut c_void) -> i32 {
    let original: unsafe extern "system" fn(*mut c_void) -> i32 =
        unsafe { std::mem::transmute(original.load(Ordering::Acquire)) };
    if internal() {
        return unsafe { original(dc) };
    }
    SWAP_GUARD.with(|guard| {
        if guard.get() {
            return unsafe { original(dc) };
        }
        guard.set(true);
        record(|state| {
            state.swap_pre();
        });
        let result = unsafe { original(dc) };
        if result != 0 {
            record(|state| {
                state.swap_post();
            });
        }
        guard.set(false);
        result
    })
}

thread_local! {
    static SWAP_GUARD: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[allow(non_snake_case)]
pub(crate) unsafe extern "system" fn hook_wgl_swap_buffers(dc: *mut c_void) -> i32 {
    unsafe { swap_impl(&ORIG_WGL_SWAP_BUFFERS, dc) }
}

#[allow(non_snake_case)]
pub(crate) unsafe extern "system" fn hook_swap_buffers(dc: *mut c_void) -> i32 {
    unsafe { swap_impl(&ORIG_SWAP_BUFFERS, dc) }
}

#[allow(non_snake_case)]
pub(crate) unsafe extern "system" fn hook_create_shader(stage: u32) -> u32 {
    let original: unsafe extern "system" fn(u32) -> u32 =
        unsafe { std::mem::transmute(ORIG_CREATE_SHADER.load(Ordering::Acquire)) };
    if internal() {
        return unsafe { original(stage) };
    }
    let name = unsafe { original(stage) };
    record(|state| state.create_shader(name, stage));
    name
}

#[allow(non_snake_case)]
pub(crate) unsafe extern "system" fn hook_create_program() -> u32 {
    let original: unsafe extern "system" fn() -> u32 =
        unsafe { std::mem::transmute(ORIG_CREATE_PROGRAM.load(Ordering::Acquire)) };
    if internal() {
        return unsafe { original() };
    }
    let name = unsafe { original() };
    record(|state| state.create_program(name));
    name
}

#[allow(non_snake_case)]
pub(crate) unsafe extern "system" fn hook_link_program(program: u32) {
    let original: unsafe extern "system" fn(u32) =
        unsafe { std::mem::transmute(ORIG_LINK_PROGRAM.load(Ordering::Acquire)) };
    if internal() {
        unsafe { original(program) };
        return;
    }
    unsafe { original(program) };
    record(|state| state.link_program(program));
}

#[allow(non_snake_case)]
pub(crate) unsafe extern "system" fn hook_program_binary(
    program: u32,
    format: u32,
    binary: *const c_void,
    length: i32,
) {
    let original: unsafe extern "system" fn(u32, u32, *const c_void, i32) =
        unsafe { std::mem::transmute(ORIG_PROGRAM_BINARY.load(Ordering::Acquire)) };
    unsafe { original(program, format, binary, length) };
    if internal() || binary.is_null() || length <= 0 {
        return;
    }
    let bytes =
        unsafe { std::slice::from_raw_parts(binary.cast::<u8>(), length as usize) }.to_vec();
    record(|state| state.program_binary(program, format, bytes));
}

#[allow(non_snake_case)]
pub(crate) unsafe extern "system" fn hook_fence_sync(condition: u32, flags: u32) -> *mut c_void {
    let original: unsafe extern "system" fn(u32, u32) -> *mut c_void =
        unsafe { std::mem::transmute(ORIG_FENCE_SYNC.load(Ordering::Acquire)) };
    if internal() {
        return unsafe { original(condition, flags) };
    }
    let sync = unsafe { original(condition, flags) };
    record(|state| state.fence_sync(sync, condition, flags));
    sync
}

#[allow(non_snake_case)]
pub(crate) unsafe extern "system" fn hook_delete_sync(sync: *mut c_void) {
    let original: unsafe extern "system" fn(*mut c_void) =
        unsafe { std::mem::transmute(ORIG_DELETE_SYNC.load(Ordering::Acquire)) };
    if !internal() {
        record(|state| state.delete_sync(sync));
    }
    unsafe { original(sync) };
}

#[allow(non_snake_case)]
pub(crate) unsafe extern "system" fn hook_map_buffer(target: u32, access: u32) -> *mut c_void {
    let original: unsafe extern "system" fn(u32, u32) -> *mut c_void =
        unsafe { std::mem::transmute(ORIG_MAP_BUFFER.load(Ordering::Acquire)) };
    if internal() {
        return unsafe { original(target, access) };
    }
    record(|state| state.touch_bound_buffer(target));
    let pointer = unsafe { original(target, access) };
    if !pointer.is_null() {
        record(|state| state.map_buffer(target, access, pointer));
    }
    pointer
}

#[allow(non_snake_case)]
pub(crate) unsafe extern "system" fn hook_map_buffer_range(
    target: u32,
    offset: isize,
    length: isize,
    access: u32,
) -> *mut c_void {
    let original: unsafe extern "system" fn(u32, isize, isize, u32) -> *mut c_void =
        unsafe { std::mem::transmute(ORIG_MAP_BUFFER_RANGE.load(Ordering::Acquire)) };
    if internal() {
        return unsafe { original(target, offset, length, access) };
    }
    record(|state| state.touch_bound_buffer(target));
    let pointer = unsafe { original(target, offset, length, access) };
    if !pointer.is_null() {
        record(|state| {
            state.map_buffer_range(target, offset as i64, length as i64, access, pointer)
        });
    }
    pointer
}

pub(crate) fn export_hooks() -> Vec<(&'static str, &'static [u8], usize, &'static AtomicUsize)> {
    vec![
        (
            "opengl32.dll",
            b"wglGetProcAddress",
            hook_wgl_get_proc_address as *const () as usize,
            &ORIG_WGL_GET_PROC_ADDRESS,
        ),
        (
            "opengl32.dll",
            b"wglSwapBuffers",
            hook_wgl_swap_buffers as *const () as usize,
            &ORIG_WGL_SWAP_BUFFERS,
        ),
        (
            "gdi32.dll",
            b"SwapBuffers",
            hook_swap_buffers as *const () as usize,
            &ORIG_SWAP_BUFFERS,
        ),
        (
            "opengl32.dll",
            b"glViewport",
            hook_viewport as *const () as usize,
            &ORIG_VIEWPORT,
        ),
        (
            "opengl32.dll",
            b"glScissor",
            hook_scissor as *const () as usize,
            &ORIG_SCISSOR,
        ),
        (
            "opengl32.dll",
            b"glEnable",
            hook_enable as *const () as usize,
            &ORIG_ENABLE,
        ),
        (
            "opengl32.dll",
            b"glDisable",
            hook_disable as *const () as usize,
            &ORIG_DISABLE,
        ),
        (
            "opengl32.dll",
            b"glDepthFunc",
            hook_depth_func as *const () as usize,
            &ORIG_DEPTH_FUNC,
        ),
        (
            "opengl32.dll",
            b"glDepthMask",
            hook_depth_mask as *const () as usize,
            &ORIG_DEPTH_MASK,
        ),
        (
            "opengl32.dll",
            b"glDepthRange",
            hook_depth_range as *const () as usize,
            &ORIG_DEPTH_RANGE,
        ),
        (
            "opengl32.dll",
            b"glClearColor",
            hook_clear_color as *const () as usize,
            &ORIG_CLEAR_COLOR,
        ),
        (
            "opengl32.dll",
            b"glClearDepth",
            hook_clear_depth as *const () as usize,
            &ORIG_CLEAR_DEPTH,
        ),
        (
            "opengl32.dll",
            b"glClearStencil",
            hook_clear_stencil as *const () as usize,
            &ORIG_CLEAR_STENCIL,
        ),
        (
            "opengl32.dll",
            b"glClear",
            hook_clear as *const () as usize,
            &ORIG_CLEAR,
        ),
        (
            "opengl32.dll",
            b"glBlendFunc",
            hook_blend_func as *const () as usize,
            &ORIG_BLEND_FUNC,
        ),
        (
            "opengl32.dll",
            b"glColorMask",
            hook_color_mask as *const () as usize,
            &ORIG_COLOR_MASK,
        ),
        (
            "opengl32.dll",
            b"glCullFace",
            hook_cull_face as *const () as usize,
            &ORIG_CULL_FACE,
        ),
        (
            "opengl32.dll",
            b"glFrontFace",
            hook_front_face as *const () as usize,
            &ORIG_FRONT_FACE,
        ),
        (
            "opengl32.dll",
            b"glPolygonMode",
            hook_polygon_mode as *const () as usize,
            &ORIG_POLYGON_MODE,
        ),
        (
            "opengl32.dll",
            b"glPolygonOffset",
            hook_polygon_offset as *const () as usize,
            &ORIG_POLYGON_OFFSET,
        ),
        (
            "opengl32.dll",
            b"glLineWidth",
            hook_line_width as *const () as usize,
            &ORIG_LINE_WIDTH,
        ),
        (
            "opengl32.dll",
            b"glPointSize",
            hook_point_size as *const () as usize,
            &ORIG_POINT_SIZE,
        ),
        (
            "opengl32.dll",
            b"glStencilFunc",
            hook_stencil_func as *const () as usize,
            &ORIG_STENCIL_FUNC,
        ),
        (
            "opengl32.dll",
            b"glStencilOp",
            hook_stencil_op as *const () as usize,
            &ORIG_STENCIL_OP,
        ),
        (
            "opengl32.dll",
            b"glStencilMask",
            hook_stencil_mask as *const () as usize,
            &ORIG_STENCIL_MASK,
        ),
        (
            "opengl32.dll",
            b"glLogicOp",
            hook_logic_op as *const () as usize,
            &ORIG_LOGIC_OP,
        ),
        (
            "opengl32.dll",
            b"glPixelStorei",
            hook_pixel_storei as *const () as usize,
            &ORIG_PIXEL_STOREI,
        ),
        (
            "opengl32.dll",
            b"glReadBuffer",
            hook_read_buffer as *const () as usize,
            &ORIG_READ_BUFFER,
        ),
        (
            "opengl32.dll",
            b"glBindTexture",
            hook_bind_texture as *const () as usize,
            &ORIG_BIND_TEXTURE,
        ),
        (
            "opengl32.dll",
            b"glDeleteTextures",
            hook_delete_textures as *const () as usize,
            &ORIG_DELETE_TEXTURES,
        ),
        (
            "opengl32.dll",
            b"glTexParameteri",
            hook_tex_parameter_i as *const () as usize,
            &ORIG_TEX_PARAMETER_I,
        ),
        (
            "opengl32.dll",
            b"glTexParameterf",
            hook_tex_parameter_f as *const () as usize,
            &ORIG_TEX_PARAMETER_F,
        ),
        (
            "opengl32.dll",
            b"glTexParameteriv",
            hook_tex_parameter_iv as *const () as usize,
            &ORIG_TEX_PARAMETER_IV,
        ),
        (
            "opengl32.dll",
            b"glTexParameterfv",
            hook_tex_parameter_fv as *const () as usize,
            &ORIG_TEX_PARAMETER_FV,
        ),
        (
            "opengl32.dll",
            b"glTexImage1D",
            hook_tex_image_1d as *const () as usize,
            &ORIG_TEX_IMAGE_1D,
        ),
        (
            "opengl32.dll",
            b"glTexImage2D",
            hook_tex_image_2d as *const () as usize,
            &ORIG_TEX_IMAGE_2D,
        ),
        (
            "opengl32.dll",
            b"glTexSubImage1D",
            hook_tex_sub_image_1d as *const () as usize,
            &ORIG_TEX_SUB_IMAGE_1D,
        ),
        (
            "opengl32.dll",
            b"glTexSubImage2D",
            hook_tex_sub_image_2d as *const () as usize,
            &ORIG_TEX_SUB_IMAGE_2D,
        ),
        (
            "opengl32.dll",
            b"glCopyTexSubImage2D",
            hook_copy_tex_sub_image_2d as *const () as usize,
            &ORIG_COPY_TEX_SUB_IMAGE_2D,
        ),
        (
            "opengl32.dll",
            b"glDrawArrays",
            hook_draw_arrays as *const () as usize,
            &ORIG_DRAW_ARRAYS,
        ),
        (
            "opengl32.dll",
            b"glDrawElements",
            hook_draw_elements as *const () as usize,
            &ORIG_DRAW_ELEMENTS,
        ),
    ]
}

pub(crate) fn extra_lookup(name: &[u8]) -> Option<(usize, &'static AtomicUsize)> {
    match name {
        b"glCreateShader" => Some((
            hook_create_shader as *const () as usize,
            &ORIG_CREATE_SHADER,
        )),
        b"glCreateProgram" => Some((
            hook_create_program as *const () as usize,
            &ORIG_CREATE_PROGRAM,
        )),
        b"glLinkProgram" => Some((hook_link_program as *const () as usize, &ORIG_LINK_PROGRAM)),
        b"glProgramBinary" => Some((
            hook_program_binary as *const () as usize,
            &ORIG_PROGRAM_BINARY,
        )),
        b"glFenceSync" => Some((hook_fence_sync as *const () as usize, &ORIG_FENCE_SYNC)),
        b"glDeleteSync" => Some((hook_delete_sync as *const () as usize, &ORIG_DELETE_SYNC)),
        b"glMapBuffer" => Some((hook_map_buffer as *const () as usize, &ORIG_MAP_BUFFER)),
        b"glMapBufferRange" => Some((
            hook_map_buffer_range as *const () as usize,
            &ORIG_MAP_BUFFER_RANGE,
        )),
        _ => None,
    }
}
