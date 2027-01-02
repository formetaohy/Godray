use std::ffi::{c_char, c_void};

use godray_core::ObjectId;
use godray_core::binary::{Reader, Writer};

use crate::codec::{get_bytes, get_vec, put_bytes, put_vec};
use crate::error::Result;
use crate::vulkan::PipelineStage;

pub const PIPELINE_BIND_POINT_EXECUTION_GRAPH_AMDX: u32 = 1_000_134_000;
pub const PIPELINE_CREATE_2_EXECUTION_GRAPH_BIT_AMDX: u64 = 0x1_0000_0000;
pub const STRUCTURE_TYPE_EXECUTION_GRAPH_PIPELINE_SCRATCH_SIZE_AMDX: i32 = 1_000_134_002;
pub const STRUCTURE_TYPE_EXECUTION_GRAPH_PIPELINE_CREATE_INFO_AMDX: i32 = 1_000_134_003;
pub const STRUCTURE_TYPE_PIPELINE_SHADER_STAGE_NODE_CREATE_INFO_AMDX: i32 = 1_000_134_004;
pub const SHADER_INDEX_UNUSED_AMDX: u32 = u32::MAX;

#[repr(C)]
pub struct PipelineShaderStageNodeCreateInfoAmdx {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub p_name: *const c_char,
    pub index: u32,
}

#[repr(C)]
pub struct ExecutionGraphPipelineCreateInfoAmdx {
    pub s_type: i32,
    pub p_next: *const c_void,
    pub flags: u32,
    pub stage_count: u32,
    pub p_stages: *const c_void,
    pub p_library_info: *const c_void,
    pub layout: u64,
    pub base_pipeline_handle: u64,
    pub base_pipeline_index: i32,
}

#[repr(C)]
pub struct ExecutionGraphPipelineScratchSizeAmdx {
    pub s_type: i32,
    pub p_next: *mut c_void,
    pub min_size: u64,
    pub max_size: u64,
    pub size_granularity: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct DispatchGraphInfoAmdx {
    pub node_index: u32,
    pub payload_count: u32,
    pub payloads: u64,
    pub payload_stride: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct DispatchGraphCountInfoAmdx {
    pub count: u32,
    pub infos: u64,
    pub stride: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PipelineStageNode {
    pub name: Option<String>,
    pub index: u32,
}

impl PipelineStageNode {
    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        match &self.name {
            Some(name) => {
                writer.bool(true);
                writer.string(name)?;
            }
            None => writer.bool(false),
        }
        writer.u32(self.index);
        Ok(())
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            name: reader.bool()?.then(|| reader.string()).transpose()?,
            index: reader.u32()?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExecutionGraphNode {
    pub node_index: u32,
    pub name: String,
    pub index: u32,
}

impl ExecutionGraphNode {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u32(self.node_index);
        writer.string(&self.name)?;
        writer.u32(self.index);
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            node_index: reader.u32()?,
            name: reader.string()?,
            index: reader.u32()?,
        })
    }
}

#[derive(Clone, Debug)]
pub struct ExecutionGraphPipeline {
    pub layout: ObjectId,
    pub stages: Vec<PipelineStage>,
    pub libraries: Vec<ObjectId>,
    pub base_pipeline: Option<ObjectId>,
    pub flags: u32,
    pub flags2: u64,
    pub nodes: Vec<ExecutionGraphNode>,
}

impl ExecutionGraphPipeline {
    pub fn record_node(&mut self, node: ExecutionGraphNode) {
        self.nodes
            .retain(|existing| existing.node_index != node.node_index);
        self.nodes.push(node);
        self.nodes.sort_unstable_by_key(|node| node.node_index);
        self.nodes.dedup_by_key(|node| node.node_index);
    }

    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u32(self.layout.raw());
        put_vec(writer, &self.stages, |writer, stage| stage.encode(writer))?;
        put_vec(writer, &self.libraries, |writer, library| {
            writer.u32(library.raw());
            Ok(())
        })?;
        match self.base_pipeline {
            Some(base) => {
                writer.bool(true);
                writer.u32(base.raw());
            }
            None => writer.bool(false),
        }
        writer.u32(self.flags);
        writer.u64(self.flags2);
        put_vec(writer, &self.nodes, |writer, node| node.encode(writer))
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            layout: crate::vulkan::command::read_object(reader)?,
            stages: get_vec(reader, PipelineStage::decode)?,
            libraries: get_vec(reader, crate::vulkan::command::read_object)?,
            base_pipeline: reader
                .bool()?
                .then(|| -> Result<ObjectId> { crate::vulkan::command::read_object(reader) })
                .transpose()?,
            flags: reader.u32()?,
            flags2: reader.u64()?,
            nodes: get_vec(reader, ExecutionGraphNode::decode)?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GraphDispatchInfo {
    pub node_index: u32,
    pub payload_stride: u64,
    pub payloads: Vec<Vec<u8>>,
}

impl GraphDispatchInfo {
    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u32(self.node_index);
        writer.u64(self.payload_stride);
        put_vec(writer, &self.payloads, |writer, payload| {
            put_bytes(writer, payload)
        })
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            node_index: reader.u32()?,
            payload_stride: reader.u64()?,
            payloads: get_vec(reader, get_bytes)?,
        })
    }
}
