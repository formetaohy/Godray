use std::ffi::{CString, c_void};

use windows_sys::Win32::Graphics::Gdi::GetDC;
use windows_sys::Win32::Graphics::OpenGL::{
    ChoosePixelFormat, PFD_DOUBLEBUFFER, PFD_DRAW_TO_WINDOW, PFD_MAIN_PLANE, PFD_SUPPORT_OPENGL,
    PFD_TYPE_RGBA, PIXELFORMATDESCRIPTOR, SetPixelFormat,
};
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryW};

use crate::support::{Window, frame_limit, pump_messages, run};

unsafe fn function_pointer<Src: Copy, T: Copy>(value: Src) -> T {
    unsafe { std::mem::transmute_copy(&value) }
}

struct Gl {
    clear_color: unsafe extern "system" fn(f32, f32, f32, f32),
    clear: unsafe extern "system" fn(u32),
    viewport: unsafe extern "system" fn(i32, i32, i32, i32),
    create_shader: unsafe extern "system" fn(u32) -> u32,
    shader_source: unsafe extern "system" fn(u32, i32, *const *const i8, *const i32),
    compile_shader: unsafe extern "system" fn(u32),
    get_shaderiv: unsafe extern "system" fn(u32, u32, *mut i32),
    create_program: unsafe extern "system" fn() -> u32,
    attach_shader: unsafe extern "system" fn(u32, u32),
    link_program: unsafe extern "system" fn(u32),
    get_programiv: unsafe extern "system" fn(u32, u32, *mut i32),
    use_program: unsafe extern "system" fn(u32),
    get_uniform_location: unsafe extern "system" fn(u32, *const i8) -> i32,
    uniform1f: unsafe extern "system" fn(i32, f32),
    uniform1i: unsafe extern "system" fn(i32, i32),
    uniform4f: unsafe extern "system" fn(i32, f32, f32, f32, f32),
    gen_vertex_arrays: unsafe extern "system" fn(i32, *mut u32),
    bind_vertex_array: unsafe extern "system" fn(u32),
    gen_buffers: unsafe extern "system" fn(i32, *mut u32),
    bind_buffer: unsafe extern "system" fn(u32, u32),
    buffer_storage: unsafe extern "system" fn(u32, isize, *const c_void, u32),
    map_buffer_range: unsafe extern "system" fn(u32, isize, isize, u32) -> *mut c_void,
    enable_vertex_attrib_array: unsafe extern "system" fn(u32),
    vertex_attrib_pointer: unsafe extern "system" fn(u32, i32, u32, u8, i32, *const c_void),
    gen_textures: unsafe extern "system" fn(i32, *mut u32),
    active_texture: unsafe extern "system" fn(u32),
    bind_texture: unsafe extern "system" fn(u32, u32),
    tex_image_2d: unsafe extern "system" fn(u32, i32, i32, i32, i32, i32, u32, u32, *const c_void),
    tex_parameter_i: unsafe extern "system" fn(u32, u32, i32),
    generate_mipmap: unsafe extern "system" fn(u32),
    gen_framebuffers: unsafe extern "system" fn(i32, *mut u32),
    bind_framebuffer: unsafe extern "system" fn(u32, u32),
    framebuffer_texture_2d: unsafe extern "system" fn(u32, u32, u32, u32, i32),
    draw_arrays: unsafe extern "system" fn(u32, i32, i32),
    draw_arrays_indirect: unsafe extern "system" fn(u32, *const c_void),
    draw_elements_indirect: unsafe extern "system" fn(u32, u32, *const c_void),
    read_pixels: unsafe extern "system" fn(i32, i32, i32, i32, u32, u32, *mut c_void),
    get_error: unsafe extern "system" fn() -> u32,
    get_string: unsafe extern "system" fn(u32) -> *const i8,
}

