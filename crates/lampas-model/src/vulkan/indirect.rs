use std::ffi::c_void;

use lampas_core::ObjectId;
use lampas_core::binary::{Reader, Writer};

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
pub struct IndirectCommandsToken {
    pub kind: u32,
    pub offset: u32,
    pub data: IndirectTokenData,
}

#[derive(Clone, Copy, Debug)]
pub enum IndirectTokenData {
    None,
    ExecutionSet { set_type: u32, stages: u32 },
    PushConstant { stages: u32, offset: u32, size: u32 },
    VertexBuffer { binding: u32 },
    IndexBuffer { mode: u32 },
}

#[derive(Clone, Debug)]
pub struct IndirectCommandsLayout {
    pub flags: u32,
    pub shader_stages: u32,
    pub stride: u32,
    pub pipeline_layout: ObjectId,
    pub tokens: Vec<IndirectCommandsToken>,
}

impl IndirectCommandsLayout {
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
            IndirectTokenData::ExecutionSet { set_type, stages } => Some((set_type, stages)),
            _ => None,
        })
    }

    pub fn token(&self, kind: u32) -> Option<&IndirectCommandsToken> {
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
pub struct GeneratedCommandsInfo {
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
    pub is_preprocessed: bool,
}

impl IndirectCommandsToken {
    fn encode(&self, writer: &mut Writer) {
        writer.u32(self.kind);
        writer.u32(self.offset);
        match self.data {
            IndirectTokenData::None => writer.u8(0),
            IndirectTokenData::ExecutionSet { set_type, stages } => {
                writer.u8(1);
                writer.u32(set_type);
                writer.u32(stages);
            }
            IndirectTokenData::PushConstant {
                stages,
                offset,
                size,
            } => {
                writer.u8(2);
                writer.u32(stages);
                writer.u32(offset);
                writer.u32(size);
            }
            IndirectTokenData::VertexBuffer { binding } => {
                writer.u8(3);
                writer.u32(binding);
            }
            IndirectTokenData::IndexBuffer { mode } => {
                writer.u8(4);
                writer.u32(mode);
            }
        }
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let kind = reader.u32()?;
        let offset = reader.u32()?;
        let data = match reader.u8()? {
            0 => IndirectTokenData::None,
            1 => IndirectTokenData::ExecutionSet {
                set_type: reader.u32()?,
                stages: reader.u32()?,
            },
            2 => IndirectTokenData::PushConstant {
                stages: reader.u32()?,
                offset: reader.u32()?,
                size: reader.u32()?,
            },
            3 => IndirectTokenData::VertexBuffer {
                binding: reader.u32()?,
            },
            4 => IndirectTokenData::IndexBuffer {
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

impl IndirectCommandsLayout {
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
            pipeline_layout: ObjectId::from_raw(reader.u32()?),
            tokens: get_vec(reader, IndirectCommandsToken::decode)?,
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
            pipelines: get_vec(reader, |reader| Ok(ObjectId::from_raw(reader.u32()?)))?,
            shaders: get_vec(reader, |reader| Ok(ObjectId::from_raw(reader.u32()?)))?,
            shader_layouts: get_vec(reader, |reader| {
                get_vec(reader, |reader| Ok(ObjectId::from_raw(reader.u32()?)))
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

impl GeneratedCommandsInfo {
    pub fn encode(&self, writer: &mut Writer) {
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
        writer.bool(self.is_preprocessed);
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            shader_stages: reader.u32()?,
            execution_set: ObjectId::from_raw(reader.u32()?),
            layout: ObjectId::from_raw(reader.u32()?),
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
            is_preprocessed: reader.bool()?,
        })
    }
}

fn write_slice(writer: &mut Writer, slice: &BufferSlice) {
    writer.u32(slice.buffer.raw());
    writer.u64(slice.offset);
}

fn read_slice(reader: &mut Reader<'_>) -> Result<BufferSlice> {
    Ok(BufferSlice {
        buffer: ObjectId::from_raw(reader.u32()?),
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

#[cfg(test)]
mod tests {
    use super::*;

    fn token(kind: u32) -> IndirectCommandsToken {
        IndirectCommandsToken {
            kind,
            offset: 0,
            data: IndirectTokenData::None,
        }
    }

    #[test]
    fn each_action_token_maps_to_its_generated_action() {
        let cases = [
            (TOKEN_DRAW, GeneratedAction::Draw),
            (TOKEN_DRAW_INDEXED, GeneratedAction::DrawIndexed),
            (TOKEN_DRAW_COUNT, GeneratedAction::DrawCount),
            (TOKEN_DRAW_INDEXED_COUNT, GeneratedAction::DrawIndexedCount),
            (TOKEN_DISPATCH, GeneratedAction::Dispatch),
            (TOKEN_DRAW_MESH_TASKS, GeneratedAction::MeshTasks),
            (TOKEN_DRAW_MESH_TASKS_NV, GeneratedAction::MeshTasks),
            (TOKEN_DRAW_MESH_TASKS_COUNT, GeneratedAction::MeshTasksCount),
            (
                TOKEN_DRAW_MESH_TASKS_COUNT_NV,
                GeneratedAction::MeshTasksCountNv,
            ),
            (TOKEN_TRACE_RAYS2, GeneratedAction::TraceRays),
        ];
        for (kind, action) in cases {
            let layout = IndirectCommandsLayout {
                flags: 0,
                shader_stages: 0,
                stride: 16,
                pipeline_layout: ObjectId::NONE,
                tokens: vec![token(TOKEN_PUSH_CONSTANT), token(kind)],
            };
            assert_eq!(layout.action(), Some(action));
        }
    }

    #[test]
    fn layouts_without_an_action_token_report_none() {
        let layout = IndirectCommandsLayout {
            flags: 0,
            shader_stages: 0,
            stride: 16,
            pipeline_layout: ObjectId::NONE,
            tokens: vec![token(TOKEN_PUSH_CONSTANT), token(TOKEN_EXECUTION_SET)],
        };
        assert_eq!(layout.action(), None);
    }

    #[test]
    fn raw_generated_commands_info_matches_the_vulkan_layout() {
        use std::mem::{offset_of, size_of};
        assert_eq!(size_of::<GeneratedCommandsInfoExt>(), 96);
        assert_eq!(offset_of!(GeneratedCommandsInfoExt, shader_stages), 16);
        assert_eq!(offset_of!(GeneratedCommandsInfoExt, execution_set), 24);
        assert_eq!(offset_of!(GeneratedCommandsInfoExt, layout), 32);
        assert_eq!(offset_of!(GeneratedCommandsInfoExt, indirect_address), 40);
        assert_eq!(
            offset_of!(GeneratedCommandsInfoExt, indirect_address_size),
            48
        );
        assert_eq!(offset_of!(GeneratedCommandsInfoExt, preprocess_address), 56);
        assert_eq!(offset_of!(GeneratedCommandsInfoExt, preprocess_size), 64);
        assert_eq!(offset_of!(GeneratedCommandsInfoExt, max_sequence_count), 72);
        assert_eq!(
            offset_of!(GeneratedCommandsInfoExt, sequence_count_address),
            80
        );
        assert_eq!(offset_of!(GeneratedCommandsInfoExt, max_draw_count), 88);
    }

    #[test]
    fn raw_indirect_objects_match_the_vulkan_layout() {
        use std::mem::{offset_of, size_of};
        assert_eq!(size_of::<IndirectCommandsLayoutToken>(), 40);
        assert_eq!(offset_of!(IndirectCommandsLayoutToken, kind), 16);
        assert_eq!(offset_of!(IndirectCommandsLayoutToken, offset), 32);
        assert_eq!(size_of::<IndirectCommandsLayoutCreateInfo>(), 56);
        assert_eq!(
            offset_of!(IndirectCommandsLayoutCreateInfo, pipeline_layout),
            32
        );
        assert_eq!(size_of::<IndirectExecutionSetCreateInfo>(), 32);
        assert_eq!(offset_of!(IndirectExecutionSetCreateInfo, kind), 16);
        assert_eq!(size_of::<IndirectExecutionSetPipelineInfo>(), 32);
        assert_eq!(size_of::<WriteIndirectExecutionSetPipeline>(), 32);
    }

    #[test]
    fn raw_indirect_command_objects_match_the_vulkan_layout() {
        use std::mem::{offset_of, size_of};
        assert_eq!(size_of::<IndirectCommandsLayoutToken>(), 40);
        assert_eq!(offset_of!(IndirectCommandsLayoutToken, kind), 16);
        assert_eq!(offset_of!(IndirectCommandsLayoutToken, offset), 32);
        assert_eq!(size_of::<IndirectCommandsLayoutCreateInfo>(), 56);
        assert_eq!(
            offset_of!(IndirectCommandsLayoutCreateInfo, pipeline_layout),
            32
        );
        assert_eq!(size_of::<IndirectExecutionSetCreateInfo>(), 32);
        assert_eq!(offset_of!(IndirectExecutionSetCreateInfo, kind), 16);
        assert_eq!(size_of::<IndirectExecutionSetPipelineInfo>(), 32);
        assert_eq!(size_of::<WriteIndirectExecutionSetPipeline>(), 32);
    }

    #[test]
    fn layout_model_round_trips_through_the_capture_format() {
        let layout = IndirectCommandsLayout {
            flags: LAYOUT_EXPLICIT_PREPROCESS,
            shader_stages: 0x20,
            stride: 32,
            pipeline_layout: ObjectId::from_raw(7),
            tokens: vec![
                IndirectCommandsToken {
                    kind: TOKEN_EXECUTION_SET,
                    offset: 0,
                    data: IndirectTokenData::ExecutionSet {
                        set_type: EXECUTION_SET_PIPELINES,
                        stages: 0x20,
                    },
                },
                IndirectCommandsToken {
                    kind: TOKEN_PUSH_CONSTANT,
                    offset: 8,
                    data: IndirectTokenData::PushConstant {
                        stages: 0x20,
                        offset: 0,
                        size: 8,
                    },
                },
                IndirectCommandsToken {
                    kind: TOKEN_DISPATCH,
                    offset: 16,
                    data: IndirectTokenData::None,
                },
            ],
        };
        let mut writer = Writer::new();
        layout.encode(&mut writer).unwrap();
        let bytes = writer.finish();
        let decoded = IndirectCommandsLayout::decode(&mut Reader::new(&bytes)).unwrap();
        assert_eq!(decoded.flags, layout.flags);
        assert_eq!(decoded.shader_stages, layout.shader_stages);
        assert_eq!(decoded.stride, layout.stride);
        assert_eq!(decoded.pipeline_layout, layout.pipeline_layout);
        assert_eq!(decoded.tokens.len(), 3);
        assert_eq!(decoded.action(), Some(GeneratedAction::Dispatch));
    }

    #[test]
    fn execution_set_model_round_trips_through_the_capture_format() {
        let set = IndirectExecutionSet {
            kind: EXECUTION_SET_SHADERS,
            initial: 2,
            max_count: 4,
            pipelines: Vec::new(),
            shaders: vec![ObjectId::from_raw(3), ObjectId::from_raw(4)],
            shader_layouts: vec![vec![ObjectId::from_raw(8)], vec![ObjectId::from_raw(9)]],
            push_ranges: vec![PushConstantRange {
                stages: 0x20,
                offset: 0,
                size: 8,
            }],
        };
        let mut writer = Writer::new();
        set.encode(&mut writer).unwrap();
        let bytes = writer.finish();
        let decoded = IndirectExecutionSet::decode(&mut Reader::new(&bytes)).unwrap();
        assert_eq!(decoded.kind, EXECUTION_SET_SHADERS);
        assert_eq!(decoded.initial, 2);
        assert_eq!(decoded.max_count, 4);
        assert_eq!(decoded.shaders, set.shaders);
        assert_eq!(decoded.shader_layouts, set.shader_layouts);
        assert_eq!(decoded.push_ranges.len(), 1);
    }
}
