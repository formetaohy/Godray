use std::ffi::c_void;

use godray_core::ObjectId;
use godray_core::binary::{Reader, Writer};

use crate::codec::{get_vec, put_vec};
use crate::error::{Error, Result};
use crate::vulkan::command::BufferSlice;
use crate::vulkan::object::PushConstantRange;

pub const TOKEN_EXECUTION_SET: u32 = 0;
pub const TOKEN_PUSH_CONSTANT: u32 = 1;
pub const TOKEN_SEQUENCE_INDEX: u32 = 2;
pub const TOKEN_INDEX_BUFFER: u32 = 3;
pub const TOKEN_VERTEX_BUFFER: u32 = 4;
pub const TOKEN_DRAW_INDEXED: u32 = 5;
pub const TOKEN_DRAW: u32 = 6;
pub const TOKEN_DRAW_INDEXED_COUNT: u32 = 7;
pub const TOKEN_DRAW_COUNT: u32 = 8;
pub const TOKEN_DISPATCH: u32 = 9;
pub const TOKEN_DRAW_MESH_TASKS_NV: u32 = 1_000_202_002;
pub const TOKEN_DRAW_MESH_TASKS_COUNT_NV: u32 = 1_000_202_003;
pub const TOKEN_DRAW_MESH_TASKS: u32 = 1_000_328_000;
pub const TOKEN_DRAW_MESH_TASKS_COUNT: u32 = 1_000_328_001;
pub const TOKEN_TRACE_RAYS2: u32 = 1_000_386_004;

pub const TOKEN_NV_SHADER_GROUP: u32 = 0;
pub const TOKEN_NV_STATE_FLAGS: u32 = 1;
pub const TOKEN_NV_INDEX_BUFFER: u32 = 2;
pub const TOKEN_NV_VERTEX_BUFFER: u32 = 3;
pub const TOKEN_NV_PUSH_CONSTANT: u32 = 4;
pub const TOKEN_NV_DRAW_INDEXED: u32 = 5;
pub const TOKEN_NV_DRAW: u32 = 6;
pub const TOKEN_NV_DRAW_TASKS: u32 = 7;
pub const TOKEN_NV_DRAW_MESH_TASKS: u32 = 1_000_328_000;
pub const TOKEN_NV_PUSH_DATA: u32 = 1_000_135_000;
pub const TOKEN_NV_PIPELINE: u32 = 1_000_428_003;
pub const TOKEN_NV_DISPATCH: u32 = 1_000_428_004;

pub const LAYOUT_NV_EXPLICIT_PREPROCESS: u32 = 0x0000_0001;
pub const LAYOUT_NV_INDEXED_SEQUENCES: u32 = 0x0000_0002;
pub const LAYOUT_NV_UNORDERED_SEQUENCES: u32 = 0x0000_0004;

pub const STRUCTURE_TYPE_GENERATED_COMMANDS_SHADER_INFO_EXT: i32 = 1_000_572_014;
pub const STRUCTURE_TYPE_INDIRECT_COMMANDS_LAYOUT_CREATE_INFO_NV: i32 = 1_000_277_004;
pub const STRUCTURE_TYPE_INDIRECT_COMMANDS_LAYOUT_TOKEN_NV: i32 = 1_000_277_003;
pub const STRUCTURE_TYPE_GENERATED_COMMANDS_INFO_NV: i32 = 1_000_277_005;
pub const STRUCTURE_TYPE_GRAPHICS_PIPELINE_SHADER_GROUPS_CREATE_INFO_NV: i32 = 1_000_277_002;

pub const LAYOUT_EXPLICIT_PREPROCESS: u32 = 0x0000_0001;
pub const LAYOUT_UNORDERED_SEQUENCES: u32 = 0x0000_0002;

pub const EXECUTION_SET_PIPELINES: u32 = 0;
pub const EXECUTION_SET_SHADERS: u32 = 1;

