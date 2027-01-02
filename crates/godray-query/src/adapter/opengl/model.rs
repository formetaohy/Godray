use godray_model::opengl as md;
use godray_opengl::Capture;

use crate::adapter::format::{quote, reference, short};
use crate::frame::{DrawParameters, EventKind};

pub fn visit_expanded<'a>(
    _capture: &'a Capture,
    command: &'a md::Command,
    depth: u32,
    sink: &mut impl FnMut(u32, &'a md::Command),
) {
    sink(depth, command);
}

pub fn is_draw_command(command: &md::Command) -> bool {
    matches!(
        command,
        md::Command::DrawArrays { .. }
            | md::Command::DrawElements { .. }
            | md::Command::DrawArraysIndirect { .. }
            | md::Command::DrawElementsIndirect { .. }
            | md::Command::DispatchCompute { .. }
            | md::Command::DispatchComputeIndirect { .. }
    )
}

pub fn is_graphics_draw_command(command: &md::Command) -> bool {
    matches!(
        command,
        md::Command::DrawArrays { .. }
            | md::Command::DrawElements { .. }
            | md::Command::DrawArraysIndirect { .. }
            | md::Command::DrawElementsIndirect { .. }
    )
}

pub fn is_indexed_draw_command(command: &md::Command) -> bool {
    matches!(
        command,
        md::Command::DrawElements { .. } | md::Command::DrawElementsIndirect { .. }
    )
}

pub fn is_dispatch_command(command: &md::Command) -> bool {
    matches!(
        command,
        md::Command::DispatchCompute { .. } | md::Command::DispatchComputeIndirect { .. }
    )
}

pub(crate) fn event_kind(command: &md::Command) -> EventKind {
    match command {
        md::Command::DrawArrays { .. } | md::Command::DrawElements { .. } => EventKind::Draw,
        md::Command::DrawArraysIndirect { .. } | md::Command::DrawElementsIndirect { .. } => {
            EventKind::ExecuteIndirect
        }
        md::Command::DispatchCompute { .. } | md::Command::DispatchComputeIndirect { .. } => {
            EventKind::Dispatch
        }
        md::Command::Clear { .. } | md::Command::ClearFramebuffer { .. } => EventKind::Clear,
        md::Command::CopyBufferSubData { .. } => EventKind::Copy,
        md::Command::CopyImageSubData { .. } | md::Command::CopyTexSubImage { .. } => {
            EventKind::CopyTexture
        }
        md::Command::BlitFramebuffer { .. } => EventKind::CopyTexture,
        md::Command::GenerateMipmap { .. } => EventKind::Resolve,
        md::Command::MemoryBarrier { .. }
        | md::Command::TextureBarrier
        | md::Command::FenceSync { .. }
        | md::Command::Finish => EventKind::Barrier,
        md::Command::BeginQuery { .. }
        | md::Command::EndQuery { .. }
        | md::Command::QueryCounter { .. } => EventKind::Query,
        md::Command::DebugMarker { .. } => EventKind::Marker,
        md::Command::BeginTransformFeedback { .. } | md::Command::EndTransformFeedback => {
            EventKind::StreamOutput
        }
        _ => EventKind::Other,
    }
}

pub fn direct_draw_parameters(command: &md::Command) -> Option<DrawParameters> {
    match command {
        md::Command::DrawArrays {
            first,
            count,
            instance_count,
            base_instance,
            ..
        } => Some(DrawParameters::direct(
            *count,
            0,
            *instance_count,
            *first as u32,
            0,
            0,
            *base_instance,
        )),
        md::Command::DrawElements {
            count,
            instance_count,
            base_vertex,
            base_instance,
            ..
        } => Some(DrawParameters::direct(
            0,
            *count,
            *instance_count,
            0,
            0,
            *base_vertex,
            *base_instance,
        )),
        md::Command::DrawArraysIndirect { count, .. } => {
            (*count > 0).then(|| DrawParameters::direct(0, 0, 0, 0, 0, 0, 0))
        }
        md::Command::DrawElementsIndirect { count, .. } => {
            (*count > 0).then(|| DrawParameters::direct(0, 0, 0, 0, 0, 0, 0))
        }
        _ => None,
    }
}

fn f32_text(value: f32) -> String {
    short(f64::from(value))
}