impl Gl {
    unsafe fn load(module: *mut c_void) -> Result<Self, String> {
        let get = unsafe { GetProcAddress(module, c"wglGetProcAddress".as_ptr().cast()) }
            .ok_or_else(|| "wglGetProcAddress missing".to_owned())?;
        let get: unsafe extern "system" fn(*const i8) -> *const c_void =
            unsafe { function_pointer(get) };
        let resolve = |name: &str| -> Result<*const c_void, String> {
            let text = CString::new(name).expect("name");
            let pointer = unsafe { get(text.as_ptr()) };
            if !pointer.is_null() && !matches!(pointer as usize, 1..=4) {
                return Ok(pointer);
            }
            let pointer = unsafe { GetProcAddress(module, text.as_ptr().cast()) };
            pointer
                .map(|pointer| pointer as *const c_void)
                .ok_or_else(|| format!("OpenGL function {name} unavailable"))
        };
        macro_rules! load {
            ($($field:ident => $name:literal),* $(,)?) => {
                Ok(Self {
                    $( $field: unsafe { function_pointer(resolve($name)?) }, )*
                })
            };
        }
        load! {
            clear_color => "glClearColor",
                clear => "glClear",
                viewport => "glViewport",
                create_shader => "glCreateShader",
                shader_source => "glShaderSource",
                compile_shader => "glCompileShader",
                get_shaderiv => "glGetShaderiv",
                create_program => "glCreateProgram",
                attach_shader => "glAttachShader",
                link_program => "glLinkProgram",
                get_programiv => "glGetProgramiv",
                use_program => "glUseProgram",
                get_uniform_location => "glGetUniformLocation",
                uniform1f => "glUniform1f",
                uniform1i => "glUniform1i",
                uniform4f => "glUniform4f",
                gen_vertex_arrays => "glGenVertexArrays",
                bind_vertex_array => "glBindVertexArray",
                gen_buffers => "glGenBuffers",
                bind_buffer => "glBindBuffer",
                buffer_storage => "glBufferStorage",
                map_buffer_range => "glMapBufferRange",
                enable_vertex_attrib_array => "glEnableVertexAttribArray",
                vertex_attrib_pointer => "glVertexAttribPointer",
                gen_textures => "glGenTextures",
                active_texture => "glActiveTexture",
                bind_texture => "glBindTexture",
                tex_image_2d => "glTexImage2D",
                tex_parameter_i => "glTexParameteri",
                generate_mipmap => "glGenerateMipmap",
                gen_framebuffers => "glGenFramebuffers",
                bind_framebuffer => "glBindFramebuffer",
                framebuffer_texture_2d => "glFramebufferTexture2D",
                draw_arrays => "glDrawArrays",
                draw_arrays_indirect => "glDrawArraysIndirect",
                draw_elements_indirect => "glDrawElementsIndirect",
                read_pixels => "glReadPixels",
            get_error => "glGetError",
            get_string => "glGetString",
        }
    }
}

