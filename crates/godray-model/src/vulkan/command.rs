use godray_core::ObjectId;
use godray_core::binary::{Reader, Writer};
use godray_image::ClearValue;

use crate::codec::{
    get_bytes, get_clear, get_ints, get_option_u32, get_option_u64, get_uints, get_vec, put_clear,
    put_ints, put_option_u64, put_uints, put_vec,
};
use crate::error::{Error, Result};
use crate::vulkan::MultisampledRenderToSingleSampled;
use crate::vulkan::RenderPassTileShading;
use crate::vulkan::acceleration::{ClusterBuild, PartitionedBuild};
use crate::vulkan::gpa::{GpaSampleBeginInfo, sample_type_name};
use crate::vulkan::indirect::GeneratedCommandsInfo;
use crate::vulkan::state::{DynamicState, SampleLocation};
use crate::vulkan::submit::Recording;
use crate::vulkan::video::{VideoBeginCoding, VideoCodingControl, VideoDecode, VideoEncode};

pub const RENDERING_SUSPENDING: u32 = 0x0000_0002;

pub const RENDERING_RESUMING: u32 = 0x0000_0004;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ClearAttachment {
    pub aspect: u32,
    pub color_attachment: u32,
    pub value: ClearValue,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct ClearRect {
    pub rect: Rect,
    pub base_array_layer: u32,
    pub layer_count: u32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rect {
    pub offset: [i32; 2],
    pub extent: [u32; 2],
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DeviceGroupRenderPass {
    pub device_mask: u32,
    pub render_areas: Vec<Rect>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RenderPassPerformanceCounters {
    pub counter_addresses: Vec<Option<BufferSlice>>,
    pub serialize_regions: bool,
    pub counter_indices: Vec<u32>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Offset2D {
    pub x: i32,
    pub y: i32,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Viewport {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub min_depth: f32,
    pub max_depth: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SubresourceRange {
    pub aspect: u32,
    pub base_mip_level: u32,
    pub level_count: u32,
    pub base_array_layer: u32,
    pub layer_count: u32,
}

impl SubresourceRange {
    pub fn normalized(self, mip_levels: u32, array_layers: u32) -> Self {
        let mip_levels = mip_levels.max(1);
        let array_layers = array_layers.max(1);
        let base_mip_level = self.base_mip_level.min(mip_levels - 1);
        let base_array_layer = self.base_array_layer.min(array_layers - 1);
        Self {
            aspect: self.aspect,
            base_mip_level,
            level_count: self.level_count.clamp(1, mip_levels - base_mip_level),
            base_array_layer,
            layer_count: self.layer_count.clamp(1, array_layers - base_array_layer),
        }
    }

    pub fn of_layers(layers: SubresourceLayers) -> Self {
        Self {
            aspect: layers.aspect,
            base_mip_level: layers.mip_level,
            level_count: 1,
            base_array_layer: layers.base_array_layer,
            layer_count: layers.layer_count.max(1),
        }
    }

    pub fn covers(self, aspect: u32, mip_level: u32, array_layer: u32) -> bool {
        self.aspect & aspect == aspect
            && mip_level >= self.base_mip_level
            && mip_level < self.base_mip_level.saturating_add(self.level_count.max(1))
            && array_layer >= self.base_array_layer
            && array_layer
                < self
                    .base_array_layer
                    .saturating_add(self.layer_count.max(1))
    }

    pub fn intersects(self, other: Self) -> bool {
        self.aspect & other.aspect != 0
            && self.base_mip_level
                < other
                    .base_mip_level
                    .saturating_add(other.level_count.max(1))
            && other.base_mip_level < self.base_mip_level.saturating_add(self.level_count.max(1))
            && self.base_array_layer
                < other
                    .base_array_layer
                    .saturating_add(other.layer_count.max(1))
            && other.base_array_layer
                < self
                    .base_array_layer
                    .saturating_add(self.layer_count.max(1))
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct SubresourceLayers {
    pub aspect: u32,
    pub mip_level: u32,
    pub base_array_layer: u32,
    pub layer_count: u32,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct BufferCopy {
    pub source_offset: u64,
    pub destination_offset: u64,
    pub size: u64,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct BufferImageCopy {
    pub buffer_offset: u64,
    pub buffer_row_length: u32,
    pub buffer_image_height: u32,
    pub image_subresource: SubresourceLayers,
    pub image_offset: [i32; 3],
    pub image_extent: [u32; 3],
}

#[derive(Clone, Copy, Debug, Default)]
pub struct ImageCopy {
    pub source_subresource: SubresourceLayers,
    pub source_offset: [i32; 3],
    pub destination_subresource: SubresourceLayers,
    pub destination_offset: [i32; 3],
    pub extent: [u32; 3],
}

#[derive(Clone, Copy, Debug, Default)]
pub struct ImageBlit {
    pub source_subresource: SubresourceLayers,
    pub source_offsets: [[i32; 3]; 2],
    pub destination_subresource: SubresourceLayers,
    pub destination_offsets: [[i32; 3]; 2],
}

#[derive(Clone, Copy, Debug, Default)]
pub struct ImageResolve {
    pub source_subresource: SubresourceLayers,
    pub source_offset: [i32; 3],
    pub destination_subresource: SubresourceLayers,
    pub destination_offset: [i32; 3],
    pub extent: [u32; 3],
}

#[derive(Clone, Copy, Debug)]
pub struct HostLayoutTransitionInfo {
    pub image: ObjectId,
    pub old_layout: u32,
    pub new_layout: u32,
    pub range: SubresourceRange,
}

pub const UNSPECIFIED_BIND_POINT: u32 = u32::MAX;

pub mod tag {
    pub const BEGIN_RENDER_PASS: u8 = 0;
    pub const END_RENDER_PASS: u8 = 1;
    pub const BEGIN_RENDERING: u8 = 2;
    pub const END_RENDERING: u8 = 3;
    pub const BIND_PIPELINE: u8 = 4;
    pub const BIND_DESCRIPTOR_SETS: u8 = 5;
    pub const BIND_VERTEX_BUFFERS: u8 = 6;
    pub const BIND_INDEX_BUFFER: u8 = 7;
    pub const PUSH_CONSTANTS: u8 = 8;
    pub const SET_VIEWPORT: u8 = 9;
    pub const SET_SCISSOR: u8 = 10;
    pub const DRAW: u8 = 11;
    pub const DRAW_INDEXED: u8 = 12;
    pub const DRAW_INDIRECT: u8 = 13;
    pub const DISPATCH: u8 = 14;
    pub const DISPATCH_INDIRECT: u8 = 15;
    pub const COPY_BUFFER: u8 = 16;
    pub const COPY_BUFFER_IMAGE: u8 = 17;
    pub const COPY_IMAGE: u8 = 18;
    pub const BLIT_IMAGE: u8 = 19;
    pub const CLEAR_COLOR_IMAGE: u8 = 20;
    pub const CLEAR_DEPTH_STENCIL_IMAGE: u8 = 21;
    pub const BARRIER: u8 = 22;
    pub const MARKER_BEGIN: u8 = 23;
    pub const MARKER_END: u8 = 24;
    pub const INSERT_LABEL: u8 = 25;
    pub const EXECUTE_COMMANDS: u8 = 26;
    pub const NEXT_SUBPASS: u8 = 27;
    pub const RESOLVE_IMAGE: u8 = 28;
    pub const FILL_BUFFER: u8 = 29;
    pub const UPDATE_BUFFER: u8 = 30;
    pub const DRAW_INDIRECT_COUNT: u8 = 31;
    pub const SET_DYNAMIC: u8 = 32;
    pub const CLEAR_ATTACHMENTS: u8 = 33;
    pub const DRAW_MESH_TASKS: u8 = 34;
    pub const DRAW_MESH_TASKS_INDIRECT: u8 = 35;
    pub const DRAW_MESH_TASKS_INDIRECT_COUNT: u8 = 36;
    pub const DISPATCH_BASE: u8 = 37;
    pub const TRACE_RAYS: u8 = 38;
    pub const PUSH_DESCRIPTOR_SET: u8 = 39;
    pub const RESET_QUERY_POOL: u8 = 40;
    pub const BEGIN_QUERY: u8 = 41;
    pub const END_QUERY: u8 = 42;
    pub const WRITE_TIMESTAMP: u8 = 43;
    pub const COPY_QUERY_POOL_RESULTS: u8 = 44;
    pub const SET_EVENT: u8 = 45;
    pub const RESET_EVENT: u8 = 46;
    pub const WAIT_EVENTS: u8 = 47;
    pub const DRAW_MESH_TASKS_NV: u8 = 48;
    pub const CONDITIONAL_RENDERING_BEGIN: u8 = 49;
    pub const CONDITIONAL_RENDERING_END: u8 = 50;
    pub const DRAW_MULTI: u8 = 51;
    pub const DRAW_MULTI_INDEXED: u8 = 52;
    pub const WRITE_BUFFER_MARKER: u8 = 53;
    pub const BUILD_ACCELERATION_STRUCTURES: u8 = 54;
    pub const COPY_ACCELERATION_STRUCTURE: u8 = 55;
    pub const TRACE_RAYS_INDIRECT: u8 = 56;
    pub const BIND_DESCRIPTOR_BUFFERS: u8 = 57;
    pub const SET_DESCRIPTOR_BUFFER_OFFSETS: u8 = 58;
    pub const SET_DEVICE_MASK: u8 = 59;
    pub const BIND_SHADERS: u8 = 60;
    pub const SET_RAY_TRACING_PIPELINE_STACK_SIZE: u8 = 61;
    pub const WRITE_ACCELERATION_STRUCTURES_PROPERTIES: u8 = 62;
    pub const TRACE_RAYS_INDIRECT2: u8 = 63;
    pub const COPY_MEMORY: u8 = 64;
    pub const COPY_MEMORY_IMAGE: u8 = 65;
    pub const FILL_MEMORY: u8 = 66;
    pub const UPDATE_MEMORY: u8 = 67;
    pub const COPY_QUERY_POOL_RESULTS_MEMORY: u8 = 68;
    pub const WRITE_MEMORY_MARKER: u8 = 69;
    pub const BIND_RESOURCE_HEAP: u8 = 70;
    pub const BIND_SAMPLER_HEAP: u8 = 71;
    pub const PUSH_DATA: u8 = 72;
    pub const BIND_DESCRIPTOR_BUFFER_EMBEDDED_SAMPLERS: u8 = 73;
    pub const BIND_TRANSFORM_FEEDBACK_BUFFERS: u8 = 74;
    pub const BEGIN_TRANSFORM_FEEDBACK: u8 = 75;
    pub const END_TRANSFORM_FEEDBACK: u8 = 76;
    pub const DRAW_INDIRECT_BYTE_COUNT: u8 = 77;
    pub const BIND_SHADING_RATE_IMAGE: u8 = 78;
    pub const BUILD_MICROMAPS: u8 = 79;
    pub const COPY_MICROMAP: u8 = 80;
    pub const COPY_MICROMAP_TO_MEMORY: u8 = 81;
    pub const COPY_MEMORY_TO_MICROMAP: u8 = 82;
    pub const WRITE_MICROMAPS_PROPERTIES: u8 = 83;
    pub const COPY_ACCELERATION_STRUCTURE_TO_MEMORY: u8 = 84;
    pub const COPY_MEMORY_TO_ACCELERATION_STRUCTURE: u8 = 85;
    pub const EXECUTE_GENERATED_COMMANDS: u8 = 86;
    pub const WRITE_BUFFER_MARKER2: u8 = 87;
    pub const UPDATE_PIPELINE_INDIRECT_BUFFER: u8 = 88;
    pub const BIND_PIPELINE_SHADER_GROUP: u8 = 89;
    pub const CONVERT_COOPERATIVE_VECTOR_MATRIX: u8 = 90;
    pub const OPTICAL_FLOW_EXECUTE: u8 = 91;
    pub const COPY_MEMORY_INDIRECT: u8 = 92;
    pub const COPY_MEMORY_TO_IMAGE_INDIRECT: u8 = 93;
    pub const DECOMPRESS_MEMORY: u8 = 94;
    pub const DECOMPRESS_MEMORY_INDIRECT: u8 = 95;
    pub const SET_PERFORMANCE_MARKER_INTEL: u8 = 96;
    pub const SET_PERFORMANCE_OVERRIDE_INTEL: u8 = 97;
    pub const SET_PERFORMANCE_STREAM_MARKER_INTEL: u8 = 98;
    pub const SET_CHECKPOINT: u8 = 99;
    pub const BIND_INVOCATION_MASK: u8 = 100;
    pub const DRAW_CLUSTER: u8 = 101;
    pub const DRAW_CLUSTER_INDIRECT: u8 = 102;
    pub const SUBPASS_SHADING: u8 = 103;
    pub const BEGIN_PER_TILE_EXECUTION: u8 = 104;
    pub const END_PER_TILE_EXECUTION: u8 = 105;
    pub const DISPATCH_TILE: u8 = 106;
    pub const BIND_TILE_MEMORY: u8 = 107;
    pub const BUILD_CLUSTER_ACCELERATION_STRUCTURE: u8 = 108;
    pub const BUILD_PARTITIONED_ACCELERATION_STRUCTURES: u8 = 109;
    pub const CUDA_LAUNCH_KERNEL: u8 = 110;
    pub const CU_LAUNCH_KERNEL: u8 = 111;
    pub const COPY_TENSOR: u8 = 112;
    pub const DATA_GRAPH_DISPATCH: u8 = 113;
    pub const INITIALIZE_GRAPH_SCRATCH_MEMORY: u8 = 114;
    pub const DISPATCH_GRAPH: u8 = 115;
    pub const DISPATCH_GRAPH_INDIRECT: u8 = 116;
    pub const DISPATCH_GRAPH_INDIRECT_COUNT: u8 = 117;
    pub const BEGIN_VIDEO_CODING: u8 = 118;
    pub const CONTROL_VIDEO_CODING: u8 = 119;
    pub const DECODE_VIDEO: u8 = 120;
    pub const ENCODE_VIDEO: u8 = 121;
    pub const END_VIDEO_CODING: u8 = 122;
    pub const BEGIN_GPA_SESSION: u8 = 123;
    pub const END_GPA_SESSION: u8 = 124;
    pub const BEGIN_GPA_SAMPLE: u8 = 125;
    pub const END_GPA_SAMPLE: u8 = 126;
    pub const COPY_GPA_SESSION_RESULTS: u8 = 127;
    pub const BEGIN_CUSTOM_RESOLVE: u8 = 128;
    pub const BEGIN_SHADER_INSTRUMENTATION: u8 = 129;
    pub const END_SHADER_INSTRUMENTATION: u8 = 130;
    pub const TRACE_RAYS_NV: u8 = 131;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SbtRegion {
    pub buffer: ObjectId,
    pub offset: u64,
    pub stride: u64,
    pub size: u64,
}

pub const INDIRECT2_BYTES: u64 = 100;

#[derive(Clone, Copy, Debug, Default)]
pub struct Indirect2Dispatch {
    pub raygen: SbtRegion,
    pub miss: SbtRegion,
    pub hit: SbtRegion,
    pub callable: SbtRegion,
    pub width: u32,
    pub height: u32,
    pub depth: u32,
}

impl Indirect2Dispatch {
    pub fn regions(&self) -> [SbtRegion; 4] {
        [self.raygen, self.miss, self.hit, self.callable]
    }
}

impl Default for SbtRegion {
    fn default() -> Self {
        Self {
            buffer: ObjectId::NONE,
            offset: 0,
            stride: 0,
            size: 0,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct VertexBufferBinding {
    pub buffer: ObjectId,
    pub offset: u64,
    pub size: Option<u64>,
    pub stride: Option<u64>,
    pub address_flags: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BufferSlice {
    pub buffer: ObjectId,
    pub offset: u64,
}

#[derive(Clone, Copy, Debug)]
pub struct TransformFeedbackBuffer {
    pub buffer: ObjectId,
    pub offset: u64,
    pub size: Option<u64>,
    pub address_flags: u32,
}

#[derive(Clone, Copy, Debug)]
pub struct TransformFeedbackCounter {
    pub buffer: ObjectId,
    pub offset: u64,
    pub address_flags: u32,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct BuildRange {
    pub primitive_count: u32,
    pub primitive_offset: u32,
    pub first_vertex: u32,
    pub transform_offset: u32,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct MicromapUsageCount {
    pub format: u32,
    pub count: u32,
    pub subdivision_level: u32,
}

#[derive(Clone, Debug)]
pub struct MicromapGeometry {
    pub micromap: ObjectId,
    pub index_type: u32,
    pub index_buffer: Option<BufferSlice>,
    pub index_stride: u64,
    pub base_triangle: u32,
    pub usage_counts: Vec<MicromapUsageCount>,
    pub khr: bool,
}

#[derive(Clone, Debug)]
pub struct MicromapBuild {
    pub destination: ObjectId,
    pub kind: u32,
    pub flags: u32,
    pub mode: u32,
    pub usage_counts: Vec<MicromapUsageCount>,
    pub data: BufferSlice,
    pub scratch: BufferSlice,
    pub triangle_array: BufferSlice,
    pub triangle_stride: u64,
}

#[derive(Clone, Debug)]
pub enum BuildGeometry {
    Triangles {
        flags: u32,
        vertex: BufferSlice,
        vertex_format: u32,
        vertex_stride: u64,
        max_vertex: u32,
        index: Option<BufferSlice>,
        index_type: u32,
        transform: Option<BufferSlice>,
        micromap: Option<MicromapGeometry>,
    },
    Aabbs {
        flags: u32,
        aabbs: BufferSlice,
        stride: u64,
    },
    Instances {
        flags: u32,
        instances: BufferSlice,
        array_of_pointers: bool,
    },
    Micromap {
        flags: u32,
        usage_counts: Vec<MicromapUsageCount>,
        data: BufferSlice,
        triangle_array: BufferSlice,
        triangle_stride: u64,
    },
    Spheres {
        flags: u32,
        vertex: BufferSlice,
        vertex_format: u32,
        vertex_stride: u64,
        radius: BufferSlice,
        radius_format: u32,
        radius_stride: u64,
        index: Option<BufferSlice>,
        index_type: u32,
        index_stride: u64,
    },
    LinearSweptSpheres {
        flags: u32,
        vertex: BufferSlice,
        vertex_format: u32,
        vertex_stride: u64,
        radius: BufferSlice,
        radius_format: u32,
        radius_stride: u64,
        index: Option<BufferSlice>,
        index_type: u32,
        index_stride: u64,
        indexing_mode: u32,
        end_caps_mode: u32,
    },
    DenseGeometryFormatTriangles {
        flags: u32,
        compressed_data: BufferSlice,
        data_size: u64,
        num_triangles: u32,
        num_vertices: u32,
        max_primitive_index: u32,
        max_geometry_index: u32,
        format: u32,
    },
}

impl BuildGeometry {
    pub const fn is_dense_geometry_format(&self) -> bool {
        matches!(self, Self::DenseGeometryFormatTriangles { .. })
    }
}

#[derive(Clone, Copy, Debug)]
pub struct IndirectBuild {
    pub address: BufferSlice,
    pub stride: u32,
    pub geometry_count: u32,
}

#[derive(Clone, Debug)]
pub enum BuildRanges {
    Direct(Vec<BuildRange>),
    Indirect {
        indirect: IndirectBuild,
        max_primitive_counts: Vec<u32>,
    },
}

impl BuildRanges {
    pub fn counts(&self) -> Vec<u32> {
        match self {
            Self::Direct(ranges) => ranges.iter().map(|range| range.primitive_count).collect(),
            Self::Indirect {
                max_primitive_counts,
                ..
            } => max_primitive_counts.clone(),
        }
    }

    pub fn direct(&self) -> Option<&[BuildRange]> {
        match self {
            Self::Direct(ranges) => Some(ranges),
            Self::Indirect { .. } => None,
        }
    }

    pub fn indirect(&self) -> Option<(IndirectBuild, &[u32])> {
        match self {
            Self::Direct(_) => None,
            Self::Indirect {
                indirect,
                max_primitive_counts,
            } => Some((*indirect, max_primitive_counts.as_slice())),
        }
    }

    pub fn range(&self, index: usize) -> Option<BuildRange> {
        match self {
            Self::Direct(ranges) => ranges.get(index).copied(),
            Self::Indirect { .. } => None,
        }
    }
}

#[derive(Clone, Debug)]
pub struct AccelerationStructureBuild {
    pub destination: ObjectId,
    pub source: Option<ObjectId>,
    pub ty: u32,
    pub flags: u32,
    pub mode: u32,
    pub geometries: Vec<BuildGeometry>,
    pub ranges: BuildRanges,
    pub scratch: BufferSlice,
}

impl AccelerationStructureBuild {
    pub fn max_primitive_counts(&self) -> Vec<u32> {
        self.geometries
            .iter()
            .enumerate()
            .map(|(index, geometry)| match geometry {
                BuildGeometry::DenseGeometryFormatTriangles { num_triangles, .. } => *num_triangles,
                _ => match &self.ranges {
                    BuildRanges::Direct(ranges) => {
                        ranges.get(index).map_or(0, |range| range.primitive_count)
                    }
                    BuildRanges::Indirect {
                        max_primitive_counts,
                        ..
                    } => max_primitive_counts.get(index).copied().unwrap_or(0),
                },
            })
            .collect()
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct MemoryBarrier {
    pub source_stage: u64,
    pub source_access: u64,
    pub source_access_3: u64,
    pub destination_stage: u64,
    pub destination_access: u64,
    pub destination_access_3: u64,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct BufferBarrier {
    pub buffer: Option<ObjectId>,
    pub offset: u64,
    pub size: u64,
    pub source_stage: u64,
    pub source_access: u64,
    pub source_access_3: u64,
    pub destination_stage: u64,
    pub destination_access: u64,
    pub destination_access_3: u64,
    pub source_queue_family: u32,
    pub destination_queue_family: u32,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct ImageBarrier {
    pub image: Option<ObjectId>,
    pub old_layout: u32,
    pub new_layout: u32,
    pub range: SubresourceRange,
    pub source_stage: u64,
    pub source_access: u64,
    pub source_access_3: u64,
    pub destination_stage: u64,
    pub destination_access: u64,
    pub destination_access_3: u64,
    pub source_queue_family: u32,
    pub destination_queue_family: u32,
}

#[derive(Clone, Debug)]
pub struct Attachment {
    pub view: ObjectId,
    pub resolve_view: Option<ObjectId>,
    pub resolve_mode: u32,
    pub resolve_layout: u32,
    pub layout: u32,
    pub flags: u32,
    pub feedback_loop: bool,
    pub load_op: u32,
    pub store_op: u32,
    pub clear: ClearValue,
}

#[derive(Clone, Copy, Debug)]
pub struct RateAttachment {
    pub view: ObjectId,
    pub layout: u32,
}

#[derive(Clone, Copy, Debug)]
pub struct ShadingRateAttachment {
    pub view: ObjectId,
    pub layout: u32,
    pub texel_size: [u32; 2],
}

#[derive(Clone, Debug)]
pub struct PassSampleLocations {
    pub subpass: u32,
    pub samples: u32,
    pub grid: [u32; 2],
    pub locations: Vec<SampleLocation>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TensorBarrier {
    pub tensor: Option<ObjectId>,
    pub source_stage: u64,
    pub source_access: u64,
    pub destination_stage: u64,
    pub destination_access: u64,
    pub source_queue_family: u32,
    pub destination_queue_family: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TensorCopy {
    pub source_offset: Vec<u64>,
    pub destination_offset: Vec<u64>,
    pub extent: Vec<u64>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CudaExtras {
    pub count: usize,
    pub params: Vec<u8>,
}

#[derive(Clone, Debug, Default)]
pub struct EventDependency {
    pub dependency_flags: u32,
    pub source_stage: u64,
    pub destination_stage: u64,
    pub memory_barriers: Vec<MemoryBarrier>,
    pub buffer_barriers: Vec<BufferBarrier>,
    pub image_barriers: Vec<ImageBarrier>,
    pub tensor_barriers: Vec<TensorBarrier>,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct ResolveImageMode {
    pub flags: u32,
    pub resolve: u32,
    pub stencil: u32,
}

#[derive(Clone, Debug)]
pub enum Command {
    BeginRenderPass {
        framebuffer: ObjectId,
        render_pass: ObjectId,
        render_area: Rect,
        subpass_contents: u32,
        clear_values: Vec<ClearValue>,
        attachments: Vec<ObjectId>,
        sample_locations: Vec<PassSampleLocations>,
        device_group: Option<DeviceGroupRenderPass>,
        performance_counters: Option<RenderPassPerformanceCounters>,
    },
    NextSubpass {
        subpass_contents: u32,
        fragment_density_offsets: Vec<Offset2D>,
    },
    EndRenderPass {
        fragment_density_offsets: Vec<Offset2D>,
    },
    BeginRendering {
        flags: u32,
        layer_count: u32,
        area: Rect,
        view_mask: u32,
        colors: Vec<Attachment>,
        depth: Option<Attachment>,
        stencil: Option<Attachment>,
        shading_rate: Option<ShadingRateAttachment>,
        density_map: Option<RateAttachment>,
        tile_shading: Option<RenderPassTileShading>,
        multisampled_render_to_single_sampled: Option<MultisampledRenderToSingleSampled>,
        device_group: Option<DeviceGroupRenderPass>,
        performance_counters: Option<RenderPassPerformanceCounters>,
    },
    EndRendering {
        fragment_density_offsets: Vec<Offset2D>,
    },
    BeginCustomResolve,
    BeginShaderInstrumentation {
        instrumentation: ObjectId,
    },
    EndShaderInstrumentation,
    BindPipeline {
        bind_point: u32,
        pipeline: ObjectId,
    },
    BindPipelineShaderGroup {
        bind_point: u32,
        pipeline: ObjectId,
        group: u32,
    },
    BindDescriptorSets {
        bind_point: u32,
        layout: ObjectId,
        first_set: u32,
        sets: Vec<ObjectId>,
        dynamic_offsets: Vec<u32>,
    },
    BindVertexBuffers {
        first_binding: u32,
        buffers: Vec<VertexBufferBinding>,
    },
    BindIndexBuffer {
        buffer: ObjectId,
        offset: u64,
        index_type: u32,
        size: Option<u64>,
        address_flags: u32,
    },
    PushConstants {
        layout: ObjectId,
        stages: u32,
        offset: u32,
        bank: u32,
        data: Vec<u8>,
    },
    SetViewport {
        first: u32,
        viewports: Vec<Viewport>,
        counted: bool,
    },
    SetScissor {
        first: u32,
        scissors: Vec<Rect>,
        counted: bool,
    },
    Draw {
        vertex_count: u32,
        instance_count: u32,
        first_vertex: u32,
        first_instance: u32,
    },
    DrawIndexed {
        index_count: u32,
        instance_count: u32,
        first_index: u32,
        vertex_offset: i32,
        first_instance: u32,
    },
    DrawIndirect {
        buffer: ObjectId,
        offset: u64,
        draw_count: u32,
        stride: u64,
        indexed: bool,
        address_flags: u32,
    },
    DrawIndirectCount {
        buffer: ObjectId,
        offset: u64,
        count_buffer: ObjectId,
        count_offset: u64,
        max_draw_count: u32,
        stride: u64,
        indexed: bool,
        address_flags: u32,
        count_address_flags: u32,
    },
    DrawIndirectByteCount {
        instance_count: u32,
        first_instance: u32,
        counter: ObjectId,
        counter_offset: u64,
        counter_value_offset: u32,
        vertex_stride: u32,
        address_flags: u32,
    },
    BindTransformFeedbackBuffers {
        first_binding: u32,
        buffers: Vec<TransformFeedbackBuffer>,
    },
    BeginTransformFeedback {
        first_counter: u32,
        counters: Vec<TransformFeedbackCounter>,
    },
    EndTransformFeedback {
        first_counter: u32,
        counters: Vec<TransformFeedbackCounter>,
    },
    Dispatch {
        x: u32,
        y: u32,
        z: u32,
    },
    DispatchIndirect {
        buffer: ObjectId,
        offset: u64,
        address_flags: u32,
    },
    CopyBuffer {
        source: ObjectId,
        destination: ObjectId,
        regions: Vec<BufferCopy>,
    },
    CopyBufferImage {
        buffer: ObjectId,
        image: ObjectId,
        layout: u32,
        to_image: bool,
        regions: Vec<BufferImageCopy>,
    },
    CopyImage {
        source: ObjectId,
        destination: ObjectId,
        source_layout: u32,
        destination_layout: u32,
        regions: Vec<ImageCopy>,
    },
    BlitImage {
        source: ObjectId,
        destination: ObjectId,
        source_layout: u32,
        destination_layout: u32,
        filter: u32,
        regions: Vec<ImageBlit>,
    },
    ResolveImage {
        source: ObjectId,
        destination: ObjectId,
        source_layout: u32,
        destination_layout: u32,
        resolve2: bool,
        mode: Option<ResolveImageMode>,
        regions: Vec<ImageResolve>,
    },
    ClearColorImage {
        image: ObjectId,
        layout: u32,
        value: ClearValue,
        ranges: Vec<SubresourceRange>,
    },
    ClearDepthStencilImage {
        image: ObjectId,
        layout: u32,
        depth: f32,
        stencil: u32,
        ranges: Vec<SubresourceRange>,
    },
    FillBuffer {
        buffer: ObjectId,
        offset: u64,
        size: u64,
        data: u32,
    },
    UpdateBuffer {
        buffer: ObjectId,
        offset: u64,
        data: Vec<u8>,
    },
    Barrier {
        dependency_flags: u32,
        memory_barriers: Vec<MemoryBarrier>,
        buffer_barriers: Vec<BufferBarrier>,
        image_barriers: Vec<ImageBarrier>,
        tensor_barriers: Vec<TensorBarrier>,
        sync2: bool,
    },
    MarkerBegin {
        name: String,
        color: [f32; 4],
    },
    MarkerEnd,
    InsertLabel {
        name: String,
    },
    ExecuteCommands {
        command_buffers: Vec<Recording>,
    },
    SetDynamic(DynamicState),
    ClearAttachments {
        attachments: Vec<ClearAttachment>,
        rects: Vec<ClearRect>,
    },
    DrawMeshTasks {
        group_count_x: u32,
        group_count_y: u32,
        group_count_z: u32,
    },
    DrawMeshTasksNv {
        task_count: u32,
        first_task: u32,
    },
    DrawMeshTasksIndirect {
        buffer: ObjectId,
        offset: u64,
        draw_count: u32,
        stride: u64,
        address_flags: u32,
    },
    DrawMeshTasksIndirectCount {
        buffer: ObjectId,
        offset: u64,
        count_buffer: ObjectId,
        count_offset: u64,
        max_draw_count: u32,
        stride: u64,
        address_flags: u32,
        count_address_flags: u32,
    },
    DispatchBase {
        base_x: u32,
        base_y: u32,
        base_z: u32,
        group_count_x: u32,
        group_count_y: u32,
        group_count_z: u32,
    },
    TraceRays {
        raygen: SbtRegion,
        miss: SbtRegion,
        hit: SbtRegion,
        callable: SbtRegion,
        width: u32,
        height: u32,
        depth: u32,
    },
    TraceRaysNv {
        raygen: SbtRegion,
        miss: SbtRegion,
        hit: SbtRegion,
        callable: SbtRegion,
        width: u32,
        height: u32,
        depth: u32,
    },
    TraceRaysIndirect {
        raygen: SbtRegion,
        miss: SbtRegion,
        hit: SbtRegion,
        callable: SbtRegion,
        dispatch: BufferSlice,
    },
    TraceRaysIndirect2 {
        dispatch: BufferSlice,
    },
    BuildAccelerationStructures {
        builds: Vec<AccelerationStructureBuild>,
    },
    CopyAccelerationStructure {
        source: ObjectId,
        destination: ObjectId,
        mode: u32,
    },
    BuildMicromaps {
        builds: Vec<MicromapBuild>,
    },
    CopyMicromap {
        source: ObjectId,
        destination: ObjectId,
        mode: u32,
    },
    CopyMicromapToMemory {
        source: ObjectId,
        destination: BufferSlice,
        mode: u32,
    },
    CopyMemoryToMicromap {
        source: BufferSlice,
        destination: ObjectId,
        mode: u32,
    },
    WriteMicromapsProperties {
        micromaps: Vec<ObjectId>,
        query_type: u32,
        pool: ObjectId,
        first: u32,
    },
    PushDescriptorSet {
        bind_point: u32,
        layout: ObjectId,
        set: u32,
        bindings: Vec<crate::vulkan::object::DescriptorBindingContent>,
    },
    BindResourceHeap {
        buffer: ObjectId,
        offset: u64,
        size: u64,
        reserved_offset: u64,
        reserved_size: u64,
    },
    BindSamplerHeap {
        buffer: ObjectId,
        offset: u64,
        size: u64,
        reserved_offset: u64,
        reserved_size: u64,
    },
    PushData {
        offset: u32,
        bank: u32,
        data: Vec<u8>,
    },
    ResetQueryPool {
        pool: ObjectId,
        first: u32,
        count: u32,
    },
    BeginQuery {
        pool: ObjectId,
        query: u32,
        flags: u32,
        index: u32,
    },
    EndQuery {
        pool: ObjectId,
        query: u32,
        index: u32,
    },
    WriteTimestamp {
        stage: u64,
        pool: ObjectId,
        query: u32,
        sync2: bool,
    },
    CopyQueryPoolResults {
        pool: ObjectId,
        first: u32,
        count: u32,
        destination: ObjectId,
        offset: u64,
        stride: u64,
        flags: u32,
    },
    SetEvent {
        event: ObjectId,
        dependency: Option<EventDependency>,
        sync2: bool,
    },
    ResetEvent {
        event: ObjectId,
        stage: u64,
        sync2: bool,
    },
    WaitEvents {
        events: Vec<ObjectId>,
        dependencies: Vec<EventDependency>,
        sync2: bool,
    },
    ConditionalRenderingBegin {
        buffer: ObjectId,
        offset: u64,
        flags: u32,
        address_flags: u32,
    },
    ConditionalRenderingEnd,
    DrawMulti {
        draws: Vec<MultiDraw>,
        instances: u32,
        first_instance: u32,
    },
    DrawMultiIndexed {
        draws: Vec<MultiDrawIndexed>,
        instances: u32,
        first_instance: u32,
        vertex_offset: Option<i32>,
    },
    WriteBufferMarker {
        stage: u32,
        buffer: ObjectId,
        offset: u64,
        marker: u32,
    },
    WriteBufferMarker2 {
        stage: u64,
        buffer: ObjectId,
        offset: u64,
        marker: u32,
    },
    BindDescriptorBuffers {
        buffers: Vec<DescriptorBufferBinding>,
    },
    SetDescriptorBufferOffsets {
        bind_point: u32,
        layout: ObjectId,
        sets: Vec<DescriptorBufferSet>,
    },
    BindDescriptorBufferEmbeddedSamplers {
        bind_point: u32,
        layout: ObjectId,
        set: u32,
    },
    SetDeviceMask {
        mask: u32,
    },
    BindShaders {
        stages: Vec<u32>,
        shaders: Vec<ObjectId>,
    },
    SetRayTracingPipelineStackSize {
        size: u32,
    },
    UpdatePipelineIndirectBuffer {
        pipeline: ObjectId,
    },
    WriteAccelerationStructuresProperties {
        structures: Vec<ObjectId>,
        query_type: u32,
        pool: ObjectId,
        first: u32,
    },
    CopyMemory {
        regions: Vec<MemoryCopy>,
    },
    CopyMemoryImage {
        image: ObjectId,
        to_image: bool,
        regions: Vec<MemoryImageCopy>,
    },
    FillMemory {
        destination: BufferSlice,
        size: u64,
        data: u32,
        flags: u32,
    },
    UpdateMemory {
        destination: BufferSlice,
        data: Vec<u8>,
        flags: u32,
    },
    CopyQueryPoolResultsMemory {
        pool: ObjectId,
        first: u32,
        count: u32,
        destination: BufferSlice,
        stride: u64,
        flags: u32,
        address_flags: u32,
    },
    WriteMemoryMarker {
        stage: u64,
        destination: BufferSlice,
        marker: u32,
        flags: u32,
    },
    BindShadingRateImage {
        view: ObjectId,
        layout: u32,
    },
    CopyAccelerationStructureToMemory {
        source: ObjectId,
        destination: BufferSlice,
        mode: u32,
    },
    CopyMemoryToAccelerationStructure {
        source: BufferSlice,
        destination: ObjectId,
        mode: u32,
    },
    ExecuteGeneratedCommands {
        info: GeneratedCommandsInfo,
    },
    ConvertCooperativeVectorMatrix {
        conversions: Vec<CooperativeVectorConversion>,
    },
    OpticalFlowExecute {
        session: ObjectId,
        flags: u32,
        regions: Vec<Rect>,
    },
    CopyMemoryIndirect {
        commands: BufferSlice,
        copy_count: u32,
        stride: u64,
        source_flags: u32,
        destination_flags: u32,
        range_size: Option<u64>,
    },
    CopyMemoryToImageIndirect {
        commands: BufferSlice,
        copy_count: u32,
        stride: u64,
        source_flags: u32,
        range_size: Option<u64>,
        image: ObjectId,
        image_layout: u32,
        subresources: Vec<SubresourceLayers>,
    },
    DecompressMemory {
        regions: Vec<MemoryDecompressionRegion>,
    },
    DecompressMemoryIndirect {
        commands: BufferSlice,
        count: BufferSlice,
        stride: u32,
        method: Option<u64>,
        max_count: Option<u32>,
    },
    SetPerformanceMarkerIntel {
        marker: u64,
    },
    SetPerformanceOverrideIntel {
        ty: u32,
        enable: bool,
        parameter: u64,
    },
    SetPerformanceStreamMarkerIntel {
        marker: u32,
    },
    SetCheckpoint {
        marker: u64,
    },
    BindInvocationMask {
        view: ObjectId,
        layout: u32,
    },
    DrawCluster {
        group_count: [u32; 3],
    },
    DrawClusterIndirect {
        buffer: ObjectId,
        offset: u64,
    },
    SubpassShading,
    BeginPerTileExecution,
    EndPerTileExecution,
    DispatchTile,
    BindTileMemory {
        memory: Option<ObjectId>,
    },
    BuildClusterAccelerationStructure {
        build: ClusterBuild,
    },
    BuildPartitionedAccelerationStructures {
        build: PartitionedBuild,
    },
    CudaLaunchKernel {
        function: ObjectId,
        grid: [u32; 3],
        block: [u32; 3],
        shared_mem_bytes: u32,
        params: Vec<Vec<u8>>,
        extras: Option<CudaExtras>,
        resources: Vec<ObjectId>,
    },
    CuLaunchKernel {
        function: ObjectId,
        grid: [u32; 3],
        block: [u32; 3],
        shared_mem_bytes: u32,
        params: Vec<Vec<u8>>,
        extras: Option<CudaExtras>,
        resources: Vec<ObjectId>,
    },
    CopyTensor {
        source: ObjectId,
        destination: ObjectId,
        regions: Vec<TensorCopy>,
    },
    DataGraphDispatch {
        session: ObjectId,
        flags: u64,
        optical_flow: Option<crate::vulkan::DataGraphOpticalFlowDispatch>,
    },
    InitializeGraphScratchMemory {
        pipeline: ObjectId,
        scratch: BufferSlice,
        scratch_size: u64,
    },
    DispatchGraph {
        scratch: BufferSlice,
        scratch_size: u64,
        infos: Vec<crate::vulkan::GraphDispatchInfo>,
    },
    DispatchGraphIndirect {
        scratch: BufferSlice,
        scratch_size: u64,
        count: u32,
        infos: BufferSlice,
        stride: u64,
    },
    DispatchGraphIndirectCount {
        scratch: BufferSlice,
        scratch_size: u64,
        count_info: BufferSlice,
    },
    BeginVideoCoding {
        info: VideoBeginCoding,
    },
    ControlVideoCoding {
        info: VideoCodingControl,
    },
    DecodeVideo {
        info: VideoDecode,
    },
    EncodeVideo {
        info: VideoEncode,
    },
    EndVideoCoding {
        flags: u32,
    },
    BeginGpaSession {
        session: ObjectId,
    },
    EndGpaSession {
        session: ObjectId,
    },
    BeginGpaSample {
        session: ObjectId,
        info: GpaSampleBeginInfo,
        sample_id: u32,
    },
    EndGpaSample {
        session: ObjectId,
        sample_id: u32,
    },
    CopyGpaSessionResults {
        session: ObjectId,
    },
}

#[derive(Clone, Copy, Debug)]
pub struct MemoryDecompressionRegion {
    pub source: BufferSlice,
    pub destination: BufferSlice,
    pub compressed_size: u64,
    pub decompressed_size: u64,
    pub method: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CooperativeVectorConversion {
    pub source: BufferSlice,
    pub source_size: u64,
    pub destination: BufferSlice,
    pub destination_size: u64,
    pub source_component_type: u32,
    pub destination_component_type: u32,
    pub num_rows: u32,
    pub num_columns: u32,
    pub source_layout: u32,
    pub source_stride: u64,
    pub destination_layout: u32,
    pub destination_stride: u64,
}

#[derive(Clone, Copy, Debug)]
pub struct MemoryCopy {
    pub source: BufferSlice,
    pub source_size: u64,
    pub source_flags: u32,
    pub destination: BufferSlice,
    pub destination_size: u64,
    pub destination_flags: u32,
}

#[derive(Clone, Copy, Debug)]
pub struct MemoryImageCopy {
    pub buffer: BufferSlice,
    pub size: u64,
    pub flags: u32,
    pub buffer_row_length: u32,
    pub buffer_image_height: u32,
    pub image_subresource: SubresourceLayers,
    pub image_layout: u32,
    pub image_offset: [i32; 3],
    pub image_extent: [u32; 3],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct ShaderBinding {
    pub stage: u32,
    pub shader: ObjectId,
}

#[derive(Clone, Copy, Debug)]
pub struct DescriptorBufferBinding {
    pub buffer: ObjectId,
    pub offset: u64,
    pub usage: u32,
}

#[derive(Clone, Copy, Debug)]
pub struct DescriptorBufferSet {
    pub set: u32,
    pub buffer: ObjectId,
    pub offset: u64,
    pub layout: ObjectId,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct MultiDraw {
    pub first: u32,
    pub count: u32,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct MultiDrawIndexed {
    pub first_index: u32,
    pub index_count: u32,
    pub vertex_offset: i32,
}

pub fn put_object(writer: &mut Writer, id: ObjectId) {
    writer.u32(id.raw());
}

std::thread_local! {
    static OBJECT_COLLECTOR: std::cell::RefCell<Option<Vec<ObjectId>>> =
        const { std::cell::RefCell::new(None) };
}

pub fn collect_object_references<T>(work: impl FnOnce() -> T) -> (T, Vec<ObjectId>) {
    OBJECT_COLLECTOR.with(|slot| *slot.borrow_mut() = Some(Vec::new()));
    let result = work();
    let collected = OBJECT_COLLECTOR
        .with(|slot| slot.borrow_mut().take())
        .unwrap_or_default();
    (result, collected)
}

pub(crate) fn note_object(id: ObjectId) {
    OBJECT_COLLECTOR.with(|slot| {
        if let Some(collected) = slot.borrow_mut().as_mut() {
            collected.push(id);
        }
    });
}

pub(crate) fn read_object(reader: &mut Reader<'_>) -> Result<ObjectId> {
    let id = ObjectId::from_raw(reader.u32()?);
    note_object(id);
    Ok(id)
}

fn get_object(reader: &mut Reader<'_>) -> Result<ObjectId> {
    read_object(reader)
}

pub fn put_optional_object(writer: &mut Writer, id: Option<ObjectId>) {
    match id {
        Some(id) => {
            writer.bool(true);
            put_object(writer, id);
        }
        None => writer.bool(false),
    }
}

fn get_optional_object(reader: &mut Reader<'_>) -> Result<Option<ObjectId>> {
    if reader.bool()? {
        Ok(Some(get_object(reader)?))
    } else {
        Ok(None)
    }
}

pub fn put_rect(writer: &mut Writer, rect: &Rect) {
    put_ints(writer, &rect.offset);
    put_uints(writer, &rect.extent);
}

pub(crate) fn get_rect(reader: &mut Reader<'_>) -> Result<Rect> {
    Ok(Rect {
        offset: get_ints(reader)?,
        extent: get_uints(reader)?,
    })
}

pub fn put_device_group_render_pass(
    writer: &mut Writer,
    device_group: &Option<DeviceGroupRenderPass>,
) -> Result<()> {
    match device_group {
        Some(group) => {
            writer.bool(true);
            writer.u32(group.device_mask);
            put_vec(writer, &group.render_areas, |writer, area| {
                put_rect(writer, area);
                Ok(())
            })?;
        }
        None => writer.bool(false),
    }
    Ok(())
}

fn get_device_group_render_pass(reader: &mut Reader<'_>) -> Result<Option<DeviceGroupRenderPass>> {
    if !reader.bool()? {
        return Ok(None);
    }
    Ok(Some(DeviceGroupRenderPass {
        device_mask: reader.u32()?,
        render_areas: get_vec(reader, get_rect)?,
    }))
}

pub fn put_performance_counters(
    writer: &mut Writer,
    counters: &Option<RenderPassPerformanceCounters>,
) -> Result<()> {
    match counters {
        Some(counters) => {
            writer.bool(true);
            writer.bool(counters.serialize_regions);
            put_vec(writer, &counters.counter_addresses, |writer, slice| {
                put_optional_slice(writer, slice);
                Ok(())
            })?;
            put_vec(writer, &counters.counter_indices, |writer, index| {
                writer.u32(*index);
                Ok(())
            })?;
        }
        None => writer.bool(false),
    }
    Ok(())
}

fn get_performance_counters(
    reader: &mut Reader<'_>,
) -> Result<Option<RenderPassPerformanceCounters>> {
    if !reader.bool()? {
        return Ok(None);
    }
    Ok(Some(RenderPassPerformanceCounters {
        serialize_regions: reader.bool()?,
        counter_addresses: get_vec(reader, get_optional_slice)?,
        counter_indices: get_vec(reader, |reader| Ok(reader.u32()?))?,
    }))
}

pub fn put_fragment_density_offsets(writer: &mut Writer, offsets: &[Offset2D]) -> Result<()> {
    writer.count(offsets.len())?;
    for offset in offsets {
        writer.i32(offset.x);
        writer.i32(offset.y);
    }
    Ok(())
}

fn get_fragment_density_offsets(reader: &mut Reader<'_>) -> Result<Vec<Offset2D>> {
    let count = reader.count()?;
    let mut offsets = Vec::with_capacity(count.min(64));
    for _ in 0..count {
        offsets.push(Offset2D {
            x: reader.i32()?,
            y: reader.i32()?,
        });
    }
    Ok(offsets)
}

pub fn put_viewport(writer: &mut Writer, viewport: &Viewport) {
    for value in [
        viewport.x,
        viewport.y,
        viewport.width,
        viewport.height,
        viewport.min_depth,
        viewport.max_depth,
    ] {
        writer.f32(value);
    }
}

fn get_viewport(reader: &mut Reader<'_>) -> Result<Viewport> {
    Ok(Viewport {
        x: reader.f32()?,
        y: reader.f32()?,
        width: reader.f32()?,
        height: reader.f32()?,
        min_depth: reader.f32()?,
        max_depth: reader.f32()?,
    })
}

pub fn put_range(writer: &mut Writer, range: &SubresourceRange) {
    writer.u32(range.aspect);
    writer.u32(range.base_mip_level);
    writer.u32(range.level_count);
    writer.u32(range.base_array_layer);
    writer.u32(range.layer_count);
}

fn get_range(reader: &mut Reader<'_>) -> Result<SubresourceRange> {
    Ok(SubresourceRange {
        aspect: reader.u32()?,
        base_mip_level: reader.u32()?,
        level_count: reader.u32()?,
        base_array_layer: reader.u32()?,
        layer_count: reader.u32()?,
    })
}

pub fn put_layers(writer: &mut Writer, layers: &SubresourceLayers) {
    writer.u32(layers.aspect);
    writer.u32(layers.mip_level);
    writer.u32(layers.base_array_layer);
    writer.u32(layers.layer_count);
}

fn get_layers(reader: &mut Reader<'_>) -> Result<SubresourceLayers> {
    Ok(SubresourceLayers {
        aspect: reader.u32()?,
        mip_level: reader.u32()?,
        base_array_layer: reader.u32()?,
        layer_count: reader.u32()?,
    })
}

pub fn put_attachment(writer: &mut Writer, attachment: &Attachment) {
    put_object(writer, attachment.view);
    put_optional_object(writer, attachment.resolve_view);
    writer.u32(attachment.resolve_mode);
    writer.u32(attachment.resolve_layout);
    writer.u32(attachment.layout);
    writer.u32(attachment.flags);
    writer.bool(attachment.feedback_loop);
    writer.u32(attachment.load_op);
    writer.u32(attachment.store_op);
    put_clear(writer, attachment.clear);
}

fn get_attachment(reader: &mut Reader<'_>) -> Result<Attachment> {
    Ok(Attachment {
        view: get_object(reader)?,
        resolve_view: get_optional_object(reader)?,
        resolve_mode: reader.u32()?,
        resolve_layout: reader.u32()?,
        layout: reader.u32()?,
        flags: reader.u32()?,
        feedback_loop: reader.bool()?,
        load_op: reader.u32()?,
        store_op: reader.u32()?,
        clear: get_clear(reader)?,
    })
}

pub fn put_optional_attachment(writer: &mut Writer, attachment: &Option<Attachment>) {
    match attachment {
        Some(attachment) => {
            writer.bool(true);
            put_attachment(writer, attachment);
        }
        None => writer.bool(false),
    }
}

fn get_optional_attachment(reader: &mut Reader<'_>) -> Result<Option<Attachment>> {
    if reader.bool()? {
        Ok(Some(get_attachment(reader)?))
    } else {
        Ok(None)
    }
}

pub fn put_optional_rate(writer: &mut Writer, attachment: &Option<RateAttachment>) {
    match attachment {
        Some(attachment) => {
            writer.bool(true);
            put_object(writer, attachment.view);
            writer.u32(attachment.layout);
        }
        None => writer.bool(false),
    }
}

fn get_optional_rate(reader: &mut Reader<'_>) -> Result<Option<RateAttachment>> {
    if reader.bool()? {
        Ok(Some(RateAttachment {
            view: get_object(reader)?,
            layout: reader.u32()?,
        }))
    } else {
        Ok(None)
    }
}

pub fn put_optional_shading_rate(writer: &mut Writer, attachment: &Option<ShadingRateAttachment>) {
    match attachment {
        Some(attachment) => {
            writer.bool(true);
            put_object(writer, attachment.view);
            writer.u32(attachment.layout);
            writer.u32(attachment.texel_size[0]);
            writer.u32(attachment.texel_size[1]);
        }
        None => writer.bool(false),
    }
}

fn get_optional_shading_rate(reader: &mut Reader<'_>) -> Result<Option<ShadingRateAttachment>> {
    if reader.bool()? {
        Ok(Some(ShadingRateAttachment {
            view: get_object(reader)?,
            layout: reader.u32()?,
            texel_size: [reader.u32()?, reader.u32()?],
        }))
    } else {
        Ok(None)
    }
}

pub fn put_optional_tile_shading(writer: &mut Writer, tile: &Option<RenderPassTileShading>) {
    match tile {
        Some(tile) => {
            writer.bool(true);
            writer.u32(tile.flags);
            writer.u32(tile.apron[0]);
            writer.u32(tile.apron[1]);
        }
        None => writer.bool(false),
    }
}

fn get_optional_tile_shading(reader: &mut Reader<'_>) -> Result<Option<RenderPassTileShading>> {
    if reader.bool()? {
        Ok(Some(RenderPassTileShading {
            flags: reader.u32()?,
            apron: [reader.u32()?, reader.u32()?],
        }))
    } else {
        Ok(None)
    }
}

pub fn put_pass_locations(writer: &mut Writer, locations: &PassSampleLocations) -> Result<()> {
    writer.u32(locations.subpass);
    writer.u32(locations.samples);
    writer.u32(locations.grid[0]);
    writer.u32(locations.grid[1]);
    writer.count(locations.locations.len())?;
    for location in &locations.locations {
        writer.f32(location.x);
        writer.f32(location.y);
    }
    Ok(())
}

fn get_pass_locations(reader: &mut Reader<'_>) -> Result<PassSampleLocations> {
    let subpass = reader.u32()?;
    let samples = reader.u32()?;
    let grid = [reader.u32()?, reader.u32()?];
    let count = reader.count()?;
    let mut locations = Vec::with_capacity(count.min(64));
    for _ in 0..count {
        locations.push(SampleLocation {
            x: reader.f32()?,
            y: reader.f32()?,
        });
    }
    Ok(PassSampleLocations {
        subpass,
        samples,
        grid,
        locations,
    })
}

pub fn put_memory_barrier(writer: &mut Writer, barrier: &MemoryBarrier) {
    writer.u64(barrier.source_stage);
    writer.u64(barrier.source_access);
    writer.u64(barrier.source_access_3);
    writer.u64(barrier.destination_stage);
    writer.u64(barrier.destination_access);
    writer.u64(barrier.destination_access_3);
}

fn get_memory_barrier(reader: &mut Reader<'_>) -> Result<MemoryBarrier> {
    Ok(MemoryBarrier {
        source_stage: reader.u64()?,
        source_access: reader.u64()?,
        source_access_3: reader.u64()?,
        destination_stage: reader.u64()?,
        destination_access: reader.u64()?,
        destination_access_3: reader.u64()?,
    })
}

pub fn put_buffer_barrier(writer: &mut Writer, barrier: &BufferBarrier) {
    put_optional_object(writer, barrier.buffer);
    writer.u64(barrier.offset);
    writer.u64(barrier.size);
    writer.u64(barrier.source_stage);
    writer.u64(barrier.source_access);
    writer.u64(barrier.source_access_3);
    writer.u64(barrier.destination_stage);
    writer.u64(barrier.destination_access);
    writer.u64(barrier.destination_access_3);
    writer.u32(barrier.source_queue_family);
    writer.u32(barrier.destination_queue_family);
}

fn get_buffer_barrier(reader: &mut Reader<'_>) -> Result<BufferBarrier> {
    Ok(BufferBarrier {
        buffer: get_optional_object(reader)?,
        offset: reader.u64()?,
        size: reader.u64()?,
        source_stage: reader.u64()?,
        source_access: reader.u64()?,
        source_access_3: reader.u64()?,
        destination_stage: reader.u64()?,
        destination_access: reader.u64()?,
        destination_access_3: reader.u64()?,
        source_queue_family: reader.u32()?,
        destination_queue_family: reader.u32()?,
    })
}

pub fn put_image_barrier(writer: &mut Writer, barrier: &ImageBarrier) {
    put_optional_object(writer, barrier.image);
    writer.u32(barrier.old_layout);
    writer.u32(barrier.new_layout);
    put_range(writer, &barrier.range);
    writer.u64(barrier.source_stage);
    writer.u64(barrier.source_access);
    writer.u64(barrier.source_access_3);
    writer.u64(barrier.destination_stage);
    writer.u64(barrier.destination_access);
    writer.u64(barrier.destination_access_3);
    writer.u32(barrier.source_queue_family);
    writer.u32(barrier.destination_queue_family);
}

fn get_image_barrier(reader: &mut Reader<'_>) -> Result<ImageBarrier> {
    Ok(ImageBarrier {
        image: get_optional_object(reader)?,
        old_layout: reader.u32()?,
        new_layout: reader.u32()?,
        range: get_range(reader)?,
        source_stage: reader.u64()?,
        source_access: reader.u64()?,
        source_access_3: reader.u64()?,
        destination_stage: reader.u64()?,
        destination_access: reader.u64()?,
        destination_access_3: reader.u64()?,
        source_queue_family: reader.u32()?,
        destination_queue_family: reader.u32()?,
    })
}

pub fn put_buffer_copy(writer: &mut Writer, region: &BufferCopy) {
    writer.u64(region.source_offset);
    writer.u64(region.destination_offset);
    writer.u64(region.size);
}

fn get_buffer_copy(reader: &mut Reader<'_>) -> Result<BufferCopy> {
    Ok(BufferCopy {
        source_offset: reader.u64()?,
        destination_offset: reader.u64()?,
        size: reader.u64()?,
    })
}

pub fn put_buffer_image_copy(writer: &mut Writer, region: &BufferImageCopy) {
    writer.u64(region.buffer_offset);
    writer.u32(region.buffer_row_length);
    writer.u32(region.buffer_image_height);
    put_layers(writer, &region.image_subresource);
    put_ints(writer, &region.image_offset);
    put_uints(writer, &region.image_extent);
}

fn get_buffer_image_copy(reader: &mut Reader<'_>) -> Result<BufferImageCopy> {
    Ok(BufferImageCopy {
        buffer_offset: reader.u64()?,
        buffer_row_length: reader.u32()?,
        buffer_image_height: reader.u32()?,
        image_subresource: get_layers(reader)?,
        image_offset: get_ints(reader)?,
        image_extent: get_uints(reader)?,
    })
}

pub fn put_image_copy(writer: &mut Writer, region: &ImageCopy) {
    put_layers(writer, &region.source_subresource);
    put_ints(writer, &region.source_offset);
    put_layers(writer, &region.destination_subresource);
    put_ints(writer, &region.destination_offset);
    put_uints(writer, &region.extent);
}

fn get_image_copy(reader: &mut Reader<'_>) -> Result<ImageCopy> {
    Ok(ImageCopy {
        source_subresource: get_layers(reader)?,
        source_offset: get_ints(reader)?,
        destination_subresource: get_layers(reader)?,
        destination_offset: get_ints(reader)?,
        extent: get_uints(reader)?,
    })
}

pub fn put_image_blit(writer: &mut Writer, region: &ImageBlit) {
    put_layers(writer, &region.source_subresource);
    put_ints(writer, &region.source_offsets[0]);
    put_ints(writer, &region.source_offsets[1]);
    put_layers(writer, &region.destination_subresource);
    put_ints(writer, &region.destination_offsets[0]);
    put_ints(writer, &region.destination_offsets[1]);
}

fn get_image_blit(reader: &mut Reader<'_>) -> Result<ImageBlit> {
    Ok(ImageBlit {
        source_subresource: get_layers(reader)?,
        source_offsets: [get_ints(reader)?, get_ints(reader)?],
        destination_subresource: get_layers(reader)?,
        destination_offsets: [get_ints(reader)?, get_ints(reader)?],
    })
}

pub fn put_image_resolve(writer: &mut Writer, region: &ImageResolve) {
    put_layers(writer, &region.source_subresource);
    put_ints(writer, &region.source_offset);
    put_layers(writer, &region.destination_subresource);
    put_ints(writer, &region.destination_offset);
    put_uints(writer, &region.extent);
}

fn get_image_resolve(reader: &mut Reader<'_>) -> Result<ImageResolve> {
    Ok(ImageResolve {
        source_subresource: get_layers(reader)?,
        source_offset: get_ints(reader)?,
        destination_subresource: get_layers(reader)?,
        destination_offset: get_ints(reader)?,
        extent: get_uints(reader)?,
    })
}

pub fn put_memory_copy(writer: &mut Writer, region: &MemoryCopy) {
    put_buffer_slice(writer, &region.source);
    writer.u64(region.source_size);
    writer.u32(region.source_flags);
    put_buffer_slice(writer, &region.destination);
    writer.u64(region.destination_size);
    writer.u32(region.destination_flags);
}

fn get_memory_copy(reader: &mut Reader<'_>) -> Result<MemoryCopy> {
    Ok(MemoryCopy {
        source: get_buffer_slice(reader)?,
        source_size: reader.u64()?,
        source_flags: reader.u32()?,
        destination: get_buffer_slice(reader)?,
        destination_size: reader.u64()?,
        destination_flags: reader.u32()?,
    })
}

pub fn put_memory_image_copy(writer: &mut Writer, region: &MemoryImageCopy) {
    put_buffer_slice(writer, &region.buffer);
    writer.u64(region.size);
    writer.u32(region.flags);
    writer.u32(region.buffer_row_length);
    writer.u32(region.buffer_image_height);
    put_layers(writer, &region.image_subresource);
    writer.u32(region.image_layout);
    put_ints(writer, &region.image_offset);
    put_uints(writer, &region.image_extent);
}

fn get_memory_image_copy(reader: &mut Reader<'_>) -> Result<MemoryImageCopy> {
    Ok(MemoryImageCopy {
        buffer: get_buffer_slice(reader)?,
        size: reader.u64()?,
        flags: reader.u32()?,
        buffer_row_length: reader.u32()?,
        buffer_image_height: reader.u32()?,
        image_subresource: get_layers(reader)?,
        image_layout: reader.u32()?,
        image_offset: get_ints(reader)?,
        image_extent: get_uints(reader)?,
    })
}

pub fn put_memory_decompression_region(writer: &mut Writer, region: &MemoryDecompressionRegion) {
    put_buffer_slice(writer, &region.source);
    put_buffer_slice(writer, &region.destination);
    writer.u64(region.compressed_size);
    writer.u64(region.decompressed_size);
    writer.u64(region.method);
}

fn get_memory_decompression_region(reader: &mut Reader<'_>) -> Result<MemoryDecompressionRegion> {
    Ok(MemoryDecompressionRegion {
        source: get_buffer_slice(reader)?,
        destination: get_buffer_slice(reader)?,
        compressed_size: reader.u64()?,
        decompressed_size: reader.u64()?,
        method: reader.u64()?,
    })
}

pub fn put_optional_u64(writer: &mut Writer, value: Option<u64>) {
    put_option_u64(writer, value);
}

fn get_optional_u64(reader: &mut Reader<'_>) -> Result<Option<u64>> {
    get_option_u64(reader)
}

pub fn put_optional_u32(writer: &mut Writer, value: Option<u32>) {
    match value {
        Some(value) => {
            writer.bool(true);
            writer.u32(value);
        }
        None => writer.bool(false),
    }
}

fn get_optional_u32(reader: &mut Reader<'_>) -> Result<Option<u32>> {
    if reader.bool()? {
        Ok(Some(reader.u32()?))
    } else {
        Ok(None)
    }
}

pub fn put_sbt_region(writer: &mut Writer, region: &SbtRegion) {
    put_object(writer, region.buffer);
    writer.u64(region.offset);
    writer.u64(region.stride);
    writer.u64(region.size);
}

pub(crate) fn get_sbt_region(reader: &mut Reader<'_>) -> Result<SbtRegion> {
    Ok(SbtRegion {
        buffer: get_object(reader)?,
        offset: reader.u64()?,
        stride: reader.u64()?,
        size: reader.u64()?,
    })
}

pub fn put_indirect2(writer: &mut Writer, dispatch: &Indirect2Dispatch) {
    put_sbt_region(writer, &dispatch.raygen);
    put_sbt_region(writer, &dispatch.miss);
    put_sbt_region(writer, &dispatch.hit);
    put_sbt_region(writer, &dispatch.callable);
    writer.u32(dispatch.width);
    writer.u32(dispatch.height);
    writer.u32(dispatch.depth);
}

pub fn get_indirect2(reader: &mut Reader<'_>) -> Result<Indirect2Dispatch> {
    Ok(Indirect2Dispatch {
        raygen: get_sbt_region(reader)?,
        miss: get_sbt_region(reader)?,
        hit: get_sbt_region(reader)?,
        callable: get_sbt_region(reader)?,
        width: reader.u32()?,
        height: reader.u32()?,
        depth: reader.u32()?,
    })
}

pub fn put_vertex_binding(writer: &mut Writer, binding: &VertexBufferBinding) {
    put_object(writer, binding.buffer);
    writer.u64(binding.offset);
    put_option_u64(writer, binding.size);
    put_option_u64(writer, binding.stride);
    writer.u32(binding.address_flags);
}

fn get_vertex_binding(reader: &mut Reader<'_>) -> Result<VertexBufferBinding> {
    Ok(VertexBufferBinding {
        buffer: get_object(reader)?,
        offset: reader.u64()?,
        size: get_option_u64(reader)?,
        stride: get_option_u64(reader)?,
        address_flags: reader.u32()?,
    })
}

fn get_transform_feedback_counters(
    reader: &mut Reader<'_>,
) -> Result<Vec<TransformFeedbackCounter>> {
    get_vec(reader, |reader| {
        Ok(TransformFeedbackCounter {
            buffer: get_object(reader)?,
            offset: reader.u64()?,
            address_flags: reader.u32()?,
        })
    })
}

fn address_flags_suffix(flags: u32) -> String {
    match flags {
        0 => String::new(),
        _ => format!(" addressFlags={flags:#x}"),
    }
}

fn transform_feedback_counters(counters: &[TransformFeedbackCounter]) -> String {
    if counters.is_empty() {
        return "-".to_owned();
    }
    counters
        .iter()
        .map(|counter| match counter.buffer.is_none() {
            true => "-".to_owned(),
            false => format!(
                "#{}@{}{}",
                counter.buffer,
                counter.offset,
                address_flags_suffix(counter.address_flags)
            ),
        })
        .collect::<Vec<_>>()
        .join(", ")
}

pub fn put_cooperative_vector_conversion(
    writer: &mut Writer,
    conversion: &CooperativeVectorConversion,
) {
    put_buffer_slice(writer, &conversion.source);
    writer.u64(conversion.source_size);
    put_buffer_slice(writer, &conversion.destination);
    writer.u64(conversion.destination_size);
    writer.u32(conversion.source_component_type);
    writer.u32(conversion.destination_component_type);
    writer.u32(conversion.num_rows);
    writer.u32(conversion.num_columns);
    writer.u32(conversion.source_layout);
    writer.u64(conversion.source_stride);
    writer.u32(conversion.destination_layout);
    writer.u64(conversion.destination_stride);
}

fn get_cooperative_vector_conversion(
    reader: &mut Reader<'_>,
) -> Result<CooperativeVectorConversion> {
    Ok(CooperativeVectorConversion {
        source: get_buffer_slice(reader)?,
        source_size: reader.u64()?,
        destination: get_buffer_slice(reader)?,
        destination_size: reader.u64()?,
        source_component_type: reader.u32()?,
        destination_component_type: reader.u32()?,
        num_rows: reader.u32()?,
        num_columns: reader.u32()?,
        source_layout: reader.u32()?,
        source_stride: reader.u64()?,
        destination_layout: reader.u32()?,
        destination_stride: reader.u64()?,
    })
}

pub fn put_buffer_slice(writer: &mut Writer, slice: &BufferSlice) {
    put_object(writer, slice.buffer);
    writer.u64(slice.offset);
}

pub(crate) fn get_buffer_slice(reader: &mut Reader<'_>) -> Result<BufferSlice> {
    Ok(BufferSlice {
        buffer: get_object(reader)?,
        offset: reader.u64()?,
    })
}

pub fn put_optional_slice(writer: &mut Writer, slice: &Option<BufferSlice>) {
    match slice {
        Some(slice) => {
            writer.bool(true);
            put_buffer_slice(writer, slice);
        }
        None => writer.bool(false),
    }
}

pub(crate) fn get_optional_slice(reader: &mut Reader<'_>) -> Result<Option<BufferSlice>> {
    if reader.bool()? {
        Ok(Some(get_buffer_slice(reader)?))
    } else {
        Ok(None)
    }
}

pub fn put_build_range(writer: &mut Writer, range: &BuildRange) {
    writer.u32(range.primitive_count);
    writer.u32(range.primitive_offset);
    writer.u32(range.first_vertex);
    writer.u32(range.transform_offset);
}

fn get_build_range(reader: &mut Reader<'_>) -> Result<BuildRange> {
    Ok(BuildRange {
        primitive_count: reader.u32()?,
        primitive_offset: reader.u32()?,
        first_vertex: reader.u32()?,
        transform_offset: reader.u32()?,
    })
}

fn put_micromap_usage_counts(writer: &mut Writer, counts: &[MicromapUsageCount]) -> Result<()> {
    writer.count(counts.len())?;
    for count in counts {
        writer.u32(count.format);
        writer.u32(count.count);
        writer.u32(count.subdivision_level);
    }
    Ok(())
}

fn get_micromap_usage_counts(reader: &mut Reader<'_>) -> Result<Vec<MicromapUsageCount>> {
    get_vec(reader, |reader| {
        Ok(MicromapUsageCount {
            format: reader.u32()?,
            count: reader.u32()?,
            subdivision_level: reader.u32()?,
        })
    })
}

fn put_micromap_geometry(writer: &mut Writer, geometry: &MicromapGeometry) -> Result<()> {
    put_object(writer, geometry.micromap);
    writer.u32(geometry.index_type);
    put_optional_slice(writer, &geometry.index_buffer);
    writer.u64(geometry.index_stride);
    writer.u32(geometry.base_triangle);
    writer.bool(geometry.khr);
    put_micromap_usage_counts(writer, &geometry.usage_counts)
}

fn get_micromap_geometry(reader: &mut Reader<'_>) -> Result<MicromapGeometry> {
    Ok(MicromapGeometry {
        micromap: get_object(reader)?,
        index_type: reader.u32()?,
        index_buffer: get_optional_slice(reader)?,
        index_stride: reader.u64()?,
        base_triangle: reader.u32()?,
        khr: reader.bool()?,
        usage_counts: get_micromap_usage_counts(reader)?,
    })
}

pub fn put_micromap_build(writer: &mut Writer, build: &MicromapBuild) -> Result<()> {
    put_object(writer, build.destination);
    writer.u32(build.kind);
    writer.u32(build.flags);
    writer.u32(build.mode);
    put_micromap_usage_counts(writer, &build.usage_counts)?;
    put_buffer_slice(writer, &build.data);
    put_buffer_slice(writer, &build.scratch);
    put_buffer_slice(writer, &build.triangle_array);
    writer.u64(build.triangle_stride);
    Ok(())
}

pub fn get_micromap_build(reader: &mut Reader<'_>) -> Result<MicromapBuild> {
    Ok(MicromapBuild {
        destination: get_object(reader)?,
        kind: reader.u32()?,
        flags: reader.u32()?,
        mode: reader.u32()?,
        usage_counts: get_micromap_usage_counts(reader)?,
        data: get_buffer_slice(reader)?,
        scratch: get_buffer_slice(reader)?,
        triangle_array: get_buffer_slice(reader)?,
        triangle_stride: reader.u64()?,
    })
}

pub fn put_geometry(writer: &mut Writer, geometry: &BuildGeometry) -> Result<()> {
    match geometry {
        BuildGeometry::Triangles {
            flags,
            vertex,
            vertex_format,
            vertex_stride,
            max_vertex,
            index,
            index_type,
            transform,
            micromap,
        } => {
            writer.u8(0);
            writer.u32(*flags);
            put_buffer_slice(writer, vertex);
            writer.u32(*vertex_format);
            writer.u64(*vertex_stride);
            writer.u32(*max_vertex);
            put_optional_slice(writer, index);
            writer.u32(*index_type);
            put_optional_slice(writer, transform);
            match micromap {
                Some(micromap) => {
                    writer.bool(true);
                    put_micromap_geometry(writer, micromap)?;
                }
                None => writer.bool(false),
            }
        }
        BuildGeometry::Aabbs {
            flags,
            aabbs,
            stride,
        } => {
            writer.u8(1);
            writer.u32(*flags);
            put_buffer_slice(writer, aabbs);
            writer.u64(*stride);
        }
        BuildGeometry::Instances {
            flags,
            instances,
            array_of_pointers,
        } => {
            writer.u8(2);
            writer.u32(*flags);
            put_buffer_slice(writer, instances);
            writer.bool(*array_of_pointers);
        }
        BuildGeometry::Micromap {
            flags,
            usage_counts,
            data,
            triangle_array,
            triangle_stride,
        } => {
            writer.u8(3);
            writer.u32(*flags);
            put_micromap_usage_counts(writer, usage_counts)?;
            put_buffer_slice(writer, data);
            put_buffer_slice(writer, triangle_array);
            writer.u64(*triangle_stride);
        }
        BuildGeometry::Spheres {
            flags,
            vertex,
            vertex_format,
            vertex_stride,
            radius,
            radius_format,
            radius_stride,
            index,
            index_type,
            index_stride,
        } => {
            writer.u8(4);
            writer.u32(*flags);
            put_buffer_slice(writer, vertex);
            writer.u32(*vertex_format);
            writer.u64(*vertex_stride);
            put_buffer_slice(writer, radius);
            writer.u32(*radius_format);
            writer.u64(*radius_stride);
            put_optional_slice(writer, index);
            writer.u32(*index_type);
            writer.u64(*index_stride);
        }
        BuildGeometry::LinearSweptSpheres {
            flags,
            vertex,
            vertex_format,
            vertex_stride,
            radius,
            radius_format,
            radius_stride,
            index,
            index_type,
            index_stride,
            indexing_mode,
            end_caps_mode,
        } => {
            writer.u8(5);
            writer.u32(*flags);
            put_buffer_slice(writer, vertex);
            writer.u32(*vertex_format);
            writer.u64(*vertex_stride);
            put_buffer_slice(writer, radius);
            writer.u32(*radius_format);
            writer.u64(*radius_stride);
            put_optional_slice(writer, index);
            writer.u32(*index_type);
            writer.u64(*index_stride);
            writer.u32(*indexing_mode);
            writer.u32(*end_caps_mode);
        }
        BuildGeometry::DenseGeometryFormatTriangles {
            flags,
            compressed_data,
            data_size,
            num_triangles,
            num_vertices,
            max_primitive_index,
            max_geometry_index,
            format,
        } => {
            writer.u8(6);
            writer.u32(*flags);
            put_buffer_slice(writer, compressed_data);
            writer.u64(*data_size);
            writer.u32(*num_triangles);
            writer.u32(*num_vertices);
            writer.u32(*max_primitive_index);
            writer.u32(*max_geometry_index);
            writer.u32(*format);
        }
    }
    Ok(())
}

pub(crate) fn get_geometry(reader: &mut Reader<'_>) -> Result<BuildGeometry> {
    Ok(match reader.u8()? {
        0 => BuildGeometry::Triangles {
            flags: reader.u32()?,
            vertex: get_buffer_slice(reader)?,
            vertex_format: reader.u32()?,
            vertex_stride: reader.u64()?,
            max_vertex: reader.u32()?,
            index: get_optional_slice(reader)?,
            index_type: reader.u32()?,
            transform: get_optional_slice(reader)?,
            micromap: match reader.bool()? {
                true => Some(get_micromap_geometry(reader)?),
                false => None,
            },
        },
        1 => BuildGeometry::Aabbs {
            flags: reader.u32()?,
            aabbs: get_buffer_slice(reader)?,
            stride: reader.u64()?,
        },
        2 => BuildGeometry::Instances {
            flags: reader.u32()?,
            instances: get_buffer_slice(reader)?,
            array_of_pointers: reader.bool()?,
        },
        3 => BuildGeometry::Micromap {
            flags: reader.u32()?,
            usage_counts: get_micromap_usage_counts(reader)?,
            data: get_buffer_slice(reader)?,
            triangle_array: get_buffer_slice(reader)?,
            triangle_stride: reader.u64()?,
        },
        4 => BuildGeometry::Spheres {
            flags: reader.u32()?,
            vertex: get_buffer_slice(reader)?,
            vertex_format: reader.u32()?,
            vertex_stride: reader.u64()?,
            radius: get_buffer_slice(reader)?,
            radius_format: reader.u32()?,
            radius_stride: reader.u64()?,
            index: get_optional_slice(reader)?,
            index_type: reader.u32()?,
            index_stride: reader.u64()?,
        },
        5 => BuildGeometry::LinearSweptSpheres {
            flags: reader.u32()?,
            vertex: get_buffer_slice(reader)?,
            vertex_format: reader.u32()?,
            vertex_stride: reader.u64()?,
            radius: get_buffer_slice(reader)?,
            radius_format: reader.u32()?,
            radius_stride: reader.u64()?,
            index: get_optional_slice(reader)?,
            index_type: reader.u32()?,
            index_stride: reader.u64()?,
            indexing_mode: reader.u32()?,
            end_caps_mode: reader.u32()?,
        },
        6 => BuildGeometry::DenseGeometryFormatTriangles {
            flags: reader.u32()?,
            compressed_data: get_buffer_slice(reader)?,
            data_size: reader.u64()?,
            num_triangles: reader.u32()?,
            num_vertices: reader.u32()?,
            max_primitive_index: reader.u32()?,
            max_geometry_index: reader.u32()?,
            format: reader.u32()?,
        },
        value => {
            return Err(Error::UnknownTag {
                kind: "acceleration structure geometry",
                value: u32::from(value),
            });
        }
    })
}

pub fn put_build(writer: &mut Writer, build: &AccelerationStructureBuild) -> Result<()> {
    put_object(writer, build.destination);
    put_optional_object(writer, build.source);
    writer.u32(build.ty);
    writer.u32(build.flags);
    writer.u32(build.mode);
    put_vec(writer, &build.geometries, put_geometry)?;
    put_buffer_slice(writer, &build.scratch);
    put_build_ranges(writer, &build.ranges)
}

pub fn put_build_ranges(writer: &mut Writer, ranges: &BuildRanges) -> Result<()> {
    match ranges {
        BuildRanges::Direct(ranges) => {
            writer.u8(0);
            writer.count(ranges.len())?;
            for range in ranges {
                put_build_range(writer, range);
            }
        }
        BuildRanges::Indirect {
            indirect,
            max_primitive_counts,
        } => {
            writer.u8(1);
            put_buffer_slice(writer, &indirect.address);
            writer.u32(indirect.stride);
            writer.u32(indirect.geometry_count);
            writer.count(max_primitive_counts.len())?;
            for count in max_primitive_counts {
                writer.u32(*count);
            }
        }
    }
    Ok(())
}

fn get_build_ranges(reader: &mut Reader<'_>) -> Result<BuildRanges> {
    Ok(match reader.u8()? {
        0 => BuildRanges::Direct(get_vec(reader, get_build_range)?),
        1 => BuildRanges::Indirect {
            indirect: IndirectBuild {
                address: get_buffer_slice(reader)?,
                stride: reader.u32()?,
                geometry_count: reader.u32()?,
            },
            max_primitive_counts: get_vec(reader, |reader| Ok(reader.u32()?))?,
        },
        value => {
            return Err(Error::UnknownTag {
                kind: "acceleration structure build ranges",
                value: u32::from(value),
            });
        }
    })
}

pub(crate) fn get_build(reader: &mut Reader<'_>) -> Result<AccelerationStructureBuild> {
    Ok(AccelerationStructureBuild {
        destination: get_object(reader)?,
        source: get_optional_object(reader)?,
        ty: reader.u32()?,
        flags: reader.u32()?,
        mode: reader.u32()?,
        geometries: get_vec(reader, get_geometry)?,
        scratch: get_buffer_slice(reader)?,
        ranges: get_build_ranges(reader)?,
    })
}

pub fn put_clear_attachment(writer: &mut Writer, attachment: &ClearAttachment) {
    writer.u32(attachment.aspect);
    writer.u32(attachment.color_attachment);
    put_clear(writer, attachment.value);
}

fn get_clear_attachment(reader: &mut Reader<'_>) -> Result<ClearAttachment> {
    Ok(ClearAttachment {
        aspect: reader.u32()?,
        color_attachment: reader.u32()?,
        value: get_clear(reader)?,
    })
}

pub fn put_clear_rect(writer: &mut Writer, clear: &ClearRect) {
    put_rect(writer, &clear.rect);
    writer.u32(clear.base_array_layer);
    writer.u32(clear.layer_count);
}

fn get_clear_rect(reader: &mut Reader<'_>) -> Result<ClearRect> {
    Ok(ClearRect {
        rect: get_rect(reader)?,
        base_array_layer: reader.u32()?,
        layer_count: reader.u32()?,
    })
}

pub fn put_tensor_barrier(writer: &mut Writer, barrier: &TensorBarrier) {
    put_optional_object(writer, barrier.tensor);
    writer.u64(barrier.source_stage);
    writer.u64(barrier.source_access);
    writer.u64(barrier.destination_stage);
    writer.u64(barrier.destination_access);
    writer.u32(barrier.source_queue_family);
    writer.u32(barrier.destination_queue_family);
}

pub(crate) fn get_tensor_barrier(reader: &mut Reader<'_>) -> Result<TensorBarrier> {
    Ok(TensorBarrier {
        tensor: get_optional_object(reader)?,
        source_stage: reader.u64()?,
        source_access: reader.u64()?,
        destination_stage: reader.u64()?,
        destination_access: reader.u64()?,
        source_queue_family: reader.u32()?,
        destination_queue_family: reader.u32()?,
    })
}

pub fn put_tensor_copy(writer: &mut Writer, copy: &TensorCopy) -> Result<()> {
    if copy.source_offset.len() != copy.destination_offset.len()
        || copy.source_offset.len() != copy.extent.len()
    {
        return Err(Error::OutOfRange {
            kind: "tensor copy dimension count",
            value: copy.source_offset.len() as u64,
            limit: copy.destination_offset.len().min(copy.extent.len()) as u64,
        });
    }
    writer.count(copy.source_offset.len())?;
    for value in &copy.source_offset {
        writer.u64(*value);
    }
    for value in &copy.destination_offset {
        writer.u64(*value);
    }
    for value in &copy.extent {
        writer.u64(*value);
    }
    Ok(())
}

pub(crate) fn get_tensor_copy(reader: &mut Reader<'_>) -> Result<TensorCopy> {
    let count = reader.count()?;
    if count > 64 {
        return Err(Error::OutOfRange {
            kind: "tensor copy dimension count",
            value: count as u64,
            limit: 64,
        });
    }
    let mut source_offset = Vec::with_capacity(count);
    for _ in 0..count {
        source_offset.push(reader.u64()?);
    }
    let mut destination_offset = Vec::with_capacity(count);
    for _ in 0..count {
        destination_offset.push(reader.u64()?);
    }
    let mut extent = Vec::with_capacity(count);
    for _ in 0..count {
        extent.push(reader.u64()?);
    }
    Ok(TensorCopy {
        source_offset,
        destination_offset,
        extent,
    })
}

pub fn put_cuda_extras(writer: &mut Writer, extras: Option<&CudaExtras>) -> Result<()> {
    match extras {
        Some(extras) => {
            writer.bool(true);
            writer.u64(extras.count as u64);
            crate::codec::put_bytes(writer, &extras.params)?;
        }
        None => {
            writer.bool(false);
        }
    }
    Ok(())
}

fn get_cuda_extras(reader: &mut Reader<'_>) -> Result<Option<CudaExtras>> {
    if !reader.bool()? {
        return Ok(None);
    }
    let count = usize::try_from(reader.u64()?).map_err(|_| Error::OutOfRange {
        kind: "CUDA extra count",
        value: u64::MAX,
        limit: usize::MAX as u64,
    })?;
    Ok(Some(CudaExtras {
        count,
        params: crate::codec::get_bytes(reader)?,
    }))
}

pub fn put_dependency(writer: &mut Writer, dependency: &EventDependency) -> Result<()> {
    writer.u32(dependency.dependency_flags);
    writer.u64(dependency.source_stage);
    writer.u64(dependency.destination_stage);
    put_vec(writer, &dependency.memory_barriers, |writer, barrier| {
        put_memory_barrier(writer, barrier);
        Ok(())
    })?;
    put_vec(writer, &dependency.buffer_barriers, |writer, barrier| {
        put_buffer_barrier(writer, barrier);
        Ok(())
    })?;
    put_vec(writer, &dependency.image_barriers, |writer, barrier| {
        put_image_barrier(writer, barrier);
        Ok(())
    })?;
    put_vec(writer, &dependency.tensor_barriers, |writer, barrier| {
        put_tensor_barrier(writer, barrier);
        Ok(())
    })
}

fn get_dependency(reader: &mut Reader<'_>) -> Result<EventDependency> {
    Ok(EventDependency {
        dependency_flags: reader.u32()?,
        source_stage: reader.u64()?,
        destination_stage: reader.u64()?,
        memory_barriers: get_vec(reader, get_memory_barrier)?,
        buffer_barriers: get_vec(reader, get_buffer_barrier)?,
        image_barriers: get_vec(reader, get_image_barrier)?,
        tensor_barriers: get_vec(reader, get_tensor_barrier)?,
    })
}

fn performance_counters_bytes(counters: &Option<RenderPassPerformanceCounters>) -> u64 {
    counters.as_ref().map_or(0, |counters| {
        heap_vec(&counters.counter_addresses).saturating_add(heap_vec(&counters.counter_indices))
    })
}

fn heap_vec<T>(items: &Vec<T>) -> u64 {
    (items.capacity() as u64).saturating_mul(std::mem::size_of::<T>() as u64)
}

impl EventDependency {
    pub fn deep_bytes(&self) -> u64 {
        (std::mem::size_of::<Self>() as u64)
            .saturating_add(heap_vec(&self.memory_barriers))
            .saturating_add(heap_vec(&self.buffer_barriers))
            .saturating_add(heap_vec(&self.image_barriers))
            .saturating_add(heap_vec(&self.tensor_barriers))
    }
}

impl TensorCopy {
    fn deep_bytes(&self) -> u64 {
        heap_vec(&self.source_offset)
            .saturating_add(heap_vec(&self.destination_offset))
            .saturating_add(heap_vec(&self.extent))
    }
}

impl PassSampleLocations {
    pub fn deep_bytes(&self) -> u64 {
        (std::mem::size_of::<Self>() as u64).saturating_add(heap_vec(&self.locations))
    }
}

impl BuildRanges {
    pub fn deep_bytes(&self) -> u64 {
        match self {
            Self::Direct(ranges) => heap_vec(ranges),
            Self::Indirect {
                max_primitive_counts,
                ..
            } => heap_vec(max_primitive_counts),
        }
    }
}

impl AccelerationStructureBuild {
    pub fn deep_bytes(&self) -> u64 {
        self.geometries.iter().fold(
            (std::mem::size_of::<Self>() as u64)
                .saturating_add(heap_vec(&self.geometries))
                .saturating_add(self.ranges.deep_bytes()),
            |total, geometry| match geometry {
                BuildGeometry::Triangles {
                    micromap: Some(micromap),
                    ..
                } => total.saturating_add(heap_vec(&micromap.usage_counts)),
                BuildGeometry::Micromap { usage_counts, .. } => {
                    total.saturating_add(heap_vec(usage_counts))
                }
                _ => total,
            },
        )
    }
}

impl MicromapBuild {
    pub fn deep_bytes(&self) -> u64 {
        (std::mem::size_of::<Self>() as u64).saturating_add(heap_vec(&self.usage_counts))
    }
}

impl crate::vulkan::object::DescriptorBindingContent {
    pub fn deep_bytes(&self) -> u64 {
        let heap = match &self.content {
            crate::vulkan::object::DescriptorContent::InlineUniform { bytes } => heap_vec(bytes),
            _ => 0,
        };
        (std::mem::size_of::<Self>() as u64).saturating_add(heap)
    }
}

impl DynamicState {
    pub fn deep_bytes(&self) -> u64 {
        let heap = match self {
            Self::ColorWriteEnable { enables } => heap_vec(enables),
            Self::ColorBlendEnable { masks, .. } => heap_vec(masks),
            Self::ColorBlendEquation { equations, .. } => heap_vec(equations),
            Self::SampleLocations { locations, .. } => heap_vec(locations),
            Self::RenderingAttachmentLocations(locations) => heap_vec(locations),
            Self::SampleMask { masks, .. } => heap_vec(masks),
            Self::ColorWriteMask { masks, .. } => heap_vec(masks),
            Self::VertexInput {
                bindings,
                attributes,
            } => heap_vec(bindings).saturating_add(heap_vec(attributes)),
            Self::RenderingInputAttachmentIndices { color, .. } => heap_vec(color),
            Self::ColorBlendAdvanced { states, .. } => heap_vec(states),
            Self::DiscardRectangle { rectangles, .. } => heap_vec(rectangles),
            Self::ExclusiveScissor { rectangles, .. } => heap_vec(rectangles),
            Self::ExclusiveScissorEnable { enables, .. } => heap_vec(enables),
            Self::ViewportWScaling { scalings, .. } => heap_vec(scalings),
            Self::CoarseSampleOrder { customs, .. } => {
                customs.iter().fold(heap_vec(customs), |total, custom| {
                    total.saturating_add(heap_vec(&custom.locations))
                })
            }
            Self::CoverageModulationTable(values) => heap_vec(values),
            Self::ViewportSwizzle { swizzles, .. } => heap_vec(swizzles),
            Self::ViewportShadingRatePalette { palettes, .. } => {
                palettes.iter().fold(heap_vec(palettes), |total, palette| {
                    total.saturating_add(heap_vec(&palette.entries))
                })
            }
            Self::CullMode(_)
            | Self::FrontFace(_)
            | Self::PrimitiveTopology(_)
            | Self::PrimitiveRestartEnable(_)
            | Self::PrimitiveRestartIndex(_)
            | Self::DepthTestEnable(_)
            | Self::DepthWriteEnable(_)
            | Self::DepthCompareOp(_)
            | Self::DepthBoundsTestEnable(_)
            | Self::DepthBias { .. }
            | Self::DepthBiasEnable(_)
            | Self::StencilTestEnable(_)
            | Self::StencilOp { .. }
            | Self::StencilCompareMask { .. }
            | Self::StencilWriteMask { .. }
            | Self::StencilReference { .. }
            | Self::RasterizerDiscardEnable(_)
            | Self::BlendConstants(_)
            | Self::LogicOp(_)
            | Self::LineWidth(_)
            | Self::DepthBounds { .. }
            | Self::DepthBias2 { .. }
            | Self::AlphaToCoverageEnable(_)
            | Self::LogicOpEnable(_)
            | Self::PatchControlPoints(_)
            | Self::TessellationDomainOrigin(_)
            | Self::DepthClipEnable(_)
            | Self::DepthClipNegativeOneToOne(_)
            | Self::LineStipple { .. }
            | Self::SampleLocationsEnable(_)
            | Self::FragmentShadingRate { .. }
            | Self::DiscardRectangleEnable(_)
            | Self::DiscardRectangleMode(_)
            | Self::ViewportWScalingEnable(_)
            | Self::CoverageModulationMode(_)
            | Self::CoverageModulationTableEnable(_)
            | Self::CoverageReductionMode(_)
            | Self::PolygonMode(_)
            | Self::RasterizationSamples(_)
            | Self::AlphaToOneEnable(_)
            | Self::ProvokingVertexMode(_)
            | Self::LineRasterizationMode(_)
            | Self::LineStippleEnable(_)
            | Self::DepthClampEnable(_)
            | Self::RasterizationStream(_)
            | Self::ConservativeRasterizationMode(_)
            | Self::ExtraPrimitiveOverestimationSize(_)
            | Self::DepthClampRange { .. }
            | Self::CoverageToColorEnable(_)
            | Self::CoverageToColorLocation(_)
            | Self::ShadingRateImageEnable(_)
            | Self::FragmentShadingRateEnum { .. }
            | Self::RepresentativeFragmentTestEnable(_)
            | Self::AttachmentFeedbackLoopEnable(_)
            | Self::ComputeOccupancyPriority { .. }
            | Self::DispatchParameters { .. } => 0,
        };
        (std::mem::size_of::<Self>() as u64).saturating_add(heap)
    }
}

impl Command {
    pub fn uses_primitive_restart_index(&self) -> bool {
        matches!(
            self,
            Self::SetDynamic(DynamicState::PrimitiveRestartIndex(_))
        )
    }

    pub fn uses_device_address_commands(&self) -> bool {
        match self {
            Self::BindVertexBuffers { buffers, .. } => {
                buffers.iter().any(|binding| binding.address_flags != 0)
            }
            Self::BindTransformFeedbackBuffers { buffers, .. } => {
                buffers.iter().any(|binding| binding.address_flags != 0)
            }
            Self::BeginTransformFeedback { counters, .. }
            | Self::EndTransformFeedback { counters, .. } => {
                counters.iter().any(|counter| counter.address_flags != 0)
            }
            Self::BindIndexBuffer { address_flags, .. }
            | Self::DrawIndirectByteCount { address_flags, .. }
            | Self::DispatchIndirect { address_flags, .. }
            | Self::ConditionalRenderingBegin { address_flags, .. }
            | Self::CopyQueryPoolResultsMemory { address_flags, .. } => *address_flags != 0,
            Self::WriteMemoryMarker { flags, .. }
            | Self::FillMemory { flags, .. }
            | Self::UpdateMemory { flags, .. } => *flags != 0,
            Self::DrawIndirect {
                stride,
                address_flags,
                ..
            }
            | Self::DrawMeshTasksIndirect {
                stride,
                address_flags,
                ..
            } => *address_flags != 0 || u32::try_from(*stride).is_err(),
            Self::DrawIndirectCount {
                stride,
                address_flags,
                count_address_flags,
                ..
            }
            | Self::DrawMeshTasksIndirectCount {
                stride,
                address_flags,
                count_address_flags,
                ..
            } => {
                *address_flags != 0 || *count_address_flags != 0 || u32::try_from(*stride).is_err()
            }
            Self::CopyMemory { .. } | Self::CopyMemoryImage { .. } => true,
            _ => false,
        }
    }

    pub fn deep_bytes(&self) -> u64 {
        let heap = match self {
            Self::BeginRenderPass {
                clear_values,
                attachments,
                sample_locations,
                device_group,
                performance_counters,
                ..
            } => sample_locations
                .iter()
                .fold(
                    heap_vec(clear_values)
                        .saturating_add(heap_vec(attachments))
                        .saturating_add(heap_vec(sample_locations)),
                    |total, sample| total.saturating_add(heap_vec(&sample.locations)),
                )
                .saturating_add(
                    device_group
                        .as_ref()
                        .map_or(0, |group| heap_vec(&group.render_areas)),
                )
                .saturating_add(performance_counters_bytes(performance_counters)),
            Self::BeginRendering {
                colors,
                device_group,
                performance_counters,
                ..
            } => heap_vec(colors)
                .saturating_add(
                    device_group
                        .as_ref()
                        .map_or(0, |group| heap_vec(&group.render_areas)),
                )
                .saturating_add(performance_counters_bytes(performance_counters)),
            Self::NextSubpass {
                fragment_density_offsets,
                ..
            }
            | Self::EndRenderPass {
                fragment_density_offsets,
            }
            | Self::EndRendering {
                fragment_density_offsets,
            } => heap_vec(fragment_density_offsets),
            Self::BindDescriptorSets {
                sets,
                dynamic_offsets,
                ..
            } => heap_vec(sets).saturating_add(heap_vec(dynamic_offsets)),
            Self::BindVertexBuffers { buffers, .. } => heap_vec(buffers),
            Self::BindTransformFeedbackBuffers { buffers, .. } => heap_vec(buffers),
            Self::BeginTransformFeedback { counters, .. }
            | Self::EndTransformFeedback { counters, .. } => heap_vec(counters),
            Self::PushConstants { data, .. } => heap_vec(data),
            Self::PushData { data, .. } => heap_vec(data),
            Self::SetViewport { viewports, .. } => heap_vec(viewports),
            Self::SetScissor { scissors, .. } => heap_vec(scissors),
            Self::CopyBuffer { regions, .. } => heap_vec(regions),
            Self::CopyBufferImage { regions, .. } => heap_vec(regions),
            Self::CopyImage { regions, .. } => heap_vec(regions),
            Self::BlitImage { regions, .. } => heap_vec(regions),
            Self::ResolveImage { regions, .. } => heap_vec(regions),
            Self::ClearColorImage { ranges, .. } => heap_vec(ranges),
            Self::ClearDepthStencilImage { ranges, .. } => heap_vec(ranges),
            Self::UpdateBuffer { data, .. } => heap_vec(data),
            Self::Barrier {
                memory_barriers,
                buffer_barriers,
                image_barriers,
                tensor_barriers,
                ..
            } => heap_vec(memory_barriers)
                .saturating_add(heap_vec(buffer_barriers))
                .saturating_add(heap_vec(image_barriers))
                .saturating_add(heap_vec(tensor_barriers)),
            Self::MarkerBegin { name, .. } => name.capacity() as u64,
            Self::InsertLabel { name } => name.capacity() as u64,
            Self::ExecuteCommands { command_buffers } => heap_vec(command_buffers),
            Self::SetDynamic(state) => state.deep_bytes(),
            Self::ClearAttachments {
                attachments, rects, ..
            } => heap_vec(attachments).saturating_add(heap_vec(rects)),
            Self::BuildAccelerationStructures { builds } => {
                builds.iter().fold(0u64, |total, build| {
                    total.saturating_add(build.deep_bytes())
                })
            }
            Self::BuildMicromaps { builds } => builds.iter().fold(0u64, |total, build| {
                total.saturating_add(heap_vec(&build.usage_counts))
            }),
            Self::WriteMicromapsProperties { micromaps, .. } => heap_vec(micromaps),
            Self::PushDescriptorSet { bindings, .. } => {
                bindings.iter().fold(0u64, |total, binding| {
                    total.saturating_add(binding.deep_bytes())
                })
            }
            Self::SetEvent { dependency, .. } => {
                dependency.as_ref().map_or(0, EventDependency::deep_bytes)
            }
            Self::WaitEvents {
                events,
                dependencies,
                ..
            } => dependencies
                .iter()
                .fold(heap_vec(events), |total, dependency| {
                    total.saturating_add(dependency.deep_bytes())
                }),
            Self::DrawMulti { draws, .. } => heap_vec(draws),
            Self::DrawMultiIndexed { draws, .. } => heap_vec(draws),
            Self::BindDescriptorBuffers { buffers } => heap_vec(buffers),
            Self::SetDescriptorBufferOffsets { sets, .. } => heap_vec(sets),
            Self::BindShaders { stages, shaders } => {
                heap_vec(stages).saturating_add(heap_vec(shaders))
            }
            Self::WriteAccelerationStructuresProperties { structures, .. } => heap_vec(structures),
            Self::CopyMemory { regions } => heap_vec(regions),
            Self::CopyMemoryImage { regions, .. } => heap_vec(regions),
            Self::UpdateMemory { data, .. } => heap_vec(data),
            Self::ConvertCooperativeVectorMatrix { conversions } => heap_vec(conversions),
            Self::OpticalFlowExecute { regions, .. } => heap_vec(regions),
            Self::CudaLaunchKernel {
                params,
                extras,
                resources,
                ..
            }
            | Self::CuLaunchKernel {
                params,
                extras,
                resources,
                ..
            } => heap_vec(params)
                .saturating_add(
                    params
                        .iter()
                        .fold(0u64, |total, param| total.saturating_add(heap_vec(param))),
                )
                .saturating_add(extras.as_ref().map_or(0, |extras| heap_vec(&extras.params)))
                .saturating_add(heap_vec(resources)),
            Self::CopyTensor { regions, .. } => regions.iter().fold(0u64, |total, region| {
                total.saturating_add(region.deep_bytes())
            }),
            Self::DispatchGraph { infos, .. } => {
                heap_vec(infos).saturating_add(infos.iter().fold(0u64, |total, info| {
                    total.saturating_add(info.payloads.iter().fold(0u64, |total, payload| {
                        total.saturating_add(heap_vec(payload))
                    }))
                }))
            }
            Self::CopyMemoryToImageIndirect { subresources, .. } => heap_vec(subresources),
            Self::DecompressMemory { regions } => heap_vec(regions),
            Self::CopyMemoryIndirect { .. }
            | Self::DecompressMemoryIndirect { .. }
            | Self::SetPerformanceMarkerIntel { .. }
            | Self::SetPerformanceOverrideIntel { .. }
            | Self::SetPerformanceStreamMarkerIntel { .. }
            | Self::SetCheckpoint { .. }
            | Self::BindInvocationMask { .. }
            | Self::DrawCluster { .. }
            | Self::DrawClusterIndirect { .. }
            | Self::SubpassShading
            | Self::BeginPerTileExecution
            | Self::EndPerTileExecution
            | Self::DispatchTile
            | Self::BindTileMemory { .. }
            | Self::BuildClusterAccelerationStructure { .. }
            | Self::BuildPartitionedAccelerationStructures { .. }
            | Self::BeginCustomResolve
            | Self::BeginShaderInstrumentation { .. }
            | Self::EndShaderInstrumentation
            | Self::BindPipeline { .. }
            | Self::BindIndexBuffer { .. }
            | Self::Draw { .. }
            | Self::DrawIndexed { .. }
            | Self::DrawIndirect { .. }
            | Self::DrawIndirectCount { .. }
            | Self::Dispatch { .. }
            | Self::DispatchIndirect { .. }
            | Self::FillBuffer { .. }
            | Self::MarkerEnd
            | Self::DrawMeshTasks { .. }
            | Self::DrawMeshTasksNv { .. }
            | Self::DrawMeshTasksIndirect { .. }
            | Self::DrawMeshTasksIndirectCount { .. }
            | Self::DispatchBase { .. }
            | Self::TraceRays { .. }
            | Self::TraceRaysNv { .. }
            | Self::TraceRaysIndirect { .. }
            | Self::TraceRaysIndirect2 { .. }
            | Self::CopyAccelerationStructure { .. }
            | Self::CopyMicromap { .. }
            | Self::CopyMicromapToMemory { .. }
            | Self::CopyMemoryToMicromap { .. }
            | Self::ResetQueryPool { .. }
            | Self::BeginQuery { .. }
            | Self::EndQuery { .. }
            | Self::WriteTimestamp { .. }
            | Self::CopyQueryPoolResults { .. }
            | Self::ResetEvent { .. }
            | Self::ConditionalRenderingBegin { .. }
            | Self::ConditionalRenderingEnd
            | Self::WriteBufferMarker { .. }
            | Self::WriteBufferMarker2 { .. }
            | Self::SetDeviceMask { .. }
            | Self::SetRayTracingPipelineStackSize { .. }
            | Self::UpdatePipelineIndirectBuffer { .. }
            | Self::BindPipelineShaderGroup { .. }
            | Self::FillMemory { .. }
            | Self::CopyQueryPoolResultsMemory { .. }
            | Self::WriteMemoryMarker { .. }
            | Self::BindResourceHeap { .. }
            | Self::BindSamplerHeap { .. }
            | Self::BindDescriptorBufferEmbeddedSamplers { .. }
            | Self::DrawIndirectByteCount { .. }
            | Self::BindShadingRateImage { .. }
            | Self::CopyAccelerationStructureToMemory { .. }
            | Self::CopyMemoryToAccelerationStructure { .. }
            | Self::ExecuteGeneratedCommands { .. }
            | Self::DataGraphDispatch { .. }
            | Self::InitializeGraphScratchMemory { .. }
            | Self::DispatchGraphIndirect { .. }
            | Self::DispatchGraphIndirectCount { .. } => 0,
            Self::BeginVideoCoding { info } => info.deep_bytes(),
            Self::ControlVideoCoding { info } => info.deep_bytes(),
            Self::DecodeVideo { info } => info.deep_bytes(),
            Self::EncodeVideo { info } => info.deep_bytes(),
            Self::EndVideoCoding { .. } => 0,
            Self::BeginGpaSample { info, .. } => heap_vec(&info.perf_counters),
            Self::BeginGpaSession { .. }
            | Self::EndGpaSession { .. }
            | Self::EndGpaSample { .. }
            | Self::CopyGpaSessionResults { .. } => 0,
        };
        (std::mem::size_of::<Self>() as u64).saturating_add(heap)
    }

    pub fn is_action(&self) -> bool {
        matches!(
            self,
            Self::Draw { .. }
                | Self::DrawIndexed { .. }
                | Self::DrawCluster { .. }
                | Self::DrawClusterIndirect { .. }
                | Self::SubpassShading
                | Self::DispatchTile
                | Self::DrawIndirect { .. }
                | Self::DrawIndirectCount { .. }
                | Self::DrawIndirectByteCount { .. }
                | Self::DrawMulti { .. }
                | Self::DrawMultiIndexed { .. }
                | Self::DrawMeshTasks { .. }
                | Self::DrawMeshTasksNv { .. }
                | Self::DrawMeshTasksIndirect { .. }
                | Self::DrawMeshTasksIndirectCount { .. }
                | Self::Dispatch { .. }
                | Self::DispatchIndirect { .. }
                | Self::DispatchBase { .. }
                | Self::TraceRays { .. }
                | Self::TraceRaysNv { .. }
                | Self::TraceRaysIndirect { .. }
                | Self::TraceRaysIndirect2 { .. }
                | Self::CopyBuffer { .. }
                | Self::CopyBufferImage { .. }
                | Self::CopyImage { .. }
                | Self::BlitImage { .. }
                | Self::ResolveImage { .. }
                | Self::ClearColorImage { .. }
                | Self::ClearDepthStencilImage { .. }
                | Self::ClearAttachments { .. }
                | Self::FillBuffer { .. }
                | Self::UpdateBuffer { .. }
                | Self::WriteBufferMarker { .. }
                | Self::WriteBufferMarker2 { .. }
                | Self::CopyQueryPoolResults { .. }
                | Self::BuildAccelerationStructures { .. }
                | Self::CopyAccelerationStructure { .. }
                | Self::BuildMicromaps { .. }
                | Self::CopyMicromap { .. }
                | Self::CopyMicromapToMemory { .. }
                | Self::CopyMemoryToMicromap { .. }
                | Self::WriteMicromapsProperties { .. }
                | Self::WriteAccelerationStructuresProperties { .. }
                | Self::CopyMemory { .. }
                | Self::CopyMemoryImage { .. }
                | Self::FillMemory { .. }
                | Self::UpdateMemory { .. }
                | Self::CopyQueryPoolResultsMemory { .. }
                | Self::WriteMemoryMarker { .. }
                | Self::CopyAccelerationStructureToMemory { .. }
                | Self::CopyMemoryToAccelerationStructure { .. }
                | Self::ExecuteGeneratedCommands { .. }
                | Self::ConvertCooperativeVectorMatrix { .. }
                | Self::UpdatePipelineIndirectBuffer { .. }
                | Self::OpticalFlowExecute { .. }
                | Self::CopyMemoryIndirect { .. }
                | Self::CopyMemoryToImageIndirect { .. }
                | Self::DecompressMemory { .. }
                | Self::DecompressMemoryIndirect { .. }
                | Self::BuildClusterAccelerationStructure { .. }
                | Self::BuildPartitionedAccelerationStructures { .. }
                | Self::CudaLaunchKernel { .. }
                | Self::CuLaunchKernel { .. }
                | Self::CopyTensor { .. }
                | Self::DataGraphDispatch { .. }
                | Self::InitializeGraphScratchMemory { .. }
                | Self::DispatchGraph { .. }
                | Self::DispatchGraphIndirect { .. }
                | Self::DispatchGraphIndirectCount { .. }
                | Self::DecodeVideo { .. }
                | Self::EncodeVideo { .. }
        )
    }

    pub fn sbt_regions(&self) -> Option<[&SbtRegion; 4]> {
        match self {
            Self::TraceRays {
                raygen,
                miss,
                hit,
                callable,
                ..
            }
            | Self::TraceRaysNv {
                raygen,
                miss,
                hit,
                callable,
                ..
            }
            | Self::TraceRaysIndirect {
                raygen,
                miss,
                hit,
                callable,
                ..
            } => Some([raygen, miss, hit, callable]),
            _ => None,
        }
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(match reader.u8()? {
            tag::BEGIN_RENDER_PASS => Self::BeginRenderPass {
                framebuffer: get_object(reader)?,
                render_pass: get_object(reader)?,
                render_area: get_rect(reader)?,
                subpass_contents: reader.u32()?,
                clear_values: get_vec(reader, get_clear)?,
                attachments: get_vec(reader, get_object)?,
                sample_locations: get_vec(reader, get_pass_locations)?,
                device_group: get_device_group_render_pass(reader)?,
                performance_counters: get_performance_counters(reader)?,
            },
            tag::END_RENDER_PASS => Self::EndRenderPass {
                fragment_density_offsets: get_fragment_density_offsets(reader)?,
            },
            tag::BEGIN_RENDERING => Self::BeginRendering {
                flags: reader.u32()?,
                layer_count: reader.u32()?,
                area: get_rect(reader)?,
                view_mask: reader.u32()?,
                colors: get_vec(reader, get_attachment)?,
                depth: get_optional_attachment(reader)?,
                stencil: get_optional_attachment(reader)?,
                shading_rate: get_optional_shading_rate(reader)?,
                density_map: get_optional_rate(reader)?,
                tile_shading: get_optional_tile_shading(reader)?,
                multisampled_render_to_single_sampled: if reader.bool()? {
                    Some(MultisampledRenderToSingleSampled::decode(reader)?)
                } else {
                    None
                },
                device_group: get_device_group_render_pass(reader)?,
                performance_counters: get_performance_counters(reader)?,
            },
            tag::END_RENDERING => Self::EndRendering {
                fragment_density_offsets: get_fragment_density_offsets(reader)?,
            },
            tag::BEGIN_CUSTOM_RESOLVE => Self::BeginCustomResolve,
            tag::BEGIN_SHADER_INSTRUMENTATION => Self::BeginShaderInstrumentation {
                instrumentation: get_object(reader)?,
            },
            tag::END_SHADER_INSTRUMENTATION => Self::EndShaderInstrumentation,
            tag::BIND_PIPELINE => Self::BindPipeline {
                bind_point: reader.u32()?,
                pipeline: get_object(reader)?,
            },
            tag::BIND_DESCRIPTOR_SETS => Self::BindDescriptorSets {
                bind_point: reader.u32()?,
                layout: get_object(reader)?,
                first_set: reader.u32()?,
                sets: get_vec(reader, get_object)?,
                dynamic_offsets: get_vec(reader, |reader| Ok(reader.u32()?))?,
            },
            tag::BIND_VERTEX_BUFFERS => Self::BindVertexBuffers {
                first_binding: reader.u32()?,
                buffers: get_vec(reader, get_vertex_binding)?,
            },
            tag::BIND_INDEX_BUFFER => Self::BindIndexBuffer {
                buffer: get_object(reader)?,
                offset: reader.u64()?,
                index_type: reader.u32()?,
                size: get_option_u64(reader)?,
                address_flags: reader.u32()?,
            },
            tag::PUSH_CONSTANTS => Self::PushConstants {
                layout: get_object(reader)?,
                stages: reader.u32()?,
                offset: reader.u32()?,
                data: get_bytes(reader)?,
                bank: reader.u32()?,
            },
            tag::SET_VIEWPORT => Self::SetViewport {
                first: reader.u32()?,
                counted: reader.bool()?,
                viewports: get_vec(reader, get_viewport)?,
            },
            tag::SET_SCISSOR => Self::SetScissor {
                first: reader.u32()?,
                counted: reader.bool()?,
                scissors: get_vec(reader, get_rect)?,
            },
            tag::DRAW => Self::Draw {
                vertex_count: reader.u32()?,
                instance_count: reader.u32()?,
                first_vertex: reader.u32()?,
                first_instance: reader.u32()?,
            },
            tag::DRAW_INDEXED => Self::DrawIndexed {
                index_count: reader.u32()?,
                instance_count: reader.u32()?,
                first_index: reader.u32()?,
                vertex_offset: reader.i32()?,
                first_instance: reader.u32()?,
            },
            tag::DRAW_INDIRECT => Self::DrawIndirect {
                buffer: get_object(reader)?,
                offset: reader.u64()?,
                draw_count: reader.u32()?,
                stride: reader.u64()?,
                indexed: reader.bool()?,
                address_flags: reader.u32()?,
            },
            tag::DISPATCH => Self::Dispatch {
                x: reader.u32()?,
                y: reader.u32()?,
                z: reader.u32()?,
            },
            tag::DISPATCH_INDIRECT => Self::DispatchIndirect {
                buffer: get_object(reader)?,
                offset: reader.u64()?,
                address_flags: reader.u32()?,
            },
            tag::COPY_BUFFER => Self::CopyBuffer {
                source: get_object(reader)?,
                destination: get_object(reader)?,
                regions: get_vec(reader, get_buffer_copy)?,
            },
            tag::COPY_BUFFER_IMAGE => Self::CopyBufferImage {
                buffer: get_object(reader)?,
                image: get_object(reader)?,
                layout: reader.u32()?,
                to_image: reader.bool()?,
                regions: get_vec(reader, get_buffer_image_copy)?,
            },
            tag::COPY_IMAGE => Self::CopyImage {
                source: get_object(reader)?,
                destination: get_object(reader)?,
                source_layout: reader.u32()?,
                destination_layout: reader.u32()?,
                regions: get_vec(reader, get_image_copy)?,
            },
            tag::BLIT_IMAGE => Self::BlitImage {
                source: get_object(reader)?,
                destination: get_object(reader)?,
                source_layout: reader.u32()?,
                destination_layout: reader.u32()?,
                filter: reader.u32()?,
                regions: get_vec(reader, get_image_blit)?,
            },
            tag::CLEAR_COLOR_IMAGE => Self::ClearColorImage {
                image: get_object(reader)?,
                layout: reader.u32()?,
                value: get_clear(reader)?,
                ranges: get_vec(reader, get_range)?,
            },
            tag::CLEAR_DEPTH_STENCIL_IMAGE => Self::ClearDepthStencilImage {
                image: get_object(reader)?,
                layout: reader.u32()?,
                depth: reader.f32()?,
                stencil: reader.u32()?,
                ranges: get_vec(reader, get_range)?,
            },
            tag::BARRIER => Self::Barrier {
                dependency_flags: reader.u32()?,
                sync2: reader.u8()? != 0,
                memory_barriers: get_vec(reader, get_memory_barrier)?,
                buffer_barriers: get_vec(reader, get_buffer_barrier)?,
                image_barriers: get_vec(reader, get_image_barrier)?,
                tensor_barriers: get_vec(reader, get_tensor_barrier)?,
            },
            tag::MARKER_BEGIN => Self::MarkerBegin {
                name: reader.string()?,
                color: [reader.f32()?, reader.f32()?, reader.f32()?, reader.f32()?],
            },
            tag::MARKER_END => Self::MarkerEnd,
            tag::INSERT_LABEL => Self::InsertLabel {
                name: reader.string()?,
            },
            tag::EXECUTE_COMMANDS => Self::ExecuteCommands {
                command_buffers: get_vec(reader, |reader| {
                    Ok(Recording {
                        buffer: get_object(reader)?,
                        recording: reader.u32()?,
                    })
                })?,
            },
            tag::NEXT_SUBPASS => Self::NextSubpass {
                subpass_contents: reader.u32()?,
                fragment_density_offsets: get_fragment_density_offsets(reader)?,
            },
            tag::RESOLVE_IMAGE => Self::ResolveImage {
                source: get_object(reader)?,
                destination: get_object(reader)?,
                source_layout: reader.u32()?,
                destination_layout: reader.u32()?,
                resolve2: reader.bool()?,
                mode: match reader.bool()? {
                    true => Some(ResolveImageMode {
                        flags: reader.u32()?,
                        resolve: reader.u32()?,
                        stencil: reader.u32()?,
                    }),
                    false => None,
                },
                regions: get_vec(reader, get_image_resolve)?,
            },
            tag::FILL_BUFFER => Self::FillBuffer {
                buffer: get_object(reader)?,
                offset: reader.u64()?,
                size: reader.u64()?,
                data: reader.u32()?,
            },
            tag::UPDATE_BUFFER => Self::UpdateBuffer {
                buffer: get_object(reader)?,
                offset: reader.u64()?,
                data: get_bytes(reader)?,
            },
            tag::DRAW_INDIRECT_COUNT => Self::DrawIndirectCount {
                buffer: get_object(reader)?,
                offset: reader.u64()?,
                count_buffer: get_object(reader)?,
                count_offset: reader.u64()?,
                max_draw_count: reader.u32()?,
                stride: reader.u64()?,
                indexed: reader.bool()?,
                address_flags: reader.u32()?,
                count_address_flags: reader.u32()?,
            },
            tag::SET_DYNAMIC => Self::SetDynamic(DynamicState::decode(reader)?),
            tag::CLEAR_ATTACHMENTS => Self::ClearAttachments {
                attachments: get_vec(reader, get_clear_attachment)?,
                rects: get_vec(reader, get_clear_rect)?,
            },
            tag::DRAW_MESH_TASKS => Self::DrawMeshTasks {
                group_count_x: reader.u32()?,
                group_count_y: reader.u32()?,
                group_count_z: reader.u32()?,
            },
            tag::DRAW_MESH_TASKS_INDIRECT => Self::DrawMeshTasksIndirect {
                buffer: get_object(reader)?,
                offset: reader.u64()?,
                draw_count: reader.u32()?,
                stride: reader.u64()?,
                address_flags: reader.u32()?,
            },
            tag::DRAW_MESH_TASKS_NV => Self::DrawMeshTasksNv {
                task_count: reader.u32()?,
                first_task: reader.u32()?,
            },
            tag::DRAW_MESH_TASKS_INDIRECT_COUNT => Self::DrawMeshTasksIndirectCount {
                buffer: get_object(reader)?,
                offset: reader.u64()?,
                count_buffer: get_object(reader)?,
                count_offset: reader.u64()?,
                max_draw_count: reader.u32()?,
                stride: reader.u64()?,
                address_flags: reader.u32()?,
                count_address_flags: reader.u32()?,
            },
            tag::DRAW_INDIRECT_BYTE_COUNT => Self::DrawIndirectByteCount {
                instance_count: reader.u32()?,
                first_instance: reader.u32()?,
                counter: get_object(reader)?,
                counter_offset: reader.u64()?,
                counter_value_offset: reader.u32()?,
                vertex_stride: reader.u32()?,
                address_flags: reader.u32()?,
            },
            tag::BIND_TRANSFORM_FEEDBACK_BUFFERS => Self::BindTransformFeedbackBuffers {
                first_binding: reader.u32()?,
                buffers: get_vec(reader, |reader| {
                    Ok(TransformFeedbackBuffer {
                        buffer: get_object(reader)?,
                        offset: reader.u64()?,
                        size: get_option_u64(reader)?,
                        address_flags: reader.u32()?,
                    })
                })?,
            },
            tag::BEGIN_TRANSFORM_FEEDBACK => Self::BeginTransformFeedback {
                first_counter: reader.u32()?,
                counters: get_transform_feedback_counters(reader)?,
            },
            tag::END_TRANSFORM_FEEDBACK => Self::EndTransformFeedback {
                first_counter: reader.u32()?,
                counters: get_transform_feedback_counters(reader)?,
            },
            tag::BIND_SHADING_RATE_IMAGE => Self::BindShadingRateImage {
                view: get_object(reader)?,
                layout: reader.u32()?,
            },
            tag::DISPATCH_BASE => Self::DispatchBase {
                base_x: reader.u32()?,
                base_y: reader.u32()?,
                base_z: reader.u32()?,
                group_count_x: reader.u32()?,
                group_count_y: reader.u32()?,
                group_count_z: reader.u32()?,
            },
            tag::TRACE_RAYS => Self::TraceRays {
                raygen: get_sbt_region(reader)?,
                miss: get_sbt_region(reader)?,
                hit: get_sbt_region(reader)?,
                callable: get_sbt_region(reader)?,
                width: reader.u32()?,
                height: reader.u32()?,
                depth: reader.u32()?,
            },
            tag::TRACE_RAYS_NV => Self::TraceRaysNv {
                raygen: get_sbt_region(reader)?,
                miss: get_sbt_region(reader)?,
                hit: get_sbt_region(reader)?,
                callable: get_sbt_region(reader)?,
                width: reader.u32()?,
                height: reader.u32()?,
                depth: reader.u32()?,
            },
            tag::TRACE_RAYS_INDIRECT => Self::TraceRaysIndirect {
                raygen: get_sbt_region(reader)?,
                miss: get_sbt_region(reader)?,
                hit: get_sbt_region(reader)?,
                callable: get_sbt_region(reader)?,
                dispatch: get_buffer_slice(reader)?,
            },
            tag::TRACE_RAYS_INDIRECT2 => Self::TraceRaysIndirect2 {
                dispatch: get_buffer_slice(reader)?,
            },
            tag::PUSH_DESCRIPTOR_SET => Self::PushDescriptorSet {
                bind_point: reader.u32()?,
                layout: get_object(reader)?,
                set: reader.u32()?,
                bindings: get_vec(
                    reader,
                    crate::vulkan::object::DescriptorBindingContent::decode,
                )?,
            },
            tag::RESET_QUERY_POOL => Self::ResetQueryPool {
                pool: get_object(reader)?,
                first: reader.u32()?,
                count: reader.u32()?,
            },
            tag::BIND_RESOURCE_HEAP => Self::BindResourceHeap {
                buffer: get_object(reader)?,
                offset: reader.u64()?,
                size: reader.u64()?,
                reserved_offset: reader.u64()?,
                reserved_size: reader.u64()?,
            },
            tag::BIND_SAMPLER_HEAP => Self::BindSamplerHeap {
                buffer: get_object(reader)?,
                offset: reader.u64()?,
                size: reader.u64()?,
                reserved_offset: reader.u64()?,
                reserved_size: reader.u64()?,
            },
            tag::PUSH_DATA => Self::PushData {
                offset: reader.u32()?,
                data: get_bytes(reader)?,
                bank: reader.u32()?,
            },
            tag::BEGIN_QUERY => Self::BeginQuery {
                pool: get_object(reader)?,
                query: reader.u32()?,
                flags: reader.u32()?,
                index: reader.u32()?,
            },
            tag::END_QUERY => Self::EndQuery {
                pool: get_object(reader)?,
                query: reader.u32()?,
                index: reader.u32()?,
            },
            tag::WRITE_TIMESTAMP => Self::WriteTimestamp {
                stage: reader.u64()?,
                pool: get_object(reader)?,
                query: reader.u32()?,
                sync2: reader.u8()? != 0,
            },
            tag::COPY_QUERY_POOL_RESULTS => Self::CopyQueryPoolResults {
                pool: get_object(reader)?,
                first: reader.u32()?,
                count: reader.u32()?,
                destination: get_object(reader)?,
                offset: reader.u64()?,
                stride: reader.u64()?,
                flags: reader.u32()?,
            },
            tag::SET_EVENT => {
                let event = get_object(reader)?;
                let sync2 = reader.bool()?;
                let dependency = match reader.bool()? {
                    true => Some(get_dependency(reader)?),
                    false => None,
                };
                Self::SetEvent {
                    event,
                    dependency,
                    sync2,
                }
            }
            tag::RESET_EVENT => Self::ResetEvent {
                event: get_object(reader)?,
                stage: reader.u64()?,
                sync2: reader.bool()?,
            },
            tag::WAIT_EVENTS => Self::WaitEvents {
                sync2: reader.bool()?,
                events: get_vec(reader, get_object)?,
                dependencies: get_vec(reader, get_dependency)?,
            },
            tag::CONDITIONAL_RENDERING_BEGIN => Self::ConditionalRenderingBegin {
                buffer: get_object(reader)?,
                offset: reader.u64()?,
                flags: reader.u32()?,
                address_flags: reader.u32()?,
            },
            tag::CONDITIONAL_RENDERING_END => Self::ConditionalRenderingEnd,
            51 => {
                let instances = reader.u32()?;
                let first_instance = reader.u32()?;
                let count = reader.count()?;
                let mut draws = Vec::with_capacity(count.min(64));
                for _ in 0..count {
                    draws.push(MultiDraw {
                        first: reader.u32()?,
                        count: reader.u32()?,
                    });
                }
                Self::DrawMulti {
                    draws,
                    instances,
                    first_instance,
                }
            }
            52 => {
                let instances = reader.u32()?;
                let first_instance = reader.u32()?;
                let vertex_offset = if reader.bool()? {
                    Some(reader.i32()?)
                } else {
                    None
                };
                let count = reader.count()?;
                let mut draws = Vec::with_capacity(count.min(64));
                for _ in 0..count {
                    draws.push(MultiDrawIndexed {
                        first_index: reader.u32()?,
                        index_count: reader.u32()?,
                        vertex_offset: reader.i32()?,
                    });
                }
                Self::DrawMultiIndexed {
                    draws,
                    instances,
                    first_instance,
                    vertex_offset,
                }
            }
            tag::WRITE_BUFFER_MARKER => Self::WriteBufferMarker {
                stage: reader.u32()?,
                buffer: read_object(reader)?,
                offset: reader.u64()?,
                marker: reader.u32()?,
            },
            tag::WRITE_BUFFER_MARKER2 => Self::WriteBufferMarker2 {
                stage: reader.u64()?,
                buffer: read_object(reader)?,
                offset: reader.u64()?,
                marker: reader.u32()?,
            },
            tag::BUILD_ACCELERATION_STRUCTURES => Self::BuildAccelerationStructures {
                builds: get_vec(reader, get_build)?,
            },
            tag::COPY_ACCELERATION_STRUCTURE => Self::CopyAccelerationStructure {
                source: get_object(reader)?,
                destination: get_object(reader)?,
                mode: reader.u32()?,
            },
            tag::BUILD_MICROMAPS => Self::BuildMicromaps {
                builds: get_vec(reader, get_micromap_build)?,
            },
            tag::COPY_MICROMAP => Self::CopyMicromap {
                source: get_object(reader)?,
                destination: get_object(reader)?,
                mode: reader.u32()?,
            },
            tag::COPY_MICROMAP_TO_MEMORY => Self::CopyMicromapToMemory {
                source: get_object(reader)?,
                destination: get_buffer_slice(reader)?,
                mode: reader.u32()?,
            },
            tag::COPY_MEMORY_TO_MICROMAP => Self::CopyMemoryToMicromap {
                source: get_buffer_slice(reader)?,
                destination: get_object(reader)?,
                mode: reader.u32()?,
            },
            tag::WRITE_MICROMAPS_PROPERTIES => Self::WriteMicromapsProperties {
                micromaps: get_vec(reader, get_object)?,
                query_type: reader.u32()?,
                pool: get_object(reader)?,
                first: reader.u32()?,
            },
            tag::BIND_DESCRIPTOR_BUFFERS => Self::BindDescriptorBuffers {
                buffers: get_vec(reader, |reader| {
                    Ok(DescriptorBufferBinding {
                        buffer: get_object(reader)?,
                        offset: reader.u64()?,
                        usage: reader.u32()?,
                    })
                })?,
            },
            tag::SET_DESCRIPTOR_BUFFER_OFFSETS => Self::SetDescriptorBufferOffsets {
                bind_point: reader.u32()?,
                layout: get_object(reader)?,
                sets: get_vec(reader, |reader| {
                    Ok(DescriptorBufferSet {
                        set: reader.u32()?,
                        buffer: get_object(reader)?,
                        offset: reader.u64()?,
                        layout: get_object(reader)?,
                    })
                })?,
            },
            tag::BIND_DESCRIPTOR_BUFFER_EMBEDDED_SAMPLERS => {
                Self::BindDescriptorBufferEmbeddedSamplers {
                    bind_point: reader.u32()?,
                    layout: get_object(reader)?,
                    set: reader.u32()?,
                }
            }
            tag::SET_DEVICE_MASK => Self::SetDeviceMask {
                mask: reader.u32()?,
            },
            tag::BIND_SHADERS => Self::BindShaders {
                stages: get_vec(reader, |reader| Ok(reader.u32()?))?,
                shaders: get_vec(reader, read_object)?,
            },
            tag::UPDATE_PIPELINE_INDIRECT_BUFFER => Self::UpdatePipelineIndirectBuffer {
                pipeline: read_object(reader)?,
            },
            tag::BIND_PIPELINE_SHADER_GROUP => Self::BindPipelineShaderGroup {
                bind_point: reader.u32()?,
                pipeline: read_object(reader)?,
                group: reader.u32()?,
            },
            tag::SET_RAY_TRACING_PIPELINE_STACK_SIZE => Self::SetRayTracingPipelineStackSize {
                size: reader.u32()?,
            },
            tag::WRITE_ACCELERATION_STRUCTURES_PROPERTIES => {
                Self::WriteAccelerationStructuresProperties {
                    structures: get_vec(reader, get_object)?,
                    query_type: reader.u32()?,
                    pool: get_object(reader)?,
                    first: reader.u32()?,
                }
            }
            tag::COPY_MEMORY => Self::CopyMemory {
                regions: get_vec(reader, get_memory_copy)?,
            },
            tag::COPY_MEMORY_IMAGE => Self::CopyMemoryImage {
                image: get_object(reader)?,
                to_image: reader.bool()?,
                regions: get_vec(reader, get_memory_image_copy)?,
            },
            tag::FILL_MEMORY => Self::FillMemory {
                destination: get_buffer_slice(reader)?,
                size: reader.u64()?,
                data: reader.u32()?,
                flags: reader.u32()?,
            },
            tag::UPDATE_MEMORY => Self::UpdateMemory {
                destination: get_buffer_slice(reader)?,
                data: get_bytes(reader)?,
                flags: reader.u32()?,
            },
            tag::COPY_QUERY_POOL_RESULTS_MEMORY => Self::CopyQueryPoolResultsMemory {
                pool: get_object(reader)?,
                first: reader.u32()?,
                count: reader.u32()?,
                destination: get_buffer_slice(reader)?,
                stride: reader.u64()?,
                flags: reader.u32()?,
                address_flags: reader.u32()?,
            },
            tag::WRITE_MEMORY_MARKER => Self::WriteMemoryMarker {
                stage: reader.u64()?,
                destination: get_buffer_slice(reader)?,
                marker: reader.u32()?,
                flags: reader.u32()?,
            },
            tag::COPY_ACCELERATION_STRUCTURE_TO_MEMORY => Self::CopyAccelerationStructureToMemory {
                source: get_object(reader)?,
                destination: get_buffer_slice(reader)?,
                mode: reader.u32()?,
            },
            tag::COPY_MEMORY_TO_ACCELERATION_STRUCTURE => Self::CopyMemoryToAccelerationStructure {
                source: get_buffer_slice(reader)?,
                destination: get_object(reader)?,
                mode: reader.u32()?,
            },
            tag::EXECUTE_GENERATED_COMMANDS => Self::ExecuteGeneratedCommands {
                info: GeneratedCommandsInfo::decode(reader)?,
            },
            tag::CONVERT_COOPERATIVE_VECTOR_MATRIX => Self::ConvertCooperativeVectorMatrix {
                conversions: get_vec(reader, get_cooperative_vector_conversion)?,
            },
            tag::OPTICAL_FLOW_EXECUTE => Self::OpticalFlowExecute {
                session: get_object(reader)?,
                flags: reader.u32()?,
                regions: get_vec(reader, get_rect)?,
            },
            tag::COPY_MEMORY_INDIRECT => Self::CopyMemoryIndirect {
                commands: get_buffer_slice(reader)?,
                copy_count: reader.u32()?,
                stride: reader.u64()?,
                source_flags: reader.u32()?,
                destination_flags: reader.u32()?,
                range_size: get_optional_u64(reader)?,
            },
            tag::COPY_MEMORY_TO_IMAGE_INDIRECT => Self::CopyMemoryToImageIndirect {
                commands: get_buffer_slice(reader)?,
                copy_count: reader.u32()?,
                stride: reader.u64()?,
                source_flags: reader.u32()?,
                range_size: get_optional_u64(reader)?,
                image: get_object(reader)?,
                image_layout: reader.u32()?,
                subresources: get_vec(reader, get_layers)?,
            },
            tag::DECOMPRESS_MEMORY => Self::DecompressMemory {
                regions: get_vec(reader, get_memory_decompression_region)?,
            },
            tag::DECOMPRESS_MEMORY_INDIRECT => Self::DecompressMemoryIndirect {
                commands: get_buffer_slice(reader)?,
                count: get_buffer_slice(reader)?,
                stride: reader.u32()?,
                method: get_optional_u64(reader)?,
                max_count: get_optional_u32(reader)?,
            },
            tag::SET_PERFORMANCE_MARKER_INTEL => Self::SetPerformanceMarkerIntel {
                marker: reader.u64()?,
            },
            tag::SET_PERFORMANCE_OVERRIDE_INTEL => Self::SetPerformanceOverrideIntel {
                ty: reader.u32()?,
                enable: reader.bool()?,
                parameter: reader.u64()?,
            },
            tag::SET_PERFORMANCE_STREAM_MARKER_INTEL => Self::SetPerformanceStreamMarkerIntel {
                marker: reader.u32()?,
            },
            tag::SET_CHECKPOINT => Self::SetCheckpoint {
                marker: reader.u64()?,
            },
            tag::BIND_INVOCATION_MASK => Self::BindInvocationMask {
                view: get_object(reader)?,
                layout: reader.u32()?,
            },
            tag::DRAW_CLUSTER => Self::DrawCluster {
                group_count: [reader.u32()?, reader.u32()?, reader.u32()?],
            },
            tag::DRAW_CLUSTER_INDIRECT => Self::DrawClusterIndirect {
                buffer: get_object(reader)?,
                offset: reader.u64()?,
            },
            tag::SUBPASS_SHADING => Self::SubpassShading,
            tag::BEGIN_PER_TILE_EXECUTION => Self::BeginPerTileExecution,
            tag::END_PER_TILE_EXECUTION => Self::EndPerTileExecution,
            tag::DISPATCH_TILE => Self::DispatchTile,
            tag::BIND_TILE_MEMORY => Self::BindTileMemory {
                memory: get_option_u32(reader)?.map(|raw| {
                    let id = ObjectId::from_raw(raw);
                    note_object(id);
                    id
                }),
            },
            tag::BUILD_CLUSTER_ACCELERATION_STRUCTURE => Self::BuildClusterAccelerationStructure {
                build: crate::vulkan::acceleration::get_cluster_build(reader)?,
            },
            tag::BUILD_PARTITIONED_ACCELERATION_STRUCTURES => {
                Self::BuildPartitionedAccelerationStructures {
                    build: crate::vulkan::acceleration::get_partitioned_build(reader)?,
                }
            }
            tag::CUDA_LAUNCH_KERNEL => Self::CudaLaunchKernel {
                function: get_object(reader)?,
                grid: [reader.u32()?, reader.u32()?, reader.u32()?],
                block: [reader.u32()?, reader.u32()?, reader.u32()?],
                shared_mem_bytes: reader.u32()?,
                params: get_vec(reader, get_bytes)?,
                extras: get_cuda_extras(reader)?,
                resources: get_vec(reader, get_object)?,
            },
            tag::CU_LAUNCH_KERNEL => Self::CuLaunchKernel {
                function: get_object(reader)?,
                grid: [reader.u32()?, reader.u32()?, reader.u32()?],
                block: [reader.u32()?, reader.u32()?, reader.u32()?],
                shared_mem_bytes: reader.u32()?,
                params: get_vec(reader, get_bytes)?,
                extras: get_cuda_extras(reader)?,
                resources: get_vec(reader, get_object)?,
            },
            tag::COPY_TENSOR => Self::CopyTensor {
                source: get_object(reader)?,
                destination: get_object(reader)?,
                regions: get_vec(reader, get_tensor_copy)?,
            },
            tag::DATA_GRAPH_DISPATCH => Self::DataGraphDispatch {
                session: get_object(reader)?,
                flags: reader.u64()?,
                optical_flow: reader
                    .bool()?
                    .then(|| crate::vulkan::DataGraphOpticalFlowDispatch::decode(reader))
                    .transpose()?,
            },
            tag::INITIALIZE_GRAPH_SCRATCH_MEMORY => Self::InitializeGraphScratchMemory {
                pipeline: get_object(reader)?,
                scratch: get_buffer_slice(reader)?,
                scratch_size: reader.u64()?,
            },
            tag::DISPATCH_GRAPH => Self::DispatchGraph {
                scratch: get_buffer_slice(reader)?,
                scratch_size: reader.u64()?,
                infos: get_vec(reader, crate::vulkan::GraphDispatchInfo::decode)?,
            },
            tag::DISPATCH_GRAPH_INDIRECT => Self::DispatchGraphIndirect {
                scratch: get_buffer_slice(reader)?,
                scratch_size: reader.u64()?,
                count: reader.u32()?,
                infos: get_buffer_slice(reader)?,
                stride: reader.u64()?,
            },
            tag::DISPATCH_GRAPH_INDIRECT_COUNT => Self::DispatchGraphIndirectCount {
                scratch: get_buffer_slice(reader)?,
                scratch_size: reader.u64()?,
                count_info: get_buffer_slice(reader)?,
            },
            tag::BEGIN_VIDEO_CODING => Self::BeginVideoCoding {
                info: VideoBeginCoding::decode_body(reader)?,
            },
            tag::CONTROL_VIDEO_CODING => Self::ControlVideoCoding {
                info: VideoCodingControl::decode_body(reader)?,
            },
            tag::DECODE_VIDEO => Self::DecodeVideo {
                info: VideoDecode::decode_body(reader)?,
            },
            tag::ENCODE_VIDEO => Self::EncodeVideo {
                info: VideoEncode::decode_body(reader)?,
            },
            tag::END_VIDEO_CODING => Self::EndVideoCoding {
                flags: reader.u32()?,
            },
            tag::BEGIN_GPA_SESSION => Self::BeginGpaSession {
                session: get_object(reader)?,
            },
            tag::END_GPA_SESSION => Self::EndGpaSession {
                session: get_object(reader)?,
            },
            tag::BEGIN_GPA_SAMPLE => Self::BeginGpaSample {
                session: get_object(reader)?,
                info: GpaSampleBeginInfo::decode(reader)?,
                sample_id: reader.u32()?,
            },
            tag::END_GPA_SAMPLE => Self::EndGpaSample {
                session: get_object(reader)?,
                sample_id: reader.u32()?,
            },
            tag::COPY_GPA_SESSION_RESULTS => Self::CopyGpaSessionResults {
                session: get_object(reader)?,
            },
            value => {
                return Err(Error::UnknownTag {
                    kind: "command",
                    value: u32::from(value),
                });
            }
        })
    }
}

fn write_density_offsets(
    formatter: &mut std::fmt::Formatter<'_>,
    offsets: &[Offset2D],
) -> std::fmt::Result {
    if offsets.is_empty() {
        return Ok(());
    }
    write!(formatter, " offsets=")?;
    for (index, offset) in offsets.iter().enumerate() {
        if index > 0 {
            formatter.write_str(";")?;
        }
        write!(formatter, "{},{}", offset.x, offset.y)?;
    }
    Ok(())
}

impl std::fmt::Display for Command {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::BeginRenderPass {
                framebuffer,
                render_pass,
                render_area,
                attachments,
                device_group,
                ..
            } => {
                write!(
                    formatter,
                    "BeginRenderPass(#{framebuffer}, #{render_pass}, {}x{} at {},{})",
                    render_area.extent[0],
                    render_area.extent[1],
                    render_area.offset[0],
                    render_area.offset[1]
                )?;
                if !attachments.is_empty() {
                    write!(formatter, " with {} attachment views", attachments.len())?;
                }
                if let Some(group) = device_group {
                    write!(formatter, " deviceMask={:#x}", group.device_mask)?;
                }
                Ok(())
            }
            Self::NextSubpass {
                subpass_contents,
                fragment_density_offsets,
            } => {
                write!(formatter, "NextSubpass({subpass_contents})")?;
                write_density_offsets(formatter, fragment_density_offsets)
            }
            Self::EndRenderPass {
                fragment_density_offsets,
            } => {
                formatter.write_str("EndRenderPass")?;
                write_density_offsets(formatter, fragment_density_offsets)
            }
            Self::BeginRendering {
                area,
                colors,
                depth,
                stencil,
                multisampled_render_to_single_sampled,
                device_group,
                ..
            } => {
                write!(
                    formatter,
                    "BeginRendering({}x{} at {},{}, {} color, depth {}, stencil {})",
                    area.extent[0],
                    area.extent[1],
                    area.offset[0],
                    area.offset[1],
                    colors.len(),
                    depth.is_some(),
                    stencil.is_some()
                )?;
                if let Some(samples) = multisampled_render_to_single_sampled {
                    write!(
                        formatter,
                        " msaaToSingle enabled={} samples={}",
                        samples.enabled, samples.rasterization_samples
                    )?;
                }
                if let Some(group) = device_group {
                    write!(formatter, " deviceMask={:#x}", group.device_mask)?;
                }
                Ok(())
            }
            Self::EndRendering {
                fragment_density_offsets,
            } => {
                formatter.write_str("EndRendering")?;
                write_density_offsets(formatter, fragment_density_offsets)
            }
            Self::BeginCustomResolve => formatter.write_str("BeginCustomResolve"),
            Self::BeginShaderInstrumentation { instrumentation } => {
                write!(formatter, "BeginShaderInstrumentation(#{instrumentation})")
            }
            Self::EndShaderInstrumentation => formatter.write_str("EndShaderInstrumentation"),
            Self::BindPipeline {
                bind_point,
                pipeline,
            } => write!(formatter, "BindPipeline({bind_point}, #{pipeline})"),
            Self::BindDescriptorSets {
                bind_point,
                layout,
                first_set,
                sets,
                dynamic_offsets,
            } => write!(
                formatter,
                "BindDescriptorSets({bind_point}, #{layout}, {first_set}, {:?}, {} offsets)",
                sets.iter().map(|set| set.raw()).collect::<Vec<_>>(),
                dynamic_offsets.len()
            ),
            Self::BindVertexBuffers {
                first_binding,
                buffers,
            } => write!(
                formatter,
                "BindVertexBuffers({first_binding}, {})",
                buffers
                    .iter()
                    .enumerate()
                    .map(|(index, binding)| format!(
                        "{}:#{}@{}{}{}{}",
                        first_binding + index as u32,
                        binding.buffer,
                        binding.offset,
                        binding
                            .size
                            .map(|size| format!(" size={size}"))
                            .unwrap_or_default(),
                        binding
                            .stride
                            .map(|stride| format!(" stride={stride}"))
                            .unwrap_or_default(),
                        address_flags_suffix(binding.address_flags)
                    ))
                    .collect::<Vec<_>>()
                    .join(" ")
            ),
            Self::BindIndexBuffer {
                buffer,
                offset,
                index_type,
                size,
                address_flags,
            } => write!(
                formatter,
                "BindIndexBuffer(#{buffer}, {offset}, {index_type}, {size:?}{})",
                address_flags_suffix(*address_flags)
            ),
            Self::PushConstants {
                layout,
                stages,
                offset,
                bank,
                data,
            } => write!(
                formatter,
                "PushConstants(#{layout}, {stages:#x}, {offset}, bank {bank}, {} bytes)",
                data.len()
            ),
            Self::SetViewport {
                first,
                viewports,
                counted,
            } => write!(
                formatter,
                "SetViewport({first}, {} viewports, counted {counted})",
                viewports.len()
            ),
            Self::SetScissor {
                first,
                scissors,
                counted,
            } => write!(
                formatter,
                "SetScissor({first}, {} scissors, counted {counted})",
                scissors.len()
            ),
            Self::Draw {
                vertex_count,
                instance_count,
                first_vertex,
                first_instance,
            } => write!(
                formatter,
                "Draw({vertex_count} vertices, {instance_count} instances, first {first_vertex}, base {first_instance})"
            ),
            Self::DrawIndexed {
                index_count,
                instance_count,
                first_index,
                vertex_offset,
                first_instance,
            } => write!(
                formatter,
                "DrawIndexed({index_count} indices, {instance_count} instances, first {first_index}, vertex {vertex_offset}, base {first_instance})"
            ),
            Self::DrawIndirect {
                buffer,
                offset,
                draw_count,
                stride,
                indexed,
                address_flags,
            } => write!(
                formatter,
                "DrawIndirect(#{buffer}, {offset}, {draw_count} draws, stride {stride}, indexed {indexed}{})",
                address_flags_suffix(*address_flags)
            ),
            Self::DrawIndirectCount {
                buffer,
                offset,
                count_buffer,
                count_offset,
                max_draw_count,
                stride,
                indexed,
                address_flags,
                count_address_flags,
            } => write!(
                formatter,
                "DrawIndirectCount(#{buffer}, {offset}, #{count_buffer} + {count_offset}, max {max_draw_count}, stride {stride}, indexed {indexed}{}{})",
                address_flags_suffix(*address_flags),
                address_flags_suffix(*count_address_flags)
            ),
            Self::Dispatch { x, y, z } => write!(formatter, "Dispatch({x}, {y}, {z})"),
            Self::DispatchIndirect {
                buffer,
                offset,
                address_flags,
            } => {
                write!(
                    formatter,
                    "DispatchIndirect(#{buffer}, {offset}{})",
                    address_flags_suffix(*address_flags)
                )
            }
            Self::DispatchBase {
                base_x,
                base_y,
                base_z,
                group_count_x,
                group_count_y,
                group_count_z,
            } => write!(
                formatter,
                "DispatchBase({base_x}, {base_y}, {base_z}, {group_count_x}, {group_count_y}, {group_count_z})"
            ),
            Self::DrawIndirectByteCount {
                instance_count,
                first_instance,
                counter,
                counter_offset,
                counter_value_offset,
                vertex_stride,
                address_flags,
            } => write!(
                formatter,
                "DrawIndirectByteCount({instance_count} instances from {first_instance}, #{counter} + {counter_offset} - {counter_value_offset}, stride {vertex_stride}{})",
                address_flags_suffix(*address_flags)
            ),
            Self::BindTransformFeedbackBuffers {
                first_binding,
                buffers,
            } => write!(
                formatter,
                "BindTransformFeedbackBuffers({first_binding}, {})",
                buffers
                    .iter()
                    .enumerate()
                    .map(|(index, binding)| format!(
                        "{}:#{}@{}{}{}",
                        first_binding.saturating_add(index as u32),
                        binding.buffer,
                        binding.offset,
                        match binding.size {
                            Some(size) => format!("+{size}"),
                            None => String::new(),
                        },
                        address_flags_suffix(binding.address_flags)
                    ))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            Self::BeginTransformFeedback {
                first_counter,
                counters,
            } => write!(
                formatter,
                "BeginTransformFeedback({first_counter}, {})",
                transform_feedback_counters(counters)
            ),
            Self::EndTransformFeedback {
                first_counter,
                counters,
            } => write!(
                formatter,
                "EndTransformFeedback({first_counter}, {})",
                transform_feedback_counters(counters)
            ),
            Self::CopyBuffer {
                source,
                destination,
                regions,
            } => write!(
                formatter,
                "CopyBuffer(#{source}, #{destination}, {} regions)",
                regions.len()
            ),
            Self::CopyBufferImage {
                buffer,
                image,
                to_image,
                regions,
                ..
            } => write!(
                formatter,
                "CopyBufferImage(#{buffer}, #{image}, to image {to_image}, {} regions)",
                regions.len()
            ),
            Self::CopyImage {
                source,
                destination,
                regions,
                ..
            } => write!(
                formatter,
                "CopyImage(#{source}, #{destination}, {} regions)",
                regions.len()
            ),
            Self::BlitImage {
                source,
                destination,
                filter,
                regions,
                ..
            } => write!(
                formatter,
                "BlitImage(#{source}, #{destination}, filter {filter}, {} regions)",
                regions.len()
            ),
            Self::ResolveImage {
                source,
                destination,
                regions,
                ..
            } => write!(
                formatter,
                "ResolveImage(#{source}, #{destination}, {} regions)",
                regions.len()
            ),
            Self::ClearColorImage {
                image,
                value,
                ranges,
                ..
            } => write!(
                formatter,
                "ClearColorImage(#{image}, {value:?}, {} ranges)",
                ranges.len()
            ),
            Self::ClearDepthStencilImage {
                image,
                depth,
                stencil,
                ranges,
                ..
            } => write!(
                formatter,
                "ClearDepthStencilImage(#{image}, depth {depth}, stencil {stencil}, {} ranges)",
                ranges.len()
            ),
            Self::FillBuffer {
                buffer,
                offset,
                size,
                data,
            } => write!(
                formatter,
                "FillBuffer(#{buffer}, {offset}, {size}, {data:#x})"
            ),
            Self::UpdateBuffer {
                buffer,
                offset,
                data,
            } => write!(
                formatter,
                "UpdateBuffer(#{buffer}, {offset}, {} bytes)",
                data.len()
            ),
            Self::Barrier {
                memory_barriers,
                buffer_barriers,
                image_barriers,
                tensor_barriers,
                ..
            } => write!(
                formatter,
                "PipelineBarrier({} buffers, {} images, {} memory, {} tensors)",
                buffer_barriers.len(),
                image_barriers.len(),
                memory_barriers.len(),
                tensor_barriers.len()
            ),
            Self::MarkerBegin { name, .. } => write!(formatter, "MarkerBegin({name})"),
            Self::MarkerEnd => formatter.write_str("MarkerEnd"),
            Self::InsertLabel { name } => write!(formatter, "InsertLabel({name})"),
            Self::ExecuteCommands { command_buffers } => write!(
                formatter,
                "ExecuteCommands({} command buffers)",
                command_buffers.len()
            ),
            Self::SetDynamic(state) => write!(formatter, "SetDynamic({})", state.kind().name()),
            Self::ClearAttachments { attachments, rects } => write!(
                formatter,
                "ClearAttachments({} attachments, {} rects)",
                attachments.len(),
                rects.len()
            ),
            Self::DrawMeshTasks {
                group_count_x,
                group_count_y,
                group_count_z,
            } => write!(
                formatter,
                "DrawMeshTasks({group_count_x}, {group_count_y}, {group_count_z})"
            ),
            Self::DrawMeshTasksNv {
                task_count,
                first_task,
            } => write!(
                formatter,
                "DrawMeshTasksNv({task_count}, first {first_task})"
            ),
            Self::DrawMeshTasksIndirect {
                buffer,
                offset,
                draw_count,
                stride,
                address_flags,
            } => write!(
                formatter,
                "DrawMeshTasksIndirect(#{buffer}, {offset}, {draw_count}, stride {stride}{})",
                address_flags_suffix(*address_flags)
            ),
            Self::DrawMeshTasksIndirectCount {
                buffer,
                offset,
                count_buffer,
                count_offset,
                max_draw_count,
                stride,
                address_flags,
                count_address_flags,
            } => write!(
                formatter,
                "DrawMeshTasksIndirectCount(#{buffer}, {offset}, #{count_buffer} + {count_offset}, max {max_draw_count}, stride {stride}{}{})",
                address_flags_suffix(*address_flags),
                address_flags_suffix(*count_address_flags)
            ),
            Self::TraceRays {
                width,
                height,
                depth,
                raygen,
                ..
            }
            | Self::TraceRaysNv {
                width,
                height,
                depth,
                raygen,
                ..
            } => write!(
                formatter,
                "TraceRays({width}, {height}, {depth}, raygen #{})",
                raygen.buffer
            ),
            Self::TraceRaysIndirect {
                dispatch, raygen, ..
            } => write!(
                formatter,
                "TraceRaysIndirect(#{}, +{}, raygen #{})",
                dispatch.buffer, dispatch.offset, raygen.buffer
            ),
            Self::TraceRaysIndirect2 { dispatch } => write!(
                formatter,
                "TraceRaysIndirect2(#{}, +{})",
                dispatch.buffer, dispatch.offset
            ),
            Self::BuildAccelerationStructures { builds } => {
                write!(formatter, "BuildAccelerationStructures(")?;
                for (index, build) in builds.iter().enumerate() {
                    if index > 0 {
                        write!(formatter, ", ")?;
                    }
                    write!(formatter, "#{}", build.destination)?;
                }
                write!(formatter, ")")
            }
            Self::CopyAccelerationStructure {
                source,
                destination,
                mode,
            } => write!(
                formatter,
                "CopyAccelerationStructure(#{source} to #{destination}, {})",
                crate::vulkan::names::acceleration_structure_copy_mode(*mode).unwrap_or("unknown")
            ),
            Self::BuildMicromaps { builds } => {
                write!(formatter, "BuildMicromaps({} builds)", builds.len())
            }
            Self::CopyMicromap {
                source,
                destination,
                mode,
            } => write!(
                formatter,
                "CopyMicromap(#{source} to #{destination}, mode {mode})"
            ),
            Self::CopyMicromapToMemory {
                source,
                destination,
                mode,
            } => write!(
                formatter,
                "CopyMicromapToMemory(#{source} to #{} +{}, mode {mode})",
                destination.buffer, destination.offset
            ),
            Self::CopyMemoryToMicromap {
                source,
                destination,
                mode,
            } => write!(
                formatter,
                "CopyMemoryToMicromap(#{} +{} to #{destination}, mode {mode})",
                source.buffer, source.offset
            ),
            Self::WriteMicromapsProperties {
                micromaps,
                query_type,
                pool,
                first,
            } => write!(
                formatter,
                "WriteMicromapsProperties({} micromaps, type {query_type}, #{pool} from {first})",
                micromaps.len()
            ),
            Self::CopyAccelerationStructureToMemory {
                source,
                destination,
                mode,
            } => write!(
                formatter,
                "CopyAccelerationStructureToMemory(#{source} to #{} +{}, mode {mode})",
                destination.buffer, destination.offset
            ),
            Self::CopyMemoryToAccelerationStructure {
                source,
                destination,
                mode,
            } => write!(
                formatter,
                "CopyMemoryToAccelerationStructure(#{} +{} to #{destination}, mode {mode})",
                source.buffer, source.offset
            ),
            Self::PushDescriptorSet {
                bind_point,
                layout,
                set,
                bindings,
            } => write!(
                formatter,
                "PushDescriptorSet({bind_point}, #{layout}, {set}, {} bindings)",
                bindings.len()
            ),
            Self::ResetQueryPool { pool, first, count } => {
                write!(formatter, "ResetQueryPool(#{pool}, {first}, {count})")
            }
            Self::BindResourceHeap {
                buffer,
                offset,
                size,
                reserved_offset,
                reserved_size,
            } => write!(
                formatter,
                "BindResourceHeap(#{buffer}, {offset}, {size}, reserved {reserved_offset}..{})",
                reserved_offset.saturating_add(*reserved_size)
            ),
            Self::BindSamplerHeap {
                buffer,
                offset,
                size,
                reserved_offset,
                reserved_size,
            } => write!(
                formatter,
                "BindSamplerHeap(#{buffer}, {offset}, {size}, reserved {reserved_offset}..{})",
                reserved_offset.saturating_add(*reserved_size)
            ),
            Self::PushData { offset, bank, data } => {
                write!(
                    formatter,
                    "PushData({offset}, bank {bank}, {} bytes)",
                    data.len()
                )
            }
            Self::BeginQuery {
                pool,
                query,
                flags,
                index,
            } => write!(
                formatter,
                "BeginQuery(#{pool}, {query}, {flags:#x}, index {index})"
            ),
            Self::EndQuery { pool, query, index } => {
                write!(formatter, "EndQuery(#{pool}, {query}, index {index})")
            }
            Self::WriteTimestamp {
                stage,
                pool,
                query,
                sync2,
            } => write!(
                formatter,
                "WriteTimestamp(#{pool}, {query}, stage {stage:#x}, sync2 {sync2})"
            ),
            Self::CopyQueryPoolResults {
                pool,
                first,
                count,
                destination,
                offset,
                stride,
                flags,
            } => write!(
                formatter,
                "CopyQueryPoolResults(#{pool}, {first}, {count}, #{destination}, {offset}, stride {stride}, {flags:#x})"
            ),
            Self::SetEvent { event, sync2, .. } => {
                write!(formatter, "SetEvent(#{event}, sync2 {sync2})")
            }
            Self::ResetEvent { event, sync2, .. } => {
                write!(formatter, "ResetEvent(#{event}, sync2 {sync2})")
            }
            Self::WaitEvents {
                events,
                dependencies,
                sync2,
            } => write!(
                formatter,
                "WaitEvents({:?}, {} dependencies, sync2 {sync2})",
                events.iter().map(|event| event.raw()).collect::<Vec<_>>(),
                dependencies.len()
            ),
            Self::ConditionalRenderingBegin {
                buffer,
                offset,
                flags,
                address_flags,
            } => write!(
                formatter,
                "BeginConditionalRendering(#{buffer}, {offset}, {flags:#x}{})",
                address_flags_suffix(*address_flags)
            ),
            Self::ConditionalRenderingEnd => formatter.write_str("EndConditionalRendering"),
            Self::DrawMulti {
                draws,
                instances,
                first_instance,
            } => write!(
                formatter,
                "DrawMulti({} draws, {instances} instances, base {first_instance})",
                draws.len()
            ),
            Self::DrawMultiIndexed {
                draws,
                instances,
                first_instance,
                vertex_offset,
            } => write!(
                formatter,
                "DrawMultiIndexed({} draws, {instances} instances, base {first_instance}, vertex {vertex_offset:?})",
                draws.len()
            ),
            Self::WriteBufferMarker {
                stage,
                buffer,
                offset,
                marker,
            } => write!(
                formatter,
                "WriteBufferMarker({stage}, #{buffer}, {offset}, {marker:#x})"
            ),
            Self::WriteBufferMarker2 {
                stage,
                buffer,
                offset,
                marker,
            } => write!(
                formatter,
                "WriteBufferMarker2({stage:#x}, #{buffer}, {offset}, {marker:#x})"
            ),
            Self::BindDescriptorBuffers { buffers } => write!(
                formatter,
                "BindDescriptorBuffers({} buffers: {})",
                buffers.len(),
                buffers
                    .iter()
                    .map(|binding| format!("#{} +{}", binding.buffer, binding.offset))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            Self::SetDescriptorBufferOffsets {
                bind_point,
                layout,
                sets,
            } => write!(
                formatter,
                "SetDescriptorBufferOffsets({bind_point}, #{layout}, {} sets: {})",
                sets.len(),
                sets.iter()
                    .map(|set| format!(
                        "{}:#{} +{} as #{}",
                        set.set, set.buffer, set.offset, set.layout
                    ))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            Self::BindDescriptorBufferEmbeddedSamplers {
                bind_point,
                layout,
                set,
            } => write!(
                formatter,
                "BindDescriptorBufferEmbeddedSamplers({bind_point}, #{layout}, set {set})"
            ),
            Self::SetDeviceMask { mask } => write!(formatter, "SetDeviceMask({mask:#x})"),
            Self::BindShaders { stages, shaders } => write!(
                formatter,
                "BindShaders({})",
                stages
                    .iter()
                    .zip(shaders.iter())
                    .map(|(stage, shader)| {
                        if shader.is_none() {
                            format!("{stage:#x}:-")
                        } else {
                            format!("{stage:#x}=#{}", shader.raw())
                        }
                    })
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            Self::SetRayTracingPipelineStackSize { size } => {
                write!(formatter, "SetRayTracingPipelineStackSize({size})")
            }
            Self::UpdatePipelineIndirectBuffer { pipeline } => {
                write!(formatter, "UpdatePipelineIndirectBuffer(#{pipeline})")
            }
            Self::BindPipelineShaderGroup {
                bind_point,
                pipeline,
                group,
            } => {
                write!(
                    formatter,
                    "BindPipelineShaderGroup({bind_point}, #{pipeline}, {group})"
                )
            }
            Self::WriteAccelerationStructuresProperties {
                structures,
                query_type,
                pool,
                first,
            } => write!(
                formatter,
                "WriteAccelerationStructuresProperties({} structures, type {query_type}, #{pool} from {first})",
                structures.len()
            ),
            Self::CopyMemory { regions } => {
                write!(formatter, "CopyMemory({} regions)", regions.len())
            }
            Self::CopyMemoryImage {
                image,
                to_image,
                regions,
            } => write!(
                formatter,
                "CopyMemoryImage(#{image}, to image {to_image}, {} regions)",
                regions.len()
            ),
            Self::FillMemory {
                destination,
                size,
                data,
                flags,
            } => write!(
                formatter,
                "FillMemory(#{}, +{}, {size} bytes, {data:#x}{})",
                destination.buffer,
                destination.offset,
                address_flags_suffix(*flags)
            ),
            Self::UpdateMemory {
                destination,
                data,
                flags,
            } => write!(
                formatter,
                "UpdateMemory(#{}, +{}, {} bytes{})",
                destination.buffer,
                destination.offset,
                data.len(),
                address_flags_suffix(*flags)
            ),
            Self::CopyQueryPoolResultsMemory {
                pool,
                first,
                count,
                destination,
                stride,
                flags,
                address_flags,
            } => write!(
                formatter,
                "CopyQueryPoolResultsMemory(#{pool}, {first}, {count}, #{}, +{}, stride {stride}, {flags:#x}{})",
                destination.buffer,
                destination.offset,
                address_flags_suffix(*address_flags)
            ),
            Self::WriteMemoryMarker {
                stage,
                destination,
                marker,
                flags,
            } => write!(
                formatter,
                "WriteMemoryMarker({stage:#x}, #{}, +{}, {marker:#x}{})",
                destination.buffer,
                destination.offset,
                address_flags_suffix(*flags)
            ),
            Self::BindShadingRateImage { view, layout } => {
                write!(
                    formatter,
                    "BindShadingRateImage(view #{view}, layout {layout})"
                )
            }
            Self::ConvertCooperativeVectorMatrix { conversions } => write!(
                formatter,
                "ConvertCooperativeVectorMatrix({} conversions)",
                conversions.len()
            ),
            Self::OpticalFlowExecute {
                session,
                flags,
                regions,
            } => write!(
                formatter,
                "OpticalFlowExecute(#{session}, {} regions, flags {flags:#x})",
                regions.len()
            ),
            Self::CopyMemoryIndirect {
                copy_count,
                stride,
                source_flags,
                destination_flags,
                range_size,
                ..
            } => write!(
                formatter,
                "CopyMemoryIndirect({copy_count} copies, stride {stride}, flags {source_flags:#x}/{destination_flags:#x}, range {range_size:?})"
            ),
            Self::CopyMemoryToImageIndirect {
                copy_count,
                stride,
                source_flags,
                range_size,
                image,
                image_layout,
                subresources,
                ..
            } => write!(
                formatter,
                "CopyMemoryToImageIndirect(#{image}, layout {image_layout}, {copy_count} copies, stride {stride}, flags {source_flags:#x}, range {range_size:?}, {} subresources)",
                subresources.len()
            ),
            Self::DecompressMemory { regions } => {
                write!(formatter, "DecompressMemory({} regions)", regions.len())
            }
            Self::DecompressMemoryIndirect {
                stride,
                method,
                max_count,
                ..
            } => write!(
                formatter,
                "DecompressMemoryIndirect(stride {stride}, method {method:?}, max {max_count:?})"
            ),
            Self::SetPerformanceMarkerIntel { marker } => {
                write!(formatter, "SetPerformanceMarkerINTEL({marker:#x})")
            }
            Self::SetPerformanceOverrideIntel {
                ty,
                enable,
                parameter,
            } => write!(
                formatter,
                "SetPerformanceOverrideINTEL(type {ty}, enable {enable}, parameter {parameter:#x})"
            ),
            Self::SetPerformanceStreamMarkerIntel { marker } => {
                write!(formatter, "SetPerformanceStreamMarkerINTEL({marker:#x})")
            }
            Self::SetCheckpoint { marker } => {
                write!(formatter, "SetCheckpointNV({marker:#x})")
            }
            Self::BindInvocationMask { view, layout } => write!(
                formatter,
                "BindInvocationMaskHUAWEI(view #{view}, layout {layout})"
            ),
            Self::DrawCluster { group_count } => write!(
                formatter,
                "DrawClusterHUAWEI({} x {} x {})",
                group_count[0], group_count[1], group_count[2]
            ),
            Self::DrawClusterIndirect { buffer, offset } => {
                write!(formatter, "DrawClusterIndirectHUAWEI(#{buffer}, {offset})")
            }
            Self::SubpassShading => formatter.write_str("SubpassShadingHUAWEI"),
            Self::BeginPerTileExecution => formatter.write_str("BeginPerTileExecutionQCOM"),
            Self::EndPerTileExecution => formatter.write_str("EndPerTileExecutionQCOM"),
            Self::DispatchTile => formatter.write_str("DispatchTileQCOM"),
            Self::BindTileMemory { memory } => write!(
                formatter,
                "BindTileMemoryQCOM({})",
                memory
                    .map(|memory| format!("#{memory}"))
                    .unwrap_or_else(|| "unbind".to_owned())
            ),
            Self::BuildClusterAccelerationStructure { build } => write!(
                formatter,
                "BuildClusterAccelerationStructure({}, {}, count {}, {} ranges)",
                crate::vulkan::acceleration::cluster_op_type_name(build.op_type),
                crate::vulkan::acceleration::cluster_op_mode_name(build.op_mode),
                build.max_acceleration_structure_count,
                build.src_infos.size
            ),
            Self::BuildPartitionedAccelerationStructures { build } => write!(
                formatter,
                "BuildPartitionedAccelerationStructures({} instances, {} partitions, {} global)",
                build.instance_count,
                build.partition_count,
                build.max_instance_in_global_partition_count
            ),
            Self::CudaLaunchKernel {
                function,
                grid,
                block,
                params,
                extras,
                resources,
                ..
            } => {
                write!(
                    formatter,
                    "CudaLaunchKernel(#{function}, grid {}x{}x{}, block {}x{}x{}, {} params, {} buffers",
                    grid[0],
                    grid[1],
                    grid[2],
                    block[0],
                    block[1],
                    block[2],
                    params.len(),
                    resources.len()
                )?;
                if let Some(extras) = extras {
                    write!(formatter, ", extras {}", extras.params.len())?;
                }
                formatter.write_str(")")
            }
            Self::CuLaunchKernel {
                function,
                grid,
                block,
                params,
                extras,
                resources,
                ..
            } => {
                write!(
                    formatter,
                    "CuLaunchKernel(#{function}, grid {}x{}x{}, block {}x{}x{}, {} params, {} buffers",
                    grid[0],
                    grid[1],
                    grid[2],
                    block[0],
                    block[1],
                    block[2],
                    params.len(),
                    resources.len()
                )?;
                if let Some(extras) = extras {
                    write!(formatter, ", extras {}", extras.params.len())?;
                }
                formatter.write_str(")")
            }
            Self::CopyTensor {
                source,
                destination,
                regions,
            } => write!(
                formatter,
                "CopyTensor(#{source}, #{destination}, {} regions)",
                regions.len()
            ),
            Self::DataGraphDispatch {
                session,
                flags,
                optical_flow,
            } => {
                write!(formatter, "DataGraphDispatch(#{session}, flags {flags:#x}")?;
                if let Some(optical_flow) = optical_flow {
                    write!(
                        formatter,
                        ", optical flow flags {:#x} hint {}",
                        optical_flow.flags, optical_flow.mean_flow_l1_norm_hint
                    )?;
                }
                formatter.write_str(")")
            }
            Self::InitializeGraphScratchMemory {
                pipeline,
                scratch,
                scratch_size,
            } => write!(
                formatter,
                "InitializeGraphScratchMemory(#{pipeline}, #{}+{}, size {scratch_size})",
                scratch.buffer, scratch.offset
            ),
            Self::DispatchGraph {
                scratch,
                scratch_size,
                infos,
            } => write!(
                formatter,
                "DispatchGraph(#{}+{}, size {scratch_size}, {} infos)",
                scratch.buffer,
                scratch.offset,
                infos.len()
            ),
            Self::DispatchGraphIndirect {
                scratch,
                scratch_size,
                count,
                infos,
                stride,
            } => write!(
                formatter,
                "DispatchGraphIndirect(#{}+{}, size {scratch_size}, {count} infos at #{}+{} stride {stride})",
                scratch.buffer, scratch.offset, infos.buffer, infos.offset
            ),
            Self::DispatchGraphIndirectCount {
                scratch,
                scratch_size,
                count_info,
            } => write!(
                formatter,
                "DispatchGraphIndirectCount(#{}+{}, size {scratch_size}, count info #{}+{})",
                scratch.buffer, scratch.offset, count_info.buffer, count_info.offset
            ),
            Self::BeginVideoCoding { info } => write!(
                formatter,
                "BeginVideoCoding(#{}, {} refs, flags {:#x})",
                info.session,
                info.reference_slots.len(),
                info.flags
            ),
            Self::ControlVideoCoding { info } => {
                write!(formatter, "ControlVideoCoding(flags {:#x})", info.flags)
            }
            Self::DecodeVideo { info } => write!(
                formatter,
                "DecodeVideo(#{}+{}, range {}, {} refs, dst view #{})",
                info.src_buffer,
                info.src_buffer_offset,
                info.src_buffer_range,
                info.reference_slots.len(),
                info.dst_picture.image_view
            ),
            Self::EncodeVideo { info } => write!(
                formatter,
                "EncodeVideo(#{}+{}, range {}, {} refs, src view #{})",
                info.dst_buffer,
                info.dst_buffer_offset,
                info.dst_buffer_range,
                info.reference_slots.len(),
                info.src_picture.image_view
            ),
            Self::EndVideoCoding { flags } => {
                write!(formatter, "EndVideoCoding(flags {flags:#x})")
            }
            Self::BeginGpaSession { session } => {
                write!(formatter, "BeginGpaSession(#{session})")
            }
            Self::EndGpaSession { session } => write!(formatter, "EndGpaSession(#{session})"),
            Self::BeginGpaSample {
                session,
                info,
                sample_id,
            } => write!(
                formatter,
                "BeginGpaSample(#{session}, sample {sample_id}, {}, {} counters)",
                sample_type_name(info.sample_type),
                info.perf_counters.len()
            ),
            Self::EndGpaSample { session, sample_id } => {
                write!(formatter, "EndGpaSample(#{session}, sample {sample_id})")
            }
            Self::CopyGpaSessionResults { session } => {
                write!(formatter, "CopyGpaSessionResults(#{session})")
            }
            Self::ExecuteGeneratedCommands { info } => match info {
                GeneratedCommandsInfo::Ext(info) => write!(
                    formatter,
                    "ExecuteGeneratedCommandsExt(layout #{}, set #{}, {} sequences, indirect #{}+{}, preprocess #{}+{}, {} shaders, preprocessed {})",
                    info.layout,
                    info.execution_set,
                    info.max_sequence_count,
                    info.indirect.buffer,
                    info.indirect.offset,
                    info.preprocess.buffer,
                    info.preprocess.offset,
                    info.shaders.len(),
                    info.is_preprocessed
                ),
                GeneratedCommandsInfo::Nv(info) => write!(
                    formatter,
                    "ExecuteGeneratedCommandsNv(layout #{}, pipeline #{}, {} streams, {} sequences, preprocess #{}+{}, preprocessed {})",
                    info.layout,
                    info.pipeline,
                    info.streams.len(),
                    info.sequences_count,
                    info.preprocess.buffer,
                    info.preprocess.offset,
                    info.is_preprocessed
                ),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use godray_core::binary::{Reader, Writer};

    #[test]
    fn render_pass_performance_counters_round_trip() {
        let counters = Some(RenderPassPerformanceCounters {
            counter_addresses: vec![
                Some(BufferSlice {
                    buffer: ObjectId::from_raw(7),
                    offset: 16,
                }),
                None,
            ],
            serialize_regions: true,
            counter_indices: vec![3, 5],
        });
        let mut writer = Writer::new();
        put_performance_counters(&mut writer, &counters).unwrap();
        let data = writer.finish();
        let mut reader = Reader::new(&data);
        assert_eq!(get_performance_counters(&mut reader).unwrap(), counters);
    }
}
