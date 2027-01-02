use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::ffi::{CString, c_void};
use std::time::Instant;

use godray_core::ObjectId;
use godray_model::ContentStage;
use godray_model::opengl as md;
use godray_model::profile::ProfileSample;
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Gdi::{GetDC, HDC, ReleaseDC};
use windows::Win32::Graphics::OpenGL::{
    ChoosePixelFormat, DescribePixelFormat, PFD_DOUBLEBUFFER, PFD_DRAW_TO_WINDOW, PFD_MAIN_PLANE,
    PFD_SUPPORT_OPENGL, PFD_TYPE_RGBA, PIXELFORMATDESCRIPTOR, SetPixelFormat, wglCreateContext,
    wglDeleteContext, wglMakeCurrent,
};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, WINDOW_EX_STYLE, WS_POPUP,
};
use windows::core::w;

use crate::Error;
use crate::capture::{Capture, ShaderRecord, resource_slices, texture_layout};
use godray_model::replay::{
    Comparison, ComparisonDifference, Profile, ProfilePhase, ReplayOptions, ReplayOutcome,
    ValidationReport,
};

use crate::gl::Gl;

type GlError = Error;

fn windows_error(message: impl Into<String>) -> GlError {
    Error::Windows(message.into())
}

fn opengl_error(message: impl Into<String>) -> GlError {
    windows_error(format!("OpenGL replay: {}", message.into()))
}

fn texture_target_gl(target: md::TextureTarget) -> u32 {
    match target {
        md::TextureTarget::Texture1D => md::gl::TEXTURE_1D,
        md::TextureTarget::Texture2D => md::gl::TEXTURE_2D,
        md::TextureTarget::Texture3D => md::gl::TEXTURE_3D,
        md::TextureTarget::TextureRectangle => md::gl::TEXTURE_RECTANGLE,
        md::TextureTarget::TextureCubeMap => md::gl::TEXTURE_CUBE_MAP,
        md::TextureTarget::Texture1DArray => md::gl::TEXTURE_1D_ARRAY,
        md::TextureTarget::Texture2DArray => md::gl::TEXTURE_2D_ARRAY,
        md::TextureTarget::TextureCubeMapArray => md::gl::TEXTURE_CUBE_MAP_ARRAY,
        md::TextureTarget::Texture2DMultisample => md::gl::TEXTURE_2D_MULTISAMPLE,
        md::TextureTarget::Texture2DMultisampleArray => md::gl::TEXTURE_2D_MULTISAMPLE_ARRAY,
        md::TextureTarget::TextureBuffer => md::gl::TEXTURE_BUFFER,
    }
}

fn texture_binding_pname(target: u32) -> u32 {
    match target {
        md::gl::TEXTURE_1D => md::gl::TEXTURE_BINDING_1D,
        md::gl::TEXTURE_2D => md::gl::TEXTURE_BINDING_2D,
        md::gl::TEXTURE_3D => md::gl::TEXTURE_BINDING_3D,
        md::gl::TEXTURE_RECTANGLE => md::gl::TEXTURE_BINDING_RECTANGLE,
        md::gl::TEXTURE_CUBE_MAP => md::gl::TEXTURE_BINDING_CUBE_MAP,
        md::gl::TEXTURE_1D_ARRAY => md::gl::TEXTURE_BINDING_1D_ARRAY,
        md::gl::TEXTURE_2D_ARRAY => md::gl::TEXTURE_BINDING_2D_ARRAY,
        md::gl::TEXTURE_CUBE_MAP_ARRAY => md::gl::TEXTURE_BINDING_CUBE_MAP_ARRAY,
        md::gl::TEXTURE_2D_MULTISAMPLE => md::gl::TEXTURE_BINDING_2D_MULTISAMPLE,
        md::gl::TEXTURE_2D_MULTISAMPLE_ARRAY => md::gl::TEXTURE_BINDING_2D_MULTISAMPLE_ARRAY,
        md::gl::TEXTURE_BUFFER => md::gl::TEXTURE_BINDING_BUFFER,
        _ => md::gl::TEXTURE_BINDING_2D,
    }
}

fn shader_stage_gl(stage: md::ShaderStage) -> u32 {
    match stage {
        md::ShaderStage::Vertex => md::gl::VERTEX_SHADER,
        md::ShaderStage::TessControl => md::gl::TESS_CONTROL_SHADER,
        md::ShaderStage::TessEvaluation => md::gl::TESS_EVALUATION_SHADER,
        md::ShaderStage::Geometry => md::gl::GEOMETRY_SHADER,
        md::ShaderStage::Fragment => md::gl::FRAGMENT_SHADER,
        md::ShaderStage::Compute => md::gl::COMPUTE_SHADER,
    }
}

fn requested_pixel_format(capture: &Capture) -> md::PixelFormat {
    capture
        .device
        .as_ref()
        .map(|device| device.pixel_format)
        .filter(|format| format.color_bits > 0)
        .unwrap_or(md::PixelFormat {
            color_bits: 32,
            alpha_bits: 8,
            depth_bits: 24,
            stencil_bits: 8,
            double_buffer: true,
            samples: 1,
        })
}

fn requested_context(capture: &Capture) -> (i32, i32, Option<i32>, i32) {
    let Some(device) = capture.device.as_ref() else {
        return (4, 6, Some(2), 0);
    };
    let mut parts = device
        .version
        .split(|character: char| !character.is_ascii_digit());
    let major = parts
        .next()
        .and_then(|value| value.parse::<i32>().ok())
        .unwrap_or(4);
    let minor = parts
        .next()
        .and_then(|value| value.parse::<i32>().ok())
        .unwrap_or(6);
    let profile = if device.profile & 1 != 0 {
        Some(1)
    } else if device.profile & 2 != 0 {
        Some(2)
    } else {
        None
    };
    let gl_flags = device.context_flags & 0x7;
    let wgl_flags = ((gl_flags & 1) << 1) | ((gl_flags & 2) >> 1) | (gl_flags & 4);
    (major.max(2), minor, profile, wgl_flags as i32)
}

fn choose_multisample_pixel_format(
    base: &md::PixelFormat,
    descriptor: &PIXELFORMATDESCRIPTOR,
) -> Result<(i32, PIXELFORMATDESCRIPTOR), GlError> {
    let hwnd = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("STATIC"),
            w!("godray pixel format"),
            WS_POPUP,
            0,
            0,
            1,
            1,
            None,
            None,
            None,
            None,
        )
    }
    .map_err(|error| opengl_error(format!("cannot create pixel format window: {error}")))?;
    let dc = unsafe { GetDC(Some(hwnd)) };
    if dc.is_invalid() {
        let _ = unsafe { DestroyWindow(hwnd) };
        return Err(opengl_error("GetDC failed for pixel format window"));
    }
    let result = (|| -> Result<(i32, PIXELFORMATDESCRIPTOR), GlError> {
        let basic = unsafe { ChoosePixelFormat(dc, descriptor) };
        if basic == 0 {
            return Err(opengl_error(
                "ChoosePixelFormat failed for the multisample probe window",
            ));
        }
        if let Err(error) = unsafe { SetPixelFormat(dc, basic, descriptor) } {
            return Err(opengl_error(format!(
                "SetPixelFormat failed for the multisample probe window: {error}"
            )));
        }
        let module = unsafe { LoadLibraryW(w!("opengl32.dll")) }
            .map_err(|error| opengl_error(format!("LoadLibraryW(opengl32.dll) failed: {error}")))?;
        let legacy = unsafe { wglCreateContext(dc) }
            .map_err(|error| opengl_error(format!("wglCreateContext failed: {error}")))?;
        let outcome = (|| -> Result<(i32, PIXELFORMATDESCRIPTOR), GlError> {
            if let Err(error) = unsafe { wglMakeCurrent(dc, legacy) } {
                return Err(opengl_error(format!("wglMakeCurrent failed: {error}")));
            }
            let get_address =
                unsafe { GetProcAddress(module, windows::core::s!("wglGetProcAddress")) }
                    .ok_or_else(|| opengl_error("wglGetProcAddress is unavailable"))?;
            let get_address: unsafe extern "system" fn(*const i8) -> *const c_void =
                unsafe { std::mem::transmute(get_address) };
            let pointer = unsafe { get_address(c"wglChoosePixelFormatARB".as_ptr()) };
            if pointer.is_null() {
                return Err(opengl_error(
                    "the replay driver does not expose wglChoosePixelFormatARB",
                ));
            }
            let choose: unsafe extern "system" fn(
                HDC,
                *const i32,
                *const f32,
                u32,
                *mut i32,
                *mut u32,
            ) -> i32 = unsafe { std::mem::transmute(pointer) };
            let attributes = [
                0x2001,
                1, // WGL_DRAW_TO_WINDOW_ARB
                0x2010,
                1, // WGL_SUPPORT_OPENGL_ARB
                0x2011,
                i32::from(base.double_buffer), // WGL_DOUBLE_BUFFER_ARB
                0x2013,
                0x202B, // WGL_PIXEL_TYPE_ARB, WGL_TYPE_RGBA_ARB
                0x2014,
                base.color_bits as i32,
                0x201B,
                base.alpha_bits as i32,
                0x2022,
                base.depth_bits as i32,
                0x2023,
                base.stencil_bits as i32,
                0x2041,
                1, // WGL_SAMPLE_BUFFERS_ARB
                0x2042,
                base.samples as i32, // WGL_SAMPLES_ARB
                0,
            ];
            let mut format = 0i32;
            let mut count = 0u32;
            let ok = unsafe {
                choose(
                    dc,
                    attributes.as_ptr(),
                    std::ptr::null(),
                    1,
                    &mut format,
                    &mut count,
                )
            };
            if ok == 0 || count == 0 {
                return Err(opengl_error(format!(
                    "no window pixel format supports {} samples",
                    base.samples
                )));
            }
            let mut chosen = PIXELFORMATDESCRIPTOR::default();
            let length = unsafe {
                DescribePixelFormat(
                    dc,
                    format,
                    size_of::<PIXELFORMATDESCRIPTOR>() as u32,
                    Some(&mut chosen),
                )
            };
            if length == 0 {
                return Err(opengl_error(
                    "DescribePixelFormat failed for the multisample pixel format",
                ));
            }
            Ok((format, chosen))
        })();
        let _ = unsafe { wglMakeCurrent(dc, windows::Win32::Graphics::OpenGL::HGLRC::default()) };
        let _ = unsafe { wglDeleteContext(legacy) };
        outcome
    })();
    unsafe { ReleaseDC(Some(hwnd), dc) };
    let _ = unsafe { DestroyWindow(hwnd) };
    result
}

struct WindowContext {
    hwnd: HWND,
    dc: HDC,
    context: windows::Win32::Graphics::OpenGL::HGLRC,
    module: windows::Win32::Foundation::HMODULE,
}

