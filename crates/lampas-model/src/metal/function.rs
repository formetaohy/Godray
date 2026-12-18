use std::collections::BTreeMap;

use lampas_core::ObjectId;
use lampas_core::binary::{Reader, Writer};

use crate::error::Result;

use super::pipeline::unknown_tag;

pub const RENDER_STAGE_VERTEX: u32 = 1;
pub const RENDER_STAGE_FRAGMENT: u32 = 2;
pub const RENDER_STAGE_TILE: u32 = 4;
pub const RENDER_STAGE_OBJECT: u32 = 8;
pub const RENDER_STAGE_MESH: u32 = 16;

pub const fn render_stage_name(stage: u32) -> &'static str {
    match stage {
        RENDER_STAGE_VERTEX => "vertex",
        RENDER_STAGE_FRAGMENT => "fragment",
        RENDER_STAGE_TILE => "tile",
        RENDER_STAGE_OBJECT => "object",
        RENDER_STAGE_MESH => "mesh",
        _ => "stage",
    }
}

pub const fn is_render_stage(stage: u32) -> bool {
    matches!(
        stage,
        RENDER_STAGE_VERTEX
            | RENDER_STAGE_FRAGMENT
            | RENDER_STAGE_TILE
            | RENDER_STAGE_OBJECT
            | RENDER_STAGE_MESH
    )
}