pub const STRUCTURE_TYPE_GENERATED_COMMANDS_INFO_EXT: i32 = 1_000_572_004;
pub const STRUCTURE_TYPE_INDIRECT_COMMANDS_LAYOUT_CREATE_INFO_EXT: i32 = 1_000_572_006;
pub const STRUCTURE_TYPE_INDIRECT_COMMANDS_LAYOUT_TOKEN_EXT: i32 = 1_000_572_007;
pub const STRUCTURE_TYPE_WRITE_INDIRECT_EXECUTION_SET_PIPELINE_EXT: i32 = 1_000_572_008;
pub const STRUCTURE_TYPE_INDIRECT_EXECUTION_SET_PIPELINE_INFO_EXT: i32 = 1_000_572_010;
pub const STRUCTURE_TYPE_INDIRECT_EXECUTION_SET_CREATE_INFO_EXT: i32 = 1_000_572_003;
pub const STRUCTURE_TYPE_WRITE_INDIRECT_EXECUTION_SET_SHADER_EXT: i32 = 1_000_572_009;
pub const STRUCTURE_TYPE_INDIRECT_EXECUTION_SET_SHADER_INFO_EXT: i32 = 1_000_572_011;
pub const STRUCTURE_TYPE_INDIRECT_EXECUTION_SET_SHADER_LAYOUT_INFO_EXT: i32 = 1_000_572_012;
pub const STRUCTURE_TYPE_GENERATED_COMMANDS_PIPELINE_INFO_EXT: i32 = 1_000_572_013;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GeneratedAction {
    Draw,
    DrawIndexed,
    DrawCount,
    DrawIndexedCount,
    Dispatch,
    MeshTasks,
    MeshTasksCount,
    MeshTasksCountNv,
    TraceRays,
}