impl WindowContext {
    fn create(
        width: u32,
        height: u32,
        desired: (i32, i32, Option<i32>, i32),
        pixel_format: md::PixelFormat,
    ) -> Result<Self, GlError> {
        let hwnd = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("STATIC"),
                w!("godray OpenGL replay"),
                WS_POPUP,
                0,
                0,
                width.max(1) as i32,
                height.max(1) as i32,
                None,
                None,
                None,
                None,
            )
        }
        .map_err(|error| opengl_error(format!("cannot create replay window: {error}")))?;
        let dc = unsafe { GetDC(Some(hwnd)) };
        if dc.is_invalid() {
            let _ = unsafe { DestroyWindow(hwnd) };
            return Err(opengl_error("GetDC failed for replay window"));
        }
        let mut flags = PFD_DRAW_TO_WINDOW | PFD_SUPPORT_OPENGL;
        if pixel_format.double_buffer {
            flags |= PFD_DOUBLEBUFFER;
        }
        let base_format = PIXELFORMATDESCRIPTOR {
            nSize: size_of::<PIXELFORMATDESCRIPTOR>() as u16,
            nVersion: 1,
            dwFlags: flags,
            iPixelType: PFD_TYPE_RGBA,
            cColorBits: pixel_format.color_bits as u8,
            cAlphaBits: pixel_format.alpha_bits as u8,
            cDepthBits: pixel_format.depth_bits as u8,
            cStencilBits: pixel_format.stencil_bits as u8,
            iLayerType: PFD_MAIN_PLANE.0 as u8,
            ..unsafe { std::mem::zeroed() }
        };
        let chosen = if pixel_format.samples > 1 {
            choose_multisample_pixel_format(&pixel_format, &base_format)
        } else {
            let index = unsafe { ChoosePixelFormat(dc, &base_format) };
            if index == 0 {
                Err(opengl_error("ChoosePixelFormat failed"))
            } else {
                Ok((index, base_format))
            }
        };
        let (format_index, format) = match chosen {
            Ok(chosen) => chosen,
            Err(error) => {
                unsafe {
                    ReleaseDC(Some(hwnd), dc);
                    let _ = DestroyWindow(hwnd);
                }
                return Err(error);
            }
        };
        if let Err(error) = unsafe { SetPixelFormat(dc, format_index, &format) } {
            unsafe {
                ReleaseDC(Some(hwnd), dc);
                let _ = DestroyWindow(hwnd);
            }
            return Err(opengl_error(format!("SetPixelFormat failed: {error}")));
        }
        let module = unsafe { LoadLibraryW(w!("opengl32.dll")) }
            .map_err(|error| opengl_error(format!("LoadLibraryW(opengl32.dll) failed: {error}")))?;
        let legacy = unsafe { wglCreateContext(dc) }
            .map_err(|error| opengl_error(format!("wglCreateContext failed: {error}")))?;
        if let Err(error) = unsafe { wglMakeCurrent(dc, legacy) } {
            unsafe {
                let _ = wglDeleteContext(legacy);
                ReleaseDC(Some(hwnd), dc);
                let _ = DestroyWindow(hwnd);
            }
            return Err(opengl_error(format!("wglMakeCurrent failed: {error}")));
        }
        let context = create_context(dc, legacy, module, desired).unwrap_or(legacy);
        if context.0 != legacy.0 {
            let _ = unsafe { wglMakeCurrent(dc, context) };
            let _ = unsafe { wglDeleteContext(legacy) };
        }
        Ok(Self {
            hwnd,
            dc,
            context,
            module,
        })
    }

    fn module_ptr(&self) -> *mut c_void {
        self.module.0
    }

    fn make_current(&self) -> Result<(), GlError> {
        unsafe { wglMakeCurrent(self.dc, self.context) }
            .map_err(|error| opengl_error(format!("wglMakeCurrent failed: {error}")))
    }

    fn release_current(&self) {
        unsafe {
            let _ = wglMakeCurrent(self.dc, windows::Win32::Graphics::OpenGL::HGLRC::default());
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct ContextKey {
    width: u32,
    height: u32,
    major: i32,
    minor: i32,
    profile: Option<i32>,
    flags: i32,
    color_bits: u32,
    alpha_bits: u32,
    depth_bits: u32,
    stencil_bits: u32,
    double_buffer: bool,
    samples: u32,
}

impl ContextKey {
    fn of(
        width: u32,
        height: u32,
        desired: (i32, i32, Option<i32>, i32),
        pixel_format: md::PixelFormat,
    ) -> Self {
        Self {
            width,
            height,
            major: desired.0,
            minor: desired.1,
            profile: desired.2,
            flags: desired.3,
            color_bits: pixel_format.color_bits,
            alpha_bits: pixel_format.alpha_bits,
            depth_bits: pixel_format.depth_bits,
            stencil_bits: pixel_format.stencil_bits,
            double_buffer: pixel_format.double_buffer,
            samples: pixel_format.samples,
        }
    }
}

const CONTEXT_POOL_LIMIT: usize = 8;

thread_local! {
    static CONTEXT_POOL: RefCell<HashMap<ContextKey, Vec<WindowContext>>> =
        RefCell::new(HashMap::new());
}

struct ContextLease {
    key: ContextKey,
    context: Option<WindowContext>,
    reused: bool,
}

impl ContextLease {
    fn acquire(
        width: u32,
        height: u32,
        desired: (i32, i32, Option<i32>, i32),
        pixel_format: md::PixelFormat,
    ) -> Result<Self, GlError> {
        let key = ContextKey::of(width, height, desired, pixel_format);
        let pooled = CONTEXT_POOL.with(|pool| pool.borrow_mut().get_mut(&key).and_then(Vec::pop));
        let (context, reused) = match pooled {
            Some(context) => {
                context.make_current()?;
                (context, true)
            }
            None => (
                WindowContext::create(width, height, desired, pixel_format)?,
                false,
            ),
        };
        Ok(Self {
            key,
            context: Some(context),
            reused,
        })
    }

    fn context(&self) -> &WindowContext {
        self.context
            .as_ref()
            .expect("OpenGL replay context lease holds a context")
    }

    fn reused(&self) -> bool {
        self.reused
    }
}

impl Drop for ContextLease {
    fn drop(&mut self) {
        let Some(context) = self.context.take() else {
            return;
        };
        context.release_current();
        CONTEXT_POOL.with(|pool| {
            let mut pool = pool.borrow_mut();
            let entries = pool.entry(self.key).or_default();
            if entries.len() < CONTEXT_POOL_LIMIT {
                entries.push(context);
            }
        });
    }
}

fn reset_replay_context(gl: &Gl) {
    unsafe {
        let mut max_units = 0i32;
        (gl.get_integerv)(md::gl::MAX_TEXTURE_IMAGE_UNITS, &mut max_units);
        let max_units = max_units.max(1) as u32;
        (gl.use_program)(0);
        (gl.bind_vertex_array)(0);
        (gl.bind_framebuffer)(md::gl::FRAMEBUFFER, 0);
        (gl.bind_framebuffer)(md::gl::READ_FRAMEBUFFER, 0);
        (gl.bind_framebuffer)(md::gl::DRAW_FRAMEBUFFER, 0);
        (gl.bind_renderbuffer)(md::gl::RENDERBUFFER, 0);
        for (pname, value) in [
            (md::gl::PACK_ALIGNMENT, 4),
            (md::gl::PACK_ROW_LENGTH, 0),
            (md::gl::PACK_SKIP_ROWS, 0),
            (md::gl::PACK_SKIP_PIXELS, 0),
            (md::gl::PACK_IMAGE_HEIGHT, 0),
            (md::gl::PACK_SKIP_IMAGES, 0),
            (md::gl::PACK_SWAP_BYTES, 0),
            (md::gl::PACK_LSB_FIRST, 0),
            (md::gl::UNPACK_ALIGNMENT, 4),
            (md::gl::UNPACK_ROW_LENGTH, 0),
            (md::gl::UNPACK_SKIP_ROWS, 0),
            (md::gl::UNPACK_SKIP_PIXELS, 0),
            (md::gl::UNPACK_IMAGE_HEIGHT, 0),
            (md::gl::UNPACK_SKIP_IMAGES, 0),
            (md::gl::UNPACK_SWAP_BYTES, 0),
            (md::gl::UNPACK_LSB_FIRST, 0),
        ] {
            (gl.pixel_store_i)(pname, value);
        }
        for target in [
            md::gl::ARRAY_BUFFER,
            md::gl::PIXEL_PACK_BUFFER,
            md::gl::PIXEL_UNPACK_BUFFER,
            md::gl::UNIFORM_BUFFER,
            md::gl::COPY_READ_BUFFER,
            md::gl::COPY_WRITE_BUFFER,
            md::gl::DRAW_INDIRECT_BUFFER,
            md::gl::SHADER_STORAGE_BUFFER,
            md::gl::DISPATCH_INDIRECT_BUFFER,
            md::gl::QUERY_BUFFER,
            md::gl::ATOMIC_COUNTER_BUFFER,
            md::gl::TRANSFORM_FEEDBACK_BUFFER,
            md::gl::PARAMETER_BUFFER,
        ] {
            (gl.bind_buffer)(target, 0);
        }
        for unit in 0..max_units {
            (gl.active_texture)(md::gl::TEXTURE0 + unit);
            for target in [
                md::gl::TEXTURE_1D,
                md::gl::TEXTURE_2D,
                md::gl::TEXTURE_3D,
                md::gl::TEXTURE_RECTANGLE,
                md::gl::TEXTURE_CUBE_MAP,
                md::gl::TEXTURE_1D_ARRAY,
                md::gl::TEXTURE_2D_ARRAY,
                md::gl::TEXTURE_CUBE_MAP_ARRAY,
                md::gl::TEXTURE_2D_MULTISAMPLE,
                md::gl::TEXTURE_2D_MULTISAMPLE_ARRAY,
                md::gl::TEXTURE_BUFFER,
            ] {
                (gl.bind_texture)(target, 0);
            }
            (gl.bind_sampler)(unit, 0);
            (gl.bind_image_texture)(unit, 0, 0, 0, 0, md::gl::READ_WRITE, 0);
        }
        (gl.active_texture)(md::gl::TEXTURE0);
        (gl.disable)(md::gl::SCISSOR_TEST);
        (gl.color_mask)(1, 1, 1, 1);
        (gl.depth_mask)(1);
        (gl.stencil_mask_separate)(md::gl::FRONT_AND_BACK, u32::MAX);
        (gl.clear_color)(0.0, 0.0, 0.0, 0.0);
        (gl.clear_depth)(1.0);
        (gl.clear_stencil)(0);
        (gl.clear)(
            md::gl::COLOR_BUFFER_BIT | md::gl::DEPTH_BUFFER_BIT | md::gl::STENCIL_BUFFER_BIT,
        );
    }
}

impl Drop for WindowContext {
    fn drop(&mut self) {
        unsafe {
            let _ = wglMakeCurrent(self.dc, windows::Win32::Graphics::OpenGL::HGLRC::default());
            let _ = wglDeleteContext(self.context);
            ReleaseDC(Some(self.hwnd), self.dc);
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

fn create_context(
    dc: HDC,
    _legacy: windows::Win32::Graphics::OpenGL::HGLRC,
    module: windows::Win32::Foundation::HMODULE,
    desired: (i32, i32, Option<i32>, i32),
) -> Option<windows::Win32::Graphics::OpenGL::HGLRC> {
    let wgl_get = unsafe { GetProcAddress(module, windows::core::s!("wglGetProcAddress")) }?;
    let wgl_get: unsafe extern "system" fn(*const i8) -> *const c_void =
        unsafe { std::mem::transmute(wgl_get) };
    let pointer = unsafe { wgl_get(c"wglCreateContextAttribsARB".as_ptr()) };
    if pointer.is_null() {
        return None;
    }
    let create: unsafe extern "system" fn(
        HDC,
        windows::Win32::Graphics::OpenGL::HGLRC,
        *const i32,
    ) -> windows::Win32::Graphics::OpenGL::HGLRC = unsafe { std::mem::transmute(pointer) };
    const WGL_CONTEXT_MAJOR_VERSION_ARB: i32 = 0x2091;
    const WGL_CONTEXT_MINOR_VERSION_ARB: i32 = 0x2092;
    const WGL_CONTEXT_FLAGS_ARB: i32 = 0x2094;
    const WGL_CONTEXT_PROFILE_MASK_ARB: i32 = 0x9126;
    let mut attempts: Vec<(i32, i32, Option<i32>, i32)> = vec![desired];
    if desired.2.is_some() || desired.3 != 0 {
        attempts.push((desired.0, desired.1, None, desired.3));
        attempts.push((desired.0, desired.1, desired.2, 0));
    }
    attempts.extend([
        (4, 6, Some(2), 0),
        (4, 6, None, 0),
        (3, 3, Some(2), 0),
        (3, 3, Some(1), 0),
    ]);
    for (major, minor, profile, flags) in attempts {
        let mut attributes = vec![
            WGL_CONTEXT_MAJOR_VERSION_ARB,
            major,
            WGL_CONTEXT_MINOR_VERSION_ARB,
            minor,
        ];
        if let Some(profile) = profile {
            attributes.push(WGL_CONTEXT_PROFILE_MASK_ARB);
            attributes.push(profile);
        }
        if flags != 0 {
            attributes.push(WGL_CONTEXT_FLAGS_ARB);
            attributes.push(flags);
        }
        attributes.push(0);
        let context = unsafe {
            create(
                dc,
                windows::Win32::Graphics::OpenGL::HGLRC::default(),
                attributes.as_ptr(),
            )
        };
        if !context.0.is_null() {
            return Some(context);
        }
    }
    None
}

struct Engine<'a> {
    capture: &'a Capture,
    frame: u32,
    gl: Gl,
    default_framebuffer: ObjectId,
    present_image: Option<ObjectId>,
    tex: BTreeMap<ObjectId, u32>,
    buf: BTreeMap<ObjectId, u32>,
    renderbuffer: BTreeMap<ObjectId, u32>,
    shader: BTreeMap<ObjectId, u32>,
    program: BTreeMap<ObjectId, u32>,
    uniform_locations: BTreeMap<(ObjectId, i32), i32>,
    uniform_block_indices: BTreeMap<(ObjectId, u32), u32>,
    vao: BTreeMap<ObjectId, u32>,
    framebuffer: BTreeMap<ObjectId, u32>,
    sampler: BTreeMap<ObjectId, u32>,
    query: BTreeMap<ObjectId, u32>,
    sync: BTreeMap<ObjectId, usize>,
    max_texture_units: u32,
    client_data: Vec<Vec<u8>>,
    warnings: Vec<String>,
    current_event: u32,
    state_override: godray_model::StateOverride,
}

impl Drop for Engine<'_> {
    fn drop(&mut self) {
        let gl = self.gl;
        unsafe {
            Self::delete_names(self.tex.values().copied(), |count, names| {
                (gl.delete_textures)(count, names)
            });
            Self::delete_names(self.buf.values().copied(), |count, names| {
                (gl.delete_buffers)(count, names)
            });
            Self::delete_names(self.renderbuffer.values().copied(), |count, names| {
                (gl.delete_renderbuffers)(count, names)
            });
            Self::delete_names(self.framebuffer.values().copied(), |count, names| {
                (gl.delete_framebuffers)(count, names)
            });
            Self::delete_names(self.vao.values().copied(), |count, names| {
                (gl.delete_vertex_arrays)(count, names)
            });
            Self::delete_names(self.sampler.values().copied(), |count, names| {
                (gl.delete_samplers)(count, names)
            });
            Self::delete_names(self.query.values().copied(), |count, names| {
                (gl.delete_queries)(count, names)
            });
            for &program in self.program.values() {
                (gl.delete_program)(program);
            }
            for &shader in self.shader.values() {
                (gl.delete_shader)(shader);
            }
            for &sync in self.sync.values() {
                (gl.delete_sync)(sync as *mut c_void);
            }
        }
    }
}

impl<'a> Engine<'a> {
    fn new(
        capture: &'a Capture,
        frame: u32,
        gl: Gl,
        present_size: (u32, u32),
    ) -> Result<Self, GlError> {
        let default_framebuffer = capture
            .resources
            .values()
            .find(|entry| {
                matches!(
                    entry.resource.kind,
                    md::ResourceKind::Framebuffer(md::FramebufferDesc { default: true })
                )
            })
            .map_or_else(|| ObjectId::from_raw(1), |entry| entry.id);
        let present_image = capture.presented_image(frame);
        let mut max_units = 0i32;
        unsafe { (gl.get_integerv)(md::gl::MAX_TEXTURE_IMAGE_UNITS, &mut max_units) };
        let mut engine = Self {
            capture,
            frame,
            gl,
            default_framebuffer,
            present_image,
            tex: BTreeMap::new(),
            buf: BTreeMap::new(),
            renderbuffer: BTreeMap::new(),
            shader: BTreeMap::new(),
            program: BTreeMap::new(),
            uniform_locations: BTreeMap::new(),
            uniform_block_indices: BTreeMap::new(),
            vao: BTreeMap::new(),
            framebuffer: BTreeMap::new(),
            sampler: BTreeMap::new(),
            query: BTreeMap::new(),
            sync: BTreeMap::new(),
            max_texture_units: max_units.max(16) as u32,
            client_data: Vec::new(),
            warnings: Vec::new(),
            current_event: 0,
            state_override: godray_model::StateOverride::default(),
        };
        engine.create_resources(present_size)?;
        engine.upload_present_start()?;
        Ok(engine)
    }

    fn upload_present_start(&self) -> Result<(), GlError> {
        let Some(present_image) = self.present_image else {
            return Ok(());
        };
        let Some(content) = self
            .capture
            .content(self.frame, present_image, ContentStage::Start)
        else {
            return Ok(());
        };
        let Some(present) = self
            .capture
            .frames
            .get(&self.frame)
            .and_then(|entry| entry.present)
        else {
            return Ok(());
        };
        let width = present.width as i32;
        let height = present.height as i32;
        if width <= 0 || height <= 0 || content.len() != width as usize * height as usize * 4 {
            return Ok(());
        }
        let gl = &self.gl;
        let mut texture = 0u32;
        let mut framebuffer = 0u32;
        unsafe {
            (gl.gen_textures)(1, &mut texture);
            (gl.active_texture)(md::gl::TEXTURE0);
            (gl.bind_texture)(md::gl::TEXTURE_2D, texture);
            (gl.tex_parameter_i)(
                md::gl::TEXTURE_2D,
                md::gl::TEXTURE_MIN_FILTER,
                md::gl::NEAREST as i32,
            );
            (gl.tex_parameter_i)(
                md::gl::TEXTURE_2D,
                md::gl::TEXTURE_MAG_FILTER,
                md::gl::NEAREST as i32,
            );
            for pname in [
                md::gl::UNPACK_ALIGNMENT,
                md::gl::UNPACK_ROW_LENGTH,
                md::gl::UNPACK_SKIP_ROWS,
                md::gl::UNPACK_SKIP_PIXELS,
                md::gl::UNPACK_IMAGE_HEIGHT,
                md::gl::UNPACK_SKIP_IMAGES,
                md::gl::UNPACK_SWAP_BYTES,
                md::gl::UNPACK_LSB_FIRST,
            ] {
                let value = if pname == md::gl::UNPACK_ALIGNMENT {
                    1
                } else {
                    0
                };
                (gl.pixel_store_i)(pname, value);
            }
            (gl.bind_buffer)(md::gl::PIXEL_UNPACK_BUFFER, 0);
            (gl.tex_storage_2d)(md::gl::TEXTURE_2D, 1, md::gl::RGBA8, width, height);
            (gl.tex_sub_image_2d)(
                md::gl::TEXTURE_2D,
                0,
                0,
                0,
                width,
                height,
                md::gl::RGBA,
                md::gl::UNSIGNED_BYTE,
                content.as_ptr().cast(),
            );
            (gl.gen_framebuffers)(1, &mut framebuffer);
            (gl.bind_framebuffer)(md::gl::READ_FRAMEBUFFER, framebuffer);
            (gl.framebuffer_texture_2d)(
                md::gl::READ_FRAMEBUFFER,
                md::gl::COLOR_ATTACHMENT0,
                md::gl::TEXTURE_2D,
                texture,
                0,
            );
            (gl.read_buffer)(md::gl::COLOR_ATTACHMENT0);
            (gl.bind_framebuffer)(md::gl::DRAW_FRAMEBUFFER, 0);
            let back = md::gl::BACK;
            (gl.draw_buffers)(1, &back);
            (gl.disable)(md::gl::SCISSOR_TEST);
            (gl.disable)(md::gl::FRAMEBUFFER_SRGB);
            (gl.color_mask)(1, 1, 1, 1);
            (gl.blit_framebuffer)(
                0,
                0,
                width,
                height,
                0,
                height,
                width,
                0,
                md::gl::COLOR_BUFFER_BIT,
                md::gl::NEAREST,
            );
            (gl.bind_framebuffer)(md::gl::READ_FRAMEBUFFER, 0);
            (gl.bind_framebuffer)(md::gl::DRAW_FRAMEBUFFER, 0);
            (gl.bind_framebuffer)(md::gl::FRAMEBUFFER, 0);
            (gl.bind_texture)(md::gl::TEXTURE_2D, 0);
            (gl.delete_framebuffers)(1, &framebuffer);
            (gl.delete_textures)(1, &texture);
            (gl.pixel_store_i)(md::gl::UNPACK_ALIGNMENT, 4);
            (gl.pixel_store_i)(md::gl::UNPACK_ROW_LENGTH, 0);
            (gl.pixel_store_i)(md::gl::UNPACK_SKIP_ROWS, 0);
            (gl.pixel_store_i)(md::gl::UNPACK_SKIP_PIXELS, 0);
            (gl.pixel_store_i)(md::gl::UNPACK_IMAGE_HEIGHT, 0);
            (gl.pixel_store_i)(md::gl::UNPACK_SKIP_IMAGES, 0);
            (gl.pixel_store_i)(md::gl::UNPACK_SWAP_BYTES, 0);
            (gl.pixel_store_i)(md::gl::UNPACK_LSB_FIRST, 0);
        }
        Ok(())
    }

    fn texture_name(&self, id: ObjectId) -> u32 {
        self.tex.get(&id).copied().unwrap_or(0)
    }

    fn delete_names(names: impl IntoIterator<Item = u32>, delete: impl Fn(i32, *const u32)) {
        let names: Vec<u32> = names.into_iter().filter(|name| *name != 0).collect();
        if !names.is_empty() {
            delete(names.len() as i32, names.as_ptr());
        }
    }

    fn buffer_name(&self, id: ObjectId) -> u32 {
        self.buf.get(&id).copied().unwrap_or(0)
    }

    fn shader_name(&self, id: ObjectId) -> u32 {
        self.shader.get(&id).copied().unwrap_or(0)
    }

    fn program_name(&self, id: ObjectId) -> u32 {
        self.program.get(&id).copied().unwrap_or(0)
    }

    fn vao_name(&self, id: ObjectId) -> u32 {
        if id.is_none() {
            0
        } else {
            self.vao.get(&id).copied().unwrap_or(0)
        }
    }

    fn framebuffer_name(&self, id: ObjectId) -> u32 {
        if id == self.default_framebuffer || id.is_none() {
            0
        } else {
            self.framebuffer.get(&id).copied().unwrap_or(0)
        }
    }

    fn sampler_name(&self, id: ObjectId) -> u32 {
        self.sampler.get(&id).copied().unwrap_or(0)
    }

    fn query_name(&self, id: ObjectId) -> u32 {
        self.query.get(&id).copied().unwrap_or(0)
    }

    fn renderbuffer_name(&self, id: ObjectId) -> u32 {
        self.renderbuffer.get(&id).copied().unwrap_or(0)
    }

    fn texture_desc(&self, id: ObjectId) -> Option<md::TextureDesc> {
        match &self.capture.resources.get(&id)?.resource.kind {
            md::ResourceKind::Texture(desc) => Some(*desc),
            _ => None,
        }
    }

    fn create_resources(&mut self, present_size: (u32, u32)) -> Result<(), GlError> {
        let _ = present_size;
        let resource_ids: Vec<ObjectId> = self.capture.resources.keys().copied().collect();
        for &id in &resource_ids {
            let resource = &self.capture.resources[&id].resource;
            match &resource.kind {
                md::ResourceKind::Texture(desc) => {
                    if Some(id) == self.present_image {
                        continue;
                    }
                    if desc.internal_format == 0 || desc.width == 0 {
                        continue;
                    }
                    let mut name = 0u32;
                    unsafe { (self.gl.gen_textures)(1, &mut name) };
                    self.tex.insert(id, name);
                    let content = self.capture.content(self.frame, id, ContentStage::Start);
                    self.allocate_texture(desc, name, content)?;
                }
                md::ResourceKind::Buffer(desc) => {
                    let content = self.capture.content(self.frame, id, ContentStage::Start);
                    let size = desc.size.max(content.map_or(0, |data| data.len() as u64));
                    if size == 0 {
                        continue;
                    }
                    let mut name = 0u32;
                    unsafe { (self.gl.gen_buffers)(1, &mut name) };
                    self.buf.insert(id, name);
                    let usage = if desc.usage == 0 { 0x88E8 } else { desc.usage };
                    unsafe {
                        (self.gl.bind_buffer)(md::gl::ARRAY_BUFFER, name);
                        if let Some(data) = content {
                            (self.gl.buffer_data)(
                                md::gl::ARRAY_BUFFER,
                                size as isize,
                                data.as_ptr().cast(),
                                usage,
                            );
                        } else {
                            (self.gl.buffer_data)(
                                md::gl::ARRAY_BUFFER,
                                size as isize,
                                std::ptr::null(),
                                usage,
                            );
                        }
                        (self.gl.bind_buffer)(md::gl::ARRAY_BUFFER, 0);
                    }
                }
                md::ResourceKind::Renderbuffer(desc) => {
                    let mut name = 0u32;
                    unsafe { (self.gl.gen_renderbuffers)(1, &mut name) };
                    self.renderbuffer.insert(id, name);
                    if desc.internal_format != 0 && desc.width > 0 && desc.height > 0 {
                        unsafe {
                            (self.gl.bind_renderbuffer)(md::gl::RENDERBUFFER, name);
                            if desc.samples > 1 {
                                (self.gl.renderbuffer_storage_multisample)(
                                    md::gl::RENDERBUFFER,
                                    desc.samples as i32,
                                    desc.internal_format,
                                    desc.width as i32,
                                    desc.height as i32,
                                );
                            } else {
                                (self.gl.renderbuffer_storage)(
                                    md::gl::RENDERBUFFER,
                                    desc.internal_format,
                                    desc.width as i32,
                                    desc.height as i32,
                                );
                            }
                            (self.gl.bind_renderbuffer)(md::gl::RENDERBUFFER, 0);
                        }
                    }
                }
                md::ResourceKind::Shader(desc) => {
                    let name = unsafe { (self.gl.create_shader)(shader_stage_gl(desc.stage)) };
                    self.shader.insert(id, name);
                }
                md::ResourceKind::Program => {
                    let name = unsafe { (self.gl.create_program)() };
                    self.program.insert(id, name);
                }
                md::ResourceKind::VertexArray => {
                    let mut name = 0u32;
                    unsafe { (self.gl.gen_vertex_arrays)(1, &mut name) };
                    self.vao.insert(id, name);
                }
                md::ResourceKind::Framebuffer(desc) => {
                    if desc.default || id == self.default_framebuffer {
                        self.framebuffer.insert(id, 0);
                    } else {
                        let mut name = 0u32;
                        unsafe { (self.gl.gen_framebuffers)(1, &mut name) };
                        self.framebuffer.insert(id, name);
                    }
                }
                md::ResourceKind::Sampler(desc) => {
                    let mut name = 0u32;
                    unsafe {
                        (self.gl.gen_samplers)(1, &mut name);
                        if md::names::filter_name(desc.min_filter).is_some() {
                            (self.gl.sampler_parameter_i)(
                                name,
                                md::gl::TEXTURE_MIN_FILTER,
                                desc.min_filter as i32,
                            );
                        }
                        if md::names::filter_name(desc.mag_filter).is_some() {
                            (self.gl.sampler_parameter_i)(
                                name,
                                md::gl::TEXTURE_MAG_FILTER,
                                desc.mag_filter as i32,
                            );
                        }
                        if md::names::wrap_name(desc.wrap_s).is_some() {
                            (self.gl.sampler_parameter_i)(
                                name,
                                md::gl::TEXTURE_WRAP_S,
                                desc.wrap_s as i32,
                            );
                        }
                        if md::names::wrap_name(desc.wrap_t).is_some() {
                            (self.gl.sampler_parameter_i)(
                                name,
                                md::gl::TEXTURE_WRAP_T,
                                desc.wrap_t as i32,
                            );
                        }
                        if md::names::wrap_name(desc.wrap_r).is_some() {
                            (self.gl.sampler_parameter_i)(
                                name,
                                md::gl::TEXTURE_WRAP_R,
                                desc.wrap_r as i32,
                            );
                        }
                        if desc.compare_mode != 0 {
                            (self.gl.sampler_parameter_i)(
                                name,
                                md::gl::TEXTURE_COMPARE_MODE,
                                desc.compare_mode as i32,
                            );
                            if md::names::compare_name(desc.compare_func).is_some() {
                                (self.gl.sampler_parameter_i)(
                                    name,
                                    md::gl::TEXTURE_COMPARE_FUNC,
                                    desc.compare_func as i32,
                                );
                            }
                        }
                    }
                    self.sampler.insert(id, name);
                }
                md::ResourceKind::Query(_) => {
                    let mut name = 0u32;
                    unsafe { (self.gl.gen_queries)(1, &mut name) };
                    self.query.insert(id, name);
                }
                md::ResourceKind::Sync => {}
            }
        }
        self.create_shaders()?;
        self.create_programs()?;
        Ok(())
    }

    fn allocate_texture(
        &self,
        desc: &md::TextureDesc,
        name: u32,
        content: Option<&[u8]>,
    ) -> Result<(), GlError> {
        let target = texture_target_gl(desc.target);
        let internal_format = md::names::storage_internal_format(desc.internal_format);
        let levels = desc.mip_levels.max(1);
        let extent = desc.base_extent();
        let gl = &self.gl;
        unsafe {
            (gl.bind_texture)(target, name);
        }
        reset_unpack(gl);
        unsafe {
            match desc.target {
                md::TextureTarget::Texture1D => {
                    (gl.tex_storage_1d)(target, levels as i32, internal_format, extent[0] as i32);
                }
                md::TextureTarget::Texture2D
                | md::TextureTarget::TextureRectangle
                | md::TextureTarget::TextureCubeMap => {
                    (gl.tex_storage_2d)(
                        target,
                        levels as i32,
                        internal_format,
                        extent[0] as i32,
                        extent[1] as i32,
                    );
                }
                md::TextureTarget::Texture3D => {
                    (gl.tex_storage_3d)(
                        target,
                        levels as i32,
                        internal_format,
                        extent[0] as i32,
                        extent[1] as i32,
                        extent[2] as i32,
                    );
                }
                md::TextureTarget::Texture1DArray
                | md::TextureTarget::Texture2DArray
                | md::TextureTarget::TextureCubeMapArray => {
                    (gl.tex_storage_3d)(
                        target,
                        levels as i32,
                        internal_format,
                        extent[0] as i32,
                        extent[1] as i32,
                        desc.layers().max(1) as i32,
                    );
                }
                md::TextureTarget::Texture2DMultisample => {
                    (gl.tex_storage_2d_multisample)(
                        target,
                        desc.samples.max(1) as i32,
                        internal_format,
                        extent[0] as i32,
                        extent[1] as i32,
                        1,
                    );
                }
                md::TextureTarget::Texture2DMultisampleArray => {
                    (gl.tex_storage_3d_multisample)(
                        target,
                        desc.samples.max(1) as i32,
                        internal_format,
                        extent[0] as i32,
                        extent[1] as i32,
                        desc.layers().max(1) as i32,
                        1,
                    );
                }
                md::TextureTarget::TextureBuffer => {}
            }
        }
        if let Some(data) = content
            && desc.samples <= 1
            && desc.target != md::TextureTarget::TextureBuffer
        {
            self.upload_texture_content(desc, data)?;
        }
        unsafe {
            (gl.pixel_store_i)(md::gl::UNPACK_ALIGNMENT, 4);
            (gl.bind_texture)(target, 0);
        }
        Ok(())
    }

    fn upload_texture_content(
        &self,
        desc: &md::TextureDesc,
        content: &[u8],
    ) -> Result<(), GlError> {
        let gl = &self.gl;
        let layout = texture_layout(desc).map_err(opengl_error)?;
        let info = md::names::format_info(desc.internal_format).ok_or_else(|| {
            opengl_error(format!(
                "internal format {:#x} has no mapping",
                desc.internal_format
            ))
        })?;
        let target = texture_target_gl(desc.target);
        for slice in &layout {
            let start = slice.offset as usize;
            let end = start + slice.size as usize;
            let Some(bytes) = content.get(start..end) else {
                return Err(opengl_error("captured texture content is truncated"));
            };
            let plane = info
                .planes
                .iter()
                .find(|plane| plane.aspect == slice.aspect)
                .copied()
                .unwrap_or(info.planes[0]);
            let format = if info.planes.len() > 1 {
                plane.format
            } else {
                info.format
            };
            let kind = if info.planes.len() > 1 {
                plane.kind
            } else {
                info.kind
            };
            let mip = slice.mip as i32;
            let width = slice.extent[0].max(1) as i32;
            let height = slice.extent[1].max(1) as i32;
            let depth = slice.extent[2].max(1) as i32;
            unsafe {
                match desc.target {
                    md::TextureTarget::Texture1D => {
                        (gl.tex_sub_image_1d)(
                            target,
                            mip,
                            0,
                            width,
                            format,
                            kind,
                            bytes.as_ptr().cast(),
                        );
                    }
                    md::TextureTarget::Texture2D | md::TextureTarget::TextureRectangle => {
                        (gl.tex_sub_image_2d)(
                            target,
                            mip,
                            0,
                            0,
                            width,
                            height,
                            format,
                            kind,
                            bytes.as_ptr().cast(),
                        );
                    }
                    md::TextureTarget::TextureCubeMap => {
                        let face = md::gl::TEXTURE_CUBE_MAP_POSITIVE_X + slice.layer;
                        (gl.tex_sub_image_2d)(
                            face,
                            mip,
                            0,
                            0,
                            width,
                            height,
                            format,
                            kind,
                            bytes.as_ptr().cast(),
                        );
                    }
                    md::TextureTarget::Texture3D => {
                        if info.compressed {
                            (gl.compressed_tex_sub_image_3d)(
                                target,
                                mip,
                                0,
                                0,
                                0,
                                width,
                                height,
                                depth,
                                desc.internal_format,
                                slice.size as i32,
                                bytes.as_ptr().cast(),
                            );
                        } else {
                            (gl.tex_sub_image_3d)(
                                target,
                                mip,
                                0,
                                0,
                                0,
                                width,
                                height,
                                depth,
                                format,
                                kind,
                                bytes.as_ptr().cast(),
                            );
                        }
                    }
                    md::TextureTarget::Texture1DArray => {
                        (gl.tex_sub_image_2d)(
                            target,
                            mip,
                            0,
                            slice.layer as i32,
                            width,
                            1,
                            format,
                            kind,
                            bytes.as_ptr().cast(),
                        );
                    }
                    md::TextureTarget::Texture2DArray => {
                        if info.compressed {
                            (gl.compressed_tex_sub_image_3d)(
                                target,
                                mip,
                                0,
                                0,
                                slice.layer as i32,
                                width,
                                height,
                                1,
                                desc.internal_format,
                                slice.size as i32,
                                bytes.as_ptr().cast(),
                            );
                        } else {
                            (gl.tex_sub_image_3d)(
                                target,
                                mip,
                                0,
                                0,
                                slice.layer as i32,
                                width,
                                height,
                                1,
                                format,
                                kind,
                                bytes.as_ptr().cast(),
                            );
                        }
                    }
                    md::TextureTarget::TextureCubeMapArray => {
                        let layer = slice.layer as i32;
                        if info.compressed {
                            (gl.compressed_tex_sub_image_3d)(
                                target,
                                mip,
                                0,
                                0,
                                layer,
                                width,
                                height,
                                1,
                                desc.internal_format,
                                slice.size as i32,
                                bytes.as_ptr().cast(),
                            );
                        } else {
                            (gl.tex_sub_image_3d)(
                                target,
                                mip,
                                0,
                                0,
                                layer,
                                width,
                                height,
                                1,
                                format,
                                kind,
                                bytes.as_ptr().cast(),
                            );
                        }
                    }
                    _ => {}
                }
                if info.compressed
                    && matches!(
                        desc.target,
                        md::TextureTarget::Texture2D
                            | md::TextureTarget::TextureRectangle
                            | md::TextureTarget::TextureCubeMap
                    )
                {
                    let face_target = match desc.target {
                        md::TextureTarget::TextureCubeMap => {
                            md::gl::TEXTURE_CUBE_MAP_POSITIVE_X + slice.layer
                        }
                        _ => target,
                    };
                    (gl.compressed_tex_sub_image_2d)(
                        face_target,
                        mip,
                        0,
                        0,
                        width,
                        height,
                        desc.internal_format,
                        slice.size as i32,
                        bytes.as_ptr().cast(),
                    );
                }
            }
        }
        Ok(())
    }

    fn create_shaders(&mut self) -> Result<(), GlError> {
        let records: Vec<(ObjectId, ShaderRecord)> = self
            .capture
            .shaders
            .iter()
            .map(|(id, shader)| (*id, shader.clone()))
            .collect();
        for (id, shader) in records {
            let Some(&name) = self.shader.get(&id) else {
                continue;
            };
            let source = String::from_utf8_lossy(&shader.source).into_owned();
            let length = source.len() as i32;
            let pointer = source.as_ptr().cast::<i8>();
            unsafe {
                (self.gl.shader_source)(name, 1, &pointer, &length);
                (self.gl.compile_shader)(name);
            }
            let mut status = 0i32;
            unsafe {
                (self.gl.get_shaderiv)(name, md::gl::COMPILE_STATUS, &mut status);
            }
            if status == 0 {
                let log = self.shader_log(name);
                return Err(opengl_error(format!(
                    "shader {} ({}) failed to compile: {log}",
                    id.raw(),
                    shader.stage.name()
                )));
            }
        }
        Ok(())
    }

    fn shader_log(&self, shader: u32) -> String {
        self.object_log(shader, false)
    }

    fn program_log(&self, program: u32) -> String {
        self.object_log(program, true)
    }

    fn object_log(&self, name: u32, program: bool) -> String {
        let mut length = 0i32;
        unsafe {
            if program {
                (self.gl.get_programiv)(name, md::gl::INFO_LOG_LENGTH, &mut length);
            } else {
                (self.gl.get_shaderiv)(name, md::gl::INFO_LOG_LENGTH, &mut length);
            }
        }
        if length <= 1 {
            return String::new();
        }
        let mut buffer = vec![0i8; (length + 1) as usize];
        let mut written = 0i32;
        unsafe {
            if program {
                (self.gl.get_program_info_log)(name, length, &mut written, buffer.as_mut_ptr());
            } else {
                (self.gl.get_shader_info_log)(name, length, &mut written, buffer.as_mut_ptr());
            }
        }
        let length = written.clamp(0, length) as usize;
        String::from_utf8_lossy(unsafe {
            std::slice::from_raw_parts(buffer.as_ptr().cast::<u8>(), length)
        })
        .into_owned()
    }

    fn create_programs(&mut self) -> Result<(), GlError> {
        let programs: Vec<(ObjectId, md::ProgramInfo)> = self
            .capture
            .programs
            .iter()
            .map(|(id, info)| (*id, info.clone()))
            .collect();
        for (id, info) in programs {
            let Some(&name) = self.program.get(&id) else {
                continue;
            };
            let gl = self.gl;
            if !info.binary.is_empty() {
                unsafe {
                    (gl.program_binary)(
                        name,
                        info.binary_format,
                        info.binary.as_ptr().cast(),
                        info.binary.len() as i32,
                    );
                }
                let mut status = 0i32;
                unsafe {
                    (gl.get_programiv)(name, md::gl::LINK_STATUS, &mut status);
                }
                if status == 0 {
                    let log = self.program_log(name);
                    return Err(opengl_error(format!(
                        "program {} binary failed to load: {log}",
                        id.raw()
                    )));
                }
                self.map_program_interface(id, &info, name);
                continue;
            }
            for shader_id in &info.shaders {
                let shader_name = self.shader_name(*shader_id);
                if shader_name != 0 {
                    unsafe { (self.gl.attach_shader)(name, shader_name) };
                }
            }
            for attribute in &info.attributes {
                if attribute.location < 0 {
                    continue;
                }
                if let Ok(text) = CString::new(attribute.name.as_str()) {
                    unsafe {
                        (self.gl.bind_attrib_location)(
                            name,
                            attribute.location as u32,
                            text.as_ptr(),
                        );
                    }
                }
            }
            for (attribute_name, location) in &info.attribute_bindings {
                if let Ok(text) = CString::new(attribute_name.as_str()) {
                    unsafe {
                        (self.gl.bind_attrib_location)(name, *location, text.as_ptr());
                    }
                }
            }
            if !info.transform_feedback_varyings.is_empty() {
                let texts: Vec<CString> = info
                    .transform_feedback_varyings
                    .iter()
                    .filter_map(|name| CString::new(name.as_str()).ok())
                    .collect();
                let pointers: Vec<*const i8> = texts.iter().map(|text| text.as_ptr()).collect();
                let mode = if info.transform_feedback_mode == 0 {
                    0x8C8C
                } else {
                    info.transform_feedback_mode
                };
                unsafe {
                    (self.gl.transform_feedback_varyings)(
                        name,
                        pointers.len() as i32,
                        pointers.as_ptr(),
                        mode,
                    );
                }
            }
            unsafe { (self.gl.link_program)(name) };
            let mut status = 0i32;
            unsafe {
                (self.gl.get_programiv)(name, md::gl::LINK_STATUS, &mut status);
            }
            if status == 0 {
                let log = self.program_log(name);
                return Err(opengl_error(format!(
                    "program {} failed to link: {log}",
                    id.raw()
                )));
            }
            self.map_program_interface(id, &info, name);
        }
        Ok(())
    }

    fn map_program_interface(&mut self, id: ObjectId, info: &md::ProgramInfo, name: u32) {
        let gl = self.gl;
        for uniform in &info.uniforms {
            let Ok(text) = CString::new(uniform.name.as_str()) else {
                continue;
            };
            let actual = unsafe { (gl.get_uniform_location)(name, text.as_ptr()) };
            if actual < 0 {
                continue;
            }
            for offset in 0..uniform.size.max(1) {
                if actual != uniform.location {
                    self.uniform_locations
                        .insert((id, uniform.location + offset), actual + offset);
                }
            }
        }
        for (index, block) in info.uniform_blocks.iter().enumerate() {
            let Ok(text) = CString::new(block.name.as_str()) else {
                continue;
            };
            let actual = unsafe { (gl.get_uniform_block_index)(name, text.as_ptr()) };
            if actual != u32::MAX && actual != index as u32 {
                self.uniform_block_indices
                    .insert((id, index as u32), actual);
            }
        }
    }

    fn bind_client_arrays(&mut self, arrays: &[md::ClientArray]) {
        if arrays.is_empty() {
            return;
        }
        let gl = self.gl;
        self.client_data = arrays.iter().map(|array| array.data.clone()).collect();
        for (index, array) in arrays.iter().enumerate() {
            let data = self.client_data[index].as_ptr().cast::<c_void>();
            if data.is_null() {
                continue;
            }
            unsafe {
                (gl.bind_buffer)(md::gl::ARRAY_BUFFER, 0);
                if array.integer {
                    (gl.vertex_attrib_i_pointer)(
                        array.index,
                        array.size,
                        array.kind,
                        array.stride,
                        data,
                    );
                } else {
                    (gl.vertex_attrib_pointer)(
                        array.index,
                        array.size,
                        array.kind,
                        u8::from(array.normalized),
                        array.stride,
                        data,
                    );
                }
            }
        }
    }

    fn apply_content_edit(&mut self, resource: ObjectId, data: &[u8]) -> Result<(), GlError> {
        let entry = self
            .capture
            .resources
            .get(&resource)
            .ok_or_else(|| opengl_error("content edit targets a missing resource"))?;
        match &entry.resource.kind {
            md::ResourceKind::Buffer(desc) => {
                if data.len() as u64 != desc.size {
                    return Err(opengl_error("buffer edit size does not match the resource"));
                }
                let name = self.buffer_name(resource);
                if name == 0 {
                    return Err(opengl_error("buffer edit targets an uncaptured buffer"));
                }
                let gl = &self.gl;
                unsafe {
                    (gl.bind_buffer)(md::gl::ARRAY_BUFFER, name);
                    (gl.buffer_sub_data)(
                        md::gl::ARRAY_BUFFER,
                        0,
                        data.len() as isize,
                        data.as_ptr().cast(),
                    );
                    (gl.bind_buffer)(md::gl::ARRAY_BUFFER, 0);
                }
                Ok(())
            }
            md::ResourceKind::Texture(desc) => {
                if desc.samples > 1 || desc.pixel_format.is_none() {
                    return Err(opengl_error(
                        "texture edit target has no editable content layout",
                    ));
                }
                let name = self.texture_name(resource);
                if name == 0 {
                    return Err(opengl_error("texture edit targets an uncaptured texture"));
                }
                let target = texture_target_gl(desc.target);
                let gl = &self.gl;
                let scratch = self.max_texture_units.saturating_sub(1);
                let mut previous_active = 0i32;
                let mut previous_binding = 0i32;
                unsafe {
                    (gl.get_integerv)(md::gl::ACTIVE_TEXTURE, &mut previous_active);
                    (gl.active_texture)(md::gl::TEXTURE0 + scratch);
                    (gl.get_integerv)(texture_binding_pname(target), &mut previous_binding);
                    (gl.bind_texture)(target, name);
                }
                reset_unpack(gl);
                self.upload_texture_content(desc, data)?;
                unsafe {
                    (gl.pixel_store_i)(md::gl::UNPACK_ALIGNMENT, 4);
                    (gl.bind_texture)(target, previous_binding as u32);
                    (gl.active_texture)(previous_active as u32);
                }
                Ok(())
            }
            _ => Err(opengl_error(
                "content edit targets neither a buffer nor a texture",
            )),
        }
    }

    fn bind_texture_for(&self, texture: ObjectId, closure: impl FnOnce(u32)) {
        let Some(desc) = self.texture_desc(texture) else {
            return;
        };
        let target = texture_target_gl(desc.target);
        let name = self.texture_name(texture);
        let gl = &self.gl;
        let mut previous_active = 0i32;
        let mut previous_binding = 0i32;
        let scratch = self.max_texture_units.saturating_sub(1);
        unsafe {
            (gl.get_integerv)(md::gl::ACTIVE_TEXTURE, &mut previous_active);
            (gl.active_texture)(md::gl::TEXTURE0 + scratch);
            (gl.get_integerv)(texture_binding_pname(target), &mut previous_binding);
            (gl.bind_texture)(target, name);
        }
        closure(target);
        unsafe {
            (gl.bind_texture)(target, previous_binding as u32);
            (gl.active_texture)(previous_active as u32);
        }
    }

    fn execute(
        &mut self,
        command: &md::Command,
        report: Option<&mut ValidationReport>,
    ) -> Result<(), GlError> {
        let gl = self.gl;
        match command {
            md::Command::BindTexture {
                unit,
                target,
                texture,
            } => unsafe {
                (gl.active_texture)(md::gl::TEXTURE0 + *unit);
                (gl.bind_texture)(*target, self.texture_name(*texture));
            },
            md::Command::BindSampler { unit, sampler } => unsafe {
                (gl.bind_sampler)(*unit, self.sampler_name(*sampler));
            },
            md::Command::BindBuffer { target, buffer } => unsafe {
                (gl.bind_buffer)(*target, self.buffer_name(*buffer));
            },
            md::Command::BindBufferBase {
                target,
                index,
                buffer,
            } => unsafe {
                (gl.bind_buffer_base)(*target, *index, self.buffer_name(*buffer));
            },
            md::Command::BindBufferRange {
                target,
                index,
                buffer,
                offset,
                size,
            } => unsafe {
                (gl.bind_buffer_range)(
                    *target,
                    *index,
                    self.buffer_name(*buffer),
                    *offset as isize,
                    *size as isize,
                );
            },
            md::Command::BindVertexArray { array } => unsafe {
                (gl.bind_vertex_array)(self.vao_name(*array));
            },
            md::Command::BindFramebuffer {
                target,
                framebuffer,
            } => unsafe {
                (gl.bind_framebuffer)(*target, self.framebuffer_name(*framebuffer));
            },
            md::Command::UseProgram { program } => unsafe {
                (gl.use_program)(self.program_name(*program));
            },
            md::Command::BindImageTexture {
                unit,
                texture,
                level,
                layered,
                layer,
                access,
                format,
            } => unsafe {
                (gl.bind_image_texture)(
                    *unit,
                    self.texture_name(*texture),
                    *level,
                    u8::from(*layered),
                    *layer,
                    *access,
                    *format,
                );
            },
            md::Command::Viewport {
                x,
                y,
                width,
                height,
            } => {
                let (x, y, width, height) = match self.state_override.viewport {
                    Some(viewport) => (viewport.x, viewport.y, viewport.width, viewport.height),
                    None => (*x, *y, *width, *height),
                };
                unsafe { (gl.viewport)(x as i32, y as i32, width as i32, height as i32) };
            }
            md::Command::DepthRange { near, far } => {
                let (near, far) = match self.state_override.viewport {
                    Some(viewport) => {
                        (f64::from(viewport.min_depth), f64::from(viewport.max_depth))
                    }
                    None => (*near, *far),
                };
                unsafe { (gl.depth_range)(near, far) };
            }
            md::Command::Scissor {
                x,
                y,
                width,
                height,
            } => {
                let (x, y, width, height) = match self.state_override.scissor {
                    Some(scissor) => (
                        scissor.left,
                        scissor.top,
                        scissor.width() as i32,
                        scissor.height() as i32,
                    ),
                    None => (*x, *y, *width, *height),
                };
                unsafe { (gl.scissor)(x, y, width, height) };
            }
            md::Command::Enable { cap } => {
                let enabled = override_cap(&self.state_override, *cap).unwrap_or(true);
                unsafe {
                    if enabled {
                        (gl.enable)(*cap);
                    } else {
                        (gl.disable)(*cap);
                    }
                }
            }
            md::Command::Disable { cap } => {
                let enabled = override_cap(&self.state_override, *cap).unwrap_or(false);
                unsafe {
                    if enabled {
                        (gl.enable)(*cap);
                    } else {
                        (gl.disable)(*cap);
                    }
                }
            }
            md::Command::DepthFunc { function } => {
                let function = self
                    .state_override
                    .depth_compare
                    .map(compare_gl)
                    .unwrap_or(*function);
                unsafe { (gl.depth_func)(function) };
            }
            md::Command::DepthMask { write } => {
                let write = self.state_override.depth_write.unwrap_or(*write);
                unsafe { (gl.depth_mask)(u8::from(write)) };
            }
            md::Command::ClearColor { rgba } => unsafe {
                (gl.clear_color)(rgba[0], rgba[1], rgba[2], rgba[3]);
            },
            md::Command::ClearDepth { depth } => unsafe {
                (gl.clear_depth)(*depth);
            },
            md::Command::ClearStencil { stencil } => unsafe {
                (gl.clear_stencil)(*stencil);
            },
            md::Command::BlendFuncSeparate {
                source_rgb,
                destination_rgb,
                source_alpha,
                destination_alpha,
            } => {
                let source_rgb = self
                    .state_override
                    .blend_src_color
                    .resolved(0)
                    .map(blend_factor_gl)
                    .unwrap_or(*source_rgb);
                let destination_rgb = self
                    .state_override
                    .blend_dst_color
                    .resolved(0)
                    .map(blend_factor_gl)
                    .unwrap_or(*destination_rgb);
                let source_alpha = self
                    .state_override
                    .blend_src_alpha
                    .resolved(0)
                    .map(blend_factor_gl)
                    .unwrap_or(*source_alpha);
                let destination_alpha = self
                    .state_override
                    .blend_dst_alpha
                    .resolved(0)
                    .map(blend_factor_gl)
                    .unwrap_or(*destination_alpha);
                unsafe {
                    (gl.blend_func_separate)(
                        source_rgb,
                        destination_rgb,
                        source_alpha,
                        destination_alpha,
                    );
                }
            }
            md::Command::BlendEquationSeparate { rgb, alpha } => {
                let rgb = self
                    .state_override
                    .blend_color_op
                    .resolved(0)
                    .map(blend_op_gl)
                    .unwrap_or(*rgb);
                let alpha = self
                    .state_override
                    .blend_alpha_op
                    .resolved(0)
                    .map(blend_op_gl)
                    .unwrap_or(*alpha);
                unsafe { (gl.blend_equation_separate)(rgb, alpha) };
            }
            md::Command::BlendFuncSeparateIndexed {
                buffer,
                source_rgb,
                destination_rgb,
                source_alpha,
                destination_alpha,
            } => {
                let source_rgb = self
                    .state_override
                    .blend_src_color
                    .resolved(*buffer)
                    .map(blend_factor_gl)
                    .unwrap_or(*source_rgb);
                let destination_rgb = self
                    .state_override
                    .blend_dst_color
                    .resolved(*buffer)
                    .map(blend_factor_gl)
                    .unwrap_or(*destination_rgb);
                let source_alpha = self
                    .state_override
                    .blend_src_alpha
                    .resolved(*buffer)
                    .map(blend_factor_gl)
                    .unwrap_or(*source_alpha);
                let destination_alpha = self
                    .state_override
                    .blend_dst_alpha
                    .resolved(*buffer)
                    .map(blend_factor_gl)
                    .unwrap_or(*destination_alpha);
                unsafe {
                    (gl.blend_func_separate_i)(
                        *buffer,
                        source_rgb,
                        destination_rgb,
                        source_alpha,
                        destination_alpha,
                    );
                }
            }
            md::Command::BlendEquationSeparateIndexed { buffer, rgb, alpha } => {
                let rgb = self
                    .state_override
                    .blend_color_op
                    .resolved(*buffer)
                    .map(blend_op_gl)
                    .unwrap_or(*rgb);
                let alpha = self
                    .state_override
                    .blend_alpha_op
                    .resolved(*buffer)
                    .map(blend_op_gl)
                    .unwrap_or(*alpha);
                unsafe { (gl.blend_equation_separate_i)(*buffer, rgb, alpha) };
            }
            md::Command::BlendColor { rgba } => {
                let rgba = self.state_override.blend_constants.unwrap_or(*rgba);
                unsafe { (gl.blend_color)(rgba[0], rgba[1], rgba[2], rgba[3]) };
            }
            md::Command::ColorMask {
                red,
                green,
                blue,
                alpha,
            } => {
                let (red, green, blue, alpha) = match self.state_override.write_mask.resolved(0) {
                    Some(mask) => (
                        mask & godray_model::COLOR_MASK_RED != 0,
                        mask & godray_model::COLOR_MASK_GREEN != 0,
                        mask & godray_model::COLOR_MASK_BLUE != 0,
                        mask & godray_model::COLOR_MASK_ALPHA != 0,
                    ),
                    None => (*red, *green, *blue, *alpha),
                };
                unsafe {
                    (gl.color_mask)(
                        u8::from(red),
                        u8::from(green),
                        u8::from(blue),
                        u8::from(alpha),
                    );
                }
            }
            md::Command::CullFace { mode } => {
                let mode = match self.state_override.cull {
                    Some(godray_model::FaceCull::Front) => md::gl::FRONT,
                    Some(godray_model::FaceCull::Back) => md::gl::BACK,
                    Some(godray_model::FaceCull::None) | None => *mode,
                };
                unsafe { (gl.cull_face)(mode) };
            }
            md::Command::FrontFace { mode } => {
                let mode = self
                    .state_override
                    .front_face
                    .map(|face| match face {
                        godray_model::FrontFace::Clockwise => md::gl::CW,
                        godray_model::FrontFace::CounterClockwise => md::gl::CCW,
                    })
                    .unwrap_or(*mode);
                unsafe { (gl.front_face)(mode) };
            }
            md::Command::PolygonMode { face, mode } => {
                let mode = self
                    .state_override
                    .fill_mode
                    .map(|fill| match fill {
                        godray_model::FillMode::Solid => md::gl::FILL,
                        godray_model::FillMode::Wireframe => md::gl::LINE,
                    })
                    .unwrap_or(*mode);
                unsafe { (gl.polygon_mode)(*face, mode) };
            }
            md::Command::PolygonOffset { factor, units } => {
                let (factor, units) = match self.state_override.depth_bias {
                    Some(bias) => (bias.slope, bias.constant),
                    None => (*factor, *units),
                };
                unsafe { (gl.polygon_offset)(factor, units) };
            }
            md::Command::LineWidth { width } => unsafe { (gl.line_width)(*width) },
            md::Command::StencilFuncSeparate {
                face,
                function,
                reference,
                mask,
            } => {
                let reference = self
                    .state_override
                    .stencil_reference
                    .map_or(*reference, |value| value as i32);
                let mask = self
                    .state_override
                    .stencil_read_mask
                    .map_or(*mask, u32::from);
                let front = self
                    .state_override
                    .stencil_front
                    .map(|face| compare_gl(face.compare))
                    .unwrap_or(*function);
                let back = self
                    .state_override
                    .stencil_back
                    .map(|face| compare_gl(face.compare))
                    .unwrap_or(*function);
                unsafe {
                    match *face {
                        md::gl::FRONT => {
                            (gl.stencil_func_separate)(md::gl::FRONT, front, reference, mask)
                        }
                        md::gl::BACK => {
                            (gl.stencil_func_separate)(md::gl::BACK, back, reference, mask)
                        }
                        md::gl::FRONT_AND_BACK => {
                            (gl.stencil_func_separate)(md::gl::FRONT, front, reference, mask);
                            (gl.stencil_func_separate)(md::gl::BACK, back, reference, mask);
                        }
                        other => {
                            (gl.stencil_func_separate)(other, *function, reference, mask);
                        }
                    }
                }
            }
            md::Command::StencilOpSeparate {
                face,
                fail,
                depth_fail,
                pass,
            } => {
                let front = self
                    .state_override
                    .stencil_front
                    .map(stencil_face_ops)
                    .unwrap_or((*fail, *depth_fail, *pass));
                let back = self
                    .state_override
                    .stencil_back
                    .map(stencil_face_ops)
                    .unwrap_or((*fail, *depth_fail, *pass));
                unsafe {
                    match *face {
                        md::gl::FRONT => {
                            (gl.stencil_op_separate)(md::gl::FRONT, front.0, front.1, front.2);
                        }
                        md::gl::BACK => {
                            (gl.stencil_op_separate)(md::gl::BACK, back.0, back.1, back.2);
                        }
                        md::gl::FRONT_AND_BACK => {
                            (gl.stencil_op_separate)(md::gl::FRONT, front.0, front.1, front.2);
                            (gl.stencil_op_separate)(md::gl::BACK, back.0, back.1, back.2);
                        }
                        other => {
                            (gl.stencil_op_separate)(other, *fail, *depth_fail, *pass);
                        }
                    }
                }
            }
            md::Command::StencilMaskSeparate { face, mask } => {
                let mask = self
                    .state_override
                    .stencil_write_mask
                    .map_or(*mask, u32::from);
                unsafe { (gl.stencil_mask_separate)(*face, mask) };
            }
            md::Command::LogicOp { op } => {
                let op = self.state_override.logic_op.map(logic_op_gl).unwrap_or(*op);
                unsafe { (gl.logic_op)(op) };
            }
            md::Command::ClipControl { origin, depth } => unsafe {
                (gl.clip_control)(*origin, *depth);
            },
            md::Command::ProvokingVertex { mode } => unsafe {
                (gl.provoking_vertex)(*mode);
            },
            md::Command::SampleMask { mask } => {
                let mask = self.state_override.sample_mask.unwrap_or(*mask);
                if mask == u32::MAX {
                    return Ok(());
                }
                unsafe {
                    (gl.sample_maski)(0, mask);
                }
            }
            md::Command::SampleCoverage { value, invert } => unsafe {
                (gl.sample_coverage)(*value, u8::from(*invert));
            },
            md::Command::PrimitiveRestartIndex { index } => unsafe {
                (gl.primitive_restart_index)(*index);
            },
            md::Command::PixelStore { pname, param } => unsafe {
                (gl.pixel_store_i)(*pname, *param);
            },
            md::Command::Uniform {
                program,
                location,
                kind,
                count,
                data,
            } => unsafe {
                let actual = self
                    .uniform_locations
                    .get(&(*program, *location))
                    .copied()
                    .unwrap_or(*location);
                let mut previous = 0i32;
                (gl.get_integerv)(0x8B8D, &mut previous);
                let target = self.program_name(*program);
                (gl.use_program)(target);
                apply_uniform(&gl, actual, *kind, *count, data);
                (gl.use_program)(previous as u32);
            },
            md::Command::UniformBlockBinding {
                program,
                index,
                binding,
            } => unsafe {
                let actual = self
                    .uniform_block_indices
                    .get(&(*program, *index))
                    .copied()
                    .unwrap_or(*index);
                (gl.uniform_block_binding)(self.program_name(*program), actual, *binding);
            },
            md::Command::ShaderSource { shader, source } => {
                let name = self.shader_name(*shader);
                if name != 0 {
                    let text = String::from_utf8_lossy(source);
                    let length = text.len() as i32;
                    let pointer = text.as_ptr().cast::<i8>();
                    unsafe { (gl.shader_source)(name, 1, &pointer, &length) };
                }
            }
            md::Command::AttachShader { program, shader } => {
                let program = self.program_name(*program);
                let shader = self.shader_name(*shader);
                if program != 0 && shader != 0 {
                    unsafe { (gl.attach_shader)(program, shader) };
                }
            }
            md::Command::LinkProgram { program } => {
                let name = self.program_name(*program);
                if name != 0 {
                    unsafe { (gl.link_program)(name) };
                    let mut status = 0i32;
                    unsafe { (gl.get_programiv)(name, md::gl::LINK_STATUS, &mut status) };
                    if status == 0 {
                        self.warnings.push(format!(
                            "replayed program {} failed to link: {}",
                            program.raw(),
                            self.program_log(name)
                        ));
                    }
                }
            }
            md::Command::VertexAttribPointer {
                index,
                size,
                kind,
                normalized,
                stride,
                offset,
                buffer,
            } => unsafe {
                let buffer_name = self.buffer_name(*buffer);
                (gl.bind_buffer)(md::gl::ARRAY_BUFFER, buffer_name);
                (gl.vertex_attrib_pointer)(
                    *index,
                    *size,
                    *kind,
                    u8::from(*normalized),
                    *stride,
                    *offset as usize as *const c_void,
                );
            },
            md::Command::VertexAttribIPointer {
                index,
                size,
                kind,
                stride,
                offset,
                buffer,
            } => unsafe {
                let buffer_name = self.buffer_name(*buffer);
                (gl.bind_buffer)(md::gl::ARRAY_BUFFER, buffer_name);
                (gl.vertex_attrib_i_pointer)(
                    *index,
                    *size,
                    *kind,
                    *stride,
                    *offset as usize as *const c_void,
                );
            },
            md::Command::EnableVertexAttribArray { index } => unsafe {
                (gl.enable_vertex_attrib_array)(*index);
            },
            md::Command::DisableVertexAttribArray { index } => unsafe {
                (gl.disable_vertex_attrib_array)(*index);
            },
            md::Command::VertexAttribDivisor { index, divisor } => unsafe {
                (gl.vertex_attrib_divisor)(*index, *divisor);
            },
            md::Command::VertexAttribFloat { index, values } => unsafe {
                (gl.vertex_attrib_4f)(*index, values[0], values[1], values[2], values[3]);
            },
            md::Command::VertexAttribInt { index, values } => unsafe {
                (gl.vertex_attrib_i_4i)(*index, values[0], values[1], values[2], values[3]);
            },
            md::Command::VertexAttribUint { index, values } => unsafe {
                (gl.vertex_attrib_i_4ui)(*index, values[0], values[1], values[2], values[3]);
            },
            md::Command::VertexAttribFormat {
                attribute,
                size,
                kind,
                normalized,
                offset,
                binding,
            } => unsafe {
                (gl.vertex_attrib_format)(*attribute, *size, *kind, u8::from(*normalized), *offset);
                let _ = binding;
            },
            md::Command::VertexAttribIFormat {
                attribute,
                size,
                kind,
                offset,
                ..
            } => unsafe {
                (gl.vertex_attrib_i_format)(*attribute, *size, *kind, *offset);
            },
            md::Command::VertexAttribBinding { attribute, binding } => unsafe {
                (gl.vertex_attrib_binding)(*attribute, *binding);
            },
            md::Command::BindVertexBuffer {
                binding,
                buffer,
                offset,
                stride,
            } => unsafe {
                (gl.bind_vertex_buffer)(
                    *binding,
                    self.buffer_name(*buffer),
                    *offset as isize,
                    *stride as i32,
                );
            },
            md::Command::VertexBindingDivisor { binding, divisor } => unsafe {
                (gl.vertex_binding_divisor)(*binding, *divisor);
            },
            md::Command::TexStorage { .. } => {}
            md::Command::TexImage {
                texture,
                target,
                level,
                internal_format,
                width,
                height,
                depth,
                format,
                kind,
                data,
                ..
            } => {
                self.bind_texture_for(*texture, |_| unsafe {
                    let (base, is_3d) = match *target {
                        md::gl::TEXTURE_3D | md::gl::TEXTURE_2D_ARRAY => (true, true),
                        _ => (false, false),
                    };
                    let _ = base;
                    match data {
                        md::TexSource::Null => {}
                        _ => {
                            if is_3d {
                                tex_sub_image_source_3d(
                                    &gl,
                                    *target,
                                    *level,
                                    0,
                                    0,
                                    0,
                                    *width as i32,
                                    *height as i32,
                                    *depth as i32,
                                    *format,
                                    *kind,
                                    data,
                                );
                            } else {
                                tex_sub_image_source_2d(
                                    &gl,
                                    *target,
                                    *level,
                                    0,
                                    0,
                                    *width as i32,
                                    *height as i32,
                                    *format,
                                    *kind,
                                    data,
                                );
                            }
                        }
                    }
                    let _ = internal_format;
                });
            }
            md::Command::TexSubImage {
                texture,
                target,
                level,
                x,
                y,
                z,
                width,
                height,
                depth,
                format,
                kind,
                data,
            } => {
                self.bind_texture_for(*texture, |_| unsafe {
                    if matches!(
                        *target,
                        md::gl::TEXTURE_3D
                            | md::gl::TEXTURE_2D_ARRAY
                            | md::gl::TEXTURE_CUBE_MAP_ARRAY
                    ) {
                        tex_sub_image_source_3d(
                            &gl,
                            *target,
                            *level,
                            *x,
                            *y,
                            *z,
                            *width as i32,
                            *height as i32,
                            *depth as i32,
                            *format,
                            *kind,
                            data,
                        );
                    } else if *target == md::gl::TEXTURE_1D_ARRAY {
                        tex_sub_image_source_2d(
                            &gl,
                            *target,
                            *level,
                            *x,
                            *y,
                            *width as i32,
                            1,
                            *format,
                            *kind,
                            data,
                        );
                    } else {
                        tex_sub_image_source_2d(
                            &gl,
                            *target,
                            *level,
                            *x,
                            *y,
                            *width as i32,
                            *height as i32,
                            *format,
                            *kind,
                            data,
                        );
                    }
                });
            }
            md::Command::CompressedTexImage {
                texture,
                target,
                level,
                width,
                height,
                depth,
                data,
                ..
            } => {
                self.bind_texture_for(*texture, |_| unsafe {
                    let (size, pointer) = source_pointer(data);
                    if matches!(*target, md::gl::TEXTURE_3D | md::gl::TEXTURE_2D_ARRAY) {
                        (gl.compressed_tex_sub_image_3d)(
                            *target,
                            *level,
                            0,
                            0,
                            0,
                            *width as i32,
                            *height as i32,
                            *depth as i32,
                            self.capture
                                .resources
                                .get(texture)
                                .and_then(|entry| match &entry.resource.kind {
                                    md::ResourceKind::Texture(desc) => Some(desc.internal_format),
                                    _ => None,
                                })
                                .unwrap_or(0),
                            size as i32,
                            pointer,
                        );
                    } else {
                        (gl.compressed_tex_sub_image_2d)(
                            *target,
                            *level,
                            0,
                            0,
                            *width as i32,
                            *height as i32,
                            self.capture
                                .resources
                                .get(texture)
                                .and_then(|entry| match &entry.resource.kind {
                                    md::ResourceKind::Texture(desc) => Some(desc.internal_format),
                                    _ => None,
                                })
                                .unwrap_or(0),
                            size as i32,
                            pointer,
                        );
                    }
                });
            }
            md::Command::CompressedTexSubImage {
                texture,
                target,
                level,
                x,
                y,
                z,
                width,
                height,
                depth,
                format,
                data,
            } => {
                self.bind_texture_for(*texture, |_| unsafe {
                    let (size, pointer) = source_pointer(data);
                    if matches!(*target, md::gl::TEXTURE_3D | md::gl::TEXTURE_2D_ARRAY) {
                        (gl.compressed_tex_sub_image_3d)(
                            *target,
                            *level,
                            *x,
                            *y,
                            *z,
                            *width as i32,
                            *height as i32,
                            *depth as i32,
                            *format,
                            size as i32,
                            pointer,
                        );
                    } else {
                        (gl.compressed_tex_sub_image_2d)(
                            *target,
                            *level,
                            *x,
                            *y,
                            *width as i32,
                            *height as i32,
                            *format,
                            size as i32,
                            pointer,
                        );
                    }
                });
            }
            md::Command::GenerateMipmap { texture } => {
                self.bind_texture_for(*texture, |target| unsafe {
                    (gl.generate_mipmap)(target);
                });
            }
            md::Command::TextureParameter {
                texture,
                pname,
                param,
            } => {
                self.bind_texture_for(*texture, |target| unsafe {
                    (gl.tex_parameter_i)(target, *pname, *param as i32);
                });
            }
            md::Command::TextureParameterFloat {
                texture,
                pname,
                value,
            } => {
                self.bind_texture_for(*texture, |target| unsafe {
                    (gl.tex_parameter_f)(target, *pname, *value);
                });
            }
            md::Command::TextureParameterFloats {
                texture,
                pname,
                values,
            } => {
                self.bind_texture_for(*texture, |target| unsafe {
                    (gl.tex_parameter_fv)(target, *pname, values.as_ptr());
                });
            }
            md::Command::TextureBuffer {
                texture,
                internal_format,
                buffer,
            } => {
                let buffer_name = self.buffer_name(*buffer);
                self.bind_texture_for(*texture, |_| unsafe {
                    (gl.bind_buffer)(md::gl::TEXTURE_BUFFER, buffer_name);
                    (gl.tex_buffer)(md::gl::TEXTURE_BUFFER, *internal_format, buffer_name);
                });
            }
            md::Command::BufferData {
                buffer,
                size,
                usage,
                data,
            } => {
                let name = self.buffer_name(*buffer);
                if name != 0 {
                    unsafe {
                        (gl.bind_buffer)(md::gl::ARRAY_BUFFER, name);
                        if let Some(data) = data {
                            (gl.buffer_data)(
                                md::gl::ARRAY_BUFFER,
                                *size as isize,
                                data.as_ptr().cast(),
                                *usage,
                            );
                        } else {
                            (gl.buffer_data)(
                                md::gl::ARRAY_BUFFER,
                                *size as isize,
                                std::ptr::null(),
                                *usage,
                            );
                        }
                    }
                }
            }
            md::Command::BufferSubData {
                buffer,
                offset,
                data,
            } => {
                let name = self.buffer_name(*buffer);
                if name != 0 {
                    unsafe {
                        (gl.bind_buffer)(md::gl::ARRAY_BUFFER, name);
                        (gl.buffer_sub_data)(
                            md::gl::ARRAY_BUFFER,
                            *offset as isize,
                            data.len() as isize,
                            data.as_ptr().cast(),
                        );
                        (gl.bind_buffer)(md::gl::ARRAY_BUFFER, 0);
                    }
                }
            }
            md::Command::BufferStorage {
                buffer,
                size,
                flags,
                data,
            } => {
                let name = self.buffer_name(*buffer);
                if name != 0 {
                    let flags = *flags | md::gl::DYNAMIC_STORAGE_BIT;
                    unsafe {
                        (gl.bind_buffer)(md::gl::ARRAY_BUFFER, name);
                        if let Some(data) = data {
                            (gl.buffer_storage)(
                                md::gl::ARRAY_BUFFER,
                                *size as isize,
                                data.as_ptr().cast(),
                                flags,
                            );
                        } else {
                            (gl.buffer_storage)(
                                md::gl::ARRAY_BUFFER,
                                *size as isize,
                                std::ptr::null(),
                                flags,
                            );
                        }
                        (gl.bind_buffer)(md::gl::ARRAY_BUFFER, 0);
                    }
                }
            }
            md::Command::RenderbufferStorage {
                renderbuffer,
                samples,
                internal_format,
                width,
                height,
            } => {
                let name = self.renderbuffer_name(*renderbuffer);
                if name != 0 {
                    unsafe {
                        (gl.bind_renderbuffer)(md::gl::RENDERBUFFER, name);
                        if *samples > 1 {
                            (gl.renderbuffer_storage_multisample)(
                                md::gl::RENDERBUFFER,
                                *samples as i32,
                                *internal_format,
                                *width as i32,
                                *height as i32,
                            );
                        } else {
                            (gl.renderbuffer_storage)(
                                md::gl::RENDERBUFFER,
                                *internal_format,
                                *width as i32,
                                *height as i32,
                            );
                        }
                    }
                }
            }
            md::Command::FramebufferTexture {
                framebuffer,
                target,
                attachment,
                texture,
                level,
                layer,
            } => {
                let fb = self.framebuffer_name(*framebuffer);
                let texture_name = self.texture_name(*texture);
                unsafe {
                    (gl.bind_framebuffer)(*target, fb);
                    if texture.is_none() {
                        (gl.framebuffer_texture_2d)(
                            *target,
                            *attachment,
                            md::gl::TEXTURE_2D,
                            0,
                            *level,
                        );
                    } else if let Some(layer) = layer {
                        (gl.framebuffer_texture_layer)(
                            *target,
                            *attachment,
                            texture_name,
                            *level,
                            *layer,
                        );
                    } else {
                        let textarget = self
                            .texture_desc(*texture)
                            .map(|desc| texture_target_gl(desc.target))
                            .unwrap_or(md::gl::TEXTURE_2D);
                        (gl.framebuffer_texture_2d)(
                            *target,
                            *attachment,
                            textarget,
                            texture_name,
                            *level,
                        );
                    }
                }
            }
            md::Command::FramebufferRenderbuffer {
                framebuffer,
                target,
                attachment,
                renderbuffer,
            } => {
                let fb = self.framebuffer_name(*framebuffer);
                let rb = self.renderbuffer_name(*renderbuffer);
                unsafe {
                    (gl.bind_framebuffer)(*target, fb);
                    (gl.framebuffer_renderbuffer)(*target, *attachment, md::gl::RENDERBUFFER, rb);
                }
            }
            md::Command::DrawBuffers {
                framebuffer,
                buffers,
            } => {
                let fb = self.framebuffer_name(*framebuffer);
                unsafe {
                    (gl.bind_framebuffer)(md::gl::DRAW_FRAMEBUFFER, fb);
                    if !buffers.is_empty() {
                        (gl.draw_buffers)(buffers.len() as i32, buffers.as_ptr());
                    }
                }
            }
            md::Command::ReadBuffer {
                framebuffer,
                buffer,
            } => {
                let fb = self.framebuffer_name(*framebuffer);
                unsafe {
                    (gl.bind_framebuffer)(md::gl::READ_FRAMEBUFFER, fb);
                    (gl.read_buffer)(*buffer);
                }
            }
            md::Command::FramebufferParameter {
                framebuffer,
                pname,
                param,
            } => {
                let fb = self.framebuffer_name(*framebuffer);
                unsafe {
                    (gl.bind_framebuffer)(md::gl::DRAW_FRAMEBUFFER, fb);
                    (gl.framebuffer_parameter_i)(md::gl::DRAW_FRAMEBUFFER, *pname, *param);
                }
            }
            md::Command::BlitFramebuffer {
                read_framebuffer,
                draw_framebuffer,
                source,
                destination,
                mask,
                filter,
            } => {
                let read = self.framebuffer_name(*read_framebuffer);
                let draw = self.framebuffer_name(*draw_framebuffer);
                unsafe {
                    (gl.bind_framebuffer)(md::gl::READ_FRAMEBUFFER, read);
                    (gl.bind_framebuffer)(md::gl::DRAW_FRAMEBUFFER, draw);
                    (gl.blit_framebuffer)(
                        source[0],
                        source[1],
                        source[2],
                        source[3],
                        destination[0],
                        destination[1],
                        destination[2],
                        destination[3],
                        *mask,
                        *filter,
                    );
                }
            }
            md::Command::Clear { mask } => unsafe { (gl.clear)(*mask) },
            md::Command::ClearFramebuffer {
                framebuffer,
                buffer,
                drawbuffer,
                values,
            } => {
                let fb = self.framebuffer_name(*framebuffer);
                unsafe {
                    (gl.bind_framebuffer)(md::gl::DRAW_FRAMEBUFFER, fb);
                    match values {
                        md::ClearValues::Float(values) => {
                            (gl.clear_buffer_fv)(*buffer, *drawbuffer, values.as_ptr());
                        }
                        md::ClearValues::Int(values) => {
                            (gl.clear_buffer_iv)(*buffer, *drawbuffer, values.as_ptr());
                        }
                        md::ClearValues::Uint(values) => {
                            (gl.clear_buffer_uiv)(*buffer, *drawbuffer, values.as_ptr());
                        }
                        md::ClearValues::Depth(value) => {
                            (gl.clear_buffer_fi)(md::gl::DEPTH, *drawbuffer, *value, 0);
                        }
                        md::ClearValues::Stencil(value) => {
                            (gl.clear_buffer_iv)(md::gl::STENCIL, *drawbuffer, &{ *value });
                        }
                    }
                }
            }
            md::Command::DrawArrays {
                mode,
                first,
                count,
                instance_count,
                base_instance,
                client_arrays,
            } => {
                let mode = self
                    .state_override
                    .topology
                    .map(topology_gl)
                    .unwrap_or(*mode);
                self.bind_client_arrays(client_arrays);
                unsafe {
                    if *instance_count <= 1 && *base_instance == 0 {
                        (gl.draw_arrays)(mode, *first, *count as i32);
                    } else if *base_instance == 0 {
                        (gl.draw_arrays_instanced)(
                            mode,
                            *first,
                            *count as i32,
                            *instance_count as i32,
                        );
                    } else {
                        (gl.draw_arrays_instanced_base_instance)(
                            mode,
                            *first,
                            *count as i32,
                            *instance_count as i32,
                            *base_instance,
                        );
                    }
                }
            }
            md::Command::DrawElements {
                mode,
                count,
                kind,
                indices,
                instance_count,
                base_vertex,
                base_instance,
                client_arrays,
            } => {
                let mode = self
                    .state_override
                    .topology
                    .map(topology_gl)
                    .unwrap_or(*mode);
                self.bind_client_arrays(client_arrays);
                unsafe {
                    let pointer = match indices {
                        md::DrawIndices::Buffer { offset } => *offset as usize as *const c_void,
                        md::DrawIndices::Client(data) => data.as_ptr().cast(),
                    };
                    if *instance_count <= 1 && *base_vertex == 0 && *base_instance == 0 {
                        (gl.draw_elements)(mode, *count as i32, *kind, pointer);
                    } else if *base_vertex == 0 && *base_instance == 0 {
                        (gl.draw_elements_instanced)(
                            mode,
                            *count as i32,
                            *kind,
                            pointer,
                            *instance_count as i32,
                        );
                    } else if *base_instance == 0 {
                        (gl.draw_elements_instanced_base_vertex)(
                            mode,
                            *count as i32,
                            *kind,
                            pointer,
                            *instance_count as i32,
                            *base_vertex,
                        );
                    } else {
                        (gl.draw_elements_instanced_base_vertex_base_instance)(
                            mode,
                            *count as i32,
                            *kind,
                            pointer,
                            *instance_count as i32,
                            *base_vertex,
                            *base_instance,
                        );
                    }
                }
            }
            md::Command::DrawArraysIndirect {
                mode,
                buffer,
                offset,
                ..
            } => {
                let mode = self
                    .state_override
                    .topology
                    .map(topology_gl)
                    .unwrap_or(*mode);
                let name = self.buffer_name(*buffer);
                unsafe {
                    if name != 0 {
                        (gl.bind_buffer)(md::gl::DRAW_INDIRECT_BUFFER, name);
                    }
                    (gl.draw_arrays_indirect)(mode, *offset as usize as *const c_void);
                }
            }
            md::Command::DrawElementsIndirect {
                mode,
                kind,
                buffer,
                offset,
                ..
            } => {
                let mode = self
                    .state_override
                    .topology
                    .map(topology_gl)
                    .unwrap_or(*mode);
                let name = self.buffer_name(*buffer);
                unsafe {
                    if name != 0 {
                        (gl.bind_buffer)(md::gl::DRAW_INDIRECT_BUFFER, name);
                    }
                    (gl.draw_elements_indirect)(mode, *kind, *offset as usize as *const c_void);
                }
            }
            md::Command::DispatchCompute { x, y, z } => unsafe {
                (gl.dispatch_compute)(*x, *y, *z);
            },
            md::Command::DispatchComputeIndirect { buffer, offset } => {
                let name = self.buffer_name(*buffer);
                unsafe {
                    if name != 0 {
                        (gl.bind_buffer)(md::gl::DISPATCH_INDIRECT_BUFFER, name);
                    }
                    (gl.dispatch_compute_indirect)(*offset as isize);
                }
            }
            md::Command::CopyBufferSubData {
                read_buffer,
                write_buffer,
                read_offset,
                write_offset,
                size,
            } => {
                let read = self.buffer_name(*read_buffer);
                let write = self.buffer_name(*write_buffer);
                unsafe {
                    (gl.bind_buffer)(md::gl::COPY_READ_BUFFER, read);
                    (gl.bind_buffer)(md::gl::COPY_WRITE_BUFFER, write);
                    (gl.copy_buffer_sub_data)(
                        md::gl::COPY_READ_BUFFER,
                        md::gl::COPY_WRITE_BUFFER,
                        *read_offset as isize,
                        *write_offset as isize,
                        *size as isize,
                    );
                }
            }
            md::Command::CopyImageSubData {
                source,
                source_target,
                source_level,
                source_x,
                source_y,
                source_z,
                destination,
                destination_target,
                destination_level,
                destination_x,
                destination_y,
                destination_z,
                width,
                height,
                depth,
            } => {
                let source_gl = if matches!(*source_target, md::gl::TEXTURE_BUFFER) {
                    self.buffer_name(*source)
                } else {
                    self.texture_name(*source)
                };
                let destination_gl = if matches!(*destination_target, md::gl::TEXTURE_BUFFER) {
                    self.buffer_name(*destination)
                } else {
                    self.texture_name(*destination)
                };
                unsafe {
                    (gl.copy_image_sub_data)(
                        source_gl,
                        *source_target,
                        *source_level,
                        *source_x,
                        *source_y,
                        *source_z,
                        destination_gl,
                        *destination_target,
                        *destination_level,
                        *destination_x,
                        *destination_y,
                        *destination_z,
                        *width as i32,
                        *height as i32,
                        *depth as i32,
                    );
                }
            }
            md::Command::CopyTexSubImage {
                read_framebuffer,
                texture,
                target,
                level,
                x,
                y,
                width,
                height,
                source_x,
                source_y,
            } => {
                let fb = self.framebuffer_name(*read_framebuffer);
                let texture_name = self.texture_name(*texture);
                self.bind_texture_for(*texture, |_| unsafe {
                    (gl.bind_framebuffer)(md::gl::READ_FRAMEBUFFER, fb);
                    let _ = texture_name;
                    (gl.copy_tex_sub_image_2d)(
                        *target,
                        *level,
                        *x,
                        *y,
                        *source_x,
                        *source_y,
                        *width as i32,
                        *height as i32,
                    );
                });
            }
            md::Command::BeginTransformFeedback { mode } => unsafe {
                (gl.begin_transform_feedback)(*mode);
            },
            md::Command::EndTransformFeedback => unsafe {
                (gl.end_transform_feedback)();
            },
            md::Command::BeginQuery { target, query } => unsafe {
                (gl.begin_query)(*target, self.query_name(*query));
            },
            md::Command::EndQuery { target } => unsafe {
                (gl.end_query)(*target);
            },
            md::Command::QueryCounter { query, target } => unsafe {
                (gl.query_counter)(self.query_name(*query), *target);
            },
            md::Command::MemoryBarrier { barriers } => unsafe {
                (gl.memory_barrier)(*barriers);
            },
            md::Command::TextureBarrier => unsafe {
                (gl.texture_barrier)();
            },
            md::Command::Finish => unsafe {
                (gl.finish)();
            },
            md::Command::FenceSync {
                sync,
                condition,
                flags,
            } => {
                let fence = unsafe { (gl.fence_sync)(*condition, *flags) };
                self.sync.insert(*sync, fence as usize);
            }
            md::Command::SamplerParameter {
                sampler,
                pname,
                param,
            } => unsafe {
                (gl.sampler_parameter_i)(self.sampler_name(*sampler), *pname, *param as i32);
            },
            md::Command::SamplerParameterFloat {
                sampler,
                pname,
                value,
            } => unsafe {
                (gl.sampler_parameter_f)(self.sampler_name(*sampler), *pname, *value);
            },
            md::Command::SamplerParameterFloats {
                sampler,
                pname,
                values,
            } => unsafe {
                (gl.sampler_parameter_fv)(self.sampler_name(*sampler), *pname, values.as_ptr());
            },
            md::Command::DebugMarker { .. } => {}
            md::Command::PointSize { size } => unsafe { (gl.point_size)(*size) },
        }
        if let Some(report) = report
            && let Some(error) = gl_error(&gl)
        {
            let message = format!("event {} glGetError 0x{error:x}", self.current_event);
            if report.errors < 64 {
                report.messages.push(message);
            }
            report.errors += 1;
        }
        Ok(())
    }

    fn read_resource(&self, id: ObjectId) -> Result<Option<Vec<u8>>, GlError> {
        if Some(id) == self.present_image {
            return self.read_present();
        }
        let Some(entry) = self.capture.resources.get(&id) else {
            return Ok(None);
        };
        match &entry.resource.kind {
            md::ResourceKind::Buffer(desc) => {
                let name = self.buffer_name(id);
                if name == 0 || desc.size == 0 {
                    return Ok(None);
                }
                let mut data = vec![0u8; desc.size as usize];
                unsafe {
                    (self.gl.bind_buffer)(md::gl::COPY_READ_BUFFER, name);
                    (self.gl.get_buffer_sub_data)(
                        md::gl::COPY_READ_BUFFER,
                        0,
                        desc.size as isize,
                        data.as_mut_ptr().cast(),
                    );
                    (self.gl.bind_buffer)(md::gl::COPY_READ_BUFFER, 0);
                }
                Ok(Some(data))
            }
            md::ResourceKind::Texture(desc) => {
                if desc.samples > 1 || desc.pixel_format.is_none() {
                    return Ok(None);
                }
                let name = self.texture_name(id);
                if name == 0 {
                    return Ok(None);
                }
                let layout = texture_layout(desc).map_err(opengl_error)?;
                let info = md::names::format_info(desc.internal_format)
                    .ok_or_else(|| opengl_error("texture internal format has no mapping"))?;
                let total = layout
                    .last()
                    .map_or(0, |slice| (slice.offset + slice.size) as usize);
                if total == 0 {
                    return Ok(None);
                }
                let target = texture_target_gl(desc.target);
                let gl = &self.gl;
                unsafe {
                    (gl.active_texture)(md::gl::TEXTURE0);
                    (gl.bind_texture)(target, name);
                }
                reset_pack(gl);
                let mut data = vec![0u8; total];
                reset_pack(gl);
                let array_target = matches!(
                    desc.target,
                    md::TextureTarget::Texture1DArray
                        | md::TextureTarget::Texture2DArray
                        | md::TextureTarget::TextureCubeMapArray
                );
                if array_target {
                    for plane in info.planes {
                        for mip in 0..desc.mip_levels.max(1) {
                            let slices: Vec<&crate::capture::SliceLayout> = layout
                                .iter()
                                .filter(|slice| slice.aspect == plane.aspect && slice.mip == mip)
                                .collect();
                            let Some(first) = slices.first() else {
                                continue;
                            };
                            let slice_size = first.size as usize;
                            let mut scratch = vec![0u8; slice_size * slices.len()];
                            let (format, kind) = if info.planes.len() > 1 {
                                (plane.format, plane.kind)
                            } else {
                                (info.format, info.kind)
                            };
                            unsafe {
                                if info.compressed {
                                    (gl.get_compressed_tex_image)(
                                        target,
                                        mip as i32,
                                        scratch.as_mut_ptr().cast(),
                                    );
                                } else {
                                    (gl.get_tex_image)(
                                        target,
                                        mip as i32,
                                        format,
                                        kind,
                                        scratch.as_mut_ptr().cast(),
                                    );
                                }
                            }
                            for (index, slice) in slices.iter().enumerate() {
                                let start = slice.offset as usize;
                                let len = slice.size as usize;
                                data[start..start + len].copy_from_slice(
                                    &scratch[index * slice_size..index * slice_size + len],
                                );
                            }
                        }
                    }
                } else {
                    for slice in &layout {
                        let start = slice.offset as usize;
                        let end = start + slice.size as usize;
                        if end > data.len() {
                            return Err(opengl_error("texture readback layout overflow"));
                        }
                        let plane = info
                            .planes
                            .iter()
                            .find(|plane| plane.aspect == slice.aspect)
                            .copied()
                            .unwrap_or(info.planes[0]);
                        let call_target = match desc.target {
                            md::TextureTarget::TextureCubeMap => {
                                md::gl::TEXTURE_CUBE_MAP_POSITIVE_X + slice.layer
                            }
                            _ => target,
                        };
                        let destination = data[start..end].as_mut_ptr().cast();
                        unsafe {
                            if info.compressed {
                                (gl.get_compressed_tex_image)(
                                    call_target,
                                    slice.mip as i32,
                                    destination,
                                );
                            } else {
                                let (format, kind) = if info.planes.len() > 1 {
                                    (plane.format, plane.kind)
                                } else {
                                    (info.format, info.kind)
                                };
                                (gl.get_tex_image)(
                                    call_target,
                                    slice.mip as i32,
                                    format,
                                    kind,
                                    destination,
                                );
                            }
                        }
                    }
                }
                Ok(Some(data))
            }
            _ => Ok(None),
        }
    }

    fn read_present(&self) -> Result<Option<Vec<u8>>, GlError> {
        let Some(present) = self
            .capture
            .frames
            .get(&self.frame)
            .and_then(|entry| entry.present)
        else {
            return Ok(None);
        };
        if present.width == 0 || present.height == 0 {
            return Ok(None);
        }
        let width = present.width;
        let height = present.height;
        let gl = &self.gl;
        unsafe {
            (gl.bind_framebuffer)(md::gl::READ_FRAMEBUFFER, 0);
            (gl.read_buffer)(md::gl::BACK);
            (gl.bind_buffer)(md::gl::PIXEL_PACK_BUFFER, 0);
            (gl.pixel_store_i)(md::gl::PACK_ALIGNMENT, 1);
        }
        let mut data = vec![0u8; width as usize * height as usize * 4];
        unsafe {
            (gl.read_pixels)(
                0,
                0,
                width as i32,
                height as i32,
                md::gl::RGBA,
                md::gl::UNSIGNED_BYTE,
                data.as_mut_ptr().cast(),
            );
        }
        let row = width as usize * 4;
        let mut flipped = vec![0u8; data.len()];
        for y in 0..height as usize {
            let source = y * row;
            let target = (height as usize - 1 - y) * row;
            flipped[target..target + row].copy_from_slice(&data[source..source + row]);
        }
        Ok(Some(flipped))
    }

    fn end_content_resources(&self) -> BTreeSet<ObjectId> {
        let mut ids = BTreeSet::new();
        for &(frame, resource, stage) in self.capture.contents.keys() {
            if frame == self.frame && stage == ContentStage::End {
                ids.insert(resource);
            }
        }
        for &(frame, resource, stage) in self.capture.content_reuses.keys() {
            if frame == self.frame && stage == ContentStage::End {
                ids.insert(resource);
            }
        }
        ids
    }

    fn compare_resource(
        &mut self,
        id: ObjectId,
        captured: &[u8],
        actual: &[u8],
        options: Option<godray_image::ImageCompareOptions>,
        comparison: &mut Comparison,
    ) {
        comparison.resources += 1;
        comparison.bytes += actual.len() as u64;
        let common = actual.len().min(captured.len());
        let mut differing = 0u64;
        let mut max_difference = 0u8;
        let mut first_difference = None;
        for index in 0..common {
            let left = actual[index];
            let right = captured[index];
            if left != right {
                differing += 1;
                max_difference = max_difference.max(left.abs_diff(right));
                if first_difference.is_none() {
                    first_difference = Some(index as u64);
                }
            }
        }
        let extra = actual.len().abs_diff(captured.len()) as u64;
        if extra > 0 && first_difference.is_none() {
            first_difference = Some(common as u64);
        }
        differing += extra;
        let mut tolerance: Option<godray_image::ImageTolerance> = None;
        if let Some(image_options) = options
            && let Some(entry) = self.capture.resources.get(&id)
            && !entry.resource.is_buffer()
            && Some(id) != self.present_image
        {
            match (
                resource_slices(&entry.resource, captured),
                resource_slices(&entry.resource, actual),
            ) {
                (Ok(left), Ok(right)) => {
                    match godray_image::compare_resource_slices(
                        id.raw(),
                        captured,
                        actual,
                        &left,
                        &right,
                        image_options,
                    ) {
                        Ok(result) => tolerance = Some(result),
                        Err(error) => self.warnings.push(format!(
                            "resource #{} image comparison skipped: {error}",
                            id.raw()
                        )),
                    }
                }
                (Err(error), _) | (_, Err(error)) => self.warnings.push(format!(
                    "resource #{} image comparison skipped: {error}",
                    id.raw()
                )),
            }
        }
        let raw = godray_image::ByteDifference {
            differing,
            max_difference,
            first_difference,
        };
        let settled = tolerance.as_ref().map_or(
            godray_image::ToleranceApply {
                unresolved: raw,
                tolerated: 0,
            },
            |image| image.settle(captured, actual, raw),
        );
        if let Some(result) = &tolerance {
            comparison.images.extend(result.images.iter().cloned());
        }
        comparison.tolerated += settled.tolerated;
        if differing > 0 {
            comparison.differing += differing;
            if settled.unresolved.differing > 0 {
                comparison.differing_resources.push(id.raw());
                comparison.differences.push(ComparisonDifference {
                    resource: id.raw(),
                    differing: settled.unresolved.differing,
                    compared: common as u64,
                    max_difference: settled.unresolved.max_difference,
                    within_atomic_tolerance: false,
                    first_difference: settled.unresolved.first_difference.unwrap_or(0),
                });
            }
        }
    }
}

fn gl_error(gl: &Gl) -> Option<u32> {
    let error = unsafe { (gl.get_error)() };
    (error != 0).then_some(error)
}

fn drain_errors(gl: &Gl) {
    while gl_error(gl).is_some() {}
}

fn reset_unpack(gl: &Gl) {
    unsafe {
        (gl.pixel_store_i)(md::gl::UNPACK_ALIGNMENT, 1);
        (gl.pixel_store_i)(md::gl::UNPACK_ROW_LENGTH, 0);
        (gl.pixel_store_i)(md::gl::UNPACK_SKIP_ROWS, 0);
        (gl.pixel_store_i)(md::gl::UNPACK_SKIP_PIXELS, 0);
        (gl.pixel_store_i)(md::gl::UNPACK_SKIP_IMAGES, 0);
        (gl.pixel_store_i)(md::gl::UNPACK_IMAGE_HEIGHT, 0);
        (gl.pixel_store_i)(md::gl::UNPACK_SWAP_BYTES, 0);
        (gl.pixel_store_i)(md::gl::UNPACK_LSB_FIRST, 0);
    }
}

fn reset_pack(gl: &Gl) {
    unsafe {
        (gl.pixel_store_i)(md::gl::PACK_ALIGNMENT, 1);
        (gl.pixel_store_i)(md::gl::PACK_ROW_LENGTH, 0);
        (gl.pixel_store_i)(md::gl::PACK_SKIP_ROWS, 0);
        (gl.pixel_store_i)(md::gl::PACK_SKIP_PIXELS, 0);
        (gl.pixel_store_i)(md::gl::PACK_SKIP_IMAGES, 0);
        (gl.pixel_store_i)(md::gl::PACK_IMAGE_HEIGHT, 0);
        (gl.pixel_store_i)(md::gl::PACK_SWAP_BYTES, 0);
        (gl.pixel_store_i)(md::gl::PACK_LSB_FIRST, 0);
        (gl.bind_buffer)(md::gl::PIXEL_PACK_BUFFER, 0);
    }
}

fn source_pointer(source: &md::TexSource) -> (usize, *const c_void) {
    match source {
        md::TexSource::Null => (0, std::ptr::null()),
        md::TexSource::Client(data) => (data.len(), data.as_ptr().cast()),
        md::TexSource::Buffer(offset) => (0, *offset as usize as *const c_void),
    }
}

unsafe fn tex_sub_image_source_2d(
    gl: &Gl,
    target: u32,
    level: i32,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    format: u32,
    kind: u32,
    data: &md::TexSource,
) {
    let (_, pointer) = source_pointer(data);
    if pointer.is_null() {
        return;
    }
    unsafe {
        (gl.tex_sub_image_2d)(target, level, x, y, width, height, format, kind, pointer);
    }
}

unsafe fn tex_sub_image_source_3d(
    gl: &Gl,
    target: u32,
    level: i32,
    x: i32,
    y: i32,
    z: i32,
    width: i32,
    height: i32,
    depth: i32,
    format: u32,
    kind: u32,
    data: &md::TexSource,
) {
    let (_, pointer) = source_pointer(data);
    if pointer.is_null() {
        return;
    }
    unsafe {
        (gl.tex_sub_image_3d)(
            target, level, x, y, z, width, height, depth, format, kind, pointer,
        );
    }
}

fn override_cap(state: &godray_model::StateOverride, cap: u32) -> Option<bool> {
    match cap {
        md::gl::DEPTH_TEST => state.depth_test,
        md::gl::CULL_FACE => state
            .cull
            .map(|cull| !matches!(cull, godray_model::FaceCull::None)),
        md::gl::STENCIL_TEST => state.stencil_test,
        md::gl::BLEND => state.blend.resolved(0),
        md::gl::SAMPLE_ALPHA_TO_COVERAGE => state.alpha_to_coverage,
        md::gl::RASTERIZER_DISCARD => state.rasterizer_discard,
        _ => None,
    }
}

fn compare_gl(compare: godray_model::CompareOp) -> u32 {
    match compare {
        godray_model::CompareOp::Never => md::gl::NEVER,
        godray_model::CompareOp::Less => md::gl::LESS,
        godray_model::CompareOp::Equal => md::gl::EQUAL,
        godray_model::CompareOp::LessEqual => md::gl::LEQUAL,
        godray_model::CompareOp::Greater => md::gl::GREATER,
        godray_model::CompareOp::NotEqual => md::gl::NOTEQUAL,
        godray_model::CompareOp::GreaterEqual => md::gl::GEQUAL,
        godray_model::CompareOp::Always => md::gl::ALWAYS,
    }
}

fn blend_factor_gl(factor: godray_model::BlendFactor) -> u32 {
    match factor {
        godray_model::BlendFactor::Zero => md::gl::ZERO,
        godray_model::BlendFactor::One => md::gl::ONE,
        godray_model::BlendFactor::SrcColor => md::gl::SRC_COLOR,
        godray_model::BlendFactor::OneMinusSrcColor => md::gl::ONE_MINUS_SRC_COLOR,
        godray_model::BlendFactor::SrcAlpha => md::gl::SRC_ALPHA,
        godray_model::BlendFactor::OneMinusSrcAlpha => md::gl::ONE_MINUS_SRC_ALPHA,
        godray_model::BlendFactor::DstColor => md::gl::DST_COLOR,
        godray_model::BlendFactor::OneMinusDstColor => md::gl::ONE_MINUS_DST_COLOR,
        godray_model::BlendFactor::DstAlpha => md::gl::DST_ALPHA,
        godray_model::BlendFactor::OneMinusDstAlpha => md::gl::ONE_MINUS_DST_ALPHA,
        godray_model::BlendFactor::SrcAlphaSaturate => md::gl::SRC_ALPHA_SATURATE,
        godray_model::BlendFactor::ConstantColor => md::gl::CONSTANT_COLOR,
        godray_model::BlendFactor::OneMinusConstantColor => md::gl::ONE_MINUS_CONSTANT_COLOR,
        godray_model::BlendFactor::ConstantAlpha => md::gl::CONSTANT_ALPHA,
        godray_model::BlendFactor::OneMinusConstantAlpha => md::gl::ONE_MINUS_CONSTANT_ALPHA,
        godray_model::BlendFactor::Src1Color => md::gl::SRC1_COLOR,
        godray_model::BlendFactor::OneMinusSrc1Color => md::gl::ONE_MINUS_SRC1_COLOR,
        godray_model::BlendFactor::Src1Alpha => md::gl::SRC1_ALPHA,
        godray_model::BlendFactor::OneMinusSrc1Alpha => md::gl::ONE_MINUS_SRC1_ALPHA,
    }
}

fn blend_op_gl(op: godray_model::BlendOp) -> u32 {
    match op {
        godray_model::BlendOp::Add => md::gl::FUNC_ADD,
        godray_model::BlendOp::Subtract => md::gl::FUNC_SUBTRACT,
        godray_model::BlendOp::ReverseSubtract => md::gl::FUNC_REVERSE_SUBTRACT,
        godray_model::BlendOp::Min => md::gl::MIN,
        godray_model::BlendOp::Max => md::gl::MAX,
    }
}

fn stencil_op_gl(op: godray_model::StencilOp) -> u32 {
    match op {
        godray_model::StencilOp::Keep => md::gl::KEEP,
        godray_model::StencilOp::Zero => 0,
        godray_model::StencilOp::Replace => md::gl::REPLACE,
        godray_model::StencilOp::IncrementClamp => md::gl::INCR,
        godray_model::StencilOp::DecrementClamp => md::gl::DECR,
        godray_model::StencilOp::Invert => md::gl::INVERT,
        godray_model::StencilOp::IncrementWrap => md::gl::INCR_WRAP,
        godray_model::StencilOp::DecrementWrap => md::gl::DECR_WRAP,
    }
}

fn stencil_face_ops(face: godray_model::StencilFaceOverride) -> (u32, u32, u32) {
    (
        stencil_op_gl(face.fail),
        stencil_op_gl(face.zfail),
        stencil_op_gl(face.pass),
    )
}

fn logic_op_gl(op: godray_model::LogicOp) -> u32 {
    match op {
        godray_model::LogicOp::Clear => md::gl::CLEAR,
        godray_model::LogicOp::Set => md::gl::SET,
        godray_model::LogicOp::Copy => md::gl::COPY,
        godray_model::LogicOp::CopyInverted => md::gl::COPY_INVERTED,
        godray_model::LogicOp::NoOp => md::gl::NOOP,
        godray_model::LogicOp::Invert => md::gl::INVERT,
        godray_model::LogicOp::And => md::gl::AND,
        godray_model::LogicOp::AndReverse => md::gl::AND_REVERSE,
        godray_model::LogicOp::AndInverted => md::gl::AND_INVERTED,
        godray_model::LogicOp::Xor => md::gl::XOR,
        godray_model::LogicOp::Or => md::gl::OR,
        godray_model::LogicOp::Nor => md::gl::NOR,
        godray_model::LogicOp::Equivalent => md::gl::EQUIV,
        godray_model::LogicOp::OrReverse => md::gl::OR_REVERSE,
        godray_model::LogicOp::OrInverted => md::gl::OR_INVERTED,
        godray_model::LogicOp::Nand => md::gl::NAND,
    }
}

fn topology_gl(topology: godray_model::PrimitiveTopology) -> u32 {
    match topology {
        godray_model::PrimitiveTopology::PointList => md::gl::POINTS,
        godray_model::PrimitiveTopology::LineList => md::gl::LINES,
        godray_model::PrimitiveTopology::LineStrip => md::gl::LINE_STRIP,
        godray_model::PrimitiveTopology::TriangleList => md::gl::TRIANGLES,
        godray_model::PrimitiveTopology::TriangleStrip => md::gl::TRIANGLE_STRIP,
    }
}

unsafe fn apply_uniform(gl: &Gl, location: i32, kind: md::UniformKind, count: u32, data: &[u8]) {
    if location < 0 || data.is_empty() {
        return;
    }
    let c = count as i32;
    let floats = || data.as_ptr().cast::<f32>();
    let ints = || data.as_ptr().cast::<i32>();
    let uints = || data.as_ptr().cast::<u32>();
    unsafe {
        match kind {
            md::UniformKind::Float => (gl.uniform_1fv)(location, c, floats()),
            md::UniformKind::Float2 => (gl.uniform_2fv)(location, c, floats()),
            md::UniformKind::Float3 => (gl.uniform_3fv)(location, c, floats()),
            md::UniformKind::Float4 => (gl.uniform_4fv)(location, c, floats()),
            md::UniformKind::Int => (gl.uniform_1iv)(location, c, ints()),
            md::UniformKind::Int2 => (gl.uniform_2iv)(location, c, ints()),
            md::UniformKind::Int3 => (gl.uniform_3iv)(location, c, ints()),
            md::UniformKind::Int4 => (gl.uniform_4iv)(location, c, ints()),
            md::UniformKind::Uint => (gl.uniform_1uiv)(location, c, uints()),
            md::UniformKind::Uint2 => (gl.uniform_2uiv)(location, c, uints()),
            md::UniformKind::Uint3 => (gl.uniform_3uiv)(location, c, uints()),
            md::UniformKind::Uint4 => (gl.uniform_4uiv)(location, c, uints()),
            md::UniformKind::Matrix2 => (gl.uniform_matrix_2fv)(location, c, 0, floats()),
            md::UniformKind::Matrix3 => (gl.uniform_matrix_3fv)(location, c, 0, floats()),
            md::UniformKind::Matrix4 => (gl.uniform_matrix_4fv)(location, c, 0, floats()),
            md::UniformKind::Matrix2x3 => (gl.uniform_matrix_2x3fv)(location, c, 0, floats()),
            md::UniformKind::Matrix2x4 => (gl.uniform_matrix_2x4fv)(location, c, 0, floats()),
            md::UniformKind::Matrix3x2 => (gl.uniform_matrix_3x2fv)(location, c, 0, floats()),
            md::UniformKind::Matrix3x4 => (gl.uniform_matrix_3x4fv)(location, c, 0, floats()),
            md::UniformKind::Matrix4x2 => (gl.uniform_matrix_4x2fv)(location, c, 0, floats()),
            md::UniformKind::Matrix4x3 => (gl.uniform_matrix_4x3fv)(location, c, 0, floats()),
        }
    }
}

fn discard_fragment_source(source: &[u8]) -> Option<Vec<u8>> {
    let text = std::str::from_utf8(source).ok()?;
    let mut offset = 0usize;
    let mut version_end = None;
    for line in text.split_inclusive('\n') {
        let next = offset + line.len();
        if line.trim_start().starts_with("#version") {
            version_end = Some(next);
            break;
        }
        offset = next;
    }
    let version_end = version_end?;
    let mut out = String::with_capacity(text.len() + 320);
    out.push_str(&text[..version_end]);
    if !out.ends_with('\n') {
        out.push('\n');
    }
    out.push_str("#extension GL_ARB_shader_image_load_store : require\n");
    out.push_str("layout(early_fragment_tests) in;\n");
    out.push_str("#define main godray_overdraw_original_main\n");
    out.push_str(&text[version_end..]);
    if !out.ends_with('\n') {
        out.push('\n');
    }
    out.push_str(
        "#undef main\n\
         layout(r32ui) uniform highp uimage2D godray_overdraw_image;\n\
         void main() {\n\
             godray_overdraw_original_main();\n\
             imageAtomicAdd(godray_overdraw_image, ivec2(gl_FragCoord.xy), 1u);\n\
         }\n",
    );
    Some(out.into_bytes())
}

fn compile_shader_source(
    gl: &Gl,
    engine: &Engine,
    kind: u32,
    source: &[u8],
    what: &str,
) -> Result<u32, Error> {
    let shader = unsafe { (gl.create_shader)(kind) };
    let pointer = source.as_ptr().cast::<i8>();
    let length = source.len() as i32;
    unsafe {
        (gl.shader_source)(shader, 1, &pointer, &length);
        (gl.compile_shader)(shader);
    }
    let mut compiled = 0i32;
    unsafe { (gl.get_shaderiv)(shader, md::gl::COMPILE_STATUS, &mut compiled) };
    if compiled == 0 {
        let log = engine.shader_log(shader);
        unsafe { (gl.delete_shader)(shader) };
        return Err(opengl_error(format!(
            "OpenGL {what} shader failed to compile: {log}"
        )));
    }
    Ok(shader)
}

fn compile_overdraw_fragment(gl: &Gl, engine: &Engine, source: &[u8]) -> Result<u32, Error> {
    compile_shader_source(gl, engine, md::gl::FRAGMENT_SHADER, source, "overdraw")
}

fn export_vertex_source(source: &[u8]) -> Option<Vec<u8>> {
    let text = std::str::from_utf8(source).ok()?;
    let mut offset = 0usize;
    let mut version_end = None;
    for line in text.split_inclusive('\n') {
        let next = offset + line.len();
        if line.trim_start().starts_with("#version") {
            version_end = Some(next);
            break;
        }
        offset = next;
    }
    let version_end = version_end?;
    let mut out = String::with_capacity(text.len() + 320);
    out.push_str(&text[..version_end]);
    if !out.ends_with('\n') {
        out.push('\n');
    }
    out.push_str("#define main godray_export_original_main\n");
    out.push_str(&text[version_end..]);
    if !out.ends_with('\n') {
        out.push('\n');
    }
    out.push_str(
        "#undef main\n\
         out vec4 godray_export_position;\n\
         void main() {\n\
             godray_export_original_main();\n\
             godray_export_position = gl_Position;\n\
         }\n",
    );
    Some(out.into_bytes())
}

fn read_gl_buffer(gl: &Gl, name: u32, offset: u64, size: usize) -> Result<Vec<u8>, Error> {
    let mut previous = 0i32;
    unsafe { (gl.get_integerv)(md::gl::COPY_READ_BUFFER_BINDING, &mut previous) };
    let mut data = vec![0u8; size];
    unsafe {
        (gl.bind_buffer)(md::gl::COPY_READ_BUFFER, name);
        (gl.get_buffer_sub_data)(
            md::gl::COPY_READ_BUFFER,
            offset as isize,
            size as isize,
            data.as_mut_ptr().cast(),
        );
        (gl.bind_buffer)(md::gl::COPY_READ_BUFFER, previous as u32);
    }
    if let Some(error) = gl_error(gl) {
        return Err(opengl_error(format!(
            "OpenGL geometry export buffer read failed with glGetError 0x{error:x}"
        )));
    }
    Ok(data)
}

fn read_indirect_parameters(
    gl: &Gl,
    engine: &Engine,
    buffer: ObjectId,
    offset: u64,
    indexed: bool,
) -> Result<(u32, u32, u32, i32, u32), Error> {
    let name = engine.buffer_name(buffer);
    if name == 0 {
        return Err(opengl_error(
            "OpenGL geometry export indirect buffer is not live",
        ));
    }
    let size = if indexed { 20 } else { 16 };
    let data = read_gl_buffer(gl, name, offset, size)?;
    let word = |slot: usize| -> u32 {
        let start = slot * 4;
        u32::from_le_bytes([
            data[start],
            data[start + 1],
            data[start + 2],
            data[start + 3],
        ])
    };
    if indexed {
        Ok((word(0), word(1), word(2), word(3) as i32, word(4)))
    } else {
        Ok((word(0), word(1), word(2), 0, word(3)))
    }
}

fn decode_indices(gl: &Gl, kind: u32, bytes: &[u8], count: u32) -> Result<Vec<u32>, Error> {
    let width = match kind {
        md::gl::UNSIGNED_BYTE => 1usize,
        md::gl::UNSIGNED_SHORT => 2usize,
        md::gl::UNSIGNED_INT => 4usize,
        other => {
            return Err(opengl_error(format!(
                "OpenGL geometry export does not support index type 0x{other:x}"
            )));
        }
    };
    let needed = count as usize * width;
    if bytes.len() < needed {
        return Err(opengl_error(
            "OpenGL geometry export index data is truncated",
        ));
    }
    let mut indices = Vec::with_capacity(count as usize);
    for index in 0..count as usize {
        let start = index * width;
        let value = match width {
            1 => u32::from(bytes[start]),
            2 => u32::from(u16::from_le_bytes([bytes[start], bytes[start + 1]])),
            _ => u32::from_le_bytes([
                bytes[start],
                bytes[start + 1],
                bytes[start + 2],
                bytes[start + 3],
            ]),
        };
        indices.push(value);
    }
    let _ = gl;
    Ok(indices)
}

fn restart_index(gl: &Gl, kind: u32) -> Option<u32> {
    let fixed = unsafe { (gl.is_enabled)(md::gl::PRIMITIVE_RESTART_FIXED_INDEX) != 0 };
    if fixed {
        return Some(match kind {
            md::gl::UNSIGNED_BYTE => u32::from(u8::MAX),
            md::gl::UNSIGNED_SHORT => u32::from(u16::MAX),
            _ => u32::MAX,
        });
    }
    let enabled = unsafe { (gl.is_enabled)(md::gl::PRIMITIVE_RESTART) != 0 };
    if !enabled {
        return None;
    }
    let mut value = 0i32;
    unsafe { (gl.get_integerv)(md::gl::PRIMITIVE_RESTART_INDEX, &mut value) };
    Some(value as u32)
}

fn tf_primitive_mode(mode: u32) -> Result<u32, Error> {
    Ok(match mode {
        md::gl::POINTS => md::gl::POINTS,
        md::gl::LINES | md::gl::LINE_STRIP | md::gl::LINE_LOOP => md::gl::LINES,
        md::gl::TRIANGLES | md::gl::TRIANGLE_STRIP | md::gl::TRIANGLE_FAN => md::gl::TRIANGLES,
        md::gl::LINES_ADJACENCY | md::gl::LINE_STRIP_ADJACENCY => md::gl::LINES_ADJACENCY,
        md::gl::TRIANGLES_ADJACENCY | md::gl::TRIANGLE_STRIP_ADJACENCY => {
            md::gl::TRIANGLES_ADJACENCY
        }
        md::gl::PATCHES => md::gl::PATCHES,
        other => {
            return Err(opengl_error(format!(
                "OpenGL geometry export does not support topology 0x{other:x}"
            )));
        }
    })
}

fn push_primitive(
    out: &mut Vec<crate::ExportPrimitive>,
    kind: crate::ExportPrimitiveKind,
    vertices: &[u32],
) {
    out.push(crate::ExportPrimitive {
        kind,
        vertices: vertices.to_vec(),
    });
}

fn build_primitives(
    mode: u32,
    segments: &[Vec<u32>],
) -> Result<Vec<crate::ExportPrimitive>, Error> {
    use crate::ExportPrimitiveKind::{Line, Point, Triangle};
    let mut out = Vec::new();
    for segment in segments {
        match mode {
            md::gl::POINTS => {
                for vertex in segment {
                    push_primitive(&mut out, Point, &[*vertex]);
                }
            }
            md::gl::LINES => {
                for corner in segment.as_chunks::<2>().0 {
                    push_primitive(&mut out, Line, corner);
                }
            }
            md::gl::LINE_STRIP => {
                for pair in segment.windows(2) {
                    push_primitive(&mut out, Line, pair);
                }
            }
            md::gl::LINE_LOOP => {
                for pair in segment.windows(2) {
                    push_primitive(&mut out, Line, pair);
                }
                if segment.len() > 2 {
                    push_primitive(&mut out, Line, &[segment[segment.len() - 1], segment[0]]);
                }
            }
            md::gl::TRIANGLES => {
                for corner in segment.as_chunks::<3>().0 {
                    push_primitive(&mut out, Triangle, corner);
                }
            }
            md::gl::TRIANGLE_STRIP => {
                for (index, corner) in segment.windows(3).enumerate() {
                    if index % 2 == 0 {
                        push_primitive(&mut out, Triangle, corner);
                    } else {
                        push_primitive(&mut out, Triangle, &[corner[1], corner[0], corner[2]]);
                    }
                }
            }
            md::gl::TRIANGLE_FAN => {
                if segment.len() > 2 {
                    for index in 1..segment.len() - 1 {
                        push_primitive(
                            &mut out,
                            Triangle,
                            &[segment[0], segment[index], segment[index + 1]],
                        );
                    }
                }
            }
            md::gl::LINES_ADJACENCY | md::gl::LINE_STRIP_ADJACENCY => {
                return Err(opengl_error(
                    "OpenGL geometry export does not support line adjacency topology",
                ));
            }
            md::gl::TRIANGLES_ADJACENCY | md::gl::TRIANGLE_STRIP_ADJACENCY => {
                return Err(opengl_error(
                    "OpenGL geometry export does not support triangle adjacency topology",
                ));
            }
            md::gl::PATCHES => {
                return Err(opengl_error(
                    "OpenGL geometry export does not support patch topology",
                ));
            }
            other => {
                return Err(opengl_error(format!(
                    "OpenGL geometry export does not support topology 0x{other:x}"
                )));
            }
        }
    }
    Ok(out)
}

pub fn export_mesh(
    capture: &Capture,
    frame: u32,
    event: u32,
    instance: u32,
    validate: bool,
) -> Result<crate::ExportedMesh, Error> {
    let entry = capture.check_replayable(frame)?;
    let command = event
        .checked_sub(1)
        .and_then(|index| entry.commands.get(index as usize))
        .ok_or_else(|| opengl_error(format!("event {event} is missing")))?;
    if !matches!(
        command,
        md::Command::DrawArrays { .. }
            | md::Command::DrawElements { .. }
            | md::Command::DrawArraysIndirect { .. }
            | md::Command::DrawElementsIndirect { .. }
    ) {
        return Err(opengl_error(format!(
            "event {event} is not an OpenGL draw that geometry can export"
        )));
    }
    let _window = WindowContext::create(
        256,
        256,
        requested_context(capture),
        requested_pixel_format(capture),
    )?;
    let gl = unsafe { Gl::load(_window.module_ptr()).map_err(opengl_error)? };
    let mut engine = Engine::new(capture, frame, gl, (256, 256))?;
    drain_errors(&gl);
    let mut validation = ValidationReport::default();
    let mut tracked_program = ObjectId::NONE;
    let mut uniforms: BTreeMap<(ObjectId, i32), (md::UniformKind, u32, Vec<u8>)> = BTreeMap::new();
    let mut block_bindings: BTreeMap<(ObjectId, u32), u32> = BTreeMap::new();
    for (index, current) in entry.commands.iter().take(event as usize - 1).enumerate() {
        match current {
            md::Command::UseProgram { program } => tracked_program = *program,
            md::Command::Uniform {
                program,
                location,
                kind,
                count,
                data,
            } => {
                uniforms.insert((*program, *location), (*kind, *count, data.clone()));
            }
            md::Command::UniformBlockBinding {
                program,
                index,
                binding,
            } => {
                block_bindings.insert((*program, *index), *binding);
            }
            _ => {}
        }
        engine.current_event = index as u32 + 1;
        engine.execute(current, validate.then_some(&mut validation))?;
    }
    let mut program_name = 0i32;
    unsafe { (gl.get_integerv)(md::gl::CURRENT_PROGRAM, &mut program_name) };
    if program_name == 0 {
        return Err(opengl_error(
            "OpenGL geometry export requires a bound shader program",
        ));
    }
    let program_name = program_name as u32;
    let program_id =
        if !tracked_program.is_none() && engine.program_name(tracked_program) == program_name {
            tracked_program
        } else {
            engine
                .program
                .iter()
                .find_map(|(id, &name)| (name == program_name).then_some(*id))
                .ok_or_else(|| {
                    opengl_error("OpenGL geometry export could not resolve the bound program")
                })?
        };
    let info = capture
        .programs
        .get(&program_id)
        .ok_or_else(|| opengl_error("OpenGL geometry export is missing the bound program layout"))?
        .clone();
    let mut vertex_source = None;
    for shader_id in &info.shaders {
        let Some(record) = capture.shaders.get(shader_id) else {
            continue;
        };
        if record.stage == md::ShaderStage::Vertex && !record.source.is_empty() {
            vertex_source = Some(record.source.clone());
            break;
        }
    }
    let vertex_source = vertex_source.ok_or_else(|| {
        opengl_error(
            "OpenGL geometry export requires captured vertex shader source because this program has no attached stages",
        )
    })?;
    let wrapped = export_vertex_source(&vertex_source).ok_or_else(|| {
        opengl_error("OpenGL geometry export vertex shader has no #version directive")
    })?;
    let export_program = unsafe { (gl.create_program)() };
    let wrapped_shader = compile_shader_source(
        &gl,
        &engine,
        md::gl::VERTEX_SHADER,
        &wrapped,
        "geometry export vertex",
    )?;
    unsafe { (gl.attach_shader)(export_program, wrapped_shader) };
    for shader_id in &info.shaders {
        let Some(record) = capture.shaders.get(shader_id) else {
            continue;
        };
        if record.stage == md::ShaderStage::Vertex {
            continue;
        }
        if record.source.is_empty() {
            return Err(opengl_error(
                "OpenGL geometry export requires captured shader sources for every stage",
            ));
        }
        let shader = compile_shader_source(
            &gl,
            &engine,
            shader_stage_gl(record.stage),
            &record.source,
            "geometry export",
        )?;
        unsafe { (gl.attach_shader)(export_program, shader) };
    }
    for attribute in &info.attributes {
        if attribute.location < 0 {
            continue;
        }
        if let Ok(text) = CString::new(attribute.name.as_str()) {
            unsafe {
                (gl.bind_attrib_location)(export_program, attribute.location as u32, text.as_ptr());
            }
        }
    }
    for (name, location) in &info.attribute_bindings {
        if let Ok(text) = CString::new(name.as_str()) {
            unsafe { (gl.bind_attrib_location)(export_program, *location, text.as_ptr()) };
        }
    }
    let varying = CString::new("godray_export_position").expect("constant varying name");
    let varyings = [varying.as_ptr()];
    unsafe {
        (gl.transform_feedback_varyings)(
            export_program,
            1,
            varyings.as_ptr(),
            md::gl::INTERLEAVED_ATTRIBS,
        );
        (gl.link_program)(export_program);
    }
    let mut linked = 0i32;
    unsafe { (gl.get_programiv)(export_program, md::gl::LINK_STATUS, &mut linked) };
    if linked == 0 {
        let log = engine.program_log(export_program);
        return Err(opengl_error(format!(
            "OpenGL geometry export program failed to link: {log}"
        )));
    }
    for (index, block) in info.uniform_blocks.iter().enumerate() {
        let binding = block_bindings
            .get(&(program_id, index as u32))
            .copied()
            .unwrap_or(block.binding);
        if let Ok(text) = CString::new(block.name.as_str()) {
            let block_index =
                unsafe { (gl.get_uniform_block_index)(export_program, text.as_ptr()) };
            if block_index != u32::MAX {
                unsafe { (gl.uniform_block_binding)(export_program, block_index, binding) };
            }
        }
    }
    let uniform_names: BTreeMap<i32, String> = info
        .uniforms
        .iter()
        .map(|uniform| (uniform.location, uniform.name.clone()))
        .collect();
    unsafe { (gl.use_program)(export_program) };
    for ((program, location), (kind, count, data)) in &uniforms {
        if *program != program_id {
            continue;
        }
        let Some(name) = uniform_names.get(location) else {
            continue;
        };
        let Ok(text) = CString::new(name.as_str()) else {
            continue;
        };
        let current = unsafe { (gl.get_uniform_location)(export_program, text.as_ptr()) };
        if current >= 0 {
            unsafe { apply_uniform(&gl, current, *kind, *count, data) };
        }
    }
    let (
        mode,
        indexed,
        indirect,
        count,
        instances,
        first,
        base_vertex,
        base_instance,
        index_source,
        index_kind,
        index_first,
    );
    match command {
        md::Command::DrawArrays {
            mode: m,
            first: f,
            count: c,
            instance_count,
            base_instance: bi,
            ..
        } => {
            mode = *m;
            indexed = false;
            indirect = false;
            count = *c;
            instances = *instance_count;
            first = u32::try_from(*f).map_err(|_| {
                opengl_error(format!("event {event} draws from negative vertex {f}"))
            })?;
            base_vertex = 0;
            base_instance = *bi;
            index_source = md::DrawIndices::Buffer { offset: 0 };
            index_kind = 0;
            index_first = 0;
        }
        md::Command::DrawElements {
            mode: m,
            count: c,
            kind,
            indices,
            instance_count,
            base_vertex: bv,
            base_instance: bi,
            ..
        } => {
            mode = *m;
            indexed = true;
            indirect = false;
            count = *c;
            instances = *instance_count;
            first = 0;
            base_vertex = *bv;
            base_instance = *bi;
            index_source = indices.clone();
            index_kind = *kind;
            index_first = 0;
        }
        md::Command::DrawArraysIndirect {
            mode: m,
            buffer,
            offset,
            count: draws,
        } => {
            if *draws != 1 {
                return Err(opengl_error(
                    "OpenGL geometry export does not support multi-draw indirect calls",
                ));
            }
            let params = read_indirect_parameters(&gl, &engine, *buffer, *offset, false)?;
            mode = *m;
            indexed = false;
            indirect = true;
            count = params.0;
            instances = params.1;
            first = params.2;
            base_vertex = params.3;
            base_instance = params.4;
            index_source = md::DrawIndices::Buffer { offset: 0 };
            index_kind = 0;
            index_first = 0;
        }
        md::Command::DrawElementsIndirect {
            mode: m,
            kind,
            buffer,
            offset,
            count: draws,
        } => {
            if *draws != 1 {
                return Err(opengl_error(
                    "OpenGL geometry export does not support multi-draw indirect calls",
                ));
            }
            let params = read_indirect_parameters(&gl, &engine, *buffer, *offset, true)?;
            mode = *m;
            indexed = true;
            indirect = true;
            count = params.0;
            instances = params.1;
            first = 0;
            base_vertex = params.3;
            base_instance = params.4;
            index_source = md::DrawIndices::Buffer { offset: 0 };
            index_kind = *kind;
            index_first = params.2;
        }
        _ => unreachable!("draw command checked above"),
    }
    if instances == 0 || count == 0 {
        return Err(opengl_error(format!("event {event} draws no vertices")));
    }
    if instance >= instances {
        return Err(opengl_error(format!(
            "event {event} draws {instances} instance(s); pass --instance with a value below {instances}"
        )));
    }
    let mut segments: Vec<Vec<u32>> = Vec::new();
    let rows_per_instance = if indexed {
        let width = match index_kind {
            md::gl::UNSIGNED_BYTE => 1u64,
            md::gl::UNSIGNED_SHORT => 2u64,
            md::gl::UNSIGNED_INT => 4u64,
            other => {
                return Err(opengl_error(format!(
                    "OpenGL geometry export does not support index type 0x{other:x}"
                )));
            }
        };
        let byte_start = match &index_source {
            md::DrawIndices::Buffer { offset } => *offset + u64::from(index_first) * width,
            md::DrawIndices::Client(_) => u64::from(index_first) * width,
        };
        let byte_len = count as usize * width as usize;
        let raw_indices = match &index_source {
            md::DrawIndices::Buffer { .. } => {
                let mut binding = 0i32;
                unsafe {
                    (gl.get_integerv)(md::gl::ELEMENT_ARRAY_BUFFER_BINDING, &mut binding);
                }
                if binding == 0 {
                    return Err(opengl_error(
                        "OpenGL geometry export has no element array buffer",
                    ));
                }
                read_gl_buffer(&gl, binding as u32, byte_start, byte_len)?
            }
            md::DrawIndices::Client(data) => {
                let start = usize::try_from(byte_start).map_err(|_| {
                    opengl_error("OpenGL geometry export client index offset overflows")
                })?;
                let end = start.checked_add(byte_len).ok_or_else(|| {
                    opengl_error("OpenGL geometry export client index range overflows")
                })?;
                data.get(start..end)
                    .ok_or_else(|| {
                        opengl_error("OpenGL geometry export client indices are truncated")
                    })?
                    .to_vec()
            }
        };
        let indices = decode_indices(&gl, index_kind, &raw_indices, count)?;
        let restart = restart_index(&gl, index_kind);
        let mut current = Vec::new();
        let mut row = 0u32;
        for index in indices {
            if Some(index) == restart {
                if !current.is_empty() {
                    segments.push(std::mem::take(&mut current));
                }
                continue;
            }
            current.push(row);
            row += 1;
        }
        if !current.is_empty() {
            segments.push(current);
        }
        row
    } else {
        let mut current = Vec::with_capacity(count as usize);
        for row in 0..count {
            current.push(row);
        }
        segments.push(current);
        count
    };
    let _ = (first, base_vertex, base_instance);
    let primitives = build_primitives(mode, &segments)?;
    let tf_mode = tf_primitive_mode(mode)?;
    let total_rows = rows_per_instance as usize * instances as usize;
    let byte_size = total_rows.checked_mul(16).ok_or_else(|| {
        opengl_error("OpenGL geometry export transform feedback buffer overflows")
    })?;
    let mut tf_buffer = 0u32;
    unsafe { (gl.gen_buffers)(1, &mut tf_buffer) };
    if tf_buffer == 0 {
        return Err(opengl_error(
            "OpenGL geometry export could not create a buffer",
        ));
    }
    let mut previous_tf_binding = 0i32;
    unsafe {
        (gl.get_integerv)(
            md::gl::TRANSFORM_FEEDBACK_BUFFER_BINDING,
            &mut previous_tf_binding,
        );
        (gl.bind_buffer)(md::gl::TRANSFORM_FEEDBACK_BUFFER, tf_buffer);
        (gl.buffer_data)(
            md::gl::TRANSFORM_FEEDBACK_BUFFER,
            byte_size as isize,
            std::ptr::null(),
            md::gl::STREAM_COPY,
        );
        (gl.bind_buffer)(md::gl::TRANSFORM_FEEDBACK_BUFFER, 0);
        (gl.bind_buffer_base)(md::gl::TRANSFORM_FEEDBACK_BUFFER, 0, tf_buffer);
    }
    let discard_was_enabled = unsafe { (gl.is_enabled)(md::gl::RASTERIZER_DISCARD) != 0 };
    if !discard_was_enabled {
        unsafe { (gl.enable)(md::gl::RASTERIZER_DISCARD) };
    }
    engine.current_event = event;
    unsafe { (gl.begin_transform_feedback)(tf_mode) };
    let outcome = engine.execute(command, validate.then_some(&mut validation));
    unsafe {
        (gl.end_transform_feedback)();
        if !discard_was_enabled {
            (gl.disable)(md::gl::RASTERIZER_DISCARD);
        }
        (gl.bind_buffer_base)(md::gl::TRANSFORM_FEEDBACK_BUFFER, 0, 0);
        (gl.bind_buffer)(
            md::gl::TRANSFORM_FEEDBACK_BUFFER,
            previous_tf_binding as u32,
        );
    }
    outcome?;
    unsafe { (gl.finish)() };
    if let Some(error) = gl_error(&gl) {
        return Err(opengl_error(format!(
            "OpenGL geometry export draw failed with glGetError 0x{error:x}"
        )));
    }
    let raw = read_gl_buffer(&gl, tf_buffer, 0, byte_size)?;
    let mut all = Vec::with_capacity(total_rows);
    for row in raw.as_chunks::<16>().0 {
        let component = |offset: usize| {
            f32::from_le_bytes([
                row[offset],
                row[offset + 1],
                row[offset + 2],
                row[offset + 3],
            ])
        };
        all.push([component(0), component(4), component(8), component(12)]);
    }
    let per_instance = rows_per_instance as usize;
    let begin = instance as usize * per_instance;
    let positions = all[begin..begin + per_instance].to_vec();
    if validate && validation.errors > 0 {
        let detail = validation.messages.first().cloned().unwrap_or_default();
        return Err(opengl_error(format!(
            "OpenGL geometry export validation reported {} error(s): {detail}",
            validation.errors
        )));
    }
    Ok(crate::ExportedMesh {
        instance,
        instances,
        vertices: rows_per_instance,
        positions,
        primitives,
        indexed,
        indirect,
    })
}

pub fn overdraw(
    capture: &Capture,
    frame: u32,
    event: u32,
    width: u32,
    height: u32,
    validate: bool,
) -> Result<godray_model::OverdrawSamples, Error> {
    let entry = capture.check_replayable(frame)?;
    let command = event
        .checked_sub(1)
        .and_then(|index| entry.commands.get(index as usize))
        .ok_or_else(|| opengl_error(format!("event {event} is missing")))?;
    if !matches!(
        command,
        md::Command::DrawArrays { .. } | md::Command::DrawElements { .. }
    ) {
        return Err(opengl_error(format!(
            "event {event} is not an OpenGL draw that overdraw can analyze"
        )));
    }
    let width = width.max(1);
    let height = height.max(1);
    let _window = WindowContext::create(
        width,
        height,
        requested_context(capture),
        requested_pixel_format(capture),
    )?;
    let gl = unsafe { Gl::load(_window.module_ptr()).map_err(opengl_error)? };
    let mut engine = Engine::new(capture, frame, gl, (width, height))?;
    drain_errors(&gl);
    let mut validation = ValidationReport::default();
    let mut uniforms: BTreeMap<(ObjectId, i32), (md::UniformKind, u32, Vec<u8>)> = BTreeMap::new();
    let mut tracked_program = ObjectId::NONE;
    for (index, current) in entry.commands.iter().take(event as usize - 1).enumerate() {
        match current {
            md::Command::UseProgram { program } => tracked_program = *program,
            md::Command::Uniform {
                program,
                location,
                kind,
                count,
                data,
            } => {
                uniforms.insert((*program, *location), (*kind, *count, data.clone()));
            }
            _ => {}
        }
        engine.current_event = index as u32 + 1;
        engine.execute(current, validate.then_some(&mut validation))?;
    }
    let gl_error_now = |gl: &Gl| -> Result<(), Error> {
        let error = gl_error(gl);
        if error.is_some() {
            return Err(opengl_error(format!(
                "OpenGL overdraw setup failed with glGetError 0x{:x}",
                error.unwrap_or(0)
            )));
        }
        Ok(())
    };
    let mut program_name = 0i32;
    unsafe { (gl.get_integerv)(md::gl::CURRENT_PROGRAM, &mut program_name) };
    if program_name == 0 {
        return Err(opengl_error(
            "OpenGL overdraw requires a bound shader program",
        ));
    }
    let program_name = program_name as u32;
    let program_id = if !tracked_program.is_none()
        && engine.program_name(tracked_program) == program_name
    {
        tracked_program
    } else {
        engine
            .program
            .iter()
            .find_map(|(id, &name)| (name == program_name).then_some(*id))
            .ok_or_else(|| opengl_error("OpenGL overdraw could not resolve the bound program"))?
    };
    let info = capture
        .programs
        .get(&program_id)
        .ok_or_else(|| opengl_error("OpenGL overdraw is missing the bound program layout"))?
        .clone();
    let mut attached_count = 0i32;
    unsafe { (gl.get_programiv)(program_name, md::gl::ATTACHED_SHADERS, &mut attached_count) };
    let mut attached = vec![0u32; attached_count.max(0) as usize];
    let mut written = 0i32;
    if attached_count > 0 {
        unsafe {
            (gl.get_attached_shaders)(
                program_name,
                attached_count,
                &mut written,
                attached.as_mut_ptr(),
            );
        }
        attached.truncate(written.max(0) as usize);
    }
    let mut attached_fragments = Vec::new();
    let mut has_non_fragment = false;
    for &shader in &attached {
        let mut kind = 0i32;
        unsafe { (gl.get_shaderiv)(shader, md::gl::SHADER_TYPE, &mut kind) };
        if kind as u32 == md::gl::FRAGMENT_SHADER {
            attached_fragments.push(shader);
        } else {
            has_non_fragment = true;
        }
    }
    if !has_non_fragment {
        for shader_id in &info.shaders {
            let Some(record) = capture.shaders.get(shader_id) else {
                continue;
            };
            if record.stage == md::ShaderStage::Fragment {
                continue;
            }
            let name = engine.shader_name(*shader_id);
            if name != 0 {
                unsafe { (gl.attach_shader)(program_name, name) };
                has_non_fragment = true;
            }
        }
    }
    let stencil_fallback = !has_non_fragment && attached.is_empty() && info.shaders.is_empty();
    if !has_non_fragment && !stencil_fallback {
        return Err(opengl_error(
            "OpenGL overdraw could not resolve non-fragment stages of the bound program",
        ));
    }
    let mut instrumented = false;
    let mut counter_texture = 0u32;
    if !stencil_fallback {
        for shader in attached_fragments {
            unsafe { (gl.detach_shader)(program_name, shader) };
        }
        let discard_source = info.shaders.iter().find_map(|shader_id| {
            let record = capture.shaders.get(shader_id)?;
            (record.stage == md::ShaderStage::Fragment
                && record.source.windows(7).any(|window| window == b"discard"))
            .then(|| discard_fragment_source(&record.source))
            .flatten()
        });
        let simple_source = b"#version 330\nlayout(location = 0) out vec4 frag_color;\nvoid main() {\n    frag_color = vec4(1.0, 0.0, 0.0, 0.0);\n}\n";
        instrumented = discard_source.is_some();
        let mut fragment = match discard_source.as_deref() {
            Some(source) => match compile_overdraw_fragment(&gl, &engine, source) {
                Ok(fragment) => fragment,
                Err(_) => {
                    instrumented = false;
                    compile_overdraw_fragment(&gl, &engine, simple_source)?
                }
            },
            None => compile_overdraw_fragment(&gl, &engine, simple_source)?,
        };
        unsafe { (gl.attach_shader)(program_name, fragment) };
        for attribute in &info.attributes {
            if attribute.location < 0 {
                continue;
            }
            if let Ok(text) = CString::new(attribute.name.as_str()) {
                unsafe {
                    (gl.bind_attrib_location)(
                        program_name,
                        attribute.location as u32,
                        text.as_ptr(),
                    );
                }
            }
        }
        for (name, location) in &info.attribute_bindings {
            if let Ok(text) = CString::new(name.as_str()) {
                unsafe { (gl.bind_attrib_location)(program_name, *location, text.as_ptr()) };
            }
        }
        if !info.transform_feedback_varyings.is_empty() {
            let texts: Vec<CString> = info
                .transform_feedback_varyings
                .iter()
                .filter_map(|name| CString::new(name.as_str()).ok())
                .collect();
            let pointers: Vec<*const i8> = texts.iter().map(|text| text.as_ptr()).collect();
            let mode = if info.transform_feedback_mode == 0 {
                md::gl::INTERLEAVED_ATTRIBS
            } else {
                info.transform_feedback_mode
            };
            unsafe {
                (gl.transform_feedback_varyings)(
                    program_name,
                    pointers.len() as i32,
                    pointers.as_ptr(),
                    mode,
                );
            }
        }
        unsafe { (gl.link_program)(program_name) };
        let mut linked = 0i32;
        unsafe { (gl.get_programiv)(program_name, md::gl::LINK_STATUS, &mut linked) };
        if linked == 0 && instrumented {
            unsafe {
                (gl.detach_shader)(program_name, fragment);
                (gl.delete_shader)(fragment);
            }
            fragment = compile_overdraw_fragment(&gl, &engine, simple_source)?;
            unsafe {
                (gl.attach_shader)(program_name, fragment);
                (gl.link_program)(program_name);
                (gl.get_programiv)(program_name, md::gl::LINK_STATUS, &mut linked);
            }
            instrumented = false;
        }
        if linked == 0 {
            let log = engine.program_log(program_name);
            return Err(opengl_error(format!(
                "OpenGL overdraw program failed to link: {log}"
            )));
        }
        for (index, block) in info.uniform_blocks.iter().enumerate() {
            unsafe {
                (gl.uniform_block_binding)(program_name, index as u32, block.binding);
            }
        }
        let uniform_names: BTreeMap<i32, String> = info
            .uniforms
            .iter()
            .map(|uniform| (uniform.location, uniform.name.clone()))
            .collect();
        unsafe { (gl.use_program)(program_name) };
        for ((program, location), (kind, count, data)) in &uniforms {
            if *program != program_id {
                continue;
            }
            let Some(name) = uniform_names.get(location) else {
                continue;
            };
            let Ok(text) = CString::new(name.as_str()) else {
                continue;
            };
            let current = unsafe { (gl.get_uniform_location)(program_name, text.as_ptr()) };
            if current >= 0 {
                unsafe { apply_uniform(&gl, current, *kind, *count, data) };
            }
        }
    }
    if instrumented {
        let mut max_image_units = 0i32;
        unsafe { (gl.get_integerv)(0x8F38, &mut max_image_units) };
        if max_image_units <= 0 {
            return Err(opengl_error(
                "OpenGL overdraw shader image counters are unavailable",
            ));
        }
        let image_unit = max_image_units - 1;
        let uniform = CString::new("godray_overdraw_image").expect("constant uniform name");
        let location = unsafe { (gl.get_uniform_location)(program_name, uniform.as_ptr()) };
        if location < 0 {
            return Err(opengl_error(
                "OpenGL overdraw shader image counter uniform is missing",
            ));
        }
        unsafe { (gl.uniform_1iv)(location, 1, &image_unit) };
        let pixels = (width as usize) * (height as usize);
        let zeros = vec![0u32; pixels];
        let mut previous = 0i32;
        unsafe {
            (gl.get_integerv)(md::gl::TEXTURE_BINDING_2D, &mut previous);
            (gl.gen_textures)(1, &mut counter_texture);
            (gl.bind_texture)(md::gl::TEXTURE_2D, counter_texture);
            (gl.tex_storage_2d)(
                md::gl::TEXTURE_2D,
                1,
                md::gl::R32UI,
                width as i32,
                height as i32,
            );
            (gl.pixel_store_i)(md::gl::UNPACK_ALIGNMENT, 4);
            (gl.tex_sub_image_2d)(
                md::gl::TEXTURE_2D,
                0,
                0,
                0,
                width as i32,
                height as i32,
                md::gl::RED_INTEGER,
                md::gl::UNSIGNED_INT,
                zeros.as_ptr().cast(),
            );
            (gl.bind_texture)(md::gl::TEXTURE_2D, previous as u32);
            (gl.bind_image_texture)(
                image_unit as u32,
                counter_texture,
                0,
                0,
                0,
                md::gl::WRITE_ONLY,
                md::gl::R32UI,
            );
        }
    }
    if let Some(error) = gl_error(&gl) {
        return Err(opengl_error(format!(
            "OpenGL overdraw program setup failed with glGetError 0x{error:x}"
        )));
    }
    let mut original_fbo = 0i32;
    unsafe { (gl.get_integerv)(md::gl::DRAW_FRAMEBUFFER_BINDING, &mut original_fbo) };
    let default_framebuffer = original_fbo == 0;
    let depth_attachment = if default_framebuffer {
        ProbeAttachment::None
    } else {
        query_attachment(&gl, md::gl::DEPTH_ATTACHMENT)
    };
    let stencil_attachment = if default_framebuffer {
        ProbeAttachment::None
    } else {
        query_attachment(&gl, md::gl::STENCIL_ATTACHMENT)
    };
    let mut probe_texture = 0u32;
    unsafe {
        (gl.gen_textures)(1, &mut probe_texture);
        (gl.bind_texture)(md::gl::TEXTURE_2D, probe_texture);
        (gl.tex_parameter_i)(
            md::gl::TEXTURE_2D,
            md::gl::TEXTURE_MIN_FILTER,
            md::gl::NEAREST as i32,
        );
        (gl.tex_parameter_i)(
            md::gl::TEXTURE_2D,
            md::gl::TEXTURE_MAG_FILTER,
            md::gl::NEAREST as i32,
        );
        (gl.tex_parameter_i)(
            md::gl::TEXTURE_2D,
            md::gl::TEXTURE_WRAP_S,
            md::gl::CLAMP_TO_EDGE as i32,
        );
        (gl.tex_parameter_i)(
            md::gl::TEXTURE_2D,
            md::gl::TEXTURE_WRAP_T,
            md::gl::CLAMP_TO_EDGE as i32,
        );
        (gl.tex_storage_2d)(
            md::gl::TEXTURE_2D,
            1,
            md::gl::R32F,
            width as i32,
            height as i32,
        );
    }
    reset_unpack(&gl);
    let zeros = vec![0f32; (width as usize) * (height as usize)];
    unsafe {
        (gl.tex_sub_image_2d)(
            md::gl::TEXTURE_2D,
            0,
            0,
            0,
            width as i32,
            height as i32,
            md::gl::RED,
            md::gl::FLOAT,
            zeros.as_ptr().cast(),
        );
        (gl.pixel_store_i)(md::gl::UNPACK_ALIGNMENT, 4);
    }
    let mut probe_fbo = 0u32;
    unsafe {
        (gl.gen_framebuffers)(1, &mut probe_fbo);
        (gl.bind_framebuffer)(md::gl::DRAW_FRAMEBUFFER, probe_fbo);
        (gl.framebuffer_texture_2d)(
            md::gl::DRAW_FRAMEBUFFER,
            md::gl::COLOR_ATTACHMENT0,
            md::gl::TEXTURE_2D,
            probe_texture,
            0,
        );
    }
    let attachments = [md::gl::COLOR_ATTACHMENT0];
    unsafe {
        (gl.draw_buffers)(1, attachments.as_ptr());
    }
    let pixel_format = requested_pixel_format(capture);
    let mut depth_renderbuffer = 0u32;
    let mut stencil_renderbuffer = 0u32;
    if default_framebuffer {
        let depth = pixel_format.depth_bits > 0;
        let stencil = pixel_format.stencil_bits > 0;
        unsafe {
            (gl.gen_renderbuffers)(1, &mut depth_renderbuffer);
            let mut previous = 0i32;
            (gl.get_integerv)(md::gl::RENDERBUFFER_BINDING, &mut previous);
            (gl.bind_renderbuffer)(md::gl::RENDERBUFFER, depth_renderbuffer);
            if depth && stencil {
                (gl.renderbuffer_storage)(
                    md::gl::RENDERBUFFER,
                    md::gl::DEPTH24_STENCIL8,
                    width as i32,
                    height as i32,
                );
                (gl.bind_renderbuffer)(md::gl::RENDERBUFFER, previous as u32);
                (gl.framebuffer_renderbuffer)(
                    md::gl::DRAW_FRAMEBUFFER,
                    md::gl::DEPTH_STENCIL_ATTACHMENT,
                    md::gl::RENDERBUFFER,
                    depth_renderbuffer,
                );
            } else if depth {
                (gl.renderbuffer_storage)(
                    md::gl::RENDERBUFFER,
                    md::gl::DEPTH_COMPONENT24,
                    width as i32,
                    height as i32,
                );
                (gl.bind_renderbuffer)(md::gl::RENDERBUFFER, previous as u32);
                (gl.framebuffer_renderbuffer)(
                    md::gl::DRAW_FRAMEBUFFER,
                    md::gl::DEPTH_ATTACHMENT,
                    md::gl::RENDERBUFFER,
                    depth_renderbuffer,
                );
            } else {
                (gl.bind_renderbuffer)(md::gl::RENDERBUFFER, previous as u32);
            }
        }
        if stencil && !(depth && stencil) && !stencil_fallback {
            unsafe {
                let mut previous = 0i32;
                (gl.get_integerv)(md::gl::RENDERBUFFER_BINDING, &mut previous);
                (gl.bind_renderbuffer)(md::gl::RENDERBUFFER, depth_renderbuffer);
                (gl.renderbuffer_storage)(
                    md::gl::RENDERBUFFER,
                    md::gl::STENCIL_INDEX8,
                    width as i32,
                    height as i32,
                );
                (gl.bind_renderbuffer)(md::gl::RENDERBUFFER, previous as u32);
                (gl.framebuffer_renderbuffer)(
                    md::gl::DRAW_FRAMEBUFFER,
                    md::gl::STENCIL_ATTACHMENT,
                    md::gl::RENDERBUFFER,
                    depth_renderbuffer,
                );
            }
        }
        let mut blit_mask = 0u32;
        if depth {
            blit_mask |= md::gl::DEPTH_BUFFER_BIT;
        }
        if stencil {
            blit_mask |= md::gl::STENCIL_BUFFER_BIT;
        }
        if blit_mask != 0 {
            unsafe {
                (gl.bind_framebuffer)(md::gl::READ_FRAMEBUFFER, 0);
                (gl.read_buffer)(if pixel_format.double_buffer {
                    md::gl::BACK
                } else {
                    md::gl::FRONT
                });
                (gl.bind_framebuffer)(md::gl::DRAW_FRAMEBUFFER, probe_fbo);
                (gl.blit_framebuffer)(
                    0,
                    0,
                    width as i32,
                    height as i32,
                    0,
                    0,
                    width as i32,
                    height as i32,
                    blit_mask,
                    md::gl::NEAREST,
                );
            }
        }
        if stencil_fallback && !(depth && stencil) {
            unsafe {
                (gl.gen_renderbuffers)(1, &mut stencil_renderbuffer);
                let mut previous = 0i32;
                (gl.get_integerv)(md::gl::RENDERBUFFER_BINDING, &mut previous);
                (gl.bind_renderbuffer)(md::gl::RENDERBUFFER, stencil_renderbuffer);
                (gl.renderbuffer_storage)(
                    md::gl::RENDERBUFFER,
                    md::gl::STENCIL_INDEX8,
                    width as i32,
                    height as i32,
                );
                (gl.bind_renderbuffer)(md::gl::RENDERBUFFER, previous as u32);
                (gl.framebuffer_renderbuffer)(
                    md::gl::DRAW_FRAMEBUFFER,
                    md::gl::STENCIL_ATTACHMENT,
                    md::gl::RENDERBUFFER,
                    stencil_renderbuffer,
                );
            }
        }
    } else {
        attach_probe(&gl, md::gl::DEPTH_ATTACHMENT, &depth_attachment);
        if stencil_fallback && matches!(stencil_attachment, ProbeAttachment::None) {
            unsafe {
                (gl.gen_renderbuffers)(1, &mut stencil_renderbuffer);
                let mut previous = 0i32;
                (gl.get_integerv)(md::gl::RENDERBUFFER_BINDING, &mut previous);
                (gl.bind_renderbuffer)(md::gl::RENDERBUFFER, stencil_renderbuffer);
                (gl.renderbuffer_storage)(
                    md::gl::RENDERBUFFER,
                    md::gl::STENCIL_INDEX8,
                    width as i32,
                    height as i32,
                );
                (gl.bind_renderbuffer)(md::gl::RENDERBUFFER, previous as u32);
                (gl.framebuffer_renderbuffer)(
                    md::gl::DRAW_FRAMEBUFFER,
                    md::gl::STENCIL_ATTACHMENT,
                    md::gl::RENDERBUFFER,
                    stencil_renderbuffer,
                );
            }
        } else {
            attach_probe(&gl, md::gl::STENCIL_ATTACHMENT, &stencil_attachment);
        }
    }
    let status = unsafe { (gl.check_framebuffer_status)(md::gl::DRAW_FRAMEBUFFER) };
    if status != md::gl::FRAMEBUFFER_COMPLETE {
        return Err(opengl_error(format!(
            "OpenGL overdraw probe framebuffer is incomplete: 0x{status:x}"
        )));
    }
    let scissor_enabled = if stencil_fallback {
        unsafe { (gl.is_enabled)(md::gl::SCISSOR_TEST) != 0 }
    } else {
        false
    };
    unsafe {
        (gl.disable)(md::gl::COLOR_LOGIC_OP);
        (gl.disable)(md::gl::SAMPLE_ALPHA_TO_COVERAGE);
        (gl.disable)(md::gl::SAMPLE_COVERAGE);
        if stencil_fallback {
            (gl.disable)(md::gl::BLEND);
            (gl.color_mask)(0, 0, 0, 0);
            (gl.disable)(md::gl::SCISSOR_TEST);
            (gl.clear_stencil)(0);
            (gl.clear)(md::gl::STENCIL_BUFFER_BIT);
            if scissor_enabled {
                (gl.enable)(md::gl::SCISSOR_TEST);
            }
            (gl.enable)(md::gl::STENCIL_TEST);
            (gl.stencil_mask_separate)(md::gl::FRONT, 0xff);
            (gl.stencil_mask_separate)(md::gl::BACK, 0xff);
            (gl.stencil_func_separate)(md::gl::FRONT, md::gl::ALWAYS, 0, 0xff);
            (gl.stencil_func_separate)(md::gl::BACK, md::gl::ALWAYS, 0, 0xff);
            (gl.stencil_op_separate)(md::gl::FRONT, md::gl::KEEP, md::gl::KEEP, md::gl::INCR);
            (gl.stencil_op_separate)(md::gl::BACK, md::gl::KEEP, md::gl::KEEP, md::gl::INCR);
        } else if instrumented {
            (gl.disable)(md::gl::BLEND);
            (gl.color_mask)(0, 0, 0, 0);
        } else {
            (gl.enable)(md::gl::BLEND);
            (gl.blend_equation_separate)(md::gl::FUNC_ADD, md::gl::FUNC_ADD);
            (gl.blend_func_separate)(md::gl::ONE, md::gl::ONE, md::gl::ONE, md::gl::ONE);
            (gl.color_mask)(1, 1, 1, 1);
        }
    }
    gl_error_now(&gl)?;
    engine.current_event = event;
    engine.execute(command, validate.then_some(&mut validation))?;
    unsafe { (gl.finish)() };
    let mut counts = vec![0u32; (width as usize) * (height as usize)];
    if stencil_fallback {
        let mut packed = vec![0u8; (width as usize) * (height as usize)];
        unsafe {
            (gl.bind_framebuffer)(md::gl::READ_FRAMEBUFFER, probe_fbo);
            (gl.read_buffer)(md::gl::NONE);
            (gl.bind_buffer)(md::gl::PIXEL_PACK_BUFFER, 0);
            (gl.pixel_store_i)(md::gl::PACK_ALIGNMENT, 1);
            (gl.read_pixels)(
                0,
                0,
                width as i32,
                height as i32,
                md::gl::STENCIL_INDEX,
                md::gl::UNSIGNED_BYTE,
                packed.as_mut_ptr().cast(),
            );
        }
        if let Some(error) = gl_error(&gl) {
            return Err(opengl_error(format!(
                "OpenGL overdraw readback failed with glGetError 0x{error:x}"
            )));
        }
        for y in 0..height as usize {
            for x in 0..width as usize {
                let flipped = (height as usize - 1 - y) * width as usize + x;
                counts[flipped] = u32::from(packed[y * width as usize + x]);
            }
        }
        let _ = stencil_renderbuffer;
    } else if instrumented {
        let mut packed = vec![0u32; (width as usize) * (height as usize)];
        unsafe {
            let mut previous = 0i32;
            (gl.get_integerv)(md::gl::TEXTURE_BINDING_2D, &mut previous);
            (gl.bind_texture)(md::gl::TEXTURE_2D, counter_texture);
            (gl.pixel_store_i)(md::gl::PACK_ALIGNMENT, 4);
            (gl.get_tex_image)(
                md::gl::TEXTURE_2D,
                0,
                md::gl::RED_INTEGER,
                md::gl::UNSIGNED_INT,
                packed.as_mut_ptr().cast(),
            );
            (gl.bind_texture)(md::gl::TEXTURE_2D, previous as u32);
        }
        if let Some(error) = gl_error(&gl) {
            return Err(opengl_error(format!(
                "OpenGL overdraw readback failed with glGetError 0x{error:x}"
            )));
        }
        for y in 0..height as usize {
            for x in 0..width as usize {
                let flipped = (height as usize - 1 - y) * width as usize + x;
                counts[flipped] = packed[y * width as usize + x];
            }
        }
    } else {
        let mut packed = vec![0f32; (width as usize) * (height as usize)];
        unsafe {
            (gl.bind_framebuffer)(md::gl::READ_FRAMEBUFFER, probe_fbo);
            (gl.read_buffer)(md::gl::COLOR_ATTACHMENT0);
            (gl.bind_buffer)(md::gl::PIXEL_PACK_BUFFER, 0);
            (gl.pixel_store_i)(md::gl::PACK_ALIGNMENT, 4);
            (gl.read_pixels)(
                0,
                0,
                width as i32,
                height as i32,
                md::gl::RED,
                md::gl::FLOAT,
                packed.as_mut_ptr().cast(),
            );
        }
        if let Some(error) = gl_error(&gl) {
            return Err(opengl_error(format!(
                "OpenGL overdraw readback failed with glGetError 0x{error:x}"
            )));
        }
        for y in 0..height as usize {
            for x in 0..width as usize {
                let value = packed[y * width as usize + x];
                let count = if value.is_finite() && value > 0.0 {
                    value.round() as u32
                } else {
                    0
                };
                let flipped = (height as usize - 1 - y) * width as usize + x;
                counts[flipped] = count;
            }
        }
    }
    if validate && validation.errors > 0 {
        let detail = validation.messages.first().cloned().unwrap_or_default();
        return Err(opengl_error(format!(
            "OpenGL overdraw validation reported {} error(s): {detail}",
            validation.errors
        )));
    }
    let pixels = u64::from(width) * u64::from(height);
    if pixels <= 4 * 1024 * 1024 {
        Ok(godray_model::OverdrawSamples::Dense(
            godray_model::OverdrawCoverage::new(width, height, counts),
        ))
    } else {
        let sparse = counts
            .into_iter()
            .enumerate()
            .filter_map(|(index, count)| (count > 0).then_some((index as u32, count)))
            .collect();
        Ok(godray_model::OverdrawSamples::Sparse(
            godray_model::OverdrawSparse::new(width, height, sparse),
        ))
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum ProbeAttachment {
    None,
    Texture { name: u32, face: u32, level: i32 },
    Renderbuffer(u32),
}

const GL_IMAGE_BINDING_NAME: u32 = 0x8F3A;
const GL_IMAGE_BINDING_LEVEL: u32 = 0x8F3B;
const GL_IMAGE_BINDING_LAYERED: u32 = 0x8F3C;
const GL_IMAGE_BINDING_LAYER: u32 = 0x8F3D;
const GL_IMAGE_BINDING_ACCESS: u32 = 0x8F3E;
const GL_IMAGE_BINDING_FORMAT: u32 = 0x906E;
const GL_MAX_IMAGE_UNITS: u32 = 0x8F38;
const GL_COLOR_WRITEMASK: u32 = 0x0C23;

struct ProbeProgram {
    name: u32,
    uniform_names: BTreeMap<i32, String>,
}

#[derive(Clone, Copy)]
struct ProbeTarget {
    fbo: u32,
    aux_fbo: u32,
    color_texture: u32,
    counter_texture: u32,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct CopyKey {
    width: u32,
    height: u32,
    depth_internal: u32,
    stencil_internal: u32,
    combined: bool,
}

struct CopyBuffers {
    depth_rb: u32,
    stencil_rb: u32,
    has_depth: bool,
    has_stencil: bool,
}

struct ProbeStore {
    gl: Gl,
    targets: BTreeMap<(u32, u32), ProbeTarget>,
    copies: BTreeMap<CopyKey, CopyBuffers>,
    programs: Vec<u32>,
}

impl ProbeStore {
    fn new(gl: Gl) -> Self {
        Self {
            gl,
            targets: BTreeMap::new(),
            copies: BTreeMap::new(),
            programs: Vec::new(),
        }
    }
}

impl Drop for ProbeStore {
    fn drop(&mut self) {
        let gl = self.gl;
        for program in &self.programs {
            unsafe { (gl.delete_program)(*program) };
        }
        for target in self.targets.values() {
            let mut textures = vec![target.color_texture];
            if target.counter_texture != 0 {
                textures.push(target.counter_texture);
            }
            textures.retain(|name| *name != 0);
            if !textures.is_empty() {
                unsafe { (gl.delete_textures)(textures.len() as i32, textures.as_ptr()) };
            }
            let framebuffers = [target.fbo, target.aux_fbo];
            unsafe { (gl.delete_framebuffers)(2, framebuffers.as_ptr()) };
        }
        for copy in self.copies.values() {
            let mut renderbuffers = Vec::new();
            if copy.depth_rb != 0 {
                renderbuffers.push(copy.depth_rb);
            }
            if copy.stencil_rb != 0 {
                renderbuffers.push(copy.stencil_rb);
            }
            if !renderbuffers.is_empty() {
                unsafe {
                    (gl.delete_renderbuffers)(renderbuffers.len() as i32, renderbuffers.as_ptr());
                }
            }
        }
    }
}

fn ensure_probe_target(
    gl: Gl,
    store: &mut ProbeStore,
    width: u32,
    height: u32,
) -> Result<(), Error> {
    let key = (width, height);
    if store.targets.contains_key(&key) {
        return Ok(());
    }
    let mut fbo = 0u32;
    let mut aux_fbo = 0u32;
    let mut color_texture = 0u32;
    unsafe {
        (gl.gen_textures)(1, &mut color_texture);
        (gl.active_texture)(md::gl::TEXTURE0);
        (gl.bind_texture)(md::gl::TEXTURE_2D, color_texture);
        (gl.tex_parameter_i)(
            md::gl::TEXTURE_2D,
            md::gl::TEXTURE_MIN_FILTER,
            md::gl::NEAREST as i32,
        );
        (gl.tex_parameter_i)(
            md::gl::TEXTURE_2D,
            md::gl::TEXTURE_MAG_FILTER,
            md::gl::NEAREST as i32,
        );
        (gl.tex_storage_2d)(
            md::gl::TEXTURE_2D,
            1,
            md::gl::R32F,
            width as i32,
            height as i32,
        );
        (gl.bind_texture)(md::gl::TEXTURE_2D, 0);
        (gl.gen_framebuffers)(1, &mut fbo);
        (gl.bind_framebuffer)(md::gl::DRAW_FRAMEBUFFER, fbo);
        (gl.framebuffer_texture_2d)(
            md::gl::DRAW_FRAMEBUFFER,
            md::gl::COLOR_ATTACHMENT0,
            md::gl::TEXTURE_2D,
            color_texture,
            0,
        );
        let attachments = [md::gl::COLOR_ATTACHMENT0];
        (gl.draw_buffers)(1, attachments.as_ptr());
        (gl.gen_framebuffers)(1, &mut aux_fbo);
        (gl.bind_framebuffer)(md::gl::DRAW_FRAMEBUFFER, aux_fbo);
        (gl.draw_buffers)(1, attachments.as_ptr());
    }
    store.targets.insert(
        key,
        ProbeTarget {
            fbo,
            aux_fbo,
            color_texture,
            counter_texture: 0,
        },
    );
    Ok(())
}

fn ensure_counter_texture(
    gl: Gl,
    store: &mut ProbeStore,
    width: u32,
    height: u32,
) -> Result<u32, Error> {
    if let Some(target) = store.targets.get_mut(&(width, height))
        && target.counter_texture != 0
    {
        return Ok(target.counter_texture);
    }
    let mut texture = 0u32;
    unsafe {
        (gl.gen_textures)(1, &mut texture);
        (gl.active_texture)(md::gl::TEXTURE0);
        (gl.bind_texture)(md::gl::TEXTURE_2D, texture);
        (gl.tex_storage_2d)(
            md::gl::TEXTURE_2D,
            1,
            md::gl::R32UI,
            width as i32,
            height as i32,
        );
        (gl.bind_texture)(md::gl::TEXTURE_2D, 0);
    }
    let target = store
        .targets
        .get_mut(&(width, height))
        .expect("probe target exists");
    target.counter_texture = texture;
    Ok(texture)
}

struct OverdrawState {
    read: ReadState,
    draw_framebuffer: i32,
    program: i32,
    renderbuffer: i32,
    color_mask: [u8; 4],
    blend: u8,
    logic_op: u8,
    alpha_to_coverage: u8,
    sample_coverage: u8,
    scissor: u8,
    image_name: i32,
    image_level: i32,
    image_layered: u8,
    image_layer: i32,
    image_access: i32,
    image_format: i32,
}

fn save_overdraw_state(gl: &Gl, image_unit: u32) -> OverdrawState {
    let read = save_read_state(gl);
    let mut draw_framebuffer = 0i32;
    let mut program = 0i32;
    let mut renderbuffer = 0i32;
    let mut color_mask = [0u8; 4];
    let mut image_name = 0i32;
    let mut image_level = 0i32;
    let mut image_layered = [0u8; 1];
    let mut image_layer = 0i32;
    let mut image_access = 0i32;
    let mut image_format = 0i32;
    unsafe {
        (gl.get_integerv)(md::gl::DRAW_FRAMEBUFFER_BINDING, &mut draw_framebuffer);
        (gl.get_integerv)(md::gl::CURRENT_PROGRAM, &mut program);
        (gl.get_integerv)(md::gl::RENDERBUFFER_BINDING, &mut renderbuffer);
        (gl.get_booleanv)(GL_COLOR_WRITEMASK, color_mask.as_mut_ptr());
        (gl.get_integeri_v)(GL_IMAGE_BINDING_NAME, image_unit, &mut image_name);
        (gl.get_integeri_v)(GL_IMAGE_BINDING_LEVEL, image_unit, &mut image_level);
        (gl.get_booleani_v)(
            GL_IMAGE_BINDING_LAYERED,
            image_unit,
            image_layered.as_mut_ptr(),
        );
        (gl.get_integeri_v)(GL_IMAGE_BINDING_LAYER, image_unit, &mut image_layer);
        (gl.get_integeri_v)(GL_IMAGE_BINDING_ACCESS, image_unit, &mut image_access);
        (gl.get_integeri_v)(GL_IMAGE_BINDING_FORMAT, image_unit, &mut image_format);
    }
    OverdrawState {
        read,
        draw_framebuffer,
        program,
        renderbuffer,
        color_mask,
        blend: unsafe { (gl.is_enabled)(md::gl::BLEND) },
        logic_op: unsafe { (gl.is_enabled)(md::gl::COLOR_LOGIC_OP) },
        alpha_to_coverage: unsafe { (gl.is_enabled)(md::gl::SAMPLE_ALPHA_TO_COVERAGE) },
        sample_coverage: unsafe { (gl.is_enabled)(md::gl::SAMPLE_COVERAGE) },
        scissor: unsafe { (gl.is_enabled)(md::gl::SCISSOR_TEST) },
        image_name,
        image_level,
        image_layered: image_layered[0],
        image_layer,
        image_access,
        image_format,
    }
}

fn restore_overdraw_state(gl: &Gl, state: &OverdrawState, image_unit: u32) {
    unsafe {
        (gl.use_program)(state.program as u32);
        (gl.color_mask)(
            state.color_mask[0],
            state.color_mask[1],
            state.color_mask[2],
            state.color_mask[3],
        );
        for (enabled, cap) in [
            (state.blend != 0, md::gl::BLEND),
            (state.logic_op != 0, md::gl::COLOR_LOGIC_OP),
            (
                state.alpha_to_coverage != 0,
                md::gl::SAMPLE_ALPHA_TO_COVERAGE,
            ),
            (state.sample_coverage != 0, md::gl::SAMPLE_COVERAGE),
            (state.scissor != 0, md::gl::SCISSOR_TEST),
        ] {
            if enabled {
                (gl.enable)(cap);
            } else {
                (gl.disable)(cap);
            }
        }
        (gl.bind_image_texture)(
            image_unit,
            state.image_name as u32,
            state.image_level,
            state.image_layered,
            state.image_layer,
            state.image_access as u32,
            state.image_format as u32,
        );
        (gl.bind_renderbuffer)(md::gl::RENDERBUFFER, state.renderbuffer as u32);
        (gl.bind_framebuffer)(md::gl::DRAW_FRAMEBUFFER, state.draw_framebuffer as u32);
    }
    restore_read_state(gl, &state.read);
}

fn probe_program_uniform_names(info: &md::ProgramInfo) -> BTreeMap<i32, String> {
    let mut names = BTreeMap::new();
    for uniform in &info.uniforms {
        if uniform.size <= 1 {
            names.insert(uniform.location, uniform.name.clone());
            continue;
        }
        let base = uniform
            .name
            .strip_suffix("[0]")
            .unwrap_or(uniform.name.as_str());
        for index in 0..uniform.size {
            names.insert(uniform.location + index, format!("{base}[{index}]"));
        }
    }
    names
}

fn build_probe_program(
    capture: &Capture,
    engine: &Engine,
    gl: &Gl,
    program_id: ObjectId,
    program_name: u32,
    cache: &mut BTreeMap<ObjectId, ProbeProgram>,
    store: &mut ProbeStore,
) -> Result<u32, Error> {
    if let Some(program) = cache.get(&program_id) {
        return Ok(program.name);
    }
    let info = capture
        .programs
        .get(&program_id)
        .ok_or_else(|| opengl_error("OpenGL overdraw is missing the bound program layout"))?;
    let fragment_source = info
        .shaders
        .iter()
        .find_map(|id| {
            let record = capture.shaders.get(id)?;
            (record.stage == md::ShaderStage::Fragment).then_some(record.source.as_slice())
        })
        .ok_or_else(|| opengl_error("OpenGL overdraw is missing the fragment shader source"))?;
    let source = discard_fragment_source(fragment_source)
        .ok_or_else(|| opengl_error("OpenGL overdraw cannot instrument the fragment shader"))?;
    let mut attached_count = 0i32;
    unsafe { (gl.get_programiv)(program_name, md::gl::ATTACHED_SHADERS, &mut attached_count) };
    let mut attached = vec![0u32; attached_count.max(0) as usize];
    let mut written = 0i32;
    if attached_count > 0 {
        unsafe {
            (gl.get_attached_shaders)(
                program_name,
                attached_count,
                &mut written,
                attached.as_mut_ptr(),
            );
        }
        attached.truncate(written.max(0) as usize);
    }
    let mut shader_names = Vec::new();
    for shader in attached {
        let mut kind = 0i32;
        unsafe { (gl.get_shaderiv)(shader, md::gl::SHADER_TYPE, &mut kind) };
        if kind as u32 != md::gl::FRAGMENT_SHADER {
            shader_names.push(shader);
        }
    }
    if shader_names.is_empty() {
        for shader_id in &info.shaders {
            let Some(record) = capture.shaders.get(shader_id) else {
                continue;
            };
            if record.stage == md::ShaderStage::Fragment {
                continue;
            }
            let name = engine.shader_name(*shader_id);
            if name != 0 {
                shader_names.push(name);
            }
        }
    }
    if shader_names.is_empty() {
        return Err(opengl_error(
            "OpenGL overdraw could not resolve non-fragment stages of the bound program",
        ));
    }
    let fragment = compile_overdraw_fragment(gl, engine, &source)?;
    let program = unsafe { (gl.create_program)() };
    unsafe {
        for shader in &shader_names {
            (gl.attach_shader)(program, *shader);
        }
        (gl.attach_shader)(program, fragment);
    }
    for attribute in &info.attributes {
        if attribute.location < 0 {
            continue;
        }
        if let Ok(text) = CString::new(attribute.name.as_str()) {
            unsafe {
                (gl.bind_attrib_location)(program, attribute.location as u32, text.as_ptr());
            }
        }
    }
    for (name, location) in &info.attribute_bindings {
        if let Ok(text) = CString::new(name.as_str()) {
            unsafe { (gl.bind_attrib_location)(program, *location, text.as_ptr()) };
        }
    }
    if !info.transform_feedback_varyings.is_empty() {
        let texts: Vec<CString> = info
            .transform_feedback_varyings
            .iter()
            .filter_map(|name| CString::new(name.as_str()).ok())
            .collect();
        let pointers: Vec<*const i8> = texts.iter().map(|text| text.as_ptr()).collect();
        let mode = if info.transform_feedback_mode == 0 {
            md::gl::INTERLEAVED_ATTRIBS
        } else {
            info.transform_feedback_mode
        };
        unsafe {
            (gl.transform_feedback_varyings)(
                program,
                pointers.len() as i32,
                pointers.as_ptr(),
                mode,
            );
        }
    }
    unsafe { (gl.link_program)(program) };
    let mut linked = 0i32;
    unsafe { (gl.get_programiv)(program, md::gl::LINK_STATUS, &mut linked) };
    if linked == 0 {
        let log = engine.program_log(program);
        unsafe {
            (gl.detach_shader)(program, fragment);
            (gl.delete_shader)(fragment);
            (gl.delete_program)(program);
        }
        return Err(opengl_error(format!(
            "OpenGL overdraw program failed to link: {log}"
        )));
    }
    unsafe {
        (gl.detach_shader)(program, fragment);
        (gl.delete_shader)(fragment);
    }
    for block in &info.uniform_blocks {
        if let Ok(text) = CString::new(block.name.as_str()) {
            let index = unsafe { (gl.get_uniform_block_index)(program, text.as_ptr()) };
            if index != u32::MAX {
                unsafe { (gl.uniform_block_binding)(program, index, block.binding) };
            }
        }
    }
    store.programs.push(program);
    cache.insert(
        program_id,
        ProbeProgram {
            name: program,
            uniform_names: probe_program_uniform_names(info),
        },
    );
    Ok(program)
}

fn attachment_internal_format(
    engine: &Engine,
    capture: &Capture,
    attachment: &ProbeAttachment,
) -> Option<u32> {
    match attachment {
        ProbeAttachment::None => None,
        ProbeAttachment::Renderbuffer(name) => {
            engine.renderbuffer.iter().find_map(|(id, &gl_name)| {
                if gl_name != *name {
                    return None;
                }
                match &capture.resources.get(id)?.resource.kind {
                    md::ResourceKind::Renderbuffer(desc) => Some(desc.internal_format),
                    _ => None,
                }
            })
        }
        ProbeAttachment::Texture { name, .. } => engine.tex.iter().find_map(|(id, &gl_name)| {
            if gl_name != *name {
                return None;
            }
            match &capture.resources.get(id)?.resource.kind {
                md::ResourceKind::Texture(desc) => Some(desc.internal_format),
                _ => None,
            }
        }),
    }
}

fn depth_stencil_format(format: u32) -> bool {
    matches!(format, md::gl::DEPTH24_STENCIL8 | md::gl::DEPTH32F_STENCIL8)
}

fn probe_copy_buffers(
    gl: &Gl,
    store: &mut ProbeStore,
    width: u32,
    height: u32,
    depth_internal: u32,
    stencil_internal: u32,
    combined: bool,
) -> Result<(u32, u32, bool, bool), Error> {
    let key = CopyKey {
        width,
        height,
        depth_internal,
        stencil_internal,
        combined,
    };
    if let Some(copy) = store.copies.get(&key) {
        return Ok((
            copy.depth_rb,
            copy.stencil_rb,
            copy.has_depth,
            copy.has_stencil,
        ));
    }
    let mut depth_rb = 0u32;
    let mut stencil_rb = 0u32;
    unsafe {
        if depth_internal != 0 {
            (gl.gen_renderbuffers)(1, &mut depth_rb);
            let mut previous = 0i32;
            (gl.get_integerv)(md::gl::RENDERBUFFER_BINDING, &mut previous);
            (gl.bind_renderbuffer)(md::gl::RENDERBUFFER, depth_rb);
            (gl.renderbuffer_storage)(
                md::gl::RENDERBUFFER,
                depth_internal,
                width as i32,
                height as i32,
            );
            (gl.bind_renderbuffer)(md::gl::RENDERBUFFER, previous as u32);
        }
        if !combined && stencil_internal != 0 {
            (gl.gen_renderbuffers)(1, &mut stencil_rb);
            let mut previous = 0i32;
            (gl.get_integerv)(md::gl::RENDERBUFFER_BINDING, &mut previous);
            (gl.bind_renderbuffer)(md::gl::RENDERBUFFER, stencil_rb);
            (gl.renderbuffer_storage)(
                md::gl::RENDERBUFFER,
                stencil_internal,
                width as i32,
                height as i32,
            );
            (gl.bind_renderbuffer)(md::gl::RENDERBUFFER, previous as u32);
        }
    }
    let has_depth = depth_internal != 0;
    let has_stencil = (combined && has_depth) || (!combined && stencil_internal != 0);
    store.copies.insert(
        key,
        CopyBuffers {
            depth_rb,
            stencil_rb,
            has_depth,
            has_stencil,
        },
    );
    Ok((depth_rb, stencil_rb, has_depth, has_stencil))
}

fn prepare_probe_framebuffer(
    gl: &Gl,
    capture: &Capture,
    engine: &Engine,
    store: &mut ProbeStore,
    width: u32,
    height: u32,
    original_draw_framebuffer: i32,
    pixel_format: md::PixelFormat,
) -> Result<(), Error> {
    let mut depth_internal = 0u32;
    let mut stencil_internal = 0u32;
    let mut combined = false;
    let mut blit_mask = 0u32;
    if original_draw_framebuffer == 0 {
        let depth = pixel_format.depth_bits > 0;
        let stencil = pixel_format.stencil_bits > 0;
        if depth && stencil {
            depth_internal = if pixel_format.depth_bits >= 32 {
                md::gl::DEPTH32F_STENCIL8
            } else {
                md::gl::DEPTH24_STENCIL8
            };
            combined = true;
            blit_mask = md::gl::DEPTH_BUFFER_BIT | md::gl::STENCIL_BUFFER_BIT;
        } else if depth {
            depth_internal = if pixel_format.depth_bits >= 32 {
                md::gl::DEPTH_COMPONENT32F
            } else {
                md::gl::DEPTH_COMPONENT24
            };
            blit_mask = md::gl::DEPTH_BUFFER_BIT;
        } else if stencil {
            stencil_internal = md::gl::STENCIL_INDEX8;
            blit_mask = md::gl::STENCIL_BUFFER_BIT;
        }
    } else {
        unsafe {
            (gl.bind_framebuffer)(md::gl::DRAW_FRAMEBUFFER, original_draw_framebuffer as u32);
        }
        let combined_attachment = query_attachment(gl, md::gl::DEPTH_STENCIL_ATTACHMENT);
        if matches!(combined_attachment, ProbeAttachment::None) {
            let depth = query_attachment(gl, md::gl::DEPTH_ATTACHMENT);
            let stencil = query_attachment(gl, md::gl::STENCIL_ATTACHMENT);
            if !matches!(depth, ProbeAttachment::None) && depth == stencil {
                depth_internal =
                    attachment_internal_format(engine, capture, &depth).ok_or_else(|| {
                        opengl_error("OpenGL overdraw could not resolve depth format")
                    })?;
                if depth_stencil_format(depth_internal) {
                    combined = true;
                    blit_mask = md::gl::DEPTH_BUFFER_BIT | md::gl::STENCIL_BUFFER_BIT;
                } else {
                    blit_mask = md::gl::DEPTH_BUFFER_BIT;
                }
            } else {
                if !matches!(depth, ProbeAttachment::None) {
                    depth_internal = attachment_internal_format(engine, capture, &depth)
                        .ok_or_else(|| {
                            opengl_error("OpenGL overdraw could not resolve depth format")
                        })?;
                    blit_mask |= md::gl::DEPTH_BUFFER_BIT;
                }
                if !matches!(stencil, ProbeAttachment::None) {
                    stencil_internal = attachment_internal_format(engine, capture, &stencil)
                        .ok_or_else(|| {
                            opengl_error("OpenGL overdraw could not resolve stencil format")
                        })?;
                    blit_mask |= md::gl::STENCIL_BUFFER_BIT;
                }
            }
        } else {
            depth_internal = attachment_internal_format(engine, capture, &combined_attachment)
                .ok_or_else(|| opengl_error("OpenGL overdraw could not resolve depth format"))?;
            if depth_stencil_format(depth_internal) {
                combined = true;
                blit_mask = md::gl::DEPTH_BUFFER_BIT | md::gl::STENCIL_BUFFER_BIT;
            } else {
                blit_mask = md::gl::DEPTH_BUFFER_BIT;
            }
        }
    }
    let (depth_rb, stencil_rb, has_depth, has_stencil) = probe_copy_buffers(
        gl,
        store,
        width,
        height,
        depth_internal,
        stencil_internal,
        combined,
    )?;
    let target = *store
        .targets
        .get(&(width, height))
        .ok_or_else(|| opengl_error("OpenGL overdraw probe target is missing"))?;
    unsafe {
        (gl.bind_framebuffer)(md::gl::DRAW_FRAMEBUFFER, target.fbo);
        for attachment in [
            md::gl::DEPTH_STENCIL_ATTACHMENT,
            md::gl::DEPTH_ATTACHMENT,
            md::gl::STENCIL_ATTACHMENT,
        ] {
            (gl.framebuffer_texture_2d)(
                md::gl::DRAW_FRAMEBUFFER,
                attachment,
                md::gl::TEXTURE_2D,
                0,
                0,
            );
        }
        if combined && has_depth && depth_rb != 0 {
            (gl.framebuffer_renderbuffer)(
                md::gl::DRAW_FRAMEBUFFER,
                md::gl::DEPTH_STENCIL_ATTACHMENT,
                md::gl::RENDERBUFFER,
                depth_rb,
            );
        } else if has_depth && depth_rb != 0 {
            (gl.framebuffer_renderbuffer)(
                md::gl::DRAW_FRAMEBUFFER,
                md::gl::DEPTH_ATTACHMENT,
                md::gl::RENDERBUFFER,
                depth_rb,
            );
        }
        if !combined && has_stencil && stencil_rb != 0 {
            (gl.framebuffer_renderbuffer)(
                md::gl::DRAW_FRAMEBUFFER,
                md::gl::STENCIL_ATTACHMENT,
                md::gl::RENDERBUFFER,
                stencil_rb,
            );
        }
        if original_draw_framebuffer == 0 {
            (gl.bind_framebuffer)(md::gl::READ_FRAMEBUFFER, 0);
            (gl.read_buffer)(if pixel_format.double_buffer {
                md::gl::BACK
            } else {
                md::gl::FRONT
            });
        } else {
            (gl.bind_framebuffer)(md::gl::READ_FRAMEBUFFER, original_draw_framebuffer as u32);
        }
        if blit_mask != 0 {
            (gl.bind_framebuffer)(md::gl::DRAW_FRAMEBUFFER, target.fbo);
            (gl.blit_framebuffer)(
                0,
                0,
                width as i32,
                height as i32,
                0,
                0,
                width as i32,
                height as i32,
                blit_mask,
                md::gl::NEAREST,
            );
        }
        let status = (gl.check_framebuffer_status)(md::gl::DRAW_FRAMEBUFFER);
        if status != md::gl::FRAMEBUFFER_COMPLETE {
            return Err(opengl_error(format!(
                "OpenGL overdraw probe framebuffer is incomplete: 0x{status:x}"
            )));
        }
    }
    Ok(())
}

fn counts_samples(width: u32, height: u32, counts: Vec<u32>) -> godray_model::OverdrawSamples {
    let pixels = u64::from(width) * u64::from(height);
    if pixels <= 4 * 1024 * 1024 {
        godray_model::OverdrawSamples::Dense(godray_model::OverdrawCoverage::new(
            width, height, counts,
        ))
    } else {
        let sparse = counts
            .into_iter()
            .enumerate()
            .filter_map(|(index, count)| (count > 0).then_some((index as u32, count)))
            .collect();
        godray_model::OverdrawSamples::Sparse(godray_model::OverdrawSparse::new(
            width, height, sparse,
        ))
    }
}

fn probe_overdraw_event(
    capture: &Capture,
    engine: &mut Engine,
    store: &mut ProbeStore,
    probe_programs: &mut BTreeMap<ObjectId, ProbeProgram>,
    uniforms: &BTreeMap<(ObjectId, i32), (md::UniformKind, u32, Vec<u8>)>,
    tracked_program: ObjectId,
    command: &md::Command,
    width: u32,
    height: u32,
    pixel_format: md::PixelFormat,
    validate: bool,
) -> Result<godray_model::OverdrawSamples, Error> {
    if !matches!(
        command,
        md::Command::DrawArrays { .. } | md::Command::DrawElements { .. }
    ) {
        return Err(opengl_error(
            "OpenGL overdraw requires a draw-arrays or draw-elements event",
        ));
    }
    let gl = engine.gl;
    let mut max_image_units = 0i32;
    unsafe { (gl.get_integerv)(GL_MAX_IMAGE_UNITS, &mut max_image_units) };
    if max_image_units <= 0 {
        return Err(opengl_error(
            "OpenGL overdraw shader image counters are unavailable",
        ));
    }
    let image_unit = (max_image_units - 1) as u32;
    let state = save_overdraw_state(&gl, image_unit);
    let outcome = (|| -> Result<godray_model::OverdrawSamples, Error> {
        unsafe { (gl.active_texture)(md::gl::TEXTURE0) };
        let mut program_name = 0i32;
        unsafe { (gl.get_integerv)(md::gl::CURRENT_PROGRAM, &mut program_name) };
        if program_name == 0 {
            return Err(opengl_error(
                "OpenGL overdraw requires a bound shader program",
            ));
        }
        let program_name = program_name as u32;
        let program_id =
            if !tracked_program.is_none() && engine.program_name(tracked_program) == program_name {
                tracked_program
            } else {
                engine
                    .program
                    .iter()
                    .find_map(|(id, &name)| (name == program_name).then_some(*id))
                    .ok_or_else(|| {
                        opengl_error("OpenGL overdraw could not resolve the bound program")
                    })?
            };
        let probe_name = build_probe_program(
            capture,
            engine,
            &gl,
            program_id,
            program_name,
            probe_programs,
            store,
        )?;
        ensure_probe_target(gl, store, width, height)?;
        let counter_texture = ensure_counter_texture(gl, store, width, height)?;
        prepare_probe_framebuffer(
            &gl,
            capture,
            engine,
            store,
            width,
            height,
            state.draw_framebuffer,
            pixel_format,
        )?;
        let target = *store
            .targets
            .get(&(width, height))
            .ok_or_else(|| opengl_error("OpenGL overdraw probe target is missing"))?;
        let probe = probe_programs
            .get(&program_id)
            .ok_or_else(|| opengl_error("OpenGL overdraw probe program is missing"))?;
        unsafe {
            (gl.bind_framebuffer)(md::gl::DRAW_FRAMEBUFFER, target.aux_fbo);
            (gl.framebuffer_texture_2d)(
                md::gl::DRAW_FRAMEBUFFER,
                md::gl::COLOR_ATTACHMENT0,
                md::gl::TEXTURE_2D,
                counter_texture,
                0,
            );
            (gl.disable)(md::gl::SCISSOR_TEST);
            (gl.color_mask)(1, 1, 1, 1);
            let zero = [0u32; 4];
            (gl.clear_buffer_uiv)(md::gl::COLOR, 0, zero.as_ptr());
            if state.scissor != 0 {
                (gl.enable)(md::gl::SCISSOR_TEST);
            }
            (gl.bind_framebuffer)(md::gl::DRAW_FRAMEBUFFER, target.fbo);
            (gl.use_program)(probe_name);
        }
        for ((program, location), (kind, count, data)) in uniforms {
            if *program != program_id {
                continue;
            }
            let Some(name) = probe.uniform_names.get(location) else {
                continue;
            };
            let Ok(text) = CString::new(name.as_str()) else {
                continue;
            };
            let current = unsafe { (gl.get_uniform_location)(probe_name, text.as_ptr()) };
            if current >= 0 {
                unsafe { apply_uniform(&gl, current, *kind, *count, data) };
            }
        }
        let image_uniform = CString::new("godray_overdraw_image").expect("constant uniform name");
        let image_location =
            unsafe { (gl.get_uniform_location)(probe_name, image_uniform.as_ptr()) };
        if image_location < 0 {
            return Err(opengl_error(
                "OpenGL overdraw shader image counter uniform is missing",
            ));
        }
        unsafe {
            let unit = image_unit as i32;
            (gl.uniform_1iv)(image_location, 1, &unit);
            (gl.bind_image_texture)(
                image_unit,
                counter_texture,
                0,
                0,
                0,
                md::gl::WRITE_ONLY,
                md::gl::R32UI,
            );
            (gl.disable)(md::gl::BLEND);
            (gl.disable)(md::gl::COLOR_LOGIC_OP);
            (gl.disable)(md::gl::SAMPLE_ALPHA_TO_COVERAGE);
            (gl.disable)(md::gl::SAMPLE_COVERAGE);
            (gl.color_mask)(0, 0, 0, 0);
        }
        engine.current_event = 0;
        engine.execute(command, None)?;
        unsafe {
            (gl.memory_barrier)(md::gl::SHADER_IMAGE_ACCESS_BARRIER_BIT);
            (gl.finish)();
            (gl.bind_framebuffer)(md::gl::READ_FRAMEBUFFER, target.aux_fbo);
            (gl.read_buffer)(md::gl::COLOR_ATTACHMENT0);
            (gl.pixel_store_i)(md::gl::PACK_ALIGNMENT, 4);
        }
        let mut packed = vec![0u32; (width as usize) * (height as usize)];
        unsafe {
            (gl.read_pixels)(
                0,
                0,
                width as i32,
                height as i32,
                md::gl::RED_INTEGER,
                md::gl::UNSIGNED_INT,
                packed.as_mut_ptr().cast(),
            );
        }
        if let Some(error) = gl_error(&gl) {
            return Err(opengl_error(format!(
                "OpenGL overdraw readback failed with glGetError 0x{error:x}"
            )));
        }
        let mut counts = vec![0u32; packed.len()];
        for y in 0..height as usize {
            for x in 0..width as usize {
                let flipped = (height as usize - 1 - y) * width as usize + x;
                counts[flipped] = packed[y * width as usize + x];
            }
        }
        let _ = validate;
        Ok(counts_samples(width, height, counts))
    })();
    restore_overdraw_state(&gl, &state, image_unit);
    outcome
}

pub fn overdraw_batch(
    capture: &Capture,
    frame: u32,
    requests: &[godray_model::OverdrawRequest],
    validate: bool,
) -> Vec<Result<godray_model::OverdrawSamples, String>> {
    let mut results: Vec<Option<Result<godray_model::OverdrawSamples, String>>> =
        (0..requests.len()).map(|_| None).collect();
    if requests.is_empty() {
        return Vec::new();
    }
    let entry = match capture.check_replayable(frame) {
        Ok(entry) => entry,
        Err(_) => {
            return requests
                .iter()
                .map(|request| {
                    overdraw(
                        capture,
                        frame,
                        request.event,
                        request.width,
                        request.height,
                        validate,
                    )
                    .map_err(|error| error.to_string())
                })
                .collect();
        }
    };
    let mut groups: BTreeMap<u32, Vec<usize>> = BTreeMap::new();
    for (index, request) in requests.iter().enumerate() {
        groups.entry(request.event).or_default().push(index);
    }
    let max_event = groups.keys().next_back().copied().unwrap_or(0);
    let pixel_format = requested_pixel_format(capture);
    let (width, height) = present_size(capture, frame);
    let desired = requested_context(capture);
    let batch = (|| -> Result<(), Error> {
        let window = ContextLease::acquire(width, height, desired, pixel_format)?;
        let gl = unsafe { Gl::load(window.context().module_ptr()).map_err(opengl_error)? };
        if window.reused() {
            reset_replay_context(&gl);
        }
        let mut engine = Engine::new(capture, frame, gl, (width, height))?;
        drain_errors(&gl);
        let mut store = ProbeStore::new(gl);
        let mut probe_programs: BTreeMap<ObjectId, ProbeProgram> = BTreeMap::new();
        let mut uniforms: BTreeMap<(ObjectId, i32), (md::UniformKind, u32, Vec<u8>)> =
            BTreeMap::new();
        let mut tracked_program = ObjectId::NONE;
        let mut validation = ValidationReport::default();
        let limit = (max_event as usize).min(entry.commands.len());
        for (index, command) in entry.commands.iter().take(limit).enumerate() {
            let event = index as u32 + 1;
            if let Some(edits) = capture.edits.get(&event) {
                for edit in edits {
                    engine.apply_content_edit(edit.resource, &edit.data)?;
                }
            }
            if let Some(indices) = groups.get(&event) {
                for &request_index in indices {
                    let request = &requests[request_index];
                    let outcome = probe_overdraw_event(
                        capture,
                        &mut engine,
                        &mut store,
                        &mut probe_programs,
                        &uniforms,
                        tracked_program,
                        command,
                        request.width,
                        request.height,
                        pixel_format,
                        validate,
                    );
                    if let Ok(samples) = outcome {
                        if validate && validation.errors > 0 {
                            results[request_index] = Some(Err(format!(
                                "OpenGL overdraw validation reported {} error(s): {}",
                                validation.errors,
                                validation.messages.first().cloned().unwrap_or_default()
                            )));
                        } else {
                            results[request_index] = Some(Ok(samples));
                        }
                    }
                }
            }
            match command {
                md::Command::UseProgram { program } => tracked_program = *program,
                md::Command::Uniform {
                    program,
                    location,
                    kind,
                    count,
                    data,
                } => {
                    uniforms.insert((*program, *location), (*kind, *count, data.clone()));
                }
                md::Command::ShaderSource { .. }
                | md::Command::AttachShader { .. }
                | md::Command::LinkProgram { .. } => {
                    probe_programs.clear();
                }
                _ => {}
            }
            engine.current_event = event;
            engine.execute(command, validate.then_some(&mut validation))?;
        }
        if validate && validation.errors > 0 {
            for result in results.iter_mut() {
                if result.as_ref().is_some_and(Result::is_ok) {
                    *result = Some(Err(format!(
                        "OpenGL overdraw validation reported {} error(s): {}",
                        validation.errors,
                        validation.messages.first().cloned().unwrap_or_default()
                    )));
                }
            }
        }
        drop(store);
        Ok(())
    })();
    let _ = batch;
    for (index, result) in results.iter_mut().enumerate() {
        if result.is_none() {
            let request = &requests[index];
            *result = Some(
                overdraw(
                    capture,
                    frame,
                    request.event,
                    request.width,
                    request.height,
                    validate,
                )
                .map_err(|error| error.to_string()),
            );
        }
    }
    results
        .into_iter()
        .map(|result| result.expect("every overdraw request resolved"))
        .collect()
}

fn query_attachment(gl: &Gl, attachment: u32) -> ProbeAttachment {
    let mut kind = 0i32;
    unsafe {
        (gl.get_framebuffer_attachment_parameter_iv)(
            md::gl::DRAW_FRAMEBUFFER,
            attachment,
            md::gl::FRAMEBUFFER_ATTACHMENT_OBJECT_TYPE,
            &mut kind,
        );
    }
    if kind == 0 {
        return ProbeAttachment::None;
    }
    let mut name = 0i32;
    unsafe {
        (gl.get_framebuffer_attachment_parameter_iv)(
            md::gl::DRAW_FRAMEBUFFER,
            attachment,
            md::gl::FRAMEBUFFER_ATTACHMENT_OBJECT_NAME,
            &mut name,
        );
    }
    if kind == md::gl::RENDERBUFFER as i32 && name != 0 {
        return ProbeAttachment::Renderbuffer(name as u32);
    }
    if kind != 0x1702 || name == 0 {
        return ProbeAttachment::None;
    }
    let mut level = 0i32;
    let mut face = 0i32;
    unsafe {
        (gl.get_framebuffer_attachment_parameter_iv)(
            md::gl::DRAW_FRAMEBUFFER,
            attachment,
            md::gl::FRAMEBUFFER_ATTACHMENT_TEXTURE_LEVEL,
            &mut level,
        );
        (gl.get_framebuffer_attachment_parameter_iv)(
            md::gl::DRAW_FRAMEBUFFER,
            attachment,
            md::gl::FRAMEBUFFER_ATTACHMENT_TEXTURE_CUBE_MAP_FACE,
            &mut face,
        );
    }
    let face = if face >= md::gl::TEXTURE_CUBE_MAP_POSITIVE_X as i32 {
        face as u32
    } else {
        md::gl::TEXTURE_2D
    };
    ProbeAttachment::Texture {
        name: name as u32,
        face,
        level,
    }
}

fn attach_probe(gl: &Gl, attachment: u32, source: &ProbeAttachment) {
    match source {
        ProbeAttachment::None => {}
        ProbeAttachment::Renderbuffer(name) => unsafe {
            (gl.framebuffer_renderbuffer)(
                md::gl::DRAW_FRAMEBUFFER,
                attachment,
                md::gl::RENDERBUFFER,
                *name,
            );
        },
        ProbeAttachment::Texture { name, face, level } => unsafe {
            (gl.framebuffer_texture_2d)(md::gl::DRAW_FRAMEBUFFER, attachment, *face, *name, *level);
        },
    }
}

struct ReadState {
    active_texture: i32,
    texture_bindings: Vec<(u32, i32)>,
    pixel_pack_buffer: i32,
    copy_read_buffer: i32,
    read_framebuffer: i32,
    read_buffer: i32,
    pack: Vec<(u32, i32)>,
}

const PACK_STATES: [u32; 8] = [
    md::gl::PACK_ALIGNMENT,
    md::gl::PACK_ROW_LENGTH,
    md::gl::PACK_SKIP_ROWS,
    md::gl::PACK_SKIP_PIXELS,
    md::gl::PACK_IMAGE_HEIGHT,
    md::gl::PACK_SKIP_IMAGES,
    md::gl::PACK_SWAP_BYTES,
    md::gl::PACK_LSB_FIRST,
];

const TEXTURE_TARGETS: [u32; 11] = [
    md::gl::TEXTURE_1D,
    md::gl::TEXTURE_2D,
    md::gl::TEXTURE_3D,
    md::gl::TEXTURE_RECTANGLE,
    md::gl::TEXTURE_CUBE_MAP,
    md::gl::TEXTURE_1D_ARRAY,
    md::gl::TEXTURE_2D_ARRAY,
    md::gl::TEXTURE_CUBE_MAP_ARRAY,
    md::gl::TEXTURE_2D_MULTISAMPLE,
    md::gl::TEXTURE_2D_MULTISAMPLE_ARRAY,
    md::gl::TEXTURE_BUFFER,
];

fn save_read_state(gl: &Gl) -> ReadState {
    let mut active_texture = 0i32;
    unsafe { (gl.get_integerv)(md::gl::ACTIVE_TEXTURE, &mut active_texture) };
    let mut texture_bindings = Vec::with_capacity(TEXTURE_TARGETS.len());
    unsafe { (gl.active_texture)(md::gl::TEXTURE0) };
    for target in TEXTURE_TARGETS {
        let mut binding = 0i32;
        unsafe { (gl.get_integerv)(texture_binding_pname(target), &mut binding) };
        texture_bindings.push((target, binding));
    }
    unsafe { (gl.active_texture)(active_texture as u32) };
    let mut pixel_pack_buffer = 0i32;
    let mut copy_read_buffer = 0i32;
    let mut read_framebuffer = 0i32;
    let mut read_buffer = 0i32;
    let mut pack = Vec::with_capacity(PACK_STATES.len());
    unsafe {
        (gl.get_integerv)(md::gl::PIXEL_PACK_BUFFER_BINDING, &mut pixel_pack_buffer);
        (gl.get_integerv)(md::gl::COPY_READ_BUFFER_BINDING, &mut copy_read_buffer);
        (gl.get_integerv)(md::gl::READ_FRAMEBUFFER_BINDING, &mut read_framebuffer);
        (gl.get_integerv)(md::gl::READ_BUFFER, &mut read_buffer);
        for pname in PACK_STATES {
            let mut value = 0i32;
            (gl.get_integerv)(pname, &mut value);
            pack.push((pname, value));
        }
    }
    ReadState {
        active_texture,
        texture_bindings,
        pixel_pack_buffer,
        copy_read_buffer,
        read_framebuffer,
        read_buffer,
        pack,
    }
}

fn restore_read_state(gl: &Gl, state: &ReadState) {
    unsafe {
        (gl.active_texture)(md::gl::TEXTURE0);
        for (target, binding) in &state.texture_bindings {
            (gl.bind_texture)(*target, *binding as u32);
        }
        (gl.active_texture)(state.active_texture as u32);
        (gl.bind_buffer)(md::gl::PIXEL_PACK_BUFFER, state.pixel_pack_buffer as u32);
        (gl.bind_buffer)(md::gl::COPY_READ_BUFFER, state.copy_read_buffer as u32);
        for (pname, value) in &state.pack {
            (gl.pixel_store_i)(*pname, *value);
        }
        (gl.bind_framebuffer)(md::gl::READ_FRAMEBUFFER, state.read_framebuffer as u32);
        (gl.read_buffer)(state.read_buffer as u32);
    }
}

pub fn history_probe(
    capture: &Capture,
    frame: u32,
    probes: &[(u32, Vec<ObjectId>)],
) -> Result<Vec<BTreeMap<ObjectId, Vec<u8>>>, GlError> {
    let entry = capture.check_replayable(frame)?;
    let (width, height) = present_size(capture, frame);
    let desired = requested_context(capture);
    let window = ContextLease::acquire(width, height, desired, requested_pixel_format(capture))?;
    let gl = unsafe { Gl::load(window.context().module_ptr()).map_err(opengl_error)? };
    if window.reused() {
        reset_replay_context(&gl);
    }
    let mut engine = Engine::new(capture, frame, gl, (width, height))?;
    drain_errors(&gl);
    let mut by_event: BTreeMap<u32, Vec<usize>> = BTreeMap::new();
    for (index, (event, _)) in probes.iter().enumerate() {
        by_event.entry(*event).or_default().push(index);
    }
    let mut results: Vec<Option<BTreeMap<ObjectId, Vec<u8>>>> =
        (0..probes.len()).map(|_| None).collect();
    let mut read_group = |engine: &Engine<'_>, indices: &[usize]| -> Result<(), GlError> {
        let state = save_read_state(&engine.gl);
        let mut group = BTreeMap::new();
        for &index in indices {
            for &resource in &probes[index].1 {
                let data = engine.read_resource(resource)?.ok_or_else(|| {
                    opengl_error(format!(
                        "OpenGL history probe could not read resource {}",
                        resource.raw()
                    ))
                })?;
                group.insert(resource, data);
            }
        }
        restore_read_state(&engine.gl, &state);
        for &index in indices {
            let mut probe = BTreeMap::new();
            for &resource in &probes[index].1 {
                if let Some(data) = group.get(&resource) {
                    probe.insert(resource, data.clone());
                }
            }
            results[index] = Some(probe);
        }
        Ok(())
    };
    if let Some(indices) = by_event.remove(&0) {
        read_group(&engine, &indices)?;
    }
    for (index, command) in entry.commands.iter().enumerate() {
        let event = index as u32 + 1;
        if let Some(edits) = capture.edits.get(&event) {
            for edit in edits {
                engine.apply_content_edit(edit.resource, &edit.data)?;
            }
        }
        engine.current_event = event;
        engine.execute(command, None)?;
        if let Some(indices) = by_event.remove(&event) {
            read_group(&engine, &indices)?;
        }
        if by_event.is_empty() {
            break;
        }
    }
    drop(read_group);
    unsafe { (gl.finish)() };
    Ok(results.into_iter().map(Option::unwrap_or_default).collect())
}

fn present_size(capture: &Capture, frame: u32) -> (u32, u32) {
    capture
        .frames
        .get(&frame)
        .and_then(|entry| entry.present)
        .map_or((256, 256), |present| {
            (present.width.max(1), present.height.max(1))
        })
}

pub fn replay(
    capture: &Capture,
    frame: u32,
    options: &ReplayOptions,
) -> Result<ReplayOutcome, GlError> {
    if options.variant.is_some() {
        return Err(opengl_error("replay variants are not supported"));
    }
    let entry = capture.check_replayable(frame)?;
    let (width, height) = present_size(capture, frame);
    let desired = requested_context(capture);
    let window = ContextLease::acquire(width, height, desired, requested_pixel_format(capture))?;
    let gl = unsafe { Gl::load(window.context().module_ptr()).map_err(opengl_error)? };
    if window.reused() {
        reset_replay_context(&gl);
    }
    let mut engine = Engine::new(capture, frame, gl, (width, height))?;
    engine.state_override = options.state.clone();
    drain_errors(&gl);
    let limit = options
        .boundary
        .map(|boundary| (boundary as usize).min(entry.commands.len()))
        .unwrap_or(entry.commands.len());
    let mut validation = ValidationReport::default();
    for (index, command) in entry.commands.iter().take(limit).enumerate() {
        let event = index as u32 + 1;
        if let Some(edits) = capture.edits.get(&event) {
            for edit in edits {
                engine.apply_content_edit(edit.resource, &edit.data)?;
            }
        }
        engine.current_event = event;
        engine.execute(command, options.validate.then_some(&mut validation))?;
    }
    unsafe { (gl.finish)() };
    let requested: BTreeSet<ObjectId> = options.readback.iter().copied().collect();
    let mut comparison = Comparison {
        identical: true,
        ..Default::default()
    };
    let mut readback = BTreeMap::new();
    if let Some(boundary) = options.boundary {
        for id in &requested {
            if let Some(data) = engine.read_resource(*id)? {
                readback.insert(*id, data);
            }
        }
        comparison.warnings = engine.warnings.clone();
        if options.validate {
            comparison.validation = Some(validation);
        }
        let _ = boundary;
        return Ok(ReplayOutcome {
            comparison,
            readback,
        });
    }
    let mut ids: BTreeSet<ObjectId> = requested.clone();
    if options.compare {
        ids.extend(engine.end_content_resources());
    }
    let mut actual: BTreeMap<ObjectId, Vec<u8>> = BTreeMap::new();
    for id in &ids {
        if let Some(data) = engine.read_resource(*id)? {
            actual.insert(*id, data);
        }
    }
    if options.compare {
        for id in &ids {
            let Some(captured) = capture.content(frame, *id, ContentStage::End) else {
                continue;
            };
            let Some(actual_data) = actual.get(id) else {
                continue;
            };
            engine.compare_resource(
                *id,
                captured,
                actual_data,
                options.image_compare,
                &mut comparison,
            );
        }
        comparison.proven = comparison.resources > 0 && comparison.bytes > 0;
        comparison.identical = comparison.proven && comparison.differing == 0;
    }
    for id in &requested {
        if let Some(data) = actual.get(id) {
            readback.insert(*id, data.clone());
        }
    }
    comparison.warnings = engine.warnings.clone();
    if options.validate {
        comparison.validation = Some(validation);
    }
    Ok(ReplayOutcome {
        comparison,
        readback,
    })
}

pub fn profile(
    capture: &Capture,
    frame: u32,
    validate: bool,
    _counters: bool,
) -> Result<Profile, GlError> {
    let entry = capture.check_replayable(frame)?;
    let (width, height) = present_size(capture, frame);
    let setup_start = Instant::now();
    let desired = requested_context(capture);
    let window = ContextLease::acquire(width, height, desired, requested_pixel_format(capture))?;
    let gl = unsafe { Gl::load(window.context().module_ptr()).map_err(opengl_error)? };
    if window.reused() {
        reset_replay_context(&gl);
    }
    let mut engine = Engine::new(capture, frame, gl, (width, height))?;
    drain_errors(&gl);
    let setup_nanos = setup_start.elapsed().as_nanos() as u64;
    let mut validation = ValidationReport::default();
    let mut samples = Vec::with_capacity(entry.commands.len());
    let replay_start = Instant::now();
    for (index, command) in entry.commands.iter().enumerate() {
        let start = Instant::now();
        engine.current_event = index as u32 + 1;
        engine.execute(command, validate.then_some(&mut validation))?;
        let nanos = start.elapsed().as_nanos() as f64;
        samples.push(ProfileSample {
            event: index as u32 + 1,
            nanos: Some(nanos),
            counters: Vec::new(),
        });
    }
    unsafe { (gl.finish)() };
    let replay_nanos = replay_start.elapsed().as_nanos() as u64;
    let readback_start = Instant::now();
    if validate {
        while let Some(error) = gl_error(&gl) {
            validation.messages.push(format!("glGetError 0x{error:x}"));
            validation.errors += 1;
        }
    }
    let readback_nanos = readback_start.elapsed().as_nanos() as u64;
    let total_nanos = setup_nanos + replay_nanos + readback_nanos;
    Ok(Profile {
        frame,
        phases: vec![
            ProfilePhase {
                name: "setup",
                nanos: setup_nanos,
            },
            ProfilePhase {
                name: "replay",
                nanos: replay_nanos,
            },
            ProfilePhase {
                name: "readback",
                nanos: readback_nanos,
            },
        ],
        commands: entry.commands.len(),
        resources: capture.resources.len(),
        submissions: 1,
        total_nanos,
        validation: validate.then_some(validation),
        samples: Some(samples),
        diagnostics: engine.warnings.clone(),
    })
}
