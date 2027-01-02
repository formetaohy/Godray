use std::collections::{BTreeMap, BTreeSet};

use godray_core::ObjectId;
use godray_image::PixelFormat;
use godray_model::opengl as md;
use godray_opengl::Capture;
use godray_opengl::canonical_size;

use crate::adapter::Error;
use crate::adapter::opengl::command_description;
use crate::adapter::opengl::model::{
    direct_draw_parameters, event_kind, is_dispatch_command, is_graphics_draw_command,
};
use crate::adapter::push_access;
use crate::frame::{
    Access, AttachmentReport, BlendStateReport, BlendTargetReport, DepthStencilStateReport, Event,
    EventKind, Frame as QueryFrame, IndexStream, PipelineInfo, PixelInfo, RasterizerStateReport,
    ResourceAccess, ResourceInfo, ScissorStateReport, StencilFaceReport, SubmissionInfo,
    VertexStream, ViewportStateReport,
};
use crate::timing::{QueryValues, TimestampSample, TimingInfo};
use crate::view::{
    AttachmentView, EventsView, FrameView, FramesView, PassView, PassesView, ShadersView,
};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ParamValue {
    Int(i64),
    Float(f32),
    Floats([f32; 4]),
}

#[derive(Clone, Copy, Debug)]
pub struct BoundBuffer {
    pub buffer: ObjectId,
    pub offset: i64,
    pub size: i64,
}

