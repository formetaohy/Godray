use std::collections::{BTreeMap, BTreeSet};

use godray_core::ObjectId;
use godray_model::vulkan::indirect::{
    EXECUTION_SET_PIPELINES, EXECUTION_SET_SHADERS, ExtIndirectTokenData,
    LAYOUT_NV_INDEXED_SEQUENCES, TOKEN_DISPATCH, TOKEN_DRAW, TOKEN_DRAW_COUNT, TOKEN_DRAW_INDEXED,
    TOKEN_DRAW_INDEXED_COUNT, TOKEN_DRAW_MESH_TASKS, TOKEN_DRAW_MESH_TASKS_COUNT,
    TOKEN_DRAW_MESH_TASKS_COUNT_NV, TOKEN_DRAW_MESH_TASKS_NV, TOKEN_EXECUTION_SET,
    TOKEN_INDEX_BUFFER, TOKEN_NV_DISPATCH, TOKEN_NV_DRAW, TOKEN_NV_DRAW_INDEXED,
    TOKEN_NV_DRAW_MESH_TASKS, TOKEN_NV_DRAW_TASKS, TOKEN_NV_INDEX_BUFFER, TOKEN_NV_PIPELINE,
    TOKEN_NV_PUSH_CONSTANT, TOKEN_NV_SHADER_GROUP, TOKEN_NV_STATE_FLAGS, TOKEN_NV_VERTEX_BUFFER,
    TOKEN_PUSH_CONSTANT, TOKEN_SEQUENCE_INDEX, TOKEN_TRACE_RAYS2, TOKEN_VERTEX_BUFFER,
};
use godray_model::vulkan::{BufferSlice, Object};
use thiserror::Error;

const VULKAN_INDEX_BUFFER_MODE: u32 = 0x1;
const DXGI_INDEX_BUFFER_MODE: u32 = 0x2;
const VULKAN_INDEX_UINT16: u32 = 0;
const VULKAN_INDEX_UINT32: u32 = 1;
const VULKAN_INDEX_UINT8: u32 = 1_000_264_000;
const DXGI_FORMAT_R32_UINT: u32 = 42;
const DXGI_FORMAT_R16_UINT: u32 = 57;
const DXGI_FORMAT_R8_UINT: u32 = 62;
const COUNT_HEADER_BYTES: u64 = 16;
const VERTEX_STRIDE_BYTES: u64 = 16;
const INDEX_COMMAND_FIELDS: u64 = 16;
const DRAW_COMMAND_FIELDS: u64 = 16;
const INDEXED_DRAW_FIELDS: u64 = 20;

#[derive(Debug, Error)]
pub enum Error {
    #[error("generated commands reference object {} which is not an indirect commands layout of the expected kind", layout.raw())]
    MissingLayout { layout: ObjectId },
    #[error("generated commands layout {} uses action token {kind}, which is not a draw", layout.raw())]
    UnsupportedAction { layout: ObjectId, kind: u32 },
    #[error("generated commands layout {} uses token {kind}, which geometry cannot decode", layout.raw())]
    UnsupportedToken { layout: ObjectId, kind: u32 },
    #[error("generated commands read buffer {} which has no captured content", buffer.raw())]
    MissingBuffer { buffer: ObjectId },
    #[error("generated commands read {size} byte(s) at offset {offset} of buffer {}, but its captured content holds {available} byte(s)", buffer.raw())]
    BufferRange {
        buffer: ObjectId,
        offset: u64,
        size: u64,
        available: u64,
    },
    #[error("generated commands sequence index at offset {offset} of buffer {} does not fit its captured content", buffer.raw())]
    SequenceIndex { buffer: ObjectId, offset: u64 },
    #[error(
        "generated commands reference device address {address:#x} spanning {size} byte(s), which does not belong to a captured buffer"
    )]
    UnresolvedAddress { address: u64, size: u64 },
    #[error("generated commands use index type {kind}, which geometry cannot decode")]
    UnsupportedIndexType { kind: u32 },
    #[error("generated commands use index buffer mode {mode}, which geometry cannot decode")]
    UnsupportedIndexMode { mode: u32 },
    #[error("generated commands layout {} selects execution set {index} which does not exist or is not a pipeline", layout.raw())]
    ExecutionSetIndex { layout: ObjectId, index: u32 },
    #[error("generated commands layout {} uses execution set token but no execution set is bound", layout.raw())]
    MissingExecutionSet { layout: ObjectId },
    #[error("generated commands layout {} uses execution set token {set_type} or stage mask {stages:#x} which geometry cannot decode", layout.raw())]
    UnsupportedExecutionSet {
        layout: ObjectId,
        set_type: u32,
        stages: u32,
    },
    #[error("generated commands stream {stream} is not declared by layout {} with a nonzero stride", layout.raw())]
    InvalidStream { layout: ObjectId, stream: u32 },
    #[error("generated commands token offset overflows its own address space")]
    OffsetOverflow,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GeneratedIndexFormat {
    U8,
    U16,
    U32,
}

