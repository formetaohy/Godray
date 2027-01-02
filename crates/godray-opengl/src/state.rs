use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use godray_core::ObjectId;
use godray_model::ContentCaptureStats;
use godray_model::ContentStage;
use godray_model::opengl as md;

use crate::gl::Gl;

pub struct Settings {
    pub path: Option<PathBuf>,
    pub first: u32,
    pub last: u32,
    pub frames: u32,
    pub capture_id: Option<u64>,
    pub max_bytes: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ParamValue {
    Int(i64),
    Float(f32),
    Floats([f32; 4]),
}

pub struct ResourceState {
    pub desc: md::ResourceDesc,
    pub alive: bool,
    pub created_frame: Option<u32>,
}

#[derive(Clone)]
pub struct VertexAttrib {
    pub enabled: bool,
    pub size: i32,
    pub kind: u32,
    pub normalized: bool,
    pub integer: bool,
    pub stride: i32,
    pub offset: u64,
    pub buffer: ObjectId,
    pub divisor: u32,
    pub binding: u32,
    pub bound_storage: bool,
}

impl Default for VertexAttrib {
    fn default() -> Self {
        Self {
            enabled: false,
            size: 4,
            kind: md::gl::FLOAT,
            normalized: false,
            integer: false,
            stride: 0,
            offset: 0,
            buffer: ObjectId::NONE,
            divisor: 0,
            binding: 0,
            bound_storage: false,
        }
    }
}

#[derive(Clone, Copy)]
pub struct VertexBinding {
    pub buffer: ObjectId,
    pub offset: u64,
    pub stride: u32,
    pub divisor: u32,
}

impl Default for VertexBinding {
    fn default() -> Self {
        Self {
            buffer: ObjectId::NONE,
            offset: 0,
            stride: 0,
            divisor: 0,
        }
    }
}

#[derive(Clone)]
pub struct VaoState {
    pub attribs: BTreeMap<u32, VertexAttrib>,
    pub bindings: BTreeMap<u32, VertexBinding>,
    pub element_buffer: ObjectId,
}

impl Default for VaoState {
    fn default() -> Self {
        Self {
            attribs: BTreeMap::new(),
            bindings: BTreeMap::new(),
            element_buffer: ObjectId::NONE,
        }
    }
}

#[derive(Clone)]
pub struct FramebufferAttachment {
    pub texture: ObjectId,
    pub renderbuffer: ObjectId,
    pub level: i32,
    pub layer: Option<i32>,
}

#[derive(Clone)]
pub struct FramebufferState {
    pub attachments: BTreeMap<u32, FramebufferAttachment>,
    pub draw_buffers: Vec<u32>,
    pub read_buffer: u32,
    pub parameters: BTreeMap<u32, i32>,
}

impl FramebufferState {
    fn new(default: bool) -> Self {
        Self {
            attachments: BTreeMap::new(),
            draw_buffers: if default {
                vec![md::gl::BACK]
            } else {
                vec![md::gl::COLOR_ATTACHMENT0]
            },
            read_buffer: if default {
                md::gl::BACK
            } else {
                md::gl::COLOR_ATTACHMENT0
            },
            parameters: BTreeMap::new(),
        }
    }
}

#[derive(Clone)]
pub struct UniformValue {
    pub kind: md::UniformKind,
    pub count: u32,
    pub data: Vec<u8>,
}

#[derive(Clone, Default)]
pub struct ProgramState {
    pub shaders: Vec<ObjectId>,
    pub attribute_bindings: BTreeMap<u32, String>,
    pub transform_varyings: Vec<String>,
    pub transform_mode: u32,
    pub uniforms: BTreeMap<i32, UniformValue>,
    pub info: Option<md::ProgramInfo>,
}

#[derive(Clone)]
pub struct ShaderState {
    pub stage: md::ShaderStage,
    pub source: Vec<u8>,
}

#[derive(Clone, Default)]
pub struct TextureParams {
    pub params: BTreeMap<u32, ParamValue>,
}

#[derive(Clone, Default)]
pub struct SamplerParams {
    pub params: BTreeMap<u32, ParamValue>,
}

#[derive(Clone)]
pub struct QueryState {
    pub target: u32,
    pub active: bool,
    pub ended: bool,
    pub name: u32,
}

pub struct Mapping {
    pub buffer: ObjectId,
    pub offset: i64,
    pub length: i64,
    pub pointer: usize,
    pub access: u32,
    pub snapshot: Option<Vec<u8>>,
}

fn changed_spans(previous: &[u8], current: &[u8]) -> Vec<std::ops::Range<usize>> {
    let length = previous.len().min(current.len());
    let mut spans = Vec::new();
    let mut index = 0;
    while index < length {
        while index < length && previous[index] == current[index] {
            index += 1;
        }
        if index >= length {
            break;
        }
        let start = index;
        let mut last = index;
        while index < length && index - last <= 16 {
            if previous[index] != current[index] {
                last = index;
            }
            index += 1;
        }
        spans.push(start..last + 1);
    }
    spans
}

#[derive(Clone, Copy)]
pub enum VertexAttribConstant {
    Float([f32; 4]),
    Int([i32; 4]),
    Uint([u32; 4]),
}

#[derive(Clone, Copy, Default)]
pub struct BlendTargetState {
    pub source_rgb: u32,
    pub destination_rgb: u32,
    pub source_alpha: u32,
    pub destination_alpha: u32,
    pub equation_rgb: u32,
    pub equation_alpha: u32,
}

#[derive(Clone, Copy, Default)]
pub struct StencilFace {
    pub function: u32,
    pub reference: i32,
    pub mask: u32,
    pub fail: u32,
    pub depth_fail: u32,
    pub pass: u32,
    pub write_mask: u32,
}

pub struct ShadowState {
    pub enables: BTreeMap<u32, bool>,
    pub viewport: [f32; 4],
    pub scissor: [i32; 4],
    pub depth_func: u32,
    pub depth_mask: bool,
    pub depth_range: [f64; 2],
    pub clear_color: [f32; 4],
    pub clear_depth: f64,
    pub clear_stencil: i32,
    pub blend_source_rgb: u32,
    pub blend_destination_rgb: u32,
    pub blend_source_alpha: u32,
    pub blend_destination_alpha: u32,
    pub blend_equation_rgb: u32,
    pub blend_equation_alpha: u32,
    pub blend_targets: BTreeMap<u32, BlendTargetState>,
    pub blend_color: [f32; 4],
    pub color_mask: [bool; 4],
    pub cull_face: u32,
    pub front_face: u32,
    pub polygon_mode_front: u32,
    pub polygon_mode_back: u32,
    pub polygon_offset_factor: f32,
    pub polygon_offset_units: f32,
    pub line_width: f32,
    pub point_size: f32,
    pub stencil_front: StencilFace,
    pub stencil_back: StencilFace,
    pub logic_op: u32,
    pub clip_origin: u32,
    pub clip_depth: u32,
    pub provoking_vertex: u32,
    pub sample_mask: u32,
    pub sample_coverage_value: f32,
    pub sample_coverage_invert: bool,
    pub primitive_restart_index: u32,
    pub vertex_attrib_constants: BTreeMap<u32, VertexAttribConstant>,
    pub pixel_store: BTreeMap<u32, i32>,
    pub active_texture: u32,
    pub bound_textures: BTreeMap<(u32, u32), ObjectId>,
    pub bound_samplers: BTreeMap<u32, ObjectId>,
    pub bound_buffers: BTreeMap<u32, ObjectId>,
    pub indexed_buffers: BTreeMap<(u32, u32), (ObjectId, i64, i64)>,
    pub bound_images: BTreeMap<u32, ObjectId>,
    pub current_program: ObjectId,
    pub current_vao: ObjectId,
    pub bound_read_framebuffer: ObjectId,
    pub bound_draw_framebuffer: ObjectId,
    pub bound_renderbuffer: ObjectId,
}

impl ShadowState {
    fn new(default_framebuffer: ObjectId) -> Self {
        let face = StencilFace {
            function: md::gl::ALWAYS,
            reference: 0,
            mask: u32::MAX,
            fail: md::gl::KEEP,
            depth_fail: md::gl::KEEP,
            pass: md::gl::KEEP,
            write_mask: u32::MAX,
        };
        let mut pixel_store = BTreeMap::new();
        pixel_store.insert(md::gl::PACK_ALIGNMENT, 4);
        pixel_store.insert(md::gl::UNPACK_ALIGNMENT, 4);
        Self {
            enables: BTreeMap::new(),
            viewport: [0.0, 0.0, 0.0, 0.0],
            scissor: [0, 0, 0, 0],
            depth_func: md::gl::LESS,
            depth_mask: true,
            depth_range: [0.0, 1.0],
            clear_color: [0.0; 4],
            clear_depth: 1.0,
            clear_stencil: 0,
            blend_source_rgb: md::gl::ONE,
            blend_destination_rgb: md::gl::ZERO,
            blend_source_alpha: md::gl::ONE,
            blend_destination_alpha: md::gl::ZERO,
            blend_equation_rgb: md::gl::FUNC_ADD,
            blend_equation_alpha: md::gl::FUNC_ADD,
            blend_targets: BTreeMap::new(),
            blend_color: [0.0; 4],
            color_mask: [true; 4],
            cull_face: md::gl::BACK,
            front_face: md::gl::CCW,
            polygon_mode_front: md::gl::FILL,
            polygon_mode_back: md::gl::FILL,
            polygon_offset_factor: 0.0,
            polygon_offset_units: 0.0,
            line_width: 1.0,
            point_size: 1.0,
            stencil_front: face,
            stencil_back: face,
            logic_op: md::gl::COPY,
            clip_origin: 0x8CA1,
            clip_depth: 0x935E,
            provoking_vertex: 0x8E4E,
            sample_mask: u32::MAX,
            sample_coverage_value: 1.0,
            sample_coverage_invert: false,
            primitive_restart_index: 0,
            vertex_attrib_constants: BTreeMap::new(),
            pixel_store,
            active_texture: 0,
            bound_textures: BTreeMap::new(),
            bound_samplers: BTreeMap::new(),
            bound_buffers: BTreeMap::new(),
            indexed_buffers: BTreeMap::new(),
            bound_images: BTreeMap::new(),
            current_program: ObjectId::NONE,
            current_vao: ObjectId::NONE,
            bound_read_framebuffer: default_framebuffer,
            bound_draw_framebuffer: default_framebuffer,
            bound_renderbuffer: ObjectId::NONE,
        }
    }

    fn cap_enabled(&self, cap: u32) -> bool {
        self.enables
            .get(&cap)
            .copied()
            .unwrap_or(matches!(cap, md::gl::DITHER | md::gl::MULTISAMPLE))
    }
}

pub struct ActiveFrame {
    pub frame: u32,
    pub commands: Vec<md::Command>,
    pub start: BTreeMap<ObjectId, Vec<u8>>,
    pub attempted: BTreeSet<ObjectId>,
    pub touched: BTreeSet<ObjectId>,
    pub queries: BTreeSet<ObjectId>,
    pub stats: ContentCaptureStats,
}

pub struct CaptureState {
    pub gl: Option<Gl>,
    pub module: usize,
    pub ready: bool,
    pub failed: Option<String>,
    pub settings: Settings,
    pub frames_done: u32,
    pub next_id: u32,
    pub records: Vec<md::Record>,
    pub resources: BTreeMap<ObjectId, ResourceState>,
    pub labels: BTreeMap<ObjectId, String>,
    pub textures: HashMap<u32, ObjectId>,
    pub buffers: HashMap<u32, ObjectId>,
    pub shaders: HashMap<u32, ObjectId>,
    pub programs: HashMap<u32, ObjectId>,
    pub vaos: HashMap<u32, ObjectId>,
    pub framebuffers: HashMap<u32, ObjectId>,
    pub renderbuffers: HashMap<u32, ObjectId>,
    pub samplers: HashMap<u32, ObjectId>,
    pub queries: HashMap<u32, ObjectId>,
    pub syncs: HashMap<usize, ObjectId>,
    pub shader_states: BTreeMap<ObjectId, ShaderState>,
    pub program_states: BTreeMap<ObjectId, ProgramState>,
    pub texture_params: BTreeMap<ObjectId, TextureParams>,
    pub sampler_params: BTreeMap<ObjectId, SamplerParams>,
    pub vao_states: BTreeMap<ObjectId, VaoState>,
    pub framebuffer_states: BTreeMap<ObjectId, FramebufferState>,
    pub query_states: BTreeMap<ObjectId, QueryState>,
    pub shadow: ShadowState,
    pub mappings: Vec<Mapping>,
    pub active: Option<ActiveFrame>,
    pub present_image: ObjectId,
    pub default_framebuffer: ObjectId,
    pub present_size: (u32, u32),
    pub capture_info: Option<md::CaptureInfo>,
    pub device_info: Option<md::DeviceInfo>,
    pub warnings: Vec<String>,
    pub diagnostics: Vec<godray_model::DiagnosticMessage>,
    pub finished: bool,
    pub pending_finish: bool,
    pub max_texture_units: u32,
    pub max_draw_buffers: u32,
    pub warned_pixel_format: BTreeSet<u32>,
}

static STATE: OnceLock<Mutex<CaptureState>> = OnceLock::new();
static FINISHED: AtomicBool = AtomicBool::new(false);

thread_local! {
    static INTERNAL: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

pub fn internal() -> bool {
    INTERNAL.with(|value| value.get())
}

pub struct InternalGuard(bool);

impl Drop for InternalGuard {
    fn drop(&mut self) {
        INTERNAL.with(|value| value.set(self.0));
    }
}

pub fn internal_guard() -> InternalGuard {
    let previous = INTERNAL.with(|value| value.replace(true));
    InternalGuard(previous)
}

pub fn lock() -> Option<std::sync::MutexGuard<'static, CaptureState>> {
    let state = STATE.get()?;
    Some(
        state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()),
    )
}

pub fn set_state(mutex: Mutex<CaptureState>) -> bool {
    STATE.set(mutex).is_ok()
}

fn publish_failure(destination: &std::path::Path, message: &str) {
    let mut path = destination.as_os_str().to_owned();
    path.push(".failure");
    let _ = std::fs::write(PathBuf::from(path), message);
}

pub fn failure_message(message: &str) {
    eprintln!("w {message}");
}

pub fn record(action: impl FnOnce(&mut CaptureState)) {
    if internal() || FINISHED.load(Ordering::Acquire) {
        return;
    }
    let Some(mut state) = lock() else {
        return;
    };
    if state.finished {
        return;
    }
    if !state.ready && state.failed.is_none() {
        state.initialize();
    }
    if state.failed.is_none() {
        action(&mut state);
    }
    if let Some(error) = state.failed.take() {
        failure_message(&format!("OpenGL capture ended: {error}"));
        let id = state.settings.capture_id.take();
        let path = state.settings.path.take();
        if let Some(path) = &path {
            publish_failure(path, &error);
        }
        if let Some(id) = id
            && let Some(control) = godray_control::global()
        {
            control.finish(id, Err(error));
        }
        state.finished = true;
        state.active = None;
        FINISHED.store(true, Ordering::Release);
    }
}

pub fn write_now(state: &mut CaptureState) -> Result<(), String> {
    let path = state
        .settings
        .path
        .clone()
        .ok_or_else(|| "no capture path".to_owned())?;
    let mut records = Vec::new();
    if let Some(info) = &state.capture_info {
        records.push(md::Record::CaptureInfo(info.clone()));
    }
    records.push(md::Record::CaptureEnvironment(
        godray_core::CaptureEnvironment::current(),
    ));
    if let Some(info) = &state.device_info {
        records.push(md::Record::Device(info.clone()));
    }
    for (&id, resource) in &state.resources {
        let include = match resource.desc.kind {
            md::ResourceKind::Sync => resource.created_frame.is_some(),
            md::ResourceKind::Shader(_) | md::ResourceKind::Program => true,
            _ => {
                resource.alive
                    || resource.created_frame.is_some()
                    || id == state.present_image
                    || id == state.default_framebuffer
            }
        };
        if include {
            records.push(md::Record::Resource {
                id,
                resource: resource.desc.clone(),
            });
        }
    }
    for (&id, name) in &state.labels {
        records.push(md::Record::ObjectNamed {
            id,
            name: name.clone(),
        });
    }
    for (&id, shader) in &state.shader_states {
        records.push(md::Record::Shader {
            id,
            stage: shader.stage,
            source: shader.source.clone(),
        });
    }
    for (&id, program) in &state.program_states {
        if let Some(info) = &program.info {
            records.push(md::Record::Program {
                id,
                info: info.clone(),
            });
        }
    }
    for warning in &state.warnings {
        records.push(md::Record::Warning(warning.clone()));
    }
    for diagnostic in &state.diagnostics {
        records.push(md::Record::Diagnostic(diagnostic.clone()));
    }
    records.extend(state.records.iter().cloned());
    let max_bytes = state.settings.max_bytes;
    crate::capture::write_limited(&path, &records, max_bytes)
        .map(|_| ())
        .map_err(|error| error.to_string())
}

pub fn finish_capture(state: &mut CaptureState) {
    let id = state.settings.capture_id.take();
    let path = state.settings.path.clone();
    state.finished = true;
    state.active = None;
    FINISHED.store(true, Ordering::Release);
    let result = write_now(state);
    match result {
        Ok(()) => {
            if let Some(id) = id
                && let Some(control) = godray_control::global()
            {
                control.finish(id, Ok(path.unwrap_or_default()));
            }
        }
        Err(error) => {
            failure_message(&format!("OpenGL capture write failed: {error}"));
            if let Some(path) = &path {
                publish_failure(path, &error);
            }
            if let Some(id) = id
                && let Some(control) = godray_control::global()
            {
                control.finish(id, Err(error));
            }
        }
    }
}

impl CaptureState {
    pub fn new(settings: Settings, module: *mut std::ffi::c_void) -> Self {
        let gl = None;
        let failed = None;
        let default_framebuffer = ObjectId::from_raw(1);
        let present_image = ObjectId::from_raw(2);
        let mut resources = BTreeMap::new();
        resources.insert(
            default_framebuffer,
            ResourceState {
                desc: md::ResourceDesc {
                    kind: md::ResourceKind::Framebuffer(md::FramebufferDesc { default: true }),
                },
                alive: true,
                created_frame: None,
            },
        );
        resources.insert(
            present_image,
            ResourceState {
                desc: md::ResourceDesc {
                    kind: md::ResourceKind::Texture(md::TextureDesc {
                        target: md::TextureTarget::Texture2D,
                        width: 0,
                        height: 0,
                        depth: 1,
                        mip_levels: 1,
                        samples: 0,
                        internal_format: md::gl::RGBA8,
                        pixel_format: Some(godray_image::PixelFormat::R8G8B8A8Unorm),
                    }),
                },
                alive: true,
                created_frame: None,
            },
        );
        let mut framebuffer_states = BTreeMap::new();
        framebuffer_states.insert(default_framebuffer, FramebufferState::new(true));
        let mut vao_states = BTreeMap::new();
        vao_states.insert(ObjectId::NONE, VaoState::default());
        Self {
            gl,
            module: module as usize,
            ready: false,
            failed,
            settings,
            frames_done: 0,
            next_id: 3,
            records: Vec::new(),
            resources,
            labels: BTreeMap::new(),
            textures: HashMap::new(),
            buffers: HashMap::new(),
            shaders: HashMap::new(),
            programs: HashMap::new(),
            vaos: HashMap::new(),
            framebuffers: HashMap::new(),
            renderbuffers: HashMap::new(),
            samplers: HashMap::new(),
            queries: HashMap::new(),
            syncs: HashMap::new(),
            shader_states: BTreeMap::new(),
            program_states: BTreeMap::new(),
            texture_params: BTreeMap::new(),
            sampler_params: BTreeMap::new(),
            vao_states,
            framebuffer_states,
            query_states: BTreeMap::new(),
            shadow: ShadowState::new(default_framebuffer),
            mappings: Vec::new(),
            active: None,
            present_image,
            default_framebuffer,
            present_size: (0, 0),
            capture_info: None,
            device_info: None,
            warnings: Vec::new(),
            diagnostics: Vec::new(),
            finished: false,
            pending_finish: false,
            max_texture_units: 16,
            max_draw_buffers: 8,
            warned_pixel_format: BTreeSet::new(),
        }
    }