#[derive(Clone, Debug)]
pub struct GlAttrib {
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

impl Default for GlAttrib {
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

#[derive(Clone, Copy, Debug)]
pub struct GlBinding {
    pub buffer: ObjectId,
    pub offset: u64,
    pub stride: u32,
    pub divisor: u32,
}

impl Default for GlBinding {
    fn default() -> Self {
        Self {
            buffer: ObjectId::NONE,
            offset: 0,
            stride: 0,
            divisor: 0,
        }
    }
}

#[derive(Clone, Debug)]
pub struct GlVao {
    pub attribs: BTreeMap<u32, GlAttrib>,
    pub bindings: BTreeMap<u32, GlBinding>,
    pub element_buffer: ObjectId,
}

impl Default for GlVao {
    fn default() -> Self {
        Self {
            attribs: BTreeMap::new(),
            bindings: BTreeMap::new(),
            element_buffer: ObjectId::NONE,
        }
    }
}

#[derive(Clone, Debug)]
pub struct GlAttachment {
    pub texture: ObjectId,
    pub renderbuffer: ObjectId,
    pub level: i32,
    pub layer: Option<i32>,
}

#[derive(Clone, Debug)]
pub struct GlFramebuffer {
    pub attachments: BTreeMap<u32, GlAttachment>,
    pub draw_buffers: Vec<u32>,
    pub read_buffer: u32,
}

impl GlFramebuffer {
    fn new(default: bool) -> Self {
        Self {
            attachments: BTreeMap::new(),
            draw_buffers: if default {
                vec![md::gl::BACK]
            } else {
                Vec::new()
            },
            read_buffer: md::gl::BACK,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct StencilFace {
    pub function: u32,
    pub reference: i32,
    pub mask: u32,
    pub fail: u32,
    pub depth_fail: u32,
    pub pass: u32,
    pub write_mask: u32,
}

impl Default for StencilFace {
    fn default() -> Self {
        Self {
            function: md::gl::ALWAYS,
            reference: 0,
            mask: u32::MAX,
            fail: md::gl::KEEP,
            depth_fail: md::gl::KEEP,
            pass: md::gl::KEEP,
            write_mask: u32::MAX,
        }
    }
}

#[derive(Clone, Debug)]
pub struct UniformValue {
    pub kind: md::UniformKind,
    pub count: u32,
    pub data: Vec<u8>,
}

#[derive(Clone, Copy, Debug)]
pub struct ImageBinding {
    pub texture: ObjectId,
    pub level: i32,
    pub layered: bool,
    pub layer: i32,
    pub access: u32,
    pub format: u32,
}

#[derive(Clone, Copy, Debug)]
pub enum GlAttribConstant {
    Float([f32; 4]),
    Int([i32; 4]),
    Uint([u32; 4]),
}

#[derive(Clone, Copy, Debug)]
pub struct GlBlendTarget {
    pub source_rgb: u32,
    pub destination_rgb: u32,
    pub source_alpha: u32,
    pub destination_alpha: u32,
    pub equation_rgb: u32,
    pub equation_alpha: u32,
}

#[derive(Clone, Debug)]
pub struct GlState {
    pub default_framebuffer: ObjectId,
    pub bound_textures: BTreeMap<(u32, u32), ObjectId>,
    pub bound_samplers: BTreeMap<u32, ObjectId>,
    pub bound_buffers: BTreeMap<u32, BoundBuffer>,
    pub indexed_buffers: BTreeMap<(u32, u32), BoundBuffer>,
    pub bound_images: BTreeMap<u32, ImageBinding>,
    pub current_program: ObjectId,
    pub current_vao: ObjectId,
    pub vaos: BTreeMap<ObjectId, GlVao>,
    pub framebuffers: BTreeMap<ObjectId, GlFramebuffer>,
    pub bound_read_framebuffer: ObjectId,
    pub bound_draw_framebuffer: ObjectId,
    pub bound_renderbuffer: ObjectId,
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
    pub blend_targets: BTreeMap<u32, GlBlendTarget>,
    pub blend_color: [f32; 4],
    pub color_mask: [bool; 4],
    pub cull_face: u32,
    pub front_face: u32,
    pub polygon_mode_front: u32,
    pub polygon_mode_back: u32,
    pub polygon_offset_factor: f32,
    pub polygon_offset_units: f32,
    pub line_width: f32,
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
    pub attrib_constants: BTreeMap<u32, GlAttribConstant>,
    pub uniforms: BTreeMap<(ObjectId, i32), UniformValue>,
    pub transform_feedback: bool,
}

impl GlState {
    pub fn new(capture: &Capture) -> Self {
        let default_framebuffer = capture
            .resources
            .values()
            .find(|resource| {
                matches!(
                    resource.resource.kind,
                    md::ResourceKind::Framebuffer(md::FramebufferDesc { default: true })
                )
            })
            .map_or_else(|| ObjectId::from_raw(1), |resource| resource.id);
        let mut framebuffers = BTreeMap::new();
        framebuffers.insert(default_framebuffer, GlFramebuffer::new(true));
        Self {
            default_framebuffer,
            bound_textures: BTreeMap::new(),
            bound_samplers: BTreeMap::new(),
            bound_buffers: BTreeMap::new(),
            indexed_buffers: BTreeMap::new(),
            bound_images: BTreeMap::new(),
            current_program: ObjectId::NONE,
            current_vao: ObjectId::NONE,
            vaos: BTreeMap::new(),
            framebuffers,
            bound_read_framebuffer: default_framebuffer,
            bound_draw_framebuffer: default_framebuffer,
            bound_renderbuffer: ObjectId::NONE,
            enables: BTreeMap::new(),
            viewport: [0.0; 4],
            scissor: [0; 4],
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
            stencil_front: StencilFace::default(),
            stencil_back: StencilFace::default(),
            logic_op: md::gl::COPY,
            clip_origin: 0x8CA0,
            clip_depth: 0x935E,
            provoking_vertex: 0x8E4E,
            sample_mask: u32::MAX,
            sample_coverage_value: 1.0,
            sample_coverage_invert: false,
            primitive_restart_index: 0,
            attrib_constants: BTreeMap::new(),
            uniforms: BTreeMap::new(),
            transform_feedback: false,
        }
    }

    pub fn enabled(&self, cap: u32) -> bool {
        self.enables
            .get(&cap)
            .copied()
            .unwrap_or(matches!(cap, md::gl::DITHER | md::gl::MULTISAMPLE))
    }

    fn vao_mut(&mut self) -> &mut GlVao {
        let id = self.current_vao;
        self.vaos.entry(id).or_default()
    }

    fn framebuffer_mut(&mut self, id: ObjectId) -> &mut GlFramebuffer {
        let default = id == self.default_framebuffer;
        self.framebuffers
            .entry(id)
            .or_insert_with(|| GlFramebuffer::new(default))
    }
}

pub fn apply_state_command(_capture: &Capture, state: &mut GlState, command: &md::Command) {
    match command {
        md::Command::BindTexture {
            unit,
            target,
            texture,
        } => {
            state.bound_textures.insert((*unit, *target), *texture);
        }
        md::Command::BindSampler { unit, sampler } => {
            state.bound_samplers.insert(*unit, *sampler);
        }
        md::Command::BindBuffer { target, buffer } => {
            if *target == md::gl::ELEMENT_ARRAY_BUFFER {
                state.vao_mut().element_buffer = *buffer;
            } else {
                state.bound_buffers.insert(
                    *target,
                    BoundBuffer {
                        buffer: *buffer,
                        offset: 0,
                        size: 0,
                    },
                );
            }
        }
        md::Command::BindBufferBase {
            target,
            index,
            buffer,
        } => {
            let bound = BoundBuffer {
                buffer: *buffer,
                offset: 0,
                size: 0,
            };
            state.indexed_buffers.insert((*target, *index), bound);
            state.bound_buffers.insert(*target, bound);
        }
        md::Command::BindBufferRange {
            target,
            index,
            buffer,
            offset,
            size,
        } => {
            state.indexed_buffers.insert(
                (*target, *index),
                BoundBuffer {
                    buffer: *buffer,
                    offset: *offset,
                    size: *size,
                },
            );
            state.bound_buffers.insert(
                *target,
                BoundBuffer {
                    buffer: *buffer,
                    offset: 0,
                    size: 0,
                },
            );
        }
        md::Command::BindVertexArray { array } => {
            state.current_vao = *array;
            state.vaos.entry(*array).or_default();
        }
        md::Command::BindFramebuffer {
            target,
            framebuffer,
        } => match *target {
            md::gl::READ_FRAMEBUFFER => state.bound_read_framebuffer = *framebuffer,
            md::gl::DRAW_FRAMEBUFFER => state.bound_draw_framebuffer = *framebuffer,
            _ => {
                state.bound_read_framebuffer = *framebuffer;
                state.bound_draw_framebuffer = *framebuffer;
            }
        },
        md::Command::UseProgram { program } => state.current_program = *program,
        md::Command::BindImageTexture {
            unit,
            texture,
            level,
            layered,
            layer,
            access,
            format,
        } => {
            state.bound_images.insert(
                *unit,
                ImageBinding {
                    texture: *texture,
                    level: *level,
                    layered: *layered,
                    layer: *layer,
                    access: *access,
                    format: *format,
                },
            );
        }
        md::Command::Viewport {
            x,
            y,
            width,
            height,
        } => state.viewport = [*x, *y, *width, *height],
        md::Command::DepthRange { near, far } => state.depth_range = [*near, *far],
        md::Command::Scissor {
            x,
            y,
            width,
            height,
        } => state.scissor = [*x, *y, *width, *height],
        md::Command::Enable { cap } => {
            state.enables.insert(*cap, true);
        }
        md::Command::Disable { cap } => {
            state.enables.insert(*cap, false);
        }
        md::Command::DepthFunc { function } => state.depth_func = *function,
        md::Command::DepthMask { write } => state.depth_mask = *write,
        md::Command::ClearColor { rgba } => state.clear_color = *rgba,
        md::Command::ClearDepth { depth } => state.clear_depth = *depth,
        md::Command::ClearStencil { stencil } => state.clear_stencil = *stencil,
        md::Command::BlendFuncSeparate {
            source_rgb,
            destination_rgb,
            source_alpha,
            destination_alpha,
        } => {
            state.blend_source_rgb = *source_rgb;
            state.blend_destination_rgb = *destination_rgb;
            state.blend_source_alpha = *source_alpha;
            state.blend_destination_alpha = *destination_alpha;
            state.blend_targets.clear();
        }
        md::Command::BlendEquationSeparate { rgb, alpha } => {
            state.blend_equation_rgb = *rgb;
            state.blend_equation_alpha = *alpha;
            state.blend_targets.clear();
        }
        md::Command::BlendFuncSeparateIndexed {
            buffer,
            source_rgb,
            destination_rgb,
            source_alpha,
            destination_alpha,
        } => {
            let fallback = GlBlendTarget {
                source_rgb: state.blend_source_rgb,
                destination_rgb: state.blend_destination_rgb,
                source_alpha: state.blend_source_alpha,
                destination_alpha: state.blend_destination_alpha,
                equation_rgb: state.blend_equation_rgb,
                equation_alpha: state.blend_equation_alpha,
            };
            let target = state.blend_targets.entry(*buffer).or_insert(fallback);
            target.source_rgb = *source_rgb;
            target.destination_rgb = *destination_rgb;
            target.source_alpha = *source_alpha;
            target.destination_alpha = *destination_alpha;
        }
        md::Command::BlendEquationSeparateIndexed { buffer, rgb, alpha } => {
            let fallback = GlBlendTarget {
                source_rgb: state.blend_source_rgb,
                destination_rgb: state.blend_destination_rgb,
                source_alpha: state.blend_source_alpha,
                destination_alpha: state.blend_destination_alpha,
                equation_rgb: state.blend_equation_rgb,
                equation_alpha: state.blend_equation_alpha,
            };
            let target = state.blend_targets.entry(*buffer).or_insert(fallback);
            target.equation_rgb = *rgb;
            target.equation_alpha = *alpha;
        }
        md::Command::BlendColor { rgba } => state.blend_color = *rgba,
        md::Command::ColorMask {
            red,
            green,
            blue,
            alpha,
        } => state.color_mask = [*red, *green, *blue, *alpha],
        md::Command::CullFace { mode } => state.cull_face = *mode,
        md::Command::FrontFace { mode } => state.front_face = *mode,
        md::Command::PolygonMode { face, mode } => match *face {
            md::gl::FRONT => state.polygon_mode_front = *mode,
            md::gl::BACK => state.polygon_mode_back = *mode,
            _ => {
                state.polygon_mode_front = *mode;
                state.polygon_mode_back = *mode;
            }
        },
        md::Command::PolygonOffset { factor, units } => {
            state.polygon_offset_factor = *factor;
            state.polygon_offset_units = *units;
        }
        md::Command::LineWidth { width } => state.line_width = *width,
        md::Command::StencilFuncSeparate {
            face,
            function,
            reference,
            mask,
        } => {
            for target in stencil_faces(state, *face) {
                target.function = *function;
                target.reference = *reference;
                target.mask = *mask;
            }
        }
        md::Command::StencilOpSeparate {
            face,
            fail,
            depth_fail,
            pass,
        } => {
            for target in stencil_faces(state, *face) {
                target.fail = *fail;
                target.depth_fail = *depth_fail;
                target.pass = *pass;
            }
        }
        md::Command::StencilMaskSeparate { face, mask } => {
            for target in stencil_faces(state, *face) {
                target.write_mask = *mask;
            }
        }
        md::Command::LogicOp { op } => state.logic_op = *op,
        md::Command::ClipControl { origin, depth } => {
            state.clip_origin = *origin;
            state.clip_depth = *depth;
        }
        md::Command::ProvokingVertex { mode } => state.provoking_vertex = *mode,
        md::Command::SampleMask { mask } => state.sample_mask = *mask,
        md::Command::SampleCoverage { value, invert } => {
            state.sample_coverage_value = *value;
            state.sample_coverage_invert = *invert;
        }
        md::Command::PrimitiveRestartIndex { index } => state.primitive_restart_index = *index,
        md::Command::Uniform {
            program,
            location,
            kind,
            count,
            data,
        } => {
            state.uniforms.insert(
                (*program, *location),
                UniformValue {
                    kind: *kind,
                    count: *count,
                    data: data.clone(),
                },
            );
        }
        md::Command::VertexAttribPointer {
            index,
            size,
            kind,
            normalized,
            stride,
            offset,
            buffer,
        } => {
            let vao = state.vao_mut();
            let attrib = vao.attribs.entry(*index).or_default();
            attrib.size = *size;
            attrib.kind = *kind;
            attrib.normalized = *normalized;
            attrib.integer = false;
            attrib.stride = *stride;
            attrib.offset = *offset;
            attrib.buffer = *buffer;
            attrib.bound_storage = false;
        }
        md::Command::VertexAttribIPointer {
            index,
            size,
            kind,
            stride,
            offset,
            buffer,
        } => {
            let vao = state.vao_mut();
            let attrib = vao.attribs.entry(*index).or_default();
            attrib.size = *size;
            attrib.kind = *kind;
            attrib.normalized = false;
            attrib.integer = true;
            attrib.stride = *stride;
            attrib.offset = *offset;
            attrib.buffer = *buffer;
            attrib.bound_storage = false;
        }
        md::Command::EnableVertexAttribArray { index } => {
            state.vao_mut().attribs.entry(*index).or_default().enabled = true;
        }
        md::Command::DisableVertexAttribArray { index } => {
            state.vao_mut().attribs.entry(*index).or_default().enabled = false;
        }
        md::Command::VertexAttribDivisor { index, divisor } => {
            state.vao_mut().attribs.entry(*index).or_default().divisor = *divisor;
        }
        md::Command::VertexAttribFloat { index, values } => {
            state
                .attrib_constants
                .insert(*index, GlAttribConstant::Float(*values));
        }
        md::Command::VertexAttribInt { index, values } => {
            state
                .attrib_constants
                .insert(*index, GlAttribConstant::Int(*values));
        }
        md::Command::VertexAttribUint { index, values } => {
            state
                .attrib_constants
                .insert(*index, GlAttribConstant::Uint(*values));
        }
        md::Command::VertexAttribFormat {
            attribute,
            size,
            kind,
            normalized,
            offset,
            binding,
        } => {
            let attrib = state.vao_mut().attribs.entry(*attribute).or_default();
            attrib.size = *size;
            attrib.kind = *kind;
            attrib.normalized = *normalized;
            attrib.integer = false;
            attrib.offset = u64::from(*offset);
            attrib.binding = *binding;
            attrib.bound_storage = true;
        }
        md::Command::VertexAttribIFormat {
            attribute,
            size,
            kind,
            offset,
            binding,
        } => {
            let attrib = state.vao_mut().attribs.entry(*attribute).or_default();
            attrib.size = *size;
            attrib.kind = *kind;
            attrib.normalized = false;
            attrib.integer = true;
            attrib.offset = u64::from(*offset);
            attrib.binding = *binding;
            attrib.bound_storage = true;
        }
        md::Command::VertexAttribBinding { attribute, binding } => {
            state
                .vao_mut()
                .attribs
                .entry(*attribute)
                .or_default()
                .binding = *binding;
        }
        md::Command::BindVertexBuffer {
            binding,
            buffer,
            offset,
            stride,
        } => {
            let vao = state.vao_mut();
            let entry = vao.bindings.entry(*binding).or_default();
            entry.buffer = *buffer;
            entry.offset = *offset;
            entry.stride = *stride;
        }
        md::Command::VertexBindingDivisor { binding, divisor } => {
            state
                .vao_mut()
                .bindings
                .entry(*binding)
                .or_default()
                .divisor = *divisor;
        }
        md::Command::FramebufferTexture {
            framebuffer,
            attachment,
            texture,
            level,
            layer,
            ..
        } => {
            let fb = state.framebuffer_mut(*framebuffer);
            if texture.is_none() {
                fb.attachments.remove(attachment);
            } else {
                fb.attachments.insert(
                    *attachment,
                    GlAttachment {
                        texture: *texture,
                        renderbuffer: ObjectId::NONE,
                        level: *level,
                        layer: *layer,
                    },
                );
            }
        }
        md::Command::FramebufferRenderbuffer {
            framebuffer,
            attachment,
            renderbuffer,
            ..
        } => {
            let fb = state.framebuffer_mut(*framebuffer);
            if renderbuffer.is_none() {
                fb.attachments.remove(attachment);
            } else {
                fb.attachments.insert(
                    *attachment,
                    GlAttachment {
                        texture: ObjectId::NONE,
                        renderbuffer: *renderbuffer,
                        level: 0,
                        layer: None,
                    },
                );
            }
        }
        md::Command::DrawBuffers {
            framebuffer,
            buffers,
        } => {
            state.framebuffer_mut(*framebuffer).draw_buffers = buffers.clone();
        }
        md::Command::ReadBuffer {
            framebuffer,
            buffer,
        } => {
            state.framebuffer_mut(*framebuffer).read_buffer = *buffer;
        }
        md::Command::BeginTransformFeedback { .. } => state.transform_feedback = true,
        md::Command::EndTransformFeedback => state.transform_feedback = false,
        _ => {}
    }
}

fn stencil_faces(state: &mut GlState, face: u32) -> Vec<&mut StencilFace> {
    let mut faces = Vec::new();
    if matches!(face, md::gl::FRONT | md::gl::FRONT_AND_BACK) {
        faces.push(&mut state.stencil_front);
    }
    if matches!(face, md::gl::BACK | md::gl::FRONT_AND_BACK) {
        faces.push(&mut state.stencil_back);
    }
    faces
}

pub struct Cache<'a> {
    pub capture: &'a Capture,
}

impl<'a> Cache<'a> {
    pub fn new(capture: &'a Capture) -> Self {
        Self { capture }
    }

    pub fn with_roots(capture: &'a Capture, _roots: &[std::path::PathBuf]) -> Self {
        Self { capture }
    }
}

fn mip_count_texture(desc: &md::TextureDesc) -> u32 {
    if desc.mip_levels > 0 {
        return desc.mip_levels;
    }
    let extent = desc.width.max(desc.height).max(desc.depth).max(1);
    u32::BITS - extent.leading_zeros()
}

fn resource_pixel(desc: &md::ResourceDesc) -> (Option<PixelInfo>, Option<String>) {
    match &desc.kind {
        md::ResourceKind::Buffer(_) => (None, None),
        md::ResourceKind::Texture(texture) => {
            let format = texture.pixel_format;
            let info = format.map(|format| PixelInfo {
                format,
                format_name: format.bare_name().to_owned(),
                extent: texture.base_extent(),
                mip_levels: mip_count_texture(texture),
                layers: texture.layers().max(1),
                samples: texture.samples.max(1),
            });
            let unreadable = info
                .is_none()
                .then(|| format!("0x{:x}", texture.internal_format));
            (info, unreadable)
        }
        md::ResourceKind::Renderbuffer(renderbuffer) => {
            let format = renderbuffer.pixel_format;
            let info = format.map(|format| PixelInfo {
                format,
                format_name: format.bare_name().to_owned(),
                extent: [renderbuffer.width.max(1), renderbuffer.height.max(1), 1],
                mip_levels: 1,
                layers: 1,
                samples: renderbuffer.samples.max(1),
            });
            let unreadable = info
                .is_none()
                .then(|| format!("0x{:x}", renderbuffer.internal_format));
            (info, unreadable)
        }
        _ => (None, None),
    }
}

fn attachment_resource(attachment: &GlAttachment) -> Option<ObjectId> {
    if !attachment.texture.is_none() {
        Some(attachment.texture)
    } else if !attachment.renderbuffer.is_none() {
        Some(attachment.renderbuffer)
    } else {
        None
    }
}

fn attachment_role(attachment: u32) -> &'static str {
    if (md::gl::COLOR_ATTACHMENT0..md::gl::COLOR_ATTACHMENT0 + 32).contains(&attachment) {
        "color"
    } else {
        match attachment {
            md::gl::DEPTH_ATTACHMENT | md::gl::STENCIL_ATTACHMENT => "depth-stencil",
            md::gl::DEPTH_STENCIL_ATTACHMENT => "depth-stencil",
            _ => "color",
        }
    }
}

fn draw_attachments(
    capture: &Capture,
    state: &GlState,
    presented: Option<ObjectId>,
) -> Vec<(u32, ObjectId, &'static str)> {
    let fbo_id = state.bound_draw_framebuffer;
    if fbo_id == state.default_framebuffer || !state.framebuffers.contains_key(&fbo_id) {
        return presented
            .map(|image| vec![(md::gl::BACK, image, "color")])
            .unwrap_or_default();
    }
    let Some(fbo) = state.framebuffers.get(&fbo_id) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    if fbo.draw_buffers.is_empty() {
        for (&attachment, value) in &fbo.attachments {
            if let Some(resource) = attachment_resource(value) {
                out.push((attachment, resource, attachment_role(attachment)));
            }
        }
    } else {
        for &buffer in &fbo.draw_buffers {
            if buffer == md::gl::NONE {
                continue;
            }
            if let Some(value) = fbo.attachments.get(&buffer)
                && let Some(resource) = attachment_resource(value)
            {
                out.push((buffer, resource, attachment_role(buffer)));
            }
        }
    }
    let _ = capture;
    out
}

fn depth_attachment(state: &GlState) -> Option<(u32, ObjectId)> {
    if state.bound_draw_framebuffer == state.default_framebuffer {
        return None;
    }
    let fbo = state.framebuffers.get(&state.bound_draw_framebuffer)?;
    for attachment in [
        md::gl::DEPTH_ATTACHMENT,
        md::gl::DEPTH_STENCIL_ATTACHMENT,
        md::gl::STENCIL_ATTACHMENT,
    ] {
        if let Some(value) = fbo.attachments.get(&attachment)
            && let Some(resource) = attachment_resource(value)
        {
            return Some((attachment, resource));
        }
    }
    None
}

fn sampler_texture_target(kind: u32) -> Option<u32> {
    Some(match kind {
        md::gl::SAMPLER_1D
        | md::gl::SAMPLER_1D_SHADOW
        | md::gl::INT_SAMPLER_1D
        | md::gl::UNSIGNED_INT_SAMPLER_1D => md::gl::TEXTURE_1D,
        md::gl::SAMPLER_2D
        | md::gl::SAMPLER_2D_SHADOW
        | md::gl::INT_SAMPLER_2D
        | md::gl::UNSIGNED_INT_SAMPLER_2D => md::gl::TEXTURE_2D,
        md::gl::SAMPLER_3D | md::gl::INT_SAMPLER_3D | md::gl::UNSIGNED_INT_SAMPLER_3D => {
            md::gl::TEXTURE_3D
        }
        md::gl::SAMPLER_CUBE
        | md::gl::SAMPLER_CUBE_SHADOW
        | md::gl::INT_SAMPLER_CUBE
        | md::gl::UNSIGNED_INT_SAMPLER_CUBE => md::gl::TEXTURE_CUBE_MAP,
        md::gl::SAMPLER_2D_RECT | md::gl::SAMPLER_2D_RECT_SHADOW => md::gl::TEXTURE_RECTANGLE,
        md::gl::SAMPLER_1D_ARRAY
        | md::gl::SAMPLER_1D_ARRAY_SHADOW
        | md::gl::INT_SAMPLER_1D_ARRAY => md::gl::TEXTURE_1D_ARRAY,
        md::gl::SAMPLER_2D_ARRAY
        | md::gl::SAMPLER_2D_ARRAY_SHADOW
        | md::gl::INT_SAMPLER_2D_ARRAY => md::gl::TEXTURE_2D_ARRAY,
        md::gl::SAMPLER_BUFFER | md::gl::INT_SAMPLER_BUFFER => md::gl::TEXTURE_BUFFER,
        md::gl::SAMPLER_2D_MULTISAMPLE => md::gl::TEXTURE_2D_MULTISAMPLE,
        md::gl::SAMPLER_2D_MULTISAMPLE_ARRAY => md::gl::TEXTURE_2D_MULTISAMPLE_ARRAY,
        _ => return None,
    })
}

fn explicit_sampler_unit(
    state: &GlState,
    program: ObjectId,
    uniform: &md::ProgramUniform,
    offset: usize,
) -> Option<i32> {
    let at = |location: i32| {
        state
            .uniforms
            .get(&(program, location))
            .filter(|value| value.kind == md::UniformKind::Int && value.data.len() >= 4)
    };
    at(uniform.location)
        .and_then(|value| {
            value
                .data
                .as_chunks::<4>()
                .0
                .get(offset)
                .map(|chunk| i32::from_le_bytes(*chunk))
        })
        .or_else(|| {
            at(uniform.location + offset as i32).and_then(|value| {
                value
                    .data
                    .as_chunks::<4>()
                    .0
                    .first()
                    .map(|chunk| i32::from_le_bytes(*chunk))
            })
        })
        .or_else(|| uniform.sampler_units.get(offset).map(|unit| *unit as i32))
}

fn sampler_units(capture: &Capture, state: &GlState) -> Vec<(u32, i32, String, u32)> {
    let program = state.current_program;
    if program.is_none() {
        return Vec::new();
    }
    let Some(info) = capture.programs.get(&program) else {
        return Vec::new();
    };
    let mut units = Vec::new();
    for uniform in &info.uniforms {
        if !md::names::is_sampler_type(uniform.kind) {
            continue;
        }
        let Some(target) = sampler_texture_target(uniform.kind) else {
            continue;
        };
        let count = uniform.size.max(1) as usize;
        for offset in 0..count {
            let Some(unit) =
                explicit_sampler_unit(state, program, uniform, offset).filter(|unit| *unit >= 0)
            else {
                continue;
            };
            units.push((
                unit as u32,
                uniform.location + offset as i32,
                uniform.name.clone(),
                target,
            ));
        }
    }
    units
}

fn bound_texture_for_unit(state: &GlState, unit: u32, target: Option<u32>) -> Option<ObjectId> {
    let target = target?;
    state
        .bound_textures
        .get(&(unit, target))
        .copied()
        .filter(|texture| !texture.is_none())
}

fn image_access(access: u32) -> Access {
    match access {
        0x88B8 => Access::Read,
        0x88B9 => Access::Write,
        _ => Access::ReadWrite,
    }
}

fn push_draw_accesses(
    capture: &Capture,
    state: &GlState,
    presented: Option<ObjectId>,
    indexed: bool,
    out: &mut Vec<ResourceAccess>,
) {
    let vao = state.vaos.get(&state.current_vao);
    if let Some(vao) = vao {
        for attrib in vao.attribs.values() {
            if !attrib.enabled {
                continue;
            }
            let buffer = if attrib.bound_storage {
                vao.bindings
                    .get(&attrib.binding)
                    .map_or(ObjectId::NONE, |binding| binding.buffer)
            } else {
                attrib.buffer
            };
            if !buffer.is_none() {
                push_access(out, buffer, Access::Read);
            }
        }
        if indexed && !vao.element_buffer.is_none() {
            push_access(out, vao.element_buffer, Access::Read);
        }
    }
    if indexed
        && let Some(vao) = state.vaos.get(&state.current_vao)
        && !vao.element_buffer.is_none()
    {
        push_access(out, vao.element_buffer, Access::Read);
    }
    for (unit, _location, _name, target) in sampler_units(capture, state) {
        if let Some(texture) = bound_texture_for_unit(state, unit, Some(target)) {
            push_access(out, texture, Access::Read);
        }
    }
    for binding in state.bound_images.values() {
        if !binding.texture.is_none() {
            push_access(out, binding.texture, image_access(binding.access));
        }
    }
    for ((target, _index), bound) in &state.indexed_buffers {
        if bound.buffer.is_none() {
            continue;
        }
        match *target {
            md::gl::UNIFORM_BUFFER => push_access(out, bound.buffer, Access::Read),
            md::gl::SHADER_STORAGE_BUFFER
            | md::gl::ATOMIC_COUNTER_BUFFER
            | md::gl::TRANSFORM_FEEDBACK_BUFFER => {
                push_access(out, bound.buffer, Access::ReadWrite)
            }
            _ => {}
        }
    }
    if let Some(bound) = state.bound_buffers.get(&md::gl::TEXTURE_BUFFER)
        && !bound.buffer.is_none()
    {
        push_access(out, bound.buffer, Access::Read);
    }
    if state.transform_feedback {
        for ((target, _), bound) in &state.indexed_buffers {
            if *target == md::gl::TRANSFORM_FEEDBACK_BUFFER && !bound.buffer.is_none() {
                push_access(out, bound.buffer, Access::Write);
            }
        }
    }
    for (attachment, resource, role) in draw_attachments(capture, state, presented) {
        if role != "color" {
            continue;
        }
        if state.color_mask.iter().any(|enabled| *enabled) {
            push_access(out, resource, Access::Write);
        }
        let _ = attachment;
    }
    if let Some((attachment, resource)) = depth_attachment(state) {
        let depth_test = state.enabled(md::gl::DEPTH_TEST);
        let stencil_test = state.enabled(md::gl::STENCIL_TEST);
        let depth_write = depth_test && state.depth_mask;
        let stencil_write = stencil_test
            && (state.stencil_front.write_mask != 0 || state.stencil_back.write_mask != 0);
        let access = match (depth_test || stencil_test, depth_write || stencil_write) {
            (true, true) => Some(Access::ReadWrite),
            (true, false) => Some(Access::Read),
            (false, true) => Some(Access::Write),
            (false, false) => None,
        };
        if let Some(access) = access {
            push_access(out, resource, access);
        }
        let _ = attachment;
    }
}

fn push_attachment_writes(
    capture: &Capture,
    state: &GlState,
    presented: Option<ObjectId>,
    mask: u32,
    out: &mut Vec<ResourceAccess>,
) {
    const COLOR_BUFFER_BIT: u32 = 0x0000_4000;
    const DEPTH_BUFFER_BIT: u32 = 0x0000_0100;
    const STENCIL_BUFFER_BIT: u32 = 0x0000_0400;
    if mask & COLOR_BUFFER_BIT != 0 {
        for (_, resource, role) in draw_attachments(capture, state, presented) {
            if role == "color" {
                push_access(out, resource, Access::Write);
            }
        }
    }
    if mask & (DEPTH_BUFFER_BIT | STENCIL_BUFFER_BIT) != 0
        && let Some((_, resource)) = depth_attachment(state)
    {
        push_access(out, resource, Access::Write);
    }
}

pub(crate) fn command_accesses(
    capture: &Capture,
    state: &mut GlState,
    command: &md::Command,
    presented: Option<ObjectId>,
) -> Vec<ResourceAccess> {
    let mut out: Vec<ResourceAccess> = Vec::new();
    let graphics = is_graphics_draw_command(command);
    let dispatch = is_dispatch_command(command);
    match command {
        md::Command::BindTexture { texture, .. }
        | md::Command::BindSampler {
            sampler: texture, ..
        } => {
            push_access(&mut out, *texture, Access::State);
        }
        md::Command::BindBuffer { buffer, target } => {
            let _ = target;
            push_access(&mut out, *buffer, Access::State);
        }
        md::Command::BindBufferBase { buffer, .. }
        | md::Command::BindBufferRange { buffer, .. } => {
            push_access(&mut out, *buffer, Access::State);
        }
        md::Command::BindVertexArray { array } => {
            push_access(&mut out, *array, Access::State);
        }
        md::Command::BindFramebuffer { framebuffer, .. } => {
            push_access(&mut out, *framebuffer, Access::State);
        }
        md::Command::UseProgram { program } => {
            push_access(&mut out, *program, Access::State);
        }
        md::Command::BindImageTexture { texture, .. } => {
            push_access(&mut out, *texture, Access::State);
        }
        md::Command::Uniform { program, .. } => {
            push_access(&mut out, *program, Access::State);
        }
        md::Command::ShaderSource { shader, .. } => {
            push_access(&mut out, *shader, Access::Write);
        }
        md::Command::AttachShader { program, shader } => {
            push_access(&mut out, *program, Access::State);
            push_access(&mut out, *shader, Access::State);
        }
        md::Command::LinkProgram { program } => {
            push_access(&mut out, *program, Access::State);
        }
        md::Command::VertexAttribPointer { buffer, .. }
        | md::Command::VertexAttribIPointer { buffer, .. } => {
            push_access(&mut out, *buffer, Access::State);
        }
        md::Command::BindVertexBuffer { buffer, .. } => {
            push_access(&mut out, *buffer, Access::State);
        }
        md::Command::TexStorage { texture, .. } => {
            push_access(&mut out, *texture, Access::State);
        }
        md::Command::TexImage { texture, .. }
        | md::Command::TexSubImage { texture, .. }
        | md::Command::CompressedTexImage { texture, .. }
        | md::Command::CompressedTexSubImage { texture, .. } => {
            push_access(&mut out, *texture, Access::Write);
        }
        md::Command::GenerateMipmap { texture } => {
            push_access(&mut out, *texture, Access::Write);
        }
        md::Command::TextureParameter { texture, .. }
        | md::Command::TextureParameterFloat { texture, .. }
        | md::Command::TextureParameterFloats { texture, .. } => {
            push_access(&mut out, *texture, Access::State);
        }
        md::Command::TextureBuffer {
            texture, buffer, ..
        } => {
            push_access(&mut out, *texture, Access::State);
            push_access(&mut out, *buffer, Access::State);
        }
        md::Command::BufferData { buffer, .. }
        | md::Command::BufferSubData { buffer, .. }
        | md::Command::BufferStorage { buffer, .. } => {
            push_access(&mut out, *buffer, Access::Write);
        }
        md::Command::RenderbufferStorage { renderbuffer, .. } => {
            push_access(&mut out, *renderbuffer, Access::State);
        }
        md::Command::FramebufferTexture {
            framebuffer,
            texture,
            ..
        } => {
            push_access(&mut out, *framebuffer, Access::State);
            push_access(&mut out, *texture, Access::State);
        }
        md::Command::FramebufferRenderbuffer {
            framebuffer,
            renderbuffer,
            ..
        } => {
            push_access(&mut out, *framebuffer, Access::State);
            push_access(&mut out, *renderbuffer, Access::State);
        }
        md::Command::DrawBuffers { framebuffer, .. }
        | md::Command::ReadBuffer { framebuffer, .. }
        | md::Command::FramebufferParameter { framebuffer, .. } => {
            push_access(&mut out, *framebuffer, Access::State);
        }
        md::Command::Clear { mask } => {
            push_attachment_writes(capture, state, presented, *mask, &mut out);
        }
        md::Command::ClearFramebuffer {
            framebuffer,
            buffer,
            ..
        } => {
            if *framebuffer == state.default_framebuffer || *framebuffer == ObjectId::NONE {
                if let Some(presented) = presented {
                    push_access(&mut out, presented, Access::Write);
                }
            } else if let Some(fbo) = state.framebuffers.get(framebuffer)
                && let Some(value) = fbo.attachments.get(buffer)
                && let Some(resource) = attachment_resource(value)
            {
                push_access(&mut out, resource, Access::Write);
            }
        }
        md::Command::BlitFramebuffer {
            read_framebuffer,
            draw_framebuffer,
            ..
        } => {
            let read_id = if *read_framebuffer == state.default_framebuffer {
                state.bound_read_framebuffer
            } else {
                *read_framebuffer
            };
            if let Some(fbo) = state.framebuffers.get(&read_id)
                && let Some(value) = fbo.attachments.get(&fbo.read_buffer)
                && let Some(resource) = attachment_resource(value)
            {
                push_access(&mut out, resource, Access::Read);
            }
            let draw_id = if *draw_framebuffer == state.default_framebuffer {
                state.bound_draw_framebuffer
            } else {
                *draw_framebuffer
            };
            let saved = state.bound_draw_framebuffer;
            let mut state_copy = state.clone();
            state_copy.bound_draw_framebuffer = draw_id;
            for (_, resource, _) in draw_attachments(capture, &state_copy, presented) {
                push_access(&mut out, resource, Access::Write);
            }
            let _ = saved;
        }
        md::Command::DrawArrays { .. } => {
            push_draw_accesses(capture, state, presented, false, &mut out);
        }
        md::Command::DrawElements { indices, .. } => {
            push_draw_accesses(capture, state, presented, true, &mut out);
            if let md::DrawIndices::Buffer { .. } = indices
                && let Some(vao) = state.vaos.get(&state.current_vao)
                && !vao.element_buffer.is_none()
            {
                push_access(&mut out, vao.element_buffer, Access::Read);
            }
        }
        md::Command::DrawArraysIndirect { buffer, .. } => {
            push_draw_accesses(capture, state, presented, false, &mut out);
            push_access(&mut out, *buffer, Access::Read);
        }
        md::Command::DrawElementsIndirect { buffer, .. } => {
            push_draw_accesses(capture, state, presented, true, &mut out);
            push_access(&mut out, *buffer, Access::Read);
        }
        md::Command::DispatchCompute { .. } => {
            push_dispatch_accesses(capture, state, &mut out);
        }
        md::Command::DispatchComputeIndirect { buffer, .. } => {
            push_dispatch_accesses(capture, state, &mut out);
            push_access(&mut out, *buffer, Access::Read);
        }
        md::Command::CopyBufferSubData {
            read_buffer,
            write_buffer,
            ..
        } => {
            push_access(&mut out, *read_buffer, Access::Read);
            push_access(&mut out, *write_buffer, Access::Write);
        }
        md::Command::CopyImageSubData {
            source,
            destination,
            ..
        } => {
            push_access(&mut out, *source, Access::Read);
            push_access(&mut out, *destination, Access::Write);
        }
        md::Command::CopyTexSubImage {
            read_framebuffer,
            texture,
            ..
        } => {
            let read_id = if *read_framebuffer == ObjectId::NONE {
                state.bound_read_framebuffer
            } else {
                *read_framebuffer
            };
            if let Some(fbo) = state.framebuffers.get(&read_id)
                && let Some(value) = fbo.attachments.get(&fbo.read_buffer)
                && let Some(resource) = attachment_resource(value)
            {
                push_access(&mut out, resource, Access::Read);
            }
            push_access(&mut out, *texture, Access::Write);
        }
        md::Command::BeginQuery { query, .. } | md::Command::QueryCounter { query, .. } => {
            push_access(&mut out, *query, Access::State);
        }
        md::Command::FenceSync { sync, .. } => {
            push_access(&mut out, *sync, Access::State);
        }
        md::Command::SamplerParameter { sampler, .. }
        | md::Command::SamplerParameterFloat { sampler, .. }
        | md::Command::SamplerParameterFloats { sampler, .. } => {
            push_access(&mut out, *sampler, Access::State);
        }
        md::Command::BeginTransformFeedback { .. } | md::Command::EndTransformFeedback => {}
        _ => {}
    }
    let _ = graphics;
    let _ = dispatch;
    apply_state_command(capture, state, command);
    out
}

fn push_dispatch_accesses(capture: &Capture, state: &GlState, out: &mut Vec<ResourceAccess>) {
    let _ = capture;
    for binding in state.bound_images.values() {
        if !binding.texture.is_none() {
            push_access(out, binding.texture, image_access(binding.access));
        }
    }
    for ((target, _), bound) in &state.indexed_buffers {
        if bound.buffer.is_none() {
            continue;
        }
        match *target {
            md::gl::UNIFORM_BUFFER => push_access(out, bound.buffer, Access::Read),
            md::gl::SHADER_STORAGE_BUFFER | md::gl::ATOMIC_COUNTER_BUFFER => {
                push_access(out, bound.buffer, Access::ReadWrite)
            }
            _ => {}
        }
    }
    if let Some(bound) = state.bound_buffers.get(&md::gl::TEXTURE_BUFFER)
        && !bound.buffer.is_none()
    {
        push_access(out, bound.buffer, Access::Read);
    }
}

pub fn query_frame(capture: &Capture, frame: u32) -> QueryFrame {
    query_frame_with_access(capture, frame, &BTreeMap::new())
}

pub fn query_frame_with_access(
    capture: &Capture,
    frame: u32,
    _traces: &BTreeMap<u32, godray_shader::access_trace::DynamicAccess>,
) -> QueryFrame {
    let mut result = QueryFrame {
        frame,
        events: Vec::new(),
        resources: BTreeMap::new(),
        presented: capture.presented_image(frame),
    };
    for resource in capture.resources.values() {
        let (pixel, unreadable_format) = resource_pixel(&resource.resource);
        result.resources.insert(
            resource.id,
            ResourceInfo {
                id: resource.id,
                kind: resource.resource.kind_name().to_owned(),
                name: capture.names.get(&resource.id).cloned().unwrap_or_default(),
                pixel,
                unreadable_format,
            },
        );
    }
    let Some(entry) = capture.frames.get(&frame) else {
        return result;
    };
    let presented = result.presented;
    let mut state = GlState::new(capture);
    for (index, command) in entry.commands.iter().enumerate() {
        let event_id = index as u32 + 1;
        let pipeline = state.current_program;
        let accesses = command_accesses(capture, &mut state, command, presented);
        let mut event = Event::new(event_id, event_kind(command), command_description(command))
            .with_accesses(accesses)
            .with_execution(0, 0, 1);
        if !pipeline.is_none() {
            event.pipeline = Some(pipeline);
        }
        if let Some(draw) = direct_draw_parameters(command) {
            event.draw = Some(draw);
        }
        result.events.push(event);
    }
    let derived: Vec<u32> = passes_view(capture, frame)
        .passes
        .into_iter()
        .filter(|pass| pass.kind == "derived")
        .map(|pass| pass.event)
        .collect();
    for event in &mut result.events {
        event.derived_pass = derived.contains(&event.id);
    }
    result
}

pub fn events_view(
    capture: &Capture,
    frame: u32,
    filter: &crate::EventFilter,
    only_draws: bool,
    limit: Option<usize>,
) -> EventsView {
    let query = query_frame(capture, frame);
    crate::view::events_view(&query, filter, only_draws, limit)
}

pub fn frames_view(capture: &Capture) -> FramesView {
    let frames = capture
        .frames
        .keys()
        .copied()
        .map(|frame| {
            let query = query_frame(capture, frame);
            let passes = passes_view(capture, frame).passes.len();
            let submissions = submissions(capture, frame).len();
            let presents = usize::from(
                capture
                    .frames
                    .get(&frame)
                    .is_some_and(|entry| entry.present.is_some()),
            );
            FrameView::from_query(&query, passes, submissions, presents)
        })
        .collect();
    FramesView { frames }
}

fn current_attachments(
    capture: &Capture,
    state: &GlState,
    presented: Option<ObjectId>,
) -> Vec<(u32, Option<ObjectId>, &'static str)> {
    let mut attachments = Vec::new();
    for (attachment, resource, role) in draw_attachments(capture, state, presented) {
        attachments.push((attachment, Some(resource), role));
    }
    if let Some((attachment, resource)) = depth_attachment(state) {
        attachments.push((attachment, Some(resource), "depth-stencil"));
    }
    attachments
}

fn attachment_views(
    capture: &Capture,
    attachments: &[(u32, Option<ObjectId>, &'static str)],
) -> Vec<AttachmentView> {
    attachments
        .iter()
        .map(|(attachment, resource, role)| {
            let format = resource.and_then(|id| {
                capture
                    .resources
                    .get(&id)
                    .and_then(|entry| entry.resource.pixel_format())
                    .map(|format| format.bare_name().to_owned())
            });
            let mut view = AttachmentView::new(resource.map_or(0, |id| id.raw()), *role);
            view.format = format;
            view.role = format!("{}:{}", role, md::names::attachment_name(*attachment));
            view
        })
        .collect()
}

fn attachment_key(
    attachments: &[(u32, Option<ObjectId>, &'static str)],
) -> Vec<(u32, Option<u32>, String)> {
    attachments
        .iter()
        .map(|(attachment, resource, role)| {
            (*attachment, resource.map(|id| id.raw()), (*role).to_owned())
        })
        .collect()
}

type DerivedPassKey = (Vec<(u32, Option<u32>, String)>, usize);

pub fn passes_view(capture: &Capture, frame: u32) -> PassesView {
    let commands = capture
        .frames
        .get(&frame)
        .map(|entry| entry.commands.as_slice())
        .unwrap_or(&[]);
    let presented = capture.presented_image(frame);
    let mut state = GlState::new(capture);
    let mut passes: Vec<PassView> = Vec::new();
    let mut derived: Option<DerivedPassKey> = None;
    for (index, command) in commands.iter().enumerate() {
        let event = index as u32 + 1;
        let graphics = is_graphics_draw_command(command)
            || matches!(
                command,
                md::Command::Clear { .. }
                    | md::Command::ClearFramebuffer { .. }
                    | md::Command::BlitFramebuffer { .. }
            );
        if graphics {
            let attachments = current_attachments(capture, &state, presented);
            let key = attachment_key(&attachments);
            if !key.is_empty() {
                let same = derived
                    .as_ref()
                    .is_some_and(|(active_key, _)| *active_key == key);
                if !same {
                    passes.push(
                        PassView::new(event, "derived", "render-targets")
                            .with_attachments(attachment_views(capture, &attachments)),
                    );
                    derived = Some((key, passes.len() - 1));
                }
                if let Some((_, pass_index)) = derived.as_ref() {
                    passes[*pass_index].end_event = Some(event);
                }
            }
        }
        apply_state_command(capture, &mut state, command);
    }
    PassesView { frame, passes }
}

pub fn usage_text(capture: &Capture, frame: u32, resource: ObjectId) -> Result<String, Error> {
    let query = query_frame(capture, frame);
    let usage = crate::usage(&query, resource).map_err(|_| Error::MissingResource {
        path: capture.path.clone(),
        resource: resource.raw(),
    })?;
    Ok(crate::adapter::query_report::usage_text(&usage))
}

pub fn atomic_written_resources(
    _capture: &Capture,
    _frame: u32,
    _candidates: &BTreeSet<ObjectId>,
) -> BTreeSet<ObjectId> {
    BTreeSet::new()
}

pub fn atomic_derived_resources(_capture: &Capture, _frame: u32) -> BTreeSet<ObjectId> {
    BTreeSet::new()
}

pub fn query_frame_cached(
    capture: &Capture,
    frame: u32,
    _traces: &BTreeMap<u32, godray_shader::access_trace::DynamicAccess>,
    _cache: &mut Cache,
) -> QueryFrame {
    query_frame(capture, frame)
}

pub fn geometry_issues_with_query(
    _capture: &Capture,
    _frame: u32,
    _query: &QueryFrame,
) -> Result<Vec<crate::geometry::GeometryIssue>, Error> {
    Ok(Vec::new())
}

pub fn overdraw_target_candidates(
    capture: &Capture,
    frame: u32,
    events: &[u32],
) -> Vec<Vec<ObjectId>> {
    let mut result = vec![Vec::new(); events.len()];
    let mut by_event: BTreeMap<u32, Vec<usize>> = BTreeMap::new();
    for (index, event) in events.iter().copied().enumerate() {
        by_event.entry(event).or_default().push(index);
    }
    let Some(entry) = capture.frames.get(&frame) else {
        return result;
    };
    let presented = capture.presented_image(frame);
    let mut state = GlState::new(capture);
    for (index, command) in entry.commands.iter().enumerate() {
        let event = index as u32 + 1;
        if let Some(indices) = by_event.get(&event) {
            let mut candidates = Vec::new();
            for (_, resource, _) in draw_attachments(capture, &state, presented) {
                candidates.push(resource);
            }
            if let Some((_, resource)) = depth_attachment(&state) {
                candidates.push(resource);
            }
            for &index in indices {
                result[index] = candidates.clone();
            }
        }
        apply_state_command(capture, &mut state, command);
    }
    result
}

fn state_at(capture: &Capture, frame: u32, event: u32) -> Result<(GlState, &md::Command), Error> {
    let entry = capture
        .frames
        .get(&frame)
        .ok_or_else(|| Error::UnsupportedQuery(format!("frame {frame} is missing")))?;
    let position = event
        .checked_sub(1)
        .and_then(|index| entry.commands.get(index as usize))
        .ok_or_else(|| Error::MissingEvent {
            path: capture.path.clone(),
            event,
        })?;
    let mut state = GlState::new(capture);
    for command in &entry.commands[..event as usize - 1] {
        apply_state_command(capture, &mut state, command);
    }
    Ok((state, position))
}

pub fn draw_report(capture: &Capture, frame: u32, event: u32) -> Result<crate::DrawReport, Error> {
    let (state, command) = state_at(capture, frame, event)?;
    draw_report_with_state(capture, frame, event, command, &state)
}

pub(crate) fn draw_report_with_state(
    capture: &Capture,
    frame: u32,
    event: u32,
    command: &md::Command,
    state: &GlState,
) -> Result<crate::DrawReport, Error> {
    let presented = capture.presented_image(frame);
    let mut report = crate::DrawReport::new(frame, event, command_description(command));
    let program = state.current_program;
    if !program.is_none() {
        report.pipeline = Some(program);
        report.pipeline_kind = Some("program".to_owned());
        if let Some(info) = capture.programs.get(&program) {
            let shaders = info
                .shaders
                .iter()
                .map(|id| format!("#{}", id.raw()))
                .collect::<Vec<_>>()
                .join(",");
            report.pipeline_detail = Some(format!("program {} shaders {shaders}", program.raw()));
        } else {
            report.pipeline_detail = Some(format!("program {}", program.raw()));
        }
    }
    for (attachment, resource, role) in draw_attachments(capture, state, presented) {
        let label = format!("{}:{}", role, md::names::attachment_name(attachment));
        report.render_targets.push(AttachmentReport {
            label,
            resource: Some(resource),
        });
    }
    if let Some((attachment, resource)) = depth_attachment(state) {
        report.depth = Some(AttachmentReport {
            label: md::names::attachment_name(attachment),
            resource: Some(resource),
        });
    }
    report.topology = match command {
        md::Command::DrawArrays { mode, .. }
        | md::Command::DrawElements { mode, .. }
        | md::Command::DrawArraysIndirect { mode, .. }
        | md::Command::DrawElementsIndirect { mode, .. } => Some(*mode),
        _ => None,
    };
    if let Some(vao) = state.vaos.get(&state.current_vao) {
        let mut seen = BTreeSet::new();
        for (&index, attrib) in &vao.attribs {
            if !attrib.enabled {
                continue;
            }
            let (binding, resource, offset, stride) = if attrib.bound_storage {
                let Some(bound) = vao.bindings.get(&attrib.binding) else {
                    continue;
                };
                (
                    attrib.binding,
                    bound.buffer,
                    bound.offset,
                    u64::from(bound.stride),
                )
            } else {
                (
                    index,
                    attrib.buffer,
                    attrib.offset,
                    attrib.stride.max(0) as u64,
                )
            };
            if resource.is_none() || !seen.insert((binding, resource.raw())) {
                continue;
            }
            report.vertex_buffers.push(VertexStream {
                binding,
                resource,
                offset,
                size: None,
                stride,
            });
        }
        if !vao.element_buffer.is_none() {
            let indexed_kind = match command {
                md::Command::DrawElements { kind, .. }
                | md::Command::DrawElementsIndirect { kind, .. } => Some(*kind),
                _ => None,
            };
            let offset = match command {
                md::Command::DrawElements {
                    indices: md::DrawIndices::Buffer { offset },
                    ..
                } => *offset,
                _ => 0,
            };
            if let Some(format) = indexed_kind {
                report.index_buffer = Some(IndexStream {
                    resource: vao.element_buffer,
                    offset,
                    format,
                });
            }
        }
    }
    report.viewports = 1;
    report.scissors = 1;
    report.stencil_ref = state.stencil_front.reference.max(0) as u32;
    report.blend_factor = Some(state.blend_color);
    report.viewport_rects.push(ViewportStateReport {
        x: f64::from(state.viewport[0]),
        y: f64::from(state.viewport[1]),
        width: f64::from(state.viewport[2]),
        height: f64::from(state.viewport[3]),
        min_depth: state.depth_range[0],
        max_depth: state.depth_range[1],
    });
    report.scissor_rects.push(ScissorStateReport {
        left: state.scissor[0],
        top: state.scissor[1],
        right: state.scissor[0] + state.scissor[2],
        bottom: state.scissor[1] + state.scissor[3],
    });
    report.rasterizer = Some(RasterizerStateReport {
        fill: md::names::polygon_mode_name(state.polygon_mode_front)
            .unwrap_or("?")
            .to_owned(),
        cull: if state.enabled(md::gl::CULL_FACE) {
            md::names::cull_face_name(state.cull_face)
                .unwrap_or("?")
                .to_owned()
        } else {
            "none".to_owned()
        },
        front_ccw: state.front_face == md::gl::CCW,
        depth_bias: f64::from(state.polygon_offset_units),
        depth_bias_clamp: None,
        slope_scaled_depth_bias: Some(f64::from(state.polygon_offset_factor)),
        depth_clip: Some(!state.enabled(md::gl::DEPTH_CLAMP)),
        scissor: Some(state.enabled(md::gl::SCISSOR_TEST)),
        multisample: Some(state.enabled(md::gl::MULTISAMPLE)),
        antialiased_line: Some(state.enabled(md::gl::LINE_SMOOTH)),
        forced_samples: 0,
        conservative: 0,
    });
    let write_mask = (u64::from(state.color_mask[0]))
        | (u64::from(state.color_mask[1]) << 1)
        | (u64::from(state.color_mask[2]) << 2)
        | (u64::from(state.color_mask[3]) << 3);
    let global_blend = GlBlendTarget {
        source_rgb: state.blend_source_rgb,
        destination_rgb: state.blend_destination_rgb,
        source_alpha: state.blend_source_alpha,
        destination_alpha: state.blend_destination_alpha,
        equation_rgb: state.blend_equation_rgb,
        equation_alpha: state.blend_equation_alpha,
    };
    let mut blend_indices: BTreeSet<u32> = state.blend_targets.keys().copied().collect();
    if blend_indices.is_empty() {
        blend_indices.insert(0);
    }
    report.blend = Some(BlendStateReport {
        alpha_to_coverage: state.enabled(md::gl::SAMPLE_ALPHA_TO_COVERAGE),
        independent: (!state.blend_targets.is_empty()).then_some(true),
        sample_mask: Some(state.sample_mask),
        targets: blend_indices
            .into_iter()
            .map(|index| {
                let target = state
                    .blend_targets
                    .get(&index)
                    .copied()
                    .unwrap_or(global_blend);
                BlendTargetReport {
                    index,
                    enabled: state.enabled(md::gl::BLEND),
                    logic_op_enabled: state.enabled(md::gl::COLOR_LOGIC_OP),
                    src_color: blend_factor(target.source_rgb),
                    dst_color: blend_factor(target.destination_rgb),
                    color_op: md::names::blend_equation_name(target.equation_rgb)
                        .unwrap_or("?")
                        .to_owned(),
                    src_alpha: blend_factor(target.source_alpha),
                    dst_alpha: blend_factor(target.destination_alpha),
                    alpha_op: md::names::blend_equation_name(target.equation_alpha)
                        .unwrap_or("?")
                        .to_owned(),
                    write_mask,
                    logic_op: md::names::logic_op_name(state.logic_op)
                        .unwrap_or("?")
                        .to_owned(),
                }
            })
            .collect(),
    });
    report.depth_stencil = Some(DepthStencilStateReport {
        depth_test: state.enabled(md::gl::DEPTH_TEST),
        depth_write: state.depth_mask,
        depth_compare: md::names::compare_name(state.depth_func)
            .unwrap_or("?")
            .to_owned(),
        depth_bounds_test: None,
        stencil_test: state.enabled(md::gl::STENCIL_TEST),
        stencil_read_mask: state.stencil_front.mask as u8,
        stencil_write_mask: state.stencil_front.write_mask as u8,
        front: stencil_report(&state.stencil_front),
        back: stencil_report(&state.stencil_back),
    });
    if let Some(info) = capture.programs.get(&program) {
        for uniform in &info.uniforms {
            let type_name = md::names::uniform_type_name(uniform.kind);
            if md::names::is_sampler_type(uniform.kind) {
                let unit = explicit_sampler_unit(state, program, uniform, 0).unwrap_or(0);
                let resource = (unit >= 0)
                    .then(|| {
                        bound_texture_for_unit(
                            state,
                            unit as u32,
                            sampler_texture_target(uniform.kind),
                        )
                    })
                    .flatten();
                report.bindings.push(crate::BindingReport {
                    stage: "all",
                    kind: "sampler",
                    set: 0,
                    binding: unit.max(0) as u32,
                    name: uniform.name.clone(),
                    resource,
                    offset: 0,
                    size: None,
                    detail: Some(format!("{type_name} count {}", uniform.size)),
                    access: None,
                });
            } else {
                report.bindings.push(crate::BindingReport {
                    stage: "all",
                    kind: "uniform",
                    set: 0,
                    binding: uniform.location.max(0) as u32,
                    name: uniform.name.clone(),
                    resource: None,
                    offset: 0,
                    size: None,
                    detail: Some(format!("{type_name} count {}", uniform.size)),
                    access: None,
                });
            }
        }
    }
    for ((target, index), bound) in &state.indexed_buffers {
        if bound.buffer.is_none() {
            continue;
        }
        let kind = match *target {
            md::gl::UNIFORM_BUFFER => "uniform-buffer",
            md::gl::SHADER_STORAGE_BUFFER => "storage-buffer",
            md::gl::TRANSFORM_FEEDBACK_BUFFER => "transform-feedback",
            _ => continue,
        };
        report.bindings.push(crate::BindingReport {
            stage: "all",
            kind,
            set: 0,
            binding: *index,
            name: String::new(),
            resource: Some(bound.buffer),
            offset: bound.offset.max(0) as u64,
            size: (bound.size > 0).then_some(bound.size as u64),
            detail: Some("bound".to_owned()),
            access: None,
        });
    }
    for (unit, binding) in &state.bound_images {
        if binding.texture.is_none() {
            continue;
        }
        report.bindings.push(crate::BindingReport {
            stage: "all",
            kind: "image",
            set: 0,
            binding: *unit,
            name: String::new(),
            resource: Some(binding.texture),
            offset: 0,
            size: None,
            detail: Some(format!("level {}", binding.level)),
            access: None,
        });
    }
    let mut access_state = state.clone();
    let accesses = command_accesses(capture, &mut access_state, command, presented);
    let unique: BTreeSet<u32> = accesses
        .iter()
        .map(|access| access.resource.raw())
        .collect();
    report.resources = unique.into_iter().map(ObjectId::from_raw).collect();
    Ok(report)
}

fn blend_factor(factor: u32) -> String {
    md::names::blend_factor_name(factor)
        .unwrap_or("?")
        .to_owned()
}

fn stencil_report(face: &StencilFace) -> StencilFaceReport {
    StencilFaceReport {
        fail: md::names::stencil_op_name(face.fail)
            .unwrap_or("?")
            .to_owned(),
        pass: md::names::stencil_op_name(face.pass)
            .unwrap_or("?")
            .to_owned(),
        zfail: md::names::stencil_op_name(face.depth_fail)
            .unwrap_or("?")
            .to_owned(),
        compare: md::names::compare_name(face.function)
            .unwrap_or("?")
            .to_owned(),
    }
}

pub fn draw_text(capture: &Capture, frame: u32, event: u32) -> Result<String, Error> {
    let report = draw_report(capture, frame, event)?;
    Ok(crate::adapter::query_report::draw_text(&report))
}

pub fn pipelines(capture: &Capture) -> Vec<PipelineInfo> {
    let mut pipelines = Vec::new();
    for (id, program) in &capture.programs {
        let mut fields = vec![
            ("kind".to_owned(), "program".to_owned()),
            (
                "shaders".to_owned(),
                program
                    .shaders
                    .iter()
                    .map(|shader| shader.raw().to_string())
                    .collect::<Vec<_>>()
                    .join(","),
            ),
            ("uniforms".to_owned(), program.uniforms.len().to_string()),
            (
                "attributes".to_owned(),
                program.attributes.len().to_string(),
            ),
        ];
        if !program.transform_feedback_varyings.is_empty() {
            fields.push((
                "transformFeedback".to_owned(),
                program.transform_feedback_varyings.join(","),
            ));
        }
        pipelines.push(PipelineInfo {
            id: *id,
            kind: "program".to_owned(),
            fields,
        });
    }
    for (id, shader) in &capture.shaders {
        pipelines.push(PipelineInfo {
            id: *id,
            kind: "shader".to_owned(),
            fields: vec![
                ("stage".to_owned(), shader.stage.name().to_owned()),
                ("bytes".to_owned(), shader.source.len().to_string()),
            ],
        });
    }
    pipelines
}

pub fn pipelines_text(capture: &Capture, limit: Option<usize>) -> String {
    crate::adapter::query_report::pipelines_text(&pipelines(capture), limit)
}

pub fn submissions(capture: &Capture, frame: u32) -> Vec<SubmissionInfo> {
    let Some(entry) = capture.frames.get(&frame) else {
        return Vec::new();
    };
    let mut rows = vec![SubmissionInfo {
        family: None,
        sequence: 1,
        kind: "execute".to_owned(),
        queue: "q0".to_owned(),
        detail: format!("commands {}", entry.commands.len()),
    }];
    if let Some(present) = entry.present {
        rows.push(SubmissionInfo {
            family: None,
            sequence: 2,
            kind: "present".to_owned(),
            queue: "-".to_owned(),
            detail: format!(
                "swapchain 0 image {} size {}x{}",
                present.image.raw(),
                present.width,
                present.height
            ),
        });
    }
    rows
}

pub fn submissions_text(capture: &Capture, frame: u32, limit: Option<usize>) -> String {
    crate::adapter::query_report::submissions_text(&submissions(capture, frame), limit)
}

pub fn timing(capture: &Capture, frame: u32) -> Option<TimingInfo> {
    let entry = capture.frames.get(&frame)?;
    if entry.query_results.is_empty() {
        return None;
    }
    let mut samples = Vec::new();
    let mut queries = Vec::new();
    for result in &entry.query_results {
        queries.push(QueryValues {
            heap: result.query,
            query_type: result.target,
            counters: 1,
            values: vec![result.value],
        });
        if result.target == md::gl::TIMESTAMP {
            samples.push(TimestampSample {
                event: 1,
                heap: result.query,
                query: 0,
                ticks: result.value,
                nanoseconds: result.value as f64,
            });
        }
    }
    Some(TimingInfo {
        timestamp_frequency: 1_000_000_000,
        samples,
        queries,
        ..TimingInfo::default()
    })
}

pub fn timing_text(capture: &Capture, frame: u32) -> String {
    crate::adapter::query_report::timing_text(timing(capture, frame).as_ref())
}

pub fn shaders_view(capture: &Capture) -> ShadersView {
    let shaders = capture
        .shaders
        .iter()
        .map(|(id, shader)| {
            let source = String::from_utf8_lossy(&shader.source).into_owned();
            crate::view::ShaderView {
                id: Some(id.raw()),
                owner: format!("shader:{}", id.raw()),
                stage: Some(shader.stage.name().to_owned()),
                bytes: shader.source.len() as u64,
                detail: Some("glsl".to_owned()),
                words: None,
                label: None,
                entries: Vec::new(),
                bindings: Vec::new(),
                heap_bindings: Vec::new(),
                push_constant_bytes: None,
                used_by: Vec::new(),
                functions: Vec::new(),
                exports: Vec::new(),
                stream_output: None,
                class_linkage: None,
                issue: None,
                language: Some("glsl".to_owned()),
                source: Some(source),
                line_table: Vec::new(),
            }
        })
        .collect();
    ShadersView { shaders }
}

pub fn profile_view(
    capture: &Capture,
    frame: u32,
    profile: &godray_model::replay::Profile,
) -> crate::view::ProfileView {
    crate::adapter::query_report::replay_profile_view(
        profile.frame,
        profile.phases.iter().map(|phase| (phase.name, phase.nanos)),
        profile.total_nanos,
        profile.commands,
        profile.resources,
        profile.submissions,
        profile
            .validation
            .as_ref()
            .map(|report| (report.errors, report.messages.as_slice())),
        profile.samples.as_deref(),
        &profile.diagnostics,
        Vec::new(),
        |samples| profile_gpu(capture, frame, samples),
    )
}

pub fn profile_text(
    capture: &Capture,
    frame: u32,
    profile: &godray_model::replay::Profile,
) -> String {
    crate::adapter::query_report::replay_profile_text_from(
        profile.frame,
        profile.phases.iter().map(|phase| (phase.name, phase.nanos)),
        profile.total_nanos,
        profile.commands,
        profile.resources,
        profile.submissions,
        profile
            .validation
            .as_ref()
            .map(|report| (report.errors, report.messages.as_slice())),
        profile.samples.as_deref(),
        &profile.diagnostics,
        |samples| profile_gpu(capture, frame, samples),
    )
}

fn profile_gpu(
    capture: &Capture,
    frame: u32,
    samples: &[godray_model::profile::ProfileSample],
) -> godray_model::profile::GpuProfile {
    use godray_model::profile::ProfileKind;
    let samples: BTreeMap<u32, &godray_model::profile::ProfileSample> = samples
        .iter()
        .map(|sample| (sample.event, sample))
        .collect();
    let mut spans = Vec::new();
    if let Some(entry) = capture.frames.get(&frame) {
        for (index, command) in entry.commands.iter().enumerate() {
            let event = index as u32 + 1;
            let kind = match event_kind(command) {
                EventKind::Draw | EventKind::ExecuteIndirect => ProfileKind::Draw,
                EventKind::Dispatch => ProfileKind::Dispatch,
                EventKind::Clear => ProfileKind::Clear,
                EventKind::Copy | EventKind::CopyTexture | EventKind::Resolve => ProfileKind::Copy,
                _ => continue,
            };
            let sample = samples.get(&event).copied();
            spans.push(godray_model::profile::ProfileSpan {
                event,
                kind,
                depth: 0,
                pass: None,
                label: command_description(command),
                nanos: sample.and_then(|sample| sample.nanos),
                counters: sample
                    .map(|sample| sample.counters.clone())
                    .unwrap_or_default(),
            });
        }
    }
    godray_model::profile::GpuProfile::new(spans)
}

pub fn canonical_texture_size(desc: &md::ResourceDesc) -> Option<u64> {
    canonical_size(desc).ok()
}

pub fn pixel_format_of(desc: &md::ResourceDesc) -> Option<PixelFormat> {
    desc.pixel_format()
}
