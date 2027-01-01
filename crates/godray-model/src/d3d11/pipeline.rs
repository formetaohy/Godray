use godray_core::ObjectId;
use godray_core::binary::{Reader, Writer};

use crate::error::{Error, Result};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShaderStage {
    Vertex,
    Pixel,
    Compute,
    Geometry,
    Hull,
    Domain,
}

impl ShaderStage {
    pub const fn code(self) -> u8 {
        match self {
            Self::Vertex => 0,
            Self::Pixel => 1,
            Self::Compute => 2,
            Self::Geometry => 3,
            Self::Hull => 4,
            Self::Domain => 5,
        }
    }

    pub const fn from_code(code: u8) -> Option<Self> {
        match code {
            0 => Some(Self::Vertex),
            1 => Some(Self::Pixel),
            2 => Some(Self::Compute),
            3 => Some(Self::Geometry),
            4 => Some(Self::Hull),
            5 => Some(Self::Domain),
            _ => None,
        }
    }

    pub const fn name(self) -> &'static str {
        match self {
            Self::Vertex => "vs",
            Self::Pixel => "ps",
            Self::Compute => "cs",
            Self::Geometry => "gs",
            Self::Hull => "hs",
            Self::Domain => "ds",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StreamOutputElement {
    pub stream: u32,
    pub semantic_name: String,
    pub semantic_index: u32,
    pub start_component: u8,
    pub component_count: u8,
    pub output_slot: u8,
}

impl StreamOutputElement {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u32(self.stream);
        writer.string(&self.semantic_name)?;
        writer.u32(self.semantic_index);
        writer.u8(self.start_component);
        writer.u8(self.component_count);
        writer.u8(self.output_slot);
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            stream: reader.u32()?,
            semantic_name: reader.string()?,
            semantic_index: reader.u32()?,
            start_component: reader.u8()?,
            component_count: reader.u8()?,
            output_slot: reader.u8()?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StreamOutputDeclaration {
    pub elements: Vec<StreamOutputElement>,
    pub strides: Vec<u32>,
    pub rasterized_stream: u32,
}

impl StreamOutputDeclaration {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        crate::codec::put_vec(writer, &self.elements, |writer, element| {
            element.encode(writer)
        })?;
        writer.count(self.strides.len())?;
        for stride in &self.strides {
            writer.u32(*stride);
        }
        writer.u32(self.rasterized_stream);
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let elements = crate::codec::get_vec(reader, StreamOutputElement::decode)?;
        let strides = crate::codec::get_vec(reader, |reader| Ok(reader.u32()?))?;
        let rasterized_stream = reader.u32()?;
        Ok(Self {
            elements,
            strides,
            rasterized_stream,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shader {
    pub stage: ShaderStage,
    pub bytecode: Vec<u8>,
    pub stream_output: Option<StreamOutputDeclaration>,
    pub class_linkage: Option<ObjectId>,
}

impl Shader {
    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u8(self.stage.code());
        writer.count(self.bytecode.len())?;
        writer.bytes(&self.bytecode);
        match &self.stream_output {
            Some(declaration) => {
                writer.bool(true);
                declaration.encode(writer)?;
            }
            None => writer.bool(false),
        }
        match self.class_linkage {
            Some(linkage) => {
                writer.bool(true);
                writer.u32(linkage.raw());
            }
            None => writer.bool(false),
        }
        Ok(())
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let code = reader.u8()?;
        let stage = ShaderStage::from_code(code).ok_or(Error::UnknownTag {
            kind: "direct3d11 shader stage",
            value: u32::from(code),
        })?;
        let bytecode = reader.bytes()?;
        let stream_output = if reader.bool()? {
            Some(StreamOutputDeclaration::decode(reader)?)
        } else {
            None
        };
        let class_linkage = if reader.bool()? {
            Some(ObjectId::from_raw(reader.u32()?))
        } else {
            None
        };
        Ok(Self {
            stage,
            bytecode,
            stream_output,
            class_linkage,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ClassInstanceDesc {
    Named {
        name: String,
        index: u32,
    },
    Created {
        name: String,
        constant_buffer_offset: u32,
        constant_vector_offset: u32,
        texture_offset: u32,
        sampler_offset: u32,
    },
}

impl ClassInstanceDesc {
    pub(crate) fn encode(&self, writer: &mut Writer) -> Result<()> {
        match self {
            Self::Named { name, index } => {
                writer.u8(0);
                writer.string(name)?;
                writer.u32(*index);
            }
            Self::Created {
                name,
                constant_buffer_offset,
                constant_vector_offset,
                texture_offset,
                sampler_offset,
            } => {
                writer.u8(1);
                writer.string(name)?;
                writer.u32(*constant_buffer_offset);
                writer.u32(*constant_vector_offset);
                writer.u32(*texture_offset);
                writer.u32(*sampler_offset);
            }
        }
        Ok(())
    }

    pub(crate) fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        match reader.u8()? {
            0 => Ok(Self::Named {
                name: reader.string()?,
                index: reader.u32()?,
            }),
            1 => Ok(Self::Created {
                name: reader.string()?,
                constant_buffer_offset: reader.u32()?,
                constant_vector_offset: reader.u32()?,
                texture_offset: reader.u32()?,
                sampler_offset: reader.u32()?,
            }),
            value => Err(Error::UnknownTag {
                kind: "direct3d11 class instance",
                value: u32::from(value),
            }),
        }
    }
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

impl InputElement {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.string(&self.semantic_name)?;
        writer.u32(self.semantic_index);
        writer.u32(self.format);
        writer.u32(self.input_slot);
        writer.u32(self.aligned_byte_offset);
        writer.u32(self.input_slot_class);
        writer.u32(self.instance_data_step_rate);
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            semantic_name: reader.string()?,
            semantic_index: reader.u32()?,
            format: reader.u32()?,
            input_slot: reader.u32()?,
            aligned_byte_offset: reader.u32()?,
            input_slot_class: reader.u32()?,
            instance_data_step_rate: reader.u32()?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InputLayout {
    pub elements: Vec<InputElement>,
    pub shader_bytecode: Vec<u8>,
}

impl InputLayout {
    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        crate::codec::put_vec(writer, &self.elements, |writer, element| {
            element.encode(writer)
        })?;
        writer.count(self.shader_bytecode.len())?;
        writer.bytes(&self.shader_bytecode);
        Ok(())
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let elements = crate::codec::get_vec(reader, InputElement::decode)?;
        let shader_bytecode = reader.bytes()?;
        Ok(Self {
            elements,
            shader_bytecode,
        })
    }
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
    pub scissor_enable: bool,
    pub multisample_enable: bool,
    pub antialiased_line_enable: bool,
    pub forced_sample_count: u32,
    pub conservative_raster: u32,
}

impl RasterizerDesc {
    fn encode(&self, writer: &mut Writer) {
        writer.u32(self.fill_mode);
        writer.u32(self.cull_mode);
        writer.bool(self.front_counter_clockwise);
        writer.i32(self.depth_bias);
        writer.f32(self.depth_bias_clamp);
        writer.f32(self.slope_scaled_depth_bias);
        writer.bool(self.depth_clip_enable);
        writer.bool(self.scissor_enable);
        writer.bool(self.multisample_enable);
        writer.bool(self.antialiased_line_enable);
        writer.u32(self.forced_sample_count);
        writer.u32(self.conservative_raster);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            fill_mode: reader.u32()?,
            cull_mode: reader.u32()?,
            front_counter_clockwise: reader.bool()?,
            depth_bias: reader.i32()?,
            depth_bias_clamp: reader.f32()?,
            slope_scaled_depth_bias: reader.f32()?,
            depth_clip_enable: reader.bool()?,
            scissor_enable: reader.bool()?,
            multisample_enable: reader.bool()?,
            antialiased_line_enable: reader.bool()?,
            forced_sample_count: reader.u32()?,
            conservative_raster: reader.u32()?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StencilOpDesc {
    pub stencil_fail_op: u32,
    pub stencil_depth_fail_op: u32,
    pub stencil_pass_op: u32,
    pub stencil_func: u32,
}

impl StencilOpDesc {
    fn encode(&self, writer: &mut Writer) {
        writer.u32(self.stencil_fail_op);
        writer.u32(self.stencil_depth_fail_op);
        writer.u32(self.stencil_pass_op);
        writer.u32(self.stencil_func);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            stencil_fail_op: reader.u32()?,
            stencil_depth_fail_op: reader.u32()?,
            stencil_pass_op: reader.u32()?,
            stencil_func: reader.u32()?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DepthStencilDesc {
    pub depth_enable: bool,
    pub depth_write_mask: u32,
    pub depth_func: u32,
    pub stencil_enable: bool,
    pub stencil_read_mask: u8,
    pub stencil_write_mask: u8,
    pub front_face: StencilOpDesc,
    pub back_face: StencilOpDesc,
}

impl DepthStencilDesc {
    fn encode(&self, writer: &mut Writer) {
        writer.bool(self.depth_enable);
        writer.u32(self.depth_write_mask);
        writer.u32(self.depth_func);
        writer.bool(self.stencil_enable);
        writer.u8(self.stencil_read_mask);
        writer.u8(self.stencil_write_mask);
        self.front_face.encode(writer);
        self.back_face.encode(writer);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            depth_enable: reader.bool()?,
            depth_write_mask: reader.u32()?,
            depth_func: reader.u32()?,
            stencil_enable: reader.bool()?,
            stencil_read_mask: reader.u8()?,
            stencil_write_mask: reader.u8()?,
            front_face: StencilOpDesc::decode(reader)?,
            back_face: StencilOpDesc::decode(reader)?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RenderTargetBlendDesc {
    pub blend_enable: bool,
    pub src_blend: u32,
    pub dest_blend: u32,
    pub blend_op: u32,
    pub src_blend_alpha: u32,
    pub dest_blend_alpha: u32,
    pub blend_op_alpha: u32,
    pub render_target_write_mask: u8,
    pub logic_op_enable: bool,
    pub logic_op: u32,
}

impl RenderTargetBlendDesc {
    fn encode(&self, writer: &mut Writer) {
        writer.bool(self.blend_enable);
        writer.u32(self.src_blend);
        writer.u32(self.dest_blend);
        writer.u32(self.blend_op);
        writer.u32(self.src_blend_alpha);
        writer.u32(self.dest_blend_alpha);
        writer.u32(self.blend_op_alpha);
        writer.u8(self.render_target_write_mask);
        writer.bool(self.logic_op_enable);
        writer.u32(self.logic_op);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            blend_enable: reader.bool()?,
            src_blend: reader.u32()?,
            dest_blend: reader.u32()?,
            blend_op: reader.u32()?,
            src_blend_alpha: reader.u32()?,
            dest_blend_alpha: reader.u32()?,
            blend_op_alpha: reader.u32()?,
            render_target_write_mask: reader.u8()?,
            logic_op_enable: reader.bool()?,
            logic_op: reader.u32()?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct BlendDesc {
    pub alpha_to_coverage_enable: bool,
    pub independent_blend_enable: bool,
    pub render_targets: [RenderTargetBlendDesc; 8],
}

impl BlendDesc {
    fn encode(&self, writer: &mut Writer) {
        writer.bool(self.alpha_to_coverage_enable);
        writer.bool(self.independent_blend_enable);
        for target in &self.render_targets {
            target.encode(writer);
        }
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let alpha_to_coverage_enable = reader.bool()?;
        let independent_blend_enable = reader.bool()?;
        let mut render_targets = [RenderTargetBlendDesc {
            blend_enable: false,
            src_blend: 0,
            dest_blend: 0,
            blend_op: 0,
            src_blend_alpha: 0,
            dest_blend_alpha: 0,
            blend_op_alpha: 0,
            render_target_write_mask: 0,
            logic_op_enable: false,
            logic_op: 0,
        }; 8];
        for target in &mut render_targets {
            *target = RenderTargetBlendDesc::decode(reader)?;
        }
        Ok(Self {
            alpha_to_coverage_enable,
            independent_blend_enable,
            render_targets,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SamplerDesc {
    pub filter: u32,
    pub address_u: u32,
    pub address_v: u32,
    pub address_w: u32,
    pub mip_lod_bias: f32,
    pub max_anisotropy: u32,
    pub comparison_func: u32,
    pub border_color: [f32; 4],
    pub min_lod: f32,
    pub max_lod: f32,
}

impl SamplerDesc {
    fn encode(&self, writer: &mut Writer) {
        writer.u32(self.filter);
        writer.u32(self.address_u);
        writer.u32(self.address_v);
        writer.u32(self.address_w);
        writer.f32(self.mip_lod_bias);
        writer.u32(self.max_anisotropy);
        writer.u32(self.comparison_func);
        for component in self.border_color {
            writer.f32(component);
        }
        writer.f32(self.min_lod);
        writer.f32(self.max_lod);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            filter: reader.u32()?,
            address_u: reader.u32()?,
            address_v: reader.u32()?,
            address_w: reader.u32()?,
            mip_lod_bias: reader.f32()?,
            max_anisotropy: reader.u32()?,
            comparison_func: reader.u32()?,
            border_color: [reader.f32()?, reader.f32()?, reader.f32()?, reader.f32()?],
            min_lod: reader.f32()?,
            max_lod: reader.f32()?,
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum StateObject {
    Rasterizer(RasterizerDesc),
    DepthStencil(DepthStencilDesc),
    Blend(Box<BlendDesc>),
    Sampler(SamplerDesc),
}

impl StateObject {
    pub const fn kind_name(&self) -> &'static str {
        match self {
            Self::Rasterizer(_) => "rasterizer",
            Self::DepthStencil(_) => "depth-stencil",
            Self::Blend(_) => "blend",
            Self::Sampler(_) => "sampler",
        }
    }

    pub(crate) fn encode(&self, writer: &mut Writer) {
        match self {
            Self::Rasterizer(desc) => {
                writer.u8(0);
                desc.encode(writer);
            }
            Self::DepthStencil(desc) => {
                writer.u8(1);
                desc.encode(writer);
            }
            Self::Blend(desc) => {
                writer.u8(2);
                desc.encode(writer);
            }
            Self::Sampler(desc) => {
                writer.u8(3);
                desc.encode(writer);
            }
        }
    }

    pub(crate) fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        match reader.u8()? {
            0 => Ok(Self::Rasterizer(RasterizerDesc::decode(reader)?)),
            1 => Ok(Self::DepthStencil(DepthStencilDesc::decode(reader)?)),
            2 => Ok(Self::Blend(Box::new(BlendDesc::decode(reader)?))),
            3 => Ok(Self::Sampler(SamplerDesc::decode(reader)?)),
            value => Err(Error::UnknownTag {
                kind: "direct3d11 state object",
                value: u32::from(value),
            }),
        }
    }
}

impl Default for StencilOpDesc {
    fn default() -> Self {
        Self {
            stencil_fail_op: 1,
            stencil_depth_fail_op: 1,
            stencil_pass_op: 1,
            stencil_func: 8,
        }
    }
}

impl Default for DepthStencilDesc {
    fn default() -> Self {
        Self {
            depth_enable: true,
            depth_write_mask: 1,
            depth_func: 2,
            stencil_enable: false,
            stencil_read_mask: 0xff,
            stencil_write_mask: 0xff,
            front_face: StencilOpDesc::default(),
            back_face: StencilOpDesc::default(),
        }
    }
}

impl Default for RenderTargetBlendDesc {
    fn default() -> Self {
        Self {
            blend_enable: false,
            src_blend: 2,
            dest_blend: 1,
            blend_op: 1,
            src_blend_alpha: 2,
            dest_blend_alpha: 1,
            blend_op_alpha: 1,
            render_target_write_mask: 0xf,
            logic_op_enable: false,
            logic_op: 0,
        }
    }
}

impl Default for RasterizerDesc {
    fn default() -> Self {
        Self {
            fill_mode: 3,
            cull_mode: 3,
            front_counter_clockwise: false,
            depth_bias: 0,
            depth_bias_clamp: 0.0,
            slope_scaled_depth_bias: 0.0,
            depth_clip_enable: true,
            scissor_enable: false,
            multisample_enable: true,
            antialiased_line_enable: false,
            forced_sample_count: 0,
            conservative_raster: 0,
        }
    }
}