    pub fn initialize(&mut self) {
        if self.ready {
            return;
        }
        if self.failed.is_some() {
            return;
        }
        let _guard = internal_guard();
        if self.gl.is_none() {
            match unsafe { Gl::load(self.module as *mut std::ffi::c_void) } {
                Ok(loaded) => self.gl = Some(loaded),
                Err(error) => {
                    self.failed = Some(error);
                    return;
                }
            }
        }
        let gl = self.gl.as_ref().expect("OpenGL functions loaded");
        let text = |name: u32| -> String {
            let pointer = unsafe { (gl.get_string)(name) };
            if pointer.is_null() {
                String::new()
            } else {
                unsafe { std::ffi::CStr::from_ptr(pointer) }
                    .to_string_lossy()
                    .into_owned()
            }
        };
        let mut pixel_format = current_pixel_format().unwrap_or_default();
        let sample_buffers = query_integer(gl, md::gl::SAMPLE_BUFFERS);
        pixel_format.samples = if sample_buffers > 0 {
            query_integer(gl, md::gl::SAMPLES).max(1)
        } else {
            1
        };
        let device = md::DeviceInfo {
            name: text(md::gl::RENDERER),
            vendor: text(md::gl::VENDOR),
            version: text(md::gl::VERSION),
            glsl_version: text(md::gl::SHADING_LANGUAGE_VERSION),
            profile: query_integer(gl, md::gl::CONTEXT_PROFILE_MASK),
            context_flags: query_integer(gl, md::gl::CONTEXT_FLAGS),
            pixel_format,
        };
        let max_units = query_integer(gl, md::gl::MAX_TEXTURE_IMAGE_UNITS).max(16);
        let max_draw_buffers = query_integer(gl, md::gl::MAX_DRAW_BUFFERS).max(1);
        self.max_texture_units = max_units;
        self.max_draw_buffers = max_draw_buffers;
        let executable = std::env::current_exe()
            .map(|path| path.display().to_string())
            .unwrap_or_default();
        self.capture_info = Some(md::CaptureInfo {
            tool_version: env!("CARGO_PKG_VERSION").to_owned(),
            executable,
            started_unix_seconds: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|duration| duration.as_secs())
                .unwrap_or(0),
            process_id: std::process::id(),
        });
        self.device_info = Some(device);
        let mut viewport = [0i32; 4];
        unsafe { (gl.get_integerv)(md::gl::VIEWPORT, viewport.as_mut_ptr()) };
        self.shadow.viewport = [
            viewport[0] as f32,
            viewport[1] as f32,
            viewport[2].max(0) as f32,
            viewport[3].max(0) as f32,
        ];
        let mut scissor = [0i32; 4];
        unsafe { (gl.get_integerv)(0x0C10, scissor.as_mut_ptr()) };
        self.shadow.scissor = scissor;
        if let Some(dc) = current_dc() {
            let size = window_client_size(dc);
            if size.0 > 0 && size.1 > 0 {
                self.present_size = size;
            }
        }
        if self.present_size == (0, 0) {
            self.present_size = (viewport[2].max(1) as u32, viewport[3].max(1) as u32);
        }
        self.ready = true;
    }

    fn allocate(&mut self, desc: md::ResourceDesc) -> ObjectId {
        let id = ObjectId::from_raw(self.next_id);
        self.next_id += 1;
        let created_frame = self.active.as_ref().map(|active| active.frame);
        self.resources.insert(
            id,
            ResourceState {
                desc,
                alive: true,
                created_frame,
            },
        );
        id
    }

    fn texture(&mut self, name: u32) -> ObjectId {
        if name == 0 {
            return ObjectId::NONE;
        }
        if let Some(&id) = self.textures.get(&name) {
            return id;
        }
        let id = self.allocate(md::ResourceDesc {
            kind: md::ResourceKind::Texture(md::TextureDesc {
                target: md::TextureTarget::Texture2D,
                width: 0,
                height: 0,
                depth: 0,
                mip_levels: 0,
                samples: 0,
                internal_format: 0,
                pixel_format: None,
            }),
        });
        self.textures.insert(name, id);
        self.texture_params.insert(id, TextureParams::default());
        id
    }

    fn buffer(&mut self, name: u32) -> ObjectId {
        if name == 0 {
            return ObjectId::NONE;
        }
        if let Some(&id) = self.buffers.get(&name) {
            return id;
        }
        let id = self.allocate(md::ResourceDesc {
            kind: md::ResourceKind::Buffer(md::BufferDesc { size: 0, usage: 0 }),
        });
        self.buffers.insert(name, id);
        id
    }

    fn shader(&mut self, name: u32) -> ObjectId {
        if let Some(&id) = self.shaders.get(&name) {
            return id;
        }
        let id = self.allocate(md::ResourceDesc {
            kind: md::ResourceKind::Shader(md::ShaderDesc {
                stage: md::ShaderStage::Vertex,
            }),
        });
        self.shaders.insert(name, id);
        id
    }

    fn program(&mut self, name: u32) -> ObjectId {
        if name == 0 {
            return ObjectId::NONE;
        }
        if let Some(&id) = self.programs.get(&name) {
            return id;
        }
        let id = self.allocate(md::ResourceDesc {
            kind: md::ResourceKind::Program,
        });
        self.programs.insert(name, id);
        self.program_states.insert(id, ProgramState::default());
        id
    }

    fn vao(&mut self, name: u32) -> ObjectId {
        if name == 0 {
            return ObjectId::NONE;
        }
        if let Some(&id) = self.vaos.get(&name) {
            return id;
        }
        let id = self.allocate(md::ResourceDesc {
            kind: md::ResourceKind::VertexArray,
        });
        self.vaos.insert(name, id);
        self.vao_states.insert(id, VaoState::default());
        id
    }

    fn framebuffer(&mut self, name: u32) -> ObjectId {
        if name == 0 {
            return self.default_framebuffer;
        }
        if let Some(&id) = self.framebuffers.get(&name) {
            return id;
        }
        let id = self.allocate(md::ResourceDesc {
            kind: md::ResourceKind::Framebuffer(md::FramebufferDesc { default: false }),
        });
        self.framebuffers.insert(name, id);
        self.framebuffer_states
            .insert(id, FramebufferState::new(false));
        id
    }

    fn renderbuffer(&mut self, name: u32) -> ObjectId {
        if name == 0 {
            return ObjectId::NONE;
        }
        if let Some(&id) = self.renderbuffers.get(&name) {
            return id;
        }
        let id = self.allocate(md::ResourceDesc {
            kind: md::ResourceKind::Renderbuffer(md::RenderbufferDesc {
                width: 0,
                height: 0,
                samples: 0,
                internal_format: 0,
                pixel_format: None,
            }),
        });
        self.renderbuffers.insert(name, id);
        id
    }

    fn sampler(&mut self, name: u32) -> ObjectId {
        if name == 0 {
            return ObjectId::NONE;
        }
        if let Some(&id) = self.samplers.get(&name) {
            return id;
        }
        let id = self.allocate(md::ResourceDesc {
            kind: md::ResourceKind::Sampler(md::SamplerDesc::default_state()),
        });
        self.samplers.insert(name, id);
        self.sampler_params.insert(id, SamplerParams::default());
        id
    }

    fn query(&mut self, name: u32, target: u32) -> ObjectId {
        if let Some(&id) = self.queries.get(&name) {
            return id;
        }
        let id = self.allocate(md::ResourceDesc {
            kind: md::ResourceKind::Query(md::QueryDesc { target }),
        });
        self.queries.insert(name, id);
        self.query_states.insert(
            id,
            QueryState {
                target,
                active: false,
                ended: false,
                name,
            },
        );
        id
    }

    fn gl(&self) -> &Gl {
        self.gl.as_ref().expect("OpenGL functions loaded")
    }

    fn push(&mut self, command: md::Command) {
        if let Some(active) = self.active.as_mut() {
            active.commands.push(command);
        }
    }

    fn desc(&self, id: ObjectId) -> Option<&md::ResourceDesc> {
        self.resources.get(&id).map(|resource| &resource.desc)
    }

    fn touch(&mut self, id: ObjectId) {
        if id.is_none() || self.active.is_none() {
            return;
        }
        let Some(resource) = self.resources.get(&id) else {
            return;
        };
        let snapshotable = match &resource.desc.kind {
            md::ResourceKind::Buffer(_) => true,
            md::ResourceKind::Texture(texture) => {
                texture.pixel_format.is_some()
                    && texture.samples <= 1
                    && texture.target != md::TextureTarget::TextureBuffer
                    && texture.mip_levels > 0
                    && texture.width > 0
            }
            _ => false,
        };
        let first_touch = match self.active.as_mut() {
            Some(active) => {
                active.touched.insert(id);
                snapshotable && active.attempted.insert(id)
            }
            None => false,
        };
        if first_touch {
            let data = self.capture_content(id);
            if let Some(data) = data
                && let Some(active) = self.active.as_mut()
            {
                active.start.insert(id, data);
            }
        }
        self.sync_mapped_buffer(id);
    }

    fn sync_mapped_buffer(&mut self, id: ObjectId) {
        let auto_sync = |mapping: &Mapping| {
            mapping.buffer == id
                && mapping.access & (md::gl::MAP_COHERENT_BIT | md::gl::MAP_FLUSH_EXPLICIT_BIT)
                    == md::gl::MAP_COHERENT_BIT
        };
        if !self.mappings.iter().any(auto_sync) {
            return;
        }
        let mut commands = Vec::new();
        for mapping in &mut self.mappings {
            if !auto_sync(mapping) || mapping.length <= 0 || mapping.pointer == 0 {
                continue;
            }
            let Ok(offset) = usize::try_from(mapping.offset) else {
                continue;
            };
            let length = mapping.length as usize;
            let current =
                unsafe { std::slice::from_raw_parts(mapping.pointer as *const u8, length) };
            match mapping.snapshot.as_mut() {
                Some(previous) if previous.len() == length => {
                    for span in changed_spans(previous, current) {
                        let data = current[span.clone()].to_vec();
                        let offset = mapping.offset + span.start as i64;
                        previous[span].copy_from_slice(&data);
                        commands.push(md::Command::BufferSubData {
                            buffer: mapping.buffer,
                            offset,
                            data,
                        });
                    }
                }
                _ => {
                    if let Some(start) = self
                        .active
                        .as_ref()
                        .and_then(|active| active.start.get(&id))
                        && let Some(gpu) = start.get(offset..offset.saturating_add(length))
                    {
                        for span in changed_spans(gpu, current) {
                            commands.push(md::Command::BufferSubData {
                                buffer: mapping.buffer,
                                offset: mapping.offset + span.start as i64,
                                data: current[span].to_vec(),
                            });
                        }
                    }
                    mapping.snapshot = Some(current.to_vec());
                }
            }
        }
        for command in commands {
            self.push(command);
        }
    }

    fn capture_content(&self, id: ObjectId) -> Option<Vec<u8>> {
        if id == self.present_image {
            return None;
        }
        let resource = self.resources.get(&id)?;
        let gl = self.gl();
        let _guard = internal_guard();
        match &resource.desc.kind {
            md::ResourceKind::Buffer(buffer) => {
                if buffer.size == 0 {
                    return None;
                }
                let size = usize::try_from(buffer.size).ok()?;
                let mut saved = [0i32; 1];
                unsafe { (gl.get_integerv)(md::gl::COPY_READ_BUFFER_BINDING, saved.as_mut_ptr()) };
                let name = find_name(&self.buffers, id)?;
                unsafe { (gl.bind_buffer)(md::gl::COPY_READ_BUFFER, name) };
                let mut data = vec![0u8; size];
                unsafe {
                    (gl.get_buffer_sub_data)(
                        md::gl::COPY_READ_BUFFER,
                        0,
                        buffer.size as isize,
                        data.as_mut_ptr().cast(),
                    )
                };
                unsafe { (gl.bind_buffer)(md::gl::COPY_READ_BUFFER, saved[0] as u32) };
                Some(data)
            }
            md::ResourceKind::Texture(texture) => self.capture_texture(id, texture),
            _ => None,
        }
    }

    fn capture_texture(&self, id: ObjectId, texture: &md::TextureDesc) -> Option<Vec<u8>> {
        let layout = crate::capture::texture_layout(texture).ok()?;
        let info = md::names::format_info(texture.internal_format)?;
        let name = find_name(&self.textures, id)?;
        let gl = self.gl();
        let unit = self.max_texture_units.saturating_sub(1);
        let mut saved_unit = [0i32; 1];
        unsafe { (gl.get_integerv)(md::gl::ACTIVE_TEXTURE, saved_unit.as_mut_ptr()) };
        unsafe { (gl.active_texture)(md::gl::TEXTURE0 + unit) };
        let base_target = texture_target_gl(texture.target);
        let mut saved_binding = [0i32; 1];
        let binding_pname = texture_binding_pname(base_target);
        unsafe { (gl.get_integerv)(binding_pname, saved_binding.as_mut_ptr()) };
        unsafe { (gl.bind_texture)(base_target, name) };
        let mut saved_pack = [0i32; 1];
        unsafe { (gl.get_integerv)(md::gl::PACK_ALIGNMENT, saved_pack.as_mut_ptr()) };
        unsafe { (gl.pixel_store_i)(md::gl::PACK_ALIGNMENT, 1) };
        let total = layout
            .last()
            .map(|slice| (slice.offset + slice.size) as usize)
            .unwrap_or(0);
        let mut data = vec![0u8; total];
        let array_target = matches!(
            texture.target,
            md::TextureTarget::Texture1DArray
                | md::TextureTarget::Texture2DArray
                | md::TextureTarget::TextureCubeMapArray
        );
        if array_target {
            for plane in info.planes {
                for mip in 0..texture.mip_levels.max(1) {
                    let slices: Vec<&crate::capture::SliceLayout> = layout
                        .iter()
                        .filter(|slice| slice.aspect == plane.aspect && slice.mip == mip)
                        .collect();
                    let Some(first) = slices.first() else {
                        continue;
                    };
                    let slice_size = first.size as usize;
                    let mut scratch = vec![0u8; slice_size * slices.len()];
                    let kind = if info.planes.len() > 1 {
                        plane.kind
                    } else {
                        info.kind
                    };
                    let format = if info.planes.len() > 1 {
                        plane.format
                    } else {
                        info.format
                    };
                    unsafe {
                        if info.compressed {
                            (gl.get_compressed_tex_image)(
                                base_target,
                                mip as i32,
                                scratch.as_mut_ptr().cast(),
                            );
                        } else {
                            (gl.get_tex_image)(
                                base_target,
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
                let len = slice.size as usize;
                let call_target = slice_target(base_target, slice.layer, &layout, texture);
                let plane = info
                    .planes
                    .iter()
                    .find(|plane| plane.aspect == slice.aspect)
                    .copied()
                    .unwrap_or(info.planes[0]);
                let destination = data[start..start + len].as_mut_ptr().cast();
                if info.compressed {
                    unsafe {
                        (gl.get_compressed_tex_image)(call_target, slice.mip as i32, destination)
                    };
                } else {
                    let kind = if info.planes.len() > 1 {
                        plane.kind
                    } else {
                        info.kind
                    };
                    let format = if info.planes.len() > 1 {
                        plane.format
                    } else {
                        info.format
                    };
                    unsafe {
                        (gl.get_tex_image)(call_target, slice.mip as i32, format, kind, destination)
                    };
                }
            }
        }
        unsafe { (gl.pixel_store_i)(md::gl::PACK_ALIGNMENT, saved_pack[0]) };
        unsafe { (gl.bind_texture)(base_target, saved_binding[0] as u32) };
        unsafe { (gl.active_texture)(saved_unit[0] as u32) };
        Some(data)
    }

    pub fn set_viewport(&mut self, x: i32, y: i32, width: i32, height: i32) {
        self.shadow.viewport = [x as f32, y as f32, width as f32, height as f32];
        self.push(md::Command::Viewport {
            x: x as f32,
            y: y as f32,
            width: width as f32,
            height: height as f32,
        });
    }

    pub fn set_scissor(&mut self, x: i32, y: i32, width: i32, height: i32) {
        self.shadow.scissor = [x, y, width, height];
        self.push(md::Command::Scissor {
            x,
            y,
            width,
            height,
        });
    }

    pub fn enable(&mut self, cap: u32) {
        self.shadow.enables.insert(cap, true);
        self.push(md::Command::Enable { cap });
    }

    pub fn disable(&mut self, cap: u32) {
        self.shadow.enables.insert(cap, false);
        self.push(md::Command::Disable { cap });
    }

    pub fn set_depth_func(&mut self, function: u32) {
        self.shadow.depth_func = function;
        self.push(md::Command::DepthFunc { function });
    }

    pub fn set_depth_mask(&mut self, write: bool) {
        self.shadow.depth_mask = write;
        self.push(md::Command::DepthMask { write });
    }

    pub fn set_depth_range(&mut self, near: f64, far: f64) {
        self.shadow.depth_range = [near, far];
        self.push(md::Command::DepthRange { near, far });
    }

    pub fn set_clear_color(&mut self, r: f32, g: f32, b: f32, a: f32) {
        self.shadow.clear_color = [r, g, b, a];
        self.push(md::Command::ClearColor { rgba: [r, g, b, a] });
    }

    pub fn set_clear_depth(&mut self, depth: f64) {
        self.shadow.clear_depth = depth;
        self.push(md::Command::ClearDepth { depth });
    }

    pub fn set_clear_stencil(&mut self, stencil: i32) {
        self.shadow.clear_stencil = stencil;
        self.push(md::Command::ClearStencil { stencil });
    }

    pub fn blend_func(&mut self, source: u32, destination: u32) {
        self.shadow.blend_source_rgb = source;
        self.shadow.blend_destination_rgb = destination;
        self.shadow.blend_source_alpha = source;
        self.shadow.blend_destination_alpha = destination;
        self.shadow.blend_targets.clear();
        self.push(md::Command::BlendFuncSeparate {
            source_rgb: source,
            destination_rgb: destination,
            source_alpha: source,
            destination_alpha: destination,
        });
    }

    pub fn blend_func_separate(
        &mut self,
        source_rgb: u32,
        destination_rgb: u32,
        source_alpha: u32,
        destination_alpha: u32,
    ) {
        self.shadow.blend_source_rgb = source_rgb;
        self.shadow.blend_destination_rgb = destination_rgb;
        self.shadow.blend_source_alpha = source_alpha;
        self.shadow.blend_destination_alpha = destination_alpha;
        self.shadow.blend_targets.clear();
        self.push(md::Command::BlendFuncSeparate {
            source_rgb,
            destination_rgb,
            source_alpha,
            destination_alpha,
        });
    }

    pub fn blend_equation(&mut self, equation: u32) {
        self.shadow.blend_equation_rgb = equation;
        self.shadow.blend_equation_alpha = equation;
        self.shadow.blend_targets.clear();
        self.push(md::Command::BlendEquationSeparate {
            rgb: equation,
            alpha: equation,
        });
    }

    pub fn blend_equation_separate(&mut self, rgb: u32, alpha: u32) {
        self.shadow.blend_equation_rgb = rgb;
        self.shadow.blend_equation_alpha = alpha;
        self.shadow.blend_targets.clear();
        self.push(md::Command::BlendEquationSeparate { rgb, alpha });
    }

    fn blend_target(&mut self, buffer: u32) -> &mut BlendTargetState {
        let shadow = &self.shadow;
        let fallback = BlendTargetState {
            source_rgb: shadow.blend_source_rgb,
            destination_rgb: shadow.blend_destination_rgb,
            source_alpha: shadow.blend_source_alpha,
            destination_alpha: shadow.blend_destination_alpha,
            equation_rgb: shadow.blend_equation_rgb,
            equation_alpha: shadow.blend_equation_alpha,
        };
        self.shadow.blend_targets.entry(buffer).or_insert(fallback)
    }

    pub fn blend_func_separate_indexed(
        &mut self,
        buffer: u32,
        source_rgb: u32,
        destination_rgb: u32,
        source_alpha: u32,
        destination_alpha: u32,
    ) {
        let target = self.blend_target(buffer);
        target.source_rgb = source_rgb;
        target.destination_rgb = destination_rgb;
        target.source_alpha = source_alpha;
        target.destination_alpha = destination_alpha;
        self.push(md::Command::BlendFuncSeparateIndexed {
            buffer,
            source_rgb,
            destination_rgb,
            source_alpha,
            destination_alpha,
        });
    }

    pub fn blend_equation_separate_indexed(&mut self, buffer: u32, rgb: u32, alpha: u32) {
        let target = self.blend_target(buffer);
        target.equation_rgb = rgb;
        target.equation_alpha = alpha;
        self.push(md::Command::BlendEquationSeparateIndexed { buffer, rgb, alpha });
    }

    pub fn blend_color(&mut self, r: f32, g: f32, b: f32, a: f32) {
        self.shadow.blend_color = [r, g, b, a];
        self.push(md::Command::BlendColor { rgba: [r, g, b, a] });
    }

    pub fn color_mask(&mut self, red: bool, green: bool, blue: bool, alpha: bool) {
        self.shadow.color_mask = [red, green, blue, alpha];
        self.push(md::Command::ColorMask {
            red,
            green,
            blue,
            alpha,
        });
    }

    pub fn cull_face(&mut self, mode: u32) {
        self.shadow.cull_face = mode;
        self.push(md::Command::CullFace { mode });
    }

    pub fn front_face(&mut self, mode: u32) {
        self.shadow.front_face = mode;
        self.push(md::Command::FrontFace { mode });
    }

    pub fn polygon_mode(&mut self, face: u32, mode: u32) {
        match face {
            md::gl::FRONT => self.shadow.polygon_mode_front = mode,
            md::gl::BACK => self.shadow.polygon_mode_back = mode,
            _ => {
                self.shadow.polygon_mode_front = mode;
                self.shadow.polygon_mode_back = mode;
            }
        }
        self.push(md::Command::PolygonMode { face, mode });
    }

    pub fn polygon_offset(&mut self, factor: f32, units: f32) {
        self.shadow.polygon_offset_factor = factor;
        self.shadow.polygon_offset_units = units;
        self.push(md::Command::PolygonOffset { factor, units });
    }

    pub fn point_size(&mut self, size: f32) {
        self.shadow.point_size = size;
        self.push(md::Command::PointSize { size });
    }

    pub fn line_width(&mut self, width: f32) {
        self.shadow.line_width = width;
        self.push(md::Command::LineWidth { width });
    }

    pub fn stencil_func(&mut self, function: u32, reference: i32, mask: u32) {
        for face in [
            &mut self.shadow.stencil_front,
            &mut self.shadow.stencil_back,
        ] {
            face.function = function;
            face.reference = reference;
            face.mask = mask;
        }
        self.push(md::Command::StencilFuncSeparate {
            face: md::gl::FRONT_AND_BACK,
            function,
            reference,
            mask,
        });
    }

    pub fn stencil_func_separate(&mut self, face: u32, function: u32, reference: i32, mask: u32) {
        self.stencil_faces_mut(face, |target| {
            target.function = function;
            target.reference = reference;
            target.mask = mask;
        });
        self.push(md::Command::StencilFuncSeparate {
            face,
            function,
            reference,
            mask,
        });
    }

    fn stencil_faces_mut(&mut self, face: u32, mut update: impl FnMut(&mut StencilFace)) {
        if matches!(face, md::gl::FRONT | md::gl::FRONT_AND_BACK) {
            update(&mut self.shadow.stencil_front);
        }
        if matches!(face, md::gl::BACK | md::gl::FRONT_AND_BACK) {
            update(&mut self.shadow.stencil_back);
        }
    }

    pub fn stencil_op(&mut self, fail: u32, depth_fail: u32, pass: u32) {
        for face in [
            &mut self.shadow.stencil_front,
            &mut self.shadow.stencil_back,
        ] {
            face.fail = fail;
            face.depth_fail = depth_fail;
            face.pass = pass;
        }
        self.push(md::Command::StencilOpSeparate {
            face: md::gl::FRONT_AND_BACK,
            fail,
            depth_fail,
            pass,
        });
    }

    pub fn stencil_op_separate(&mut self, face: u32, fail: u32, depth_fail: u32, pass: u32) {
        self.stencil_faces_mut(face, |target| {
            target.fail = fail;
            target.depth_fail = depth_fail;
            target.pass = pass;
        });
        self.push(md::Command::StencilOpSeparate {
            face,
            fail,
            depth_fail,
            pass,
        });
    }

    pub fn stencil_mask(&mut self, mask: u32) {
        self.shadow.stencil_front.write_mask = mask;
        self.shadow.stencil_back.write_mask = mask;
        self.push(md::Command::StencilMaskSeparate {
            face: md::gl::FRONT_AND_BACK,
            mask,
        });
    }

    pub fn stencil_mask_separate(&mut self, face: u32, mask: u32) {
        self.stencil_faces_mut(face, |target| target.write_mask = mask);
        self.push(md::Command::StencilMaskSeparate { face, mask });
    }

    pub fn logic_op(&mut self, op: u32) {
        self.shadow.logic_op = op;
        self.push(md::Command::LogicOp { op });
    }

    pub fn clip_control(&mut self, origin: u32, depth: u32) {
        self.shadow.clip_origin = origin;
        self.shadow.clip_depth = depth;
        self.push(md::Command::ClipControl { origin, depth });
    }

    pub fn provoking_vertex(&mut self, mode: u32) {
        self.shadow.provoking_vertex = mode;
        self.push(md::Command::ProvokingVertex { mode });
    }

    pub fn sample_mask(&mut self, mask: u32) {
        self.shadow.sample_mask = mask;
        self.push(md::Command::SampleMask { mask });
    }

    pub fn sample_coverage(&mut self, value: f32, invert: bool) {
        self.shadow.sample_coverage_value = value;
        self.shadow.sample_coverage_invert = invert;
        self.push(md::Command::SampleCoverage { value, invert });
    }

    pub fn primitive_restart_index(&mut self, index: u32) {
        self.shadow.primitive_restart_index = index;
        self.push(md::Command::PrimitiveRestartIndex { index });
    }

    pub fn pixel_store(&mut self, pname: u32, param: i32) {
        self.shadow.pixel_store.insert(pname, param);
        self.push(md::Command::PixelStore { pname, param });
    }

    pub fn clear(&mut self, mask: u32) {
        self.touch_bound_attachments();
        self.push(md::Command::Clear { mask });
    }

    pub fn clear_buffer(&mut self, buffer: u32, drawbuffer: i32, values: md::ClearValues) {
        let framebuffer = self.shadow.bound_draw_framebuffer;
        self.touch_framebuffer(framebuffer);
        self.push(md::Command::ClearFramebuffer {
            framebuffer,
            buffer,
            drawbuffer,
            values,
        });
    }

    fn touch_bound_attachments(&mut self) {
        let fb = self.shadow.bound_draw_framebuffer;
        self.touch_framebuffer(fb);
    }

    pub fn bind_texture(&mut self, target: u32, name: u32) {
        let unit = self.shadow.active_texture;
        let id = self.texture(name);
        if !id.is_none() {
            self.resources
                .entry(id)
                .and_modify(|resource| resource.alive = true);
        }
        self.shadow.bound_textures.insert((unit, target), id);
        self.push(md::Command::BindTexture {
            unit,
            target,
            texture: id,
        });
    }

    pub fn active_texture(&mut self, unit: u32) {
        self.shadow.active_texture = unit.saturating_sub(md::gl::TEXTURE0);
    }

    pub fn bind_sampler(&mut self, unit: u32, name: u32) {
        let id = self.sampler(name);
        self.shadow.bound_samplers.insert(unit, id);
        self.push(md::Command::BindSampler { unit, sampler: id });
    }

    pub fn texture_parameter(&mut self, target: u32, pname: u32, value: ParamValue) {
        let unit = self.shadow.active_texture;
        let id = self
            .shadow
            .bound_textures
            .get(&(unit, target))
            .copied()
            .unwrap_or(ObjectId::NONE);
        if id.is_none() {
            return;
        }
        self.texture_params
            .entry(id)
            .or_default()
            .params
            .insert(pname, value);
        match value {
            ParamValue::Int(param) => self.push(md::Command::TextureParameter {
                texture: id,
                pname,
                param,
            }),
            ParamValue::Float(value) => self.push(md::Command::TextureParameterFloat {
                texture: id,
                pname,
                value,
            }),
            ParamValue::Floats(values) => self.push(md::Command::TextureParameterFloats {
                texture: id,
                pname,
                values,
            }),
        }
    }

    pub fn sampler_parameter(&mut self, name: u32, pname: u32, value: ParamValue) {
        let id = self.sampler(name);
        if id.is_none() {
            return;
        }
        self.sampler_params
            .entry(id)
            .or_default()
            .params
            .insert(pname, value);
        match value {
            ParamValue::Int(param) => self.push(md::Command::SamplerParameter {
                sampler: id,
                pname,
                param,
            }),
            ParamValue::Float(value) => self.push(md::Command::SamplerParameterFloat {
                sampler: id,
                pname,
                value,
            }),
            ParamValue::Floats(values) => self.push(md::Command::SamplerParameterFloats {
                sampler: id,
                pname,
                values,
            }),
        }
    }

    pub fn bind_buffer(&mut self, target: u32, name: u32) {
        let id = self.buffer(name);
        if target == md::gl::ELEMENT_ARRAY_BUFFER {
            let vao = self.shadow.current_vao;
            self.vao_states.entry(vao).or_default().element_buffer = id;
        } else {
            self.shadow.bound_buffers.insert(target, id);
        }
        self.push(md::Command::BindBuffer { target, buffer: id });
    }

    pub fn bind_buffer_base(&mut self, target: u32, index: u32, name: u32) {
        let id = self.buffer(name);
        self.shadow
            .indexed_buffers
            .insert((target, index), (id, 0, 0));
        self.shadow.bound_buffers.insert(target, id);
        self.push(md::Command::BindBufferBase {
            target,
            index,
            buffer: id,
        });
    }

    pub fn bind_buffer_range(
        &mut self,
        target: u32,
        index: u32,
        name: u32,
        offset: i64,
        size: i64,
    ) {
        let id = self.buffer(name);
        self.shadow
            .indexed_buffers
            .insert((target, index), (id, offset, size));
        self.shadow.bound_buffers.insert(target, id);
        self.push(md::Command::BindBufferRange {
            target,
            index,
            buffer: id,
            offset,
            size,
        });
    }

    fn bound_buffer(&self, target: u32) -> ObjectId {
        if target == md::gl::ELEMENT_ARRAY_BUFFER {
            self.vao_states
                .get(&self.shadow.current_vao)
                .map_or(ObjectId::NONE, |vao| vao.element_buffer)
        } else {
            self.shadow
                .bound_buffers
                .get(&target)
                .copied()
                .unwrap_or(ObjectId::NONE)
        }
    }

    fn unpack_source(&self, pointer: *const std::ffi::c_void, size: usize) -> md::TexSource {
        let packed = self
            .shadow
            .bound_buffers
            .get(&md::gl::PIXEL_UNPACK_BUFFER)
            .copied()
            .unwrap_or(ObjectId::NONE);
        if !packed.is_none() {
            return md::TexSource::Buffer(pointer as usize as u64);
        }
        if pointer.is_null() || size == 0 {
            return md::TexSource::Null;
        }
        let mut data = vec![0u8; size];
        unsafe { std::ptr::copy_nonoverlapping(pointer.cast::<u8>(), data.as_mut_ptr(), size) };
        md::TexSource::Client(data)
    }

    pub fn buffer_data(
        &mut self,
        target: u32,
        size: i64,
        pointer: *const std::ffi::c_void,
        usage: u32,
    ) {
        let id = self.bound_buffer(target);
        if id.is_none() {
            return;
        }
        self.touch(id);
        let bytes = if pointer.is_null() || size <= 0 {
            None
        } else {
            let mut data = vec![0u8; size as usize];
            unsafe {
                std::ptr::copy_nonoverlapping(
                    pointer.cast::<u8>(),
                    data.as_mut_ptr(),
                    size as usize,
                )
            };
            Some(data)
        };
        if let Some(resource) = self.resources.get_mut(&id)
            && let md::ResourceKind::Buffer(buffer) = &mut resource.desc.kind
        {
            buffer.size = size.max(0) as u64;
            buffer.usage = usage;
        }
        self.push(md::Command::BufferData {
            buffer: id,
            size: size.max(0) as u64,
            usage,
            data: bytes,
        });
    }

    pub fn buffer_sub_data(
        &mut self,
        target: u32,
        offset: i64,
        size: i64,
        pointer: *const std::ffi::c_void,
    ) {
        let id = self.bound_buffer(target);
        if id.is_none() || size <= 0 || pointer.is_null() {
            return;
        }
        self.touch(id);
        let mut data = vec![0u8; size as usize];
        unsafe {
            std::ptr::copy_nonoverlapping(pointer.cast::<u8>(), data.as_mut_ptr(), size as usize)
        };
        self.push(md::Command::BufferSubData {
            buffer: id,
            offset,
            data,
        });
    }

    pub fn buffer_storage(
        &mut self,
        target: u32,
        size: i64,
        pointer: *const std::ffi::c_void,
        flags: u32,
    ) {
        let id = self.bound_buffer(target);
        if id.is_none() {
            return;
        }
        self.touch(id);
        let bytes = if pointer.is_null() || size <= 0 {
            None
        } else {
            let mut data = vec![0u8; size as usize];
            unsafe {
                std::ptr::copy_nonoverlapping(
                    pointer.cast::<u8>(),
                    data.as_mut_ptr(),
                    size as usize,
                )
            };
            Some(data)
        };
        if let Some(resource) = self.resources.get_mut(&id)
            && let md::ResourceKind::Buffer(buffer) = &mut resource.desc.kind
        {
            buffer.size = size.max(0) as u64;
        }
        self.push(md::Command::BufferStorage {
            buffer: id,
            size: size.max(0) as u64,
            flags,
            data: bytes,
        });
    }

    pub fn map_buffer(&mut self, target: u32, access: u32, pointer: *mut std::ffi::c_void) {
        let id = self.bound_buffer(target);
        if id.is_none() || pointer.is_null() {
            return;
        }
        let length = self
            .desc(id)
            .and_then(|desc| desc.buffer_size())
            .unwrap_or(0) as i64;
        if access & md::gl::MAP_WRITE_BIT == 0 {
            return;
        }
        self.mappings.push(Mapping {
            buffer: id,
            offset: 0,
            length,
            pointer: pointer as usize,
            access,
            snapshot: None,
        });
    }

    pub fn map_buffer_range(
        &mut self,
        target: u32,
        offset: i64,
        length: i64,
        access: u32,
        pointer: *mut std::ffi::c_void,
    ) {
        let id = self.bound_buffer(target);
        if id.is_none() || pointer.is_null() {
            return;
        }
        if access & md::gl::MAP_WRITE_BIT == 0 {
            return;
        }
        self.mappings.push(Mapping {
            buffer: id,
            offset,
            length,
            pointer: pointer as usize,
            access,
            snapshot: None,
        });
    }

    pub fn unmap_buffer(&mut self, target: u32) {
        let id = self.bound_buffer(target);
        if id.is_none() {
            return;
        }
        let Some(position) = self
            .mappings
            .iter()
            .position(|mapping| mapping.buffer == id)
        else {
            return;
        };
        let mapping = self.mappings.remove(position);
        if mapping.length <= 0 || mapping.pointer == 0 {
            return;
        }
        self.touch(id);
        let mut data = vec![0u8; mapping.length as usize];
        unsafe {
            std::ptr::copy_nonoverlapping(
                mapping.pointer as *const u8,
                data.as_mut_ptr(),
                mapping.length as usize,
            )
        };
        self.push(md::Command::BufferSubData {
            buffer: id,
            offset: mapping.offset,
            data,
        });
    }

    pub fn touch_bound_buffer(&mut self, target: u32) {
        let id = self.bound_buffer(target);
        if !id.is_none() {
            self.touch(id);
        }
    }

    pub fn flush_mapped_buffer_range(&mut self, target: u32, offset: i64, length: i64) {
        if length <= 0 || offset < 0 {
            return;
        }
        let id = self.bound_buffer(target);
        if id.is_none() {
            return;
        }
        let Some(index) = self.mappings.iter().rposition(|entry| entry.buffer == id) else {
            return;
        };
        let mapping_offset = self.mappings[index].offset;
        let mapping_length = self.mappings[index].length;
        let pointer = self.mappings[index].pointer;
        if offset
            .checked_add(length)
            .is_none_or(|end| end > mapping_length)
        {
            return;
        }
        let start = mapping_offset + offset;
        let mut data = vec![0u8; length as usize];
        unsafe {
            std::ptr::copy_nonoverlapping(
                (pointer as *const u8).add(offset as usize),
                data.as_mut_ptr(),
                length as usize,
            );
        }
        if let Some(snapshot) = self.mappings[index].snapshot.as_mut()
            && snapshot.len() == mapping_length as usize
        {
            let begin = offset as usize;
            snapshot[begin..begin + length as usize].copy_from_slice(&data);
        }
        self.touch(id);
        self.push(md::Command::BufferSubData {
            buffer: id,
            offset: start,
            data,
        });
    }

    pub fn copy_buffer_sub_data(
        &mut self,
        read_target: u32,
        write_target: u32,
        read_offset: i64,
        write_offset: i64,
        size: i64,
    ) {
        let read_buffer = self.bound_buffer(read_target);
        let write_buffer = self.bound_buffer(write_target);
        self.touch(read_buffer);
        self.touch(write_buffer);
        self.push(md::Command::CopyBufferSubData {
            read_buffer,
            write_buffer,
            read_offset,
            write_offset,
            size,
        });
    }

    pub fn delete_textures(&mut self, names: &[u32]) {
        for &name in names {
            if let Some(id) = self.textures.remove(&name) {
                if let Some(resource) = self.resources.get_mut(&id) {
                    resource.alive = false;
                }
                self.texture_params.remove(&id);
                for bound in self.shadow.bound_textures.values_mut() {
                    if *bound == id {
                        *bound = ObjectId::NONE;
                    }
                }
            }
        }
    }

    pub fn delete_buffers(&mut self, names: &[u32]) {
        for &name in names {
            if let Some(id) = self.buffers.remove(&name) {
                if let Some(resource) = self.resources.get_mut(&id) {
                    resource.alive = false;
                }
                self.mappings.retain(|mapping| mapping.buffer != id);
                for bound in self.shadow.bound_buffers.values_mut() {
                    if *bound == id {
                        *bound = ObjectId::NONE;
                    }
                }
                for bound in self.shadow.indexed_buffers.values_mut() {
                    if bound.0 == id {
                        bound.0 = ObjectId::NONE;
                    }
                }
                for vao in self.vao_states.values_mut() {
                    if vao.element_buffer == id {
                        vao.element_buffer = ObjectId::NONE;
                    }
                    for attrib in vao.attribs.values_mut() {
                        if attrib.buffer == id {
                            attrib.buffer = ObjectId::NONE;
                        }
                    }
                    for binding in vao.bindings.values_mut() {
                        if binding.buffer == id {
                            binding.buffer = ObjectId::NONE;
                        }
                    }
                }
            }
        }
    }

    pub fn delete_programs(&mut self, names: &[u32]) {
        for &name in names {
            if let Some(id) = self.programs.remove(&name) {
                if let Some(resource) = self.resources.get_mut(&id) {
                    resource.alive = false;
                }
                if self.shadow.current_program == id {
                    self.shadow.current_program = ObjectId::NONE;
                }
            }
        }
    }

    pub fn delete_shaders(&mut self, names: &[u32]) {
        for &name in names {
            if let Some(id) = self.shaders.remove(&name)
                && let Some(resource) = self.resources.get_mut(&id)
            {
                resource.alive = false;
            }
        }
    }

    pub fn delete_vaos(&mut self, names: &[u32]) {
        for &name in names {
            if let Some(id) = self.vaos.remove(&name) {
                if let Some(resource) = self.resources.get_mut(&id) {
                    resource.alive = false;
                }
                self.vao_states.remove(&id);
                if self.shadow.current_vao == id {
                    self.shadow.current_vao = ObjectId::NONE;
                }
            }
        }
    }

    pub fn delete_framebuffers(&mut self, names: &[u32]) {
        for &name in names {
            if let Some(id) = self.framebuffers.remove(&name) {
                if let Some(resource) = self.resources.get_mut(&id) {
                    resource.alive = false;
                }
                self.framebuffer_states.remove(&id);
                if self.shadow.bound_draw_framebuffer == id {
                    self.shadow.bound_draw_framebuffer = self.default_framebuffer;
                }
                if self.shadow.bound_read_framebuffer == id {
                    self.shadow.bound_read_framebuffer = self.default_framebuffer;
                }
            }
        }
    }

    pub fn delete_renderbuffers(&mut self, names: &[u32]) {
        for &name in names {
            if let Some(id) = self.renderbuffers.remove(&name) {
                if let Some(resource) = self.resources.get_mut(&id) {
                    resource.alive = false;
                }
                if self.shadow.bound_renderbuffer == id {
                    self.shadow.bound_renderbuffer = ObjectId::NONE;
                }
            }
        }
    }

    pub fn delete_samplers(&mut self, names: &[u32]) {
        for &name in names {
            if let Some(id) = self.samplers.remove(&name) {
                if let Some(resource) = self.resources.get_mut(&id) {
                    resource.alive = false;
                }
                self.sampler_params.remove(&id);
                for bound in self.shadow.bound_samplers.values_mut() {
                    if *bound == id {
                        *bound = ObjectId::NONE;
                    }
                }
            }
        }
    }

    pub fn bind_vertex_array(&mut self, name: u32) {
        let id = self.vao(name);
        self.shadow.current_vao = id;
        self.push(md::Command::BindVertexArray { array: id });
    }

    fn vao_mut(&mut self) -> &mut VaoState {
        let id = self.shadow.current_vao;
        self.vao_states.entry(id).or_default()
    }

    pub fn vertex_attrib_pointer(
        &mut self,
        index: u32,
        size: i32,
        kind: u32,
        normalized: bool,
        stride: i32,
        pointer: *const std::ffi::c_void,
    ) {
        let buffer = self.bound_buffer(md::gl::ARRAY_BUFFER);
        let offset = pointer as usize as u64;
        let attrib = self.vao_mut().attribs.entry(index).or_default();
        attrib.size = size;
        attrib.kind = kind;
        attrib.normalized = normalized;
        attrib.integer = false;
        attrib.stride = stride;
        attrib.offset = offset;
        attrib.buffer = buffer;
        attrib.bound_storage = false;
        self.push(md::Command::VertexAttribPointer {
            index,
            size,
            kind,
            normalized,
            stride,
            offset,
            buffer,
        });
    }

    pub fn vertex_attrib_i_pointer(
        &mut self,
        index: u32,
        size: i32,
        kind: u32,
        stride: i32,
        pointer: *const std::ffi::c_void,
    ) {
        let buffer = self.bound_buffer(md::gl::ARRAY_BUFFER);
        let offset = pointer as usize as u64;
        let attrib = self.vao_mut().attribs.entry(index).or_default();
        attrib.size = size;
        attrib.kind = kind;
        attrib.normalized = false;
        attrib.integer = true;
        attrib.stride = stride;
        attrib.offset = offset;
        attrib.buffer = buffer;
        attrib.bound_storage = false;
        self.push(md::Command::VertexAttribIPointer {
            index,
            size,
            kind,
            stride,
            offset,
            buffer,
        });
    }

    pub fn enable_vertex_attrib_array(&mut self, index: u32) {
        self.vao_mut().attribs.entry(index).or_default().enabled = true;
        self.push(md::Command::EnableVertexAttribArray { index });
    }

    pub fn disable_vertex_attrib_array(&mut self, index: u32) {
        self.vao_mut().attribs.entry(index).or_default().enabled = false;
        self.push(md::Command::DisableVertexAttribArray { index });
    }

    pub fn vertex_attrib_divisor(&mut self, index: u32, divisor: u32) {
        self.vao_mut().attribs.entry(index).or_default().divisor = divisor;
        self.push(md::Command::VertexAttribDivisor { index, divisor });
    }

    pub fn vertex_attrib_float(&mut self, index: u32, values: [f32; 4]) {
        self.shadow
            .vertex_attrib_constants
            .insert(index, VertexAttribConstant::Float(values));
        self.push(md::Command::VertexAttribFloat { index, values });
    }

    pub fn vertex_attrib_int(&mut self, index: u32, values: [i32; 4]) {
        self.shadow
            .vertex_attrib_constants
            .insert(index, VertexAttribConstant::Int(values));
        self.push(md::Command::VertexAttribInt { index, values });
    }

    pub fn vertex_attrib_uint(&mut self, index: u32, values: [u32; 4]) {
        self.shadow
            .vertex_attrib_constants
            .insert(index, VertexAttribConstant::Uint(values));
        self.push(md::Command::VertexAttribUint { index, values });
    }

    pub fn vertex_attrib_format(
        &mut self,
        index: u32,
        size: i32,
        kind: u32,
        normalized: bool,
        offset: u32,
    ) {
        let attrib = self.vao_mut().attribs.entry(index).or_default();
        attrib.size = size;
        attrib.kind = kind;
        attrib.normalized = normalized;
        attrib.integer = false;
        attrib.offset = u64::from(offset);
        attrib.bound_storage = true;
        let binding = attrib.binding;
        self.push(md::Command::VertexAttribFormat {
            attribute: index,
            size,
            kind,
            normalized,
            offset,
            binding,
        });
    }

    pub fn vertex_attrib_i_format(&mut self, index: u32, size: i32, kind: u32, offset: u32) {
        let attrib = self.vao_mut().attribs.entry(index).or_default();
        attrib.size = size;
        attrib.kind = kind;
        attrib.normalized = false;
        attrib.integer = true;
        attrib.offset = u64::from(offset);
        attrib.bound_storage = true;
        let binding = attrib.binding;
        self.push(md::Command::VertexAttribIFormat {
            attribute: index,
            size,
            kind,
            offset,
            binding,
        });
    }

    pub fn vertex_attrib_binding(&mut self, index: u32, binding: u32) {
        self.vao_mut().attribs.entry(index).or_default().binding = binding;
        self.push(md::Command::VertexAttribBinding {
            attribute: index,
            binding,
        });
    }

    pub fn bind_vertex_buffer(&mut self, binding: u32, name: u32, offset: i64, stride: i32) {
        let buffer = self.buffer(name);
        self.vao_mut().bindings.insert(
            binding,
            VertexBinding {
                buffer,
                offset: offset as u64,
                stride: stride.max(0) as u32,
                divisor: 0,
            },
        );
        self.push(md::Command::BindVertexBuffer {
            binding,
            buffer,
            offset: offset.max(0) as u64,
            stride: stride.max(0) as u32,
        });
    }

    pub fn vertex_binding_divisor(&mut self, binding: u32, divisor: u32) {
        self.vao_mut().bindings.entry(binding).or_default().divisor = divisor;
        self.push(md::Command::VertexBindingDivisor { binding, divisor });
    }

    pub fn bind_framebuffer(&mut self, target: u32, name: u32) {
        let id = self.framebuffer(name);
        match target {
            md::gl::READ_FRAMEBUFFER => self.shadow.bound_read_framebuffer = id,
            md::gl::DRAW_FRAMEBUFFER => self.shadow.bound_draw_framebuffer = id,
            _ => {
                self.shadow.bound_read_framebuffer = id;
                self.shadow.bound_draw_framebuffer = id;
            }
        }
        self.push(md::Command::BindFramebuffer {
            target,
            framebuffer: id,
        });
    }

    fn target_framebuffer(&self, target: u32) -> ObjectId {
        match target {
            md::gl::READ_FRAMEBUFFER => self.shadow.bound_read_framebuffer,
            _ => self.shadow.bound_draw_framebuffer,
        }
    }

    pub fn framebuffer_texture_2d(
        &mut self,
        target: u32,
        attachment: u32,
        textarget: u32,
        texture_name: u32,
        level: i32,
    ) {
        let fb = self.target_framebuffer(target);
        let texture = self.texture(texture_name);
        let layer = if (md::gl::TEXTURE_CUBE_MAP_POSITIVE_X..=md::gl::TEXTURE_CUBE_MAP_NEGATIVE_Z)
            .contains(&textarget)
        {
            Some((textarget - md::gl::TEXTURE_CUBE_MAP_POSITIVE_X) as i32)
        } else {
            None
        };
        if let Some(state) = self.framebuffer_states.get_mut(&fb) {
            if texture.is_none() {
                state.attachments.remove(&attachment);
            } else {
                state.attachments.insert(
                    attachment,
                    FramebufferAttachment {
                        texture,
                        renderbuffer: ObjectId::NONE,
                        level,
                        layer,
                    },
                );
            }
        }
        self.push(md::Command::FramebufferTexture {
            framebuffer: fb,
            target,
            attachment,
            texture,
            level,
            layer,
        });
    }

    pub fn framebuffer_texture(
        &mut self,
        target: u32,
        attachment: u32,
        texture_name: u32,
        level: i32,
    ) {
        self.framebuffer_texture_2d(target, attachment, md::gl::TEXTURE_2D, texture_name, level);
    }

    pub fn framebuffer_texture_layer(
        &mut self,
        target: u32,
        attachment: u32,
        texture_name: u32,
        level: i32,
        layer: i32,
    ) {
        let fb = self.target_framebuffer(target);
        let texture = self.texture(texture_name);
        if let Some(state) = self.framebuffer_states.get_mut(&fb) {
            if texture.is_none() {
                state.attachments.remove(&attachment);
            } else {
                state.attachments.insert(
                    attachment,
                    FramebufferAttachment {
                        texture,
                        renderbuffer: ObjectId::NONE,
                        level,
                        layer: Some(layer),
                    },
                );
            }
        }
        self.push(md::Command::FramebufferTexture {
            framebuffer: fb,
            target,
            attachment,
            texture,
            level,
            layer: Some(layer),
        });
    }

    pub fn framebuffer_renderbuffer(
        &mut self,
        target: u32,
        attachment: u32,
        renderbuffer_name: u32,
    ) {
        let fb = self.target_framebuffer(target);
        let renderbuffer = self.renderbuffer(renderbuffer_name);
        if let Some(state) = self.framebuffer_states.get_mut(&fb) {
            if renderbuffer.is_none() {
                state.attachments.remove(&attachment);
            } else {
                state.attachments.insert(
                    attachment,
                    FramebufferAttachment {
                        texture: ObjectId::NONE,
                        renderbuffer,
                        level: 0,
                        layer: None,
                    },
                );
            }
        }
        self.push(md::Command::FramebufferRenderbuffer {
            framebuffer: fb,
            target,
            attachment,
            renderbuffer,
        });
    }

    pub fn draw_buffers(&mut self, buffers: &[u32]) {
        let fb = self.shadow.bound_draw_framebuffer;
        if let Some(state) = self.framebuffer_states.get_mut(&fb) {
            state.draw_buffers = buffers.to_vec();
        }
        self.push(md::Command::DrawBuffers {
            framebuffer: fb,
            buffers: buffers.to_vec(),
        });
    }

    pub fn read_buffer(&mut self, buffer: u32) {
        let fb = self.shadow.bound_read_framebuffer;
        if let Some(state) = self.framebuffer_states.get_mut(&fb) {
            state.read_buffer = buffer;
        }
        self.push(md::Command::ReadBuffer {
            framebuffer: fb,
            buffer,
        });
    }

    pub fn framebuffer_parameter(&mut self, target: u32, pname: u32, param: i32) {
        let fb = self.target_framebuffer(target);
        if let Some(state) = self.framebuffer_states.get_mut(&fb) {
            state.parameters.insert(pname, param);
        }
        self.push(md::Command::FramebufferParameter {
            framebuffer: fb,
            pname,
            param,
        });
    }

    pub fn blit_framebuffer(
        &mut self,
        source: [i32; 4],
        destination: [i32; 4],
        mask: u32,
        filter: u32,
    ) {
        let read_framebuffer = self.shadow.bound_read_framebuffer;
        let draw_framebuffer = self.shadow.bound_draw_framebuffer;
        self.touch_framebuffer(read_framebuffer);
        self.touch_framebuffer(draw_framebuffer);
        self.push(md::Command::BlitFramebuffer {
            read_framebuffer,
            draw_framebuffer,
            source,
            destination,
            mask,
            filter,
        });
    }

    fn touch_framebuffer(&mut self, id: ObjectId) {
        let attachments: Vec<ObjectId> = self
            .framebuffer_states
            .get(&id)
            .map(|state| {
                state
                    .attachments
                    .values()
                    .flat_map(|attachment| [attachment.texture, attachment.renderbuffer])
                    .filter(|id| !id.is_none())
                    .collect()
            })
            .unwrap_or_default();
        for attachment in attachments {
            self.touch(attachment);
        }
        if id == self.default_framebuffer {
            self.touch_present();
        }
    }

    fn touch_present(&mut self) {
        if self.active.is_none() {
            return;
        }
        if let Some(active) = self.active.as_mut() {
            active.touched.insert(self.present_image);
        }
    }

    pub fn bind_renderbuffer(&mut self, name: u32) {
        let id = self.renderbuffer(name);
        self.shadow.bound_renderbuffer = id;
    }

    pub fn renderbuffer_storage(
        &mut self,
        target: u32,
        samples: u32,
        internal_format: u32,
        width: i32,
        height: i32,
    ) {
        let _ = target;
        let id = self.shadow.bound_renderbuffer;
        if id.is_none() {
            return;
        }
        let pixel_format = md::names::format_info(internal_format).map(|info| info.pixel_format);
        if let Some(resource) = self.resources.get_mut(&id) {
            resource.desc = md::ResourceDesc {
                kind: md::ResourceKind::Renderbuffer(md::RenderbufferDesc {
                    width: width.max(0) as u32,
                    height: height.max(0) as u32,
                    samples,
                    internal_format,
                    pixel_format,
                }),
            };
        }
        self.push(md::Command::RenderbufferStorage {
            renderbuffer: id,
            samples,
            internal_format,
            width: width.max(0) as u32,
            height: height.max(0) as u32,
        });
    }

    pub fn create_shader(&mut self, name: u32, stage: u32) {
        let stage = md::names::shader_stage(stage).unwrap_or(md::ShaderStage::Vertex);
        let id = self.allocate(md::ResourceDesc {
            kind: md::ResourceKind::Shader(md::ShaderDesc { stage }),
        });
        self.shaders.insert(name, id);
        self.shader_states.insert(
            id,
            ShaderState {
                stage,
                source: Vec::new(),
            },
        );
    }

    pub fn create_program(&mut self, name: u32) {
        let id = self.allocate(md::ResourceDesc {
            kind: md::ResourceKind::Program,
        });
        self.programs.insert(name, id);
        self.program_states.insert(id, ProgramState::default());
    }

    pub fn shader_source(&mut self, name: u32, strings: &[*const i8], lengths: &[i32]) {
        let id = self.shader(name);
        let mut source = Vec::new();
        for (index, &pointer) in strings.iter().enumerate() {
            if pointer.is_null() {
                continue;
            }
            let length = if index < lengths.len() && lengths[index] >= 0 {
                lengths[index] as usize
            } else {
                unsafe { std::ffi::CStr::from_ptr(pointer) }
                    .to_bytes()
                    .len()
            };
            let bytes = unsafe { std::slice::from_raw_parts(pointer.cast::<u8>(), length) };
            source.extend_from_slice(bytes);
        }
        if let Some(state) = self.shader_states.get_mut(&id) {
            state.source = source;
        }
    }

    pub fn attach_shader(&mut self, program: u32, shader: u32) {
        let program_id = self.program(program);
        let shader_id = self.shader(shader);
        if let Some(state) = self.program_states.get_mut(&program_id)
            && !state.shaders.contains(&shader_id)
        {
            state.shaders.push(shader_id);
        }
    }

    pub fn detach_shader(&mut self, program: u32, shader: u32) {
        let program_id = self.program(program);
        let shader_id = self.shader(shader);
        if let Some(state) = self.program_states.get_mut(&program_id) {
            state.shaders.retain(|entry| *entry != shader_id);
        }
    }

    pub fn bind_attrib_location(&mut self, program: u32, index: u32, name: *const i8) {
        if name.is_null() {
            return;
        }
        let name = unsafe { std::ffi::CStr::from_ptr(name) }
            .to_string_lossy()
            .into_owned();
        let program_id = self.program(program);
        if let Some(state) = self.program_states.get_mut(&program_id) {
            state.attribute_bindings.insert(index, name);
        }
    }

    pub fn transform_feedback_varyings(
        &mut self,
        program: u32,
        varyings: &[*const i8],
        buffer_mode: u32,
    ) {
        let mut names = Vec::new();
        for &pointer in varyings {
            if !pointer.is_null() {
                names.push(
                    unsafe { std::ffi::CStr::from_ptr(pointer) }
                        .to_string_lossy()
                        .into_owned(),
                );
            }
        }
        let program_id = self.program(program);
        if let Some(state) = self.program_states.get_mut(&program_id) {
            state.transform_varyings = names;
            state.transform_mode = buffer_mode;
        }
    }

    pub fn link_program(&mut self, name: u32) {
        let id = self.program(name);
        if id.is_none() {
            return;
        }
        let _guard = internal_guard();
        let gl = *self.gl();
        let mut linked = 0i32;
        unsafe { (gl.get_programiv)(name, 0x8B82, &mut linked) };
        let mut info = self.program_info_shell(id, 0, Vec::new());
        if linked == 0 {
            let mut log = vec![0u8; 1024];
            let mut length = 0i32;
            unsafe { (gl.get_program_info_log)(name, 1024, &mut length, log.as_mut_ptr().cast()) };
            let text = String::from_utf8_lossy(&log[..length.max(0) as usize]).into_owned();
            self.warnings
                .push(format!("OpenGL program #{name} failed to link: {text}"));
        } else {
            query_program_layout(&gl, name, &mut info);
        }
        if let Some(state) = self.program_states.get_mut(&id) {
            state.info = Some(info);
            state.uniforms.clear();
        }
    }

    pub fn program_binary(&mut self, name: u32, format: u32, bytes: Vec<u8>) {
        let id = self.program(name);
        if id.is_none() {
            return;
        }
        let _guard = internal_guard();
        let gl = *self.gl();
        let mut linked = 0i32;
        unsafe { (gl.get_programiv)(name, 0x8B82, &mut linked) };
        let mut info = self.program_info_shell(id, format, bytes);
        if linked != 0 {
            query_program_layout(&gl, name, &mut info);
        } else {
            let mut log = vec![0u8; 1024];
            let mut length = 0i32;
            unsafe { (gl.get_program_info_log)(name, 1024, &mut length, log.as_mut_ptr().cast()) };
            let text = String::from_utf8_lossy(&log[..length.max(0) as usize]).into_owned();
            self.warnings.push(format!(
                "OpenGL program #{name} failed to load binary: {text}"
            ));
        }
        if let Some(state) = self.program_states.get_mut(&id) {
            state.info = Some(info);
            state.uniforms.clear();
        }
    }

    fn program_info_shell(
        &self,
        id: ObjectId,
        binary_format: u32,
        binary: Vec<u8>,
    ) -> md::ProgramInfo {
        let state = self.program_states.get(&id);
        md::ProgramInfo {
            shaders: state.map(|state| state.shaders.clone()).unwrap_or_default(),
            attributes: Vec::new(),
            uniforms: Vec::new(),
            uniform_blocks: Vec::new(),
            attribute_bindings: state
                .map(|state| {
                    state
                        .attribute_bindings
                        .iter()
                        .map(|(index, name)| (name.clone(), *index))
                        .collect()
                })
                .unwrap_or_default(),
            transform_feedback_varyings: state
                .map(|state| state.transform_varyings.clone())
                .unwrap_or_default(),
            transform_feedback_mode: state.map_or(0, |state| state.transform_mode),
            binary_format,
            binary,
        }
    }

    pub fn use_program(&mut self, name: u32) {
        let id = self.program(name);
        self.shadow.current_program = id;
        self.push(md::Command::UseProgram { program: id });
    }

    pub fn uniform_block_binding(&mut self, program: u32, index: u32, binding: u32) {
        let id = self.program(program);
        if id.is_none() {
            return;
        }
        if let Some(info) = self
            .program_states
            .get_mut(&id)
            .and_then(|state| state.info.as_mut())
            && let Some(block) = info.uniform_blocks.get_mut(index as usize)
        {
            block.binding = binding;
        }
        self.push(md::Command::UniformBlockBinding {
            program: id,
            index,
            binding,
        });
    }

    pub fn uniform(&mut self, location: i32, kind: md::UniformKind, count: u32, data: Vec<u8>) {
        if location < 0 {
            return;
        }
        let program = self.shadow.current_program;
        if program.is_none() {
            return;
        }
        if let Some(state) = self.program_states.get_mut(&program) {
            state.uniforms.insert(
                location,
                UniformValue {
                    kind,
                    count,
                    data: data.clone(),
                },
            );
        }
        self.push(md::Command::Uniform {
            program,
            location,
            kind,
            count,
            data,
        });
    }

    pub fn bind_image_texture(
        &mut self,
        unit: u32,
        texture_name: u32,
        level: i32,
        layered: bool,
        layer: i32,
        access: u32,
        format: u32,
    ) {
        let texture = self.texture(texture_name);
        if texture.is_none() {
            self.shadow.bound_images.remove(&unit);
        } else {
            self.shadow.bound_images.insert(unit, texture);
        }
        self.push(md::Command::BindImageTexture {
            unit,
            texture,
            level,
            layered,
            layer,
            access,
            format,
        });
    }

    fn draw_buffer_resources(&self) -> Vec<ObjectId> {
        let mut resources = Vec::new();
        let vao = self
            .vao_states
            .get(&self.shadow.current_vao)
            .cloned()
            .unwrap_or_default();
        for attrib in vao.attribs.values() {
            if attrib.enabled && !attrib.buffer.is_none() {
                resources.push(attrib.buffer);
            }
            if attrib.bound_storage
                && let Some(binding) = vao.bindings.get(&attrib.binding)
                && !binding.buffer.is_none()
            {
                resources.push(binding.buffer);
            }
        }
        if !vao.element_buffer.is_none() {
            resources.push(vao.element_buffer);
        }
        if let Some(program) = self.program_states.get(&self.shadow.current_program) {
            let info = self
                .program_states
                .get(&self.shadow.current_program)
                .and_then(|state| state.info.as_ref());
            let units: BTreeSet<u32> = info
                .map(|info| {
                    let mut units = BTreeSet::new();
                    for uniform in info
                        .uniforms
                        .iter()
                        .filter(|uniform| md::names::is_sampler_type(uniform.kind))
                    {
                        let explicit = program.uniforms.get(&uniform.location).filter(|value| {
                            value.kind == md::UniformKind::Int && value.data.len() >= 4
                        });
                        let count = uniform.size.max(1) as usize;
                        for offset in 0..count {
                            let unit = explicit
                                .and_then(|value| {
                                    value
                                        .data
                                        .as_chunks::<4>()
                                        .0
                                        .get(offset)
                                        .map(|chunk| i32::from_le_bytes(*chunk))
                                })
                                .or_else(|| {
                                    program
                                        .uniforms
                                        .get(&(uniform.location + offset as i32))
                                        .filter(|value| {
                                            value.kind == md::UniformKind::Int
                                                && value.data.len() >= 4
                                        })
                                        .and_then(|value| {
                                            value
                                                .data
                                                .as_chunks::<4>()
                                                .0
                                                .first()
                                                .map(|chunk| i32::from_le_bytes(*chunk))
                                        })
                                })
                                .or_else(|| {
                                    uniform.sampler_units.get(offset).map(|unit| *unit as i32)
                                });
                            if let Some(unit) = unit
                                && unit >= 0
                            {
                                units.insert(unit as u32);
                            }
                        }
                    }
                    units
                })
                .unwrap_or_default();
            if !units.is_empty() {
                for ((unit, _target), texture) in &self.shadow.bound_textures {
                    if units.contains(unit) && !texture.is_none() {
                        resources.push(*texture);
                    }
                }
            }
        }
        for ((target, _), (buffer, _, _)) in &self.shadow.indexed_buffers {
            if matches!(
                *target,
                md::gl::UNIFORM_BUFFER
                    | md::gl::SHADER_STORAGE_BUFFER
                    | md::gl::ATOMIC_COUNTER_BUFFER
                    | md::gl::TRANSFORM_FEEDBACK_BUFFER
            ) && !buffer.is_none()
            {
                resources.push(*buffer);
            }
        }
        for texture in self.shadow.bound_images.values() {
            if !texture.is_none() {
                resources.push(*texture);
            }
        }
        resources.sort_unstable();
        resources.dedup();
        resources
    }

    fn touch_draw_resources(&mut self) {
        for id in self.draw_buffer_resources() {
            self.touch(id);
        }
        let fb = self.shadow.bound_draw_framebuffer;
        self.touch_framebuffer(fb);
    }

    pub fn draw_arrays(
        &mut self,
        mode: u32,
        first: i32,
        count: i32,
        instance_count: u32,
        base_instance: u32,
    ) {
        if self.active.is_none() {
            return;
        }
        let count = count.max(0) as u32;
        let instances = instance_count.max(1);
        let vertices = u64::from(first.max(0) as u32).saturating_add(u64::from(count));
        let client_arrays =
            self.client_vertex_arrays(vertices, u64::from(base_instance) + u64::from(instances));
        self.touch_draw_resources();
        self.push(md::Command::DrawArrays {
            mode,
            first,
            count,
            instance_count: instances,
            base_instance,
            client_arrays,
        });
    }

    pub fn draw_elements(
        &mut self,
        mode: u32,
        count: i32,
        kind: u32,
        pointer: *const std::ffi::c_void,
        instance_count: u32,
        base_vertex: i32,
        base_instance: u32,
    ) {
        if self.active.is_none() {
            return;
        }
        let element_buffer = self.bound_buffer(md::gl::ELEMENT_ARRAY_BUFFER);
        let count = count.max(0) as u32;
        let index_bytes = index_size(kind) as usize;
        let length = count as usize * index_bytes;
        let index_data = if !element_buffer.is_none() {
            self.read_element_buffer(element_buffer, pointer as usize as u64, length)
        } else {
            let mut data = vec![0u8; length];
            if !pointer.is_null() && length > 0 {
                unsafe {
                    std::ptr::copy_nonoverlapping(pointer.cast::<u8>(), data.as_mut_ptr(), length)
                };
            }
            Some(data)
        };
        let max_index = index_data
            .as_deref()
            .and_then(|data| maximum_index(kind, data))
            .unwrap_or(0);
        let vertices = (i64::from(max_index) + i64::from(base_vertex) + 1).max(0) as u64;
        let instances = instance_count.max(1);
        let client_arrays =
            self.client_vertex_arrays(vertices, u64::from(base_instance) + u64::from(instances));
        let indices = if !element_buffer.is_none() {
            md::DrawIndices::Buffer {
                offset: pointer as usize as u64,
            }
        } else {
            md::DrawIndices::Client(index_data.unwrap_or_default())
        };
        self.touch_draw_resources();
        self.push(md::Command::DrawElements {
            mode,
            count,
            kind,
            indices,
            instance_count: instances,
            base_vertex,
            base_instance,
            client_arrays,
        });
    }

    fn client_vertex_arrays(&self, vertex_count: u64, instance_count: u64) -> Vec<md::ClientArray> {
        let Some(vao) = self.vao_states.get(&self.shadow.current_vao) else {
            return Vec::new();
        };
        let mut arrays = Vec::new();
        for (&index, attrib) in &vao.attribs {
            if !attrib.enabled
                || attrib.bound_storage
                || !attrib.buffer.is_none()
                || attrib.offset == 0
            {
                continue;
            }
            let count = if attrib.divisor == 0 {
                vertex_count
            } else {
                instance_count / u64::from(attrib.divisor) + 1
            };
            if count == 0 {
                continue;
            }
            let element = vertex_element_bytes(attrib.size, attrib.kind);
            let stride = if attrib.stride > 0 {
                attrib.stride as usize
            } else {
                element
            };
            let Some(end) = (count as usize)
                .saturating_sub(1)
                .checked_mul(stride)
                .and_then(|offset| offset.checked_add(element))
            else {
                continue;
            };
            if end == 0 || end > 64 * 1024 * 1024 {
                continue;
            }
            let mut data = vec![0u8; end];
            unsafe {
                std::ptr::copy_nonoverlapping(
                    attrib.offset as usize as *const u8,
                    data.as_mut_ptr(),
                    end,
                );
            }
            arrays.push(md::ClientArray {
                index,
                size: attrib.size,
                kind: attrib.kind,
                normalized: attrib.normalized,
                integer: attrib.integer,
                stride: attrib.stride,
                data,
            });
        }
        arrays
    }

    fn read_element_buffer(&self, buffer: ObjectId, offset: u64, length: usize) -> Option<Vec<u8>> {
        if length == 0 || length > 16 * 1024 * 1024 {
            return None;
        }
        let name = find_name(&self.buffers, buffer)?;
        let gl = *self.gl();
        let _guard = internal_guard();
        let mut saved = 0i32;
        unsafe { (gl.get_integerv)(md::gl::COPY_READ_BUFFER_BINDING, &mut saved) };
        let mut data = vec![0u8; length];
        unsafe {
            (gl.bind_buffer)(md::gl::COPY_READ_BUFFER, name);
            (gl.get_buffer_sub_data)(
                md::gl::COPY_READ_BUFFER,
                offset as isize,
                length as isize,
                data.as_mut_ptr().cast(),
            );
            (gl.bind_buffer)(md::gl::COPY_READ_BUFFER, saved as u32);
        }
        Some(data)
    }

    pub fn draw_arrays_indirect(
        &mut self,
        mode: u32,
        pointer: *const std::ffi::c_void,
        count: u32,
    ) {
        let buffer = self.bound_buffer(md::gl::DRAW_INDIRECT_BUFFER);
        self.touch(buffer);
        self.touch_draw_resources();
        self.push(md::Command::DrawArraysIndirect {
            mode,
            buffer,
            offset: pointer as usize as u64,
            count,
        });
    }

    pub fn draw_elements_indirect(
        &mut self,
        mode: u32,
        kind: u32,
        pointer: *const std::ffi::c_void,
        count: u32,
    ) {
        let buffer = self.bound_buffer(md::gl::DRAW_INDIRECT_BUFFER);
        self.touch(buffer);
        self.touch_draw_resources();
        self.push(md::Command::DrawElementsIndirect {
            mode,
            kind,
            buffer,
            offset: pointer as usize as u64,
            count,
        });
    }

    pub fn multi_draw_arrays_indirect(
        &mut self,
        mode: u32,
        pointer: *const std::ffi::c_void,
        drawcount: u32,
        stride: u32,
    ) {
        self.multi_draw_indirect(mode, false, 0, pointer, drawcount, stride, None);
    }

    pub fn multi_draw_elements_indirect(
        &mut self,
        mode: u32,
        kind: u32,
        pointer: *const std::ffi::c_void,
        drawcount: u32,
        stride: u32,
    ) {
        self.multi_draw_indirect(mode, true, kind, pointer, drawcount, stride, None);
    }

    pub fn multi_draw_arrays_indirect_count(
        &mut self,
        mode: u32,
        pointer: *const std::ffi::c_void,
        drawcount: u64,
        maxdrawcount: u32,
        stride: u32,
    ) {
        self.multi_draw_indirect(
            mode,
            false,
            0,
            pointer,
            maxdrawcount,
            stride,
            Some(drawcount),
        );
    }

    pub fn multi_draw_elements_indirect_count(
        &mut self,
        mode: u32,
        kind: u32,
        pointer: *const std::ffi::c_void,
        drawcount: u64,
        maxdrawcount: u32,
        stride: u32,
    ) {
        self.multi_draw_indirect(
            mode,
            true,
            kind,
            pointer,
            maxdrawcount,
            stride,
            Some(drawcount),
        );
    }

    fn multi_draw_indirect(
        &mut self,
        mode: u32,
        indexed: bool,
        kind: u32,
        pointer: *const std::ffi::c_void,
        drawcount: u32,
        stride: u32,
        count_offset: Option<u64>,
    ) {
        if self.active.is_none() {
            return;
        }
        let count = match count_offset {
            Some(offset) => {
                let count_buffer = self.bound_buffer(md::gl::PARAMETER_BUFFER);
                if count_buffer.is_none() {
                    return;
                }
                self.touch(count_buffer);
                let Some(data) = self.read_element_buffer(count_buffer, offset, 4) else {
                    return;
                };
                u32::from_le_bytes([data[0], data[1], data[2], data[3]]).min(drawcount)
            }
            None => drawcount,
        };
        if count == 0 {
            return;
        }
        let buffer = self.bound_buffer(md::gl::DRAW_INDIRECT_BUFFER);
        self.touch(buffer);
        self.touch_draw_resources();
        let command_size = if indexed { 20u64 } else { 16u64 };
        let stride = if stride == 0 {
            command_size
        } else {
            u64::from(stride)
        };
        let base = pointer as usize as u64;
        let total = stride
            .saturating_mul(u64::from(count).saturating_sub(1))
            .saturating_add(command_size);
        let bytes = usize::try_from(total)
            .ok()
            .and_then(|total| self.read_element_buffer(buffer, base, total));
        for index in 0..u64::from(count) {
            let offset = base.saturating_add(index.saturating_mul(stride));
            if let Some(bytes) = &bytes {
                let start = (index.saturating_mul(stride)) as usize;
                let field = |offset: usize| {
                    u32::from_le_bytes([
                        bytes[start + offset],
                        bytes[start + offset + 1],
                        bytes[start + offset + 2],
                        bytes[start + offset + 3],
                    ])
                };
                if field(0) == 0 || field(4) == 0 {
                    continue;
                }
            }
            self.push(if indexed {
                md::Command::DrawElementsIndirect {
                    mode,
                    kind,
                    buffer,
                    offset,
                    count: 1,
                }
            } else {
                md::Command::DrawArraysIndirect {
                    mode,
                    buffer,
                    offset,
                    count: 1,
                }
            });
        }
    }

    pub fn dispatch_compute(&mut self, x: u32, y: u32, z: u32) {
        self.touch_draw_resources();
        self.push(md::Command::DispatchCompute { x, y, z });
    }

    pub fn dispatch_compute_indirect(&mut self, offset: i64) {
        let buffer = self.bound_buffer(md::gl::DISPATCH_INDIRECT_BUFFER);
        self.touch(buffer);
        self.touch_draw_resources();
        self.push(md::Command::DispatchComputeIndirect { buffer, offset });
    }

    pub fn memory_barrier(&mut self, barriers: u32) {
        self.push(md::Command::MemoryBarrier { barriers });
    }

    pub fn texture_barrier(&mut self) {
        self.push(md::Command::TextureBarrier);
    }

    pub fn finish(&mut self) {
        self.push(md::Command::Finish);
    }

    pub fn begin_query(&mut self, target: u32, name: u32) {
        let id = self.query(name, target);
        if let Some(state) = self.query_states.get_mut(&id) {
            state.active = true;
            state.ended = false;
        }
        if let Some(active) = self.active.as_mut() {
            active.queries.insert(id);
        }
        self.push(md::Command::BeginQuery { target, query: id });
    }

    pub fn end_query(&mut self, target: u32) {
        if let Some(active) = self.active.as_mut() {
            let ids: Vec<ObjectId> = self
                .query_states
                .iter()
                .filter(|(_, state)| state.target == target && state.active)
                .map(|(id, _)| *id)
                .collect();
            for id in ids {
                if let Some(state) = self.query_states.get_mut(&id) {
                    state.active = false;
                    state.ended = true;
                }
                active.queries.insert(id);
            }
        }
        self.push(md::Command::EndQuery { target });
    }

    pub fn query_counter(&mut self, name: u32, target: u32) {
        let id = self.query(name, target);
        if let Some(state) = self.query_states.get_mut(&id) {
            state.ended = true;
        }
        if let Some(active) = self.active.as_mut() {
            active.queries.insert(id);
        }
        self.push(md::Command::QueryCounter { query: id, target });
    }

    pub fn fence_sync(&mut self, sync: *mut std::ffi::c_void, condition: u32, flags: u32) {
        if sync.is_null() {
            return;
        }
        let id = self.allocate(md::ResourceDesc {
            kind: md::ResourceKind::Sync,
        });
        self.syncs.insert(sync as usize, id);
        self.push(md::Command::FenceSync {
            sync: id,
            condition,
            flags,
        });
    }

    pub fn delete_sync(&mut self, sync: *mut std::ffi::c_void) {
        if sync.is_null() {
            return;
        }
        if let Some(id) = self.syncs.remove(&(sync as usize))
            && let Some(resource) = self.resources.get_mut(&id)
        {
            resource.alive = false;
        }
    }

    pub fn begin_transform_feedback(&mut self, mode: u32) {
        let buffers: Vec<ObjectId> = self
            .shadow
            .indexed_buffers
            .iter()
            .filter(|((target, _), (buffer, _, _))| {
                *target == md::gl::TRANSFORM_FEEDBACK_BUFFER && !buffer.is_none()
            })
            .map(|(_, (buffer, _, _))| *buffer)
            .collect();
        for buffer in buffers {
            self.touch(buffer);
        }
        self.push(md::Command::BeginTransformFeedback { mode });
    }

    pub fn end_transform_feedback(&mut self) {
        self.push(md::Command::EndTransformFeedback);
    }

    pub fn debug_marker(&mut self, label: String) {
        self.push(md::Command::DebugMarker { label });
    }

    pub fn label(&mut self, object: u32, name: u32, label: &str) {
        let id = match object {
            0x1702 => self.texture(name),
            0x8B84 => self.buffer(name),
            0x8B80 => self.shader(name),
            0x8B82 => self.program(name),
            0x82E0 => self.vao(name),
            0x8D40 => self.framebuffer(name),
            0x8D41 => self.renderbuffer(name),
            0x82E6 => self.sampler(name),
            _ => return,
        };
        if !id.is_none() {
            self.labels.insert(id, label.to_owned());
        }
    }

    pub fn tex_storage(
        &mut self,
        target: u32,
        levels: i32,
        internal_format: u32,
        width: i32,
        height: i32,
        depth: i32,
    ) {
        let unit = self.shadow.active_texture;
        let id = self
            .shadow
            .bound_textures
            .get(&(unit, target))
            .copied()
            .unwrap_or(ObjectId::NONE);
        if id.is_none() {
            return;
        }
        self.touch(id);
        let (target_kind, width, height, depth) = texture_extent(target, width, height, depth);
        let pixel_format = md::names::format_info(internal_format).map(|info| info.pixel_format);
        if let Some(resource) = self.resources.get_mut(&id) {
            resource.desc = md::ResourceDesc {
                kind: md::ResourceKind::Texture(md::TextureDesc {
                    target: target_kind,
                    width: width.max(0) as u32,
                    height: height.max(0) as u32,
                    depth: depth.max(0) as u32,
                    mip_levels: levels.max(1) as u32,
                    samples: 0,
                    internal_format,
                    pixel_format,
                }),
            };
        }
        self.push(md::Command::TexStorage {
            texture: id,
            target,
            levels: levels.max(1) as u32,
            internal_format,
            width: width.max(0) as u32,
            height: height.max(0) as u32,
            depth: depth.max(0) as u32,
        });
    }

    pub fn tex_image(
        &mut self,
        target: u32,
        level: i32,
        internal_format: u32,
        width: i32,
        height: i32,
        depth: i32,
        border: i32,
        format: u32,
        kind: u32,
        pointer: *const std::ffi::c_void,
    ) {
        let (base_target, face_layer) = base_texture_target(target);
        let unit = self.shadow.active_texture;
        let id = self
            .shadow
            .bound_textures
            .get(&(unit, base_target))
            .copied()
            .unwrap_or(ObjectId::NONE);
        if id.is_none() {
            return;
        }
        let size = client_image_size(
            format,
            kind,
            width.max(0) as u32,
            height.max(0) as u32,
            depth.max(0) as u32,
            &self.shadow.pixel_store,
        );
        let source = self.unpack_source(pointer, size);
        self.touch(id);
        let (target_kind, width, height, depth) = texture_extent(base_target, width, height, depth);
        let existing = self
            .resources
            .get(&id)
            .and_then(|resource| match &resource.desc.kind {
                md::ResourceKind::Texture(texture) => Some(*texture),
                _ => None,
            });
        let mut desc = existing.unwrap_or(md::TextureDesc {
            target: target_kind,
            width: 0,
            height: 0,
            depth: 0,
            mip_levels: 0,
            samples: 0,
            internal_format,
            pixel_format: None,
        });
        if level == 0 || desc.width == 0 {
            desc.target = target_kind;
            desc.width = width.max(0) as u32;
            desc.height = height.max(0) as u32;
            desc.depth = depth.max(0) as u32;
            desc.internal_format = internal_format;
            desc.pixel_format =
                md::names::format_info(internal_format).map(|info| info.pixel_format);
        }
        desc.mip_levels = desc.mip_levels.max((level.max(0) as u32).saturating_add(1));
        if desc.pixel_format.is_none()
            && let Some(info) = md::names::format_info(internal_format)
        {
            desc.pixel_format = Some(info.pixel_format);
        }
        if desc.pixel_format.is_none() && self.warned_pixel_format.insert(internal_format.max(1)) {
            self.warnings.push(format!(
                "OpenGL texture internal format 0x{internal_format:x} has no content decoder; its content is not captured"
            ));
        }
        let _ = face_layer;
        if let Some(resource) = self.resources.get_mut(&id) {
            resource.desc = md::ResourceDesc {
                kind: md::ResourceKind::Texture(desc),
            };
        }
        self.push(md::Command::TexImage {
            texture: id,
            target,
            level,
            internal_format,
            width: width.max(0) as u32,
            height: height.max(0) as u32,
            depth: depth.max(0) as u32,
            border,
            format,
            kind,
            data: source,
        });
    }

    pub fn tex_sub_image(
        &mut self,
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
        pointer: *const std::ffi::c_void,
    ) {
        let (base_target, _) = base_texture_target(target);
        let unit = self.shadow.active_texture;
        let id = self
            .shadow
            .bound_textures
            .get(&(unit, base_target))
            .copied()
            .unwrap_or(ObjectId::NONE);
        if id.is_none() {
            return;
        }
        let size = client_image_size(
            format,
            kind,
            width.max(0) as u32,
            height.max(0) as u32,
            depth.max(0) as u32,
            &self.shadow.pixel_store,
        );
        let source = self.unpack_source(pointer, size);
        self.touch(id);
        self.push(md::Command::TexSubImage {
            texture: id,
            target,
            level,
            x,
            y,
            z,
            width: width.max(0) as u32,
            height: height.max(0) as u32,
            depth: depth.max(0) as u32,
            format,
            kind,
            data: source,
        });
    }

    pub fn compressed_tex_image(
        &mut self,
        target: u32,
        level: i32,
        internal_format: u32,
        width: i32,
        height: i32,
        depth: i32,
        border: i32,
        image_size: i32,
        pointer: *const std::ffi::c_void,
    ) {
        let (base_target, _) = base_texture_target(target);
        let unit = self.shadow.active_texture;
        let id = self
            .shadow
            .bound_textures
            .get(&(unit, base_target))
            .copied()
            .unwrap_or(ObjectId::NONE);
        if id.is_none() {
            return;
        }
        let size = image_size.max(0) as usize;
        let source = self.unpack_source(pointer, size);
        self.touch(id);
        let (target_kind, width, height, depth) = texture_extent(base_target, width, height, depth);
        let pixel_format = md::names::format_info(internal_format).map(|info| info.pixel_format);
        let existing = self
            .resources
            .get(&id)
            .and_then(|resource| match &resource.desc.kind {
                md::ResourceKind::Texture(texture) => Some(*texture),
                _ => None,
            });
        let mut desc = existing.unwrap_or(md::TextureDesc {
            target: target_kind,
            width: 0,
            height: 0,
            depth: 0,
            mip_levels: 0,
            samples: 0,
            internal_format,
            pixel_format,
        });
        if level == 0 || desc.width == 0 {
            desc.target = target_kind;
            desc.width = width.max(0) as u32;
            desc.height = height.max(0) as u32;
            desc.depth = depth.max(0) as u32;
            desc.internal_format = internal_format;
            desc.pixel_format = pixel_format;
        }
        desc.mip_levels = desc.mip_levels.max((level.max(0) as u32).saturating_add(1));
        if let Some(resource) = self.resources.get_mut(&id) {
            resource.desc = md::ResourceDesc {
                kind: md::ResourceKind::Texture(desc),
            };
        }
        self.push(md::Command::CompressedTexImage {
            texture: id,
            target,
            level,
            internal_format,
            width: width.max(0) as u32,
            height: height.max(0) as u32,
            depth: depth.max(0) as u32,
            border,
            data: source,
        });
    }

    pub fn compressed_tex_sub_image(
        &mut self,
        target: u32,
        level: i32,
        x: i32,
        y: i32,
        z: i32,
        width: i32,
        height: i32,
        depth: i32,
        format: u32,
        image_size: i32,
        pointer: *const std::ffi::c_void,
    ) {
        let (base_target, _) = base_texture_target(target);
        let unit = self.shadow.active_texture;
        let id = self
            .shadow
            .bound_textures
            .get(&(unit, base_target))
            .copied()
            .unwrap_or(ObjectId::NONE);
        if id.is_none() {
            return;
        }
        let size = image_size.max(0) as usize;
        let source = self.unpack_source(pointer, size);
        self.touch(id);
        self.push(md::Command::CompressedTexSubImage {
            texture: id,
            target,
            level,
            x,
            y,
            z,
            width: width.max(0) as u32,
            height: height.max(0) as u32,
            depth: depth.max(0) as u32,
            format,
            data: source,
        });
    }

    pub fn generate_mipmap(&mut self, target: u32) {
        let unit = self.shadow.active_texture;
        let id = self
            .shadow
            .bound_textures
            .get(&(unit, target))
            .copied()
            .unwrap_or(ObjectId::NONE);
        if id.is_none() {
            return;
        }
        self.touch(id);
        if let Some(resource) = self.resources.get_mut(&id)
            && let md::ResourceKind::Texture(desc) = &mut resource.desc.kind
            && desc.mip_levels <= 1
        {
            let extent = match desc.target {
                md::TextureTarget::Texture3D => desc.width.max(desc.height).max(desc.depth),
                md::TextureTarget::Texture1D | md::TextureTarget::Texture1DArray => desc.width,
                _ => desc.width.max(desc.height),
            }
            .max(1);
            desc.mip_levels = u32::BITS - extent.leading_zeros();
        }
        self.push(md::Command::GenerateMipmap { texture: id });
    }

    pub fn tex_buffer(&mut self, target: u32, internal_format: u32, buffer_name: u32) {
        let unit = self.shadow.active_texture;
        let texture = self
            .shadow
            .bound_textures
            .get(&(unit, target))
            .copied()
            .unwrap_or(ObjectId::NONE);
        let buffer = self.buffer(buffer_name);
        if texture.is_none() {
            return;
        }
        self.touch(texture);
        self.touch(buffer);
        if let Some(resource) = self.resources.get_mut(&texture) {
            resource.desc = md::ResourceDesc {
                kind: md::ResourceKind::Texture(md::TextureDesc {
                    target: md::TextureTarget::TextureBuffer,
                    width: 0,
                    height: 1,
                    depth: 1,
                    mip_levels: 1,
                    samples: 0,
                    internal_format,
                    pixel_format: None,
                }),
            };
        }
        self.push(md::Command::TextureBuffer {
            texture,
            internal_format,
            buffer,
        });
    }

    pub fn copy_tex_sub_image_2d(
        &mut self,
        target: u32,
        level: i32,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        source_x: i32,
        source_y: i32,
    ) {
        let (base_target, _) = base_texture_target(target);
        let unit = self.shadow.active_texture;
        let texture = self
            .shadow
            .bound_textures
            .get(&(unit, base_target))
            .copied()
            .unwrap_or(ObjectId::NONE);
        if texture.is_none() {
            return;
        }
        let read_framebuffer = self.shadow.bound_read_framebuffer;
        self.touch(texture);
        self.touch_framebuffer(read_framebuffer);
        self.push(md::Command::CopyTexSubImage {
            read_framebuffer,
            texture,
            target,
            level,
            x,
            y,
            width: width.max(0) as u32,
            height: height.max(0) as u32,
            source_x,
            source_y,
        });
    }

    pub fn begin_frame(&mut self, frame: u32) {
        let commands = self.snapshot_state();
        self.records.push(md::Record::FrameBegin(frame));
        let mut start = BTreeMap::new();
        let size = self.current_present_size();
        if size.0 > 0 && size.1 > 0 {
            self.present_size = size;
            if let Some(data) = self.read_present(size) {
                start.insert(self.present_image, data);
            }
        }
        self.active = Some(ActiveFrame {
            frame,
            commands,
            start,
            attempted: BTreeSet::new(),
            touched: BTreeSet::new(),
            queries: BTreeSet::new(),
            stats: ContentCaptureStats::default(),
        });
    }

    fn snapshot_state(&mut self) -> Vec<md::Command> {
        let mut commands = Vec::new();
        {
            let _guard = internal_guard();
            let gl = *self.gl();
            let mut viewport = [0i32; 4];
            unsafe { (gl.get_integerv)(md::gl::VIEWPORT, viewport.as_mut_ptr()) };
            self.shadow.viewport = [
                viewport[0] as f32,
                viewport[1] as f32,
                viewport[2] as f32,
                viewport[3] as f32,
            ];
            let mut scissor = [0i32; 4];
            unsafe { (gl.get_integerv)(0x0C10, scissor.as_mut_ptr()) };
            self.shadow.scissor = scissor;
        }
        let caps = [
            md::gl::DEPTH_TEST,
            md::gl::BLEND,
            md::gl::CULL_FACE,
            md::gl::SCISSOR_TEST,
            md::gl::STENCIL_TEST,
            md::gl::DITHER,
            md::gl::POLYGON_OFFSET_FILL,
            md::gl::POLYGON_OFFSET_LINE,
            md::gl::POLYGON_OFFSET_POINT,
            md::gl::RASTERIZER_DISCARD,
            md::gl::PRIMITIVE_RESTART,
            md::gl::PRIMITIVE_RESTART_FIXED_INDEX,
            md::gl::COLOR_LOGIC_OP,
            md::gl::FRAMEBUFFER_SRGB,
            md::gl::MULTISAMPLE,
            md::gl::SAMPLE_ALPHA_TO_COVERAGE,
            md::gl::SAMPLE_ALPHA_TO_ONE,
            md::gl::SAMPLE_COVERAGE,
            md::gl::SAMPLE_MASK,
            md::gl::DEPTH_CLAMP,
            md::gl::TEXTURE_CUBE_MAP_SEAMLESS,
            md::gl::PROGRAM_POINT_SIZE,
            md::gl::LINE_SMOOTH,
            md::gl::POLYGON_SMOOTH,
        ];
        for cap in caps {
            if self.shadow.cap_enabled(cap) {
                commands.push(md::Command::Enable { cap });
            } else {
                commands.push(md::Command::Disable { cap });
            }
        }
        let vp = self.shadow.viewport;
        commands.push(md::Command::Viewport {
            x: vp[0],
            y: vp[1],
            width: vp[2],
            height: vp[3],
        });
        let sc = self.shadow.scissor;
        commands.push(md::Command::Scissor {
            x: sc[0],
            y: sc[1],
            width: sc[2],
            height: sc[3],
        });
        commands.push(md::Command::DepthFunc {
            function: self.shadow.depth_func,
        });
        commands.push(md::Command::DepthMask {
            write: self.shadow.depth_mask,
        });
        commands.push(md::Command::DepthRange {
            near: self.shadow.depth_range[0],
            far: self.shadow.depth_range[1],
        });
        commands.push(md::Command::ClearColor {
            rgba: self.shadow.clear_color,
        });
        commands.push(md::Command::ClearDepth {
            depth: self.shadow.clear_depth,
        });
        commands.push(md::Command::ClearStencil {
            stencil: self.shadow.clear_stencil,
        });
        commands.push(md::Command::BlendFuncSeparate {
            source_rgb: self.shadow.blend_source_rgb,
            destination_rgb: self.shadow.blend_destination_rgb,
            source_alpha: self.shadow.blend_source_alpha,
            destination_alpha: self.shadow.blend_destination_alpha,
        });
        commands.push(md::Command::BlendEquationSeparate {
            rgb: self.shadow.blend_equation_rgb,
            alpha: self.shadow.blend_equation_alpha,
        });
        for (&buffer, target) in &self.shadow.blend_targets {
            commands.push(md::Command::BlendFuncSeparateIndexed {
                buffer,
                source_rgb: target.source_rgb,
                destination_rgb: target.destination_rgb,
                source_alpha: target.source_alpha,
                destination_alpha: target.destination_alpha,
            });
            commands.push(md::Command::BlendEquationSeparateIndexed {
                buffer,
                rgb: target.equation_rgb,
                alpha: target.equation_alpha,
            });
        }
        commands.push(md::Command::BlendColor {
            rgba: self.shadow.blend_color,
        });
        commands.push(md::Command::ColorMask {
            red: self.shadow.color_mask[0],
            green: self.shadow.color_mask[1],
            blue: self.shadow.color_mask[2],
            alpha: self.shadow.color_mask[3],
        });
        commands.push(md::Command::CullFace {
            mode: self.shadow.cull_face,
        });
        commands.push(md::Command::FrontFace {
            mode: self.shadow.front_face,
        });
        if self.shadow.polygon_mode_front == self.shadow.polygon_mode_back {
            commands.push(md::Command::PolygonMode {
                face: md::gl::FRONT_AND_BACK,
                mode: self.shadow.polygon_mode_front,
            });
        } else {
            commands.push(md::Command::PolygonMode {
                face: md::gl::FRONT,
                mode: self.shadow.polygon_mode_front,
            });
            commands.push(md::Command::PolygonMode {
                face: md::gl::BACK,
                mode: self.shadow.polygon_mode_back,
            });
        }
        commands.push(md::Command::PolygonOffset {
            factor: self.shadow.polygon_offset_factor,
            units: self.shadow.polygon_offset_units,
        });
        commands.push(md::Command::LineWidth {
            width: self.shadow.line_width,
        });
        commands.push(md::Command::PointSize {
            size: self.shadow.point_size,
        });
        for (face, stencil) in [
            (md::gl::FRONT, &self.shadow.stencil_front),
            (md::gl::BACK, &self.shadow.stencil_back),
        ] {
            commands.push(md::Command::StencilFuncSeparate {
                face,
                function: stencil.function,
                reference: stencil.reference,
                mask: stencil.mask,
            });
            commands.push(md::Command::StencilOpSeparate {
                face,
                fail: stencil.fail,
                depth_fail: stencil.depth_fail,
                pass: stencil.pass,
            });
            commands.push(md::Command::StencilMaskSeparate {
                face,
                mask: stencil.write_mask,
            });
        }
        commands.push(md::Command::LogicOp {
            op: self.shadow.logic_op,
        });
        commands.push(md::Command::ClipControl {
            origin: self.shadow.clip_origin,
            depth: self.shadow.clip_depth,
        });
        commands.push(md::Command::ProvokingVertex {
            mode: self.shadow.provoking_vertex,
        });
        commands.push(md::Command::SampleMask {
            mask: self.shadow.sample_mask,
        });
        commands.push(md::Command::SampleCoverage {
            value: self.shadow.sample_coverage_value,
            invert: self.shadow.sample_coverage_invert,
        });
        commands.push(md::Command::PrimitiveRestartIndex {
            index: self.shadow.primitive_restart_index,
        });
        for (&pname, &param) in &self.shadow.pixel_store {
            commands.push(md::Command::PixelStore { pname, param });
        }
        for (&index, value) in &self.shadow.vertex_attrib_constants {
            match *value {
                VertexAttribConstant::Float(values) => {
                    commands.push(md::Command::VertexAttribFloat { index, values })
                }
                VertexAttribConstant::Int(values) => {
                    commands.push(md::Command::VertexAttribInt { index, values })
                }
                VertexAttribConstant::Uint(values) => {
                    commands.push(md::Command::VertexAttribUint { index, values })
                }
            }
        }
        for (&id, state) in &self.vao_states {
            commands.push(md::Command::BindVertexArray { array: id });
            commands.push(md::Command::BindBuffer {
                target: md::gl::ELEMENT_ARRAY_BUFFER,
                buffer: state.element_buffer,
            });
            for (&binding, value) in &state.bindings {
                commands.push(md::Command::BindVertexBuffer {
                    binding,
                    buffer: value.buffer,
                    offset: value.offset,
                    stride: value.stride,
                });
                if value.divisor != 0 {
                    commands.push(md::Command::VertexBindingDivisor {
                        binding,
                        divisor: value.divisor,
                    });
                }
            }
            for (&index, attrib) in &state.attribs {
                if attrib.bound_storage {
                    if attrib.integer {
                        commands.push(md::Command::VertexAttribIFormat {
                            attribute: index,
                            size: attrib.size,
                            kind: attrib.kind,
                            offset: u32::try_from(attrib.offset)
                                .expect("relative attribute offset fits u32"),
                            binding: attrib.binding,
                        });
                    } else {
                        commands.push(md::Command::VertexAttribFormat {
                            attribute: index,
                            size: attrib.size,
                            kind: attrib.kind,
                            normalized: attrib.normalized,
                            offset: u32::try_from(attrib.offset)
                                .expect("relative attribute offset fits u32"),
                            binding: attrib.binding,
                        });
                    }
                    commands.push(md::Command::VertexAttribBinding {
                        attribute: index,
                        binding: attrib.binding,
                    });
                } else if attrib.integer {
                    commands.push(md::Command::VertexAttribIPointer {
                        index,
                        size: attrib.size,
                        kind: attrib.kind,
                        stride: attrib.stride,
                        offset: attrib.offset,
                        buffer: attrib.buffer,
                    });
                } else {
                    commands.push(md::Command::VertexAttribPointer {
                        index,
                        size: attrib.size,
                        kind: attrib.kind,
                        normalized: attrib.normalized,
                        stride: attrib.stride,
                        offset: attrib.offset,
                        buffer: attrib.buffer,
                    });
                }
                commands.push(if attrib.enabled {
                    md::Command::EnableVertexAttribArray { index }
                } else {
                    md::Command::DisableVertexAttribArray { index }
                });
                if attrib.divisor != 0 && !attrib.bound_storage {
                    commands.push(md::Command::VertexAttribDivisor {
                        index,
                        divisor: attrib.divisor,
                    });
                }
            }
        }
        for (&fb, state) in &self.framebuffer_states {
            for (&attachment, value) in &state.attachments {
                if !value.texture.is_none() {
                    commands.push(md::Command::FramebufferTexture {
                        framebuffer: fb,
                        target: md::gl::FRAMEBUFFER,
                        attachment,
                        texture: value.texture,
                        level: value.level,
                        layer: value.layer,
                    });
                } else if !value.renderbuffer.is_none() {
                    commands.push(md::Command::FramebufferRenderbuffer {
                        framebuffer: fb,
                        target: md::gl::FRAMEBUFFER,
                        attachment,
                        renderbuffer: value.renderbuffer,
                    });
                }
            }
            if !state.draw_buffers.is_empty() {
                commands.push(md::Command::DrawBuffers {
                    framebuffer: fb,
                    buffers: state.draw_buffers.clone(),
                });
            }
            commands.push(md::Command::ReadBuffer {
                framebuffer: fb,
                buffer: state.read_buffer,
            });
            for (&pname, &param) in &state.parameters {
                commands.push(md::Command::FramebufferParameter {
                    framebuffer: fb,
                    pname,
                    param,
                });
            }
        }
        for (&id, params) in &self.texture_params {
            for (&pname, &value) in &params.params {
                match value {
                    ParamValue::Int(param) => commands.push(md::Command::TextureParameter {
                        texture: id,
                        pname,
                        param,
                    }),
                    ParamValue::Float(value) => commands.push(md::Command::TextureParameterFloat {
                        texture: id,
                        pname,
                        value,
                    }),
                    ParamValue::Floats(values) => {
                        commands.push(md::Command::TextureParameterFloats {
                            texture: id,
                            pname,
                            values,
                        })
                    }
                }
            }
        }
        for (&id, params) in &self.sampler_params {
            for (&pname, &value) in &params.params {
                match value {
                    ParamValue::Int(param) => commands.push(md::Command::SamplerParameter {
                        sampler: id,
                        pname,
                        param,
                    }),
                    ParamValue::Float(value) => commands.push(md::Command::SamplerParameterFloat {
                        sampler: id,
                        pname,
                        value,
                    }),
                    ParamValue::Floats(values) => {
                        commands.push(md::Command::SamplerParameterFloats {
                            sampler: id,
                            pname,
                            values,
                        })
                    }
                }
            }
        }
        commands.push(md::Command::UseProgram {
            program: self.shadow.current_program,
        });
        commands.push(md::Command::BindFramebuffer {
            target: md::gl::READ_FRAMEBUFFER,
            framebuffer: self.shadow.bound_read_framebuffer,
        });
        commands.push(md::Command::BindFramebuffer {
            target: md::gl::DRAW_FRAMEBUFFER,
            framebuffer: self.shadow.bound_draw_framebuffer,
        });
        for (&(unit, target), &texture) in &self.shadow.bound_textures {
            if !texture.is_none() {
                commands.push(md::Command::BindTexture {
                    unit,
                    target,
                    texture,
                });
            }
        }
        for (&unit, &sampler) in &self.shadow.bound_samplers {
            if !sampler.is_none() {
                commands.push(md::Command::BindSampler { unit, sampler });
            }
        }
        for (&unit, &texture) in &self.shadow.bound_images {
            if !texture.is_none() {
                commands.push(md::Command::BindImageTexture {
                    unit,
                    texture,
                    level: 0,
                    layered: false,
                    layer: 0,
                    access: md::gl::READ_WRITE,
                    format: 0,
                });
            }
        }
        for (&(target, index), &(buffer, offset, size)) in &self.shadow.indexed_buffers {
            if buffer.is_none() {
                continue;
            }
            if offset == 0 && size == 0 {
                commands.push(md::Command::BindBufferBase {
                    target,
                    index,
                    buffer,
                });
            } else {
                commands.push(md::Command::BindBufferRange {
                    target,
                    index,
                    buffer,
                    offset,
                    size,
                });
            }
        }
        for (&target, &buffer) in &self.shadow.bound_buffers {
            if buffer.is_none() {
                continue;
            }
            commands.push(md::Command::BindBuffer { target, buffer });
        }
        commands.push(md::Command::BindBuffer {
            target: md::gl::ARRAY_BUFFER,
            buffer: self
                .shadow
                .bound_buffers
                .get(&md::gl::ARRAY_BUFFER)
                .copied()
                .unwrap_or(ObjectId::NONE),
        });
        commands.push(md::Command::BindVertexArray {
            array: self.shadow.current_vao,
        });
        for (&program, state) in &self.program_states {
            for (&location, uniform) in &state.uniforms {
                if let Some(info) = &state.info
                    && let Some(declared) = info.uniforms.iter().find(|declared| {
                        declared.location <= location
                            && location < declared.location.saturating_add(declared.size.max(1))
                    })
                    && !uniform_kind_matches(declared.kind, uniform.kind)
                {
                    continue;
                }
                commands.push(md::Command::Uniform {
                    program,
                    location,
                    kind: uniform.kind,
                    count: uniform.count,
                    data: uniform.data.clone(),
                });
            }
            if let Some(info) = &state.info {
                for (index, block) in info.uniform_blocks.iter().enumerate() {
                    commands.push(md::Command::UniformBlockBinding {
                        program,
                        index: index as u32,
                        binding: block.binding,
                    });
                }
            }
        }
        commands
    }

    pub fn swap_pre(&mut self) -> bool {
        let Some(active) = self.active.as_ref() else {
            return false;
        };
        if active.frame != self.frames_done.saturating_add(1) {
            return false;
        }
        self.finish_frame();
        true
    }

    fn finish_frame(&mut self) {
        let Some(mut active) = self.active.take() else {
            return;
        };
        let frame = active.frame;
        let mut present_content = None;
        let size = self.current_present_size();
        if size.0 > 0 && size.1 > 0 {
            self.present_size = size;
            if let Some(resource) = self.resources.get_mut(&self.present_image) {
                resource.desc = md::ResourceDesc {
                    kind: md::ResourceKind::Texture(md::TextureDesc {
                        target: md::TextureTarget::Texture2D,
                        width: size.0,
                        height: size.1,
                        depth: 1,
                        mip_levels: 1,
                        samples: 0,
                        internal_format: md::gl::RGBA8,
                        pixel_format: Some(godray_image::PixelFormat::R8G8B8A8Unorm),
                    }),
                };
            }
            present_content = self.read_present(size);
        }
        let end_ids: BTreeSet<ObjectId> = active
            .touched
            .iter()
            .copied()
            .filter(|id| *id != self.present_image)
            .collect();
        let mut end = BTreeMap::new();
        for id in end_ids {
            if let Some(data) = self.capture_content(id) {
                end.insert(id, data);
            }
        }
        for (&id, data) in &active.start {
            self.records.push(md::Record::Content {
                frame,
                stage: ContentStage::Start,
                resource: id,
                data: data.clone(),
            });
        }
        for (id, data) in end {
            self.records.push(md::Record::Content {
                frame,
                stage: ContentStage::End,
                resource: id,
                data,
            });
        }
        if let Some(data) = present_content {
            self.records.push(md::Record::Content {
                frame,
                stage: ContentStage::End,
                resource: self.present_image,
                data,
            });
            self.records.push(md::Record::Present {
                frame,
                present: md::Present {
                    image: self.present_image,
                    width: self.present_size.0,
                    height: self.present_size.1,
                },
            });
        }
        if !active.commands.is_empty() {
            self.records.push(md::Record::Commands {
                frame,
                commands: std::mem::take(&mut active.commands),
            });
        }
        let query_ids: Vec<ObjectId> = active.queries.iter().copied().collect();
        for id in query_ids {
            let Some(state) = self.query_states.get(&id) else {
                continue;
            };
            if state.active || !state.ended {
                continue;
            }
            let Some(value) = self.query_result(state.name, state.target) else {
                continue;
            };
            self.records.push(md::Record::QueryResult {
                frame,
                result: md::QueryResult {
                    query: id,
                    target: state.target,
                    value,
                },
            });
        }
        let mut stats = active.stats;
        stats.captured = active.start.len() as u32;
        stats.captured_bytes = active.start.values().map(|data| data.len() as u64).sum();
        self.records.push(md::Record::ContentStats { frame, stats });
        self.records.push(md::Record::FrameEnd(frame));
        if frame == self.settings.last {
            self.pending_finish = true;
        }
    }

    fn query_result(&self, name: u32, target: u32) -> Option<u64> {
        let gl = self.gl();
        let _guard = internal_guard();
        if matches!(target, md::gl::TIME_ELAPSED | md::gl::TIMESTAMP) {
            let mut value = 0u64;
            unsafe { (gl.get_query_object_ui64v)(name, 0x8866, &mut value) };
            Some(value)
        } else {
            let mut value = 0u32;
            unsafe { (gl.get_query_object_uiv)(name, 0x8866, &mut value) };
            Some(u64::from(value))
        }
    }

    fn current_present_size(&self) -> (u32, u32) {
        if let Some(dc) = current_dc() {
            let size = window_client_size(dc);
            if size.0 > 0 && size.1 > 0 {
                return size;
            }
        }
        self.present_size
    }

    fn read_present(&self, size: (u32, u32)) -> Option<Vec<u8>> {
        let gl = self.gl();
        let _guard = internal_guard();
        let (width, height) = (size.0 as i32, size.1 as i32);
        let mut saved_read_fbo = 0i32;
        unsafe { (gl.get_integerv)(md::gl::READ_FRAMEBUFFER_BINDING, &mut saved_read_fbo) };
        let mut saved_read_buffer = 0i32;
        unsafe { (gl.get_integerv)(0x0C02, &mut saved_read_buffer) };
        let mut saved_pack_buffer = 0i32;
        unsafe { (gl.get_integerv)(md::gl::PIXEL_PACK_BUFFER_BINDING, &mut saved_pack_buffer) };
        let mut saved_pack = 0i32;
        unsafe { (gl.get_integerv)(md::gl::PACK_ALIGNMENT, &mut saved_pack) };
        unsafe { (gl.bind_framebuffer)(md::gl::READ_FRAMEBUFFER, 0) };
        unsafe { (gl.read_buffer)(md::gl::BACK) };
        unsafe { (gl.bind_buffer)(md::gl::PIXEL_PACK_BUFFER, 0) };
        unsafe { (gl.pixel_store_i)(md::gl::PACK_ALIGNMENT, 1) };
        let mut data = vec![0u8; size.0 as usize * size.1 as usize * 4];
        unsafe {
            (gl.read_pixels)(
                0,
                0,
                width,
                height,
                md::gl::RGBA,
                md::gl::UNSIGNED_BYTE,
                data.as_mut_ptr().cast(),
            )
        };
        unsafe { (gl.pixel_store_i)(md::gl::PACK_ALIGNMENT, saved_pack) };
        unsafe { (gl.bind_buffer)(md::gl::PIXEL_PACK_BUFFER, saved_pack_buffer as u32) };
        unsafe { (gl.bind_framebuffer)(md::gl::READ_FRAMEBUFFER, saved_read_fbo as u32) };
        unsafe { (gl.read_buffer)(saved_read_buffer as u32) };
        let row = size.0 as usize * 4;
        let mut flipped = vec![0u8; data.len()];
        for y in 0..size.1 as usize {
            let source = y * row;
            let target = (size.1 as usize - 1 - y) * row;
            flipped[target..target + row].copy_from_slice(&data[source..source + row]);
        }
        Some(flipped)
    }

    pub fn swap_post(&mut self) {
        self.frames_done = self.frames_done.saturating_add(1);
        if self.pending_finish {
            self.pending_finish = false;
            finish_capture(self);
            return;
        }
        if self.finished {
            return;
        }
        if self.settings.path.is_none() {
            self.poll_trigger();
        }
        if self.settings.path.is_some()
            && self.active.is_none()
            && self.frames_done.saturating_add(1) >= self.settings.first
            && self.frames_done.saturating_add(1) <= self.settings.last
        {
            self.begin_frame(self.frames_done.saturating_add(1));
        }
    }

    fn poll_trigger(&mut self) {
        if self.finished || self.settings.path.is_some() {
            return;
        }
        let Some(control) = godray_control::global() else {
            return;
        };
        if !control.has_pending() {
            return;
        }
        let Some(trigger) = control.try_claim(godray_control::TriggerApi::OpenGL) else {
            return;
        };
        let first = self
            .frames_done
            .saturating_add(1)
            .saturating_add(trigger.skip);
        let Some(last) = first.checked_add(trigger.frames.saturating_sub(1)) else {
            control.finish(trigger.id, Err("capture frame range overflowed".to_owned()));
            return;
        };
        self.settings.path = Some(trigger.path.clone());
        self.settings.first = first;
        self.settings.last = last;
        self.settings.frames = trigger.frames;
        self.settings.capture_id = Some(trigger.id);
        self.settings.max_bytes = trigger.max_bytes;
    }
}

fn query_program_layout(gl: &Gl, name: u32, info: &mut md::ProgramInfo) {
    let mut uniform_count = 0i32;
    unsafe { (gl.get_programiv)(name, 0x8B86, &mut uniform_count) };
    let mut name_buffer = vec![0i8; 512];
    for index in 0..uniform_count.max(0) as u32 {
        let mut length = 0i32;
        let mut size = 0i32;
        let mut kind = 0u32;
        unsafe {
            (gl.get_active_uniform)(
                name,
                index,
                name_buffer.len() as i32,
                &mut length,
                &mut size,
                &mut kind,
                name_buffer.as_mut_ptr(),
            )
        };
        let uniform_name = c_char_string(&name_buffer);
        let location = unsafe { (gl.get_uniform_location)(name, name_buffer.as_ptr()) };
        let sampler_units = if md::names::is_sampler_type(kind) {
            let count = size.max(1) as usize;
            let mut units = Vec::with_capacity(count);
            for offset in 0..count {
                let mut unit = 0i32;
                if location >= 0 {
                    unsafe {
                        (gl.get_uniformiv)(name, location + offset as i32, &mut unit);
                    }
                }
                units.push(unit.max(0) as u32);
            }
            units
        } else {
            Vec::new()
        };
        info.uniforms.push(md::ProgramUniform {
            name: uniform_name,
            location,
            size,
            kind,
            sampler_units,
        });
    }
    let mut uniform_block_count = 0i32;
    unsafe {
        (gl.get_programiv)(
            name,
            md::gl::ACTIVE_UNIFORM_BLOCKS,
            &mut uniform_block_count,
        )
    };
    for index in 0..uniform_block_count.max(0) as u32 {
        let mut length = 0i32;
        name_buffer.fill(0);
        unsafe {
            (gl.get_active_uniform_block_name)(
                name,
                index,
                name_buffer.len() as i32,
                &mut length,
                name_buffer.as_mut_ptr(),
            );
        }
        let block_name = c_char_string(&name_buffer);
        let mut binding = 0i32;
        unsafe {
            (gl.get_active_uniform_block_iv)(
                name,
                index,
                md::gl::UNIFORM_BLOCK_BINDING,
                &mut binding,
            );
        }
        let mut data_size = 0i32;
        unsafe {
            (gl.get_active_uniform_block_iv)(
                name,
                index,
                md::gl::UNIFORM_BLOCK_DATA_SIZE,
                &mut data_size,
            );
        }
        let mut member_count = 0i32;
        unsafe {
            (gl.get_active_uniform_block_iv)(
                name,
                index,
                md::gl::UNIFORM_BLOCK_ACTIVE_UNIFORMS,
                &mut member_count,
            );
        }
        let member_count = member_count.max(0);
        let mut members = Vec::new();
        if member_count > 0 {
            let mut indices = vec![0u32; member_count as usize];
            unsafe {
                (gl.get_active_uniform_block_iv)(
                    name,
                    index,
                    md::gl::UNIFORM_BLOCK_ACTIVE_UNIFORM_INDICES,
                    indices.as_mut_ptr().cast(),
                );
            }
            let count = indices.len() as i32;
            let mut offsets = vec![0i32; indices.len()];
            let mut array_strides = vec![0i32; indices.len()];
            let mut matrix_strides = vec![0i32; indices.len()];
            let mut row_major = vec![0i32; indices.len()];
            unsafe {
                (gl.get_active_uniforms_iv)(
                    name,
                    count,
                    indices.as_ptr(),
                    md::gl::UNIFORM_OFFSET,
                    offsets.as_mut_ptr(),
                );
                (gl.get_active_uniforms_iv)(
                    name,
                    count,
                    indices.as_ptr(),
                    md::gl::UNIFORM_ARRAY_STRIDE,
                    array_strides.as_mut_ptr(),
                );
                (gl.get_active_uniforms_iv)(
                    name,
                    count,
                    indices.as_ptr(),
                    md::gl::UNIFORM_MATRIX_STRIDE,
                    matrix_strides.as_mut_ptr(),
                );
                (gl.get_active_uniforms_iv)(
                    name,
                    count,
                    indices.as_ptr(),
                    md::gl::UNIFORM_IS_ROW_MAJOR,
                    row_major.as_mut_ptr(),
                );
            }
            for (slot, &uniform_index) in indices.iter().enumerate() {
                let Some(uniform) = info.uniforms.get(uniform_index as usize) else {
                    continue;
                };
                members.push(md::ProgramUniformBlockMember {
                    name: uniform.name.clone(),
                    offset: offsets[slot].max(0) as u32,
                    size: uniform.size.max(0) as u32,
                    kind: uniform.kind,
                    array_stride: array_strides[slot].max(0) as u32,
                    matrix_stride: matrix_strides[slot].max(0) as u32,
                    row_major: row_major[slot] != 0,
                });
            }
        }
        info.uniform_blocks.push(md::ProgramUniformBlock {
            name: block_name,
            binding: binding.max(0) as u32,
            data_size: data_size.max(0) as u32,
            members,
        });
    }
    let mut attribute_count = 0i32;
    unsafe { (gl.get_programiv)(name, 0x8B89, &mut attribute_count) };
    for index in 0..attribute_count.max(0) as u32 {
        let mut length = 0i32;
        let mut size = 0i32;
        let mut kind = 0u32;
        unsafe {
            (gl.get_active_attrib)(
                name,
                index,
                name_buffer.len() as i32,
                &mut length,
                &mut size,
                &mut kind,
                name_buffer.as_mut_ptr(),
            )
        };
        let attribute_name = c_char_string(&name_buffer);
        let location = unsafe { (gl.get_attrib_location)(name, name_buffer.as_ptr()) };
        info.attributes.push(md::ProgramAttribute {
            name: attribute_name,
            location,
            size,
            kind,
            integer: is_integer_attrib_type(kind),
        });
    }
}

fn find_name(map: &HashMap<u32, ObjectId>, id: ObjectId) -> Option<u32> {
    map.iter()
        .find_map(|(&name, &value)| (value == id).then_some(name))
}

fn query_integer(gl: &Gl, pname: u32) -> u32 {
    let mut value = 0i32;
    unsafe { (gl.get_integerv)(pname, &mut value) };
    value.max(0) as u32
}

fn c_char_string(buffer: &[i8]) -> String {
    let bytes: Vec<u8> = buffer
        .iter()
        .take_while(|byte| **byte != 0)
        .map(|byte| *byte as u8)
        .collect();
    String::from_utf8_lossy(&bytes).into_owned()
}

fn uniform_kind_matches(declared: u32, kind: md::UniformKind) -> bool {
    let expected = match declared {
        md::gl::FLOAT => md::UniformKind::Float,
        md::gl::FLOAT_VEC2 => md::UniformKind::Float2,
        md::gl::FLOAT_VEC3 => md::UniformKind::Float3,
        md::gl::FLOAT_VEC4 => md::UniformKind::Float4,
        md::gl::INT_VEC2 | md::gl::BOOL_VEC2 => md::UniformKind::Int2,
        md::gl::INT_VEC3 | md::gl::BOOL_VEC3 => md::UniformKind::Int3,
        md::gl::INT_VEC4 | md::gl::BOOL_VEC4 => md::UniformKind::Int4,
        md::gl::UNSIGNED_INT => md::UniformKind::Uint,
        md::gl::UNSIGNED_INT_VEC2 => md::UniformKind::Uint2,
        md::gl::UNSIGNED_INT_VEC3 => md::UniformKind::Uint3,
        md::gl::UNSIGNED_INT_VEC4 => md::UniformKind::Uint4,
        md::gl::FLOAT_MAT2 => md::UniformKind::Matrix2,
        md::gl::FLOAT_MAT3 => md::UniformKind::Matrix3,
        md::gl::FLOAT_MAT4 => md::UniformKind::Matrix4,
        md::gl::FLOAT_MAT2X3 => md::UniformKind::Matrix2x3,
        md::gl::FLOAT_MAT2X4 => md::UniformKind::Matrix2x4,
        md::gl::FLOAT_MAT3X2 => md::UniformKind::Matrix3x2,
        md::gl::FLOAT_MAT3X4 => md::UniformKind::Matrix3x4,
        md::gl::FLOAT_MAT4X2 => md::UniformKind::Matrix4x2,
        md::gl::FLOAT_MAT4X3 => md::UniformKind::Matrix4x3,
        md::gl::INT | md::gl::BOOL => md::UniformKind::Int,
        other if md::names::is_sampler_type(other) => md::UniformKind::Int,
        _ => return true,
    };
    expected == kind
}

fn is_integer_attrib_type(kind: u32) -> bool {
    matches!(
        kind,
        md::gl::INT
            | md::gl::INT_VEC2
            | md::gl::INT_VEC3
            | md::gl::INT_VEC4
            | md::gl::UNSIGNED_INT
            | md::gl::UNSIGNED_INT_VEC2
            | md::gl::UNSIGNED_INT_VEC3
            | md::gl::UNSIGNED_INT_VEC4
    )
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

fn slice_target(
    base_target: u32,
    layer: u32,
    layout: &[crate::capture::SliceLayout],
    texture: &md::TextureDesc,
) -> u32 {
    let layers = texture.layers().max(1);
    let is_cube = matches!(
        texture.target,
        md::TextureTarget::TextureCubeMap | md::TextureTarget::TextureCubeMapArray
    );
    let _ = layout;
    if is_cube && layers > 1 {
        md::gl::TEXTURE_CUBE_MAP_POSITIVE_X + (layer % 6)
    } else {
        base_target
    }
}

fn base_texture_target(target: u32) -> (u32, Option<u32>) {
    if (md::gl::TEXTURE_CUBE_MAP_POSITIVE_X..=md::gl::TEXTURE_CUBE_MAP_NEGATIVE_Z).contains(&target)
    {
        (
            md::gl::TEXTURE_CUBE_MAP,
            Some(target - md::gl::TEXTURE_CUBE_MAP_POSITIVE_X),
        )
    } else {
        (target, None)
    }
}

fn texture_extent(
    target: u32,
    width: i32,
    height: i32,
    depth: i32,
) -> (md::TextureTarget, i32, i32, i32) {
    match target {
        md::gl::TEXTURE_1D => (md::TextureTarget::Texture1D, width, 1, 1),
        md::gl::TEXTURE_1D_ARRAY => (md::TextureTarget::Texture1DArray, width, 1, height),
        md::gl::TEXTURE_3D => (md::TextureTarget::Texture3D, width, height, depth),
        md::gl::TEXTURE_RECTANGLE => (md::TextureTarget::TextureRectangle, width, height, 1),
        md::gl::TEXTURE_CUBE_MAP => (md::TextureTarget::TextureCubeMap, width, height, 1),
        md::gl::TEXTURE_2D_ARRAY => (
            md::TextureTarget::Texture2DArray,
            width,
            height,
            depth.max(1),
        ),
        md::gl::TEXTURE_CUBE_MAP_ARRAY => (
            md::TextureTarget::TextureCubeMapArray,
            width,
            height,
            depth.max(1),
        ),
        md::gl::TEXTURE_2D_MULTISAMPLE => {
            (md::TextureTarget::Texture2DMultisample, width, height, 1)
        }
        md::gl::TEXTURE_2D_MULTISAMPLE_ARRAY => (
            md::TextureTarget::Texture2DMultisampleArray,
            width,
            height,
            depth.max(1),
        ),
        _ => (md::TextureTarget::Texture2D, width, height, 1),
    }
}

fn index_size(kind: u32) -> u32 {
    match kind {
        md::gl::UNSIGNED_BYTE => 1,
        md::gl::UNSIGNED_SHORT => 2,
        _ => 4,
    }
}

fn maximum_index(kind: u32, data: &[u8]) -> Option<u32> {
    match index_size(kind) {
        1 => data.iter().copied().max().map(u32::from),
        2 => data
            .as_chunks::<2>()
            .0
            .iter()
            .map(|chunk| u32::from(u16::from_le_bytes(*chunk)))
            .max(),
        _ => data
            .as_chunks::<4>()
            .0
            .iter()
            .map(|chunk| u32::from_le_bytes(*chunk))
            .max(),
    }
}

fn vertex_element_bytes(size: i32, kind: u32) -> usize {
    if matches!(
        kind,
        md::gl::UNSIGNED_INT_2_10_10_10_REV | md::gl::INT_2_10_10_10_REV
    ) {
        return 4;
    }
    size.max(1) as usize * type_bytes(kind) as usize
}

fn format_components(format: u32) -> u32 {
    match format {
        md::gl::RED | md::gl::RED_INTEGER | md::gl::STENCIL_INDEX | md::gl::DEPTH_COMPONENT => 1,
        md::gl::RG | md::gl::RG_INTEGER => 2,
        md::gl::RGB | md::gl::BGR | md::gl::RGB_INTEGER | md::gl::BGR_INTEGER => 3,
        md::gl::RGBA | md::gl::BGRA | md::gl::RGBA_INTEGER | md::gl::BGRA_INTEGER => 4,
        md::gl::DEPTH_STENCIL => 4,
        _ => 4,
    }
}

fn type_bytes(kind: u32) -> u32 {
    match kind {
        md::gl::UNSIGNED_BYTE | md::gl::BYTE => 1,
        md::gl::UNSIGNED_SHORT
        | md::gl::SHORT
        | md::gl::HALF_FLOAT
        | md::gl::UNSIGNED_SHORT_5_6_5
        | md::gl::UNSIGNED_SHORT_4_4_4_4
        | md::gl::UNSIGNED_SHORT_5_5_5_1
        | md::gl::UNSIGNED_SHORT_5_6_5_REV
        | md::gl::UNSIGNED_SHORT_4_4_4_4_REV
        | md::gl::UNSIGNED_SHORT_1_5_5_5_REV => 2,
        md::gl::UNSIGNED_INT
        | md::gl::INT
        | md::gl::FLOAT
        | md::gl::FIXED
        | md::gl::INT_2_10_10_10_REV
        | md::gl::UNSIGNED_INT_2_10_10_10_REV
        | md::gl::UNSIGNED_INT_10F_11F_11F_REV
        | md::gl::UNSIGNED_INT_24_8
        | md::gl::UNSIGNED_INT_8_8_8_8
        | md::gl::UNSIGNED_INT_8_8_8_8_REV
        | md::gl::UNSIGNED_INT_10_10_10_2 => 4,
        md::gl::DOUBLE | md::gl::FLOAT_32_UNSIGNED_INT_24_8_REV => 8,
        _ => 1,
    }
}

fn pixel_bytes(format: u32, kind: u32) -> u32 {
    match kind {
        md::gl::UNSIGNED_SHORT_5_6_5
        | md::gl::UNSIGNED_SHORT_4_4_4_4
        | md::gl::UNSIGNED_SHORT_5_5_5_1
        | md::gl::UNSIGNED_SHORT_5_6_5_REV
        | md::gl::UNSIGNED_SHORT_4_4_4_4_REV
        | md::gl::UNSIGNED_SHORT_1_5_5_5_REV => 2,
        md::gl::UNSIGNED_INT_2_10_10_10_REV
        | md::gl::UNSIGNED_INT_10F_11F_11F_REV
        | md::gl::UNSIGNED_INT_24_8
        | md::gl::UNSIGNED_INT_8_8_8_8
        | md::gl::UNSIGNED_INT_8_8_8_8_REV
        | md::gl::UNSIGNED_INT_10_10_10_2 => 4,
        md::gl::FLOAT_32_UNSIGNED_INT_24_8_REV => 8,
        _ => format_components(format) * type_bytes(kind),
    }
}

fn client_image_size(
    format: u32,
    kind: u32,
    width: u32,
    height: u32,
    depth: u32,
    pixel_store: &BTreeMap<u32, i32>,
) -> usize {
    let bytes = pixel_bytes(format, kind) as usize;
    let alignment = pixel_store
        .get(&md::gl::UNPACK_ALIGNMENT)
        .copied()
        .unwrap_or(4)
        .max(1) as usize;
    let row_length = pixel_store
        .get(&md::gl::UNPACK_ROW_LENGTH)
        .copied()
        .unwrap_or(0)
        .max(0) as usize;
    let skip_rows = pixel_store
        .get(&md::gl::UNPACK_SKIP_ROWS)
        .copied()
        .unwrap_or(0)
        .max(0) as usize;
    let skip_pixels = pixel_store
        .get(&md::gl::UNPACK_SKIP_PIXELS)
        .copied()
        .unwrap_or(0)
        .max(0) as usize;
    let skip_images = pixel_store
        .get(&md::gl::UNPACK_SKIP_IMAGES)
        .copied()
        .unwrap_or(0)
        .max(0) as usize;
    let image_height = pixel_store
        .get(&md::gl::UNPACK_IMAGE_HEIGHT)
        .copied()
        .unwrap_or(0)
        .max(0) as usize;
    let width = width as usize;
    if width == 0 {
        return 0;
    }
    let height = height.max(1) as usize;
    let depth = depth.max(1) as usize;
    let row_stride = if row_length > 0 {
        row_length * bytes
    } else {
        (width * bytes).div_ceil(alignment) * alignment
    };
    let rows = if image_height > 0 {
        image_height
    } else {
        height
    };
    let last_row = (skip_images + depth - 1) * rows + skip_rows + height - 1;
    last_row * row_stride + skip_pixels * bytes + width * bytes
}

fn current_dc() -> Option<*mut std::ffi::c_void> {
    use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
    let module = unsafe { GetModuleHandleW(windows::core::w!("opengl32.dll")) }.ok()?;
    let pointer = unsafe { GetProcAddress(module, windows::core::s!("wglGetCurrentDC")) }?;
    let get: unsafe extern "system" fn() -> *mut std::ffi::c_void =
        unsafe { std::mem::transmute(pointer) };
    let dc = unsafe { get() };
    (!dc.is_null()).then_some(dc)
}

fn current_pixel_format() -> Option<md::PixelFormat> {
    use windows::Win32::Graphics::Gdi::HDC;
    use windows::Win32::Graphics::OpenGL::{
        DescribePixelFormat, GetPixelFormat, PFD_DOUBLEBUFFER, PIXELFORMATDESCRIPTOR,
    };
    let dc = current_dc()?;
    let dc = HDC(dc);
    let format = unsafe { GetPixelFormat(dc) };
    if format == 0 {
        return None;
    }
    let mut descriptor = PIXELFORMATDESCRIPTOR::default();
    let result = unsafe {
        DescribePixelFormat(
            dc,
            format,
            size_of::<PIXELFORMATDESCRIPTOR>() as u32,
            Some(&mut descriptor),
        )
    };
    if result == 0 {
        return None;
    }
    Some(md::PixelFormat {
        color_bits: u32::from(descriptor.cColorBits),
        alpha_bits: u32::from(descriptor.cAlphaBits),
        depth_bits: u32::from(descriptor.cDepthBits),
        stencil_bits: u32::from(descriptor.cStencilBits),
        double_buffer: (descriptor.dwFlags & PFD_DOUBLEBUFFER).0 != 0,
        samples: 0,
    })
}

fn window_client_size(dc: *mut std::ffi::c_void) -> (u32, u32) {
    use windows::Win32::Foundation::{HWND, RECT};
    use windows::Win32::Graphics::Gdi::WindowFromDC;
    use windows::Win32::UI::WindowsAndMessaging::GetClientRect;
    let window = unsafe { WindowFromDC(windows::Win32::Graphics::Gdi::HDC(dc)) };
    if window == HWND::default() {
        return (0, 0);
    }
    let mut rect = RECT::default();
    if unsafe { GetClientRect(window, &mut rect) }.is_err() {
        return (0, 0);
    }
    (
        (rect.right - rect.left).max(0) as u32,
        (rect.bottom - rect.top).max(0) as u32,
    )
}
