use lampas_core::ObjectId;
use lampas_core::binary::{Reader, Writer};

use super::{get_option_object, get_u32_slice, put_option_object, put_u32_slice};
use crate::error::{Error, Result};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IndirectArgument {
    Draw,
    DrawIndexed,
    Dispatch,
    VertexBuffer {
        slot: u32,
    },
    IndexBuffer,
    Constant {
        root_parameter: u32,
        destination_offset: u32,
        count: u32,
    },
    ConstantBufferView {
        root_parameter: u32,
    },
    ShaderResourceView {
        root_parameter: u32,
    },
    UnorderedAccessView {
        root_parameter: u32,
    },
    DispatchRays,
    DispatchMesh,
    IncrementingConstant {
        root_parameter: u32,
        destination_offset: u32,
    },
}

impl IndirectArgument {
    pub fn code(self) -> u8 {
        match self {
            Self::Draw => 0,
            Self::DrawIndexed => 1,
            Self::Dispatch => 2,
            Self::VertexBuffer { .. } => 3,
            Self::IndexBuffer => 4,
            Self::Constant { .. } => 5,
            Self::ConstantBufferView { .. } => 6,
            Self::ShaderResourceView { .. } => 7,
            Self::UnorderedAccessView { .. } => 8,
            Self::DispatchRays => 9,
            Self::DispatchMesh => 10,
            Self::IncrementingConstant { .. } => 11,
        }
    }

    pub fn from_code(code: u8, reader: &mut Reader<'_>) -> Result<Self> {
        match code {
            0 => Ok(Self::Draw),
            1 => Ok(Self::DrawIndexed),
            2 => Ok(Self::Dispatch),
            3 => Ok(Self::VertexBuffer {
                slot: reader.u32()?,
            }),
            4 => Ok(Self::IndexBuffer),
            5 => Ok(Self::Constant {
                root_parameter: reader.u32()?,
                destination_offset: reader.u32()?,
                count: reader.u32()?,
            }),
            6 => Ok(Self::ConstantBufferView {
                root_parameter: reader.u32()?,
            }),
            7 => Ok(Self::ShaderResourceView {
                root_parameter: reader.u32()?,
            }),
            8 => Ok(Self::UnorderedAccessView {
                root_parameter: reader.u32()?,
            }),
            9 => Ok(Self::DispatchRays),
            10 => Ok(Self::DispatchMesh),
            11 => Ok(Self::IncrementingConstant {
                root_parameter: reader.u32()?,
                destination_offset: reader.u32()?,
            }),
            value => Err(Error::UnknownTag {
                kind: "direct3d indirect argument",
                value: u32::from(value),
            }),
        }
    }