fn uniform_kind_name(kind: md::UniformKind) -> &'static str {
    match kind {
        md::UniformKind::Float => "float",
        md::UniformKind::Float2 => "vec2",
        md::UniformKind::Float3 => "vec3",
        md::UniformKind::Float4 => "vec4",
        md::UniformKind::Int => "int",
        md::UniformKind::Int2 => "ivec2",
        md::UniformKind::Int3 => "ivec3",
        md::UniformKind::Int4 => "ivec4",
        md::UniformKind::Uint => "uint",
        md::UniformKind::Uint2 => "uvec2",
        md::UniformKind::Uint3 => "uvec3",
        md::UniformKind::Uint4 => "uvec4",
        md::UniformKind::Matrix2 => "mat2",
        md::UniformKind::Matrix3 => "mat3",
        md::UniformKind::Matrix4 => "mat4",
        md::UniformKind::Matrix2x3 => "mat2x3",
        md::UniformKind::Matrix2x4 => "mat2x4",
        md::UniformKind::Matrix3x2 => "mat3x2",
        md::UniformKind::Matrix3x4 => "mat3x4",
        md::UniformKind::Matrix4x2 => "mat4x2",
        md::UniformKind::Matrix4x3 => "mat4x3",
    }
}

pub fn command_description(command: &md::Command) -> String {
    match command {
        md::Command::BindTexture {
            unit,
            target,
            texture,
        } => format!(
            "bind-texture unit {unit} target {target:#x} texture {}",
            reference(*texture)
        ),
        md::Command::BindSampler { unit, sampler } => {
            format!("bind-sampler unit {unit} sampler {}", reference(*sampler))
        }
        md::Command::BindBuffer { target, buffer } => format!(
            "bind-buffer target {} buffer {}",
            md::names::buffer_target_name(*target)
                .map_or_else(|| format!("{target:#x}"), |name| name.to_owned()),
            reference(*buffer)
        ),
        md::Command::BindBufferBase {
            target,
            index,
            buffer,
        } => format!(
            "bind-buffer-base target {} index {index} buffer {}",
            md::names::buffer_target_name(*target)
                .map_or_else(|| format!("{target:#x}"), |name| name.to_owned()),
            reference(*buffer)
        ),
        md::Command::BindBufferRange {
            target,
            index,
            buffer,
            offset,
            size,
        } => format!(
            "bind-buffer-range target {} index {index} buffer {} offset {offset} size {size}",
            md::names::buffer_target_name(*target)
                .map_or_else(|| format!("{target:#x}"), |name| name.to_owned()),
            reference(*buffer)
        ),
        md::Command::BindVertexArray { array } => {
            format!("bind-vertex-array {}", reference(*array))
        }
        md::Command::BindFramebuffer {
            target,
            framebuffer,
        } => format!(
            "bind-framebuffer target {} framebuffer {}",
            md::names::framebuffer_target_name(*target),
            reference(*framebuffer)
        ),
        md::Command::UseProgram { program } => format!("use-program {}", reference(*program)),
        md::Command::BindImageTexture {
            unit,
            texture,
            level,
            layered,
            layer,
            access,
            format,
        } => format!(
            "bind-image-texture unit {unit} texture {} level {level} layered {} layer {layer} access {access:#x} format {format:#x}",
            reference(*texture),
            u8::from(*layered)
        ),
        md::Command::Viewport {
            x,
            y,
            width,
            height,
        } => format!(
            "viewport {} {} {} {}",
            f32_text(*x),
            f32_text(*y),
            f32_text(*width),
            f32_text(*height)
        ),
        md::Command::DepthRange { near, far } => {
            format!("depth-range {} {}", short(*near), short(*far))
        }
        md::Command::Scissor {
            x,
            y,
            width,
            height,
        } => format!("scissor {x} {y} {width} {height}"),
        md::Command::Enable { cap } | md::Command::Disable { cap } => format!(
            "{} {}",
            if matches!(command, md::Command::Enable { .. }) {
                "enable"
            } else {
                "disable"
            },
            md::names::cap_name(*cap).map_or_else(|| format!("{cap:#x}"), |name| name.to_owned())
        ),
        md::Command::DepthFunc { function } => format!(
            "depth-func {}",
            md::names::compare_name(*function)
                .map_or_else(|| format!("{function:#x}"), |name| name.to_owned())
        ),
        md::Command::DepthMask { write } => format!("depth-mask {}", u8::from(*write)),
        md::Command::ClearColor { rgba } => format!(
            "clear-color {} {} {} {}",
            f32_text(rgba[0]),
            f32_text(rgba[1]),
            f32_text(rgba[2]),
            f32_text(rgba[3])
        ),
        md::Command::ClearDepth { depth } => format!("clear-depth {}", short(*depth)),
        md::Command::ClearStencil { stencil } => format!("clear-stencil {stencil}"),
        md::Command::BlendFuncSeparate {
            source_rgb,
            destination_rgb,
            source_alpha,
            destination_alpha,
        } => format!(
            "blend-func-separate rgb {} {} alpha {} {}",
            blend_factor(*source_rgb),
            blend_factor(*destination_rgb),
            blend_factor(*source_alpha),
            blend_factor(*destination_alpha)
        ),
        md::Command::BlendEquationSeparate { rgb, alpha } => format!(
            "blend-equation-separate rgb {} alpha {}",
            md::names::blend_equation_name(*rgb)
                .map_or_else(|| format!("{rgb:#x}"), |name| name.to_owned()),
            md::names::blend_equation_name(*alpha)
                .map_or_else(|| format!("{alpha:#x}"), |name| name.to_owned())
        ),
        md::Command::BlendFuncSeparateIndexed {
            buffer,
            source_rgb,
            destination_rgb,
            source_alpha,
            destination_alpha,
        } => format!(
            "blend-func-separate-indexed buffer {buffer} rgb {} {} alpha {} {}",
            blend_factor(*source_rgb),
            blend_factor(*destination_rgb),
            blend_factor(*source_alpha),
            blend_factor(*destination_alpha)
        ),
        md::Command::BlendEquationSeparateIndexed { buffer, rgb, alpha } => format!(
            "blend-equation-separate-indexed buffer {buffer} rgb {} alpha {}",
            md::names::blend_equation_name(*rgb)
                .map_or_else(|| format!("{rgb:#x}"), |name| name.to_owned()),
            md::names::blend_equation_name(*alpha)
                .map_or_else(|| format!("{alpha:#x}"), |name| name.to_owned())
        ),
        md::Command::BlendColor { rgba } => format!(
            "blend-color {} {} {} {}",
            f32_text(rgba[0]),
            f32_text(rgba[1]),
            f32_text(rgba[2]),
            f32_text(rgba[3])
        ),
        md::Command::ColorMask {
            red,
            green,
            blue,
            alpha,
        } => format!(
            "color-mask {}{}{}{}",
            u8::from(*red),
            u8::from(*green),
            u8::from(*blue),
            u8::from(*alpha)
        ),
        md::Command::CullFace { mode } => format!(
            "cull-face {}",
            md::names::cull_face_name(*mode)
                .map_or_else(|| format!("{mode:#x}"), |name| name.to_owned())
        ),
        md::Command::FrontFace { mode } => format!(
            "front-face {}",
            if *mode == md::gl::CCW { "ccw" } else { "cw" }
        ),
        md::Command::PolygonMode { face, mode } => format!(
            "polygon-mode face {face:#x} mode {}",
            md::names::polygon_mode_name(*mode)
                .map_or_else(|| format!("{mode:#x}"), |name| name.to_owned())
        ),
        md::Command::PolygonOffset { factor, units } => {
            format!("polygon-offset {} {}", f32_text(*factor), f32_text(*units))
        }
        md::Command::LineWidth { width } => format!("line-width {}", f32_text(*width)),
        md::Command::StencilFuncSeparate {
            face,
            function,
            reference,
            mask,
        } => format!(
            "stencil-func-separate face {face:#x} func {} ref {reference} mask {mask:#x}",
            md::names::compare_name(*function)
                .map_or_else(|| format!("{function:#x}"), |name| name.to_owned())
        ),
        md::Command::StencilOpSeparate {
            face,
            fail,
            depth_fail,
            pass,
        } => format!(
            "stencil-op-separate face {face:#x} fail {} zfail {} pass {}",
            stencil_op(*fail),
            stencil_op(*depth_fail),
            stencil_op(*pass)
        ),
        md::Command::StencilMaskSeparate { face, mask } => {
            format!("stencil-mask-separate face {face:#x} mask {mask:#x}")
        }
        md::Command::LogicOp { op } => format!(
            "logic-op {}",
            md::names::logic_op_name(*op)
                .map_or_else(|| format!("{op:#x}"), |name| name.to_owned())
        ),
        md::Command::ClipControl { origin, depth } => {
            format!("clip-control origin {origin:#x} depth {depth:#x}")
        }
        md::Command::ProvokingVertex { mode } => format!("provoking-vertex {mode:#x}"),
        md::Command::SampleMask { mask } => format!("sample-mask {mask:#x}"),
        md::Command::SampleCoverage { value, invert } => {
            format!(
                "sample-coverage {} invert {}",
                f32_text(*value),
                u8::from(*invert)
            )
        }
        md::Command::PrimitiveRestartIndex { index } => {
            format!("primitive-restart-index {index:#x}")
        }
        md::Command::PixelStore { pname, param } => {
            format!("pixel-store pname {pname:#x} param {param}")
        }
        md::Command::Uniform {
            program,
            location,
            kind,
            count,
            data,
        } => format!(
            "uniform program {} location {location} kind {} count {count} bytes {}",
            reference(*program),
            uniform_kind_name(*kind),
            data.len()
        ),
        md::Command::ShaderSource { shader, source } => {
            format!(
                "shader-source shader {} bytes {}",
                reference(*shader),
                source.len()
            )
        }
        md::Command::AttachShader { program, shader } => format!(
            "attach-shader program {} shader {}",
            reference(*program),
            reference(*shader)
        ),
        md::Command::LinkProgram { program } => format!("link-program {}", reference(*program)),
        md::Command::VertexAttribPointer {
            index,
            size,
            kind,
            normalized,
            stride,
            offset,
            buffer,
        } => format!(
            "vertex-attrib-pointer index {index} size {size} kind {} normalized {} stride {stride} offset {offset} buffer {}",
            md::names::vertex_type_name(*kind),
            u8::from(*normalized),
            reference(*buffer)
        ),
        md::Command::VertexAttribIPointer {
            index,
            size,
            kind,
            stride,
            offset,
            buffer,
        } => format!(
            "vertex-attrib-ipointer index {index} size {size} kind {} stride {stride} offset {offset} buffer {}",
            md::names::vertex_type_name(*kind),
            reference(*buffer)
        ),
        md::Command::EnableVertexAttribArray { index } => {
            format!("enable-vertex-attrib-array {index}")
        }
        md::Command::DisableVertexAttribArray { index } => {
            format!("disable-vertex-attrib-array {index}")
        }
        md::Command::VertexAttribDivisor { index, divisor } => {
            format!("vertex-attrib-divisor {index} {divisor}")
        }
        md::Command::VertexAttribFloat { index, values } => format!(
            "vertex-attrib-float index {index} values {} {} {} {}",
            f32_text(values[0]),
            f32_text(values[1]),
            f32_text(values[2]),
            f32_text(values[3])
        ),
        md::Command::VertexAttribInt { index, values } => format!(
            "vertex-attrib-int index {index} values {} {} {} {}",
            values[0], values[1], values[2], values[3]
        ),
        md::Command::VertexAttribUint { index, values } => format!(
            "vertex-attrib-uint index {index} values {} {} {} {}",
            values[0], values[1], values[2], values[3]
        ),
        md::Command::VertexAttribFormat {
            attribute,
            size,
            kind,
            normalized,
            offset,
            binding,
        } => format!(
            "vertex-attrib-format attribute {attribute} size {size} kind {} normalized {} offset {offset} binding {binding}",
            md::names::vertex_type_name(*kind),
            u8::from(*normalized)
        ),
        md::Command::VertexAttribIFormat {
            attribute,
            size,
            kind,
            offset,
            binding,
        } => format!(
            "vertex-attrib-iformat attribute {attribute} size {size} kind {} offset {offset} binding {binding}",
            md::names::vertex_type_name(*kind)
        ),
        md::Command::VertexAttribBinding { attribute, binding } => {
            format!("vertex-attrib-binding {attribute} {binding}")
        }
        md::Command::BindVertexBuffer {
            binding,
            buffer,
            offset,
            stride,
        } => format!(
            "bind-vertex-buffer binding {binding} buffer {} offset {offset} stride {stride}",
            reference(*buffer)
        ),
        md::Command::VertexBindingDivisor { binding, divisor } => {
            format!("vertex-binding-divisor {binding} {divisor}")
        }
        md::Command::TexStorage {
            texture,
            target,
            levels,
            internal_format,
            width,
            height,
            depth,
        } => format!(
            "tex-storage texture {} target {target:#x} levels {levels} internal {internal_format:#x} size {width}x{height}x{depth}",
            reference(*texture)
        ),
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
        } => format!(
            "tex-image texture {} target {target:#x} level {level} internal {internal_format:#x} size {width}x{height}x{depth} format {format:#x} kind {kind:#x} source {}",
            reference(*texture),
            tex_source(data)
        ),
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
        } => format!(
            "tex-sub-image texture {} target {target:#x} level {level} offset {x},{y},{z} size {width}x{height}x{depth} format {format:#x} kind {kind:#x} source {}",
            reference(*texture),
            tex_source(data)
        ),
        md::Command::CompressedTexImage {
            texture,
            target,
            level,
            internal_format,
            width,
            height,
            depth,
            data,
            ..
        } => format!(
            "compressed-tex-image texture {} target {target:#x} level {level} internal {internal_format:#x} size {width}x{height}x{depth} source {}",
            reference(*texture),
            tex_source(data)
        ),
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
        } => format!(
            "compressed-tex-sub-image texture {} target {target:#x} level {level} offset {x},{y},{z} size {width}x{height}x{depth} format {format:#x} source {}",
            reference(*texture),
            tex_source(data)
        ),
        md::Command::GenerateMipmap { texture } => {
            format!("generate-mipmap {}", reference(*texture))
        }
        md::Command::TextureParameter {
            texture,
            pname,
            param,
        } => format!(
            "texture-parameter texture {} pname {pname:#x} param {param}",
            reference(*texture)
        ),
        md::Command::TextureParameterFloat {
            texture,
            pname,
            value,
        } => format!(
            "texture-parameter-float texture {} pname {pname:#x} value {}",
            reference(*texture),
            f32_text(*value)
        ),
        md::Command::TextureParameterFloats {
            texture,
            pname,
            values,
        } => format!(
            "texture-parameter-floats texture {} pname {pname:#x} values {} {} {} {}",
            reference(*texture),
            f32_text(values[0]),
            f32_text(values[1]),
            f32_text(values[2]),
            f32_text(values[3])
        ),
        md::Command::TextureBuffer {
            texture,
            internal_format,
            buffer,
        } => format!(
            "texture-buffer texture {} internal {internal_format:#x} buffer {}",
            reference(*texture),
            reference(*buffer)
        ),
        md::Command::BufferData {
            buffer,
            size,
            usage,
            data,
        } => format!(
            "buffer-data buffer {} size {size} usage {usage:#x} source {}",
            reference(*buffer),
            if data.is_some() { "client" } else { "null" }
        ),
        md::Command::BufferSubData {
            buffer,
            offset,
            data,
        } => format!(
            "buffer-sub-data buffer {} offset {offset} bytes {}",
            reference(*buffer),
            data.len()
        ),
        md::Command::BufferStorage {
            buffer,
            size,
            flags,
            data,
        } => format!(
            "buffer-storage buffer {} size {size} flags {flags:#x} source {}",
            reference(*buffer),
            if data.is_some() { "client" } else { "null" }
        ),
        md::Command::RenderbufferStorage {
            renderbuffer,
            samples,
            internal_format,
            width,
            height,
        } => format!(
            "renderbuffer-storage {} samples {samples} internal {internal_format:#x} size {width}x{height}",
            reference(*renderbuffer)
        ),
        md::Command::FramebufferTexture {
            framebuffer,
            target,
            attachment,
            texture,
            level,
            layer,
        } => format!(
            "framebuffer-texture framebuffer {} target {} attachment {} texture {} level {level} layer {}",
            reference(*framebuffer),
            md::names::framebuffer_target_name(*target),
            md::names::attachment_name(*attachment),
            reference(*texture),
            layer.map_or_else(|| "none".to_owned(), |layer| layer.to_string())
        ),
        md::Command::FramebufferRenderbuffer {
            framebuffer,
            target,
            attachment,
            renderbuffer,
        } => format!(
            "framebuffer-renderbuffer framebuffer {} target {} attachment {} renderbuffer {}",
            reference(*framebuffer),
            md::names::framebuffer_target_name(*target),
            md::names::attachment_name(*attachment),
            reference(*renderbuffer)
        ),
        md::Command::DrawBuffers {
            framebuffer,
            buffers,
        } => format!(
            "draw-buffers framebuffer {} buffers {}",
            reference(*framebuffer),
            buffers
                .iter()
                .map(|buffer| md::names::attachment_name(*buffer))
                .collect::<Vec<_>>()
                .join(",")
        ),
        md::Command::ReadBuffer {
            framebuffer,
            buffer,
        } => format!(
            "read-buffer framebuffer {} buffer {}",
            reference(*framebuffer),
            md::names::attachment_name(*buffer)
        ),
        md::Command::FramebufferParameter {
            framebuffer,
            pname,
            param,
        } => format!(
            "framebuffer-parameter framebuffer {} pname {pname:#x} param {param}",
            reference(*framebuffer)
        ),
        md::Command::BlitFramebuffer {
            read_framebuffer,
            draw_framebuffer,
            source,
            destination,
            mask,
            filter,
        } => format!(
            "blit-framebuffer read {} draw {} source {}..{}x{}..{} destination {}..{}x{}..{} mask {mask:#x} filter {filter:#x}",
            reference(*read_framebuffer),
            reference(*draw_framebuffer),
            source[0],
            source[2],
            source[1],
            source[3],
            destination[0],
            destination[2],
            destination[1],
            destination[3]
        ),
        md::Command::Clear { mask } => format!("clear mask {mask:#x}"),
        md::Command::ClearFramebuffer {
            framebuffer,
            buffer,
            drawbuffer,
            values,
        } => format!(
            "clear-framebuffer framebuffer {} buffer {} drawbuffer {drawbuffer} {}",
            reference(*framebuffer),
            md::names::attachment_name(*buffer),
            clear_values(values)
        ),
        md::Command::DrawArrays {
            mode,
            first,
            count,
            instance_count,
            base_instance,
            ..
        } => format!(
            "draw-arrays mode {} first {first} count {count} instances {instance_count} base-instance {base_instance}",
            primitive(*mode)
        ),
        md::Command::DrawElements {
            mode,
            count,
            kind,
            indices,
            instance_count,
            base_vertex,
            base_instance,
            ..
        } => format!(
            "draw-elements mode {} count {count} kind {kind:#x} indices {} instances {instance_count} base-vertex {base_vertex} base-instance {base_instance}",
            primitive(*mode),
            draw_indices(indices)
        ),
        md::Command::DrawArraysIndirect {
            mode,
            buffer,
            offset,
            count,
        } => format!(
            "draw-arrays-indirect mode {} buffer {} offset {offset} count {count}",
            primitive(*mode),
            reference(*buffer)
        ),
        md::Command::DrawElementsIndirect {
            mode,
            kind,
            buffer,
            offset,
            count,
        } => format!(
            "draw-elements-indirect mode {} kind {kind:#x} buffer {} offset {offset} count {count}",
            primitive(*mode),
            reference(*buffer)
        ),
        md::Command::DispatchCompute { x, y, z } => format!("dispatch-compute {x}x{y}x{z}"),
        md::Command::DispatchComputeIndirect { buffer, offset } => format!(
            "dispatch-compute-indirect buffer {} offset {offset}",
            reference(*buffer)
        ),
        md::Command::CopyBufferSubData {
            read_buffer,
            write_buffer,
            read_offset,
            write_offset,
            size,
        } => format!(
            "copy-buffer-sub-data read {} offset {read_offset} write {} offset {write_offset} size {size}",
            reference(*read_buffer),
            reference(*write_buffer)
        ),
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
        } => format!(
            "copy-image-sub-data source {} target {source_target:#x} level {source_level} offset {source_x},{source_y},{source_z} destination {} target {destination_target:#x} level {destination_level} offset {destination_x},{destination_y},{destination_z} size {width}x{height}x{depth}",
            reference(*source),
            reference(*destination)
        ),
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
        } => format!(
            "copy-tex-sub-image read {} texture {} target {target:#x} level {level} offset {x},{y} size {width}x{height} source {source_x},{source_y}",
            reference(*read_framebuffer),
            reference(*texture)
        ),
        md::Command::BeginTransformFeedback { mode } => {
            format!("begin-transform-feedback {}", primitive(*mode))
        }
        md::Command::EndTransformFeedback => "end-transform-feedback".to_owned(),
        md::Command::BeginQuery { target, query } => {
            format!("begin-query target {target:#x} query {}", reference(*query))
        }
        md::Command::EndQuery { target } => format!("end-query target {target:#x}"),
        md::Command::QueryCounter { query, target } => format!(
            "query-counter query {} target {target:#x}",
            reference(*query)
        ),
        md::Command::MemoryBarrier { barriers } => format!(
            "memory-barrier {}",
            if md::names::barrier_bits_names(*barriers).is_empty() {
                format!("{barriers:#x}")
            } else {
                md::names::barrier_bits_names(*barriers).join(",")
            }
        ),
        md::Command::TextureBarrier => "texture-barrier".to_owned(),
        md::Command::Finish => "finish".to_owned(),
        md::Command::FenceSync {
            sync,
            condition,
            flags,
        } => format!(
            "fence-sync sync {} condition {condition:#x} flags {flags:#x}",
            reference(*sync)
        ),
        md::Command::SamplerParameter {
            sampler,
            pname,
            param,
        } => format!(
            "sampler-parameter sampler {} pname {pname:#x} param {param}",
            reference(*sampler)
        ),
        md::Command::SamplerParameterFloat {
            sampler,
            pname,
            value,
        } => format!(
            "sampler-parameter-float sampler {} pname {pname:#x} value {}",
            reference(*sampler),
            f32_text(*value)
        ),
        md::Command::SamplerParameterFloats {
            sampler,
            pname,
            values,
        } => format!(
            "sampler-parameter-floats sampler {} pname {pname:#x} values {} {} {} {}",
            reference(*sampler),
            f32_text(values[0]),
            f32_text(values[1]),
            f32_text(values[2]),
            f32_text(values[3])
        ),
        md::Command::UniformBlockBinding {
            program,
            index,
            binding,
        } => format!(
            "uniform-block-binding {} index {} binding {}",
            reference(*program),
            index,
            binding
        ),
        md::Command::DebugMarker { label } => format!("debug-marker {}", quote(label)),
        md::Command::PointSize { size } => format!("point-size {size}"),
    }
}