impl GeneratedAction {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Draw => "draw",
            Self::DrawIndexed => "indexed draw",
            Self::DrawCount => "draw count",
            Self::DrawIndexedCount => "indexed draw count",
            Self::Dispatch => "dispatch",
            Self::MeshTasks => "mesh tasks",
            Self::MeshTasksCount => "mesh tasks count",
            Self::MeshTasksCountNv => "NV mesh tasks count",
            Self::TraceRays => "trace rays",
        }
    }

    pub const fn indexed(self) -> bool {
        matches!(self, Self::DrawIndexed | Self::DrawIndexedCount)
    }

    pub const fn is_dispatch(self) -> bool {
        matches!(self, Self::Dispatch)
    }

    pub const fn is_ray_tracing(self) -> bool {
        matches!(self, Self::TraceRays)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct ExtIndirectCommandsToken {
    pub kind: u32,
    pub offset: u32,
    pub data: ExtIndirectTokenData,
}

#[derive(Clone, Copy, Debug)]
pub enum ExtIndirectTokenData {
    None,
    ExecutionSet {
        set_type: u32,
        stages: u32,
    },
    PushConstant {
        stages: u32,
        offset: u32,
        size: u32,
        bank: u32,
    },
    VertexBuffer {
        binding: u32,
    },
    IndexBuffer {
        mode: u32,
    },
}

#[derive(Clone, Debug)]
pub struct ExtIndirectCommandsLayout {
    pub flags: u32,
    pub shader_stages: u32,
    pub stride: u32,
    pub pipeline_layout: ObjectId,
    pub tokens: Vec<ExtIndirectCommandsToken>,
}

impl ExtIndirectCommandsLayout {
    pub fn action(&self) -> Option<GeneratedAction> {
        self.tokens.iter().find_map(|token| match token.kind {
            TOKEN_DRAW => Some(GeneratedAction::Draw),
            TOKEN_DRAW_INDEXED => Some(GeneratedAction::DrawIndexed),
            TOKEN_DRAW_COUNT => Some(GeneratedAction::DrawCount),
            TOKEN_DRAW_INDEXED_COUNT => Some(GeneratedAction::DrawIndexedCount),
            TOKEN_DISPATCH => Some(GeneratedAction::Dispatch),
            TOKEN_DRAW_MESH_TASKS | TOKEN_DRAW_MESH_TASKS_NV => Some(GeneratedAction::MeshTasks),
            TOKEN_DRAW_MESH_TASKS_COUNT_NV => Some(GeneratedAction::MeshTasksCountNv),
            TOKEN_DRAW_MESH_TASKS_COUNT => Some(GeneratedAction::MeshTasksCount),
            TOKEN_TRACE_RAYS2 => Some(GeneratedAction::TraceRays),
            _ => None,
        })
    }

    pub fn execution_set(&self) -> Option<(u32, u32)> {
        self.tokens.iter().find_map(|token| match token.data {
            ExtIndirectTokenData::ExecutionSet { set_type, stages } => Some((set_type, stages)),
            _ => None,
        })
    }

    pub fn token(&self, kind: u32) -> Option<&ExtIndirectCommandsToken> {
        self.tokens.iter().find(|token| token.kind == kind)
    }
}

#[derive(Clone, Debug)]
pub struct NvIndirectCommandsLayout {
    pub flags: u32,
    pub bind_point: u32,
    pub stream_strides: Vec<u32>,
    pub tokens: Vec<NvIndirectCommandsToken>,
}

#[derive(Clone, Debug)]
pub struct NvIndirectCommandsToken {
    pub kind: u32,
    pub stream: u32,
    pub offset: u32,
    pub vertex_binding_unit: u32,
    pub vertex_dynamic_stride: bool,
    pub push_constant: Option<NvPushConstantToken>,
    pub indirect_state_flags: u32,
    pub index_types: Vec<u32>,
    pub index_type_values: Vec<u32>,
}

#[derive(Clone, Copy, Debug)]
pub struct NvPushConstantToken {
    pub pipeline_layout: ObjectId,
    pub stages: u32,
    pub offset: u32,
    pub size: u32,
}

impl NvIndirectCommandsLayout {
    pub fn action(&self) -> Option<GeneratedAction> {
        self.tokens.iter().find_map(|token| match token.kind {
            TOKEN_NV_DRAW => Some(GeneratedAction::Draw),
            TOKEN_NV_DRAW_INDEXED => Some(GeneratedAction::DrawIndexed),
            TOKEN_NV_DISPATCH => Some(GeneratedAction::Dispatch),
            TOKEN_NV_DRAW_TASKS | TOKEN_NV_DRAW_MESH_TASKS => Some(GeneratedAction::MeshTasks),
            _ => None,
        })
    }

    pub fn token(&self, kind: u32) -> Option<&NvIndirectCommandsToken> {
        self.tokens.iter().find(|token| token.kind == kind)
    }
}

#[derive(Clone, Debug)]
pub struct IndirectExecutionSet {
    pub kind: u32,
    pub initial: u32,
    pub max_count: u32,
    pub pipelines: Vec<ObjectId>,
    pub shaders: Vec<ObjectId>,
    pub shader_layouts: Vec<Vec<ObjectId>>,
    pub push_ranges: Vec<PushConstantRange>,
}

impl IndirectExecutionSet {
    pub fn pipeline(&self, index: u32) -> Option<ObjectId> {
        self.pipelines.get(index as usize).copied()
    }

    pub fn shader(&self, index: u32) -> Option<ObjectId> {
        self.shaders.get(index as usize).copied()
    }
}

#[derive(Clone, Debug)]
pub enum GeneratedCommandsInfo {
    Ext(ExtGeneratedCommandsInfo),
    Nv(NvGeneratedCommandsInfo),
}

impl GeneratedCommandsInfo {
    pub fn layout(&self) -> ObjectId {
        match self {
            Self::Ext(info) => info.layout,
            Self::Nv(info) => info.layout,
        }
    }

    pub fn pipeline(&self) -> Option<ObjectId> {
        match self {
            Self::Ext(_) => None,
            Self::Nv(info) => (!info.pipeline.is_none()).then_some(info.pipeline),
        }
    }

    pub fn preprocess(&self) -> Option<(BufferSlice, u64)> {
        match self {
            Self::Ext(info) if !info.preprocess.buffer.is_none() => {
                Some((info.preprocess, info.preprocess_size))
            }
            Self::Nv(info) if !info.preprocess.buffer.is_none() => {
                Some((info.preprocess, info.preprocess_size))
            }
            _ => None,
        }
    }

    pub fn is_preprocessed(&self) -> bool {
        match self {
            Self::Ext(info) => info.is_preprocessed,
            Self::Nv(info) => info.is_preprocessed,
        }
    }
}

#[derive(Clone, Debug)]
pub struct ExtGeneratedCommandsInfo {
    pub shader_stages: u32,
    pub execution_set: ObjectId,
    pub layout: ObjectId,
    pub indirect: BufferSlice,
    pub indirect_size: u64,
    pub preprocess: BufferSlice,
    pub preprocess_size: u64,
    pub max_sequence_count: u32,
    pub sequence_count: Option<BufferSlice>,
    pub max_draw_count: u32,
    pub shaders: Vec<ObjectId>,
    pub is_preprocessed: bool,
}

#[derive(Clone, Debug)]
pub struct NvGeneratedCommandsInfo {
    pub bind_point: u32,
    pub pipeline: ObjectId,
    pub layout: ObjectId,
    pub streams: Vec<BufferSlice>,
    pub sequences_count: u32,
    pub preprocess: BufferSlice,
    pub preprocess_size: u64,
    pub count_buffer: Option<BufferSlice>,
    pub index_buffer: Option<BufferSlice>,
    pub is_preprocessed: bool,
}

impl ExtIndirectCommandsToken {
    fn encode(&self, writer: &mut Writer) {
        writer.u32(self.kind);
        writer.u32(self.offset);
        match self.data {
            ExtIndirectTokenData::None => writer.u8(0),
            ExtIndirectTokenData::ExecutionSet { set_type, stages } => {
                writer.u8(1);
                writer.u32(set_type);
                writer.u32(stages);
            }
            ExtIndirectTokenData::PushConstant {
                stages,
                offset,
                size,
                bank,
            } => {
                writer.u8(2);
                writer.u32(stages);
                writer.u32(offset);
                writer.u32(size);
                writer.u32(bank);
            }
            ExtIndirectTokenData::VertexBuffer { binding } => {
                writer.u8(3);
                writer.u32(binding);
            }
            ExtIndirectTokenData::IndexBuffer { mode } => {
                writer.u8(4);
                writer.u32(mode);
            }
        }
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let kind = reader.u32()?;
        let offset = reader.u32()?;
        let data = match reader.u8()? {
            0 => ExtIndirectTokenData::None,
            1 => ExtIndirectTokenData::ExecutionSet {
                set_type: reader.u32()?,
                stages: reader.u32()?,
            },
            2 => ExtIndirectTokenData::PushConstant {
                stages: reader.u32()?,
                offset: reader.u32()?,
                size: reader.u32()?,
                bank: reader.u32()?,
            },
            3 => ExtIndirectTokenData::VertexBuffer {
                binding: reader.u32()?,
            },
            4 => ExtIndirectTokenData::IndexBuffer {
                mode: reader.u32()?,
            },
            value => {
                return Err(Error::UnknownTag {
                    kind: "indirect commands token",
                    value: u32::from(value),
                });
            }
        };
        Ok(Self { kind, offset, data })
    }
}

impl ExtIndirectCommandsLayout {
    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u32(self.flags);
        writer.u32(self.shader_stages);
        writer.u32(self.stride);
        writer.u32(self.pipeline_layout.raw());
        put_vec(writer, &self.tokens, |writer, token| {
            token.encode(writer);
            Ok(())
        })
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            flags: reader.u32()?,
            shader_stages: reader.u32()?,
            stride: reader.u32()?,
            pipeline_layout: crate::vulkan::command::read_object(reader)?,
            tokens: get_vec(reader, ExtIndirectCommandsToken::decode)?,
        })
    }
}

