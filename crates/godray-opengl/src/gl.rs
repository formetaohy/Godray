use std::ffi::c_void;

macro_rules! gl_table {
    ($( $field:ident => $sym:literal : fn($($arg:ty),*) -> $ret:ty ; )*) => {
        #[derive(Clone, Copy)]
        pub struct Gl {
            $( pub $field: unsafe extern "system" fn($($arg),*) -> $ret, )*
        }

        impl Gl {
            pub unsafe fn load(module: *mut c_void) -> Result<Self, String> {
                let mut missing: Vec<&'static str> = Vec::new();
                $(
                    let $field = unsafe { resolve(module, $sym) }
                        .map(|pointer| unsafe {
                            std::mem::transmute::<*const c_void, unsafe extern "system" fn($($arg),*) -> $ret>(pointer)
                        });
                    if $field.is_none() {
                        missing.push($sym);
                    }
                )*
                if !missing.is_empty() {
                    missing.sort_unstable();
                    return Err(format!("OpenGL functions unavailable: {}", missing.join(", ")));
                }
                Ok(Self {
                    $( $field: $field.expect("resolved OpenGL function"), )*
                })
            }
        }
    };
}

unsafe fn resolve(module: *mut c_void, name: &'static str) -> Option<*const c_void> {
    use windows::Win32::System::LibraryLoader::GetProcAddress;
    use windows::core::PCSTR;
    let mut text = Vec::with_capacity(name.len() + 1);
    text.extend_from_slice(name.as_bytes());
    text.push(0);
    if let Some(get) = unsafe {
        GetProcAddress(
            windows::Win32::Foundation::HMODULE(module),
            windows::core::s!("wglGetProcAddress"),
        )
    } {
        let get: unsafe extern "system" fn(*const i8) -> *const c_void =
            unsafe { std::mem::transmute(get) };
        let pointer = unsafe { get(text.as_ptr().cast()) };
        if !pointer.is_null() {
            let value = pointer as usize;
            if !matches!(value, 1 | 2 | 3 | 4 | usize::MAX) {
                return Some(pointer);
            }
        }
    }
    let address = unsafe {
        GetProcAddress(
            windows::Win32::Foundation::HMODULE(module),
            PCSTR(text.as_ptr()),
        )
    }?;
    Some(address as *const c_void)
}