pub const fn is_render_binding_stage(stage: u32) -> bool {
    matches!(
        stage,
        RENDER_STAGE_VERTEX | RENDER_STAGE_FRAGMENT | RENDER_STAGE_TILE
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FunctionTableDesc {
    pub pipeline: ObjectId,
    pub stage: u32,
    pub function_count: u32,
}

impl FunctionTableDesc {
    pub fn encode(&self, writer: &mut Writer) {
        writer.u32(self.pipeline.raw());
        writer.u32(self.stage);
        writer.u32(self.function_count);
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            pipeline: ObjectId::from_raw(reader.u32()?),
            stage: reader.u32()?,
            function_count: reader.u32()?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FunctionBufferBinding {
    pub buffer: Option<ObjectId>,
    pub offset: u64,
}

impl FunctionBufferBinding {
    fn encode(&self, writer: &mut Writer) {
        match self.buffer {
            Some(buffer) => {
                writer.bool(true);
                writer.u32(buffer.raw());
            }
            None => writer.bool(false),
        }
        writer.u64(self.offset);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let buffer = if reader.bool()? {
            Some(ObjectId::from_raw(reader.u32()?))
        } else {
            None
        };
        Ok(Self {
            buffer,
            offset: reader.u64()?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FunctionTableState {
    Visible {
        functions: BTreeMap<u32, Option<ObjectId>>,
    },
    Intersection {
        functions: BTreeMap<u32, Option<ObjectId>>,
        buffers: BTreeMap<u32, FunctionBufferBinding>,
        visible_function_tables: BTreeMap<u32, Option<ObjectId>>,
        opaque_triangles: BTreeMap<u32, u64>,
        opaque_curves: BTreeMap<u32, u64>,
    },
}

fn encode_optional_objects(
    writer: &mut Writer,
    values: &BTreeMap<u32, Option<ObjectId>>,
) -> Result<()> {
    writer.count(values.len())?;
    for (&index, value) in values {
        writer.u32(index);
        match value {
            Some(id) => {
                writer.bool(true);
                writer.u32(id.raw());
            }
            None => writer.bool(false),
        }
    }
    Ok(())
}

fn decode_optional_objects(reader: &mut Reader<'_>) -> Result<BTreeMap<u32, Option<ObjectId>>> {
    let count = reader.count()?;
    let mut values = BTreeMap::new();
    for _ in 0..count {
        let index = reader.u32()?;
        let id = if reader.bool()? {
            Some(ObjectId::from_raw(reader.u32()?))
        } else {
            None
        };
        values.insert(index, id);
    }
    Ok(values)
}

fn encode_u64_map(writer: &mut Writer, values: &BTreeMap<u32, u64>) -> Result<()> {
    writer.count(values.len())?;
    for (&index, value) in values {
        writer.u32(index);
        writer.u64(*value);
    }
    Ok(())
}

fn decode_u64_map(reader: &mut Reader<'_>) -> Result<BTreeMap<u32, u64>> {
    let count = reader.count()?;
    let mut values = BTreeMap::new();
    for _ in 0..count {
        let index = reader.u32()?;
        let value = reader.u64()?;
        values.insert(index, value);
    }
    Ok(values)
}

impl FunctionTableState {
    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        match self {
            Self::Visible { functions } => {
                writer.u8(0);
                encode_optional_objects(writer, functions)?;
            }
            Self::Intersection {
                functions,
                buffers,
                visible_function_tables,
                opaque_triangles,
                opaque_curves,
            } => {
                writer.u8(1);
                encode_optional_objects(writer, functions)?;
                writer.count(buffers.len())?;
                for (&index, binding) in buffers {
                    writer.u32(index);
                    binding.encode(writer);
                }
                encode_optional_objects(writer, visible_function_tables)?;
                encode_u64_map(writer, opaque_triangles)?;
                encode_u64_map(writer, opaque_curves)?;
            }
        }
        Ok(())
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        match reader.u8()? {
            0 => Ok(Self::Visible {
                functions: decode_optional_objects(reader)?,
            }),
            1 => {
                let functions = decode_optional_objects(reader)?;
                let count = reader.count()?;
                let mut buffers = BTreeMap::new();
                for _ in 0..count {
                    let index = reader.u32()?;
                    buffers.insert(index, FunctionBufferBinding::decode(reader)?);
                }
                let visible_function_tables = decode_optional_objects(reader)?;
                let opaque_triangles = decode_u64_map(reader)?;
                let opaque_curves = decode_u64_map(reader)?;
                Ok(Self::Intersection {
                    functions,
                    buffers,
                    visible_function_tables,
                    opaque_triangles,
                    opaque_curves,
                })
            }
            value => Err(unknown_tag("metal function table state", value)),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FunctionHandle {
    Function {
        function: ObjectId,
    },
    BinaryFunction {
        binary: ObjectId,
    },
    ComputePipelineName {
        pipeline: ObjectId,
        name: String,
    },
    ComputePipelineFunction {
        pipeline: ObjectId,
        function: ObjectId,
    },
    ComputePipelineBinary {
        pipeline: ObjectId,
        binary: ObjectId,
    },
    RenderPipelineName {
        pipeline: ObjectId,
        name: String,
        stage: u32,
    },
    RenderPipelineFunction {
        pipeline: ObjectId,
        function: ObjectId,
        stage: u32,
    },
    RenderPipelineBinary {
        pipeline: ObjectId,
        binary: ObjectId,
        stage: u32,
    },
}

impl FunctionHandle {
    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        match self {
            Self::Function { function } => {
                writer.u8(0);
                writer.u32(function.raw());
            }
            Self::BinaryFunction { binary } => {
                writer.u8(1);
                writer.u32(binary.raw());
            }
            Self::ComputePipelineName { pipeline, name } => {
                writer.u8(2);
                writer.u32(pipeline.raw());
                writer.string(name)?;
            }
            Self::ComputePipelineFunction { pipeline, function } => {
                writer.u8(3);
                writer.u32(pipeline.raw());
                writer.u32(function.raw());
            }
            Self::ComputePipelineBinary { pipeline, binary } => {
                writer.u8(4);
                writer.u32(pipeline.raw());
                writer.u32(binary.raw());
            }
            Self::RenderPipelineName {
                pipeline,
                name,
                stage,
            } => {
                writer.u8(5);
                writer.u32(pipeline.raw());
                writer.string(name)?;
                writer.u32(*stage);
            }
            Self::RenderPipelineFunction {
                pipeline,
                function,
                stage,
            } => {
                writer.u8(6);
                writer.u32(pipeline.raw());
                writer.u32(function.raw());
                writer.u32(*stage);
            }
            Self::RenderPipelineBinary {
                pipeline,
                binary,
                stage,
            } => {
                writer.u8(7);
                writer.u32(pipeline.raw());
                writer.u32(binary.raw());
                writer.u32(*stage);
            }
        }
        Ok(())
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        match reader.u8()? {
            0 => Ok(Self::Function {
                function: ObjectId::from_raw(reader.u32()?),
            }),
            1 => Ok(Self::BinaryFunction {
                binary: ObjectId::from_raw(reader.u32()?),
            }),
            2 => Ok(Self::ComputePipelineName {
                pipeline: ObjectId::from_raw(reader.u32()?),
                name: reader.string()?,
            }),
            3 => Ok(Self::ComputePipelineFunction {
                pipeline: ObjectId::from_raw(reader.u32()?),
                function: ObjectId::from_raw(reader.u32()?),
            }),
            4 => Ok(Self::ComputePipelineBinary {
                pipeline: ObjectId::from_raw(reader.u32()?),
                binary: ObjectId::from_raw(reader.u32()?),
            }),
            5 => Ok(Self::RenderPipelineName {
                pipeline: ObjectId::from_raw(reader.u32()?),
                name: reader.string()?,
                stage: reader.u32()?,
            }),
            6 => Ok(Self::RenderPipelineFunction {
                pipeline: ObjectId::from_raw(reader.u32()?),
                function: ObjectId::from_raw(reader.u32()?),
                stage: reader.u32()?,
            }),
            7 => Ok(Self::RenderPipelineBinary {
                pipeline: ObjectId::from_raw(reader.u32()?),
                binary: ObjectId::from_raw(reader.u32()?),
                stage: reader.u32()?,
            }),
            value => Err(unknown_tag("metal function handle", value)),
        }
    }
}