impl NvIndirectCommandsToken {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u32(self.kind);
        writer.u32(self.stream);
        writer.u32(self.offset);
        writer.u32(self.vertex_binding_unit);
        writer.bool(self.vertex_dynamic_stride);
        match self.push_constant {
            Some(push) => {
                writer.bool(true);
                writer.u32(push.pipeline_layout.raw());
                writer.u32(push.stages);
                writer.u32(push.offset);
                writer.u32(push.size);
            }
            None => writer.bool(false),
        }
        writer.u32(self.indirect_state_flags);
        put_vec(writer, &self.index_types, |writer, value| {
            writer.u32(*value);
            Ok(())
        })?;
        put_vec(writer, &self.index_type_values, |writer, value| {
            writer.u32(*value);
            Ok(())
        })
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let kind = reader.u32()?;
        let stream = reader.u32()?;
        let offset = reader.u32()?;
        let vertex_binding_unit = reader.u32()?;
        let vertex_dynamic_stride = reader.bool()?;
        let push_constant = match reader.bool()? {
            true => Some(NvPushConstantToken {
                pipeline_layout: crate::vulkan::command::read_object(reader)?,
                stages: reader.u32()?,
                offset: reader.u32()?,
                size: reader.u32()?,
            }),
            false => None,
        };
        Ok(Self {
            kind,
            stream,
            offset,
            vertex_binding_unit,
            vertex_dynamic_stride,
            push_constant,
            indirect_state_flags: reader.u32()?,
            index_types: get_vec(reader, |reader| Ok(reader.u32()?))?,
            index_type_values: get_vec(reader, |reader| Ok(reader.u32()?))?,
        })
    }
}