fn run_probe() -> Result<(), String> {
    let window = Window::create()?;
    let dc = unsafe { GetDC(window.handle) };
    if dc.is_null() {
        return Err("GetDC failed".to_owned());
    }
    let format = PIXELFORMATDESCRIPTOR {
        nSize: size_of::<PIXELFORMATDESCRIPTOR>() as u16,
        nVersion: 1,
        dwFlags: PFD_DRAW_TO_WINDOW | PFD_SUPPORT_OPENGL | PFD_DOUBLEBUFFER,
        iPixelType: PFD_TYPE_RGBA,
        cColorBits: 32,
        cAlphaBits: 8,
        cDepthBits: 24,
        cStencilBits: 8,
        iLayerType: PFD_MAIN_PLANE as u8,
        ..unsafe { std::mem::zeroed() }
    };
    let pixel_format = unsafe { ChoosePixelFormat(dc, &format) };
    if pixel_format == 0 {
        return Err("ChoosePixelFormat failed".to_owned());
    }
    if unsafe { SetPixelFormat(dc, pixel_format, &format) } == 0 {
        return Err("SetPixelFormat failed".to_owned());
    }
    let wide: Vec<u16> = "opengl32.dll"
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let module = unsafe { LoadLibraryW(wide.as_ptr()) };
    if module.is_null() {
        return Err("LoadLibraryW(opengl32) failed".to_owned());
    }
    let create_context = unsafe { GetProcAddress(module, c"wglCreateContext".as_ptr().cast()) }
        .ok_or_else(|| "wglCreateContext missing".to_owned())?;
    let create_context: unsafe extern "system" fn(*mut c_void) -> *mut c_void =
        unsafe { function_pointer(create_context) };
    let make_current = unsafe { GetProcAddress(module, c"wglMakeCurrent".as_ptr().cast()) }
        .ok_or_else(|| "wglMakeCurrent missing".to_owned())?;
    let make_current: unsafe extern "system" fn(*mut c_void, *mut c_void) -> i32 =
        unsafe { function_pointer(make_current) };
    let swap_buffers = unsafe {
        GetProcAddress(
            GetModuleHandleW(std::ptr::null()),
            c"SwapBuffers".as_ptr().cast(),
        )
    };
    let swap_buffers: unsafe extern "system" fn(*mut c_void) -> i32 = match swap_buffers {
        Some(pointer) => unsafe { function_pointer(pointer) },
        None => {
            let gdi = unsafe {
                LoadLibraryW(
                    "gdi32.dll"
                        .encode_utf16()
                        .chain(std::iter::once(0))
                        .collect::<Vec<u16>>()
                        .as_ptr(),
                )
            };
            let pointer = unsafe { GetProcAddress(gdi, c"SwapBuffers".as_ptr().cast()) }
                .ok_or_else(|| "SwapBuffers missing".to_owned())?;
            unsafe { function_pointer(pointer) }
        }
    };
    let context = unsafe { create_context(dc) };
    if context.is_null() {
        return Err("wglCreateContext failed".to_owned());
    }
    if unsafe { make_current(dc, context) } == 0 {
        return Err("wglMakeCurrent failed".to_owned());
    }
    let gl = unsafe { Gl::load(module) }?;
    let renderer = unsafe { std::ffi::CStr::from_ptr((gl.get_string)(0x1F01)) }
        .to_string_lossy()
        .into_owned();
    eprintln!("probe opengl renderer: {renderer}");

    const WIDTH: i32 = 64;
    const HEIGHT: i32 = 64;
    let vertex_source = CString::new(
        "#version 330 core\n\
         layout(location=0) in vec2 position;\n\
         layout(location=1) in vec3 color;\n\
         out vec3 vcolor;\n\
         uniform vec4 offset;\n\
         void main() { gl_Position = vec4(position * 0.75 + offset.xy, 0.0, 1.0); vcolor = color; }\n",
    )
    .unwrap();
    let fragment_source = CString::new(
        "#version 330 core\n\
         in vec3 vcolor;\n\
         out vec4 color;\n\
         uniform sampler2D tex;\n\
         uniform float brightness;\n\
         void main() { if (gl_FragCoord.x < 16.0) discard; color = texture(tex, gl_FragCoord.xy / 256.0) * vec4(vcolor * brightness, 1.0); }\n",
    )
    .unwrap();
    let vertex_shader = unsafe { (gl.create_shader)(0x8B31) };
    let fragment_shader = unsafe { (gl.create_shader)(0x8B30) };
    for (shader, source) in [
        (vertex_shader, &vertex_source),
        (fragment_shader, &fragment_source),
    ] {
        let pointer = source.as_ptr();
        let length = source.as_bytes().len() as i32;
        unsafe {
            (gl.shader_source)(shader, 1, &pointer, &length);
            (gl.compile_shader)(shader);
            let mut status = 0;
            (gl.get_shaderiv)(shader, 0x8B81, &mut status);
            if status == 0 {
                return Err(format!("shader compile failed: {status}"));
            }
        }
    }
    let program = unsafe { (gl.create_program)() };
    unsafe {
        (gl.attach_shader)(program, vertex_shader);
        (gl.attach_shader)(program, fragment_shader);
        (gl.link_program)(program);
        let mut status = 0;
        (gl.get_programiv)(program, 0x8B82, &mut status);
        if status == 0 {
            return Err(format!("program link failed: {status}"));
        }
    }
    let offset_location = unsafe { (gl.get_uniform_location)(program, c"offset".as_ptr().cast()) };
    let brightness_location =
        unsafe { (gl.get_uniform_location)(program, c"brightness".as_ptr().cast()) };
    let texture_location = unsafe { (gl.get_uniform_location)(program, c"tex".as_ptr().cast()) };

    const TRIANGLE_BYTES: usize = 3 * 5 * size_of::<f32>();
    const REGION: usize = 64;
    const STORAGE_BYTES: usize = REGION * 2;
    let mut vao = 0u32;
    let mut vbo = 0u32;
    let mut indirect = 0u32;
    let mut index_buffer = 0u32;
    let mapped;
    let indirect_mapped;
    let elements_mapped;
    unsafe {
        (gl.gen_vertex_arrays)(1, &mut vao);
        (gl.bind_vertex_array)(vao);
        (gl.gen_buffers)(1, &mut vbo);
        (gl.bind_buffer)(0x8892, vbo);
        (gl.buffer_storage)(
            0x8892,
            STORAGE_BYTES as isize,
            std::ptr::null(),
            0x0002 | 0x0100 | 0x0040 | 0x0080,
        );
        (gl.enable_vertex_attrib_array)(0);
        (gl.enable_vertex_attrib_array)(1);
        mapped = (gl.map_buffer_range)(0x8892, 0, STORAGE_BYTES as isize, 0x0002 | 0x0040 | 0x0080);
        if mapped.is_null() {
            return Err("glMapBufferRange returned null".to_owned());
        }
        (gl.gen_buffers)(1, &mut indirect);
        (gl.bind_buffer)(0x8F3F, indirect);
        (gl.buffer_storage)(
            0x8F3F,
            20,
            std::ptr::null(),
            0x0002 | 0x0100 | 0x0040 | 0x0080,
        );
        indirect_mapped = (gl.map_buffer_range)(0x8F3F, 0, 20, 0x0002 | 0x0040 | 0x0080);
        if indirect_mapped.is_null() {
            return Err("indirect glMapBufferRange returned null".to_owned());
        }
        let command = [3u32, 1, 0, 0];
        std::ptr::copy_nonoverlapping(
            command.as_ptr().cast::<u8>(),
            indirect_mapped.cast::<u8>(),
            16,
        );
        (gl.gen_buffers)(1, &mut index_buffer);
        (gl.bind_buffer)(0x8893, index_buffer);
        (gl.buffer_storage)(
            0x8893,
            6,
            std::ptr::null(),
            0x0002 | 0x0100 | 0x0040 | 0x0080,
        );
        elements_mapped = (gl.map_buffer_range)(0x8893, 0, 6, 0x0002 | 0x0040 | 0x0080);
        if elements_mapped.is_null() {
            return Err("element glMapBufferRange returned null".to_owned());
        }
        let indices = [0u16, 1, 2];
        std::ptr::copy_nonoverlapping(
            indices.as_ptr().cast::<u8>(),
            elements_mapped.cast::<u8>(),
            6,
        );
    }
    let first: [f32; 15] = [
        -0.9, -0.8, 1.0, 0.2, 0.2, -0.1, -0.8, 0.2, 1.0, 0.2, -0.5, -0.1, 0.2, 0.2, 1.0,
    ];
    let second: [f32; 15] = [
        0.2, 0.2, 1.0, 1.0, 0.1, 0.9, 0.2, 1.0, 0.2, 0.1, 0.5, 0.9, 0.1, 1.0, 0.2,
    ];
    let mut texels = [0u8; 4 * 4 * 4];
    for y in 0..4 {
        for x in 0..4 {
            let index = (y * 4 + x) * 4;
            texels[index] = (x * 80 + 16) as u8;
            texels[index + 1] = (y * 80 + 16) as u8;
            texels[index + 2] = 128;
            texels[index + 3] = 255;
        }
    }
    let mut texture = 0u32;
    unsafe {
        (gl.gen_textures)(1, &mut texture);
        (gl.active_texture)(0x84C0);
        (gl.bind_texture)(0x0DE1, texture);
        (gl.tex_parameter_i)(0x0DE1, 0x2801, 0x2601);
        (gl.tex_parameter_i)(0x0DE1, 0x2800, 0x2601);
        (gl.tex_parameter_i)(0x0DE1, 0x2802, 0x812F);
        (gl.tex_parameter_i)(0x0DE1, 0x2803, 0x812F);
        (gl.tex_image_2d)(
            0x0DE1,
            0,
            0x8058,
            4,
            4,
            0,
            0x1908,
            0x1401,
            texels.as_ptr().cast(),
        );
        (gl.generate_mipmap)(0x0DE1);
    }
    let mut target_texture = 0u32;
    let mut target_framebuffer = 0u32;
    unsafe {
        (gl.gen_textures)(1, &mut target_texture);
        (gl.bind_texture)(0x0DE1, target_texture);
        (gl.tex_parameter_i)(0x0DE1, 0x2801, 0x2600);
        (gl.tex_parameter_i)(0x0DE1, 0x2800, 0x2600);
        (gl.tex_image_2d)(
            0x0DE1,
            0,
            0x8058,
            WIDTH,
            HEIGHT,
            0,
            0x1908,
            0x1401,
            std::ptr::null(),
        );
        (gl.gen_framebuffers)(1, &mut target_framebuffer);
        (gl.bind_framebuffer)(0x8D40, target_framebuffer);
        (gl.framebuffer_texture_2d)(0x8D40, 0x8CE0, 0x0DE1, target_texture, 0);
        (gl.bind_framebuffer)(0x8D40, 0);
    }
    let limit = frame_limit();
    let mut frame = 0u32;
    loop {
        pump_messages();
        frame += 1;
        let phase = frame as f32 * 0.05;
        unsafe {
            (gl.bind_framebuffer)(0x8D40, target_framebuffer);
            (gl.viewport)(0, 0, WIDTH, HEIGHT);
            (gl.clear_color)(0.1, 0.15 + phase.sin() * 0.02, 0.2, 1.0);
            (gl.clear)(0x4000 | 0x100);
            (gl.use_program)(program);
            (gl.uniform4f)(
                offset_location,
                phase.sin() * 0.1,
                phase.cos() * 0.05,
                0.0,
                0.0,
            );
            (gl.uniform1f)(brightness_location, 0.8 + phase.sin() * 0.1);
            (gl.uniform1i)(texture_location, 0);
            (gl.bind_vertex_array)(vao);
            (gl.bind_buffer)(0x8892, vbo);
            std::ptr::copy_nonoverlapping(
                first.as_ptr().cast::<u8>(),
                mapped.cast::<u8>(),
                TRIANGLE_BYTES,
            );
            (gl.vertex_attrib_pointer)(0, 2, 0x1406, 0, 20, std::ptr::null());
            (gl.vertex_attrib_pointer)(1, 3, 0x1406, 0, 20, 8 as *const c_void);
            (gl.draw_arrays)(0x0004, 0, 3);
            std::ptr::copy_nonoverlapping(
                second.as_ptr().cast::<u8>(),
                mapped.cast::<u8>().add(REGION),
                TRIANGLE_BYTES,
            );
            (gl.vertex_attrib_pointer)(0, 2, 0x1406, 0, 20, REGION as *const c_void);
            (gl.vertex_attrib_pointer)(1, 3, 0x1406, 0, 20, (REGION + 8) as *const c_void);
            (gl.draw_arrays)(0x0004, 0, 3);
            (gl.vertex_attrib_pointer)(0, 2, 0x1406, 0, 20, std::ptr::null());
            (gl.vertex_attrib_pointer)(1, 3, 0x1406, 0, 20, 8 as *const c_void);
            (gl.bind_buffer)(0x8F3F, indirect);
            (gl.draw_arrays_indirect)(0x0004, std::ptr::null());
            let command = [3u32, 1, 0, 0, 0];
            std::ptr::copy_nonoverlapping(
                command.as_ptr().cast::<u8>(),
                indirect_mapped.cast::<u8>(),
                20,
            );
            (gl.draw_elements_indirect)(0x0004, 0x1403, std::ptr::null());
            (gl.bind_buffer)(0x8892, vbo);
            (gl.bind_framebuffer)(0x8D40, 0);
            (gl.clear_color)(0.1, 0.2, 0.3, 1.0);
            (gl.clear)(0x4000);
        }
        let mut error = unsafe { (gl.get_error)() };
        if error != 0 {
            eprintln!("probe opengl error 0x{error:x}");
        }
        let _ = &mut error;
        if unsafe { swap_buffers(dc) } == 0 {
            return Err("SwapBuffers failed".to_owned());
        }
        if limit.is_some_and(|limit| frame >= limit) {
            break;
        }
        if frame_limit().is_none() && frame > 2 {
            std::thread::sleep(std::time::Duration::from_millis(16));
        }
    }
    unsafe {
        let mut pixels = vec![0u8; (WIDTH * HEIGHT * 4) as usize];
        (gl.read_pixels)(
            0,
            0,
            WIDTH,
            HEIGHT,
            0x1908,
            0x1401,
            pixels.as_mut_ptr().cast(),
        );
    }
    unsafe { make_current(std::ptr::null_mut(), std::ptr::null_mut()) };
    Ok(())
}

pub(super) fn main() -> std::process::ExitCode {
    run(run_probe)
}
