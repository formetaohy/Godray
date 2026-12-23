use godray_core::ObjectId;
use godray_core::binary::{Reader, Writer};

use crate::error::{Error, Result};

use super::acceleration::AccelerationStructureDesc;
use super::function::FunctionTableDesc;
use super::pipeline::unknown_tag;
use super::tensor::TensorDesc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HeapDesc {
    pub size: u64,
    pub resource_options: u64,
    pub heap_type: u32,
    pub sparse_page_size: u64,
    pub max_compatible_placement_sparse_page_size: u64,
}

impl HeapDesc {
    fn encode(&self, writer: &mut Writer) {
        writer.u64(self.size);
        writer.u64(self.resource_options);
        writer.u32(self.heap_type);
        writer.u64(self.sparse_page_size);
        writer.u64(self.max_compatible_placement_sparse_page_size);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            size: reader.u64()?,
            resource_options: reader.u64()?,
            heap_type: reader.u32()?,
            sparse_page_size: reader.u64()?,
            max_compatible_placement_sparse_page_size: reader.u64()?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HeapPlacement {
    pub heap: ObjectId,
    pub offset: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EventDesc {
    pub shared: bool,
}

impl EventDesc {
    fn encode(&self, writer: &mut Writer) {
        writer.bool(self.shared);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            shared: reader.bool()?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BufferDesc {
    pub length: u64,
    pub options: u64,
}

impl BufferDesc {
    fn encode(&self, writer: &mut Writer) {
        writer.u64(self.length);
        writer.u64(self.options);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            length: reader.u64()?,
            options: reader.u64()?,
        })
    }
}

pub const TEXTURE_USAGE_SHADER_READ: u64 = 1;
pub const TEXTURE_USAGE_SHADER_WRITE: u64 = 2;
pub const TEXTURE_USAGE_RENDER_TARGET: u64 = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TextureDesc {
    pub texture_type: u32,
    pub pixel_format: u32,
    pub width: u32,
    pub height: u32,
    pub depth: u32,
    pub mipmap_level_count: u32,
    pub sample_count: u32,
    pub array_length: u32,
    pub usage: u64,
    pub options: u64,
}

impl TextureDesc {
    fn encode(&self, writer: &mut Writer) {
        writer.u32(self.texture_type);
        writer.u32(self.pixel_format);
        writer.u32(self.width);
        writer.u32(self.height);
        writer.u32(self.depth);
        writer.u32(self.mipmap_level_count);
        writer.u32(self.sample_count);
        writer.u32(self.array_length);
        writer.u64(self.usage);
        writer.u64(self.options);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            texture_type: reader.u32()?,
            pixel_format: reader.u32()?,
            width: reader.u32()?,
            height: reader.u32()?,
            depth: reader.u32()?,
            mipmap_level_count: reader.u32()?,
            sample_count: reader.u32()?,
            array_length: reader.u32()?,
            usage: reader.u64()?,
            options: reader.u64()?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IndirectCommandBufferDesc {
    pub command_types: u64,
    pub inherit_pipeline_state: bool,
    pub inherit_buffers: bool,
    pub inherit_depth_stencil_state: bool,
    pub inherit_depth_bias: bool,
    pub inherit_depth_clip_mode: bool,
    pub inherit_cull_mode: bool,
    pub inherit_front_facing_winding: bool,
    pub inherit_triangle_fill_mode: bool,
    pub max_command_count: u32,
    pub max_vertex_buffer_bind_count: u32,
    pub max_fragment_buffer_bind_count: u32,
    pub max_kernel_buffer_bind_count: u32,
    pub max_kernel_threadgroup_memory_bind_count: u32,
    pub max_object_buffer_bind_count: u32,
    pub max_mesh_buffer_bind_count: u32,
    pub max_object_threadgroup_memory_bind_count: u32,
    pub support_ray_tracing: bool,
    pub support_dynamic_attribute_stride: bool,
    pub support_color_attachment_mapping: bool,
    pub options: u64,
}

pub const INDIRECT_COMMAND_CONCURRENT_DISPATCH: u64 = 16;
pub const INDIRECT_COMMAND_CONCURRENT_DISPATCH_THREADS: u64 = 32;

impl IndirectCommandBufferDesc {
    pub const fn compute(&self) -> bool {
        self.command_types
            & (INDIRECT_COMMAND_CONCURRENT_DISPATCH | INDIRECT_COMMAND_CONCURRENT_DISPATCH_THREADS)
            != 0
    }

    fn encode(&self, writer: &mut Writer) {
        writer.u64(self.command_types);
        writer.bool(self.inherit_pipeline_state);
        writer.bool(self.inherit_buffers);
        writer.bool(self.inherit_depth_stencil_state);
        writer.bool(self.inherit_depth_bias);
        writer.bool(self.inherit_depth_clip_mode);
        writer.bool(self.inherit_cull_mode);
        writer.bool(self.inherit_front_facing_winding);
        writer.bool(self.inherit_triangle_fill_mode);
        writer.u32(self.max_command_count);
        writer.u32(self.max_vertex_buffer_bind_count);
        writer.u32(self.max_fragment_buffer_bind_count);
        writer.u32(self.max_kernel_buffer_bind_count);
        writer.u32(self.max_kernel_threadgroup_memory_bind_count);
        writer.u32(self.max_object_buffer_bind_count);
        writer.u32(self.max_mesh_buffer_bind_count);
        writer.u32(self.max_object_threadgroup_memory_bind_count);
        writer.bool(self.support_ray_tracing);
        writer.bool(self.support_dynamic_attribute_stride);
        writer.bool(self.support_color_attachment_mapping);
        writer.u64(self.options);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            command_types: reader.u64()?,
            inherit_pipeline_state: reader.bool()?,
            inherit_buffers: reader.bool()?,
            inherit_depth_stencil_state: reader.bool()?,
            inherit_depth_bias: reader.bool()?,
            inherit_depth_clip_mode: reader.bool()?,
            inherit_cull_mode: reader.bool()?,
            inherit_front_facing_winding: reader.bool()?,
            inherit_triangle_fill_mode: reader.bool()?,
            max_command_count: reader.u32()?,
            max_vertex_buffer_bind_count: reader.u32()?,
            max_fragment_buffer_bind_count: reader.u32()?,
            max_kernel_buffer_bind_count: reader.u32()?,
            max_kernel_threadgroup_memory_bind_count: reader.u32()?,
            max_object_buffer_bind_count: reader.u32()?,
            max_mesh_buffer_bind_count: reader.u32()?,
            max_object_threadgroup_memory_bind_count: reader.u32()?,
            support_ray_tracing: reader.bool()?,
            support_dynamic_attribute_stride: reader.bool()?,
            support_color_attachment_mapping: reader.bool()?,
            options: reader.u64()?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TextureViewPoolDesc {
    pub resource_view_count: u32,
}

impl TextureViewPoolDesc {
    pub fn encode(&self, writer: &mut Writer) {
        writer.u32(self.resource_view_count);
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            resource_view_count: reader.u32()?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TextureViewDescriptorDesc {
    pub pixel_format: u32,
    pub texture_type: u32,
    pub level_location: u32,
    pub level_length: u32,
    pub slice_location: u32,
    pub slice_length: u32,
    pub swizzle: [u8; 4],
    pub min_lod_bits: u32,
}

impl TextureViewDescriptorDesc {
    fn encode(&self, writer: &mut Writer) {
        writer.u32(self.pixel_format);
        writer.u32(self.texture_type);
        writer.u32(self.level_location);
        writer.u32(self.level_length);
        writer.u32(self.slice_location);
        writer.u32(self.slice_length);
        writer.bytes(&self.swizzle);
        writer.u32(self.min_lod_bits);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let pixel_format = reader.u32()?;
        let texture_type = reader.u32()?;
        let level_location = reader.u32()?;
        let level_length = reader.u32()?;
        let slice_location = reader.u32()?;
        let slice_length = reader.u32()?;
        let swizzle = reader.slice(4)?;
        let min_lod_bits = reader.u32()?;
        Ok(Self {
            pixel_format,
            texture_type,
            level_location,
            level_length,
            slice_location,
            slice_length,
            swizzle: [swizzle[0], swizzle[1], swizzle[2], swizzle[3]],
            min_lod_bits,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TextureViewSource {
    Texture {
        texture: ObjectId,
        descriptor: Option<TextureViewDescriptorDesc>,
    },
    Buffer {
        buffer: ObjectId,
        descriptor: TextureDesc,
        offset: u64,
        bytes_per_row: u64,
    },
}

impl TextureViewSource {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        match self {
            Self::Texture {
                texture,
                descriptor,
            } => {
                writer.u8(0);
                writer.u32(texture.raw());
                match descriptor {
                    Some(descriptor) => {
                        writer.bool(true);
                        descriptor.encode(writer);
                    }
                    None => writer.bool(false),
                }
            }
            Self::Buffer {
                buffer,
                descriptor,
                offset,
                bytes_per_row,
            } => {
                writer.u8(1);
                writer.u32(buffer.raw());
                descriptor.encode(writer);
                writer.u64(*offset);
                writer.u64(*bytes_per_row);
            }
        }
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        match reader.u8()? {
            0 => Ok(Self::Texture {
                texture: ObjectId::from_raw(reader.u32()?),
                descriptor: if reader.bool()? {
                    Some(TextureViewDescriptorDesc::decode(reader)?)
                } else {
                    None
                },
            }),
            1 => Ok(Self::Buffer {
                buffer: ObjectId::from_raw(reader.u32()?),
                descriptor: TextureDesc::decode(reader)?,
                offset: reader.u64()?,
                bytes_per_row: reader.u64()?,
            }),
            value => Err(unknown_tag("metal texture view source", value)),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextureViewDesc {
    pub pool: ObjectId,
    pub index: u32,
    pub source: TextureViewSource,
}

impl TextureViewDesc {
    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u32(self.pool.raw());
        writer.u32(self.index);
        self.source.encode(writer)
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            pool: ObjectId::from_raw(reader.u32()?),
            index: reader.u32()?,
            source: TextureViewSource::decode(reader)?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ResidencySetDesc {
    pub initial_capacity: u64,
}

impl ResidencySetDesc {
    pub fn encode(&self, writer: &mut Writer) {
        writer.u64(self.initial_capacity);
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            initial_capacity: reader.u64()?,
        })
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ResidencySetState {
    pub resources: Vec<ObjectId>,
    pub committed: bool,
    pub requested: bool,
}

impl ResidencySetState {
    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.count(self.resources.len())?;
        for resource in &self.resources {
            writer.u32(resource.raw());
        }
        writer.bool(self.committed);
        writer.bool(self.requested);
        Ok(())
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let count = reader.count()?;
        let mut resources = Vec::with_capacity(count.min(1 << 16));
        for _ in 0..count {
            resources.push(ObjectId::from_raw(reader.u32()?));
        }
        Ok(Self {
            resources,
            committed: reader.bool()?,
            requested: reader.bool()?,
        })
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ArgumentTableDesc {
    pub max_buffer_bind_count: u32,
    pub max_texture_bind_count: u32,
    pub max_sampler_state_bind_count: u32,
    pub initialize_bindings: bool,
    pub support_attribute_strides: bool,
}

impl ArgumentTableDesc {
    pub fn encode(&self, writer: &mut Writer) {
        writer.u32(self.max_buffer_bind_count);
        writer.u32(self.max_texture_bind_count);
        writer.u32(self.max_sampler_state_bind_count);
        writer.bool(self.initialize_bindings);
        writer.bool(self.support_attribute_strides);
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            max_buffer_bind_count: reader.u32()?,
            max_texture_bind_count: reader.u32()?,
            max_sampler_state_bind_count: reader.u32()?,
            initialize_bindings: reader.bool()?,
            support_attribute_strides: reader.bool()?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PreprocessorMacroValue {
    String(String),
    Number(String),
}

impl PreprocessorMacroValue {
    pub fn text(&self) -> &str {
        match self {
            Self::String(value) | Self::Number(value) => value,
        }
    }

    fn encode(&self, writer: &mut Writer) -> Result<()> {
        match self {
            Self::String(value) => {
                writer.u8(0);
                writer.string(value)?;
            }
            Self::Number(value) => {
                writer.u8(1);
                writer.string(value)?;
            }
        }
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(match reader.u8()? {
            0 => Self::String(reader.string()?),
            1 => Self::Number(reader.string()?),
            value => return Err(unknown_tag("metal preprocessor macro value", value)),
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PreprocessorMacro {
    pub name: String,
    pub value: PreprocessorMacroValue,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CompileOptions {
    pub language_version: Option<u32>,
    pub preprocessor_macros: Vec<PreprocessorMacro>,
}

impl CompileOptions {
    pub fn metal_version(&self) -> Option<u32> {
        self.language_version.map(|raw| {
            let major = raw >> 16;
            let minor = raw & 0xffff;
            major * 100 + minor * 10
        })
    }

    pub fn macro_definitions(&self) -> Vec<(String, String)> {
        self.preprocessor_macros
            .iter()
            .map(|entry| (entry.name.clone(), entry.value.text().to_owned()))
            .collect()
    }

    fn encode(&self, writer: &mut Writer) -> Result<()> {
        match self.language_version {
            Some(version) => {
                writer.bool(true);
                writer.u32(version);
            }
            None => writer.bool(false),
        }
        writer.count(self.preprocessor_macros.len())?;
        for entry in &self.preprocessor_macros {
            writer.string(&entry.name)?;
            entry.value.encode(writer)?;
        }
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let language_version = if reader.bool()? {
            Some(reader.u32()?)
        } else {
            None
        };
        let count = reader.count()?;
        let mut preprocessor_macros = Vec::with_capacity(count.min(1 << 16));
        for _ in 0..count {
            preprocessor_macros.push(PreprocessorMacro {
                name: reader.string()?,
                value: PreprocessorMacroValue::decode(reader)?,
            });
        }
        Ok(Self {
            language_version,
            preprocessor_macros,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ResourceKind {
    Buffer(BufferDesc),
    Texture(TextureDesc),
    IndirectCommandBuffer(IndirectCommandBufferDesc),
    AccelerationStructure(AccelerationStructureDesc),
    VisibleFunctionTable(FunctionTableDesc),
    IntersectionFunctionTable(FunctionTableDesc),
    Tensor(TensorDesc),
    Heap(HeapDesc),
    Fence,
    Event(EventDesc),
}

impl ResourceKind {
    pub const fn kind_name(&self) -> &'static str {
        match self {
            Self::Buffer(_) => "buffer",
            Self::Texture(_) => "texture",
            Self::IndirectCommandBuffer(_) => "indirect command buffer",
            Self::AccelerationStructure(_) => "acceleration structure",
            Self::VisibleFunctionTable(_) => "visible function table",
            Self::IntersectionFunctionTable(_) => "intersection function table",
            Self::Tensor(_) => "tensor",
            Self::Heap(_) => "heap",
            Self::Fence => "fence",
            Self::Event(_) => "event",
        }
    }

    fn encode(&self, writer: &mut Writer) -> Result<()> {
        match self {
            Self::Buffer(desc) => {
                writer.u8(0);
                desc.encode(writer);
            }
            Self::Texture(desc) => {
                writer.u8(1);
                desc.encode(writer);
            }
            Self::IndirectCommandBuffer(desc) => {
                writer.u8(2);
                desc.encode(writer);
            }
            Self::AccelerationStructure(desc) => {
                writer.u8(3);
                desc.encode(writer)?;
            }
            Self::VisibleFunctionTable(desc) => {
                writer.u8(4);
                desc.encode(writer);
            }
            Self::IntersectionFunctionTable(desc) => {
                writer.u8(5);
                desc.encode(writer);
            }
            Self::Tensor(desc) => {
                writer.u8(6);
                desc.encode(writer)?;
            }
            Self::Heap(desc) => {
                writer.u8(7);
                desc.encode(writer);
            }
            Self::Fence => writer.u8(8),
            Self::Event(desc) => {
                writer.u8(9);
                desc.encode(writer);
            }
        }
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        match reader.u8()? {
            0 => Ok(Self::Buffer(BufferDesc::decode(reader)?)),
            1 => Ok(Self::Texture(TextureDesc::decode(reader)?)),
            2 => Ok(Self::IndirectCommandBuffer(
                IndirectCommandBufferDesc::decode(reader)?,
            )),
            3 => Ok(Self::AccelerationStructure(
                AccelerationStructureDesc::decode(reader)?,
            )),
            4 => Ok(Self::VisibleFunctionTable(FunctionTableDesc::decode(
                reader,
            )?)),
            5 => Ok(Self::IntersectionFunctionTable(FunctionTableDesc::decode(
                reader,
            )?)),
            6 => Ok(Self::Tensor(TensorDesc::decode(reader)?)),
            7 => Ok(Self::Heap(HeapDesc::decode(reader)?)),
            8 => Ok(Self::Fence),
            9 => Ok(Self::Event(EventDesc::decode(reader)?)),
            value => Err(Error::UnknownTag {
                kind: "metal resource kind",
                value: u32::from(value),
            }),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResourceDesc {
    pub name: String,
    pub kind: ResourceKind,
}

impl ResourceDesc {
    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.string(&self.name)?;
        self.kind.encode(writer)?;
        Ok(())
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            name: reader.string()?,
            kind: ResourceKind::decode(reader)?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Library {
    pub source: bool,
    pub data: Vec<u8>,
    pub library_type: u32,
    pub install_name: Option<String>,
    pub dynamic_libraries: Vec<ObjectId>,
    pub compile_options: CompileOptions,
}

pub const LIBRARY_TYPE_EXECUTABLE: u32 = 0;
pub const LIBRARY_TYPE_DYNAMIC: u32 = 1;

impl Library {
    pub fn metadata_only(&self) -> bool {
        !self.source && self.data.is_empty()
    }

    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.bool(self.source);
        writer.count(self.data.len())?;
        writer.bytes(&self.data);
        writer.u32(self.library_type);
        match &self.install_name {
            Some(name) => {
                writer.bool(true);
                writer.string(name)?;
            }
            None => writer.bool(false),
        }
        writer.count(self.dynamic_libraries.len())?;
        for library in &self.dynamic_libraries {
            writer.u32(library.raw());
        }
        self.compile_options.encode(writer)?;
        Ok(())
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let source = reader.bool()?;
        let data = reader.bytes()?;
        let library_type = reader.u32()?;
        let install_name = if reader.bool()? {
            Some(reader.string()?)
        } else {
            None
        };
        let count = reader.count()?;
        let mut dynamic_libraries = Vec::with_capacity(count.min(1 << 16));
        for _ in 0..count {
            dynamic_libraries.push(ObjectId::from_raw(reader.u32()?));
        }
        let compile_options = CompileOptions::decode(reader)?;
        Ok(Self {
            source,
            data,
            library_type,
            install_name,
            dynamic_libraries,
            compile_options,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DynamicLibrarySource {
    Library(ObjectId),
    Binary(Vec<u8>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DynamicLibrary {
    pub install_name: String,
    pub source: DynamicLibrarySource,
}

impl DynamicLibrary {
    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.string(&self.install_name)?;
        match &self.source {
            DynamicLibrarySource::Library(library) => {
                writer.u8(0);
                writer.u32(library.raw());
            }
            DynamicLibrarySource::Binary(data) => {
                writer.u8(1);
                writer.count(data.len())?;
                writer.bytes(data);
            }
        }
        Ok(())
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let install_name = reader.string()?;
        let source = match reader.u8()? {
            0 => DynamicLibrarySource::Library(ObjectId::from_raw(reader.u32()?)),
            1 => DynamicLibrarySource::Binary(reader.bytes()?),
            value => return Err(unknown_tag("metal dynamic library source", value)),
        };
        Ok(Self {
            install_name,
            source,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Function {
    pub library: ObjectId,
    pub name: String,
}

impl Function {
    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u32(self.library.raw());
        writer.string(&self.name)?;
        Ok(())
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            library: ObjectId::from_raw(reader.u32()?),
            name: reader.string()?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BinaryFunction {
    pub name: String,
    pub function: ObjectId,
    pub options: u64,
}

impl BinaryFunction {
    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.string(&self.name)?;
        writer.u32(self.function.raw());
        writer.u64(self.options);
        Ok(())
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            name: reader.string()?,
            function: ObjectId::from_raw(reader.u32()?),
            options: reader.u64()?,
        })
    }
}

pub fn function_constant_data_size(data_type: u32) -> Option<usize> {
    let vector = |scalar: usize, components: u32| match components {
        1 => scalar,
        2 => scalar * 2,
        3 | 4 => scalar * 4,
        _ => unreachable!("vector components are 1..=4"),
    };
    match data_type {
        3 => Some(vector(4, 1)),
        4 => Some(vector(4, 2)),
        5 => Some(vector(4, 3)),
        6 => Some(vector(4, 4)),
        7..=15 => {
            let index = data_type - 7;
            Some((index / 3 + 2) as usize * vector(4, index % 3 + 2))
        }
        16 => Some(vector(2, 1)),
        17 => Some(vector(2, 2)),
        18 => Some(vector(2, 3)),
        19 => Some(vector(2, 4)),
        20..=28 => {
            let index = data_type - 20;
            Some((index / 3 + 2) as usize * vector(2, index % 3 + 2))
        }
        29..=36 => Some(vector(4, (data_type - 29) % 4 + 1)),
        37..=44 => Some(vector(2, (data_type - 37) % 4 + 1)),
        45..=52 => Some(vector(1, (data_type - 45) % 4 + 1)),
        53..=56 => Some(vector(1, data_type - 53 + 1)),
        58 | 59 | 60 | 78 | 79 | 80 | 115 | 116 | 117 | 118 | 139 | 140 => Some(8),
        81..=88 => Some(vector(8, (data_type - 81) % 4 + 1)),
        121..=124 => Some(vector(2, data_type - 121 + 1)),
        _ => None,
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FunctionConstantLocation {
    Index(u64),
    Name(String),
}

impl FunctionConstantLocation {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        match self {
            Self::Index(index) => {
                writer.u8(0);
                writer.u64(*index);
            }
            Self::Name(name) => {
                writer.u8(1);
                writer.string(name)?;
            }
        }
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        match reader.u8()? {
            0 => Ok(Self::Index(reader.u64()?)),
            1 => Ok(Self::Name(reader.string()?)),
            value => Err(unknown_tag("metal function constant location", value)),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FunctionConstant {
    pub location: FunctionConstantLocation,
    pub data_type: u32,
    pub data: Vec<u8>,
}

impl FunctionConstant {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        self.location.encode(writer)?;
        writer.u32(self.data_type);
        writer.count(self.data.len())?;
        writer.bytes(&self.data);
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            location: FunctionConstantLocation::decode(reader)?,
            data_type: reader.u32()?,
            data: reader.bytes()?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FunctionNodeArgument {
    Input(u64),
    Node(u32),
}

impl FunctionNodeArgument {
    fn encode(&self, writer: &mut Writer) {
        match self {
            Self::Input(index) => {
                writer.u8(0);
                writer.u64(*index);
            }
            Self::Node(index) => {
                writer.u8(1);
                writer.u32(*index);
            }
        }
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        match reader.u8()? {
            0 => Ok(Self::Input(reader.u64()?)),
            1 => Ok(Self::Node(reader.u32()?)),
            value => Err(unknown_tag("metal function node argument", value)),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FunctionNode {
    pub name: String,
    pub arguments: Vec<FunctionNodeArgument>,
    pub control_dependencies: Vec<u32>,
}

impl FunctionNode {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.string(&self.name)?;
        writer.count(self.arguments.len())?;
        for argument in &self.arguments {
            argument.encode(writer);
        }
        writer.count(self.control_dependencies.len())?;
        for dependency in &self.control_dependencies {
            writer.u32(*dependency);
        }
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let name = reader.string()?;
        let count = reader.count()?;
        let mut arguments = Vec::with_capacity(count.min(1 << 16));
        for _ in 0..count {
            arguments.push(FunctionNodeArgument::decode(reader)?);
        }
        let count = reader.count()?;
        let mut control_dependencies = Vec::with_capacity(count.min(1 << 16));
        for _ in 0..count {
            control_dependencies.push(reader.u32()?);
        }
        Ok(Self {
            name,
            arguments,
            control_dependencies,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FunctionAttribute {
    AlwaysInline,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FunctionGraph {
    pub function_name: String,
    pub nodes: Vec<FunctionNode>,
    pub output_node: Option<u32>,
    pub attributes: Vec<FunctionAttribute>,
}

impl FunctionGraph {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.string(&self.function_name)?;
        writer.count(self.nodes.len())?;
        for node in &self.nodes {
            node.encode(writer)?;
        }
        match self.output_node {
            Some(index) => {
                writer.bool(true);
                writer.u32(index);
            }
            None => writer.bool(false),
        }
        writer.count(self.attributes.len())?;
        for attribute in &self.attributes {
            match attribute {
                FunctionAttribute::AlwaysInline => writer.u8(0),
            }
        }
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let function_name = reader.string()?;
        let count = reader.count()?;
        let mut nodes = Vec::with_capacity(count.min(1 << 16));
        for _ in 0..count {
            nodes.push(FunctionNode::decode(reader)?);
        }
        let output_node = if reader.bool()? {
            Some(reader.u32()?)
        } else {
            None
        };
        let count = reader.count()?;
        let mut attributes = Vec::with_capacity(count.min(1 << 16));
        for _ in 0..count {
            attributes.push(match reader.u8()? {
                0 => FunctionAttribute::AlwaysInline,
                value => return Err(unknown_tag("metal function attribute", value)),
            });
        }
        Ok(Self {
            function_name,
            nodes,
            output_node,
            attributes,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FunctionDescriptor {
    Specialized {
        base: ObjectId,
        name: Option<String>,
        constants: Vec<FunctionConstant>,
    },
    Stitched {
        functions: Vec<ObjectId>,
        graph: FunctionGraph,
    },
    Legacy {
        name: String,
        specialized_name: Option<String>,
        options: u64,
        constants: Vec<FunctionConstant>,
        intersection: bool,
    },
}

impl FunctionDescriptor {
    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        match self {
            Self::Specialized {
                base,
                name,
                constants,
            } => {
                writer.u8(0);
                writer.u32(base.raw());
                match name {
                    Some(name) => {
                        writer.bool(true);
                        writer.string(name)?;
                    }
                    None => writer.bool(false),
                }
                writer.count(constants.len())?;
                for constant in constants {
                    constant.encode(writer)?;
                }
            }
            Self::Stitched { functions, graph } => {
                writer.u8(1);
                writer.count(functions.len())?;
                for function in functions {
                    writer.u32(function.raw());
                }
                graph.encode(writer)?;
            }
            Self::Legacy {
                name,
                specialized_name,
                options,
                constants,
                intersection,
            } => {
                writer.u8(2);
                writer.string(name)?;
                match specialized_name {
                    Some(name) => {
                        writer.bool(true);
                        writer.string(name)?;
                    }
                    None => writer.bool(false),
                }
                writer.u64(*options);
                writer.bool(*intersection);
                writer.count(constants.len())?;
                for constant in constants {
                    constant.encode(writer)?;
                }
            }
        }
        Ok(())
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        match reader.u8()? {
            0 => {
                let base = ObjectId::from_raw(reader.u32()?);
                let name = if reader.bool()? {
                    Some(reader.string()?)
                } else {
                    None
                };
                let count = reader.count()?;
                let mut constants = Vec::with_capacity(count.min(1 << 16));
                for _ in 0..count {
                    constants.push(FunctionConstant::decode(reader)?);
                }
                Ok(Self::Specialized {
                    base,
                    name,
                    constants,
                })
            }
            1 => {
                let count = reader.count()?;
                let mut functions = Vec::with_capacity(count.min(1 << 16));
                for _ in 0..count {
                    functions.push(ObjectId::from_raw(reader.u32()?));
                }
                let graph = FunctionGraph::decode(reader)?;
                Ok(Self::Stitched { functions, graph })
            }
            2 => {
                let name = reader.string()?;
                let specialized_name = if reader.bool()? {
                    Some(reader.string()?)
                } else {
                    None
                };
                let options = reader.u64()?;
                let intersection = reader.bool()?;
                let count = reader.count()?;
                let mut constants = Vec::with_capacity(count.min(1 << 16));
                for _ in 0..count {
                    constants.push(FunctionConstant::decode(reader)?);
                }
                Ok(Self::Legacy {
                    name,
                    specialized_name,
                    options,
                    constants,
                    intersection,
                })
            }
            value => Err(unknown_tag("metal function descriptor", value)),
        }
    }
}