impl NvIndirectCommandsLayout {
    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u32(self.flags);
        writer.u32(self.bind_point);
        put_vec(writer, &self.stream_strides, |writer, stride| {
            writer.u32(*stride);
            Ok(())
        })?;
        put_vec(writer, &self.tokens, |writer, token| token.encode(writer))
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            flags: reader.u32()?,
            bind_point: reader.u32()?,
            stream_strides: get_vec(reader, |reader| Ok(reader.u32()?))?,
            tokens: get_vec(reader, NvIndirectCommandsToken::decode)?,
        })
    }
}

impl IndirectExecutionSet {
    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u32(self.kind);
        writer.u32(self.initial);
        writer.u32(self.max_count);
        put_vec(writer, &self.pipelines, |writer, id| {
            writer.u32(id.raw());
            Ok(())
        })?;
        put_vec(writer, &self.shaders, |writer, id| {
            writer.u32(id.raw());
            Ok(())
        })?;
        put_vec(writer, &self.shader_layouts, |writer, layouts| {
            put_vec(writer, layouts, |writer, id| {
                writer.u32(id.raw());
                Ok(())
            })
        })?;
        put_vec(writer, &self.push_ranges, |writer, range| {
            writer.u32(range.stages);
            writer.u32(range.offset);
            writer.u32(range.size);
            Ok(())
        })
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            kind: reader.u32()?,
            initial: reader.u32()?,
            max_count: reader.u32()?,
            pipelines: get_vec(reader, crate::vulkan::command::read_object)?,
            shaders: get_vec(reader, crate::vulkan::command::read_object)?,
            shader_layouts: get_vec(reader, |reader| {
                get_vec(reader, crate::vulkan::command::read_object)
            })?,
            push_ranges: get_vec(reader, |reader| {
                Ok(PushConstantRange {
                    stages: reader.u32()?,
                    offset: reader.u32()?,
                    size: reader.u32()?,
                })
            })?,
        })
    }
}

