use lampas_core::ObjectId;
use lampas_core::binary::{Reader, Writer};

use crate::codec::{get_vec, put_vec};
use crate::error::Result;

use super::acceleration::{
    AccelerationStructureDescriptor, decode_optional_u64, encode_optional_u64,
};
use super::argument::ArgumentTableState;
use super::indirect::{IndexedPatchDrawArguments, PatchDrawArguments};
use super::pipeline::{decode_option_object, encode_option_object, unknown_tag};
use super::tensor::{get_rank_values, put_rank_values};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Viewport {
    pub origin_x: f64,
    pub origin_y: f64,
    pub width: f64,
    pub height: f64,
    pub znear: f64,
    pub zfar: f64,
}

impl Viewport {
    fn encode(&self, writer: &mut Writer) {
        writer.f64(self.origin_x);
        writer.f64(self.origin_y);
        writer.f64(self.width);
        writer.f64(self.height);
        writer.f64(self.znear);
        writer.f64(self.zfar);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            origin_x: reader.f64()?,
            origin_y: reader.f64()?,
            width: reader.f64()?,
            height: reader.f64()?,
            znear: reader.f64()?,
            zfar: reader.f64()?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScissorRect {
    pub x: u64,
    pub y: u64,
    pub width: u64,
    pub height: u64,
}

impl ScissorRect {
    fn encode(&self, writer: &mut Writer) {
        writer.u64(self.x);
        writer.u64(self.y);
        writer.u64(self.width);
        writer.u64(self.height);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            x: reader.u64()?,
            y: reader.u64()?,
            width: reader.u64()?,
            height: reader.u64()?,
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct RenderPassAttachment {
    pub texture: ObjectId,
    pub level: u32,
    pub slice: u32,
    pub depth_plane: u32,
    pub load_action: u32,
    pub store_action: u32,
    pub clear_color: [f64; 4],
    pub clear_depth: f64,
    pub clear_stencil: u32,
    pub resolve_texture: Option<ObjectId>,
    pub resolve_level: u32,
    pub resolve_slice: u32,
    pub resolve_depth_plane: u32,
}

impl RenderPassAttachment {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u32(self.texture.raw());
        writer.u32(self.level);
        writer.u32(self.slice);
        writer.u32(self.depth_plane);
        writer.u32(self.load_action);
        writer.u32(self.store_action);
        for component in self.clear_color {
            writer.f64(component);
        }
        writer.f64(self.clear_depth);
        writer.u32(self.clear_stencil);
        encode_option_object(writer, self.resolve_texture);
        writer.u32(self.resolve_level);
        writer.u32(self.resolve_slice);
        writer.u32(self.resolve_depth_plane);
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            texture: ObjectId::from_raw(reader.u32()?),
            level: reader.u32()?,
            slice: reader.u32()?,
            depth_plane: reader.u32()?,
            load_action: reader.u32()?,
            store_action: reader.u32()?,
            clear_color: [reader.f64()?, reader.f64()?, reader.f64()?, reader.f64()?],
            clear_depth: reader.f64()?,
            clear_stencil: reader.u32()?,
            resolve_texture: decode_option_object(reader)?,
            resolve_level: reader.u32()?,
            resolve_slice: reader.u32()?,
            resolve_depth_plane: reader.u32()?,
        })
    }
}

pub const RENDER_ENCODER_OPTION_SUSPENDING: u32 = 1 << 0;
pub const RENDER_ENCODER_OPTION_RESUMING: u32 = 1 << 1;
pub const COLOR_ATTACHMENT_MAPPING_IDENTITY: u32 = 0;
pub const COLOR_ATTACHMENT_MAPPING_INHERITED: u32 = 1;
pub const MAX_COLOR_ATTACHMENTS: usize = 8;
pub const BARRIER_CONSUMER: u8 = 0;
pub const BARRIER_PRODUCER: u8 = 1;
pub const BARRIER_ENCODER: u8 = 2;
pub const BARRIER_KNOWN_STAGES: u64 = (1 << 0)
    | (1 << 1)
    | (1 << 2)
    | (1 << 3)
    | (1 << 4)
    | (1 << 26)
    | (1 << 27)
    | (1 << 28)
    | (1 << 29)
    | (1 << 30);
pub const BARRIER_ALL_STAGES: u64 = i64::MAX as u64;

pub fn barrier_stages_valid(stages: u64) -> bool {
    stages != 0 && (stages == BARRIER_ALL_STAGES || stages & !BARRIER_KNOWN_STAGES == 0)
}

pub const BARRIER_SCOPE_BUFFERS: u64 = 1 << 0;
pub const BARRIER_SCOPE_TEXTURES: u64 = 1 << 1;
pub const BARRIER_SCOPE_RENDER_TARGETS: u64 = 1 << 2;
pub const BARRIER_SCOPE_KNOWN: u64 =
    BARRIER_SCOPE_BUFFERS | BARRIER_SCOPE_TEXTURES | BARRIER_SCOPE_RENDER_TARGETS;
pub const RENDER_STAGES_KNOWN: u64 = 0x1f;

pub fn barrier_scope_valid(scope: u64) -> bool {
    scope != 0 && scope & !BARRIER_SCOPE_KNOWN == 0
}

pub fn render_stages_valid(stages: u64) -> bool {
    stages != 0 && stages & !RENDER_STAGES_KNOWN == 0
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ColorAttachmentMapping {
    pub physical: [u32; MAX_COLOR_ATTACHMENTS],
}

impl ColorAttachmentMapping {
    pub const IDENTITY: Self = Self {
        physical: [0, 1, 2, 3, 4, 5, 6, 7],
    };

    fn encode(&self, writer: &mut Writer) {
        for value in self.physical {
            writer.u32(value);
        }
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let mut physical = [0u32; MAX_COLOR_ATTACHMENTS];
        for value in &mut physical {
            *value = reader.u32()?;
        }
        Ok(Self { physical })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Barrier {
    pub kind: u8,
    pub after_stages: u64,
    pub before_stages: u64,
    pub visibility: u64,
}

impl Barrier {
    fn encode(&self, writer: &mut Writer) {
        writer.u8(self.kind);
        writer.u64(self.after_stages);
        writer.u64(self.before_stages);
        writer.u64(self.visibility);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let kind = reader.u8()?;
        if kind > BARRIER_ENCODER {
            return Err(unknown_tag("metal barrier kind", kind));
        }
        Ok(Self {
            kind,
            after_stages: reader.u64()?,
            before_stages: reader.u64()?,
            visibility: reader.u64()?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MemoryBarrier {
    pub scope: u64,
    pub after_stages: u64,
    pub before_stages: u64,
    pub resources: Vec<ObjectId>,
}

impl MemoryBarrier {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u64(self.scope);
        writer.u64(self.after_stages);
        writer.u64(self.before_stages);
        writer.count(self.resources.len())?;
        for resource in &self.resources {
            writer.u32(resource.raw());
        }
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let scope = reader.u64()?;
        let after_stages = reader.u64()?;
        let before_stages = reader.u64()?;
        let count = reader.count()?;
        let mut resources = Vec::with_capacity(count.min(1 << 16));
        for _ in 0..count {
            resources.push(ObjectId::from_raw(reader.u32()?));
        }
        Ok(Self {
            scope,
            after_stages,
            before_stages,
            resources,
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct RenderPassDesc {
    pub color_attachments: Vec<Option<RenderPassAttachment>>,
    pub depth_attachment: Option<RenderPassAttachment>,
    pub stencil_attachment: Option<RenderPassAttachment>,
    pub visibility_result_buffer: Option<ObjectId>,
    pub render_target_width: u32,
    pub render_target_height: u32,
    pub render_target_array_length: u32,
    pub default_raster_sample_count: u32,
    pub encoder_options: u32,
    pub support_color_attachment_mapping: bool,
}

impl RenderPassDesc {
    pub fn suspends(&self) -> bool {
        self.encoder_options & RENDER_ENCODER_OPTION_SUSPENDING != 0
    }

    pub fn resumes(&self) -> bool {
        self.encoder_options & RENDER_ENCODER_OPTION_RESUMING != 0
    }

    pub fn same_pass(&self, other: &Self) -> bool {
        self.color_attachments == other.color_attachments
            && self.depth_attachment == other.depth_attachment
            && self.stencil_attachment == other.stencil_attachment
            && self.visibility_result_buffer == other.visibility_result_buffer
            && self.render_target_width == other.render_target_width
            && self.render_target_height == other.render_target_height
            && self.render_target_array_length == other.render_target_array_length
            && self.default_raster_sample_count == other.default_raster_sample_count
            && self.support_color_attachment_mapping == other.support_color_attachment_mapping
    }

    fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.count(self.color_attachments.len())?;
        for attachment in &self.color_attachments {
            match attachment {
                Some(attachment) => {
                    writer.bool(true);
                    attachment.encode(writer)?;
                }
                None => writer.bool(false),
            }
        }
        match &self.depth_attachment {
            Some(attachment) => {
                writer.bool(true);
                attachment.encode(writer)?;
            }
            None => writer.bool(false),
        }
        match &self.stencil_attachment {
            Some(attachment) => {
                writer.bool(true);
                attachment.encode(writer)?;
            }
            None => writer.bool(false),
        }
        encode_option_object(writer, self.visibility_result_buffer);
        writer.u32(self.render_target_width);
        writer.u32(self.render_target_height);
        writer.u32(self.render_target_array_length);
        writer.u32(self.default_raster_sample_count);
        writer.u32(self.encoder_options);
        writer.bool(self.support_color_attachment_mapping);
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let count = reader.count()?;
        let mut color_attachments = Vec::with_capacity(count.min(1 << 10));
        for _ in 0..count {
            color_attachments.push(if reader.bool()? {
                Some(RenderPassAttachment::decode(reader)?)
            } else {
                None
            });
        }
        let depth_attachment = if reader.bool()? {
            Some(RenderPassAttachment::decode(reader)?)
        } else {
            None
        };
        let stencil_attachment = if reader.bool()? {
            Some(RenderPassAttachment::decode(reader)?)
        } else {
            None
        };
        Ok(Self {
            color_attachments,
            depth_attachment,
            stencil_attachment,
            visibility_result_buffer: decode_option_object(reader)?,
            render_target_width: reader.u32()?,
            render_target_height: reader.u32()?,
            render_target_array_length: reader.u32()?,
            default_raster_sample_count: reader.u32()?,
            encoder_options: reader.u32()?,
            support_color_attachment_mapping: reader.bool()?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DrawArguments {
    pub primitive_type: u32,
    pub vertex_start: u32,
    pub vertex_count: u32,
    pub instance_count: u32,
    pub base_instance: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DrawIndexedArguments {
    pub primitive_type: u32,
    pub index_count: u32,
    pub index_type: u32,
    pub index_buffer: Option<ObjectId>,
    pub index_buffer_offset: u64,
    pub instance_count: u32,
    pub base_vertex: i32,
    pub base_instance: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IndirectRange {
    Range { location: u32, length: u32 },
    Buffer { buffer: ObjectId, offset: u64 },
}

impl IndirectRange {
    fn encode(&self, writer: &mut Writer) {
        match self {
            Self::Range { location, length } => {
                writer.u8(0);
                writer.u32(*location);
                writer.u32(*length);
            }
            Self::Buffer { buffer, offset } => {
                writer.u8(1);
                writer.u32(buffer.raw());
                writer.u64(*offset);
            }
        }
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        match reader.u8()? {
            0 => Ok(Self::Range {
                location: reader.u32()?,
                length: reader.u32()?,
            }),
            1 => Ok(Self::Buffer {
                buffer: ObjectId::from_raw(reader.u32()?),
                offset: reader.u64()?,
            }),
            value => Err(super::pipeline::unknown_tag("metal indirect range", value)),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    BeginRenderPass(RenderPassDesc),
    BeginCompute,
    BeginBlit,
    EndEncoding,
    SetRenderPipelineState(Option<ObjectId>),
    SetComputePipelineState(Option<ObjectId>),
    SetVertexBuffer {
        index: u32,
        resource: Option<ObjectId>,
        offset: u64,
    },
    SetFragmentBuffer {
        index: u32,
        resource: Option<ObjectId>,
        offset: u64,
    },
    SetVertexBytes {
        index: u32,
        data: Vec<u8>,
    },
    SetFragmentBytes {
        index: u32,
        data: Vec<u8>,
    },
    SetVertexTexture {
        index: u32,
        texture: Option<ObjectId>,
    },
    SetFragmentTexture {
        index: u32,
        texture: Option<ObjectId>,
    },
    SetVertexSampler {
        index: u32,
        sampler: Option<ObjectId>,
    },
    SetFragmentSampler {
        index: u32,
        sampler: Option<ObjectId>,
    },
    SetComputeBuffer {
        index: u32,
        resource: Option<ObjectId>,
        offset: u64,
    },
    SetComputeBytes {
        index: u32,
        data: Vec<u8>,
    },
    SetComputeTexture {
        index: u32,
        texture: Option<ObjectId>,
    },
    SetComputeSampler {
        index: u32,
        sampler: Option<ObjectId>,
    },
    SetViewport(Viewport),
    SetScissorRect(ScissorRect),
    SetDepthStencilState(Option<ObjectId>),
    SetBlendColor([f32; 4]),
    SetCullMode(u32),
    SetFrontFacingWinding(u32),
    SetTriangleFillMode(u32),
    DrawPrimitives(DrawArguments),
    DrawIndexedPrimitives(DrawIndexedArguments),
    DispatchThreadgroups {
        groups: [u32; 3],
        threads_per_threadgroup: [u32; 3],
    },
    DispatchThreads {
        threads: [u32; 3],
        threads_per_threadgroup: [u32; 3],
    },
    CopyBufferToBuffer {
        source: ObjectId,
        source_offset: u64,
        destination: ObjectId,
        destination_offset: u64,
        size: u64,
    },
    FillBuffer {
        buffer: ObjectId,
        location: u64,
        length: u64,
        value: u8,
    },
    DrawPrimitivesIndirect {
        primitive_type: u32,
        indirect_buffer: ObjectId,
        indirect_buffer_offset: u64,
    },
    DrawIndexedPrimitivesIndirect {
        primitive_type: u32,
        index_type: u32,
        index_buffer: Option<ObjectId>,
        index_buffer_offset: u64,
        indirect_buffer: ObjectId,
        indirect_buffer_offset: u64,
    },
    DispatchThreadgroupsIndirect {
        indirect_buffer: ObjectId,
        indirect_buffer_offset: u64,
        threads_per_threadgroup: [u32; 3],
    },
    ExecuteIndirect {
        buffer: ObjectId,
        range: IndirectRange,
    },
    SetRenderArgumentTable {
        stages: u32,
        table: ObjectId,
    },
    SetComputeArgumentTable(Option<ObjectId>),
    SetArgumentTableState {
        table: ObjectId,
        state: ArgumentTableState,
    },
    SetDepthBias {
        depth_bias: f32,
        slope_scale: f32,
        clamp: f32,
    },
    SetDepthClipMode(u32),
    SetStencilReferenceValue(u32),
    SetStencilFrontBackReferenceValue {
        front: u32,
        back: u32,
    },
    SetVisibilityResultMode {
        mode: u32,
        offset: u64,
    },
    DrawMeshThreadgroups {
        threadgroups: [u32; 3],
        threads_per_object: [u32; 3],
        threads_per_mesh: [u32; 3],
    },
    DrawMeshThreads {
        threads: [u32; 3],
        threads_per_object: [u32; 3],
        threads_per_mesh: [u32; 3],
    },
    DrawMeshThreadgroupsIndirect {
        indirect_buffer: ObjectId,
        indirect_buffer_offset: u64,
        threads_per_object: [u32; 3],
        threads_per_mesh: [u32; 3],
    },
    DispatchThreadsPerTile {
        threads_per_tile: [u32; 3],
    },
    DispatchThreadsIndirect {
        indirect_buffer: ObjectId,
        indirect_buffer_offset: u64,
    },
    SetThreadgroupMemoryLength {
        length: u64,
        index: u32,
    },
    BeginAccelerationStructure,
    BuildAccelerationStructure {
        destination: ObjectId,
        descriptor: AccelerationStructureDescriptor,
        scratch_buffer: ObjectId,
        scratch_offset: u64,
    },
    RefitAccelerationStructure {
        source: ObjectId,
        descriptor: AccelerationStructureDescriptor,
        destination: Option<ObjectId>,
        scratch_buffer: Option<ObjectId>,
        scratch_offset: u64,
        options: Option<u64>,
    },
    CopyAccelerationStructure {
        source: ObjectId,
        destination: ObjectId,
    },
    CopyAndCompactAccelerationStructure {
        source: ObjectId,
        destination: ObjectId,
    },
    WriteCompactedAccelerationStructureSize {
        acceleration_structure: ObjectId,
        buffer: ObjectId,
        offset: u64,
        size_data_type: Option<u64>,
    },
    SetObjectBuffer {
        index: u32,
        resource: Option<ObjectId>,
        offset: u64,
    },
    SetMeshBuffer {
        index: u32,
        resource: Option<ObjectId>,
        offset: u64,
    },
    SetTileBuffer {
        index: u32,
        resource: Option<ObjectId>,
        offset: u64,
    },
    SetObjectBytes {
        index: u32,
        data: Vec<u8>,
    },
    SetMeshBytes {
        index: u32,
        data: Vec<u8>,
    },
    SetTileBytes {
        index: u32,
        data: Vec<u8>,
    },
    SetObjectTexture {
        index: u32,
        texture: Option<ObjectId>,
    },
    SetMeshTexture {
        index: u32,
        texture: Option<ObjectId>,
    },
    SetTileTexture {
        index: u32,
        texture: Option<ObjectId>,
    },
    SetObjectSampler {
        index: u32,
        sampler: Option<ObjectId>,
    },
    SetMeshSampler {
        index: u32,
        sampler: Option<ObjectId>,
    },
    SetTileSampler {
        index: u32,
        sampler: Option<ObjectId>,
    },
    SetObjectThreadgroupMemoryLength {
        length: u64,
        index: u32,
    },
    SetRenderThreadgroupMemoryLength {
        length: u64,
        offset: u64,
        index: u32,
    },
    DrawPatches(PatchDrawArguments),
    DrawIndexedPatches(IndexedPatchDrawArguments),
    SetTessellationFactorScale(f32),
    PushDebugGroup {
        label: String,
    },
    PopDebugGroup,
    SetRenderAccelerationStructure {
        stage: u32,
        index: u32,
        acceleration_structure: Option<ObjectId>,
    },
    SetRenderVisibleFunctionTable {
        stage: u32,
        index: u32,
        table: Option<ObjectId>,
    },
    SetRenderIntersectionFunctionTable {
        stage: u32,
        index: u32,
        table: Option<ObjectId>,
    },
    SetComputeAccelerationStructure {
        index: u32,
        acceleration_structure: Option<ObjectId>,
    },
    SetComputeVisibleFunctionTable {
        index: u32,
        table: Option<ObjectId>,
    },
    SetComputeIntersectionFunctionTable {
        index: u32,
        table: Option<ObjectId>,
    },
    BeginMachineLearning,
    SetMachineLearningPipelineState(Option<ObjectId>),
    SetMachineLearningArgumentTable(Option<ObjectId>),
    DispatchNetwork {
        intermediates_heap: ObjectId,
    },
    CopyTensor {
        source: ObjectId,
        source_origin: Vec<u64>,
        source_dimensions: Vec<u64>,
        destination: ObjectId,
        destination_origin: Vec<u64>,
        destination_dimensions: Vec<u64>,
    },
    SetColorAttachmentMap(Option<ColorAttachmentMapping>),
    SetColorStoreAction {
        action: u32,
        index: u32,
    },
    SetDepthStoreAction(u32),
    SetStencilStoreAction(u32),
    Barrier(Barrier),
    MemoryBarrier(MemoryBarrier),
    UpdateFence {
        fence: ObjectId,
        stages: Option<u64>,
    },
    WaitForFence {
        fence: ObjectId,
        stages: Option<u64>,
    },
    SignalEvent {
        event: ObjectId,
        value: u64,
    },
    WaitEvent {
        event: ObjectId,
        value: u64,
    },
    CopyTextureToTexture {
        source: ObjectId,
        source_slice: u32,
        source_level: u32,
        source_origin: [u32; 3],
        source_size: [u32; 3],
        destination: ObjectId,
        destination_slice: u32,
        destination_level: u32,
        destination_origin: [u32; 3],
    },
    CopyTextureToBuffer {
        source: ObjectId,
        source_slice: u32,
        source_level: u32,
        source_origin: [u32; 3],
        source_size: [u32; 3],
        destination: ObjectId,
        destination_offset: u64,
        destination_bytes_per_row: u64,
        destination_bytes_per_image: u64,
        options: u64,
    },
    CopyBufferToTexture {
        source: ObjectId,
        source_offset: u64,
        source_bytes_per_row: u64,
        source_bytes_per_image: u64,
        source_size: [u32; 3],
        destination: ObjectId,
        destination_slice: u32,
        destination_level: u32,
        destination_origin: [u32; 3],
        options: u64,
    },
    CopyTextureWhole {
        source: ObjectId,
        destination: ObjectId,
    },
    CopyTextureSlices {
        source: ObjectId,
        source_slice: u32,
        source_level: u32,
        destination: ObjectId,
        destination_slice: u32,
        destination_level: u32,
        slice_count: u32,
        level_count: u32,
    },
    GenerateMipmaps {
        texture: ObjectId,
    },
}

fn put_bytes(writer: &mut Writer, data: &[u8]) -> Result<()> {
    writer.count(data.len())?;
    writer.bytes(data);
    Ok(())
}

fn put_vec3(writer: &mut Writer, values: [u32; 3]) {
    for value in values {
        writer.u32(value);
    }
}

fn get_vec3(reader: &mut Reader<'_>) -> Result<[u32; 3]> {
    Ok([reader.u32()?, reader.u32()?, reader.u32()?])
}

impl Command {
    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        match self {
            Self::BeginRenderPass(desc) => {
                writer.u8(0);
                desc.encode(writer)?;
            }
            Self::BeginCompute => writer.u8(1),
            Self::BeginBlit => writer.u8(2),
            Self::EndEncoding => writer.u8(3),
            Self::SetRenderPipelineState(pipeline) => {
                writer.u8(4);
                encode_option_object(writer, *pipeline);
            }
            Self::SetComputePipelineState(pipeline) => {
                writer.u8(5);
                encode_option_object(writer, *pipeline);
            }
            Self::SetVertexBuffer {
                index,
                resource,
                offset,
            } => {
                writer.u8(6);
                writer.u32(*index);
                encode_option_object(writer, *resource);
                writer.u64(*offset);
            }
            Self::SetFragmentBuffer {
                index,
                resource,
                offset,
            } => {
                writer.u8(7);
                writer.u32(*index);
                encode_option_object(writer, *resource);
                writer.u64(*offset);
            }
            Self::SetVertexBytes { index, data } => {
                writer.u8(8);
                writer.u32(*index);
                put_bytes(writer, data)?;
            }
            Self::SetFragmentBytes { index, data } => {
                writer.u8(9);
                writer.u32(*index);
                put_bytes(writer, data)?;
            }
            Self::SetVertexTexture { index, texture } => {
                writer.u8(10);
                writer.u32(*index);
                encode_option_object(writer, *texture);
            }
            Self::SetFragmentTexture { index, texture } => {
                writer.u8(11);
                writer.u32(*index);
                encode_option_object(writer, *texture);
            }
            Self::SetVertexSampler { index, sampler } => {
                writer.u8(12);
                writer.u32(*index);
                encode_option_object(writer, *sampler);
            }
            Self::SetFragmentSampler { index, sampler } => {
                writer.u8(13);
                writer.u32(*index);
                encode_option_object(writer, *sampler);
            }
            Self::SetComputeBuffer {
                index,
                resource,
                offset,
            } => {
                writer.u8(14);
                writer.u32(*index);
                encode_option_object(writer, *resource);
                writer.u64(*offset);
            }
            Self::SetComputeBytes { index, data } => {
                writer.u8(15);
                writer.u32(*index);
                put_bytes(writer, data)?;
            }
            Self::SetComputeTexture { index, texture } => {
                writer.u8(16);
                writer.u32(*index);
                encode_option_object(writer, *texture);
            }
            Self::SetComputeSampler { index, sampler } => {
                writer.u8(17);
                writer.u32(*index);
                encode_option_object(writer, *sampler);
            }
            Self::SetViewport(viewport) => {
                writer.u8(18);
                viewport.encode(writer);
            }
            Self::SetScissorRect(rect) => {
                writer.u8(19);
                rect.encode(writer);
            }
            Self::SetDepthStencilState(state) => {
                writer.u8(20);
                encode_option_object(writer, *state);
            }
            Self::SetBlendColor(color) => {
                writer.u8(21);
                for component in color {
                    writer.f32(*component);
                }
            }
            Self::SetCullMode(mode) => {
                writer.u8(22);
                writer.u32(*mode);
            }
            Self::SetFrontFacingWinding(winding) => {
                writer.u8(23);
                writer.u32(*winding);
            }
            Self::SetTriangleFillMode(mode) => {
                writer.u8(24);
                writer.u32(*mode);
            }
            Self::DrawPrimitives(draw) => {
                writer.u8(25);
                writer.u32(draw.primitive_type);
                writer.u32(draw.vertex_start);
                writer.u32(draw.vertex_count);
                writer.u32(draw.instance_count);
                writer.u32(draw.base_instance);
            }
            Self::DrawIndexedPrimitives(draw) => {
                writer.u8(26);
                writer.u32(draw.primitive_type);
                writer.u32(draw.index_count);
                writer.u32(draw.index_type);
                encode_option_object(writer, draw.index_buffer);
                writer.u64(draw.index_buffer_offset);
                writer.u32(draw.instance_count);
                writer.i32(draw.base_vertex);
                writer.u32(draw.base_instance);
            }
            Self::DispatchThreadgroups {
                groups,
                threads_per_threadgroup,
            } => {
                writer.u8(27);
                for value in groups {
                    writer.u32(*value);
                }
                for value in threads_per_threadgroup {
                    writer.u32(*value);
                }
            }
            Self::DispatchThreads {
                threads,
                threads_per_threadgroup,
            } => {
                writer.u8(28);
                for value in threads {
                    writer.u32(*value);
                }
                for value in threads_per_threadgroup {
                    writer.u32(*value);
                }
            }
            Self::CopyBufferToBuffer {
                source,
                source_offset,
                destination,
                destination_offset,
                size,
            } => {
                writer.u8(29);
                writer.u32(source.raw());
                writer.u64(*source_offset);
                writer.u32(destination.raw());
                writer.u64(*destination_offset);
                writer.u64(*size);
            }
            Self::FillBuffer {
                buffer,
                location,
                length,
                value,
            } => {
                writer.u8(30);
                writer.u32(buffer.raw());
                writer.u64(*location);
                writer.u64(*length);
                writer.u8(*value);
            }
            Self::DrawPrimitivesIndirect {
                primitive_type,
                indirect_buffer,
                indirect_buffer_offset,
            } => {
                writer.u8(31);
                writer.u32(*primitive_type);
                writer.u32(indirect_buffer.raw());
                writer.u64(*indirect_buffer_offset);
            }
            Self::DrawIndexedPrimitivesIndirect {
                primitive_type,
                index_type,
                index_buffer,
                index_buffer_offset,
                indirect_buffer,
                indirect_buffer_offset,
            } => {
                writer.u8(32);
                writer.u32(*primitive_type);
                writer.u32(*index_type);
                encode_option_object(writer, *index_buffer);
                writer.u64(*index_buffer_offset);
                writer.u32(indirect_buffer.raw());
                writer.u64(*indirect_buffer_offset);
            }
            Self::DispatchThreadgroupsIndirect {
                indirect_buffer,
                indirect_buffer_offset,
                threads_per_threadgroup,
            } => {
                writer.u8(33);
                writer.u32(indirect_buffer.raw());
                writer.u64(*indirect_buffer_offset);
                for value in threads_per_threadgroup {
                    writer.u32(*value);
                }
            }
            Self::ExecuteIndirect { buffer, range } => {
                writer.u8(34);
                writer.u32(buffer.raw());
                range.encode(writer);
            }
            Self::SetRenderArgumentTable { stages, table } => {
                writer.u8(35);
                writer.u32(*stages);
                writer.u32(table.raw());
            }
            Self::SetComputeArgumentTable(table) => {
                writer.u8(36);
                encode_option_object(writer, *table);
            }
            Self::SetArgumentTableState { table, state } => {
                writer.u8(37);
                writer.u32(table.raw());
                state.encode(writer)?;
            }
            Self::SetDepthBias {
                depth_bias,
                slope_scale,
                clamp,
            } => {
                writer.u8(38);
                writer.f32(*depth_bias);
                writer.f32(*slope_scale);
                writer.f32(*clamp);
            }
            Self::SetDepthClipMode(mode) => {
                writer.u8(39);
                writer.u32(*mode);
            }
            Self::SetStencilReferenceValue(value) => {
                writer.u8(40);
                writer.u32(*value);
            }
            Self::SetStencilFrontBackReferenceValue { front, back } => {
                writer.u8(41);
                writer.u32(*front);
                writer.u32(*back);
            }
            Self::SetVisibilityResultMode { mode, offset } => {
                writer.u8(42);
                writer.u32(*mode);
                writer.u64(*offset);
            }
            Self::DrawMeshThreadgroups {
                threadgroups,
                threads_per_object,
                threads_per_mesh,
            } => {
                writer.u8(43);
                for values in [threadgroups, threads_per_object, threads_per_mesh] {
                    for value in values {
                        writer.u32(*value);
                    }
                }
            }
            Self::DrawMeshThreads {
                threads,
                threads_per_object,
                threads_per_mesh,
            } => {
                writer.u8(44);
                for values in [threads, threads_per_object, threads_per_mesh] {
                    for value in values {
                        writer.u32(*value);
                    }
                }
            }
            Self::DrawMeshThreadgroupsIndirect {
                indirect_buffer,
                indirect_buffer_offset,
                threads_per_object,
                threads_per_mesh,
            } => {
                writer.u8(45);
                writer.u32(indirect_buffer.raw());
                writer.u64(*indirect_buffer_offset);
                for values in [threads_per_object, threads_per_mesh] {
                    for value in values {
                        writer.u32(*value);
                    }
                }
            }
            Self::DispatchThreadsPerTile { threads_per_tile } => {
                writer.u8(46);
                for value in threads_per_tile {
                    writer.u32(*value);
                }
            }
            Self::DispatchThreadsIndirect {
                indirect_buffer,
                indirect_buffer_offset,
            } => {
                writer.u8(47);
                writer.u32(indirect_buffer.raw());
                writer.u64(*indirect_buffer_offset);
            }
            Self::SetThreadgroupMemoryLength { length, index } => {
                writer.u8(48);
                writer.u64(*length);
                writer.u32(*index);
            }
            Self::BeginAccelerationStructure => writer.u8(49),
            Self::BuildAccelerationStructure {
                destination,
                descriptor,
                scratch_buffer,
                scratch_offset,
            } => {
                writer.u8(50);
                writer.u32(destination.raw());
                descriptor.encode(writer)?;
                writer.u32(scratch_buffer.raw());
                writer.u64(*scratch_offset);
            }
            Self::RefitAccelerationStructure {
                source,
                descriptor,
                destination,
                scratch_buffer,
                scratch_offset,
                options,
            } => {
                writer.u8(51);
                writer.u32(source.raw());
                descriptor.encode(writer)?;
                encode_option_object(writer, *destination);
                encode_option_object(writer, *scratch_buffer);
                writer.u64(*scratch_offset);
                encode_optional_u64(writer, *options)?;
            }
            Self::CopyAccelerationStructure {
                source,
                destination,
            } => {
                writer.u8(52);
                writer.u32(source.raw());
                writer.u32(destination.raw());
            }
            Self::CopyAndCompactAccelerationStructure {
                source,
                destination,
            } => {
                writer.u8(53);
                writer.u32(source.raw());
                writer.u32(destination.raw());
            }
            Self::WriteCompactedAccelerationStructureSize {
                acceleration_structure,
                buffer,
                offset,
                size_data_type,
            } => {
                writer.u8(54);
                writer.u32(acceleration_structure.raw());
                writer.u32(buffer.raw());
                writer.u64(*offset);
                encode_optional_u64(writer, *size_data_type)?;
            }
            Self::SetObjectBuffer {
                index,
                resource,
                offset,
            } => {
                writer.u8(55);
                writer.u32(*index);
                encode_option_object(writer, *resource);
                writer.u64(*offset);
            }
            Self::SetMeshBuffer {
                index,
                resource,
                offset,
            } => {
                writer.u8(56);
                writer.u32(*index);
                encode_option_object(writer, *resource);
                writer.u64(*offset);
            }
            Self::SetTileBuffer {
                index,
                resource,
                offset,
            } => {
                writer.u8(57);
                writer.u32(*index);
                encode_option_object(writer, *resource);
                writer.u64(*offset);
            }
            Self::SetObjectBytes { index, data } => {
                writer.u8(58);
                writer.u32(*index);
                put_bytes(writer, data)?;
            }
            Self::SetMeshBytes { index, data } => {
                writer.u8(59);
                writer.u32(*index);
                put_bytes(writer, data)?;
            }
            Self::SetTileBytes { index, data } => {
                writer.u8(60);
                writer.u32(*index);
                put_bytes(writer, data)?;
            }
            Self::SetObjectTexture { index, texture } => {
                writer.u8(61);
                writer.u32(*index);
                encode_option_object(writer, *texture);
            }
            Self::SetMeshTexture { index, texture } => {
                writer.u8(62);
                writer.u32(*index);
                encode_option_object(writer, *texture);
            }
            Self::SetTileTexture { index, texture } => {
                writer.u8(63);
                writer.u32(*index);
                encode_option_object(writer, *texture);
            }
            Self::SetObjectSampler { index, sampler } => {
                writer.u8(64);
                writer.u32(*index);
                encode_option_object(writer, *sampler);
            }
            Self::SetMeshSampler { index, sampler } => {
                writer.u8(65);
                writer.u32(*index);
                encode_option_object(writer, *sampler);
            }
            Self::SetTileSampler { index, sampler } => {
                writer.u8(66);
                writer.u32(*index);
                encode_option_object(writer, *sampler);
            }
            Self::SetObjectThreadgroupMemoryLength { length, index } => {
                writer.u8(67);
                writer.u64(*length);
                writer.u32(*index);
            }
            Self::SetRenderThreadgroupMemoryLength {
                length,
                offset,
                index,
            } => {
                writer.u8(68);
                writer.u64(*length);
                writer.u64(*offset);
                writer.u32(*index);
            }
            Self::DrawPatches(draw) => {
                writer.u8(69);
                writer.u32(draw.control_points);
                writer.u32(draw.patch_start);
                writer.u32(draw.patch_count);
                encode_option_object(writer, draw.patch_index_buffer);
                writer.u64(draw.patch_index_buffer_offset);
                writer.u32(draw.instance_count);
                writer.u32(draw.base_instance);
                writer.u32(draw.tessellation_factor_buffer.raw());
                writer.u64(draw.tessellation_factor_buffer_offset);
                writer.u64(draw.tessellation_factor_buffer_instance_stride);
            }
            Self::DrawIndexedPatches(draw) => {
                writer.u8(70);
                writer.u32(draw.control_points);
                writer.u32(draw.patch_start);
                writer.u32(draw.patch_count);
                encode_option_object(writer, draw.patch_index_buffer);
                writer.u64(draw.patch_index_buffer_offset);
                writer.u32(draw.control_point_index_buffer.raw());
                writer.u64(draw.control_point_index_buffer_offset);
                writer.u32(draw.instance_count);
                writer.u32(draw.base_instance);
                writer.u32(draw.tessellation_factor_buffer.raw());
                writer.u64(draw.tessellation_factor_buffer_offset);
                writer.u64(draw.tessellation_factor_buffer_instance_stride);
            }
            Self::SetTessellationFactorScale(scale) => {
                writer.u8(71);
                writer.u32(scale.to_bits());
            }
            Self::PushDebugGroup { label } => {
                writer.u8(72);
                writer.string(label)?;
            }
            Self::PopDebugGroup => writer.u8(73),
            Self::SetRenderAccelerationStructure {
                stage,
                index,
                acceleration_structure,
            } => {
                writer.u8(74);
                writer.u32(*stage);
                writer.u32(*index);
                encode_option_object(writer, *acceleration_structure);
            }
            Self::SetRenderVisibleFunctionTable {
                stage,
                index,
                table,
            } => {
                writer.u8(75);
                writer.u32(*stage);
                writer.u32(*index);
                encode_option_object(writer, *table);
            }
            Self::SetRenderIntersectionFunctionTable {
                stage,
                index,
                table,
            } => {
                writer.u8(76);
                writer.u32(*stage);
                writer.u32(*index);
                encode_option_object(writer, *table);
            }
            Self::SetComputeAccelerationStructure {
                index,
                acceleration_structure,
            } => {
                writer.u8(77);
                writer.u32(*index);
                encode_option_object(writer, *acceleration_structure);
            }
            Self::SetComputeVisibleFunctionTable { index, table } => {
                writer.u8(78);
                writer.u32(*index);
                encode_option_object(writer, *table);
            }
            Self::SetComputeIntersectionFunctionTable { index, table } => {
                writer.u8(79);
                writer.u32(*index);
                encode_option_object(writer, *table);
            }
            Self::BeginMachineLearning => writer.u8(80),
            Self::SetMachineLearningPipelineState(pipeline) => {
                writer.u8(81);
                encode_option_object(writer, *pipeline);
            }
            Self::SetMachineLearningArgumentTable(table) => {
                writer.u8(82);
                encode_option_object(writer, *table);
            }
            Self::DispatchNetwork { intermediates_heap } => {
                writer.u8(83);
                writer.u32(intermediates_heap.raw());
            }
            Self::CopyTensor {
                source,
                source_origin,
                source_dimensions,
                destination,
                destination_origin,
                destination_dimensions,
            } => {
                writer.u8(84);
                writer.u32(source.raw());
                put_rank_values(writer, source_origin)?;
                put_rank_values(writer, source_dimensions)?;
                writer.u32(destination.raw());
                put_rank_values(writer, destination_origin)?;
                put_rank_values(writer, destination_dimensions)?;
            }
            Self::SetColorAttachmentMap(mapping) => {
                writer.u8(85);
                match mapping {
                    Some(mapping) => {
                        writer.bool(true);
                        mapping.encode(writer);
                    }
                    None => writer.bool(false),
                }
            }
            Self::SetColorStoreAction { action, index } => {
                writer.u8(86);
                writer.u32(*action);
                writer.u32(*index);
            }
            Self::SetDepthStoreAction(action) => {
                writer.u8(87);
                writer.u32(*action);
            }
            Self::SetStencilStoreAction(action) => {
                writer.u8(88);
                writer.u32(*action);
            }
            Self::Barrier(barrier) => {
                writer.u8(89);
                barrier.encode(writer);
            }
            Self::CopyTextureToTexture {
                source,
                source_slice,
                source_level,
                source_origin,
                source_size,
                destination,
                destination_slice,
                destination_level,
                destination_origin,
            } => {
                writer.u8(90);
                writer.u32(source.raw());
                writer.u32(*source_slice);
                writer.u32(*source_level);
                put_vec3(writer, *source_origin);
                put_vec3(writer, *source_size);
                writer.u32(destination.raw());
                writer.u32(*destination_slice);
                writer.u32(*destination_level);
                put_vec3(writer, *destination_origin);
            }
            Self::CopyTextureToBuffer {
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
            } => {
                writer.u8(91);
                writer.u32(source.raw());
                writer.u32(*source_slice);
                writer.u32(*source_level);
                put_vec3(writer, *source_origin);
                put_vec3(writer, *source_size);
                writer.u32(destination.raw());
                writer.u64(*destination_offset);
                writer.u64(*destination_bytes_per_row);
                writer.u64(*destination_bytes_per_image);
                writer.u64(*options);
            }
            Self::CopyBufferToTexture {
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
            } => {
                writer.u8(92);
                writer.u32(source.raw());
                writer.u64(*source_offset);
                writer.u64(*source_bytes_per_row);
                writer.u64(*source_bytes_per_image);
                put_vec3(writer, *source_size);
                writer.u32(destination.raw());
                writer.u32(*destination_slice);
                writer.u32(*destination_level);
                put_vec3(writer, *destination_origin);
                writer.u64(*options);
            }
            Self::CopyTextureWhole {
                source,
                destination,
            } => {
                writer.u8(93);
                writer.u32(source.raw());
                writer.u32(destination.raw());
            }
            Self::CopyTextureSlices {
                source,
                source_slice,
                source_level,
                destination,
                destination_slice,
                destination_level,
                slice_count,
                level_count,
            } => {
                writer.u8(94);
                writer.u32(source.raw());
                writer.u32(*source_slice);
                writer.u32(*source_level);
                writer.u32(destination.raw());
                writer.u32(*destination_slice);
                writer.u32(*destination_level);
                writer.u32(*slice_count);
                writer.u32(*level_count);
            }
            Self::GenerateMipmaps { texture } => {
                writer.u8(95);
                writer.u32(texture.raw());
            }
            Self::MemoryBarrier(barrier) => {
                writer.u8(96);
                barrier.encode(writer)?;
            }
            Self::UpdateFence { fence, stages } => {
                writer.u8(97);
                writer.u32(fence.raw());
                encode_optional_u64(writer, *stages)?;
            }
            Self::WaitForFence { fence, stages } => {
                writer.u8(98);
                writer.u32(fence.raw());
                encode_optional_u64(writer, *stages)?;
            }
            Self::SignalEvent { event, value } => {
                writer.u8(99);
                writer.u32(event.raw());
                writer.u64(*value);
            }
            Self::WaitEvent { event, value } => {
                writer.u8(100);
                writer.u32(event.raw());
                writer.u64(*value);
            }
        }
        Ok(())
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let tag = reader.u8()?;
        let command = match tag {
            0 => Self::BeginRenderPass(RenderPassDesc::decode(reader)?),
            1 => Self::BeginCompute,
            2 => Self::BeginBlit,
            3 => Self::EndEncoding,
            4 => Self::SetRenderPipelineState(decode_option_object(reader)?),
            5 => Self::SetComputePipelineState(decode_option_object(reader)?),
            6 => Self::SetVertexBuffer {
                index: reader.u32()?,
                resource: decode_option_object(reader)?,
                offset: reader.u64()?,
            },
            7 => Self::SetFragmentBuffer {
                index: reader.u32()?,
                resource: decode_option_object(reader)?,
                offset: reader.u64()?,
            },
            8 => Self::SetVertexBytes {
                index: reader.u32()?,
                data: reader.bytes()?,
            },
            9 => Self::SetFragmentBytes {
                index: reader.u32()?,
                data: reader.bytes()?,
            },
            10 => Self::SetVertexTexture {
                index: reader.u32()?,
                texture: decode_option_object(reader)?,
            },
            11 => Self::SetFragmentTexture {
                index: reader.u32()?,
                texture: decode_option_object(reader)?,
            },
            12 => Self::SetVertexSampler {
                index: reader.u32()?,
                sampler: decode_option_object(reader)?,
            },
            13 => Self::SetFragmentSampler {
                index: reader.u32()?,
                sampler: decode_option_object(reader)?,
            },
            14 => Self::SetComputeBuffer {
                index: reader.u32()?,
                resource: decode_option_object(reader)?,
                offset: reader.u64()?,
            },
            15 => Self::SetComputeBytes {
                index: reader.u32()?,
                data: reader.bytes()?,
            },
            16 => Self::SetComputeTexture {
                index: reader.u32()?,
                texture: decode_option_object(reader)?,
            },
            17 => Self::SetComputeSampler {
                index: reader.u32()?,
                sampler: decode_option_object(reader)?,
            },
            18 => Self::SetViewport(Viewport::decode(reader)?),
            19 => Self::SetScissorRect(ScissorRect::decode(reader)?),
            20 => Self::SetDepthStencilState(decode_option_object(reader)?),
            21 => Self::SetBlendColor([reader.f32()?, reader.f32()?, reader.f32()?, reader.f32()?]),
            22 => Self::SetCullMode(reader.u32()?),
            23 => Self::SetFrontFacingWinding(reader.u32()?),
            24 => Self::SetTriangleFillMode(reader.u32()?),
            25 => Self::DrawPrimitives(DrawArguments {
                primitive_type: reader.u32()?,
                vertex_start: reader.u32()?,
                vertex_count: reader.u32()?,
                instance_count: reader.u32()?,
                base_instance: reader.u32()?,
            }),
            26 => Self::DrawIndexedPrimitives(DrawIndexedArguments {
                primitive_type: reader.u32()?,
                index_count: reader.u32()?,
                index_type: reader.u32()?,
                index_buffer: decode_option_object(reader)?,
                index_buffer_offset: reader.u64()?,
                instance_count: reader.u32()?,
                base_vertex: reader.i32()?,
                base_instance: reader.u32()?,
            }),
            27 => Self::DispatchThreadgroups {
                groups: [reader.u32()?, reader.u32()?, reader.u32()?],
                threads_per_threadgroup: [reader.u32()?, reader.u32()?, reader.u32()?],
            },
            28 => Self::DispatchThreads {
                threads: [reader.u32()?, reader.u32()?, reader.u32()?],
                threads_per_threadgroup: [reader.u32()?, reader.u32()?, reader.u32()?],
            },
            29 => Self::CopyBufferToBuffer {
                source: ObjectId::from_raw(reader.u32()?),
                source_offset: reader.u64()?,
                destination: ObjectId::from_raw(reader.u32()?),
                destination_offset: reader.u64()?,
                size: reader.u64()?,
            },
            30 => Self::FillBuffer {
                buffer: ObjectId::from_raw(reader.u32()?),
                location: reader.u64()?,
                length: reader.u64()?,
                value: reader.u8()?,
            },
            31 => Self::DrawPrimitivesIndirect {
                primitive_type: reader.u32()?,
                indirect_buffer: ObjectId::from_raw(reader.u32()?),
                indirect_buffer_offset: reader.u64()?,
            },
            32 => Self::DrawIndexedPrimitivesIndirect {
                primitive_type: reader.u32()?,
                index_type: reader.u32()?,
                index_buffer: decode_option_object(reader)?,
                index_buffer_offset: reader.u64()?,
                indirect_buffer: ObjectId::from_raw(reader.u32()?),
                indirect_buffer_offset: reader.u64()?,
            },
            33 => Self::DispatchThreadgroupsIndirect {
                indirect_buffer: ObjectId::from_raw(reader.u32()?),
                indirect_buffer_offset: reader.u64()?,
                threads_per_threadgroup: [reader.u32()?, reader.u32()?, reader.u32()?],
            },
            34 => Self::ExecuteIndirect {
                buffer: ObjectId::from_raw(reader.u32()?),
                range: IndirectRange::decode(reader)?,
            },
            35 => Self::SetRenderArgumentTable {
                stages: reader.u32()?,
                table: ObjectId::from_raw(reader.u32()?),
            },
            36 => Self::SetComputeArgumentTable(decode_option_object(reader)?),
            37 => Self::SetArgumentTableState {
                table: ObjectId::from_raw(reader.u32()?),
                state: ArgumentTableState::decode(reader)?,
            },
            38 => Self::SetDepthBias {
                depth_bias: reader.f32()?,
                slope_scale: reader.f32()?,
                clamp: reader.f32()?,
            },
            39 => Self::SetDepthClipMode(reader.u32()?),
            40 => Self::SetStencilReferenceValue(reader.u32()?),
            41 => Self::SetStencilFrontBackReferenceValue {
                front: reader.u32()?,
                back: reader.u32()?,
            },
            42 => Self::SetVisibilityResultMode {
                mode: reader.u32()?,
                offset: reader.u64()?,
            },
            43 => Self::DrawMeshThreadgroups {
                threadgroups: [reader.u32()?, reader.u32()?, reader.u32()?],
                threads_per_object: [reader.u32()?, reader.u32()?, reader.u32()?],
                threads_per_mesh: [reader.u32()?, reader.u32()?, reader.u32()?],
            },
            44 => Self::DrawMeshThreads {
                threads: [reader.u32()?, reader.u32()?, reader.u32()?],
                threads_per_object: [reader.u32()?, reader.u32()?, reader.u32()?],
                threads_per_mesh: [reader.u32()?, reader.u32()?, reader.u32()?],
            },
            45 => Self::DrawMeshThreadgroupsIndirect {
                indirect_buffer: ObjectId::from_raw(reader.u32()?),
                indirect_buffer_offset: reader.u64()?,
                threads_per_object: [reader.u32()?, reader.u32()?, reader.u32()?],
                threads_per_mesh: [reader.u32()?, reader.u32()?, reader.u32()?],
            },
            46 => Self::DispatchThreadsPerTile {
                threads_per_tile: [reader.u32()?, reader.u32()?, reader.u32()?],
            },
            47 => Self::DispatchThreadsIndirect {
                indirect_buffer: ObjectId::from_raw(reader.u32()?),
                indirect_buffer_offset: reader.u64()?,
            },
            48 => Self::SetThreadgroupMemoryLength {
                length: reader.u64()?,
                index: reader.u32()?,
            },
            49 => Self::BeginAccelerationStructure,
            50 => Self::BuildAccelerationStructure {
                destination: ObjectId::from_raw(reader.u32()?),
                descriptor: AccelerationStructureDescriptor::decode(reader)?,
                scratch_buffer: ObjectId::from_raw(reader.u32()?),
                scratch_offset: reader.u64()?,
            },
            51 => Self::RefitAccelerationStructure {
                source: ObjectId::from_raw(reader.u32()?),
                descriptor: AccelerationStructureDescriptor::decode(reader)?,
                destination: decode_option_object(reader)?,
                scratch_buffer: decode_option_object(reader)?,
                scratch_offset: reader.u64()?,
                options: decode_optional_u64(reader)?,
            },
            52 => Self::CopyAccelerationStructure {
                source: ObjectId::from_raw(reader.u32()?),
                destination: ObjectId::from_raw(reader.u32()?),
            },
            53 => Self::CopyAndCompactAccelerationStructure {
                source: ObjectId::from_raw(reader.u32()?),
                destination: ObjectId::from_raw(reader.u32()?),
            },
            54 => Self::WriteCompactedAccelerationStructureSize {
                acceleration_structure: ObjectId::from_raw(reader.u32()?),
                buffer: ObjectId::from_raw(reader.u32()?),
                offset: reader.u64()?,
                size_data_type: decode_optional_u64(reader)?,
            },
            55 => Self::SetObjectBuffer {
                index: reader.u32()?,
                resource: decode_option_object(reader)?,
                offset: reader.u64()?,
            },
            56 => Self::SetMeshBuffer {
                index: reader.u32()?,
                resource: decode_option_object(reader)?,
                offset: reader.u64()?,
            },
            57 => Self::SetTileBuffer {
                index: reader.u32()?,
                resource: decode_option_object(reader)?,
                offset: reader.u64()?,
            },
            58 => Self::SetObjectBytes {
                index: reader.u32()?,
                data: reader.bytes()?,
            },
            59 => Self::SetMeshBytes {
                index: reader.u32()?,
                data: reader.bytes()?,
            },
            60 => Self::SetTileBytes {
                index: reader.u32()?,
                data: reader.bytes()?,
            },
            61 => Self::SetObjectTexture {
                index: reader.u32()?,
                texture: decode_option_object(reader)?,
            },
            62 => Self::SetMeshTexture {
                index: reader.u32()?,
                texture: decode_option_object(reader)?,
            },
            63 => Self::SetTileTexture {
                index: reader.u32()?,
                texture: decode_option_object(reader)?,
            },
            64 => Self::SetObjectSampler {
                index: reader.u32()?,
                sampler: decode_option_object(reader)?,
            },
            65 => Self::SetMeshSampler {
                index: reader.u32()?,
                sampler: decode_option_object(reader)?,
            },
            66 => Self::SetTileSampler {
                index: reader.u32()?,
                sampler: decode_option_object(reader)?,
            },
            67 => Self::SetObjectThreadgroupMemoryLength {
                length: reader.u64()?,
                index: reader.u32()?,
            },
            68 => Self::SetRenderThreadgroupMemoryLength {
                length: reader.u64()?,
                offset: reader.u64()?,
                index: reader.u32()?,
            },
            69 => Self::DrawPatches(PatchDrawArguments {
                control_points: reader.u32()?,
                patch_start: reader.u32()?,
                patch_count: reader.u32()?,
                patch_index_buffer: decode_option_object(reader)?,
                patch_index_buffer_offset: reader.u64()?,
                instance_count: reader.u32()?,
                base_instance: reader.u32()?,
                tessellation_factor_buffer: ObjectId::from_raw(reader.u32()?),
                tessellation_factor_buffer_offset: reader.u64()?,
                tessellation_factor_buffer_instance_stride: reader.u64()?,
            }),
            70 => Self::DrawIndexedPatches(IndexedPatchDrawArguments {
                control_points: reader.u32()?,
                patch_start: reader.u32()?,
                patch_count: reader.u32()?,
                patch_index_buffer: decode_option_object(reader)?,
                patch_index_buffer_offset: reader.u64()?,
                control_point_index_buffer: ObjectId::from_raw(reader.u32()?),
                control_point_index_buffer_offset: reader.u64()?,
                instance_count: reader.u32()?,
                base_instance: reader.u32()?,
                tessellation_factor_buffer: ObjectId::from_raw(reader.u32()?),
                tessellation_factor_buffer_offset: reader.u64()?,
                tessellation_factor_buffer_instance_stride: reader.u64()?,
            }),
            71 => Self::SetTessellationFactorScale(f32::from_bits(reader.u32()?)),
            72 => Self::PushDebugGroup {
                label: reader.string()?,
            },
            73 => Self::PopDebugGroup,
            74 => Self::SetRenderAccelerationStructure {
                stage: reader.u32()?,
                index: reader.u32()?,
                acceleration_structure: decode_option_object(reader)?,
            },
            75 => Self::SetRenderVisibleFunctionTable {
                stage: reader.u32()?,
                index: reader.u32()?,
                table: decode_option_object(reader)?,
            },
            76 => Self::SetRenderIntersectionFunctionTable {
                stage: reader.u32()?,
                index: reader.u32()?,
                table: decode_option_object(reader)?,
            },
            77 => Self::SetComputeAccelerationStructure {
                index: reader.u32()?,
                acceleration_structure: decode_option_object(reader)?,
            },
            78 => Self::SetComputeVisibleFunctionTable {
                index: reader.u32()?,
                table: decode_option_object(reader)?,
            },
            79 => Self::SetComputeIntersectionFunctionTable {
                index: reader.u32()?,
                table: decode_option_object(reader)?,
            },
            80 => Self::BeginMachineLearning,
            81 => Self::SetMachineLearningPipelineState(decode_option_object(reader)?),
            82 => Self::SetMachineLearningArgumentTable(decode_option_object(reader)?),
            83 => Self::DispatchNetwork {
                intermediates_heap: ObjectId::from_raw(reader.u32()?),
            },
            84 => Self::CopyTensor {
                source: ObjectId::from_raw(reader.u32()?),
                source_origin: get_rank_values(reader)?,
                source_dimensions: get_rank_values(reader)?,
                destination: ObjectId::from_raw(reader.u32()?),
                destination_origin: get_rank_values(reader)?,
                destination_dimensions: get_rank_values(reader)?,
            },
            85 => Self::SetColorAttachmentMap(if reader.bool()? {
                Some(ColorAttachmentMapping::decode(reader)?)
            } else {
                None
            }),
            86 => Self::SetColorStoreAction {
                action: reader.u32()?,
                index: reader.u32()?,
            },
            87 => Self::SetDepthStoreAction(reader.u32()?),
            88 => Self::SetStencilStoreAction(reader.u32()?),
            89 => Self::Barrier(Barrier::decode(reader)?),
            90 => Self::CopyTextureToTexture {
                source: ObjectId::from_raw(reader.u32()?),
                source_slice: reader.u32()?,
                source_level: reader.u32()?,
                source_origin: get_vec3(reader)?,
                source_size: get_vec3(reader)?,
                destination: ObjectId::from_raw(reader.u32()?),
                destination_slice: reader.u32()?,
                destination_level: reader.u32()?,
                destination_origin: get_vec3(reader)?,
            },
            91 => Self::CopyTextureToBuffer {
                source: ObjectId::from_raw(reader.u32()?),
                source_slice: reader.u32()?,
                source_level: reader.u32()?,
                source_origin: get_vec3(reader)?,
                source_size: get_vec3(reader)?,
                destination: ObjectId::from_raw(reader.u32()?),
                destination_offset: reader.u64()?,
                destination_bytes_per_row: reader.u64()?,
                destination_bytes_per_image: reader.u64()?,
                options: reader.u64()?,
            },
            92 => Self::CopyBufferToTexture {
                source: ObjectId::from_raw(reader.u32()?),
                source_offset: reader.u64()?,
                source_bytes_per_row: reader.u64()?,
                source_bytes_per_image: reader.u64()?,
                source_size: get_vec3(reader)?,
                destination: ObjectId::from_raw(reader.u32()?),
                destination_slice: reader.u32()?,
                destination_level: reader.u32()?,
                destination_origin: get_vec3(reader)?,
                options: reader.u64()?,
            },
            93 => Self::CopyTextureWhole {
                source: ObjectId::from_raw(reader.u32()?),
                destination: ObjectId::from_raw(reader.u32()?),
            },
            94 => Self::CopyTextureSlices {
                source: ObjectId::from_raw(reader.u32()?),
                source_slice: reader.u32()?,
                source_level: reader.u32()?,
                destination: ObjectId::from_raw(reader.u32()?),
                destination_slice: reader.u32()?,
                destination_level: reader.u32()?,
                slice_count: reader.u32()?,
                level_count: reader.u32()?,
            },
            95 => Self::GenerateMipmaps {
                texture: ObjectId::from_raw(reader.u32()?),
            },
            96 => Self::MemoryBarrier(MemoryBarrier::decode(reader)?),
            97 => Self::UpdateFence {
                fence: ObjectId::from_raw(reader.u32()?),
                stages: decode_optional_u64(reader)?,
            },
            98 => Self::WaitForFence {
                fence: ObjectId::from_raw(reader.u32()?),
                stages: decode_optional_u64(reader)?,
            },
            99 => Self::SignalEvent {
                event: ObjectId::from_raw(reader.u32()?),
                value: reader.u64()?,
            },
            100 => Self::WaitEvent {
                event: ObjectId::from_raw(reader.u32()?),
                value: reader.u64()?,
            },
            value => return Err(unknown_tag("metal command", value)),
        };
        Ok(command)
    }
}

pub fn encode_commands(writer: &mut Writer, commands: &[Command]) -> Result<()> {
    put_vec(writer, commands, |writer, command| command.encode(writer))
}

pub fn decode_commands(reader: &mut Reader<'_>) -> Result<Vec<Command>> {
    get_vec(reader, Command::decode)
}