impl GeneratedIndexFormat {
    fn from_vulkan(kind: u32) -> Result<Self, Error> {
        match kind {
            VULKAN_INDEX_UINT8 => Ok(Self::U8),
            VULKAN_INDEX_UINT16 => Ok(Self::U16),
            VULKAN_INDEX_UINT32 => Ok(Self::U32),
            _ => Err(Error::UnsupportedIndexType { kind }),
        }
    }

    pub const fn bytes(self) -> u32 {
        match self {
            Self::U8 => 1,
            Self::U16 => 2,
            Self::U32 => 4,
        }
    }

    pub const fn restart(self) -> u32 {
        match self {
            Self::U8 => 0xff,
            Self::U16 => 0xffff,
            Self::U32 => 0xffff_ffff,
        }
    }

    pub const fn vulkan_raw(self) -> u32 {
        match self {
            Self::U8 => VULKAN_INDEX_UINT8,
            Self::U16 => VULKAN_INDEX_UINT16,
            Self::U32 => VULKAN_INDEX_UINT32,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GeneratedIndexBinding {
    pub buffer: ObjectId,
    pub offset: u64,
    pub format: GeneratedIndexFormat,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GeneratedVertexBinding {
    pub buffer: ObjectId,
    pub offset: u64,
    pub size: Option<u64>,
    pub stride: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GeneratedDraw {
    pub sub: u32,
    pub vertex_count: u32,
    pub index_count: u32,
    pub instance_count: u32,
    pub first_vertex: u32,
    pub first_index: u32,
    pub vertex_offset: i32,
    pub first_instance: u32,
    pub indexed: bool,
    pub pipeline: Option<ObjectId>,
    pub index: Option<GeneratedIndexBinding>,
    pub bindings: BTreeMap<u32, GeneratedVertexBinding>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GeneratedInvocation {
    Ext {
        layout: ObjectId,
        execution_set: ObjectId,
        indirect: BufferSlice,
        indirect_size: u64,
        max_sequence_count: u32,
        sequence_count: Option<BufferSlice>,
        max_draw_count: u32,
    },
    Nv {
        layout: ObjectId,
        streams: Vec<BufferSlice>,
        sequences_count: u32,
        count_buffer: Option<BufferSlice>,
        index_buffer: Option<BufferSlice>,
    },
}

#[derive(Default)]
struct SequenceState {
    pipeline: Option<ObjectId>,
    index: Option<GeneratedIndexBinding>,
    bindings: BTreeMap<u32, GeneratedVertexBinding>,
}

struct Decoder<'a> {
    capture: &'a crate::frame::Capture,
    contents: &'a BTreeMap<ObjectId, Vec<u8>>,
    collect_only: bool,
    draws: Vec<GeneratedDraw>,
    referenced: BTreeSet<ObjectId>,
}

impl GeneratedInvocation {
    pub fn primary_buffers(&self) -> Vec<ObjectId> {
        let mut buffers = Vec::new();
        let mut push = |buffer: ObjectId| {
            if !buffer.is_none() && !buffers.contains(&buffer) {
                buffers.push(buffer);
            }
        };
        match self {
            Self::Ext {
                indirect,
                sequence_count,
                ..
            } => {
                push(indirect.buffer);
                if let Some(slice) = sequence_count {
                    push(slice.buffer);
                }
            }
            Self::Nv {
                streams,
                count_buffer,
                index_buffer,
                ..
            } => {
                for stream in streams {
                    push(stream.buffer);
                }
                if let Some(slice) = count_buffer {
                    push(slice.buffer);
                }
                if let Some(slice) = index_buffer {
                    push(slice.buffer);
                }
            }
        }
        buffers
    }

    pub fn referenced_buffers(
        &self,
        capture: &crate::frame::Capture,
        contents: &BTreeMap<ObjectId, Vec<u8>>,
    ) -> Result<BTreeSet<ObjectId>, Error> {
        let mut decoder = Decoder {
            capture,
            contents,
            collect_only: true,
            draws: Vec::new(),
            referenced: BTreeSet::new(),
        };
        decoder.decode(self)?;
        Ok(decoder.referenced)
    }

    pub fn decode(
        &self,
        capture: &crate::frame::Capture,
        contents: &BTreeMap<ObjectId, Vec<u8>>,
    ) -> Result<Vec<GeneratedDraw>, Error> {
        let mut decoder = Decoder {
            capture,
            contents,
            collect_only: false,
            draws: Vec::new(),
            referenced: BTreeSet::new(),
        };
        decoder.decode(self)?;
        Ok(decoder.draws)
    }
}

impl<'a> Decoder<'a> {
    fn decode(&mut self, invocation: &GeneratedInvocation) -> Result<(), Error> {
        match invocation {
            GeneratedInvocation::Ext {
                layout,
                execution_set,
                indirect,
                indirect_size,
                max_sequence_count,
                sequence_count,
                max_draw_count,
            } => self.decode_ext(
                *layout,
                *execution_set,
                *indirect,
                *indirect_size,
                *max_sequence_count,
                *sequence_count,
                *max_draw_count,
            ),
            GeneratedInvocation::Nv {
                layout,
                streams,
                sequences_count,
                count_buffer,
                index_buffer,
            } => self.decode_nv(
                *layout,
                streams,
                *sequences_count,
                *count_buffer,
                *index_buffer,
            ),
        }
    }

    fn buffer(&self, buffer: ObjectId) -> Result<&'a [u8], Error> {
        self.contents
            .get(&buffer)
            .map(Vec::as_slice)
            .ok_or(Error::MissingBuffer { buffer })
    }

    fn read_slice(
        &self,
        buffer: ObjectId,
        data: &'a [u8],
        offset: u64,
        size: u64,
    ) -> Result<&'a [u8], Error> {
        let start = usize::try_from(offset).map_err(|_| Error::BufferRange {
            buffer,
            offset,
            size,
            available: data.len() as u64,
        })?;
        let end = usize::try_from(size)
            .ok()
            .and_then(|size| start.checked_add(size))
            .ok_or(Error::BufferRange {
                buffer,
                offset,
                size,
                available: data.len() as u64,
            })?;
        data.get(start..end).ok_or(Error::BufferRange {
            buffer,
            offset,
            size,
            available: data.len() as u64,
        })
    }

    fn read_u32(&self, buffer: ObjectId, data: &'a [u8], offset: u64) -> Result<u32, Error> {
        let bytes = self.read_slice(buffer, data, offset, 4)?;
        Ok(u32::from_le_bytes(
            bytes.try_into().expect("four-byte field"),
        ))
    }

    fn resolve_address(&mut self, address: u64, size: u64) -> Result<(ObjectId, u64), Error> {
        if address == 0 {
            return Err(Error::UnresolvedAddress { address, size });
        }
        for (&buffer, &base) in &self.capture.buffer_addresses {
            let Some(Object::Buffer(object)) =
                self.capture.objects.get(buffer).map(|entry| &entry.object)
            else {
                continue;
            };
            if address < base {
                continue;
            }
            let Some(offset) = address.checked_sub(base) else {
                continue;
            };
            if offset >= object.size {
                continue;
            }
            if size != 0 && offset.checked_add(size).is_none_or(|end| end > object.size) {
                continue;
            }
            self.referenced.insert(buffer);
            return Ok((buffer, offset));
        }
        Err(Error::UnresolvedAddress { address, size })
    }

    fn decode_ext(
        &mut self,
        layout_id: ObjectId,
        execution_set_id: ObjectId,
        indirect: BufferSlice,
        indirect_size: u64,
        max_sequence_count: u32,
        sequence_count: Option<BufferSlice>,
        max_draw_count: u32,
    ) -> Result<(), Error> {
        let layout = match self
            .capture
            .objects
            .get(layout_id)
            .map(|entry| &entry.object)
        {
            Some(Object::IndirectCommandsLayoutExt(layout)) => layout.clone(),
            _ => return Err(Error::MissingLayout { layout: layout_id }),
        };
        let action = layout.action().ok_or(Error::UnsupportedAction {
            layout: layout_id,
            kind: 0,
        })?;
        if !matches!(
            action,
            godray_model::vulkan::GeneratedAction::Draw
                | godray_model::vulkan::GeneratedAction::DrawIndexed
                | godray_model::vulkan::GeneratedAction::DrawCount
                | godray_model::vulkan::GeneratedAction::DrawIndexedCount
        ) {
            return Err(Error::UnsupportedAction {
                layout: layout_id,
                kind: 0,
            });
        }
        let indirect_data = self.buffer(indirect.buffer)?;
        let sequences = match sequence_count {
            Some(slice) => {
                let data = self.buffer(slice.buffer)?;
                let value = self.read_u32(slice.buffer, data, slice.offset)?;
                value.min(max_sequence_count)
            }
            None => max_sequence_count,
        };
        let execution_set = if execution_set_id.is_none() {
            None
        } else {
            match self
                .capture
                .objects
                .get(execution_set_id)
                .map(|entry| &entry.object)
            {
                Some(Object::IndirectExecutionSet(set)) => Some(set.clone()),
                _ => {
                    return Err(Error::MissingLayout {
                        layout: execution_set_id,
                    });
                }
            }
        };
        for sequence in 0..sequences {
            let sequence_base = u64::from(sequence)
                .checked_mul(u64::from(layout.stride))
                .ok_or(Error::OffsetOverflow)?;
            let mut state = SequenceState::default();
            for token in &layout.tokens {
                let token_offset = u64::from(token.offset);
                let relative = sequence_base
                    .checked_add(token_offset)
                    .ok_or(Error::OffsetOverflow)?;
                let token_data = |size: u64| -> Result<&'a [u8], Error> {
                    let end = relative.checked_add(size).ok_or(Error::OffsetOverflow)?;
                    if end > indirect_size {
                        return Err(Error::BufferRange {
                            buffer: indirect.buffer,
                            offset: relative,
                            size,
                            available: indirect_size,
                        });
                    }
                    let absolute = indirect
                        .offset
                        .checked_add(relative)
                        .ok_or(Error::OffsetOverflow)?;
                    self.read_slice(indirect.buffer, indirect_data, absolute, size)
                };
                match token.kind {
                    TOKEN_EXECUTION_SET => {
                        let ExtIndirectTokenData::ExecutionSet { set_type, stages } = token.data
                        else {
                            return Err(Error::UnsupportedToken {
                                layout: layout_id,
                                kind: token.kind,
                            });
                        };
                        let Some(set) = execution_set.as_ref() else {
                            return Err(Error::MissingExecutionSet { layout: layout_id });
                        };
                        match set_type {
                            EXECUTION_SET_PIPELINES => {
                                if set.kind != EXECUTION_SET_PIPELINES {
                                    return Err(Error::UnsupportedExecutionSet {
                                        layout: layout_id,
                                        set_type,
                                        stages,
                                    });
                                }
                                let bytes = token_data(4)?;
                                let index =
                                    u32::from_le_bytes(bytes.try_into().expect("four bytes"));
                                let Some(pipeline) = set.pipeline(index).filter(|id| !id.is_none())
                                else {
                                    return Err(Error::ExecutionSetIndex {
                                        layout: layout_id,
                                        index,
                                    });
                                };
                                state.pipeline = Some(pipeline);
                            }
                            EXECUTION_SET_SHADERS => {
                                if set.kind != EXECUTION_SET_SHADERS {
                                    return Err(Error::UnsupportedExecutionSet {
                                        layout: layout_id,
                                        set_type,
                                        stages,
                                    });
                                }
                                let count = u64::from(stages.count_ones());
                                let bytes = token_data(count * 4)?;
                                for chunk in bytes.as_chunks::<4>().0 {
                                    let index = u32::from_le_bytes(*chunk);
                                    if set.shader(index).is_none_or(|id| id.is_none()) {
                                        return Err(Error::ExecutionSetIndex {
                                            layout: layout_id,
                                            index,
                                        });
                                    }
                                }
                            }
                            _ => {
                                return Err(Error::UnsupportedExecutionSet {
                                    layout: layout_id,
                                    set_type,
                                    stages,
                                });
                            }
                        }
                    }
                    TOKEN_PUSH_CONSTANT => {
                        let ExtIndirectTokenData::PushConstant { size, .. } = token.data else {
                            return Err(Error::UnsupportedToken {
                                layout: layout_id,
                                kind: token.kind,
                            });
                        };
                        token_data(u64::from(size))?;
                    }
                    TOKEN_SEQUENCE_INDEX => {}
                    TOKEN_INDEX_BUFFER => {
                        let ExtIndirectTokenData::IndexBuffer { mode } = token.data else {
                            return Err(Error::UnsupportedToken {
                                layout: layout_id,
                                kind: token.kind,
                            });
                        };
                        let bytes = token_data(INDEX_COMMAND_FIELDS)?;
                        let address =
                            u64::from_le_bytes(bytes[0..8].try_into().expect("eight bytes"));
                        let size = u32::from_le_bytes(bytes[8..12].try_into().expect("four bytes"));
                        let kind =
                            u32::from_le_bytes(bytes[12..16].try_into().expect("four bytes"));
                        let format = match mode {
                            VULKAN_INDEX_BUFFER_MODE => GeneratedIndexFormat::from_vulkan(kind)?,
                            DXGI_INDEX_BUFFER_MODE => match kind {
                                DXGI_FORMAT_R8_UINT => GeneratedIndexFormat::U8,
                                DXGI_FORMAT_R16_UINT => GeneratedIndexFormat::U16,
                                DXGI_FORMAT_R32_UINT => GeneratedIndexFormat::U32,
                                _ => return Err(Error::UnsupportedIndexType { kind }),
                            },
                            _ => return Err(Error::UnsupportedIndexMode { mode }),
                        };
                        let (buffer, offset) = self.resolve_address(address, u64::from(size))?;
                        state.index = Some(GeneratedIndexBinding {
                            buffer,
                            offset,
                            format,
                        });
                    }
                    TOKEN_VERTEX_BUFFER => {
                        let ExtIndirectTokenData::VertexBuffer { binding } = token.data else {
                            return Err(Error::UnsupportedToken {
                                layout: layout_id,
                                kind: token.kind,
                            });
                        };
                        let bytes = token_data(VERTEX_STRIDE_BYTES)?;
                        let address =
                            u64::from_le_bytes(bytes[0..8].try_into().expect("eight bytes"));
                        let size = u32::from_le_bytes(bytes[8..12].try_into().expect("four bytes"));
                        let stride =
                            u32::from_le_bytes(bytes[12..16].try_into().expect("four bytes"));
                        let (buffer, offset) = self.resolve_address(address, u64::from(size))?;
                        state.bindings.insert(
                            binding,
                            GeneratedVertexBinding {
                                buffer,
                                offset,
                                size: Some(u64::from(size)),
                                stride: Some(u64::from(stride)),
                            },
                        );
                    }
                    TOKEN_DRAW => {
                        if self.collect_only {
                            continue;
                        }
                        let bytes = token_data(16)?;
                        let word = |index: usize| {
                            u32::from_le_bytes(
                                bytes[index * 4..index * 4 + 4]
                                    .try_into()
                                    .expect("four bytes"),
                            )
                        };
                        self.push_draw(&state, false, word(0), 0, word(1), word(2), 0, 0, word(3));
                    }
                    TOKEN_DRAW_INDEXED => {
                        if self.collect_only {
                            continue;
                        }
                        let bytes = token_data(INDEXED_DRAW_FIELDS)?;
                        let word = |index: usize| {
                            u32::from_le_bytes(
                                bytes[index * 4..index * 4 + 4]
                                    .try_into()
                                    .expect("four bytes"),
                            )
                        };
                        self.push_draw(
                            &state,
                            true,
                            0,
                            word(0),
                            word(1),
                            0,
                            word(2),
                            word(3) as i32,
                            word(4),
                        );
                    }
                    TOKEN_DRAW_COUNT | TOKEN_DRAW_INDEXED_COUNT => {
                        let bytes = token_data(COUNT_HEADER_BYTES)?;
                        let address =
                            u64::from_le_bytes(bytes[0..8].try_into().expect("eight bytes"));
                        let stride =
                            u32::from_le_bytes(bytes[8..12].try_into().expect("four bytes"));
                        let command_count =
                            u32::from_le_bytes(bytes[12..16].try_into().expect("four bytes"));
                        let (buffer, base) = self.resolve_address(address, 0)?;
                        if self.collect_only {
                            continue;
                        }
                        let count = command_count.min(max_draw_count);
                        let data = self.buffer(buffer)?;
                        let indexed = token.kind == TOKEN_DRAW_INDEXED_COUNT;
                        let fields = if indexed {
                            INDEXED_DRAW_FIELDS
                        } else {
                            DRAW_COMMAND_FIELDS
                        };
                        if count == 0 {
                            continue;
                        }
                        if u64::from(stride) < fields {
                            return Err(Error::BufferRange {
                                buffer,
                                offset: base,
                                size: fields,
                                available: data.len() as u64,
                            });
                        }
                        for command in 0..u64::from(count) {
                            let offset = base
                                .checked_add(
                                    command
                                        .checked_mul(u64::from(stride))
                                        .ok_or(Error::OffsetOverflow)?,
                                )
                                .ok_or(Error::OffsetOverflow)?;
                            let bytes = self.read_slice(buffer, data, offset, fields)?;
                            let word = |index: usize| {
                                u32::from_le_bytes(
                                    bytes[index * 4..index * 4 + 4]
                                        .try_into()
                                        .expect("four bytes"),
                                )
                            };
                            if indexed {
                                self.push_draw(
                                    &state,
                                    true,
                                    0,
                                    word(0),
                                    word(1),
                                    0,
                                    word(2),
                                    word(3) as i32,
                                    word(4),
                                );
                            } else {
                                self.push_draw(
                                    &state,
                                    false,
                                    word(0),
                                    0,
                                    word(1),
                                    word(2),
                                    0,
                                    0,
                                    word(3),
                                );
                            }
                        }
                    }
                    TOKEN_DISPATCH
                    | TOKEN_DRAW_MESH_TASKS
                    | TOKEN_DRAW_MESH_TASKS_NV
                    | TOKEN_DRAW_MESH_TASKS_COUNT
                    | TOKEN_DRAW_MESH_TASKS_COUNT_NV
                    | TOKEN_TRACE_RAYS2 => {
                        return Err(Error::UnsupportedAction {
                            layout: layout_id,
                            kind: token.kind,
                        });
                    }
                    kind => {
                        return Err(Error::UnsupportedToken {
                            layout: layout_id,
                            kind,
                        });
                    }
                }
            }
        }
        Ok(())
    }

    fn decode_nv(
        &mut self,
        layout_id: ObjectId,
        streams: &[BufferSlice],
        sequences_count: u32,
        count_buffer: Option<BufferSlice>,
        index_buffer: Option<BufferSlice>,
    ) -> Result<(), Error> {
        let layout = match self
            .capture
            .objects
            .get(layout_id)
            .map(|entry| &entry.object)
        {
            Some(Object::IndirectCommandsLayoutNv(layout)) => layout.clone(),
            _ => return Err(Error::MissingLayout { layout: layout_id }),
        };
        let action = layout.action().ok_or(Error::UnsupportedAction {
            layout: layout_id,
            kind: 0,
        })?;
        if !matches!(
            action,
            godray_model::vulkan::GeneratedAction::Draw
                | godray_model::vulkan::GeneratedAction::DrawIndexed
        ) {
            return Err(Error::UnsupportedAction {
                layout: layout_id,
                kind: 0,
            });
        }
        let count = match count_buffer {
            Some(slice) => {
                let data = self.buffer(slice.buffer)?;
                let value = self.read_u32(slice.buffer, data, slice.offset)?;
                value.min(sequences_count)
            }
            None => sequences_count,
        };
        let sequence_indices = if layout.flags & LAYOUT_NV_INDEXED_SEQUENCES != 0 {
            let Some(slice) = index_buffer else {
                return Err(Error::SequenceIndex {
                    buffer: ObjectId::NONE,
                    offset: 0,
                });
            };
            let data = self.buffer(slice.buffer)?;
            let mut indices = Vec::with_capacity(count as usize);
            for sequence in 0..u64::from(count) {
                let offset = sequence
                    .checked_mul(4)
                    .and_then(|shift| slice.offset.checked_add(shift))
                    .ok_or(Error::OffsetOverflow)?;
                let value = match data.get(offset as usize..offset as usize + 4) {
                    Some(bytes) => u32::from_le_bytes(bytes.try_into().expect("four bytes")),
                    None => {
                        return Err(Error::SequenceIndex {
                            buffer: slice.buffer,
                            offset,
                        });
                    }
                };
                indices.push(u64::from(value));
            }
            Some(indices)
        } else {
            None
        };
        for sequence in 0..count {
            let used = sequence_indices
                .as_ref()
                .and_then(|indices| indices.get(sequence as usize).copied())
                .unwrap_or_else(|| u64::from(sequence));
            let mut state = SequenceState::default();
            for token in &layout.tokens {
                let stream_index = token.stream as usize;
                let Some(stream) = streams.get(stream_index) else {
                    return Err(Error::InvalidStream {
                        layout: layout_id,
                        stream: token.stream,
                    });
                };
                let Some(&stride) = layout.stream_strides.get(stream_index) else {
                    return Err(Error::InvalidStream {
                        layout: layout_id,
                        stream: token.stream,
                    });
                };
                if stride == 0 {
                    return Err(Error::InvalidStream {
                        layout: layout_id,
                        stream: token.stream,
                    });
                }
                let absolute = used
                    .checked_mul(u64::from(stride))
                    .and_then(|shift| u64::from(token.offset).checked_add(shift))
                    .and_then(|shift| stream.offset.checked_add(shift))
                    .ok_or(Error::OffsetOverflow)?;
                let data = self.buffer(stream.buffer)?;
                let token_data = |size: u64| -> Result<&'a [u8], Error> {
                    self.read_slice(stream.buffer, data, absolute, size)
                };
                match token.kind {
                    TOKEN_NV_SHADER_GROUP | TOKEN_NV_STATE_FLAGS => {
                        token_data(4)?;
                    }
                    TOKEN_NV_PUSH_CONSTANT => {
                        let size = token.push_constant.map_or(0, |push| u64::from(push.size));
                        token_data(size)?;
                    }
                    TOKEN_NV_INDEX_BUFFER => {
                        let bytes = token_data(INDEX_COMMAND_FIELDS)?;
                        let address =
                            u64::from_le_bytes(bytes[0..8].try_into().expect("eight bytes"));
                        let size = u32::from_le_bytes(bytes[8..12].try_into().expect("four bytes"));
                        let raw_type =
                            u32::from_le_bytes(bytes[12..16].try_into().expect("four bytes"));
                        let mapped = token
                            .index_type_values
                            .iter()
                            .position(|value| *value == raw_type)
                            .and_then(|index| token.index_types.get(index).copied())
                            .unwrap_or(raw_type);
                        let format = GeneratedIndexFormat::from_vulkan(mapped)?;
                        let (buffer, offset) = self.resolve_address(address, u64::from(size))?;
                        state.index = Some(GeneratedIndexBinding {
                            buffer,
                            offset,
                            format,
                        });
                    }
                    TOKEN_NV_VERTEX_BUFFER => {
                        let bytes = token_data(VERTEX_STRIDE_BYTES)?;
                        let address =
                            u64::from_le_bytes(bytes[0..8].try_into().expect("eight bytes"));
                        let size = u32::from_le_bytes(bytes[8..12].try_into().expect("four bytes"));
                        let stride =
                            u32::from_le_bytes(bytes[12..16].try_into().expect("four bytes"));
                        let (buffer, offset) = self.resolve_address(address, u64::from(size))?;
                        let stride = token.vertex_dynamic_stride.then_some(u64::from(stride));
                        state.bindings.insert(
                            token.vertex_binding_unit,
                            GeneratedVertexBinding {
                                buffer,
                                offset,
                                size: Some(u64::from(size)),
                                stride,
                            },
                        );
                    }
                    TOKEN_NV_DRAW_INDEXED => {
                        if self.collect_only {
                            continue;
                        }
                        let bytes = token_data(INDEXED_DRAW_FIELDS)?;
                        let word = |index: usize| {
                            u32::from_le_bytes(
                                bytes[index * 4..index * 4 + 4]
                                    .try_into()
                                    .expect("four bytes"),
                            )
                        };
                        self.push_draw(
                            &state,
                            true,
                            0,
                            word(0),
                            word(1),
                            0,
                            word(2),
                            word(3) as i32,
                            word(4),
                        );
                    }
                    TOKEN_NV_DRAW => {
                        if self.collect_only {
                            continue;
                        }
                        let bytes = token_data(DRAW_COMMAND_FIELDS)?;
                        let word = |index: usize| {
                            u32::from_le_bytes(
                                bytes[index * 4..index * 4 + 4]
                                    .try_into()
                                    .expect("four bytes"),
                            )
                        };
                        self.push_draw(&state, false, word(0), 0, word(1), word(2), 0, 0, word(3));
                    }
                    TOKEN_NV_DISPATCH
                    | TOKEN_NV_DRAW_TASKS
                    | TOKEN_NV_DRAW_MESH_TASKS
                    | TOKEN_NV_PIPELINE => {
                        return Err(Error::UnsupportedAction {
                            layout: layout_id,
                            kind: token.kind,
                        });
                    }
                    kind => {
                        return Err(Error::UnsupportedToken {
                            layout: layout_id,
                            kind,
                        });
                    }
                }
            }
        }
        Ok(())
    }

    fn push_draw(
        &mut self,
        state: &SequenceState,
        indexed: bool,
        vertex_count: u32,
        index_count: u32,
        instance_count: u32,
        first_vertex: u32,
        first_index: u32,
        vertex_offset: i32,
        first_instance: u32,
    ) {
        let sub = self.draws.len() as u32;
        self.draws.push(GeneratedDraw {
            sub,
            vertex_count,
            index_count,
            instance_count,
            first_vertex,
            first_index,
            vertex_offset,
            first_instance,
            indexed,
            pipeline: state.pipeline,
            index: state.index,
            bindings: state.bindings.clone(),
        });
    }
}
