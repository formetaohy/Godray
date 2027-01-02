use godray_core::ObjectId;
use godray_core::binary::{Reader, Writer};

use crate::error::{Error, Result};

fn put_object(writer: &mut Writer, id: ObjectId) {
    writer.u32(id.raw());
}

fn get_object(reader: &mut Reader<'_>) -> Result<ObjectId> {
    Ok(ObjectId::from_raw(reader.u32()?))
}

fn put_bytes(writer: &mut Writer, bytes: &[u8]) -> Result<()> {
    writer.count(bytes.len())?;
    writer.bytes(bytes);
    Ok(())
}

fn get_bytes(reader: &mut Reader<'_>) -> Result<Vec<u8>> {
    Ok(reader.bytes()?)
}

fn put_optional_bytes(writer: &mut Writer, bytes: Option<&[u8]>) -> Result<()> {
    match bytes {
        Some(bytes) => {
            writer.bool(true);
            put_bytes(writer, bytes)?;
        }
        None => writer.bool(false),
    }
    Ok(())
}

fn get_optional_bytes(reader: &mut Reader<'_>) -> Result<Option<Vec<u8>>> {
    Ok(if reader.bool()? {
        Some(get_bytes(reader)?)
    } else {
        None
    })
}

fn put_f32s<const N: usize>(writer: &mut Writer, values: &[f32; N]) {
    for value in values {
        writer.f32(*value);
    }
}

fn get_f32s<const N: usize>(reader: &mut Reader<'_>) -> Result<[f32; N]> {
    let mut values = [0f32; N];
    for value in &mut values {
        *value = reader.f32()?;
    }
    Ok(values)
}

fn put_i32s<const N: usize>(writer: &mut Writer, values: &[i32; N]) {
    for value in values {
        writer.i32(*value);
    }
}