impl ExtGeneratedCommandsInfo {
    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u32(self.shader_stages);
        writer.u32(self.execution_set.raw());
        writer.u32(self.layout.raw());
        write_slice(writer, &self.indirect);
        writer.u64(self.indirect_size);
        write_slice(writer, &self.preprocess);
        writer.u64(self.preprocess_size);
        writer.u32(self.max_sequence_count);
        match self.sequence_count {
            Some(slice) => {
                writer.bool(true);
                write_slice(writer, &slice);
            }
            None => writer.bool(false),
        }
        writer.u32(self.max_draw_count);
        put_vec(writer, &self.shaders, |writer, id| {
            writer.u32(id.raw());
            Ok(())
        })?;
        writer.bool(self.is_preprocessed);
        Ok(())
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            shader_stages: reader.u32()?,
            execution_set: crate::vulkan::command::read_object(reader)?,
            layout: crate::vulkan::command::read_object(reader)?,
            indirect: read_slice(reader)?,
            indirect_size: reader.u64()?,
            preprocess: read_slice(reader)?,
            preprocess_size: reader.u64()?,
            max_sequence_count: reader.u32()?,
            sequence_count: match reader.bool()? {
                true => Some(read_slice(reader)?),
                false => None,
            },
            max_draw_count: reader.u32()?,
            shaders: get_vec(reader, crate::vulkan::command::read_object)?,
            is_preprocessed: reader.bool()?,
        })
    }
}

impl NvGeneratedCommandsInfo {
    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u32(self.bind_point);
        writer.u32(self.pipeline.raw());
        writer.u32(self.layout.raw());
        put_vec(writer, &self.streams, |writer, slice| {
            write_slice(writer, slice);
            Ok(())
        })?;
        writer.u32(self.sequences_count);
        write_slice(writer, &self.preprocess);
        writer.u64(self.preprocess_size);
        match self.count_buffer {
            Some(slice) => {
                writer.bool(true);
                write_slice(writer, &slice);
            }
            None => writer.bool(false),
        }
        match self.index_buffer {
            Some(slice) => {
                writer.bool(true);
                write_slice(writer, &slice);
            }
            None => writer.bool(false),
        }
        writer.bool(self.is_preprocessed);
        Ok(())
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            bind_point: reader.u32()?,
            pipeline: crate::vulkan::command::read_object(reader)?,
            layout: crate::vulkan::command::read_object(reader)?,
            streams: get_vec(reader, read_slice)?,
            sequences_count: reader.u32()?,
            preprocess: read_slice(reader)?,
            preprocess_size: reader.u64()?,
            count_buffer: match reader.bool()? {
                true => Some(read_slice(reader)?),
                false => None,
            },
            index_buffer: match reader.bool()? {
                true => Some(read_slice(reader)?),
                false => None,
            },
            is_preprocessed: reader.bool()?,
        })
    }
}

impl GeneratedCommandsInfo {
    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        match self {
            Self::Ext(info) => {
                writer.u8(0);
                info.encode(writer)
            }
            Self::Nv(info) => {
                writer.u8(1);
                info.encode(writer)
            }
        }
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(match reader.u8()? {
            0 => Self::Ext(ExtGeneratedCommandsInfo::decode(reader)?),
            1 => Self::Nv(NvGeneratedCommandsInfo::decode(reader)?),
            value => {
                return Err(Error::UnknownTag {
                    kind: "generated commands info",
                    value: u32::from(value),
                });
            }
        })
    }
}

fn write_slice(writer: &mut Writer, slice: &BufferSlice) {
    writer.u32(slice.buffer.raw());
    writer.u64(slice.offset);
}