fn blend_factor(factor: u32) -> String {
    md::names::blend_factor_name(factor)
        .map_or_else(|| format!("{factor:#x}"), |name| name.to_owned())
}

fn stencil_op(op: u32) -> String {
    md::names::stencil_op_name(op).map_or_else(|| format!("{op:#x}"), |name| name.to_owned())
}

fn primitive(mode: u32) -> String {
    md::names::primitive_name(mode).map_or_else(|| format!("{mode:#x}"), |name| name.to_owned())
}

fn tex_source(source: &md::TexSource) -> String {
    match source {
        md::TexSource::Null => "null".to_owned(),
        md::TexSource::Client(data) => format!("client bytes {}", data.len()),
        md::TexSource::Buffer(offset) => format!("buffer offset {offset}"),
    }
}

fn draw_indices(indices: &md::DrawIndices) -> String {
    match indices {
        md::DrawIndices::Buffer { offset } => format!("buffer offset {offset}"),
        md::DrawIndices::Client(data) => format!("client bytes {}", data.len()),
    }
}

fn clear_values(values: &md::ClearValues) -> String {
    match values {
        md::ClearValues::Float(values) => format!(
            "float {} {} {} {}",
            f32_text(values[0]),
            f32_text(values[1]),
            f32_text(values[2]),
            f32_text(values[3])
        ),
        md::ClearValues::Int(values) => {
            format!(
                "int {} {} {} {}",
                values[0], values[1], values[2], values[3]
            )
        }
        md::ClearValues::Uint(values) => {
            format!(
                "uint {} {} {} {}",
                values[0], values[1], values[2], values[3]
            )
        }
        md::ClearValues::Depth(value) => format!("depth {}", short(f64::from(*value))),
        md::ClearValues::Stencil(value) => format!("stencil {value}"),
    }
}