fn get_i32s<const N: usize>(reader: &mut Reader<'_>) -> Result<[i32; N]> {
    let mut values = [0i32; N];
    for value in &mut values {
        *value = reader.i32()?;
    }
    Ok(values)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UniformKind {
    Float,
    Float2,
    Float3,
    Float4,
    Int,
    Int2,
    Int3,
    Int4,
    Uint,
    Uint2,
    Uint3,
    Uint4,
    Matrix2,
    Matrix3,
    Matrix4,
    Matrix2x3,
    Matrix2x4,
    Matrix3x2,
    Matrix3x4,
    Matrix4x2,
    Matrix4x3,
}

impl UniformKind {
    pub const fn code(self) -> u8 {
        match self {
            Self::Float => 0,
            Self::Float2 => 1,
            Self::Float3 => 2,
            Self::Float4 => 3,
            Self::Int => 4,
            Self::Int2 => 5,
            Self::Int3 => 6,
            Self::Int4 => 7,
            Self::Uint => 8,
            Self::Uint2 => 9,
            Self::Uint3 => 10,
            Self::Uint4 => 11,
            Self::Matrix2 => 12,
            Self::Matrix3 => 13,
            Self::Matrix4 => 14,
            Self::Matrix2x3 => 15,
            Self::Matrix2x4 => 16,
            Self::Matrix3x2 => 17,
            Self::Matrix3x4 => 18,
            Self::Matrix4x2 => 19,
            Self::Matrix4x3 => 20,
        }
    }

    pub const fn from_code(code: u8) -> Option<Self> {
        match code {
            0 => Some(Self::Float),
            1 => Some(Self::Float2),
            2 => Some(Self::Float3),
            3 => Some(Self::Float4),
            4 => Some(Self::Int),
            5 => Some(Self::Int2),
            6 => Some(Self::Int3),
            7 => Some(Self::Int4),
            8 => Some(Self::Uint),
            9 => Some(Self::Uint2),
            10 => Some(Self::Uint3),
            11 => Some(Self::Uint4),
            12 => Some(Self::Matrix2),
            13 => Some(Self::Matrix3),
            14 => Some(Self::Matrix4),
            15 => Some(Self::Matrix2x3),
            16 => Some(Self::Matrix2x4),
            17 => Some(Self::Matrix3x2),
            18 => Some(Self::Matrix3x4),
            19 => Some(Self::Matrix4x2),
            20 => Some(Self::Matrix4x3),
            _ => None,
        }
    }

    pub const fn components(self) -> u32 {
        match self {
            Self::Float | Self::Int | Self::Uint => 1,
            Self::Float2 | Self::Int2 | Self::Uint2 => 2,
            Self::Float3 | Self::Int3 | Self::Uint3 => 3,
            Self::Float4 | Self::Int4 | Self::Uint4 | Self::Matrix2 => 4,
            Self::Matrix2x3 => 6,
            Self::Matrix3 => 9,
            Self::Matrix2x4 | Self::Matrix4x2 => 8,
            Self::Matrix3x4 | Self::Matrix4x3 => 12,
            Self::Matrix4 => 16,
            Self::Matrix3x2 => 6,
        }
    }

    pub const fn column_major_matrix(self) -> bool {
        matches!(
            self,
            Self::Matrix2
                | Self::Matrix3
                | Self::Matrix4
                | Self::Matrix2x3
                | Self::Matrix2x4
                | Self::Matrix3x2
                | Self::Matrix3x4
                | Self::Matrix4x2
                | Self::Matrix4x3
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ClearValues {
    Float([f32; 4]),
    Int([i32; 4]),
    Uint([u32; 4]),
    Depth(f32),
    Stencil(i32),
}

impl ClearValues {
    fn encode(self, writer: &mut Writer) {
        match self {
            Self::Float(values) => {
                writer.u8(0);
                put_f32s(writer, &values);
            }
            Self::Int(values) => {
                writer.u8(1);
                put_i32s(writer, &values);
            }
            Self::Uint(values) => {
                writer.u8(2);
                for value in values {
                    writer.u32(value);
                }
            }
            Self::Depth(value) => {
                writer.u8(3);
                writer.f32(value);
            }
            Self::Stencil(value) => {
                writer.u8(4);
                writer.i32(value);
            }
        }
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(match reader.u8()? {
            0 => Self::Float(get_f32s(reader)?),
            1 => Self::Int(get_i32s(reader)?),
            2 => Self::Uint([reader.u32()?, reader.u32()?, reader.u32()?, reader.u32()?]),
            3 => Self::Depth(reader.f32()?),
            4 => Self::Stencil(reader.i32()?),
            value => {
                return Err(Error::UnknownTag {
                    kind: "opengl clear values",
                    value: u32::from(value),
                });
            }
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TexSource {
    Null,
    Client(Vec<u8>),
    Buffer(u64),
}

impl TexSource {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        match self {
            Self::Null => writer.u8(0),
            Self::Client(bytes) => {
                writer.u8(1);
                put_bytes(writer, bytes)?;
            }
            Self::Buffer(offset) => {
                writer.u8(2);
                writer.u64(*offset);
            }
        }
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(match reader.u8()? {
            0 => Self::Null,
            1 => Self::Client(get_bytes(reader)?),
            2 => Self::Buffer(reader.u64()?),
            value => {
                return Err(Error::UnknownTag {
                    kind: "opengl texture source",
                    value: u32::from(value),
                });
            }
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DrawIndices {
    Buffer { offset: u64 },
    Client(Vec<u8>),
}

impl DrawIndices {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        match self {
            Self::Buffer { offset } => {
                writer.u8(0);
                writer.u64(*offset);
            }
            Self::Client(bytes) => {
                writer.u8(1);
                put_bytes(writer, bytes)?;
            }
        }
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(match reader.u8()? {
            0 => Self::Buffer {
                offset: reader.u64()?,
            },
            1 => Self::Client(get_bytes(reader)?),
            value => {
                return Err(Error::UnknownTag {
                    kind: "opengl draw indices",
                    value: u32::from(value),
                });
            }
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ClientArray {
    pub index: u32,
    pub size: i32,
    pub kind: u32,
    pub normalized: bool,
    pub integer: bool,
    pub stride: i32,
    pub data: Vec<u8>,
}

impl ClientArray {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u32(self.index);
        writer.i32(self.size);
        writer.u32(self.kind);
        writer.bool(self.normalized);
        writer.bool(self.integer);
        writer.i32(self.stride);
        put_bytes(writer, &self.data)
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            index: reader.u32()?,
            size: reader.i32()?,
            kind: reader.u32()?,
            normalized: reader.bool()?,
            integer: reader.bool()?,
            stride: reader.i32()?,
            data: get_bytes(reader)?,
        })
    }
}

fn put_client_arrays(writer: &mut Writer, arrays: &[ClientArray]) -> Result<()> {
    writer.count(arrays.len())?;
    for array in arrays {
        array.encode(writer)?;
    }
    Ok(())
}

fn get_client_arrays(reader: &mut Reader<'_>) -> Result<Vec<ClientArray>> {
    let count = reader.count()?;
    let mut arrays = Vec::with_capacity(count);
    for _ in 0..count {
        arrays.push(ClientArray::decode(reader)?);
    }
    Ok(arrays)
}

#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    BindTexture {
        unit: u32,
        target: u32,
        texture: ObjectId,
    },
    BindSampler {
        unit: u32,
        sampler: ObjectId,
    },
    BindBuffer {
        target: u32,
        buffer: ObjectId,
    },
    BindBufferBase {
        target: u32,
        index: u32,
        buffer: ObjectId,
    },
    BindBufferRange {
        target: u32,
        index: u32,
        buffer: ObjectId,
        offset: i64,
        size: i64,
    },
    BindVertexArray {
        array: ObjectId,
    },
    BindFramebuffer {
        target: u32,
        framebuffer: ObjectId,
    },
    UseProgram {
        program: ObjectId,
    },
    BindImageTexture {
        unit: u32,
        texture: ObjectId,
        level: i32,
        layered: bool,
        layer: i32,
        access: u32,
        format: u32,
    },
    Viewport {
        x: f32,
        y: f32,
        width: f32,
        height: f32,
    },
    DepthRange {
        near: f64,
        far: f64,
    },
    Scissor {
        x: i32,
        y: i32,
        width: i32,
        height: i32,
    },
    Enable {
        cap: u32,
    },
    Disable {
        cap: u32,
    },
    DepthFunc {
        function: u32,
    },
    DepthMask {
        write: bool,
    },
    ClearColor {
        rgba: [f32; 4],
    },
    ClearDepth {
        depth: f64,
    },
    ClearStencil {
        stencil: i32,
    },
    BlendFuncSeparate {
        source_rgb: u32,
        destination_rgb: u32,
        source_alpha: u32,
        destination_alpha: u32,
    },
    BlendEquationSeparate {
        rgb: u32,
        alpha: u32,
    },
    BlendFuncSeparateIndexed {
        buffer: u32,
        source_rgb: u32,
        destination_rgb: u32,
        source_alpha: u32,
        destination_alpha: u32,
    },
    BlendEquationSeparateIndexed {
        buffer: u32,
        rgb: u32,
        alpha: u32,
    },
    BlendColor {
        rgba: [f32; 4],
    },
    ColorMask {
        red: bool,
        green: bool,
        blue: bool,
        alpha: bool,
    },
    CullFace {
        mode: u32,
    },
    FrontFace {
        mode: u32,
    },
    PolygonMode {
        face: u32,
        mode: u32,
    },
    PolygonOffset {
        factor: f32,
        units: f32,
    },
    LineWidth {
        width: f32,
    },
    StencilFuncSeparate {
        face: u32,
        function: u32,
        reference: i32,
        mask: u32,
    },
    StencilOpSeparate {
        face: u32,
        fail: u32,
        depth_fail: u32,
        pass: u32,
    },
    StencilMaskSeparate {
        face: u32,
        mask: u32,
    },
    LogicOp {
        op: u32,
    },
    ClipControl {
        origin: u32,
        depth: u32,
    },
    ProvokingVertex {
        mode: u32,
    },
    SampleMask {
        mask: u32,
    },
    SampleCoverage {
        value: f32,
        invert: bool,
    },
    PrimitiveRestartIndex {
        index: u32,
    },
    PixelStore {
        pname: u32,
        param: i32,
    },
    Uniform {
        program: ObjectId,
        location: i32,
        kind: UniformKind,
        count: u32,
        data: Vec<u8>,
    },
    UniformBlockBinding {
        program: ObjectId,
        index: u32,
        binding: u32,
    },
    ShaderSource {
        shader: ObjectId,
        source: Vec<u8>,
    },
    AttachShader {
        program: ObjectId,
        shader: ObjectId,
    },
    LinkProgram {
        program: ObjectId,
    },
    VertexAttribPointer {
        index: u32,
        size: i32,
        kind: u32,
        normalized: bool,
        stride: i32,
        offset: u64,
        buffer: ObjectId,
    },
    VertexAttribIPointer {
        index: u32,
        size: i32,
        kind: u32,
        stride: i32,
        offset: u64,
        buffer: ObjectId,
    },
    EnableVertexAttribArray {
        index: u32,
    },
    DisableVertexAttribArray {
        index: u32,
    },
    VertexAttribDivisor {
        index: u32,
        divisor: u32,
    },
    VertexAttribFloat {
        index: u32,
        values: [f32; 4],
    },
    VertexAttribInt {
        index: u32,
        values: [i32; 4],
    },
    VertexAttribUint {
        index: u32,
        values: [u32; 4],
    },
    VertexAttribFormat {
        attribute: u32,
        size: i32,
        kind: u32,
        normalized: bool,
        offset: u32,
        binding: u32,
    },
    VertexAttribIFormat {
        attribute: u32,
        size: i32,
        kind: u32,
        offset: u32,
        binding: u32,
    },
    VertexAttribBinding {
        attribute: u32,
        binding: u32,
    },
    BindVertexBuffer {
        binding: u32,
        buffer: ObjectId,
        offset: u64,
        stride: u32,
    },
    VertexBindingDivisor {
        binding: u32,
        divisor: u32,
    },
    TexStorage {
        texture: ObjectId,
        target: u32,
        levels: u32,
        internal_format: u32,
        width: u32,
        height: u32,
        depth: u32,
    },
    TexImage {
        texture: ObjectId,
        target: u32,
        level: i32,
        internal_format: u32,
        width: u32,
        height: u32,
        depth: u32,
        border: i32,
        format: u32,
        kind: u32,
        data: TexSource,
    },
    TexSubImage {
        texture: ObjectId,
        target: u32,
        level: i32,
        x: i32,
        y: i32,
        z: i32,
        width: u32,
        height: u32,
        depth: u32,
        format: u32,
        kind: u32,
        data: TexSource,
    },
    CompressedTexImage {
        texture: ObjectId,
        target: u32,
        level: i32,
        internal_format: u32,
        width: u32,
        height: u32,
        depth: u32,
        border: i32,
        data: TexSource,
    },
    CompressedTexSubImage {
        texture: ObjectId,
        target: u32,
        level: i32,
        x: i32,
        y: i32,
        z: i32,
        width: u32,
        height: u32,
        depth: u32,
        format: u32,
        data: TexSource,
    },
    GenerateMipmap {
        texture: ObjectId,
    },
    TextureParameter {
        texture: ObjectId,
        pname: u32,
        param: i64,
    },
    TextureParameterFloat {
        texture: ObjectId,
        pname: u32,
        value: f32,
    },
    TextureParameterFloats {
        texture: ObjectId,
        pname: u32,
        values: [f32; 4],
    },
    TextureBuffer {
        texture: ObjectId,
        internal_format: u32,
        buffer: ObjectId,
    },
    BufferData {
        buffer: ObjectId,
        size: u64,
        usage: u32,
        data: Option<Vec<u8>>,
    },
    BufferSubData {
        buffer: ObjectId,
        offset: i64,
        data: Vec<u8>,
    },
    BufferStorage {
        buffer: ObjectId,
        size: u64,
        flags: u32,
        data: Option<Vec<u8>>,
    },
    RenderbufferStorage {
        renderbuffer: ObjectId,
        samples: u32,
        internal_format: u32,
        width: u32,
        height: u32,
    },
    FramebufferTexture {
        framebuffer: ObjectId,
        target: u32,
        attachment: u32,
        texture: ObjectId,
        level: i32,
        layer: Option<i32>,
    },
    FramebufferRenderbuffer {
        framebuffer: ObjectId,
        target: u32,
        attachment: u32,
        renderbuffer: ObjectId,
    },
    DrawBuffers {
        framebuffer: ObjectId,
        buffers: Vec<u32>,
    },
    ReadBuffer {
        framebuffer: ObjectId,
        buffer: u32,
    },
    FramebufferParameter {
        framebuffer: ObjectId,
        pname: u32,
        param: i32,
    },
    BlitFramebuffer {
        read_framebuffer: ObjectId,
        draw_framebuffer: ObjectId,
        source: [i32; 4],
        destination: [i32; 4],
        mask: u32,
        filter: u32,
    },
    Clear {
        mask: u32,
    },
    ClearFramebuffer {
        framebuffer: ObjectId,
        buffer: u32,
        drawbuffer: i32,
        values: ClearValues,
    },
    DrawArrays {
        mode: u32,
        first: i32,
        count: u32,
        instance_count: u32,
        base_instance: u32,
        client_arrays: Vec<ClientArray>,
    },
    DrawElements {
        mode: u32,
        count: u32,
        kind: u32,
        indices: DrawIndices,
        instance_count: u32,
        base_vertex: i32,
        base_instance: u32,
        client_arrays: Vec<ClientArray>,
    },
    DrawArraysIndirect {
        mode: u32,
        buffer: ObjectId,
        offset: u64,
        count: u32,
    },
    DrawElementsIndirect {
        mode: u32,
        kind: u32,
        buffer: ObjectId,
        offset: u64,
        count: u32,
    },
    DispatchCompute {
        x: u32,
        y: u32,
        z: u32,
    },
    DispatchComputeIndirect {
        buffer: ObjectId,
        offset: i64,
    },
    CopyBufferSubData {
        read_buffer: ObjectId,
        write_buffer: ObjectId,
        read_offset: i64,
        write_offset: i64,
        size: i64,
    },
    CopyImageSubData {
        source: ObjectId,
        source_target: u32,
        source_level: i32,
        source_x: i32,
        source_y: i32,
        source_z: i32,
        destination: ObjectId,
        destination_target: u32,
        destination_level: i32,
        destination_x: i32,
        destination_y: i32,
        destination_z: i32,
        width: u32,
        height: u32,
        depth: u32,
    },
    CopyTexSubImage {
        read_framebuffer: ObjectId,
        texture: ObjectId,
        target: u32,
        level: i32,
        x: i32,
        y: i32,
        width: u32,
        height: u32,
        source_x: i32,
        source_y: i32,
    },
    BeginTransformFeedback {
        mode: u32,
    },
    EndTransformFeedback,
    BeginQuery {
        target: u32,
        query: ObjectId,
    },
    EndQuery {
        target: u32,
    },
    QueryCounter {
        query: ObjectId,
        target: u32,
    },
    MemoryBarrier {
        barriers: u32,
    },
    TextureBarrier,
    Finish,
    FenceSync {
        sync: ObjectId,
        condition: u32,
        flags: u32,
    },
    SamplerParameter {
        sampler: ObjectId,
        pname: u32,
        param: i64,
    },
    SamplerParameterFloat {
        sampler: ObjectId,
        pname: u32,
        value: f32,
    },
    SamplerParameterFloats {
        sampler: ObjectId,
        pname: u32,
        values: [f32; 4],
    },
    DebugMarker {
        label: String,
    },
    PointSize {
        size: f32,
    },
}

impl Command {
    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        match self {
            Self::BindTexture {
                unit,
                target,
                texture,
            } => {
                writer.u8(0);
                writer.u32(*unit);
                writer.u32(*target);
                put_object(writer, *texture);
            }
            Self::BindSampler { unit, sampler } => {
                writer.u8(1);
                writer.u32(*unit);
                put_object(writer, *sampler);
            }
            Self::BindBuffer { target, buffer } => {
                writer.u8(2);
                writer.u32(*target);
                put_object(writer, *buffer);
            }
            Self::BindBufferBase {
                target,
                index,
                buffer,
            } => {
                writer.u8(3);
                writer.u32(*target);
                writer.u32(*index);
                put_object(writer, *buffer);
            }
            Self::BindBufferRange {
                target,
                index,
                buffer,
                offset,
                size,
            } => {
                writer.u8(4);
                writer.u32(*target);
                writer.u32(*index);
                put_object(writer, *buffer);
                writer.i64(*offset);
                writer.i64(*size);
            }
            Self::BindVertexArray { array } => {
                writer.u8(5);
                put_object(writer, *array);
            }
            Self::BindFramebuffer {
                target,
                framebuffer,
            } => {
                writer.u8(6);
                writer.u32(*target);
                put_object(writer, *framebuffer);
            }
            Self::UseProgram { program } => {
                writer.u8(7);
                put_object(writer, *program);
            }
            Self::BindImageTexture {
                unit,
                texture,
                level,
                layered,
                layer,
                access,
                format,
            } => {
                writer.u8(8);
                writer.u32(*unit);
                put_object(writer, *texture);
                writer.i32(*level);
                writer.bool(*layered);
                writer.i32(*layer);
                writer.u32(*access);
                writer.u32(*format);
            }
            Self::Viewport {
                x,
                y,
                width,
                height,
            } => {
                writer.u8(9);
                writer.f32(*x);
                writer.f32(*y);
                writer.f32(*width);
                writer.f32(*height);
            }
            Self::DepthRange { near, far } => {
                writer.u8(10);
                writer.f64(*near);
                writer.f64(*far);
            }
            Self::Scissor {
                x,
                y,
                width,
                height,
            } => {
                writer.u8(11);
                writer.i32(*x);
                writer.i32(*y);
                writer.i32(*width);
                writer.i32(*height);
            }
            Self::Enable { cap } => {
                writer.u8(12);
                writer.u32(*cap);
            }
            Self::Disable { cap } => {
                writer.u8(13);
                writer.u32(*cap);
            }
            Self::DepthFunc { function } => {
                writer.u8(14);
                writer.u32(*function);
            }
            Self::DepthMask { write } => {
                writer.u8(15);
                writer.bool(*write);
            }
            Self::ClearColor { rgba } => {
                writer.u8(16);
                put_f32s(writer, rgba);
            }
            Self::ClearDepth { depth } => {
                writer.u8(17);
                writer.f64(*depth);
            }
            Self::ClearStencil { stencil } => {
                writer.u8(18);
                writer.i32(*stencil);
            }
            Self::BlendFuncSeparate {
                source_rgb,
                destination_rgb,
                source_alpha,
                destination_alpha,
            } => {
                writer.u8(19);
                writer.u32(*source_rgb);
                writer.u32(*destination_rgb);
                writer.u32(*source_alpha);
                writer.u32(*destination_alpha);
            }
            Self::BlendEquationSeparate { rgb, alpha } => {
                writer.u8(20);
                writer.u32(*rgb);
                writer.u32(*alpha);
            }
            Self::BlendFuncSeparateIndexed {
                buffer,
                source_rgb,
                destination_rgb,
                source_alpha,
                destination_alpha,
            } => {
                writer.u8(101);
                writer.u32(*buffer);
                writer.u32(*source_rgb);
                writer.u32(*destination_rgb);
                writer.u32(*source_alpha);
                writer.u32(*destination_alpha);
            }
            Self::BlendEquationSeparateIndexed { buffer, rgb, alpha } => {
                writer.u8(102);
                writer.u32(*buffer);
                writer.u32(*rgb);
                writer.u32(*alpha);
            }
            Self::BlendColor { rgba } => {
                writer.u8(21);
                put_f32s(writer, rgba);
            }
            Self::ColorMask {
                red,
                green,
                blue,
                alpha,
            } => {
                writer.u8(22);
                writer.bool(*red);
                writer.bool(*green);
                writer.bool(*blue);
                writer.bool(*alpha);
            }
            Self::CullFace { mode } => {
                writer.u8(23);
                writer.u32(*mode);
            }
            Self::FrontFace { mode } => {
                writer.u8(24);
                writer.u32(*mode);
            }
            Self::PolygonMode { face, mode } => {
                writer.u8(25);
                writer.u32(*face);
                writer.u32(*mode);
            }
            Self::PolygonOffset { factor, units } => {
                writer.u8(26);
                writer.f32(*factor);
                writer.f32(*units);
            }
            Self::LineWidth { width } => {
                writer.u8(27);
                writer.f32(*width);
            }
            Self::StencilFuncSeparate {
                face,
                function,
                reference,
                mask,
            } => {
                writer.u8(28);
                writer.u32(*face);
                writer.u32(*function);
                writer.i32(*reference);
                writer.u32(*mask);
            }
            Self::StencilOpSeparate {
                face,
                fail,
                depth_fail,
                pass,
            } => {
                writer.u8(29);
                writer.u32(*face);
                writer.u32(*fail);
                writer.u32(*depth_fail);
                writer.u32(*pass);
            }
            Self::StencilMaskSeparate { face, mask } => {
                writer.u8(30);
                writer.u32(*face);
                writer.u32(*mask);
            }
            Self::LogicOp { op } => {
                writer.u8(31);
                writer.u32(*op);
            }
            Self::ClipControl { origin, depth } => {
                writer.u8(32);
                writer.u32(*origin);
                writer.u32(*depth);
            }
            Self::ProvokingVertex { mode } => {
                writer.u8(33);
                writer.u32(*mode);
            }
            Self::SampleMask { mask } => {
                writer.u8(34);
                writer.u32(*mask);
            }
            Self::SampleCoverage { value, invert } => {
                writer.u8(35);
                writer.f32(*value);
                writer.bool(*invert);
            }
            Self::PrimitiveRestartIndex { index } => {
                writer.u8(36);
                writer.u32(*index);
            }
            Self::PixelStore { pname, param } => {
                writer.u8(37);
                writer.u32(*pname);
                writer.i32(*param);
            }
            Self::Uniform {
                program,
                location,
                kind,
                count,
                data,
            } => {
                writer.u8(38);
                put_object(writer, *program);
                writer.i32(*location);
                writer.u8(kind.code());
                writer.u32(*count);
                put_bytes(writer, data)?;
            }
            Self::ShaderSource { shader, source } => {
                writer.u8(39);
                put_object(writer, *shader);
                put_bytes(writer, source)?;
            }
            Self::AttachShader { program, shader } => {
                writer.u8(40);
                put_object(writer, *program);
                put_object(writer, *shader);
            }
            Self::LinkProgram { program } => {
                writer.u8(41);
                put_object(writer, *program);
            }
            Self::VertexAttribPointer {
                index,
                size,
                kind,
                normalized,
                stride,
                offset,
                buffer,
            } => {
                writer.u8(42);
                writer.u32(*index);
                writer.i32(*size);
                writer.u32(*kind);
                writer.bool(*normalized);
                writer.i32(*stride);
                writer.u64(*offset);
                put_object(writer, *buffer);
            }
            Self::VertexAttribIPointer {
                index,
                size,
                kind,
                stride,
                offset,
                buffer,
            } => {
                writer.u8(43);
                writer.u32(*index);
                writer.i32(*size);
                writer.u32(*kind);
                writer.i32(*stride);
                writer.u64(*offset);
                put_object(writer, *buffer);
            }
            Self::EnableVertexAttribArray { index } => {
                writer.u8(44);
                writer.u32(*index);
            }
            Self::DisableVertexAttribArray { index } => {
                writer.u8(45);
                writer.u32(*index);
            }
            Self::VertexAttribDivisor { index, divisor } => {
                writer.u8(46);
                writer.u32(*index);
                writer.u32(*divisor);
            }
            Self::VertexAttribFloat { index, values } => {
                writer.u8(96);
                writer.u32(*index);
                for value in values {
                    writer.f32(*value);
                }
            }
            Self::VertexAttribInt { index, values } => {
                writer.u8(97);
                writer.u32(*index);
                for value in values {
                    writer.i32(*value);
                }
            }
            Self::VertexAttribUint { index, values } => {
                writer.u8(98);
                writer.u32(*index);
                for value in values {
                    writer.u32(*value);
                }
            }
            Self::VertexAttribFormat {
                attribute,
                size,
                kind,
                normalized,
                offset,
                binding,
            } => {
                writer.u8(47);
                writer.u32(*attribute);
                writer.i32(*size);
                writer.u32(*kind);
                writer.bool(*normalized);
                writer.u32(*offset);
                writer.u32(*binding);
            }
            Self::VertexAttribIFormat {
                attribute,
                size,
                kind,
                offset,
                binding,
            } => {
                writer.u8(48);
                writer.u32(*attribute);
                writer.i32(*size);
                writer.u32(*kind);
                writer.u32(*offset);
                writer.u32(*binding);
            }
            Self::VertexAttribBinding { attribute, binding } => {
                writer.u8(49);
                writer.u32(*attribute);
                writer.u32(*binding);
            }
            Self::BindVertexBuffer {
                binding,
                buffer,
                offset,
                stride,
            } => {
                writer.u8(50);
                writer.u32(*binding);
                put_object(writer, *buffer);
                writer.u64(*offset);
                writer.u32(*stride);
            }
            Self::VertexBindingDivisor { binding, divisor } => {
                writer.u8(51);
                writer.u32(*binding);
                writer.u32(*divisor);
            }
            Self::TexStorage {
                texture,
                target,
                levels,
                internal_format,
                width,
                height,
                depth,
            } => {
                writer.u8(52);
                put_object(writer, *texture);
                writer.u32(*target);
                writer.u32(*levels);
                writer.u32(*internal_format);
                writer.u32(*width);
                writer.u32(*height);
                writer.u32(*depth);
            }
            Self::TexImage {
                texture,
                target,
                level,
                internal_format,
                width,
                height,
                depth,
                border,
                format,
                kind,
                data,
            } => {
                writer.u8(53);
                put_object(writer, *texture);
                writer.u32(*target);
                writer.i32(*level);
                writer.u32(*internal_format);
                writer.u32(*width);
                writer.u32(*height);
                writer.u32(*depth);
                writer.i32(*border);
                writer.u32(*format);
                writer.u32(*kind);
                data.encode(writer)?;
            }
            Self::TexSubImage {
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
                writer.u8(54);
                put_object(writer, *texture);
                writer.u32(*target);
                writer.i32(*level);
                writer.i32(*x);
                writer.i32(*y);
                writer.i32(*z);
                writer.u32(*width);
                writer.u32(*height);
                writer.u32(*depth);
                writer.u32(*format);
                writer.u32(*kind);
                data.encode(writer)?;
            }
            Self::CompressedTexImage {
                texture,
                target,
                level,
                internal_format,
                width,
                height,
                depth,
                border,
                data,
            } => {
                writer.u8(55);
                put_object(writer, *texture);
                writer.u32(*target);
                writer.i32(*level);
                writer.u32(*internal_format);
                writer.u32(*width);
                writer.u32(*height);
                writer.u32(*depth);
                writer.i32(*border);
                data.encode(writer)?;
            }
            Self::CompressedTexSubImage {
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
                writer.u8(56);
                put_object(writer, *texture);
                writer.u32(*target);
                writer.i32(*level);
                writer.i32(*x);
                writer.i32(*y);
                writer.i32(*z);
                writer.u32(*width);
                writer.u32(*height);
                writer.u32(*depth);
                writer.u32(*format);
                data.encode(writer)?;
            }
            Self::GenerateMipmap { texture } => {
                writer.u8(57);
                put_object(writer, *texture);
            }
            Self::TextureParameter {
                texture,
                pname,
                param,
            } => {
                writer.u8(58);
                put_object(writer, *texture);
                writer.u32(*pname);
                writer.i64(*param);
            }
            Self::TextureParameterFloat {
                texture,
                pname,
                value,
            } => {
                writer.u8(59);
                put_object(writer, *texture);
                writer.u32(*pname);
                writer.f32(*value);
            }
            Self::TextureParameterFloats {
                texture,
                pname,
                values,
            } => {
                writer.u8(60);
                put_object(writer, *texture);
                writer.u32(*pname);
                put_f32s(writer, values);
            }
            Self::TextureBuffer {
                texture,
                internal_format,
                buffer,
            } => {
                writer.u8(61);
                put_object(writer, *texture);
                writer.u32(*internal_format);
                put_object(writer, *buffer);
            }
            Self::BufferData {
                buffer,
                size,
                usage,
                data,
            } => {
                writer.u8(62);
                put_object(writer, *buffer);
                writer.u64(*size);
                writer.u32(*usage);
                put_optional_bytes(writer, data.as_deref())?;
            }
            Self::BufferSubData {
                buffer,
                offset,
                data,
            } => {
                writer.u8(63);
                put_object(writer, *buffer);
                writer.i64(*offset);
                put_bytes(writer, data)?;
            }
            Self::BufferStorage {
                buffer,
                size,
                flags,
                data,
            } => {
                writer.u8(64);
                put_object(writer, *buffer);
                writer.u64(*size);
                writer.u32(*flags);
                put_optional_bytes(writer, data.as_deref())?;
            }
            Self::RenderbufferStorage {
                renderbuffer,
                samples,
                internal_format,
                width,
                height,
            } => {
                writer.u8(65);
                put_object(writer, *renderbuffer);
                writer.u32(*samples);
                writer.u32(*internal_format);
                writer.u32(*width);
                writer.u32(*height);
            }
            Self::FramebufferTexture {
                framebuffer,
                target,
                attachment,
                texture,
                level,
                layer,
            } => {
                writer.u8(66);
                put_object(writer, *framebuffer);
                writer.u32(*target);
                writer.u32(*attachment);
                put_object(writer, *texture);
                writer.i32(*level);
                match layer {
                    Some(layer) => {
                        writer.bool(true);
                        writer.i32(*layer);
                    }
                    None => writer.bool(false),
                }
            }
            Self::FramebufferRenderbuffer {
                framebuffer,
                target,
                attachment,
                renderbuffer,
            } => {
                writer.u8(67);
                put_object(writer, *framebuffer);
                writer.u32(*target);
                writer.u32(*attachment);
                put_object(writer, *renderbuffer);
            }
            Self::DrawBuffers {
                framebuffer,
                buffers,
            } => {
                writer.u8(68);
                put_object(writer, *framebuffer);
                writer.count(buffers.len())?;
                for buffer in buffers {
                    writer.u32(*buffer);
                }
            }
            Self::ReadBuffer {
                framebuffer,
                buffer,
            } => {
                writer.u8(69);
                put_object(writer, *framebuffer);
                writer.u32(*buffer);
            }
            Self::FramebufferParameter {
                framebuffer,
                pname,
                param,
            } => {
                writer.u8(70);
                put_object(writer, *framebuffer);
                writer.u32(*pname);
                writer.i32(*param);
            }
            Self::BlitFramebuffer {
                read_framebuffer,
                draw_framebuffer,
                source,
                destination,
                mask,
                filter,
            } => {
                writer.u8(71);
                put_object(writer, *read_framebuffer);
                put_object(writer, *draw_framebuffer);
                put_i32s(writer, source);
                put_i32s(writer, destination);
                writer.u32(*mask);
                writer.u32(*filter);
            }
            Self::Clear { mask } => {
                writer.u8(72);
                writer.u32(*mask);
            }
            Self::ClearFramebuffer {
                framebuffer,
                buffer,
                drawbuffer,
                values,
            } => {
                writer.u8(73);
                put_object(writer, *framebuffer);
                writer.u32(*buffer);
                writer.i32(*drawbuffer);
                values.encode(writer);
            }
            Self::DrawArrays {
                mode,
                first,
                count,
                instance_count,
                base_instance,
                client_arrays,
            } => {
                writer.u8(74);
                writer.u32(*mode);
                writer.i32(*first);
                writer.u32(*count);
                writer.u32(*instance_count);
                writer.u32(*base_instance);
                put_client_arrays(writer, client_arrays)?;
            }
            Self::DrawElements {
                mode,
                count,
                kind,
                indices,
                instance_count,
                base_vertex,
                base_instance,
                client_arrays,
            } => {
                writer.u8(75);
                writer.u32(*mode);
                writer.u32(*count);
                writer.u32(*kind);
                indices.encode(writer)?;
                writer.u32(*instance_count);
                writer.i32(*base_vertex);
                writer.u32(*base_instance);
                put_client_arrays(writer, client_arrays)?;
            }
            Self::DrawArraysIndirect {
                mode,
                buffer,
                offset,
                count,
            } => {
                writer.u8(76);
                writer.u32(*mode);
                put_object(writer, *buffer);
                writer.u64(*offset);
                writer.u32(*count);
            }
            Self::DrawElementsIndirect {
                mode,
                kind,
                buffer,
                offset,
                count,
            } => {
                writer.u8(77);
                writer.u32(*mode);
                writer.u32(*kind);
                put_object(writer, *buffer);
                writer.u64(*offset);
                writer.u32(*count);
            }
            Self::DispatchCompute { x, y, z } => {
                writer.u8(78);
                writer.u32(*x);
                writer.u32(*y);
                writer.u32(*z);
            }
            Self::DispatchComputeIndirect { buffer, offset } => {
                writer.u8(79);
                put_object(writer, *buffer);
                writer.i64(*offset);
            }
            Self::CopyBufferSubData {
                read_buffer,
                write_buffer,
                read_offset,
                write_offset,
                size,
            } => {
                writer.u8(80);
                put_object(writer, *read_buffer);
                put_object(writer, *write_buffer);
                writer.i64(*read_offset);
                writer.i64(*write_offset);
                writer.i64(*size);
            }
            Self::CopyImageSubData {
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
                writer.u8(81);
                put_object(writer, *source);
                writer.u32(*source_target);
                writer.i32(*source_level);
                writer.i32(*source_x);
                writer.i32(*source_y);
                writer.i32(*source_z);
                put_object(writer, *destination);
                writer.u32(*destination_target);
                writer.i32(*destination_level);
                writer.i32(*destination_x);
                writer.i32(*destination_y);
                writer.i32(*destination_z);
                writer.u32(*width);
                writer.u32(*height);
                writer.u32(*depth);
            }
            Self::CopyTexSubImage {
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
                writer.u8(82);
                put_object(writer, *read_framebuffer);
                put_object(writer, *texture);
                writer.u32(*target);
                writer.i32(*level);
                writer.i32(*x);
                writer.i32(*y);
                writer.u32(*width);
                writer.u32(*height);
                writer.i32(*source_x);
                writer.i32(*source_y);
            }
            Self::BeginTransformFeedback { mode } => {
                writer.u8(83);
                writer.u32(*mode);
            }
            Self::EndTransformFeedback => writer.u8(84),
            Self::BeginQuery { target, query } => {
                writer.u8(85);
                writer.u32(*target);
                put_object(writer, *query);
            }
            Self::EndQuery { target } => {
                writer.u8(86);
                writer.u32(*target);
            }
            Self::QueryCounter { query, target } => {
                writer.u8(87);
                put_object(writer, *query);
                writer.u32(*target);
            }
            Self::MemoryBarrier { barriers } => {
                writer.u8(88);
                writer.u32(*barriers);
            }
            Self::TextureBarrier => writer.u8(89),
            Self::Finish => writer.u8(90),
            Self::FenceSync {
                sync,
                condition,
                flags,
            } => {
                writer.u8(91);
                put_object(writer, *sync);
                writer.u32(*condition);
                writer.u32(*flags);
            }
            Self::SamplerParameter {
                sampler,
                pname,
                param,
            } => {
                writer.u8(92);
                put_object(writer, *sampler);
                writer.u32(*pname);
                writer.i64(*param);
            }
            Self::SamplerParameterFloat {
                sampler,
                pname,
                value,
            } => {
                writer.u8(93);
                put_object(writer, *sampler);
                writer.u32(*pname);
                writer.f32(*value);
            }
            Self::SamplerParameterFloats {
                sampler,
                pname,
                values,
            } => {
                writer.u8(94);
                put_object(writer, *sampler);
                writer.u32(*pname);
                put_f32s(writer, values);
            }
            Self::DebugMarker { label } => {
                writer.u8(95);
                writer.string(label)?;
            }
            Self::PointSize { size } => {
                writer.u8(100);
                writer.f32(*size);
            }
            Self::UniformBlockBinding {
                program,
                index,
                binding,
            } => {
                writer.u8(99);
                put_object(writer, *program);
                writer.u32(*index);
                writer.u32(*binding);
            }
        }
        Ok(())
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(match reader.u8()? {
            0 => Self::BindTexture {
                unit: reader.u32()?,
                target: reader.u32()?,
                texture: get_object(reader)?,
            },
            1 => Self::BindSampler {
                unit: reader.u32()?,
                sampler: get_object(reader)?,
            },
            2 => Self::BindBuffer {
                target: reader.u32()?,
                buffer: get_object(reader)?,
            },
            3 => Self::BindBufferBase {
                target: reader.u32()?,
                index: reader.u32()?,
                buffer: get_object(reader)?,
            },
            4 => Self::BindBufferRange {
                target: reader.u32()?,
                index: reader.u32()?,
                buffer: get_object(reader)?,
                offset: reader.i64()?,
                size: reader.i64()?,
            },
            5 => Self::BindVertexArray {
                array: get_object(reader)?,
            },
            6 => Self::BindFramebuffer {
                target: reader.u32()?,
                framebuffer: get_object(reader)?,
            },
            7 => Self::UseProgram {
                program: get_object(reader)?,
            },
            8 => Self::BindImageTexture {
                unit: reader.u32()?,
                texture: get_object(reader)?,
                level: reader.i32()?,
                layered: reader.bool()?,
                layer: reader.i32()?,
                access: reader.u32()?,
                format: reader.u32()?,
            },
            9 => Self::Viewport {
                x: reader.f32()?,
                y: reader.f32()?,
                width: reader.f32()?,
                height: reader.f32()?,
            },
            10 => Self::DepthRange {
                near: reader.f64()?,
                far: reader.f64()?,
            },
            11 => Self::Scissor {
                x: reader.i32()?,
                y: reader.i32()?,
                width: reader.i32()?,
                height: reader.i32()?,
            },
            12 => Self::Enable { cap: reader.u32()? },
            13 => Self::Disable { cap: reader.u32()? },
            14 => Self::DepthFunc {
                function: reader.u32()?,
            },
            15 => Self::DepthMask {
                write: reader.bool()?,
            },
            16 => Self::ClearColor {
                rgba: get_f32s(reader)?,
            },
            17 => Self::ClearDepth {
                depth: reader.f64()?,
            },
            18 => Self::ClearStencil {
                stencil: reader.i32()?,
            },
            19 => Self::BlendFuncSeparate {
                source_rgb: reader.u32()?,
                destination_rgb: reader.u32()?,
                source_alpha: reader.u32()?,
                destination_alpha: reader.u32()?,
            },
            20 => Self::BlendEquationSeparate {
                rgb: reader.u32()?,
                alpha: reader.u32()?,
            },
            21 => Self::BlendColor {
                rgba: get_f32s(reader)?,
            },
            22 => Self::ColorMask {
                red: reader.bool()?,
                green: reader.bool()?,
                blue: reader.bool()?,
                alpha: reader.bool()?,
            },
            23 => Self::CullFace {
                mode: reader.u32()?,
            },
            24 => Self::FrontFace {
                mode: reader.u32()?,
            },
            25 => Self::PolygonMode {
                face: reader.u32()?,
                mode: reader.u32()?,
            },
            26 => Self::PolygonOffset {
                factor: reader.f32()?,
                units: reader.f32()?,
            },
            27 => Self::LineWidth {
                width: reader.f32()?,
            },
            28 => Self::StencilFuncSeparate {
                face: reader.u32()?,
                function: reader.u32()?,
                reference: reader.i32()?,
                mask: reader.u32()?,
            },
            29 => Self::StencilOpSeparate {
                face: reader.u32()?,
                fail: reader.u32()?,
                depth_fail: reader.u32()?,
                pass: reader.u32()?,
            },
            30 => Self::StencilMaskSeparate {
                face: reader.u32()?,
                mask: reader.u32()?,
            },
            31 => Self::LogicOp { op: reader.u32()? },
            32 => Self::ClipControl {
                origin: reader.u32()?,
                depth: reader.u32()?,
            },
            33 => Self::ProvokingVertex {
                mode: reader.u32()?,
            },
            34 => Self::SampleMask {
                mask: reader.u32()?,
            },
            35 => Self::SampleCoverage {
                value: reader.f32()?,
                invert: reader.bool()?,
            },
            36 => Self::PrimitiveRestartIndex {
                index: reader.u32()?,
            },
            37 => Self::PixelStore {
                pname: reader.u32()?,
                param: reader.i32()?,
            },
            38 => Self::Uniform {
                program: get_object(reader)?,
                location: reader.i32()?,
                kind: {
                    let code = reader.u8()?;
                    UniformKind::from_code(code).ok_or(Error::UnknownTag {
                        kind: "opengl uniform kind",
                        value: u32::from(code),
                    })?
                },
                count: reader.u32()?,
                data: get_bytes(reader)?,
            },
            39 => Self::ShaderSource {
                shader: get_object(reader)?,
                source: get_bytes(reader)?,
            },
            40 => Self::AttachShader {
                program: get_object(reader)?,
                shader: get_object(reader)?,
            },
            41 => Self::LinkProgram {
                program: get_object(reader)?,
            },
            42 => Self::VertexAttribPointer {
                index: reader.u32()?,
                size: reader.i32()?,
                kind: reader.u32()?,
                normalized: reader.bool()?,
                stride: reader.i32()?,
                offset: reader.u64()?,
                buffer: get_object(reader)?,
            },
            43 => Self::VertexAttribIPointer {
                index: reader.u32()?,
                size: reader.i32()?,
                kind: reader.u32()?,
                stride: reader.i32()?,
                offset: reader.u64()?,
                buffer: get_object(reader)?,
            },
            44 => Self::EnableVertexAttribArray {
                index: reader.u32()?,
            },
            45 => Self::DisableVertexAttribArray {
                index: reader.u32()?,
            },
            46 => Self::VertexAttribDivisor {
                index: reader.u32()?,
                divisor: reader.u32()?,
            },
            96 => Self::VertexAttribFloat {
                index: reader.u32()?,
                values: [reader.f32()?, reader.f32()?, reader.f32()?, reader.f32()?],
            },
            97 => Self::VertexAttribInt {
                index: reader.u32()?,
                values: [reader.i32()?, reader.i32()?, reader.i32()?, reader.i32()?],
            },
            98 => Self::VertexAttribUint {
                index: reader.u32()?,
                values: [reader.u32()?, reader.u32()?, reader.u32()?, reader.u32()?],
            },
            47 => Self::VertexAttribFormat {
                attribute: reader.u32()?,
                size: reader.i32()?,
                kind: reader.u32()?,
                normalized: reader.bool()?,
                offset: reader.u32()?,
                binding: reader.u32()?,
            },
            48 => Self::VertexAttribIFormat {
                attribute: reader.u32()?,
                size: reader.i32()?,
                kind: reader.u32()?,
                offset: reader.u32()?,
                binding: reader.u32()?,
            },
            49 => Self::VertexAttribBinding {
                attribute: reader.u32()?,
                binding: reader.u32()?,
            },
            50 => Self::BindVertexBuffer {
                binding: reader.u32()?,
                buffer: get_object(reader)?,
                offset: reader.u64()?,
                stride: reader.u32()?,
            },
            51 => Self::VertexBindingDivisor {
                binding: reader.u32()?,
                divisor: reader.u32()?,
            },
            52 => Self::TexStorage {
                texture: get_object(reader)?,
                target: reader.u32()?,
                levels: reader.u32()?,
                internal_format: reader.u32()?,
                width: reader.u32()?,
                height: reader.u32()?,
                depth: reader.u32()?,
            },
            53 => Self::TexImage {
                texture: get_object(reader)?,
                target: reader.u32()?,
                level: reader.i32()?,
                internal_format: reader.u32()?,
                width: reader.u32()?,
                height: reader.u32()?,
                depth: reader.u32()?,
                border: reader.i32()?,
                format: reader.u32()?,
                kind: reader.u32()?,
                data: TexSource::decode(reader)?,
            },
            54 => Self::TexSubImage {
                texture: get_object(reader)?,
                target: reader.u32()?,
                level: reader.i32()?,
                x: reader.i32()?,
                y: reader.i32()?,
                z: reader.i32()?,
                width: reader.u32()?,
                height: reader.u32()?,
                depth: reader.u32()?,
                format: reader.u32()?,
                kind: reader.u32()?,
                data: TexSource::decode(reader)?,
            },
            55 => Self::CompressedTexImage {
                texture: get_object(reader)?,
                target: reader.u32()?,
                level: reader.i32()?,
                internal_format: reader.u32()?,
                width: reader.u32()?,
                height: reader.u32()?,
                depth: reader.u32()?,
                border: reader.i32()?,
                data: TexSource::decode(reader)?,
            },
            56 => Self::CompressedTexSubImage {
                texture: get_object(reader)?,
                target: reader.u32()?,
                level: reader.i32()?,
                x: reader.i32()?,
                y: reader.i32()?,
                z: reader.i32()?,
                width: reader.u32()?,
                height: reader.u32()?,
                depth: reader.u32()?,
                format: reader.u32()?,
                data: TexSource::decode(reader)?,
            },
            57 => Self::GenerateMipmap {
                texture: get_object(reader)?,
            },
            58 => Self::TextureParameter {
                texture: get_object(reader)?,
                pname: reader.u32()?,
                param: reader.i64()?,
            },
            59 => Self::TextureParameterFloat {
                texture: get_object(reader)?,
                pname: reader.u32()?,
                value: reader.f32()?,
            },
            60 => Self::TextureParameterFloats {
                texture: get_object(reader)?,
                pname: reader.u32()?,
                values: get_f32s(reader)?,
            },
            61 => Self::TextureBuffer {
                texture: get_object(reader)?,
                internal_format: reader.u32()?,
                buffer: get_object(reader)?,
            },
            62 => Self::BufferData {
                buffer: get_object(reader)?,
                size: reader.u64()?,
                usage: reader.u32()?,
                data: get_optional_bytes(reader)?,
            },
            63 => Self::BufferSubData {
                buffer: get_object(reader)?,
                offset: reader.i64()?,
                data: get_bytes(reader)?,
            },
            64 => Self::BufferStorage {
                buffer: get_object(reader)?,
                size: reader.u64()?,
                flags: reader.u32()?,
                data: get_optional_bytes(reader)?,
            },
            65 => Self::RenderbufferStorage {
                renderbuffer: get_object(reader)?,
                samples: reader.u32()?,
                internal_format: reader.u32()?,
                width: reader.u32()?,
                height: reader.u32()?,
            },
            66 => Self::FramebufferTexture {
                framebuffer: get_object(reader)?,
                target: reader.u32()?,
                attachment: reader.u32()?,
                texture: get_object(reader)?,
                level: reader.i32()?,
                layer: if reader.bool()? {
                    Some(reader.i32()?)
                } else {
                    None
                },
            },
            67 => Self::FramebufferRenderbuffer {
                framebuffer: get_object(reader)?,
                target: reader.u32()?,
                attachment: reader.u32()?,
                renderbuffer: get_object(reader)?,
            },
            68 => Self::DrawBuffers {
                framebuffer: get_object(reader)?,
                buffers: {
                    let count = reader.count()?;
                    let mut buffers = Vec::with_capacity(count.min(1 << 16));
                    for _ in 0..count {
                        buffers.push(reader.u32()?);
                    }
                    buffers
                },
            },
            69 => Self::ReadBuffer {
                framebuffer: get_object(reader)?,
                buffer: reader.u32()?,
            },
            70 => Self::FramebufferParameter {
                framebuffer: get_object(reader)?,
                pname: reader.u32()?,
                param: reader.i32()?,
            },
            71 => Self::BlitFramebuffer {
                read_framebuffer: get_object(reader)?,
                draw_framebuffer: get_object(reader)?,
                source: get_i32s(reader)?,
                destination: get_i32s(reader)?,
                mask: reader.u32()?,
                filter: reader.u32()?,
            },
            72 => Self::Clear {
                mask: reader.u32()?,
            },
            73 => Self::ClearFramebuffer {
                framebuffer: get_object(reader)?,
                buffer: reader.u32()?,
                drawbuffer: reader.i32()?,
                values: ClearValues::decode(reader)?,
            },
            74 => Self::DrawArrays {
                mode: reader.u32()?,
                first: reader.i32()?,
                count: reader.u32()?,
                instance_count: reader.u32()?,
                base_instance: reader.u32()?,
                client_arrays: get_client_arrays(reader)?,
            },
            75 => Self::DrawElements {
                mode: reader.u32()?,
                count: reader.u32()?,
                kind: reader.u32()?,
                indices: DrawIndices::decode(reader)?,
                instance_count: reader.u32()?,
                base_vertex: reader.i32()?,
                base_instance: reader.u32()?,
                client_arrays: get_client_arrays(reader)?,
            },
            76 => Self::DrawArraysIndirect {
                mode: reader.u32()?,
                buffer: get_object(reader)?,
                offset: reader.u64()?,
                count: reader.u32()?,
            },
            77 => Self::DrawElementsIndirect {
                mode: reader.u32()?,
                kind: reader.u32()?,
                buffer: get_object(reader)?,
                offset: reader.u64()?,
                count: reader.u32()?,
            },
            78 => Self::DispatchCompute {
                x: reader.u32()?,
                y: reader.u32()?,
                z: reader.u32()?,
            },
            79 => Self::DispatchComputeIndirect {
                buffer: get_object(reader)?,
                offset: reader.i64()?,
            },
            80 => Self::CopyBufferSubData {
                read_buffer: get_object(reader)?,
                write_buffer: get_object(reader)?,
                read_offset: reader.i64()?,
                write_offset: reader.i64()?,
                size: reader.i64()?,
            },
            81 => Self::CopyImageSubData {
                source: get_object(reader)?,
                source_target: reader.u32()?,
                source_level: reader.i32()?,
                source_x: reader.i32()?,
                source_y: reader.i32()?,
                source_z: reader.i32()?,
                destination: get_object(reader)?,
                destination_target: reader.u32()?,
                destination_level: reader.i32()?,
                destination_x: reader.i32()?,
                destination_y: reader.i32()?,
                destination_z: reader.i32()?,
                width: reader.u32()?,
                height: reader.u32()?,
                depth: reader.u32()?,
            },
            82 => Self::CopyTexSubImage {
                read_framebuffer: get_object(reader)?,
                texture: get_object(reader)?,
                target: reader.u32()?,
                level: reader.i32()?,
                x: reader.i32()?,
                y: reader.i32()?,
                width: reader.u32()?,
                height: reader.u32()?,
                source_x: reader.i32()?,
                source_y: reader.i32()?,
            },
            83 => Self::BeginTransformFeedback {
                mode: reader.u32()?,
            },
            84 => Self::EndTransformFeedback,
            85 => Self::BeginQuery {
                target: reader.u32()?,
                query: get_object(reader)?,
            },
            86 => Self::EndQuery {
                target: reader.u32()?,
            },
            87 => Self::QueryCounter {
                query: get_object(reader)?,
                target: reader.u32()?,
            },
            88 => Self::MemoryBarrier {
                barriers: reader.u32()?,
            },
            89 => Self::TextureBarrier,
            90 => Self::Finish,
            91 => Self::FenceSync {
                sync: get_object(reader)?,
                condition: reader.u32()?,
                flags: reader.u32()?,
            },
            92 => Self::SamplerParameter {
                sampler: get_object(reader)?,
                pname: reader.u32()?,
                param: reader.i64()?,
            },
            93 => Self::SamplerParameterFloat {
                sampler: get_object(reader)?,
                pname: reader.u32()?,
                value: reader.f32()?,
            },
            94 => Self::SamplerParameterFloats {
                sampler: get_object(reader)?,
                pname: reader.u32()?,
                values: get_f32s(reader)?,
            },
            95 => Self::DebugMarker {
                label: reader.string()?,
            },
            100 => Self::PointSize {
                size: reader.f32()?,
            },
            99 => Self::UniformBlockBinding {
                program: get_object(reader)?,
                index: reader.u32()?,
                binding: reader.u32()?,
            },
            101 => Self::BlendFuncSeparateIndexed {
                buffer: reader.u32()?,
                source_rgb: reader.u32()?,
                destination_rgb: reader.u32()?,
                source_alpha: reader.u32()?,
                destination_alpha: reader.u32()?,
            },
            102 => Self::BlendEquationSeparateIndexed {
                buffer: reader.u32()?,
                rgb: reader.u32()?,
                alpha: reader.u32()?,
            },
            value => {
                return Err(Error::UnknownTag {
                    kind: "opengl command",
                    value: u32::from(value),
                });
            }
        })
    }
}