fn read_slice(reader: &mut Reader<'_>) -> Result<BufferSlice> {
    Ok(BufferSlice {
        buffer: crate::vulkan::command::read_object(reader)?,
        offset: reader.u64()?,
    })
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct IndirectCommandsPushConstantToken {
    pub stages: u32,
    pub offset: u32,
    pub size: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct IndirectCommandsExecutionSetToken {
    pub set_type: i32,
    pub shader_stages: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct IndirectCommandsVertexBufferToken {
    pub binding: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct IndirectCommandsIndexBufferToken {
    pub mode: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub union IndirectCommandsTokenData {
    pub push_constant: *const IndirectCommandsPushConstantToken,
    pub vertex_buffer: *const IndirectCommandsVertexBufferToken,
    pub index_buffer: *const IndirectCommandsIndexBufferToken,
    pub execution_set: *const IndirectCommandsExecutionSetToken,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct IndirectCommandsLayoutToken {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub kind: i32,
    pub data: IndirectCommandsTokenData,
    pub offset: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct IndirectCommandsLayoutCreateInfo {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub flags: u32,
    pub shader_stages: u32,
    pub indirect_stride: u32,
    pub pipeline_layout: u64,
    pub token_count: u32,
    pub p_tokens: *const IndirectCommandsLayoutToken,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct IndirectExecutionSetPipelineInfo {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub initial_pipeline: u64,
    pub max_pipeline_count: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct IndirectExecutionSetShaderLayoutInfo {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub set_layout_count: u32,
    pub p_set_layouts: *const u64,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct PushConstantRangeValue {
    pub stages: u32,
    pub offset: u32,
    pub size: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct IndirectExecutionSetShaderInfo {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub shader_count: u32,
    pub p_initial_shaders: *const u64,
    pub p_set_layout_infos: *const IndirectExecutionSetShaderLayoutInfo,
    pub max_shader_count: u32,
    pub push_constant_range_count: u32,
    pub p_push_constant_ranges: *const PushConstantRangeValue,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub union IndirectExecutionSetInfo {
    pub pipeline_info: *const IndirectExecutionSetPipelineInfo,
    pub shader_info: *const IndirectExecutionSetShaderInfo,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct IndirectExecutionSetCreateInfo {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub kind: i32,
    pub info: IndirectExecutionSetInfo,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct WriteIndirectExecutionSetPipeline {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub index: u32,
    pub pipeline: u64,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct WriteIndirectExecutionSetShader {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub index: u32,
    pub shader: u64,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct GeneratedCommandsInfoExt {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub shader_stages: u32,
    pub execution_set: u64,
    pub layout: u64,
    pub indirect_address: u64,
    pub indirect_address_size: u64,
    pub preprocess_address: u64,
    pub preprocess_size: u64,
    pub max_sequence_count: u32,
    pub sequence_count_address: u64,
    pub max_draw_count: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct GeneratedCommandsPipelineInfo {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub pipeline: u64,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct GeneratedCommandsShaderInfo {
    pub s_type: i32,
    pub p_next: *mut c_void,
    pub shader_count: u32,
    pub p_shaders: *const u64,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct IndirectCommandsStreamNv {
    pub buffer: u64,
    pub offset: u64,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct IndirectCommandsLayoutTokenNv {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub token_type: i32,
    pub stream: u32,
    pub offset: u32,
    pub vertex_binding_unit: u32,
    pub vertex_dynamic_stride: u32,
    pub pushconstant_pipeline_layout: u64,
    pub pushconstant_shader_stage_flags: u32,
    pub pushconstant_offset: u32,
    pub pushconstant_size: u32,
    pub indirect_state_flags: u32,
    pub index_type_count: u32,
    pub p_index_types: *const i32,
    pub p_index_type_values: *const u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct IndirectCommandsLayoutCreateInfoNv {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub flags: u32,
    pub pipeline_bind_point: i32,
    pub token_count: u32,
    pub p_tokens: *const IndirectCommandsLayoutTokenNv,
    pub stream_count: u32,
    pub p_stream_strides: *const u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct GeneratedCommandsInfoNv {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub pipeline_bind_point: i32,
    pub pipeline: u64,
    pub indirect_commands_layout: u64,
    pub stream_count: u32,
    pub p_streams: *const IndirectCommandsStreamNv,
    pub sequences_count: u32,
    pub preprocess_buffer: u64,
    pub preprocess_offset: u64,
    pub preprocess_size: u64,
    pub sequences_count_buffer: u64,
    pub sequences_count_offset: u64,
    pub sequences_index_buffer: u64,
    pub sequences_index_offset: u64,
}