gl_table! {
    get_string => "glGetString" : fn(u32) -> *const i8;
    get_integerv => "glGetIntegerv" : fn(u32, *mut i32) -> ();
    get_booleanv => "glGetBooleanv" : fn(u32, *mut u8) -> ();
    get_booleani_v => "glGetBooleani_v" : fn(u32, u32, *mut u8) -> ();
    get_integeri_v => "glGetIntegeri_v" : fn(u32, u32, *mut i32) -> ();
    get_error => "glGetError" : fn() -> u32;
    get_tex_image => "glGetTexImage" : fn(u32, i32, u32, u32, *mut c_void) -> ();
    get_compressed_tex_image => "glGetCompressedTexImage" : fn(u32, i32, *mut c_void) -> ();
    get_buffer_sub_data => "glGetBufferSubData" : fn(u32, isize, isize, *mut c_void) -> ();
    get_programiv => "glGetProgramiv" : fn(u32, u32, *mut i32) -> ();
    get_shaderiv => "glGetShaderiv" : fn(u32, u32, *mut i32) -> ();
    get_attached_shaders => "glGetAttachedShaders" : fn(u32, i32, *mut i32, *mut u32) -> ();
    detach_shader => "glDetachShader" : fn(u32, u32) -> ();
    get_framebuffer_attachment_parameter_iv => "glGetFramebufferAttachmentParameteriv" : fn(u32, u32, u32, *mut i32) -> ();
    check_framebuffer_status => "glCheckFramebufferStatus" : fn(u32) -> u32;
    get_shader_info_log => "glGetShaderInfoLog" : fn(u32, i32, *mut i32, *mut i8) -> ();
    get_program_info_log => "glGetProgramInfoLog" : fn(u32, i32, *mut i32, *mut i8) -> ();
    get_active_uniform => "glGetActiveUniform" : fn(u32, u32, i32, *mut i32, *mut i32, *mut u32, *mut i8) -> ();
    get_active_uniform_block_name => "glGetActiveUniformBlockName" : fn(u32, u32, i32, *mut i32, *mut i8) -> ();
    get_active_uniform_block_iv => "glGetActiveUniformBlockiv" : fn(u32, u32, u32, *mut i32) -> ();
    get_active_uniforms_iv => "glGetActiveUniformsiv" : fn(u32, i32, *const u32, u32, *mut i32) -> ();
    uniform_block_binding => "glUniformBlockBinding" : fn(u32, u32, u32) -> ();
    get_uniform_block_index => "glGetUniformBlockIndex" : fn(u32, *const i8) -> u32;
    get_active_attrib => "glGetActiveAttrib" : fn(u32, u32, i32, *mut i32, *mut i32, *mut u32, *mut i8) -> ();
    get_uniform_location => "glGetUniformLocation" : fn(u32, *const i8) -> i32;
    get_uniformiv => "glGetUniformiv" : fn(u32, i32, *mut i32) -> ();
    get_attrib_location => "glGetAttribLocation" : fn(u32, *const i8) -> i32;
    get_query_object_ui64v => "glGetQueryObjectui64v" : fn(u32, u32, *mut u64) -> ();
    get_query_object_uiv => "glGetQueryObjectuiv" : fn(u32, u32, *mut u32) -> ();
    enable => "glEnable" : fn(u32) -> ();
    disable => "glDisable" : fn(u32) -> ();
    is_enabled => "glIsEnabled" : fn(u32) -> u8;
    viewport => "glViewport" : fn(i32, i32, i32, i32) -> ();
    scissor => "glScissor" : fn(i32, i32, i32, i32) -> ();
    depth_func => "glDepthFunc" : fn(u32) -> ();
    depth_mask => "glDepthMask" : fn(u8) -> ();
    depth_range => "glDepthRange" : fn(f64, f64) -> ();
    clear_color => "glClearColor" : fn(f32, f32, f32, f32) -> ();
    clear_depth => "glClearDepth" : fn(f64) -> ();
    clear_stencil => "glClearStencil" : fn(i32) -> ();
    clear => "glClear" : fn(u32) -> ();
    blend_func_separate => "glBlendFuncSeparate" : fn(u32, u32, u32, u32) -> ();
    blend_equation_separate => "glBlendEquationSeparate" : fn(u32, u32) -> ();
    blend_func_separate_i => "glBlendFuncSeparatei" : fn(u32, u32, u32, u32, u32) -> ();
    blend_equation_separate_i => "glBlendEquationSeparatei" : fn(u32, u32, u32) -> ();
    blend_color => "glBlendColor" : fn(f32, f32, f32, f32) -> ();
    color_mask => "glColorMask" : fn(u8, u8, u8, u8) -> ();
    cull_face => "glCullFace" : fn(u32) -> ();
    front_face => "glFrontFace" : fn(u32) -> ();
    polygon_mode => "glPolygonMode" : fn(u32, u32) -> ();
    polygon_offset => "glPolygonOffset" : fn(f32, f32) -> ();
    line_width => "glLineWidth" : fn(f32) -> ();
    point_size => "glPointSize" : fn(f32) -> ();
    stencil_func_separate => "glStencilFuncSeparate" : fn(u32, u32, i32, u32) -> ();
    stencil_op_separate => "glStencilOpSeparate" : fn(u32, u32, u32, u32) -> ();
    stencil_mask_separate => "glStencilMaskSeparate" : fn(u32, u32) -> ();
    logic_op => "glLogicOp" : fn(u32) -> ();
    clip_control => "glClipControl" : fn(u32, u32) -> ();
    provoking_vertex => "glProvokingVertex" : fn(u32) -> ();
    sample_maski => "glSampleMaski" : fn(u32, u32) -> ();
    sample_coverage => "glSampleCoverage" : fn(f32, u8) -> ();
    primitive_restart_index => "glPrimitiveRestartIndex" : fn(u32) -> ();
    pixel_store_i => "glPixelStorei" : fn(u32, i32) -> ();
    clear_buffer_fv => "glClearBufferfv" : fn(u32, i32, *const f32) -> ();
    clear_buffer_iv => "glClearBufferiv" : fn(u32, i32, *const i32) -> ();
    clear_buffer_uiv => "glClearBufferuiv" : fn(u32, i32, *const u32) -> ();
    clear_buffer_fi => "glClearBufferfi" : fn(u32, i32, f32, i32) -> ();
    finish => "glFinish" : fn() -> ();
    read_pixels => "glReadPixels" : fn(i32, i32, i32, i32, u32, u32, *mut c_void) -> ();
    read_buffer => "glReadBuffer" : fn(u32) -> ();
    draw_buffers => "glDrawBuffers" : fn(i32, *const u32) -> ();
    memory_barrier => "glMemoryBarrier" : fn(u32) -> ();
    texture_barrier => "glTextureBarrier" : fn() -> ();
    gen_textures => "glGenTextures" : fn(i32, *mut u32) -> ();
    delete_textures => "glDeleteTextures" : fn(i32, *const u32) -> ();
    bind_texture => "glBindTexture" : fn(u32, u32) -> ();
    active_texture => "glActiveTexture" : fn(u32) -> ();
    tex_parameter_i => "glTexParameteri" : fn(u32, u32, i32) -> ();
    tex_parameter_f => "glTexParameterf" : fn(u32, u32, f32) -> ();
    tex_parameter_fv => "glTexParameterfv" : fn(u32, u32, *const f32) -> ();
    tex_sub_image_1d => "glTexSubImage1D" : fn(u32, i32, i32, i32, u32, u32, *const c_void) -> ();
    tex_sub_image_2d => "glTexSubImage2D" : fn(u32, i32, i32, i32, i32, i32, u32, u32, *const c_void) -> ();
    tex_sub_image_3d => "glTexSubImage3D" : fn(u32, i32, i32, i32, i32, i32, i32, i32, u32, u32, *const c_void) -> ();
    tex_storage_1d => "glTexStorage1D" : fn(u32, i32, u32, i32) -> ();
    tex_storage_2d => "glTexStorage2D" : fn(u32, i32, u32, i32, i32) -> ();
    tex_storage_3d => "glTexStorage3D" : fn(u32, i32, u32, i32, i32, i32) -> ();
    tex_storage_2d_multisample => "glTexStorage2DMultisample" : fn(u32, i32, u32, i32, i32, u8) -> ();
    tex_storage_3d_multisample => "glTexStorage3DMultisample" : fn(u32, i32, u32, i32, i32, i32, u8) -> ();
    copy_image_sub_data => "glCopyImageSubData" : fn(u32, u32, i32, i32, i32, i32, u32, u32, i32, i32, i32, i32, i32, i32, i32) -> ();
    compressed_tex_sub_image_2d => "glCompressedTexSubImage2D" : fn(u32, i32, i32, i32, i32, i32, u32, i32, *const c_void) -> ();
    compressed_tex_sub_image_3d => "glCompressedTexSubImage3D" : fn(u32, i32, i32, i32, i32, i32, i32, i32, u32, i32, *const c_void) -> ();
    generate_mipmap => "glGenerateMipmap" : fn(u32) -> ();
    tex_buffer => "glTexBuffer" : fn(u32, u32, u32) -> ();
    copy_tex_sub_image_2d => "glCopyTexSubImage2D" : fn(u32, i32, i32, i32, i32, i32, i32, i32) -> ();
    gen_buffers => "glGenBuffers" : fn(i32, *mut u32) -> ();
    delete_buffers => "glDeleteBuffers" : fn(i32, *const u32) -> ();
    bind_buffer => "glBindBuffer" : fn(u32, u32) -> ();
    bind_buffer_base => "glBindBufferBase" : fn(u32, u32, u32) -> ();
    bind_buffer_range => "glBindBufferRange" : fn(u32, u32, u32, isize, isize) -> ();
    buffer_data => "glBufferData" : fn(u32, isize, *const c_void, u32) -> ();
    buffer_sub_data => "glBufferSubData" : fn(u32, isize, isize, *const c_void) -> ();
    buffer_storage => "glBufferStorage" : fn(u32, isize, *const c_void, u32) -> ();
    copy_buffer_sub_data => "glCopyBufferSubData" : fn(u32, u32, isize, isize, isize) -> ();
    gen_vertex_arrays => "glGenVertexArrays" : fn(i32, *mut u32) -> ();
    delete_vertex_arrays => "glDeleteVertexArrays" : fn(i32, *const u32) -> ();
    bind_vertex_array => "glBindVertexArray" : fn(u32) -> ();
    enable_vertex_attrib_array => "glEnableVertexAttribArray" : fn(u32) -> ();
    disable_vertex_attrib_array => "glDisableVertexAttribArray" : fn(u32) -> ();
    vertex_attrib_pointer => "glVertexAttribPointer" : fn(u32, i32, u32, u8, i32, *const c_void) -> ();
    vertex_attrib_i_pointer => "glVertexAttribIPointer" : fn(u32, i32, u32, i32, *const c_void) -> ();
    vertex_attrib_divisor => "glVertexAttribDivisor" : fn(u32, u32) -> ();
    vertex_attrib_4f => "glVertexAttrib4f" : fn(u32, f32, f32, f32, f32) -> ();
    vertex_attrib_i_4i => "glVertexAttribI4i" : fn(u32, i32, i32, i32, i32) -> ();
    vertex_attrib_i_4ui => "glVertexAttribI4ui" : fn(u32, u32, u32, u32, u32) -> ();
    vertex_attrib_format => "glVertexAttribFormat" : fn(u32, i32, u32, u8, u32) -> ();
    vertex_attrib_i_format => "glVertexAttribIFormat" : fn(u32, i32, u32, u32) -> ();
    vertex_attrib_binding => "glVertexAttribBinding" : fn(u32, u32) -> ();
    bind_vertex_buffer => "glBindVertexBuffer" : fn(u32, u32, isize, i32) -> ();
    vertex_binding_divisor => "glVertexBindingDivisor" : fn(u32, u32) -> ();
    gen_framebuffers => "glGenFramebuffers" : fn(i32, *mut u32) -> ();
    delete_framebuffers => "glDeleteFramebuffers" : fn(i32, *const u32) -> ();
    bind_framebuffer => "glBindFramebuffer" : fn(u32, u32) -> ();
    framebuffer_texture_2d => "glFramebufferTexture2D" : fn(u32, u32, u32, u32, i32) -> ();
    framebuffer_texture_layer => "glFramebufferTextureLayer" : fn(u32, u32, u32, i32, i32) -> ();
    framebuffer_renderbuffer => "glFramebufferRenderbuffer" : fn(u32, u32, u32, u32) -> ();
    framebuffer_parameter_i => "glFramebufferParameteri" : fn(u32, u32, i32) -> ();
    gen_renderbuffers => "glGenRenderbuffers" : fn(i32, *mut u32) -> ();
    delete_renderbuffers => "glDeleteRenderbuffers" : fn(i32, *const u32) -> ();
    gen_queries => "glGenQueries" : fn(i32, *mut u32) -> ();
    delete_queries => "glDeleteQueries" : fn(i32, *const u32) -> ();
    bind_renderbuffer => "glBindRenderbuffer" : fn(u32, u32) -> ();
    renderbuffer_storage => "glRenderbufferStorage" : fn(u32, u32, i32, i32) -> ();
    renderbuffer_storage_multisample => "glRenderbufferStorageMultisample" : fn(u32, i32, u32, i32, i32) -> ();
    blit_framebuffer => "glBlitFramebuffer" : fn(i32, i32, i32, i32, i32, i32, i32, i32, u32, u32) -> ();
    create_shader => "glCreateShader" : fn(u32) -> u32;
    delete_shader => "glDeleteShader" : fn(u32) -> ();
    shader_source => "glShaderSource" : fn(u32, i32, *const *const i8, *const i32) -> ();
    compile_shader => "glCompileShader" : fn(u32) -> ();
    create_program => "glCreateProgram" : fn() -> u32;
    delete_program => "glDeleteProgram" : fn(u32) -> ();
    attach_shader => "glAttachShader" : fn(u32, u32) -> ();
    link_program => "glLinkProgram" : fn(u32) -> ();
    program_binary => "glProgramBinary" : fn(u32, u32, *const c_void, i32) -> ();
    use_program => "glUseProgram" : fn(u32) -> ();
    bind_attrib_location => "glBindAttribLocation" : fn(u32, u32, *const i8) -> ();
    transform_feedback_varyings => "glTransformFeedbackVaryings" : fn(u32, i32, *const *const i8, u32) -> ();
    uniform_1fv => "glUniform1fv" : fn(i32, i32, *const f32) -> ();
    uniform_2fv => "glUniform2fv" : fn(i32, i32, *const f32) -> ();
    uniform_3fv => "glUniform3fv" : fn(i32, i32, *const f32) -> ();
    uniform_4fv => "glUniform4fv" : fn(i32, i32, *const f32) -> ();
    uniform_1iv => "glUniform1iv" : fn(i32, i32, *const i32) -> ();
    uniform_2iv => "glUniform2iv" : fn(i32, i32, *const i32) -> ();
    uniform_3iv => "glUniform3iv" : fn(i32, i32, *const i32) -> ();
    uniform_4iv => "glUniform4iv" : fn(i32, i32, *const i32) -> ();
    uniform_1uiv => "glUniform1uiv" : fn(i32, i32, *const u32) -> ();
    uniform_2uiv => "glUniform2uiv" : fn(i32, i32, *const u32) -> ();
    uniform_3uiv => "glUniform3uiv" : fn(i32, i32, *const u32) -> ();
    uniform_4uiv => "glUniform4uiv" : fn(i32, i32, *const u32) -> ();
    uniform_matrix_2fv => "glUniformMatrix2fv" : fn(i32, i32, u8, *const f32) -> ();
    uniform_matrix_3fv => "glUniformMatrix3fv" : fn(i32, i32, u8, *const f32) -> ();
    uniform_matrix_4fv => "glUniformMatrix4fv" : fn(i32, i32, u8, *const f32) -> ();
    uniform_matrix_2x3fv => "glUniformMatrix2x3fv" : fn(i32, i32, u8, *const f32) -> ();
    uniform_matrix_2x4fv => "glUniformMatrix2x4fv" : fn(i32, i32, u8, *const f32) -> ();
    uniform_matrix_3x2fv => "glUniformMatrix3x2fv" : fn(i32, i32, u8, *const f32) -> ();
    uniform_matrix_3x4fv => "glUniformMatrix3x4fv" : fn(i32, i32, u8, *const f32) -> ();
    uniform_matrix_4x2fv => "glUniformMatrix4x2fv" : fn(i32, i32, u8, *const f32) -> ();
    uniform_matrix_4x3fv => "glUniformMatrix4x3fv" : fn(i32, i32, u8, *const f32) -> ();
    bind_image_texture => "glBindImageTexture" : fn(u32, u32, i32, u8, i32, u32, u32) -> ();
    dispatch_compute => "glDispatchCompute" : fn(u32, u32, u32) -> ();
    dispatch_compute_indirect => "glDispatchComputeIndirect" : fn(isize) -> ();
    begin_transform_feedback => "glBeginTransformFeedback" : fn(u32) -> ();
    end_transform_feedback => "glEndTransformFeedback" : fn() -> ();
    begin_query => "glBeginQuery" : fn(u32, u32) -> ();
    end_query => "glEndQuery" : fn(u32) -> ();
    query_counter => "glQueryCounter" : fn(u32, u32) -> ();
    fence_sync => "glFenceSync" : fn(u32, u32) -> *mut c_void;
    delete_sync => "glDeleteSync" : fn(*mut c_void) -> ();
    gen_samplers => "glGenSamplers" : fn(i32, *mut u32) -> ();
    delete_samplers => "glDeleteSamplers" : fn(i32, *const u32) -> ();
    bind_sampler => "glBindSampler" : fn(u32, u32) -> ();
    sampler_parameter_i => "glSamplerParameteri" : fn(u32, u32, i32) -> ();
    sampler_parameter_f => "glSamplerParameterf" : fn(u32, u32, f32) -> ();
    sampler_parameter_fv => "glSamplerParameterfv" : fn(u32, u32, *const f32) -> ();
    draw_arrays => "glDrawArrays" : fn(u32, i32, i32) -> ();
    draw_elements => "glDrawElements" : fn(u32, i32, u32, *const c_void) -> ();
    draw_arrays_instanced => "glDrawArraysInstanced" : fn(u32, i32, i32, i32) -> ();
    draw_elements_instanced => "glDrawElementsInstanced" : fn(u32, i32, u32, *const c_void, i32) -> ();
    draw_elements_instanced_base_vertex => "glDrawElementsInstancedBaseVertex" : fn(u32, i32, u32, *const c_void, i32, i32) -> ();
    draw_arrays_instanced_base_instance => "glDrawArraysInstancedBaseInstance" : fn(u32, i32, i32, i32, u32) -> ();
    draw_elements_instanced_base_vertex_base_instance => "glDrawElementsInstancedBaseVertexBaseInstance" : fn(u32, i32, u32, *const c_void, i32, i32, u32) -> ();
    draw_arrays_indirect => "glDrawArraysIndirect" : fn(u32, *const c_void) -> ();
    draw_elements_indirect => "glDrawElementsIndirect" : fn(u32, u32, *const c_void) -> ();
}