    pub fn encode(self, writer: &mut Writer) {
        writer.u8(self.code());
        match self {
            Self::VertexBuffer { slot } => writer.u32(slot),
            Self::Constant {
                root_parameter,
                destination_offset,
                count,
            } => {
                writer.u32(root_parameter);
                writer.u32(destination_offset);
                writer.u32(count);
            }
            Self::ConstantBufferView { root_parameter }
            | Self::ShaderResourceView { root_parameter }
            | Self::UnorderedAccessView { root_parameter } => writer.u32(root_parameter),
            Self::IncrementingConstant {
                root_parameter,
                destination_offset,
            } => {
                writer.u32(root_parameter);
                writer.u32(destination_offset);
            }
            Self::Draw
            | Self::DrawIndexed
            | Self::Dispatch
            | Self::IndexBuffer
            | Self::DispatchRays
            | Self::DispatchMesh => {}
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandSignature {
    pub root_signature: Option<ObjectId>,
    pub byte_stride: u32,
    pub node_mask: u32,
    pub arguments: Vec<IndirectArgument>,
}

impl CommandSignature {
    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        put_option_object(writer, self.root_signature);
        writer.u32(self.byte_stride);
        writer.u32(self.node_mask);
        writer.count(self.arguments.len())?;
        for argument in &self.arguments {
            argument.encode(writer);
        }
        Ok(())
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let root_signature = get_option_object(reader)?;
        let byte_stride = reader.u32()?;
        let node_mask = reader.u32()?;
        let count = reader.count()?;
        let mut arguments = Vec::with_capacity(count.min(1 << 16));
        for _ in 0..count {
            let code = reader.u8()?;
            arguments.push(IndirectArgument::from_code(code, reader)?);
        }
        Ok(Self {
            root_signature,
            byte_stride,
            node_mask,
            arguments,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RootSignatureLibrary {
    pub blob: Vec<u8>,
    pub subobject_name: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RootSignature {
    pub node_mask: u32,
    pub blob: Vec<u8>,
    pub library: Option<RootSignatureLibrary>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StreamOutputEntry {
    pub stream: u32,
    pub semantic_name: String,
    pub semantic_index: u32,
    pub start_component: u32,
    pub component_count: u32,
    pub output_slot: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StreamOutput {
    pub entries: Vec<StreamOutputEntry>,
    pub buffer_strides: Vec<u32>,
    pub rasterized_stream: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RenderTargetBlend {
    pub blend_enable: bool,
    pub logic_op_enable: bool,
    pub src_blend: u32,
    pub dest_blend: u32,
    pub blend_op: u32,
    pub src_blend_alpha: u32,
    pub dest_blend_alpha: u32,
    pub blend_op_alpha: u32,
    pub logic_op: u32,
    pub render_target_write_mask: u8,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BlendDesc {
    pub alpha_to_coverage_enable: bool,
    pub independent_blend_enable: bool,
    pub render_targets: [RenderTargetBlend; 8],
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RasterizerDesc {
    pub fill_mode: u32,
    pub cull_mode: u32,
    pub front_counter_clockwise: bool,
    pub depth_bias: i32,
    pub depth_bias_clamp: f32,
    pub slope_scaled_depth_bias: f32,
    pub depth_clip_enable: bool,
    pub multisample_enable: bool,
    pub antialiased_line_enable: bool,
    pub forced_sample_count: u32,
    pub conservative_raster: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DepthStencilOp {
    pub stencil_fail_op: u32,
    pub stencil_depth_fail_op: u32,
    pub stencil_pass_op: u32,
    pub stencil_func: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DepthStencilDesc {
    pub depth_enable: bool,
    pub depth_write_mask: u32,
    pub depth_func: u32,
    pub stencil_enable: bool,
    pub stencil_read_mask: u8,
    pub stencil_write_mask: u8,
    pub front_face: DepthStencilOp,
    pub back_face: DepthStencilOp,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InputElement {
    pub semantic_name: String,
    pub semantic_index: u32,
    pub format: u32,
    pub input_slot: u32,
    pub aligned_byte_offset: u32,
    pub input_slot_class: u32,
    pub instance_data_step_rate: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CachedPipeline {
    pub bytes: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct GraphicsPipeline {
    pub root_signature: Option<ObjectId>,
    pub vs: Vec<u8>,
    pub ps: Vec<u8>,
    pub ds: Vec<u8>,
    pub hs: Vec<u8>,
    pub gs: Vec<u8>,
    pub stream_output: StreamOutput,
    pub blend_state: BlendDesc,
    pub sample_mask: u32,
    pub rasterizer_state: RasterizerDesc,
    pub depth_stencil_state: DepthStencilDesc,
    pub input_layout: Vec<InputElement>,
    pub ib_strip_cut_value: u32,
    pub primitive_topology_type: u32,
    pub num_render_targets: u32,
    pub rtv_formats: [u32; 8],
    pub dsv_format: u32,
    pub sample_count: u32,
    pub sample_quality: u32,
    pub node_mask: u32,
    pub cached_pso: Vec<u8>,
    pub flags: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ComputePipeline {
    pub root_signature: Option<ObjectId>,
    pub cs: Vec<u8>,
    pub node_mask: u32,
    pub cached_pso: Vec<u8>,
    pub flags: u32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RasterizerDesc1 {
    pub fill_mode: u32,
    pub cull_mode: u32,
    pub front_counter_clockwise: bool,
    pub depth_bias: f32,
    pub depth_bias_clamp: f32,
    pub slope_scaled_depth_bias: f32,
    pub depth_clip_enable: bool,
    pub multisample_enable: bool,
    pub antialiased_line_enable: bool,
    pub forced_sample_count: u32,
    pub conservative_raster: u32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RasterizerDesc2 {
    pub fill_mode: u32,
    pub cull_mode: u32,
    pub front_counter_clockwise: bool,
    pub depth_bias: f32,
    pub depth_bias_clamp: f32,
    pub slope_scaled_depth_bias: f32,
    pub depth_clip_enable: bool,
    pub line_rasterization_mode: u32,
    pub forced_sample_count: u32,
    pub conservative_raster: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DepthStencilOp1 {
    pub stencil_fail_op: u32,
    pub stencil_depth_fail_op: u32,
    pub stencil_pass_op: u32,
    pub stencil_func: u32,
    pub stencil_read_mask: u8,
    pub stencil_write_mask: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DepthStencilDesc1 {
    pub depth_enable: bool,
    pub depth_write_mask: u32,
    pub depth_func: u32,
    pub stencil_enable: bool,
    pub stencil_read_mask: u8,
    pub stencil_write_mask: u8,
    pub front_face: DepthStencilOp,
    pub back_face: DepthStencilOp,
    pub depth_bounds_test_enable: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DepthStencilDesc2 {
    pub depth_enable: bool,
    pub depth_write_mask: u32,
    pub depth_func: u32,
    pub stencil_enable: bool,
    pub front_face: DepthStencilOp1,
    pub back_face: DepthStencilOp1,
    pub depth_bounds_test_enable: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ViewInstanceLocation {
    pub viewport_array_index: u32,
    pub render_target_array_index: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct StreamPipeline {
    pub subobjects: Vec<PipelineSubobject>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum PipelineSubobject {
    RootSignature {
        root_signature: Option<ObjectId>,
    },
    VertexShader(Vec<u8>),
    PixelShader(Vec<u8>),
    DomainShader(Vec<u8>),
    HullShader(Vec<u8>),
    GeometryShader(Vec<u8>),
    ComputeShader(Vec<u8>),
    AmplificationShader(Vec<u8>),
    MeshShader(Vec<u8>),
    StreamOutput(StreamOutput),
    Blend(Box<BlendDesc>),
    SampleMask(u32),
    Rasterizer(RasterizerDesc),
    DepthStencil(DepthStencilDesc),
    InputLayout(Vec<InputElement>),
    IbStripCutValue(u32),
    PrimitiveTopology(u32),
    RenderTargetFormats {
        num_render_targets: u32,
        formats: [u32; 8],
    },
    DepthStencilFormat(u32),
    SampleDesc {
        count: u32,
        quality: u32,
    },
    NodeMask(u32),
    CachedPso(Vec<u8>),
    Flags(u32),
    DepthStencil1(DepthStencilDesc1),
    ViewInstancing {
        locations: Vec<ViewInstanceLocation>,
        flags: u32,
    },
    DepthStencil2(DepthStencilDesc2),
    Rasterizer1(RasterizerDesc1),
    Rasterizer2(RasterizerDesc2),
    Psdb {
        session: Option<ObjectId>,
        flags: u32,
    },
    SerializedRootSignature(Vec<u8>),
}

impl PipelineSubobject {
    pub const fn state_object_type(&self) -> Option<u32> {
        Some(match self {
            Self::StreamOutput(_) => 14,
            Self::Blend(_) => 15,
            Self::SampleMask(_) => 16,
            Self::Rasterizer(_) => 17,
            Self::DepthStencil(_) => 18,
            Self::InputLayout(_) => 19,
            Self::IbStripCutValue(_) => 20,
            Self::PrimitiveTopology(_) => 21,
            Self::RenderTargetFormats { .. } => 22,
            Self::DepthStencilFormat(_) => 23,
            Self::SampleDesc { .. } => 24,
            Self::DepthStencil1(_) => 27,
            Self::ViewInstancing { .. } => 28,
            Self::DepthStencil2(_) => 30,
            _ => return None,
        })
    }

    pub const fn code(&self) -> u8 {
        match self {
            Self::RootSignature { .. } => 0,
            Self::VertexShader(_) => 1,
            Self::PixelShader(_) => 2,
            Self::DomainShader(_) => 3,
            Self::HullShader(_) => 4,
            Self::GeometryShader(_) => 5,
            Self::ComputeShader(_) => 6,
            Self::StreamOutput(_) => 7,
            Self::Blend(_) => 8,
            Self::SampleMask(_) => 9,
            Self::Rasterizer(_) => 10,
            Self::DepthStencil(_) => 11,
            Self::InputLayout(_) => 12,
            Self::IbStripCutValue(_) => 13,
            Self::PrimitiveTopology(_) => 14,
            Self::RenderTargetFormats { .. } => 15,
            Self::DepthStencilFormat(_) => 16,
            Self::SampleDesc { .. } => 17,
            Self::NodeMask(_) => 18,
            Self::CachedPso(_) => 19,
            Self::Flags(_) => 20,
            Self::DepthStencil1(_) => 21,
            Self::ViewInstancing { .. } => 22,
            Self::DepthStencil2(_) => 24,
            Self::Rasterizer1(_) => 25,
            Self::Rasterizer2(_) => 26,
            Self::AmplificationShader(_) => 27,
            Self::MeshShader(_) => 28,
            Self::Psdb { .. } => 29,
            Self::SerializedRootSignature(_) => 30,
        }
    }
}

impl StreamPipeline {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.count(self.subobjects.len())?;
        for subobject in &self.subobjects {
            subobject.encode(writer)?;
        }
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let count = reader.count()?;
        let mut subobjects = Vec::with_capacity(count.min(1 << 16));
        for _ in 0..count {
            subobjects.push(PipelineSubobject::decode(reader)?);
        }
        Ok(Self { subobjects })
    }
}

impl PipelineSubobject {
    pub(crate) fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u8(self.code());
        match self {
            Self::RootSignature { root_signature } => put_option_object(writer, *root_signature),
            Self::VertexShader(bytecode)
            | Self::PixelShader(bytecode)
            | Self::DomainShader(bytecode)
            | Self::HullShader(bytecode)
            | Self::GeometryShader(bytecode)
            | Self::ComputeShader(bytecode)
            | Self::AmplificationShader(bytecode)
            | Self::MeshShader(bytecode)
            | Self::CachedPso(bytecode)
            | Self::SerializedRootSignature(bytecode) => {
                writer.count(bytecode.len())?;
                writer.bytes(bytecode);
            }
            Self::StreamOutput(output) => {
                writer.count(output.entries.len())?;
                for entry in &output.entries {
                    writer.u32(entry.stream);
                    writer.string(&entry.semantic_name)?;
                    writer.u32(entry.semantic_index);
                    writer.u32(entry.start_component);
                    writer.u32(entry.component_count);
                    writer.u32(entry.output_slot);
                }
                put_u32_slice(writer, &output.buffer_strides)?;
                writer.u32(output.rasterized_stream);
            }
            Self::Blend(blend) => {
                writer.bool(blend.alpha_to_coverage_enable);
                writer.bool(blend.independent_blend_enable);
                for target in &blend.render_targets {
                    encode_render_target_blend(writer, *target);
                }
            }
            Self::SampleMask(value)
            | Self::IbStripCutValue(value)
            | Self::PrimitiveTopology(value)
            | Self::DepthStencilFormat(value)
            | Self::NodeMask(value)
            | Self::Flags(value) => writer.u32(*value),
            Self::Rasterizer(rasterizer) => encode_rasterizer(writer, *rasterizer),
            Self::DepthStencil(state) => encode_depth_stencil(writer, *state),
            Self::InputLayout(elements) => {
                writer.count(elements.len())?;
                for element in elements {
                    writer.string(&element.semantic_name)?;
                    writer.u32(element.semantic_index);
                    writer.u32(element.format);
                    writer.u32(element.input_slot);
                    writer.u32(element.aligned_byte_offset);
                    writer.u32(element.input_slot_class);
                    writer.u32(element.instance_data_step_rate);
                }
            }
            Self::RenderTargetFormats {
                num_render_targets,
                formats,
            } => {
                writer.u32(*num_render_targets);
                for format in formats {
                    writer.u32(*format);
                }
            }
            Self::SampleDesc { count, quality } => {
                writer.u32(*count);
                writer.u32(*quality);
            }
            Self::DepthStencil1(state) => {
                writer.bool(state.depth_enable);
                writer.u32(state.depth_write_mask);
                writer.u32(state.depth_func);
                writer.bool(state.stencil_enable);
                writer.u8(state.stencil_read_mask);
                writer.u8(state.stencil_write_mask);
                encode_depth_stencil_op(writer, state.front_face);
                encode_depth_stencil_op(writer, state.back_face);
                writer.bool(state.depth_bounds_test_enable);
            }
            Self::ViewInstancing { locations, flags } => {
                writer.count(locations.len())?;
                for location in locations {
                    writer.u32(location.viewport_array_index);
                    writer.u32(location.render_target_array_index);
                }
                writer.u32(*flags);
            }
            Self::DepthStencil2(state) => {
                writer.bool(state.depth_enable);
                writer.u32(state.depth_write_mask);
                writer.u32(state.depth_func);
                writer.bool(state.stencil_enable);
                encode_depth_stencil_op1(writer, state.front_face);
                encode_depth_stencil_op1(writer, state.back_face);
                writer.bool(state.depth_bounds_test_enable);
            }
            Self::Rasterizer1(rasterizer) => {
                writer.u32(rasterizer.fill_mode);
                writer.u32(rasterizer.cull_mode);
                writer.bool(rasterizer.front_counter_clockwise);
                writer.f32(rasterizer.depth_bias);
                writer.f32(rasterizer.depth_bias_clamp);
                writer.f32(rasterizer.slope_scaled_depth_bias);
                writer.bool(rasterizer.depth_clip_enable);
                writer.bool(rasterizer.multisample_enable);
                writer.bool(rasterizer.antialiased_line_enable);
                writer.u32(rasterizer.forced_sample_count);
                writer.u32(rasterizer.conservative_raster);
            }
            Self::Rasterizer2(rasterizer) => {
                writer.u32(rasterizer.fill_mode);
                writer.u32(rasterizer.cull_mode);
                writer.bool(rasterizer.front_counter_clockwise);
                writer.f32(rasterizer.depth_bias);
                writer.f32(rasterizer.depth_bias_clamp);
                writer.f32(rasterizer.slope_scaled_depth_bias);
                writer.bool(rasterizer.depth_clip_enable);
                writer.u32(rasterizer.line_rasterization_mode);
                writer.u32(rasterizer.forced_sample_count);
                writer.u32(rasterizer.conservative_raster);
            }
            Self::Psdb { session, flags } => {
                put_option_object(writer, *session);
                writer.u32(*flags);
            }
        }
        Ok(())
    }

    pub(crate) fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        match reader.u8()? {
            0 => Ok(Self::RootSignature {
                root_signature: get_option_object(reader)?,
            }),
            1 => Ok(Self::VertexShader(reader.bytes()?)),
            2 => Ok(Self::PixelShader(reader.bytes()?)),
            3 => Ok(Self::DomainShader(reader.bytes()?)),
            4 => Ok(Self::HullShader(reader.bytes()?)),
            5 => Ok(Self::GeometryShader(reader.bytes()?)),
            6 => Ok(Self::ComputeShader(reader.bytes()?)),
            7 => {
                let count = reader.count()?;
                let mut entries = Vec::with_capacity(count.min(1 << 16));
                for _ in 0..count {
                    entries.push(StreamOutputEntry {
                        stream: reader.u32()?,
                        semantic_name: reader.string()?,
                        semantic_index: reader.u32()?,
                        start_component: reader.u32()?,
                        component_count: reader.u32()?,
                        output_slot: reader.u32()?,
                    });
                }
                let stream_output = StreamOutput {
                    entries,
                    buffer_strides: get_u32_slice(reader)?,
                    rasterized_stream: reader.u32()?,
                };
                Ok(Self::StreamOutput(stream_output))
            }
            8 => {
                let alpha_to_coverage_enable = reader.bool()?;
                let independent_blend_enable = reader.bool()?;
                let mut render_targets = [RenderTargetBlend {
                    blend_enable: false,
                    logic_op_enable: false,
                    src_blend: 0,
                    dest_blend: 0,
                    blend_op: 0,
                    src_blend_alpha: 0,
                    dest_blend_alpha: 0,
                    blend_op_alpha: 0,
                    logic_op: 0,
                    render_target_write_mask: 0,
                }; 8];
                for target in &mut render_targets {
                    *target = decode_render_target_blend(reader)?;
                }
                Ok(Self::Blend(Box::new(BlendDesc {
                    alpha_to_coverage_enable,
                    independent_blend_enable,
                    render_targets,
                })))
            }
            9 => Ok(Self::SampleMask(reader.u32()?)),
            10 => Ok(Self::Rasterizer(decode_rasterizer(reader)?)),
            11 => Ok(Self::DepthStencil(decode_depth_stencil(reader)?)),
            12 => {
                let count = reader.count()?;
                let mut elements = Vec::with_capacity(count.min(1 << 16));
                for _ in 0..count {
                    elements.push(InputElement {
                        semantic_name: reader.string()?,
                        semantic_index: reader.u32()?,
                        format: reader.u32()?,
                        input_slot: reader.u32()?,
                        aligned_byte_offset: reader.u32()?,
                        input_slot_class: reader.u32()?,
                        instance_data_step_rate: reader.u32()?,
                    });
                }
                Ok(Self::InputLayout(elements))
            }
            13 => Ok(Self::IbStripCutValue(reader.u32()?)),
            14 => Ok(Self::PrimitiveTopology(reader.u32()?)),
            15 => {
                let num_render_targets = reader.u32()?;
                let mut formats = [0u32; 8];
                for format in &mut formats {
                    *format = reader.u32()?;
                }
                Ok(Self::RenderTargetFormats {
                    num_render_targets,
                    formats,
                })
            }
            16 => Ok(Self::DepthStencilFormat(reader.u32()?)),
            17 => Ok(Self::SampleDesc {
                count: reader.u32()?,
                quality: reader.u32()?,
            }),
            18 => Ok(Self::NodeMask(reader.u32()?)),
            19 => Ok(Self::CachedPso(reader.bytes()?)),
            20 => Ok(Self::Flags(reader.u32()?)),
            21 => Ok(Self::DepthStencil1(DepthStencilDesc1 {
                depth_enable: reader.bool()?,
                depth_write_mask: reader.u32()?,
                depth_func: reader.u32()?,
                stencil_enable: reader.bool()?,
                stencil_read_mask: reader.u8()?,
                stencil_write_mask: reader.u8()?,
                front_face: decode_depth_stencil_op(reader)?,
                back_face: decode_depth_stencil_op(reader)?,
                depth_bounds_test_enable: reader.bool()?,
            })),
            22 => {
                let count = reader.count()?;
                let mut locations = Vec::with_capacity(count.min(1 << 16));
                for _ in 0..count {
                    locations.push(ViewInstanceLocation {
                        viewport_array_index: reader.u32()?,
                        render_target_array_index: reader.u32()?,
                    });
                }
                Ok(Self::ViewInstancing {
                    locations,
                    flags: reader.u32()?,
                })
            }
            24 => Ok(Self::DepthStencil2(DepthStencilDesc2 {
                depth_enable: reader.bool()?,
                depth_write_mask: reader.u32()?,
                depth_func: reader.u32()?,
                stencil_enable: reader.bool()?,
                front_face: decode_depth_stencil_op1(reader)?,
                back_face: decode_depth_stencil_op1(reader)?,
                depth_bounds_test_enable: reader.bool()?,
            })),
            25 => Ok(Self::Rasterizer1(RasterizerDesc1 {
                fill_mode: reader.u32()?,
                cull_mode: reader.u32()?,
                front_counter_clockwise: reader.bool()?,
                depth_bias: reader.f32()?,
                depth_bias_clamp: reader.f32()?,
                slope_scaled_depth_bias: reader.f32()?,
                depth_clip_enable: reader.bool()?,
                multisample_enable: reader.bool()?,
                antialiased_line_enable: reader.bool()?,
                forced_sample_count: reader.u32()?,
                conservative_raster: reader.u32()?,
            })),
            26 => Ok(Self::Rasterizer2(RasterizerDesc2 {
                fill_mode: reader.u32()?,
                cull_mode: reader.u32()?,
                front_counter_clockwise: reader.bool()?,
                depth_bias: reader.f32()?,
                depth_bias_clamp: reader.f32()?,
                slope_scaled_depth_bias: reader.f32()?,
                depth_clip_enable: reader.bool()?,
                line_rasterization_mode: reader.u32()?,
                forced_sample_count: reader.u32()?,
                conservative_raster: reader.u32()?,
            })),
            27 => Ok(Self::AmplificationShader(reader.bytes()?)),
            28 => Ok(Self::MeshShader(reader.bytes()?)),
            29 => Ok(Self::Psdb {
                session: get_option_object(reader)?,
                flags: reader.u32()?,
            }),
            30 => Ok(Self::SerializedRootSignature(reader.bytes()?)),
            value => Err(Error::UnknownTag {
                kind: "direct3d pipeline subobject",
                value: u32::from(value),
            }),
        }
    }
}

fn encode_depth_stencil_op1(writer: &mut Writer, value: DepthStencilOp1) {
    writer.u32(value.stencil_fail_op);
    writer.u32(value.stencil_depth_fail_op);
    writer.u32(value.stencil_pass_op);
    writer.u32(value.stencil_func);
    writer.u8(value.stencil_read_mask);
    writer.u8(value.stencil_write_mask);
}

fn decode_depth_stencil_op1(reader: &mut Reader<'_>) -> Result<DepthStencilOp1> {
    Ok(DepthStencilOp1 {
        stencil_fail_op: reader.u32()?,
        stencil_depth_fail_op: reader.u32()?,
        stencil_pass_op: reader.u32()?,
        stencil_func: reader.u32()?,
        stencil_read_mask: reader.u8()?,
        stencil_write_mask: reader.u8()?,
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GraphicsPipelineVariant {
    DepthTestDisabled,
    StencilTestDisabled,
    CullingDisabled,
    WriteMaskDisabled { slot: u32 },
    BlendDisabled { slot: u32 },
}

impl GraphicsPipelineVariant {
    pub const fn name(self) -> &'static str {
        match self {
            Self::DepthTestDisabled => "depthTestDisabled",
            Self::StencilTestDisabled => "stencilTestDisabled",
            Self::CullingDisabled => "cullingDisabled",
            Self::WriteMaskDisabled { .. } => "writeMaskDisabled",
            Self::BlendDisabled { .. } => "blendDisabled",
        }
    }

    pub const fn blocker(self) -> &'static str {
        match self {
            Self::DepthTestDisabled => "depth test",
            Self::StencilTestDisabled => "stencil test",
            Self::CullingDisabled => "face culling",
            Self::WriteMaskDisabled { .. } => "color write mask",
            Self::BlendDisabled { .. } => "blend",
        }
    }
}

impl PipelineDesc {
    pub fn with_graphics_variant(&self, variant: GraphicsPipelineVariant) -> Option<PipelineDesc> {
        if let GraphicsPipelineVariant::WriteMaskDisabled { slot }
        | GraphicsPipelineVariant::BlendDisabled { slot } = variant
            && slot >= 8
        {
            return None;
        }
        match self {
            Self::Compute(_) => None,
            Self::Graphics(graphics) => {
                let mut edited = graphics.as_ref().clone();
                edited.cached_pso.clear();
                match variant {
                    GraphicsPipelineVariant::DepthTestDisabled => {
                        edited.depth_stencil_state.depth_enable = false;
                    }
                    GraphicsPipelineVariant::StencilTestDisabled => {
                        edited.depth_stencil_state.stencil_enable = false;
                    }
                    GraphicsPipelineVariant::CullingDisabled => {
                        edited.rasterizer_state.cull_mode = 1;
                    }
                    GraphicsPipelineVariant::WriteMaskDisabled { slot } => {
                        edited.blend_state.render_targets[slot as usize].render_target_write_mask =
                            0xf;
                    }
                    GraphicsPipelineVariant::BlendDisabled { slot } => {
                        edited.blend_state.render_targets[slot as usize].blend_enable = false;
                    }
                }
                Some(Self::Graphics(Box::new(edited)))
            }
            Self::Stream(stream) => {
                if self.compute_only() {
                    return None;
                }
                let mut edited = stream.as_ref().clone();
                edited
                    .subobjects
                    .retain(|subobject| !matches!(subobject, PipelineSubobject::CachedPso(_)));
                let mut found_depth = false;
                let mut found_raster = false;
                let mut found_blend = false;
                for subobject in &mut edited.subobjects {
                    match (variant, subobject) {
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
                            found_depth = true;
                        }
                        (
                            GraphicsPipelineVariant::StencilTestDisabled,
                            PipelineSubobject::DepthStencil1(state),
                        ) => {
                            state.stencil_enable = false;
                            found_depth = true;
                        }
                        (
                            GraphicsPipelineVariant::StencilTestDisabled,
                            PipelineSubobject::DepthStencil2(state),
                        ) => {
                            state.stencil_enable = false;
                            found_depth = true;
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
                if !found_depth
                    && matches!(
                        variant,
                        GraphicsPipelineVariant::DepthTestDisabled
                            | GraphicsPipelineVariant::StencilTestDisabled
                    )
                {
                    let mut state = default_depth_stencil_state();
                    match variant {
                        GraphicsPipelineVariant::DepthTestDisabled => state.depth_enable = false,
                        GraphicsPipelineVariant::StencilTestDisabled => {
                            state.stencil_enable = false;
                        }
                        _ => {}
                    }
                    edited
                        .subobjects
                        .push(PipelineSubobject::DepthStencil(state));
                }
                if !found_raster && matches!(variant, GraphicsPipelineVariant::CullingDisabled) {
                    let mut state = default_rasterizer_state();
                    state.cull_mode = 1;
                    edited.subobjects.push(PipelineSubobject::Rasterizer(state));
                }
                if !found_blend
                    && matches!(
                        variant,
                        GraphicsPipelineVariant::WriteMaskDisabled { .. }
                            | GraphicsPipelineVariant::BlendDisabled { .. }
                    )
                {
                    let mut blend = default_blend_state();
                    match variant {
                        GraphicsPipelineVariant::WriteMaskDisabled { slot } => {
                            blend.render_targets[slot as usize].render_target_write_mask = 0xf;
                        }
                        GraphicsPipelineVariant::BlendDisabled { slot } => {
                            blend.render_targets[slot as usize].blend_enable = false;
                        }
                        _ => {}
                    }
                    edited
                        .subobjects
                        .push(PipelineSubobject::Blend(Box::new(blend)));
                }
                Some(Self::Stream(Box::new(edited)))
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum PipelineDesc {
    Graphics(Box<GraphicsPipeline>),
    Compute(Box<ComputePipeline>),
    Stream(Box<StreamPipeline>),
}

#[derive(Clone, Debug)]
pub struct GraphicsPipelineView<'a> {
    pub root_signature: Option<ObjectId>,
    pub vs: &'a [u8],
    pub ps: &'a [u8],
    pub ds: &'a [u8],
    pub hs: &'a [u8],
    pub gs: &'a [u8],
    pub input_layout: &'a [InputElement],
    pub ib_strip_cut_value: u32,
    pub primitive_topology_type: u32,
    pub blend_state: BlendDesc,
    pub sample_mask: u32,
    pub rasterizer_state: RasterizerDesc,
    pub depth_stencil_state: DepthStencilDesc,
}

fn default_render_target_blend() -> RenderTargetBlend {
    RenderTargetBlend {
        blend_enable: false,
        logic_op_enable: false,
        src_blend: 1,
        dest_blend: 0,
        blend_op: 1,
        src_blend_alpha: 1,
        dest_blend_alpha: 0,
        blend_op_alpha: 1,
        logic_op: 0,
        render_target_write_mask: 0,
    }
}

pub(crate) fn default_blend_state() -> BlendDesc {
    let mut targets = [default_render_target_blend(); 8];
    targets[0].render_target_write_mask = 0xf;
    BlendDesc {
        alpha_to_coverage_enable: false,
        independent_blend_enable: false,
        render_targets: targets,
    }
}

pub(crate) fn default_rasterizer_state() -> RasterizerDesc {
    RasterizerDesc {
        fill_mode: 3,
        cull_mode: 3,
        front_counter_clockwise: false,
        depth_bias: 0,
        depth_bias_clamp: 0.0,
        slope_scaled_depth_bias: 0.0,
        depth_clip_enable: true,
        multisample_enable: false,
        antialiased_line_enable: false,
        forced_sample_count: 0,
        conservative_raster: 0,
    }
}

fn default_depth_stencil_op() -> DepthStencilOp {
    DepthStencilOp {
        stencil_fail_op: 1,
        stencil_depth_fail_op: 1,
        stencil_pass_op: 1,
        stencil_func: 8,
    }
}

pub(crate) fn default_depth_stencil_state() -> DepthStencilDesc {
    DepthStencilDesc {
        depth_enable: true,
        depth_write_mask: 1,
        depth_func: 2,
        stencil_enable: false,
        stencil_read_mask: 0xff,
        stencil_write_mask: 0xff,
        front_face: default_depth_stencil_op(),
        back_face: default_depth_stencil_op(),
    }
}

impl GraphicsPipeline {
    pub fn view(&self) -> GraphicsPipelineView<'_> {
        GraphicsPipelineView {
            root_signature: self.root_signature,
            vs: &self.vs,
            ps: &self.ps,
            ds: &self.ds,
            hs: &self.hs,
            gs: &self.gs,
            input_layout: &self.input_layout,
            ib_strip_cut_value: self.ib_strip_cut_value,
            primitive_topology_type: self.primitive_topology_type,
            blend_state: self.blend_state.clone(),
            sample_mask: self.sample_mask,
            rasterizer_state: self.rasterizer_state,
            depth_stencil_state: self.depth_stencil_state,
        }
    }
}

impl PipelineDesc {
    pub fn graphics(&self) -> Option<GraphicsPipelineView<'_>> {
        match self {
            Self::Graphics(graphics) => Some(graphics.view()),
            Self::Compute(_) => None,
            Self::Stream(stream) => {
                let mut root_signature = None;
                let mut vs: &[u8] = &[];
                let mut ps: &[u8] = &[];
                let mut ds: &[u8] = &[];
                let mut hs: &[u8] = &[];
                let mut gs: &[u8] = &[];
                let mut input_layout: &[InputElement] = &[];
                let mut ib_strip_cut_value = 0;
                let mut primitive_topology_type = 0;
                let mut blend_state = default_blend_state();
                let mut sample_mask = u32::MAX;
                let mut rasterizer_state = default_rasterizer_state();
                let mut depth_stencil_state = default_depth_stencil_state();
                for subobject in &stream.subobjects {
                    match subobject {
                        PipelineSubobject::RootSignature {
                            root_signature: value,
                        } => {
                            root_signature = *value;
                        }
                        PipelineSubobject::VertexShader(bytes) => vs = bytes,
                        PipelineSubobject::PixelShader(bytes) => ps = bytes,
                        PipelineSubobject::DomainShader(bytes) => ds = bytes,
                        PipelineSubobject::HullShader(bytes) => hs = bytes,
                        PipelineSubobject::GeometryShader(bytes) => gs = bytes,
                        PipelineSubobject::InputLayout(elements) => input_layout = elements,
                        PipelineSubobject::IbStripCutValue(value) => ib_strip_cut_value = *value,
                        PipelineSubobject::PrimitiveTopology(value) => {
                            primitive_topology_type = *value;
                        }
                        PipelineSubobject::Blend(blend) => blend_state = blend.as_ref().clone(),
                        PipelineSubobject::SampleMask(value) => sample_mask = *value,
                        PipelineSubobject::Rasterizer(rasterizer) => {
                            rasterizer_state = *rasterizer;
                        }
                        PipelineSubobject::Rasterizer1(rasterizer) => {
                            rasterizer_state = RasterizerDesc {
                                fill_mode: rasterizer.fill_mode,
                                cull_mode: rasterizer.cull_mode,
                                front_counter_clockwise: rasterizer.front_counter_clockwise,
                                depth_bias: rasterizer.depth_bias as i32,
                                depth_bias_clamp: rasterizer.depth_bias_clamp,
                                slope_scaled_depth_bias: rasterizer.slope_scaled_depth_bias,
                                depth_clip_enable: rasterizer.depth_clip_enable,
                                multisample_enable: rasterizer.multisample_enable,
                                antialiased_line_enable: rasterizer.antialiased_line_enable,
                                forced_sample_count: rasterizer.forced_sample_count,
                                conservative_raster: rasterizer.conservative_raster,
                            };
                        }
                        PipelineSubobject::Rasterizer2(rasterizer) => {
                            rasterizer_state = RasterizerDesc {
                                fill_mode: rasterizer.fill_mode,
                                cull_mode: rasterizer.cull_mode,
                                front_counter_clockwise: rasterizer.front_counter_clockwise,
                                depth_bias: rasterizer.depth_bias as i32,
                                depth_bias_clamp: rasterizer.depth_bias_clamp,
                                slope_scaled_depth_bias: rasterizer.slope_scaled_depth_bias,
                                depth_clip_enable: rasterizer.depth_clip_enable,
                                multisample_enable: false,
                                antialiased_line_enable: false,
                                forced_sample_count: rasterizer.forced_sample_count,
                                conservative_raster: rasterizer.conservative_raster,
                            };
                        }
                        PipelineSubobject::DepthStencil(state) => depth_stencil_state = *state,
                        PipelineSubobject::DepthStencil1(state) => {
                            depth_stencil_state = DepthStencilDesc {
                                depth_enable: state.depth_enable,
                                depth_write_mask: state.depth_write_mask,
                                depth_func: state.depth_func,
                                stencil_enable: state.stencil_enable,
                                stencil_read_mask: state.stencil_read_mask,
                                stencil_write_mask: state.stencil_write_mask,
                                front_face: DepthStencilOp {
                                    stencil_fail_op: state.front_face.stencil_fail_op,
                                    stencil_depth_fail_op: state.front_face.stencil_depth_fail_op,
                                    stencil_pass_op: state.front_face.stencil_pass_op,
                                    stencil_func: state.front_face.stencil_func,
                                },
                                back_face: DepthStencilOp {
                                    stencil_fail_op: state.back_face.stencil_fail_op,
                                    stencil_depth_fail_op: state.back_face.stencil_depth_fail_op,
                                    stencil_pass_op: state.back_face.stencil_pass_op,
                                    stencil_func: state.back_face.stencil_func,
                                },
                            };
                        }
                        PipelineSubobject::DepthStencil2(state) => {
                            depth_stencil_state = DepthStencilDesc {
                                depth_enable: state.depth_enable,
                                depth_write_mask: state.depth_write_mask,
                                depth_func: state.depth_func,
                                stencil_enable: state.stencil_enable,
                                stencil_read_mask: state.front_face.stencil_read_mask,
                                stencil_write_mask: state.front_face.stencil_write_mask,
                                front_face: DepthStencilOp {
                                    stencil_fail_op: state.front_face.stencil_fail_op,
                                    stencil_depth_fail_op: state.front_face.stencil_depth_fail_op,
                                    stencil_pass_op: state.front_face.stencil_pass_op,
                                    stencil_func: state.front_face.stencil_func,
                                },
                                back_face: DepthStencilOp {
                                    stencil_fail_op: state.back_face.stencil_fail_op,
                                    stencil_depth_fail_op: state.back_face.stencil_depth_fail_op,
                                    stencil_pass_op: state.back_face.stencil_pass_op,
                                    stencil_func: state.back_face.stencil_func,
                                },
                            };
                        }
                        _ => {}
                    }
                }
                if vs.is_empty() && ps.is_empty() && ds.is_empty() && hs.is_empty() && gs.is_empty()
                {
                    return None;
                }
                Some(GraphicsPipelineView {
                    root_signature,
                    vs,
                    ps,
                    ds,
                    hs,
                    gs,
                    input_layout,
                    ib_strip_cut_value,
                    primitive_topology_type,
                    blend_state,
                    sample_mask,
                    rasterizer_state,
                    depth_stencil_state,
                })
            }
        }
    }

    pub fn compute_only(&self) -> bool {
        match self {
            Self::Graphics(_) => false,
            Self::Compute(_) => true,
            Self::Stream(stream) => {
                let mut compute = false;
                for subobject in &stream.subobjects {
                    match subobject {
                        PipelineSubobject::ComputeShader(bytes) if !bytes.is_empty() => {
                            compute = true;
                        }
                        PipelineSubobject::VertexShader(bytes)
                        | PipelineSubobject::PixelShader(bytes)
                        | PipelineSubobject::DomainShader(bytes)
                        | PipelineSubobject::HullShader(bytes)
                        | PipelineSubobject::GeometryShader(bytes)
                            if !bytes.is_empty() =>
                        {
                            return false;
                        }
                        PipelineSubobject::AmplificationShader(bytes)
                        | PipelineSubobject::MeshShader(bytes)
                            if !bytes.is_empty() =>
                        {
                            return false;
                        }
                        _ => {}
                    }
                }
                compute
            }
        }
    }

    pub fn root_signature(&self) -> Option<ObjectId> {
        match self {
            Self::Graphics(graphics) => graphics.root_signature,
            Self::Compute(compute) => compute.root_signature,
            Self::Stream(stream) => stream.subobjects.iter().find_map(|subobject| {
                if let PipelineSubobject::RootSignature { root_signature } = subobject {
                    *root_signature
                } else {
                    None
                }
            }),
        }
    }

    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        match self {
            Self::Graphics(graphics) => {
                let GraphicsPipeline {
                    root_signature,
                    vs,
                    ps,
                    ds,
                    hs,
                    gs,
                    stream_output,
                    blend_state,
                    sample_mask,
                    rasterizer_state,
                    depth_stencil_state,
                    input_layout,
                    ib_strip_cut_value,
                    primitive_topology_type,
                    num_render_targets,
                    rtv_formats,
                    dsv_format,
                    sample_count,
                    sample_quality,
                    node_mask,
                    cached_pso,
                    flags,
                } = graphics.as_ref();
                writer.u8(0);
                put_option_object(writer, *root_signature);
                for bytecode in [vs, ps, ds, hs, gs] {
                    writer.count(bytecode.len())?;
                    writer.bytes(bytecode);
                }
                writer.count(stream_output.entries.len())?;
                for entry in &stream_output.entries {
                    writer.u32(entry.stream);
                    writer.string(&entry.semantic_name)?;
                    writer.u32(entry.semantic_index);
                    writer.u32(entry.start_component);
                    writer.u32(entry.component_count);
                    writer.u32(entry.output_slot);
                }
                put_u32_slice(writer, &stream_output.buffer_strides)?;
                writer.u32(stream_output.rasterized_stream);
                writer.bool(blend_state.alpha_to_coverage_enable);
                writer.bool(blend_state.independent_blend_enable);
                for target in &blend_state.render_targets {
                    encode_render_target_blend(writer, *target);
                }
                writer.u32(*sample_mask);
                encode_rasterizer(writer, *rasterizer_state);
                encode_depth_stencil(writer, *depth_stencil_state);
                writer.count(input_layout.len())?;
                for element in input_layout {
                    writer.string(&element.semantic_name)?;
                    writer.u32(element.semantic_index);
                    writer.u32(element.format);
                    writer.u32(element.input_slot);
                    writer.u32(element.aligned_byte_offset);
                    writer.u32(element.input_slot_class);
                    writer.u32(element.instance_data_step_rate);
                }
                writer.u32(*ib_strip_cut_value);
                writer.u32(*primitive_topology_type);
                writer.u32(*num_render_targets);
                for format in rtv_formats {
                    writer.u32(*format);
                }
                writer.u32(*dsv_format);
                writer.u32(*sample_count);
                writer.u32(*sample_quality);
                writer.u32(*node_mask);
                writer.count(cached_pso.len())?;
                writer.bytes(cached_pso);
                writer.u32(*flags);
            }
            Self::Compute(compute) => {
                let ComputePipeline {
                    root_signature,
                    cs,
                    node_mask,
                    cached_pso,
                    flags,
                } = compute.as_ref();
                writer.u8(1);
                put_option_object(writer, *root_signature);
                writer.count(cs.len())?;
                writer.bytes(cs);
                writer.u32(*node_mask);
                writer.count(cached_pso.len())?;
                writer.bytes(cached_pso);
                writer.u32(*flags);
            }
            Self::Stream(stream) => {
                writer.u8(2);
                stream.encode(writer)?;
            }
        }
        Ok(())
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        match reader.u8()? {
            0 => {
                let root_signature = get_option_object(reader)?;
                let read_bytecode = |reader: &mut Reader<'_>| reader.bytes();
                let vs = read_bytecode(reader)?;
                let ps = read_bytecode(reader)?;
                let ds = read_bytecode(reader)?;
                let hs = read_bytecode(reader)?;
                let gs = read_bytecode(reader)?;
                let entry_count = reader.count()?;
                let mut entries = Vec::with_capacity(entry_count.min(1 << 16));
                for _ in 0..entry_count {
                    entries.push(StreamOutputEntry {
                        stream: reader.u32()?,
                        semantic_name: reader.string()?,
                        semantic_index: reader.u32()?,
                        start_component: reader.u32()?,
                        component_count: reader.u32()?,
                        output_slot: reader.u32()?,
                    });
                }
                let stream_output = StreamOutput {
                    entries,
                    buffer_strides: get_u32_slice(reader)?,
                    rasterized_stream: reader.u32()?,
                };
                let alpha_to_coverage_enable = reader.bool()?;
                let independent_blend_enable = reader.bool()?;
                let mut render_targets = [RenderTargetBlend {
                    blend_enable: false,
                    logic_op_enable: false,
                    src_blend: 0,
                    dest_blend: 0,
                    blend_op: 0,
                    src_blend_alpha: 0,
                    dest_blend_alpha: 0,
                    blend_op_alpha: 0,
                    logic_op: 0,
                    render_target_write_mask: 0,
                }; 8];
                for target in &mut render_targets {
                    *target = decode_render_target_blend(reader)?;
                }
                let blend_state = BlendDesc {
                    alpha_to_coverage_enable,
                    independent_blend_enable,
                    render_targets,
                };
                let sample_mask = reader.u32()?;
                let rasterizer_state = decode_rasterizer(reader)?;
                let depth_stencil_state = decode_depth_stencil(reader)?;
                let element_count = reader.count()?;
                let mut input_layout = Vec::with_capacity(element_count.min(1 << 16));
                for _ in 0..element_count {
                    input_layout.push(InputElement {
                        semantic_name: reader.string()?,
                        semantic_index: reader.u32()?,
                        format: reader.u32()?,
                        input_slot: reader.u32()?,
                        aligned_byte_offset: reader.u32()?,
                        input_slot_class: reader.u32()?,
                        instance_data_step_rate: reader.u32()?,
                    });
                }
                let ib_strip_cut_value = reader.u32()?;
                let primitive_topology_type = reader.u32()?;
                let num_render_targets = reader.u32()?;
                let mut rtv_formats = [0u32; 8];
                for format in &mut rtv_formats {
                    *format = reader.u32()?;
                }
                let dsv_format = reader.u32()?;
                let sample_count = reader.u32()?;
                let sample_quality = reader.u32()?;
                let node_mask = reader.u32()?;
                let cached_pso = reader.bytes()?;
                let flags = reader.u32()?;
                Ok(Self::Graphics(Box::new(GraphicsPipeline {
                    root_signature,
                    vs,
                    ps,
                    ds,
                    hs,
                    gs,
                    stream_output,
                    blend_state,
                    sample_mask,
                    rasterizer_state,
                    depth_stencil_state,
                    input_layout,
                    ib_strip_cut_value,
                    primitive_topology_type,
                    num_render_targets,
                    rtv_formats,
                    dsv_format,
                    sample_count,
                    sample_quality,
                    node_mask,
                    cached_pso,
                    flags,
                })))
            }
            1 => Ok(Self::Compute(Box::new(ComputePipeline {
                root_signature: get_option_object(reader)?,
                cs: reader.bytes()?,
                node_mask: reader.u32()?,
                cached_pso: reader.bytes()?,
                flags: reader.u32()?,
            }))),
            2 => Ok(Self::Stream(Box::new(StreamPipeline::decode(reader)?))),
            value => Err(Error::UnknownTag {
                kind: "direct3d pipeline kind",
                value: u32::from(value),
            }),
        }
    }
}

fn encode_render_target_blend(writer: &mut Writer, target: RenderTargetBlend) {
    writer.bool(target.blend_enable);
    writer.bool(target.logic_op_enable);
    writer.u32(target.src_blend);
    writer.u32(target.dest_blend);
    writer.u32(target.blend_op);
    writer.u32(target.src_blend_alpha);
    writer.u32(target.dest_blend_alpha);
    writer.u32(target.blend_op_alpha);
    writer.u32(target.logic_op);
    writer.u8(target.render_target_write_mask);
}

fn decode_render_target_blend(reader: &mut Reader<'_>) -> Result<RenderTargetBlend> {
    Ok(RenderTargetBlend {
        blend_enable: reader.bool()?,
        logic_op_enable: reader.bool()?,
        src_blend: reader.u32()?,
        dest_blend: reader.u32()?,
        blend_op: reader.u32()?,
        src_blend_alpha: reader.u32()?,
        dest_blend_alpha: reader.u32()?,
        blend_op_alpha: reader.u32()?,
        logic_op: reader.u32()?,
        render_target_write_mask: reader.u8()?,
    })
}

fn encode_rasterizer(writer: &mut Writer, desc: RasterizerDesc) {
    writer.u32(desc.fill_mode);
    writer.u32(desc.cull_mode);
    writer.bool(desc.front_counter_clockwise);
    writer.i32(desc.depth_bias);
    writer.f32(desc.depth_bias_clamp);
    writer.f32(desc.slope_scaled_depth_bias);
    writer.bool(desc.depth_clip_enable);
    writer.bool(desc.multisample_enable);
    writer.bool(desc.antialiased_line_enable);
    writer.u32(desc.forced_sample_count);
    writer.u32(desc.conservative_raster);
}

fn decode_rasterizer(reader: &mut Reader<'_>) -> Result<RasterizerDesc> {
    Ok(RasterizerDesc {
        fill_mode: reader.u32()?,
        cull_mode: reader.u32()?,
        front_counter_clockwise: reader.bool()?,
        depth_bias: reader.i32()?,
        depth_bias_clamp: reader.f32()?,
        slope_scaled_depth_bias: reader.f32()?,
        depth_clip_enable: reader.bool()?,
        multisample_enable: reader.bool()?,
        antialiased_line_enable: reader.bool()?,
        forced_sample_count: reader.u32()?,
        conservative_raster: reader.u32()?,
    })
}

fn encode_depth_stencil(writer: &mut Writer, desc: DepthStencilDesc) {
    writer.bool(desc.depth_enable);
    writer.u32(desc.depth_write_mask);
    writer.u32(desc.depth_func);
    writer.bool(desc.stencil_enable);
    writer.u8(desc.stencil_read_mask);
    writer.u8(desc.stencil_write_mask);
    encode_depth_stencil_op(writer, desc.front_face);
    encode_depth_stencil_op(writer, desc.back_face);
}

fn decode_depth_stencil(reader: &mut Reader<'_>) -> Result<DepthStencilDesc> {
    Ok(DepthStencilDesc {
        depth_enable: reader.bool()?,
        depth_write_mask: reader.u32()?,
        depth_func: reader.u32()?,
        stencil_enable: reader.bool()?,
        stencil_read_mask: reader.u8()?,
        stencil_write_mask: reader.u8()?,
        front_face: decode_depth_stencil_op(reader)?,
        back_face: decode_depth_stencil_op(reader)?,
    })
}

fn encode_depth_stencil_op(writer: &mut Writer, op: DepthStencilOp) {
    writer.u32(op.stencil_fail_op);
    writer.u32(op.stencil_depth_fail_op);
    writer.u32(op.stencil_pass_op);
    writer.u32(op.stencil_func);
}

fn decode_depth_stencil_op(reader: &mut Reader<'_>) -> Result<DepthStencilOp> {
    Ok(DepthStencilOp {
        stencil_fail_op: reader.u32()?,
        stencil_depth_fail_op: reader.u32()?,
        stencil_pass_op: reader.u32()?,
        stencil_func: reader.u32()?,
    })
}
