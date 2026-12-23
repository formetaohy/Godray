use godray_core::ObjectId;
use godray_core::binary::{Reader, Writer};

use super::{get_option_object, put_option_object};
use crate::error::{Error, Result};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum IdentifierKind {
    Shader,
    Program,
}

impl IdentifierKind {
    const fn code(self) -> u8 {
        match self {
            Self::Shader => 0,
            Self::Program => 1,
        }
    }

    const fn from_code(code: u8) -> Option<Self> {
        match code {
            0 => Some(Self::Shader),
            1 => Some(Self::Program),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShaderExport {
    pub name: String,
    pub rename: Option<String>,
    pub flags: u32,
}

impl ShaderExport {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.string(&self.name)?;
        put_optional_string(writer, &self.rename)?;
        writer.u32(self.flags);
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            name: reader.string()?,
            rename: get_optional_string(reader)?,
            flags: reader.u32()?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NodeId {
    pub name: String,
    pub array_index: u32,
}

impl NodeId {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.string(&self.name)?;
        writer.u32(self.array_index);
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            name: reader.string()?,
            array_index: reader.u32()?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NodeOutputOverride {
    pub output_index: u32,
    pub new_name: Option<NodeId>,
    pub allow_sparse_nodes: Option<bool>,
    pub max_records: Option<u32>,
    pub max_records_shared_with_output_index: Option<u32>,
}

impl NodeOutputOverride {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u32(self.output_index);
        put_optional_node_id(writer, self.new_name.as_ref())?;
        put_optional_bool(writer, self.allow_sparse_nodes);
        put_optional_u32(writer, self.max_records);
        put_optional_u32(writer, self.max_records_shared_with_output_index);
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            output_index: reader.u32()?,
            new_name: get_optional_node_id(reader)?,
            allow_sparse_nodes: get_optional_bool(reader)?,
            max_records: get_optional_u32(reader)?,
            max_records_shared_with_output_index: get_optional_u32(reader)?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NodeOverrides {
    pub local_root_arguments_table_index: Option<u32>,
    pub program_entry: Option<bool>,
    pub new_name: Option<NodeId>,
    pub share_input_of: Option<NodeId>,
    pub dispatch_grid: Option<[u32; 3]>,
    pub max_dispatch_grid: Option<[u32; 3]>,
    pub output_overrides: Vec<NodeOutputOverride>,
}

impl NodeOverrides {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        put_optional_u32(writer, self.local_root_arguments_table_index);
        put_optional_bool(writer, self.program_entry);
        put_optional_node_id(writer, self.new_name.as_ref())?;
        put_optional_node_id(writer, self.share_input_of.as_ref())?;
        put_optional_grid(writer, self.dispatch_grid);
        put_optional_grid(writer, self.max_dispatch_grid);
        writer.count(self.output_overrides.len())?;
        for output in &self.output_overrides {
            output.encode(writer)?;
        }
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let local_root_arguments_table_index = get_optional_u32(reader)?;
        let program_entry = get_optional_bool(reader)?;
        let new_name = get_optional_node_id(reader)?;
        let share_input_of = get_optional_node_id(reader)?;
        let dispatch_grid = get_optional_grid(reader)?;
        let max_dispatch_grid = get_optional_grid(reader)?;
        let count = reader.count()?;
        let mut output_overrides = Vec::with_capacity(count.min(1 << 16));
        for _ in 0..count {
            output_overrides.push(NodeOutputOverride::decode(reader)?);
        }
        Ok(Self {
            local_root_arguments_table_index,
            program_entry,
            new_name,
            share_input_of,
            dispatch_grid,
            max_dispatch_grid,
            output_overrides,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkGraphNode {
    pub node_type: u32,
    pub shader: String,
    pub overrides_type: u32,
    pub overrides: NodeOverrides,
}

impl WorkGraphNode {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u32(self.node_type);
        writer.string(&self.shader)?;
        writer.u32(self.overrides_type);
        self.overrides.encode(writer)
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            node_type: reader.u32()?,
            shader: reader.string()?,
            overrides_type: reader.u32()?,
            overrides: NodeOverrides::decode(reader)?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutputLinkageElement {
    pub semantic_name: String,
    pub semantic_index: u32,
    pub start_component: u8,
    pub component_count: u8,
}

impl OutputLinkageElement {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.string(&self.semantic_name)?;
        writer.u32(self.semantic_index);
        writer.u8(self.start_component);
        writer.u8(self.component_count);
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            semantic_name: reader.string()?,
            semantic_index: reader.u32()?,
            start_component: reader.u8()?,
            component_count: reader.u8()?,
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum StateSubobject {
    StateObjectConfig {
        flags: u32,
    },
    GlobalRootSignature {
        root_signature: Option<ObjectId>,
    },
    LocalRootSignature {
        root_signature: Option<ObjectId>,
    },
    DxilLibrary {
        library: Vec<u8>,
        exports: Vec<ShaderExport>,
    },
    ExistingCollection {
        collection: Option<ObjectId>,
        exports: Vec<ShaderExport>,
    },
    ExistingCollectionByKey {
        key: Vec<u8>,
        exports: Vec<ShaderExport>,
    },
    SubobjectToExportsAssociation {
        subobject: u32,
        exports: Vec<String>,
    },
    DxilSubobjectToExportsAssociation {
        subobject_name: String,
        exports: Vec<String>,
    },
    HitGroup {
        export_name: String,
        kind: u32,
        any_hit: Option<String>,
        closest_hit: Option<String>,
        intersection: Option<String>,
    },
    RaytracingShaderConfig {
        max_payload_size: u32,
        max_attribute_size: u32,
    },
    RaytracingPipelineConfig {
        max_trace_recursion_depth: u32,
    },
    RaytracingPipelineConfig1 {
        max_trace_recursion_depth: u32,
        flags: u32,
    },
    NodeMask {
        node_mask: u32,
    },
    Flags {
        flags: u32,
    },
    GenericProgram {
        program_name: String,
        exports: Vec<String>,
        subobjects: Vec<u32>,
    },
    WorkGraph {
        program_name: String,
        flags: u32,
        entrypoints: Vec<NodeId>,
        nodes: Vec<WorkGraphNode>,
    },
    Psdb {
        session: Option<ObjectId>,
        flags: u32,
    },
    GlobalSerializedRootSignature {
        blob: Vec<u8>,
    },
    LocalSerializedRootSignature {
        blob: Vec<u8>,
    },
    PartialGraphicsProgram {
        program_name: String,
        exports: Vec<String>,
        subobjects: Vec<u32>,
        program_type: u32,
    },
    OutputLinkageSignature {
        elements: Vec<OutputLinkageElement>,
    },
    PrerasterizationOutputLinkageSignature {
        elements: Vec<OutputLinkageElement>,
    },
    PrerasterizationShadersPartialProgramFields {
        exclude_ps: bool,
        late_link_input_layout_subobject: bool,
    },
    PixelShaderPartialProgramFields {
        line_rasterization_mode: u32,
        forced_sample_count: u32,
        alpha_to_coverage_enable: bool,
        dual_source_blend_enable: bool,
        late_link_rasterizer_subobject: bool,
        late_link_blend_subobject: bool,
        late_link_sample_mask_subobject: bool,
        late_link_sample_desc_subobject: bool,
        late_link_depth_stencil_format_subobject: bool,
        late_link_render_target_format_subobject: bool,
        late_link_depth_stencil_subobject: bool,
    },
    MlirProgram {
        program_name: String,
        bytecode: Vec<u8>,
    },
    Graphics(Box<super::pipeline::PipelineSubobject>),
}

impl StateSubobject {
    fn code(&self) -> u8 {
        match self {
            Self::StateObjectConfig { .. } => 0,
            Self::GlobalRootSignature { .. } => 1,
            Self::LocalRootSignature { .. } => 2,
            Self::DxilLibrary { .. } => 3,
            Self::ExistingCollection { .. } => 4,
            Self::SubobjectToExportsAssociation { .. } => 5,
            Self::DxilSubobjectToExportsAssociation { .. } => 6,
            Self::HitGroup { .. } => 7,
            Self::RaytracingShaderConfig { .. } => 8,
            Self::RaytracingPipelineConfig { .. } => 9,
            Self::RaytracingPipelineConfig1 { .. } => 10,
            Self::NodeMask { .. } => 11,
            Self::Flags { .. } => 12,
            Self::GenericProgram { .. } => 13,
            Self::WorkGraph { .. } => 14,
            Self::Psdb { .. } => 15,
            Self::GlobalSerializedRootSignature { .. } => 16,
            Self::LocalSerializedRootSignature { .. } => 17,
            Self::PartialGraphicsProgram { .. } => 18,
            Self::OutputLinkageSignature { .. } => 19,
            Self::PrerasterizationOutputLinkageSignature { .. } => 20,
            Self::PrerasterizationShadersPartialProgramFields { .. } => 21,
            Self::PixelShaderPartialProgramFields { .. } => 22,
            Self::MlirProgram { .. } => 23,
            Self::Graphics(_) => 24,
            Self::ExistingCollectionByKey { .. } => 25,
        }
    }

    fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u8(self.code());
        match self {
            Self::StateObjectConfig { flags } | Self::Flags { flags } => writer.u32(*flags),
            Self::GlobalRootSignature { root_signature }
            | Self::LocalRootSignature { root_signature } => {
                put_option_object(writer, *root_signature);
            }
            Self::DxilLibrary { library, exports } => {
                writer.count(library.len())?;
                writer.bytes(library);
                writer.count(exports.len())?;
                for export in exports {
                    export.encode(writer)?;
                }
            }
            Self::ExistingCollection {
                collection,
                exports,
            } => {
                put_option_object(writer, *collection);
                writer.count(exports.len())?;
                for export in exports {
                    export.encode(writer)?;
                }
            }
            Self::ExistingCollectionByKey { key, exports } => {
                writer.count(key.len())?;
                writer.bytes(key);
                writer.count(exports.len())?;
                for export in exports {
                    export.encode(writer)?;
                }
            }
            Self::SubobjectToExportsAssociation { subobject, exports } => {
                writer.u32(*subobject);
                put_strings(writer, exports)?;
            }
            Self::DxilSubobjectToExportsAssociation {
                subobject_name,
                exports,
            } => {
                writer.string(subobject_name)?;
                put_strings(writer, exports)?;
            }
            Self::HitGroup {
                export_name,
                kind,
                any_hit,
                closest_hit,
                intersection,
            } => {
                writer.string(export_name)?;
                writer.u32(*kind);
                put_optional_string(writer, any_hit)?;
                put_optional_string(writer, closest_hit)?;
                put_optional_string(writer, intersection)?;
            }
            Self::RaytracingShaderConfig {
                max_payload_size,
                max_attribute_size,
            } => {
                writer.u32(*max_payload_size);
                writer.u32(*max_attribute_size);
            }
            Self::RaytracingPipelineConfig {
                max_trace_recursion_depth,
            } => writer.u32(*max_trace_recursion_depth),
            Self::RaytracingPipelineConfig1 {
                max_trace_recursion_depth,
                flags,
            } => {
                writer.u32(*max_trace_recursion_depth);
                writer.u32(*flags);
            }
            Self::NodeMask { node_mask } => writer.u32(*node_mask),
            Self::GenericProgram {
                program_name,
                exports,
                subobjects,
            } => {
                writer.string(program_name)?;
                put_strings(writer, exports)?;
                writer.count(subobjects.len())?;
                for subobject in subobjects {
                    writer.u32(*subobject);
                }
            }
            Self::WorkGraph {
                program_name,
                flags,
                entrypoints,
                nodes,
            } => {
                writer.string(program_name)?;
                writer.u32(*flags);
                writer.count(entrypoints.len())?;
                for entrypoint in entrypoints {
                    entrypoint.encode(writer)?;
                }
                writer.count(nodes.len())?;
                for node in nodes {
                    node.encode(writer)?;
                }
            }
            Self::Psdb { session, flags } => {
                put_option_object(writer, *session);
                writer.u32(*flags);
            }
            Self::GlobalSerializedRootSignature { blob }
            | Self::LocalSerializedRootSignature { blob } => {
                writer.count(blob.len())?;
                writer.bytes(blob);
            }
            Self::PartialGraphicsProgram {
                program_name,
                exports,
                subobjects,
                program_type,
            } => {
                writer.string(program_name)?;
                put_strings(writer, exports)?;
                writer.count(subobjects.len())?;
                for subobject in subobjects {
                    writer.u32(*subobject);
                }
                writer.u32(*program_type);
            }
            Self::OutputLinkageSignature { elements }
            | Self::PrerasterizationOutputLinkageSignature { elements } => {
                writer.count(elements.len())?;
                for element in elements {
                    element.encode(writer)?;
                }
            }
            Self::PrerasterizationShadersPartialProgramFields {
                exclude_ps,
                late_link_input_layout_subobject,
            } => {
                writer.bool(*exclude_ps);
                writer.bool(*late_link_input_layout_subobject);
            }
            Self::PixelShaderPartialProgramFields {
                line_rasterization_mode,
                forced_sample_count,
                alpha_to_coverage_enable,
                dual_source_blend_enable,
                late_link_rasterizer_subobject,
                late_link_blend_subobject,
                late_link_sample_mask_subobject,
                late_link_sample_desc_subobject,
                late_link_depth_stencil_format_subobject,
                late_link_render_target_format_subobject,
                late_link_depth_stencil_subobject,
            } => {
                writer.u32(*line_rasterization_mode);
                writer.u32(*forced_sample_count);
                writer.bool(*alpha_to_coverage_enable);
                writer.bool(*dual_source_blend_enable);
                writer.bool(*late_link_rasterizer_subobject);
                writer.bool(*late_link_blend_subobject);
                writer.bool(*late_link_sample_mask_subobject);
                writer.bool(*late_link_sample_desc_subobject);
                writer.bool(*late_link_depth_stencil_format_subobject);
                writer.bool(*late_link_render_target_format_subobject);
                writer.bool(*late_link_depth_stencil_subobject);
            }
            Self::MlirProgram {
                program_name,
                bytecode,
            } => {
                writer.string(program_name)?;
                writer.count(bytecode.len())?;
                writer.bytes(bytecode);
            }
            Self::Graphics(subobject) => {
                if subobject.state_object_type().is_none() {
                    return Err(Error::UnknownTag {
                        kind: "direct3d state graphics subobject",
                        value: u32::from(subobject.code()),
                    });
                }
                subobject.encode(writer)?;
            }
        }
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        match reader.u8()? {
            0 => Ok(Self::StateObjectConfig {
                flags: reader.u32()?,
            }),
            1 => Ok(Self::GlobalRootSignature {
                root_signature: get_option_object(reader)?,
            }),
            2 => Ok(Self::LocalRootSignature {
                root_signature: get_option_object(reader)?,
            }),
            3 => Ok(Self::DxilLibrary {
                library: reader.bytes()?,
                exports: get_exports(reader)?,
            }),
            4 => Ok(Self::ExistingCollection {
                collection: get_option_object(reader)?,
                exports: get_exports(reader)?,
            }),
            25 => Ok(Self::ExistingCollectionByKey {
                key: reader.bytes()?,
                exports: get_exports(reader)?,
            }),
            5 => Ok(Self::SubobjectToExportsAssociation {
                subobject: reader.u32()?,
                exports: get_strings(reader)?,
            }),
            6 => Ok(Self::DxilSubobjectToExportsAssociation {
                subobject_name: reader.string()?,
                exports: get_strings(reader)?,
            }),
            7 => Ok(Self::HitGroup {
                export_name: reader.string()?,
                kind: reader.u32()?,
                any_hit: get_optional_string(reader)?,
                closest_hit: get_optional_string(reader)?,
                intersection: get_optional_string(reader)?,
            }),
            8 => Ok(Self::RaytracingShaderConfig {
                max_payload_size: reader.u32()?,
                max_attribute_size: reader.u32()?,
            }),
            9 => Ok(Self::RaytracingPipelineConfig {
                max_trace_recursion_depth: reader.u32()?,
            }),
            10 => Ok(Self::RaytracingPipelineConfig1 {
                max_trace_recursion_depth: reader.u32()?,
                flags: reader.u32()?,
            }),
            11 => Ok(Self::NodeMask {
                node_mask: reader.u32()?,
            }),
            12 => Ok(Self::Flags {
                flags: reader.u32()?,
            }),
            13 => {
                let program_name = reader.string()?;
                let exports = get_strings(reader)?;
                let count = reader.count()?;
                let mut subobjects = Vec::with_capacity(count.min(1 << 16));
                for _ in 0..count {
                    subobjects.push(reader.u32()?);
                }
                Ok(Self::GenericProgram {
                    program_name,
                    exports,
                    subobjects,
                })
            }
            14 => {
                let program_name = reader.string()?;
                let flags = reader.u32()?;
                let entry_count = reader.count()?;
                let mut entrypoints = Vec::with_capacity(entry_count.min(1 << 16));
                for _ in 0..entry_count {
                    entrypoints.push(NodeId::decode(reader)?);
                }
                let node_count = reader.count()?;
                let mut nodes = Vec::with_capacity(node_count.min(1 << 16));
                for _ in 0..node_count {
                    nodes.push(WorkGraphNode::decode(reader)?);
                }
                Ok(Self::WorkGraph {
                    program_name,
                    flags,
                    entrypoints,
                    nodes,
                })
            }
            15 => Ok(Self::Psdb {
                session: get_option_object(reader)?,
                flags: reader.u32()?,
            }),
            16 => Ok(Self::GlobalSerializedRootSignature {
                blob: reader.bytes()?,
            }),
            17 => Ok(Self::LocalSerializedRootSignature {
                blob: reader.bytes()?,
            }),
            18 => {
                let program_name = reader.string()?;
                let exports = get_strings(reader)?;
                let count = reader.count()?;
                let mut subobjects = Vec::with_capacity(count.min(1 << 16));
                for _ in 0..count {
                    subobjects.push(reader.u32()?);
                }
                Ok(Self::PartialGraphicsProgram {
                    program_name,
                    exports,
                    subobjects,
                    program_type: reader.u32()?,
                })
            }
            19 => Ok(Self::OutputLinkageSignature {
                elements: get_linkage_elements(reader)?,
            }),
            20 => Ok(Self::PrerasterizationOutputLinkageSignature {
                elements: get_linkage_elements(reader)?,
            }),
            21 => Ok(Self::PrerasterizationShadersPartialProgramFields {
                exclude_ps: reader.bool()?,
                late_link_input_layout_subobject: reader.bool()?,
            }),
            22 => Ok(Self::PixelShaderPartialProgramFields {
                line_rasterization_mode: reader.u32()?,
                forced_sample_count: reader.u32()?,
                alpha_to_coverage_enable: reader.bool()?,
                dual_source_blend_enable: reader.bool()?,
                late_link_rasterizer_subobject: reader.bool()?,
                late_link_blend_subobject: reader.bool()?,
                late_link_sample_mask_subobject: reader.bool()?,
                late_link_sample_desc_subobject: reader.bool()?,
                late_link_depth_stencil_format_subobject: reader.bool()?,
                late_link_render_target_format_subobject: reader.bool()?,
                late_link_depth_stencil_subobject: reader.bool()?,
            }),
            23 => Ok(Self::MlirProgram {
                program_name: reader.string()?,
                bytecode: reader.bytes()?,
            }),
            24 => {
                let subobject = super::pipeline::PipelineSubobject::decode(reader)?;
                if subobject.state_object_type().is_none() {
                    return Err(Error::UnknownTag {
                        kind: "direct3d state graphics subobject",
                        value: u32::from(subobject.code()),
                    });
                }
                Ok(Self::Graphics(Box::new(subobject)))
            }
            value => Err(Error::UnknownTag {
                kind: "direct3d state subobject",
                value: u32::from(value),
            }),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct StateObjectDesc {
    pub object_type: u32,
    pub roots: Vec<u32>,
    pub subobjects: Vec<StateSubobject>,
}

impl StateObjectDesc {
    pub fn has_graphics_program(&self) -> bool {
        self.subobjects.iter().any(|subobject| {
            matches!(
                subobject,
                StateSubobject::GenericProgram { .. }
                    | StateSubobject::PartialGraphicsProgram { .. }
            )
        })
    }

    pub fn with_graphics_variant(
        &self,
        variant: super::pipeline::GraphicsPipelineVariant,
    ) -> Option<StateObjectDesc> {
        use super::pipeline::{
            GraphicsPipelineVariant, PipelineSubobject, default_blend_state,
            default_depth_stencil_state, default_rasterizer_state,
        };
        if let GraphicsPipelineVariant::WriteMaskDisabled { slot }
        | GraphicsPipelineVariant::BlendDisabled { slot } = variant
            && slot >= 8
        {
            return None;
        }
        if !self.has_graphics_program() {
            return None;
        }
        let mut edited = self.clone();
        let mut found_depth = false;
        let mut found_stencil = false;
        let mut found_raster = false;
        let mut found_blend = false;
        for subobject in &mut edited.subobjects {
            let StateSubobject::Graphics(graphics) = subobject else {
                continue;
            };
            match (variant, graphics.as_mut()) {
                (
                    GraphicsPipelineVariant::DepthTestDisabled,
                    PipelineSubobject::DepthStencil(state),
                ) => {
                    state.depth_enable = false;
                    found_depth = true;
                }
                (
                    GraphicsPipelineVariant::DepthTestDisabled,
                    PipelineSubobject::DepthStencil1(state),
                ) => {
                    state.depth_enable = false;
                    found_depth = true;
                }
                (
                    GraphicsPipelineVariant::DepthTestDisabled,
                    PipelineSubobject::DepthStencil2(state),
                ) => {
                    state.depth_enable = false;
                    found_depth = true;
                }
                (
                    GraphicsPipelineVariant::StencilTestDisabled,
                    PipelineSubobject::DepthStencil(state),
                ) => {
                    state.stencil_enable = false;
                    found_stencil = true;
                }
                (
                    GraphicsPipelineVariant::StencilTestDisabled,
                    PipelineSubobject::DepthStencil1(state),
                ) => {
                    state.stencil_enable = false;
                    found_stencil = true;
                }
                (
                    GraphicsPipelineVariant::StencilTestDisabled,
                    PipelineSubobject::DepthStencil2(state),
                ) => {
                    state.stencil_enable = false;
                    found_stencil = true;
                }
                (
                    GraphicsPipelineVariant::CullingDisabled,
                    PipelineSubobject::Rasterizer(state),
                ) => {
                    state.cull_mode = 1;
                    found_raster = true;
                }
                (
                    GraphicsPipelineVariant::CullingDisabled,
                    PipelineSubobject::Rasterizer1(state),
                ) => {
                    state.cull_mode = 1;
                    found_raster = true;
                }
                (
                    GraphicsPipelineVariant::CullingDisabled,
                    PipelineSubobject::Rasterizer2(state),
                ) => {
                    state.cull_mode = 1;
                    found_raster = true;
                }
                (
                    GraphicsPipelineVariant::WriteMaskDisabled { slot },
                    PipelineSubobject::Blend(blend),
                ) => {
                    blend.render_targets[slot as usize].render_target_write_mask = 0xf;
                    found_blend = true;
                }
                (
                    GraphicsPipelineVariant::BlendDisabled { slot },
                    PipelineSubobject::Blend(blend),
                ) => {
                    blend.render_targets[slot as usize].blend_enable = false;
                    found_blend = true;
                }
                _ => {}
            }
        }
        let inserted = match variant {
            GraphicsPipelineVariant::DepthTestDisabled if !found_depth => {
                let mut state = default_depth_stencil_state();
                state.depth_enable = false;
                Some(PipelineSubobject::DepthStencil(state))
            }
            GraphicsPipelineVariant::StencilTestDisabled if !found_stencil => {
                let mut state = default_depth_stencil_state();
                state.stencil_enable = false;
                Some(PipelineSubobject::DepthStencil(state))
            }
            GraphicsPipelineVariant::CullingDisabled if !found_raster => {
                let mut state = default_rasterizer_state();
                state.cull_mode = 1;
                Some(PipelineSubobject::Rasterizer(state))
            }
            GraphicsPipelineVariant::WriteMaskDisabled { slot } if !found_blend => {
                let mut blend = default_blend_state();
                blend.render_targets[slot as usize].render_target_write_mask = 0xf;
                Some(PipelineSubobject::Blend(Box::new(blend)))
            }
            GraphicsPipelineVariant::BlendDisabled { slot } if !found_blend => {
                let mut blend = default_blend_state();
                blend.render_targets[slot as usize].blend_enable = false;
                Some(PipelineSubobject::Blend(Box::new(blend)))
            }
            _ => None,
        };
        if let Some(graphics) = inserted {
            let new_index = edited.subobjects.len() as u32;
            edited
                .subobjects
                .push(StateSubobject::Graphics(Box::new(graphics)));
            for subobject in &mut edited.subobjects {
                match subobject {
                    StateSubobject::GenericProgram { subobjects, .. }
                    | StateSubobject::PartialGraphicsProgram { subobjects, .. } => {
                        subobjects.push(new_index);
                    }
                    _ => {}
                }
            }
        }
        Some(edited)
    }

    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u32(self.object_type);
        writer.count(self.roots.len())?;
        for root in &self.roots {
            writer.u32(*root);
        }
        writer.count(self.subobjects.len())?;
        for subobject in &self.subobjects {
            subobject.encode(writer)?;
        }
        Ok(())
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let object_type = reader.u32()?;
        let root_count = reader.count()?;
        let mut roots = Vec::with_capacity(root_count.min(1 << 16));
        for _ in 0..root_count {
            roots.push(reader.u32()?);
        }
        let count = reader.count()?;
        let mut subobjects = Vec::with_capacity(count.min(1 << 16));
        for _ in 0..count {
            subobjects.push(StateSubobject::decode(reader)?);
        }
        Ok(Self {
            object_type,
            roots,
            subobjects,
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct StateObject {
    pub base: Option<ObjectId>,
    pub desc: StateObjectDesc,
}

impl StateObject {
    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        put_option_object(writer, self.base);
        self.desc.encode(writer)
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            base: get_option_object(reader)?,
            desc: StateObjectDesc::decode(reader)?,
        })
    }
}

fn put_optional_string(writer: &mut Writer, value: &Option<String>) -> Result<()> {
    match value {
        Some(value) => {
            writer.bool(true);
            writer.string(value)?;
        }
        None => writer.bool(false),
    }
    Ok(())
}

fn get_optional_string(reader: &mut Reader<'_>) -> Result<Option<String>> {
    Ok(if reader.bool()? {
        Some(reader.string()?)
    } else {
        None
    })
}

fn put_optional_bool(writer: &mut Writer, value: Option<bool>) {
    match value {
        Some(value) => {
            writer.bool(true);
            writer.bool(value);
        }
        None => writer.bool(false),
    }
}

fn get_optional_bool(reader: &mut Reader<'_>) -> Result<Option<bool>> {
    Ok(if reader.bool()? {
        Some(reader.bool()?)
    } else {
        None
    })
}

fn put_optional_u32(writer: &mut Writer, value: Option<u32>) {
    match value {
        Some(value) => {
            writer.bool(true);
            writer.u32(value);
        }
        None => writer.bool(false),
    }
}

fn get_optional_u32(reader: &mut Reader<'_>) -> Result<Option<u32>> {
    Ok(if reader.bool()? {
        Some(reader.u32()?)
    } else {
        None
    })
}

fn put_optional_node_id(writer: &mut Writer, value: Option<&NodeId>) -> Result<()> {
    match value {
        Some(value) => {
            writer.bool(true);
            value.encode(writer)?;
        }
        None => writer.bool(false),
    }
    Ok(())
}

fn get_optional_node_id(reader: &mut Reader<'_>) -> Result<Option<NodeId>> {
    Ok(if reader.bool()? {
        Some(NodeId::decode(reader)?)
    } else {
        None
    })
}

fn put_optional_grid(writer: &mut Writer, value: Option<[u32; 3]>) {
    match value {
        Some(values) => {
            writer.bool(true);
            for value in values {
                writer.u32(value);
            }
        }
        None => writer.bool(false),
    }
}

fn get_optional_grid(reader: &mut Reader<'_>) -> Result<Option<[u32; 3]>> {
    Ok(if reader.bool()? {
        Some([reader.u32()?, reader.u32()?, reader.u32()?])
    } else {
        None
    })
}

fn put_strings(writer: &mut Writer, values: &[String]) -> Result<()> {
    writer.count(values.len())?;
    for value in values {
        writer.string(value)?;
    }
    Ok(())
}

fn get_linkage_elements(reader: &mut Reader<'_>) -> Result<Vec<OutputLinkageElement>> {
    let count = reader.count()?;
    let mut elements = Vec::with_capacity(count.min(1 << 16));
    for _ in 0..count {
        elements.push(OutputLinkageElement::decode(reader)?);
    }
    Ok(elements)
}

fn get_strings(reader: &mut Reader<'_>) -> Result<Vec<String>> {
    let count = reader.count()?;
    let mut values = Vec::with_capacity(count.min(1 << 16));
    for _ in 0..count {
        values.push(reader.string()?);
    }
    Ok(values)
}

fn get_exports(reader: &mut Reader<'_>) -> Result<Vec<ShaderExport>> {
    let count = reader.count()?;
    let mut values = Vec::with_capacity(count.min(1 << 16));
    for _ in 0..count {
        values.push(ShaderExport::decode(reader)?);
    }
    Ok(values)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StateObjectIdentifier {
    pub state_object: ObjectId,
    pub kind: IdentifierKind,
    pub name: String,
    pub data: Vec<u8>,
}

impl StateObjectIdentifier {
    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u32(self.state_object.raw());
        writer.u8(self.kind.code());
        writer.string(&self.name)?;
        writer.count(self.data.len())?;
        writer.bytes(&self.data);
        Ok(())
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let state_object = ObjectId::from_raw(reader.u32()?);
        let code = reader.u8()?;
        let kind = IdentifierKind::from_code(code).ok_or(Error::UnknownTag {
            kind: "direct3d state object identifier kind",
            value: u32::from(code),
        })?;
        let name = reader.string()?;
        let data = reader.bytes()?;
        Ok(Self {
            state_object,
            kind,
            name,
            data,
        })
    }
}
