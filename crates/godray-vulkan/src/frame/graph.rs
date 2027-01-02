use std::collections::{BTreeMap, BTreeSet};

use godray_core::{EventId, ObjectId};
use godray_image::{ImageAspect, PixelFormat};
use godray_model::vulkan::layout::aspect_flag;
use godray_model::vulkan::{
    AccelerationStructureBuild, Attachment, AttachmentReference, BufferSlice, BuildGeometry,
    BuildRanges, Command, DescriptorBindingContent, DescriptorContent, DynamicKind, DynamicState,
    HostImageEvent, HostImageOp, Object, Rect, RenderPassSubpass, SubresourceLayers,
    SubresourceRange, Viewport, pipeline_state,
};

pub(crate) const GRAPHICS_BIND_POINT: u32 = 0;
pub(crate) const COMPUTE_BIND_POINT: u32 = 1;
pub(crate) const RAY_TRACING_BIND_POINT: u32 = 1_000_165_000;
pub(crate) const SUBPASS_SHADING_BIND_POINT: u32 = 1_000_369_003;
pub(crate) const DATA_GRAPH_BIND_POINT: u32 = 1_000_507_000;
pub(crate) const EXECUTION_GRAPH_BIND_POINT: u32 = 1_000_134_000;

pub const fn bind_point_name(bind_point: u32) -> &'static str {
    match bind_point {
        GRAPHICS_BIND_POINT => "graphics",
        COMPUTE_BIND_POINT => "compute",
        RAY_TRACING_BIND_POINT => "ray tracing",
        SUBPASS_SHADING_BIND_POINT => "subpass shading",
        DATA_GRAPH_BIND_POINT => "data graph",
        EXECUTION_GRAPH_BIND_POINT => "execution graph",
        _ => "unknown",
    }
}

const fn binds_descriptors(bind_point: u32) -> bool {
    matches!(
        bind_point,
        GRAPHICS_BIND_POINT
            | COMPUTE_BIND_POINT
            | RAY_TRACING_BIND_POINT
            | SUBPASS_SHADING_BIND_POINT
            | DATA_GRAPH_BIND_POINT
            | EXECUTION_GRAPH_BIND_POINT
    )
}

use crate::frame::capture::{Capture, FrameOp};
use crate::frame::order::UnorderedSpan;
use crate::frame::span::ResourceSpan;

const MAX_EXECUTED_COMMANDS: u32 = 1 << 20;
pub(crate) const MAX_EXECUTION_DEPTH: usize = 512;

#[derive(Clone, Copy, Debug)]
pub struct CommandBudget {
    pub recording: u32,
    pub ordinal: u32,
}

use crate::frame::timing::{QueryAnnotation, QueryPhase};

pub const HOST_QUEUE: u32 = u32::MAX;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Hash)]
pub enum EventKind {
    Queue,
    Marker,
    Pass,
    Subpass,
    Draw,
    Dispatch,
    Copy,
    Clear,
    Barrier,
    Query,
    Event,
    Condition,
    Execute,
    Label,
    Acquire,
    Present,
    SparseBind,
    HostImage,
    HostWrite,
    Bind,
    Snapshot,
    Video,
}

impl EventKind {
    pub fn name(self) -> &'static str {
        match self {
            Self::Queue => "queue",
            Self::Marker => "marker",
            Self::Pass => "pass",
            Self::Subpass => "subpass",
            Self::Draw => "draw",
            Self::Dispatch => "dispatch",
            Self::Copy => "copy",
            Self::Clear => "clear",
            Self::Barrier => "barrier",
            Self::Query => "query",
            Self::Event => "event",
            Self::Condition => "condition",
            Self::Execute => "execute",
            Self::Label => "label",
            Self::Acquire => "acquire",
            Self::Present => "present",
            Self::SparseBind => "sparse bind",
            Self::HostImage => "host image",
            Self::HostWrite => "host write",
            Self::Bind => "bind",
            Self::Snapshot => "snapshot",
            Self::Video => "video",
        }
    }

    pub const fn is_action(self) -> bool {
        matches!(
            self,
            Self::Draw | Self::Dispatch | Self::Copy | Self::Clear | Self::Video
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MultiDrawSegment {
    pub first: u32,
    pub count: u32,
    pub vertex_offset: i32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DrawCall {
    Vertices {
        vertex_count: u32,
        instance_count: u32,
        first_vertex: u32,
        first_instance: u32,
    },
    Indexed {
        index_count: u32,
        instance_count: u32,
        first_index: u32,
        vertex_offset: i32,
        first_instance: u32,
    },
    Indirect {
        buffer: ObjectId,
        offset: u64,
        draw_count: u32,
        stride: u64,
        indexed: bool,
    },
    IndirectCount {
        buffer: ObjectId,
        offset: u64,
        count_buffer: ObjectId,
        count_offset: u64,
        max_draw_count: u32,
        stride: u64,
        indexed: bool,
    },
    Bytes {
        instance_count: u32,
        first_instance: u32,
        counter: ObjectId,
        counter_offset: u64,
        counter_value_offset: u32,
        vertex_stride: u32,
    },
    Multi {
        segments: std::sync::Arc<[MultiDrawSegment]>,
        instances: u32,
        first_instance: u32,
        indexed: bool,
    },
    MeshTasks {
        group_count: [u32; 3],
    },
    MeshTasksNv {
        task_count: u32,
        first_task: u32,
    },
    MeshTasksIndirect {
        buffer: ObjectId,
        offset: u64,
        draw_count: u32,
        stride: u64,
    },
    MeshTasksIndirectCount {
        buffer: ObjectId,
        offset: u64,
        count_buffer: ObjectId,
        count_offset: u64,
        max_draw_count: u32,
        stride: u64,
    },
    Cluster {
        group_count: [u32; 3],
    },
    ClusterIndirect {
        buffer: ObjectId,
        offset: u64,
    },
    Generated {
        sequences: u32,
        action: godray_model::vulkan::GeneratedAction,
        invocation: std::sync::Arc<crate::frame::dgc::GeneratedInvocation>,
    },
}

#[derive(Clone, Copy, Debug)]
pub struct EventAttachment {
    pub index: u32,
    pub color_index: Option<u32>,
    pub view: ObjectId,
    pub image: ObjectId,
    pub subresource: Option<SubresourceRange>,
    pub resolve: Option<ObjectId>,
    pub resolve_subresource: Option<SubresourceRange>,
    pub resolve_mode: Option<u32>,
    pub format: Option<godray_image::PixelFormat>,
    pub usage: AttachmentUsage,
    pub layout: u32,
    pub initial_layout: u32,
    pub final_layout: u32,
    pub load_op: u32,
    pub store_op: u32,
    pub stencil_load_op: u32,
    pub stencil_store_op: u32,
    pub clear: godray_image::ClearValue,
    pub first_use: u32,
    pub last_use: u32,
    pub resolve_use: Option<u32>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct AttachmentUsage(u8);

impl AttachmentUsage {
    pub const COLOR: Self = Self(1 << 0);
    pub const DEPTH_STENCIL: Self = Self(1 << 1);
    pub const INPUT: Self = Self(1 << 2);
    pub const SHADING_RATE: Self = Self(1 << 3);
    pub const DENSITY_MAP: Self = Self(1 << 4);

    pub const fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }

    pub fn name(self) -> String {
        let mut name = String::new();
        for (flag, label) in [
            (Self::COLOR, "color"),
            (Self::DEPTH_STENCIL, "depth_stencil"),
            (Self::INPUT, "input"),
            (Self::SHADING_RATE, "shading_rate"),
            (Self::DENSITY_MAP, "density_map"),
        ] {
            if self.contains(flag) {
                if !name.is_empty() {
                    name.push('|');
                }
                name.push_str(label);
            }
        }
        name
    }
}

impl std::ops::BitOr for AttachmentUsage {
    type Output = Self;

    fn bitor(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
}

impl std::ops::BitOrAssign for AttachmentUsage {
    fn bitor_assign(&mut self, other: Self) {
        self.0 |= other.0;
    }
}

impl EventAttachment {
    pub fn clear_color(&self) -> Option<[f64; 4]> {
        self.clear.color()
    }

    pub fn clear_depth(&self) -> Option<f32> {
        self.clear.depth()
    }

    pub fn clear_stencil(&self) -> Option<u32> {
        self.clear.stencil()
    }
}

#[derive(Clone, Debug)]
pub struct VertexBindingState {
    pub binding: u32,
    pub buffer: ObjectId,
    pub offset: u64,
    pub size: Option<u64>,
    pub stride: Option<u64>,
    pub address_flags: u32,
}

#[derive(Clone, Debug)]
pub struct IndexBindingState {
    pub buffer: ObjectId,
    pub offset: u64,
    pub index_type: u32,
    pub size: Option<u64>,
    pub address_flags: u32,
}

#[derive(Clone, Copy, Debug)]
pub struct TransformFeedbackBindingState {
    pub binding: u32,
    pub buffer: ObjectId,
    pub offset: u64,
    pub size: Option<u64>,
}

#[derive(Clone, Copy, Debug)]
pub enum DescriptorSource {
    Set(ObjectId),
    Buffer {
        buffer: ObjectId,
        offset: u64,
        layout: ObjectId,
    },
    EmbeddedSamplers(ObjectId),
}

#[derive(Clone, Debug)]
pub struct DescriptorSlotState {
    pub slot: u32,
    pub source: DescriptorSource,
    pub pushed: BTreeMap<(u32, u32), DescriptorBindingContent>,
    pub dynamic_offsets: Vec<u32>,
}

fn is_reflected_descriptor(kind: godray_model::vulkan::DescriptorKind) -> bool {
    use godray_model::vulkan::DescriptorKind;
    matches!(
        kind,
        DescriptorKind::Sampler
            | DescriptorKind::CombinedImageSampler
            | DescriptorKind::SampledImage
            | DescriptorKind::StorageImage
            | DescriptorKind::UniformTexelBuffer
            | DescriptorKind::StorageTexelBuffer
            | DescriptorKind::UniformBuffer
            | DescriptorKind::StorageBuffer
            | DescriptorKind::UniformBufferDynamic
            | DescriptorKind::StorageBufferDynamic
            | DescriptorKind::AccelerationStructure
            | DescriptorKind::AccelerationStructureNv
    )
}

impl DescriptorSlotState {
    fn entries<'a>(
        &'a self,
        capture: &'a Capture,
        sequence: u64,
    ) -> Vec<&'a DescriptorBindingContent> {
        let mut entries: Vec<&DescriptorBindingContent> = Vec::new();
        let bound = match self.source {
            DescriptorSource::Set(set) => capture.descriptor_bindings(set, sequence),
            DescriptorSource::Buffer {
                buffer,
                offset,
                layout,
            } => capture
                .descriptor_buffer_bindings(buffer, offset, layout, sequence)
                .map(|set| set.bindings.as_slice()),
            DescriptorSource::EmbeddedSamplers(_) => None,
        };
        if let Some(bound) = bound {
            entries.extend(bound.iter().filter(|entry| {
                !self
                    .pushed
                    .contains_key(&(entry.binding, entry.array_index))
            }));
        }
        entries.extend(self.pushed.values());
        entries.sort_by_key(|entry| (entry.binding, entry.array_index));
        entries
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StateSource {
    #[default]
    Absent,
    Static,
    Dynamic,
}

#[derive(Clone, Debug, Default)]
pub struct DrawState {
    pub pipeline: Option<ObjectId>,
    pub compute_pipeline: Option<ObjectId>,
    pub ray_tracing_pipeline: Option<ObjectId>,
    pub subpass_pipeline: Option<ObjectId>,
    pub data_graph_pipeline: Option<ObjectId>,
    pub execution_graph_pipeline: Option<ObjectId>,
    pub shader_objects: BTreeMap<u32, ObjectId>,
    pub descriptor_sets: Vec<DescriptorSlotState>,
    pub compute_descriptor_sets: Vec<DescriptorSlotState>,
    pub ray_tracing_descriptor_sets: Vec<DescriptorSlotState>,
    pub subpass_descriptor_sets: Vec<DescriptorSlotState>,
    pub data_graph_descriptor_sets: Vec<DescriptorSlotState>,
    pub execution_graph_descriptor_sets: Vec<DescriptorSlotState>,
    pub invocation_mask: Option<ShadingRateImageState>,
    pub vertex_buffers: Vec<VertexBindingState>,
    pub index_buffer: Option<IndexBindingState>,
    pub transform_feedback: Vec<TransformFeedbackBindingState>,
    pub transform_feedback_active: bool,
    pub viewports: Vec<Viewport>,
    pub viewport_source: StateSource,
    pub scissors: Vec<Rect>,
    pub scissor_source: StateSource,
    pub push_constants: Vec<PushConstantRange>,
    pub dynamic: Vec<DynamicState>,
    pub shading_rate_image: Option<ShadingRateImageState>,
    pub heap: crate::frame::heap::HeapState,
    pub(crate) shader_groups: BTreeMap<u32, u32>,
}

#[derive(Clone, Copy, Debug)]
pub struct ShadingRateImageState {
    pub view: ObjectId,
    pub layout: u32,
}

#[derive(Clone, Debug)]
pub struct PushConstantRange {
    pub stages: u32,
    pub offset: u32,
    pub bank: u32,
    pub data: Vec<u8>,
}

#[derive(Clone, Debug)]
pub struct ResolvedBinding {
    pub slot: u32,
    pub binding: u32,
    pub array_index: u32,
    pub resource: Option<ObjectId>,
    pub secondary: Option<ObjectId>,
    pub offset: u64,
    pub size: Option<u64>,
    pub view: Option<ObjectId>,
    pub kind: godray_model::vulkan::DescriptorKind,
    pub label: String,
    pub bound: bool,
}

impl DrawState {
    pub fn dynamic_gated(
        &self,
        pipeline: &godray_model::vulkan::GraphicsPipeline,
        kind: DynamicKind,
    ) -> Option<&DynamicState> {
        let vulkan = kind.vulkan()?;
        if !pipeline.dynamic_states.contains(&vulkan) {
            return None;
        }
        self.dynamic
            .iter()
            .rev()
            .find(|candidate| candidate.kind() == kind)
    }

    fn dynamic_offset(
        &self,
        slot: &DescriptorSlotState,
        capture: &Capture,
        binding: &DescriptorBindingContent,
    ) -> Result<Option<u32>, crate::frame::Error> {
        if !matches!(
            binding.descriptor_type,
            godray_model::vulkan::DescriptorKind::UniformBufferDynamic
                | godray_model::vulkan::DescriptorKind::StorageBufferDynamic
        ) {
            return Ok(None);
        }
        let DescriptorSource::Set(set) = slot.source else {
            return Ok(None);
        };
        let index = capture.dynamic_ordinal(set, binding.binding, binding.array_index)?;
        let total = capture.dynamic_total(set)? as usize;
        let dynamic = slot.dynamic_offsets.get(index as usize).copied().ok_or(
            crate::frame::Error::DynamicCountMismatch {
                expected: total,
                actual: slot.dynamic_offsets.len(),
            },
        )?;
        Ok(Some(dynamic))
    }

    pub fn descriptors(&self, capture: &Capture, sequence: u64) -> Vec<ResolvedBinding> {
        self.bindings(&self.descriptor_sets, capture, sequence)
            .expect("godray frame build validated descriptor resolution")
    }

    pub fn descriptors_at(
        &self,
        bind_point: u32,
        capture: &Capture,
        sequence: u64,
    ) -> Vec<ResolvedBinding> {
        self.bindings(self.slots_at(bind_point), capture, sequence)
            .expect("godray frame build validated descriptor resolution")
    }

    pub fn pipeline_at(&self, bind_point: u32) -> Option<ObjectId> {
        match bind_point {
            GRAPHICS_BIND_POINT => self.pipeline,
            COMPUTE_BIND_POINT => self.compute_pipeline,
            RAY_TRACING_BIND_POINT => self.ray_tracing_pipeline,
            SUBPASS_SHADING_BIND_POINT => self.subpass_pipeline,
            DATA_GRAPH_BIND_POINT => self.data_graph_pipeline,
            EXECUTION_GRAPH_BIND_POINT => self.execution_graph_pipeline,
            _ => None,
        }
    }

    pub fn slots_at(&self, bind_point: u32) -> &[DescriptorSlotState] {
        match bind_point {
            COMPUTE_BIND_POINT => &self.compute_descriptor_sets,
            RAY_TRACING_BIND_POINT => &self.ray_tracing_descriptor_sets,
            SUBPASS_SHADING_BIND_POINT => &self.subpass_descriptor_sets,
            DATA_GRAPH_BIND_POINT => &self.data_graph_descriptor_sets,
            EXECUTION_GRAPH_BIND_POINT => &self.execution_graph_descriptor_sets,
            _ => &self.descriptor_sets,
        }
    }

    fn slots_at_mut(&mut self, bind_point: u32) -> Option<&mut Vec<DescriptorSlotState>> {
        match bind_point {
            GRAPHICS_BIND_POINT => Some(&mut self.descriptor_sets),
            COMPUTE_BIND_POINT => Some(&mut self.compute_descriptor_sets),
            RAY_TRACING_BIND_POINT => Some(&mut self.ray_tracing_descriptor_sets),
            SUBPASS_SHADING_BIND_POINT => Some(&mut self.subpass_descriptor_sets),
            DATA_GRAPH_BIND_POINT => Some(&mut self.data_graph_descriptor_sets),
            EXECUTION_GRAPH_BIND_POINT => Some(&mut self.execution_graph_descriptor_sets),
            _ => None,
        }
    }

    fn install_slot(&mut self, bind_point: u32, slot: DescriptorSlotState) {
        let Some(slots) = self.slots_at_mut(bind_point) else {
            return;
        };
        slots.retain(|existing| existing.slot != slot.slot);
        let position = slots.partition_point(|existing| existing.slot < slot.slot);
        slots.insert(position, slot);
    }

    fn bindings(
        &self,
        slots: &[DescriptorSlotState],
        capture: &Capture,
        sequence: u64,
    ) -> Result<Vec<ResolvedBinding>, crate::frame::Error> {
        let mut resolved = Vec::new();
        for slot in slots {
            for entry in slot.entries(capture, sequence) {
                let dynamic = self.dynamic_offset(slot, capture, entry)?;
                let bound = match &entry.content {
                    DescriptorContent::Unused => false,
                    DescriptorContent::Buffer { buffer, .. }
                    | DescriptorContent::TexelBufferRange { buffer, .. }
                    | DescriptorContent::DeviceAddress { buffer, .. } => !buffer.is_none(),
                    DescriptorContent::Image { view, sampler, .. } => {
                        !view.is_none() || sampler.is_some()
                    }
                    DescriptorContent::TexelBuffer { view }
                    | DescriptorContent::Tensor { view } => !view.is_none(),
                    DescriptorContent::AccelerationStructure {
                        acceleration_structure,
                    } => !acceleration_structure.is_none(),
                    DescriptorContent::InlineUniform { .. } => true,
                };
                let (resource, secondary, offset, size, view) = match &entry.content {
                    DescriptorContent::Unused => (None, None, 0, None, None),
                    DescriptorContent::Buffer {
                        buffer,
                        offset,
                        size,
                    } => (
                        (!buffer.is_none()).then_some(*buffer),
                        None,
                        offset.checked_add(u64::from(dynamic.unwrap_or(0))).ok_or(
                            crate::frame::Error::OffsetOverflow {
                                offset: *offset,
                                addition: u64::from(dynamic.unwrap_or(0)),
                            },
                        )?,
                        (*size != 0 && *size != u64::MAX).then_some(*size),
                        None,
                    ),
                    DescriptorContent::Image { view, sampler, .. } => (
                        capture
                            .image_of_view(*view)
                            .or_else(|| (!view.is_none()).then_some(*view)),
                        *sampler,
                        0,
                        None,
                        (!view.is_none()).then_some(*view),
                    ),
                    DescriptorContent::TexelBuffer { view } => (
                        capture
                            .buffer_of_view(*view)
                            .or_else(|| (!view.is_none()).then_some(*view)),
                        None,
                        0,
                        None,
                        (!view.is_none()).then_some(*view),
                    ),
                    DescriptorContent::TexelBufferRange {
                        buffer,
                        offset,
                        size,
                        ..
                    } => (
                        (!buffer.is_none()).then_some(*buffer),
                        None,
                        *offset,
                        (*size != 0 && *size != u64::MAX).then_some(*size),
                        None,
                    ),
                    DescriptorContent::AccelerationStructure {
                        acceleration_structure,
                    } => (
                        (!acceleration_structure.is_none()).then_some(*acceleration_structure),
                        None,
                        0,
                        None,
                        None,
                    ),
                    DescriptorContent::DeviceAddress { buffer, offset } => (
                        (!buffer.is_none()).then_some(*buffer),
                        None,
                        *offset,
                        None,
                        None,
                    ),
                    DescriptorContent::Tensor { view } => (
                        capture.tensor_of_view(*view),
                        None,
                        0,
                        None,
                        (!view.is_none()).then_some(*view),
                    ),
                    DescriptorContent::InlineUniform { .. } => (None, None, 0, None, None),
                };
                resolved.push(ResolvedBinding {
                    slot: slot.slot,
                    binding: entry.binding,
                    array_index: entry.array_index,
                    resource,
                    secondary,
                    offset,
                    size,
                    view,
                    kind: entry.descriptor_type,
                    label: capture.descriptor_content_label(&entry.content, dynamic),
                    bound,
                });
            }
        }
        resolved.sort_by_key(|binding| (binding.slot, binding.binding, binding.array_index));
        Ok(resolved)
    }

    pub fn vertex_binding(&self, binding: u32) -> Option<&VertexBindingState> {
        self.vertex_buffers
            .iter()
            .find(|candidate| candidate.binding == binding)
    }

    pub fn apply_dynamic(&mut self, state: DynamicState) {
        if let Some(faces) = dynamic_faces(&state) {
            return self.apply_dynamic_faces(state, faces);
        }
        let kind = state.kind();
        match self
            .dynamic
            .iter_mut()
            .find(|existing| existing.kind() == kind)
        {
            None => self.dynamic.push(state),
            Some(existing) => match (existing, state) {
                (
                    DynamicState::ColorBlendEnable { first, masks },
                    DynamicState::ColorBlendEnable {
                        first: incoming_first,
                        masks: incoming,
                    },
                ) => merge_range(first, masks, incoming_first, incoming),
                (
                    DynamicState::ColorBlendEquation { first, equations },
                    DynamicState::ColorBlendEquation {
                        first: incoming_first,
                        equations: incoming,
                    },
                ) => merge_range(first, equations, incoming_first, incoming),
                (
                    DynamicState::ColorWriteMask { first, masks },
                    DynamicState::ColorWriteMask {
                        first: incoming_first,
                        masks: incoming,
                    },
                ) => merge_range(first, masks, incoming_first, incoming),
                (
                    DynamicState::ViewportSwizzle { first, swizzles },
                    DynamicState::ViewportSwizzle {
                        first: incoming_first,
                        swizzles: incoming,
                    },
                ) => merge_range(first, swizzles, incoming_first, incoming),
                (
                    DynamicState::ViewportShadingRatePalette { first, palettes },
                    DynamicState::ViewportShadingRatePalette {
                        first: incoming_first,
                        palettes: incoming,
                    },
                ) => merge_range(first, palettes, incoming_first, incoming),
                (existing, state) => *existing = state,
            },
        }
    }

    fn apply_dynamic_faces(&mut self, state: DynamicState, faces: u32) {
        let kind = state.kind();
        let mut rebuilt: Vec<DynamicState> = Vec::with_capacity(self.dynamic.len() + 1);
        for existing in self.dynamic.drain(..) {
            if existing.kind() != kind {
                rebuilt.push(existing);
                continue;
            }
            let remaining = dynamic_faces(&existing).unwrap_or(0) & !faces;
            if remaining != 0 {
                rebuilt.push(with_dynamic_faces(&existing, remaining));
            }
        }
        rebuilt.push(state);
        self.dynamic = rebuilt;
    }

    pub fn dynamic(&self, kind: DynamicKind) -> Option<&DynamicState> {
        self.dynamic.iter().find(|existing| existing.kind() == kind)
    }

    pub fn sorted_dynamic(&self) -> Vec<DynamicState> {
        let mut states = self.dynamic.clone();
        states.sort_by_key(|state| state.kind().tag());
        states
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ResourceAccess {
    Read,
    Write,
    ReadWrite,
}

impl ResourceAccess {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Write => "write",
            Self::ReadWrite => "read_write",
        }
    }

    pub const fn writes(self) -> bool {
        matches!(self, Self::Write | Self::ReadWrite)
    }

    pub const fn reads(self) -> bool {
        matches!(self, Self::Read | Self::ReadWrite)
    }

    pub const fn combine(self, other: Self) -> Self {
        match (
            self.reads() || other.reads(),
            self.writes() || other.writes(),
        ) {
            (true, true) => Self::ReadWrite,
            (true, false) => Self::Read,
            (false, true) => Self::Write,
            (false, false) => self,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct ResourceEdge {
    pub resource: ObjectId,
    pub access: ResourceAccess,
    pub span: ResourceSpan,
    pub detail: crate::frame::access::AccessDetail,
}

impl ResourceEdge {
    pub const fn read(resource: ObjectId) -> Self {
        Self::accessed(resource, ResourceAccess::Read)
    }

    pub const fn write(resource: ObjectId) -> Self {
        Self::accessed(resource, ResourceAccess::Write)
    }

    pub const fn accessed(resource: ObjectId, access: ResourceAccess) -> Self {
        Self {
            resource,
            access,
            span: ResourceSpan::Whole,
            detail: crate::frame::access::AccessDetail::UNKNOWN,
        }
    }

    pub const fn read_span(resource: ObjectId, span: ResourceSpan) -> Self {
        Self::accessed_span(resource, ResourceAccess::Read, span)
    }

    pub const fn write_span(resource: ObjectId, span: ResourceSpan) -> Self {
        Self::accessed_span(resource, ResourceAccess::Write, span)
    }

    pub const fn accessed_span(
        resource: ObjectId,
        access: ResourceAccess,
        span: ResourceSpan,
    ) -> Self {
        Self {
            resource,
            access,
            span,
            detail: crate::frame::access::AccessDetail::UNKNOWN,
        }
    }

    pub const fn detailed(mut self, detail: crate::frame::access::AccessDetail) -> Self {
        self.detail = detail;
        self
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct LayoutTransition {
    pub previous: u32,
    pub next: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct OwnershipTransfer {
    pub source_family: u32,
    pub destination_family: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct SyncMasks {
    pub source_stage: u64,
    pub source_access: u64,
    pub source_access_3: u64,
    pub destination_stage: u64,
    pub destination_access: u64,
    pub destination_access_3: u64,
}

impl SyncMasks {
    pub const UNKNOWABLE: Self = Self {
        source_stage: crate::frame::access::stage::NONE,
        source_access: crate::frame::access::bits::NONE,
        source_access_3: 0,
        destination_stage: crate::frame::access::stage::NONE,
        destination_access: crate::frame::access::bits::NONE,
        destination_access_3: 0,
    };

    pub const fn of(
        source_stage: u64,
        source_access: u64,
        source_access_3: u64,
        destination_stage: u64,
        destination_access: u64,
        destination_access_3: u64,
    ) -> Self {
        Self {
            source_stage,
            source_access,
            source_access_3,
            destination_stage,
            destination_access,
            destination_access_3,
        }
    }

    pub fn first_scope_stages(self) -> u64 {
        crate::frame::access::first_scope_stages(self.source_stage)
    }

    pub fn second_scope_stages(self) -> u64 {
        crate::frame::access::second_scope_stages(self.destination_stage)
    }

    pub fn first_scope_writes(self) -> u64 {
        crate::frame::access::expand_access_mask(self.source_access)
    }

    pub fn second_scope_accesses(self) -> u64 {
        crate::frame::access::expand_access_mask(self.destination_access)
    }

    pub fn fully_wide(self) -> bool {
        self.first_scope_stages() & crate::frame::access::stage::DEVICE
            == crate::frame::access::stage::DEVICE
            && self.second_scope_stages() & crate::frame::access::stage::DEVICE
                == crate::frame::access::stage::DEVICE
            && self.first_scope_writes() & crate::frame::access::bits::DEVICE_WRITES
                == crate::frame::access::bits::DEVICE_WRITES
            && self.second_scope_accesses() & crate::frame::access::bits::DEVICE_READS
                == crate::frame::access::bits::DEVICE_READS
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct SyncPoint {
    pub resource: ObjectId,
    pub span: ResourceSpan,
    pub transition: Option<LayoutTransition>,
    pub ownership: Option<OwnershipTransfer>,
    pub masks: SyncMasks,
    pub dependency_flags: u32,
}

impl SyncPoint {
    pub const fn of(resource: ObjectId, span: ResourceSpan) -> Self {
        Self {
            resource,
            span,
            transition: None,
            ownership: None,
            masks: SyncMasks::UNKNOWABLE,
            dependency_flags: 0,
        }
    }

    pub const fn with_flags(mut self, dependency_flags: u32) -> Self {
        self.dependency_flags = dependency_flags;
        self
    }

    pub const fn masked(resource: ObjectId, span: ResourceSpan, masks: SyncMasks) -> Self {
        Self {
            resource,
            span,
            transition: None,
            ownership: None,
            masks,
            dependency_flags: 0,
        }
    }

    pub const fn transition(
        resource: ObjectId,
        span: ResourceSpan,
        previous: u32,
        next: u32,
    ) -> Self {
        Self {
            resource,
            span,
            transition: Some(LayoutTransition { previous, next }),
            ownership: None,
            masks: SyncMasks::UNKNOWABLE,
            dependency_flags: 0,
        }
    }

    pub const fn transition_masked(
        resource: ObjectId,
        span: ResourceSpan,
        previous: u32,
        next: u32,
        masks: SyncMasks,
    ) -> Self {
        Self {
            resource,
            span,
            transition: Some(LayoutTransition { previous, next }),
            ownership: None,
            masks,
            dependency_flags: 0,
        }
    }

    pub const fn transferring(
        resource: ObjectId,
        span: ResourceSpan,
        source_family: u32,
        destination_family: u32,
    ) -> Self {
        Self {
            resource,
            span,
            transition: None,
            ownership: Some(OwnershipTransfer {
                source_family,
                destination_family,
            }),
            masks: SyncMasks::UNKNOWABLE,
            dependency_flags: 0,
        }
    }

    pub const fn transferring_masked(
        resource: ObjectId,
        span: ResourceSpan,
        source_family: u32,
        destination_family: u32,
        masks: SyncMasks,
    ) -> Self {
        Self {
            resource,
            span,
            transition: None,
            ownership: Some(OwnershipTransfer {
                source_family,
                destination_family,
            }),
            masks,
            dependency_flags: 0,
        }
    }
}

const QUEUE_FAMILY_IGNORED: u32 = u32::MAX;

const DEPENDENCY_OWNERSHIP_TRANSFER_USE_ALL_STAGES: u32 = 0x20;

fn ownership_masks(
    source_stage: u64,
    source_access: u64,
    source_access_3: u64,
    destination_stage: u64,
    destination_access: u64,
    destination_access_3: u64,
    transfer: bool,
    dependency_flags: u32,
) -> SyncMasks {
    if transfer && dependency_flags & DEPENDENCY_OWNERSHIP_TRANSFER_USE_ALL_STAGES == 0 {
        SyncMasks::of(
            crate::frame::access::stage::ALL_COMMANDS,
            source_access,
            source_access_3,
            crate::frame::access::stage::ALL_COMMANDS,
            destination_access,
            destination_access_3,
        )
    } else {
        SyncMasks::of(
            source_stage,
            source_access,
            source_access_3,
            destination_stage,
            destination_access,
            destination_access_3,
        )
    }
}

fn ownership_transfer(source: u32, destination: u32) -> Option<OwnershipTransfer> {
    if source == QUEUE_FAMILY_IGNORED
        || destination == QUEUE_FAMILY_IGNORED
        || source == destination
        || source == u32::MAX - 1
        || destination == u32::MAX - 1
        || source == u32::MAX - 2
        || destination == u32::MAX - 2
    {
        return None;
    }
    Some(OwnershipTransfer {
        source_family: source,
        destination_family: destination,
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DataFlow {
    pub source: ObjectId,
    pub source_span: ResourceSpan,
    pub destination: ObjectId,
    pub destination_span: ResourceSpan,
    pub bytewise: bool,
    pub source_offset: u64,
    pub destination_offset: u64,
    pub length: u64,
}

impl DataFlow {
    pub const fn mixing(
        source: ObjectId,
        source_span: ResourceSpan,
        destination: ObjectId,
        destination_span: ResourceSpan,
    ) -> Self {
        Self {
            source,
            source_span,
            destination,
            destination_span,
            bytewise: false,
            source_offset: 0,
            destination_offset: 0,
            length: 0,
        }
    }

    pub const fn bytes(
        source: ObjectId,
        source_offset: u64,
        destination: ObjectId,
        destination_offset: u64,
        length: u64,
    ) -> Self {
        Self {
            source,
            source_span: ResourceSpan::bytes(source_offset, length),
            destination,
            destination_span: ResourceSpan::bytes(destination_offset, length),
            bytewise: true,
            source_offset,
            destination_offset,
            length,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Event {
    pub id: EventId,
    pub parent: Option<usize>,
    pub depth: u32,
    pub kind: EventKind,
    pub label: String,
    pub queue: u32,
    pub submission: u64,
    pub command: Option<(u32, u32)>,
    pub pipeline: Option<ObjectId>,
    pub bind_point: u32,
    pub targets: Vec<ObjectId>,
    pub depth_target: Option<ObjectId>,
    pub attachments: Vec<EventAttachment>,
    pub render_area: [u32; 4],
    pub view_mask: u32,
    pub layer_count: u32,
    pub edges: Vec<ResourceEdge>,
    pub syncs: Vec<SyncPoint>,
    pub close_edges: Vec<ResourceEdge>,
    pub close_syncs: Vec<SyncPoint>,
    pub flows: Vec<DataFlow>,
    pub state: Option<std::sync::Arc<DrawState>>,
    pub query: Option<QueryAnnotation>,
    pub draw: Option<DrawCall>,
    pub pass: Option<(usize, u32)>,
    pub render_pass: Option<ObjectId>,
    pub framebuffer: Option<ObjectId>,
    pub device_event: Option<DeviceEvent>,
    pub optical_flow_regions: Option<Vec<godray_model::vulkan::Rect>>,
    pub command_end: u32,
    pub close_command_end: u32,
    pub in_secondary: bool,
}

impl Event {
    pub fn all_edges(&self) -> impl Iterator<Item = &ResourceEdge> {
        self.edges.iter().chain(self.close_edges.iter())
    }

    pub fn all_syncs(&self) -> impl Iterator<Item = &SyncPoint> {
        self.syncs.iter().chain(self.close_syncs.iter())
    }
}

pub fn close_boundaries(events: &[Event]) -> BTreeMap<usize, Vec<usize>> {
    let mut boundaries: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for (index, event) in events.iter().enumerate() {
        if event.close_edges.is_empty() && event.close_syncs.is_empty() {
            continue;
        }
        let end = events[index + 1..]
            .iter()
            .position(|candidate| candidate.depth <= event.depth)
            .map_or(events.len(), |offset| index + 1 + offset);
        boundaries.entry(end).or_default().push(index);
    }
    for entries in boundaries.values_mut() {
        entries.sort_by_key(|index| std::cmp::Reverse(events[*index].depth));
    }
    boundaries
}

#[derive(Clone, Debug)]
pub enum DeviceEvent {
    Set { event: ObjectId, stage: u64 },
    Reset { event: ObjectId, stage: u64 },
    Wait { events: Vec<ObjectId> },
    HostSet { event: ObjectId },
    HostReset { event: ObjectId },
    HostWait { event: ObjectId },
}

const fn carries_pass(kind: EventKind) -> bool {
    matches!(
        kind,
        EventKind::Pass
            | EventKind::Subpass
            | EventKind::Draw
            | EventKind::Execute
            | EventKind::Clear
    )
}

const ATTACHMENT_LOAD_LOAD: u32 = 0;
fn attachment_has_stencil(attachment: &EventAttachment) -> bool {
    match attachment.subresource {
        Some(range) => range.aspect & godray_model::vulkan::layout::ASPECT_STENCIL != 0,
        None => attachment.format.is_some_and(|format| {
            format
                .aspect_bytes(godray_image::ImageAspect::Stencil)
                .is_some()
        }),
    }
}

const ATTACHMENT_LOAD_CLEAR: u32 = 1;
const ATTACHMENT_LOAD_DONT_CARE: u32 = 2;
const ATTACHMENT_STORE_STORE: u32 = 0;
const ATTACHMENT_STORE_DONT_CARE: u32 = 1;

const LAYOUT_DEPTH_STENCIL_READ_ONLY: u32 = 4;
const LAYOUT_DEPTH_READ_ONLY_STENCIL_ATTACHMENT: u32 = 1_000_117_000;
const LAYOUT_DEPTH_ATTACHMENT_STENCIL_READ_ONLY: u32 = 1_000_117_001;
const LAYOUT_DEPTH_READ_ONLY: u32 = 1_000_241_001;
const LAYOUT_STENCIL_READ_ONLY: u32 = 1_000_241_003;
const LAYOUT_READ_ONLY: u32 = 1_000_314_000;

fn depth_read_only(layout: u32) -> bool {
    matches!(
        layout,
        LAYOUT_DEPTH_STENCIL_READ_ONLY
            | LAYOUT_DEPTH_READ_ONLY_STENCIL_ATTACHMENT
            | LAYOUT_DEPTH_READ_ONLY
            | LAYOUT_READ_ONLY
    )
}

fn stencil_read_only(layout: u32) -> bool {
    matches!(
        layout,
        LAYOUT_DEPTH_STENCIL_READ_ONLY
            | LAYOUT_DEPTH_ATTACHMENT_STENCIL_READ_ONLY
            | LAYOUT_STENCIL_READ_ONLY
            | LAYOUT_READ_ONLY
    )
}

fn depth_format_attachment(attachment: &EventAttachment) -> bool {
    attachment.usage.contains(AttachmentUsage::DEPTH_STENCIL)
        || attachment.format.is_some_and(|format| {
            format.aspect_bytes(ImageAspect::Depth).is_some()
                || format.aspect_bytes(ImageAspect::Stencil).is_some()
        })
}

fn depth_target_of(attachments: &[EventAttachment]) -> Option<ObjectId> {
    attachments
        .iter()
        .find(|attachment| {
            attachment.usage.contains(AttachmentUsage::DEPTH_STENCIL)
                && attachment
                    .format
                    .is_some_and(|format| format.aspect_bytes(ImageAspect::Depth).is_some())
        })
        .filter(|attachment| !attachment.image.is_none())
        .map(|attachment| attachment.image)
}
fn merge_edges(edges: Vec<ResourceEdge>) -> Vec<ResourceEdge> {
    let mut merged = Vec::new();
    merge_edges_into(&mut merged, edges);
    merged
}

fn merge_edges_into(target: &mut Vec<ResourceEdge>, extra: Vec<ResourceEdge>) {
    target.extend(extra);
    target.sort_unstable_by_key(|edge| (edge.resource, edge.span));
    let mut merged: Vec<ResourceEdge> = Vec::with_capacity(target.len());
    for edge in target.drain(..) {
        match merged.last_mut() {
            Some(last) if last.resource == edge.resource && last.span == edge.span => {
                last.access = last.access.combine(edge.access);
                last.detail = last.detail.combine(edge.detail);
            }
            _ => merged.push(edge),
        }
    }
    *target = merged;
}

fn merge_syncs(syncs: Vec<SyncPoint>) -> Vec<SyncPoint> {
    let mut merged = Vec::new();
    merge_syncs_into(&mut merged, syncs);
    merged
}

fn merge_syncs_into(target: &mut Vec<SyncPoint>, extra: Vec<SyncPoint>) {
    target.extend(extra);
    target.sort_unstable();
    target.dedup();
}

fn validate_event_bindings(capture: &Capture, events: &[Event]) -> Result<(), crate::frame::Error> {
    for event in events {
        let Some(state) = event.state.as_ref() else {
            continue;
        };
        let sequence = capture.descriptor_sequence(event.submission);
        state.bindings(state.slots_at(event.bind_point), capture, sequence)?;
    }
    Ok(())
}

fn layout_edge(
    capture: &Capture,
    range: &godray_model::vulkan::ResourceRange,
) -> Result<ResourceEdge, crate::frame::Error> {
    let detail = if range.write {
        crate::frame::access::AS_BUILD_WRITE_DETAIL
    } else {
        crate::frame::access::AS_BUILD_READ_DETAIL
    };
    let is_buffer = matches!(
        capture
            .objects
            .get(range.resource)
            .map(|entry| &entry.object),
        Some(Object::Buffer(_))
    );
    let edge = if is_buffer {
        let size = (range.size != 0).then_some(range.size);
        let span = buffer_span(capture, range.resource, range.offset, size)?;
        if range.write {
            ResourceEdge::write_span(range.resource, span)
        } else {
            ResourceEdge::read_span(range.resource, span)
        }
    } else if range.write {
        ResourceEdge::write(range.resource)
    } else {
        ResourceEdge::read(range.resource)
    };
    Ok(edge.detailed(detail))
}

pub(crate) fn descriptor_buffer_span(
    capture: &Capture,
    buffer: ObjectId,
    offset: u64,
    size: u64,
) -> ResourceSpan {
    let Some(Object::Buffer(record)) = capture.objects.get(buffer).map(|entry| &entry.object)
    else {
        return ResourceSpan::Whole;
    };
    if offset >= record.size {
        return ResourceSpan::Bytes {
            offset: record.size,
            size: 0,
        };
    }
    let available = record.size - offset;
    let length = if size == 0 || size == u64::MAX {
        available
    } else {
        size.min(available)
    };
    ResourceSpan::Bytes {
        offset,
        size: length,
    }
}

pub(crate) fn buffer_span(
    capture: &Capture,
    buffer: ObjectId,
    offset: u64,
    size: Option<u64>,
) -> Result<ResourceSpan, crate::frame::Error> {
    match capture.objects.get(buffer).map(|entry| &entry.object) {
        Some(Object::Buffer(record)) => {
            let whole = matches!(size, None | Some(u64::MAX));
            let requested = size.unwrap_or(u64::MAX);
            if whole {
                if offset > record.size {
                    return Err(crate::frame::Error::BufferSpanOutOfRange {
                        buffer,
                        offset,
                        size: requested,
                        capacity: record.size,
                    });
                }
                return Ok(ResourceSpan::bytes(
                    offset,
                    record.size.saturating_sub(offset),
                ));
            }
            let size = requested;
            let end =
                offset
                    .checked_add(size)
                    .ok_or(crate::frame::Error::BufferSpanOutOfRange {
                        buffer,
                        offset,
                        size,
                        capacity: record.size,
                    })?;
            if end > record.size {
                return Err(crate::frame::Error::BufferSpanOutOfRange {
                    buffer,
                    offset,
                    size,
                    capacity: record.size,
                });
            }
            Ok(ResourceSpan::bytes(offset, size))
        }
        _ => Ok(ResourceSpan::Whole),
    }
}

fn copy_aspects(capture: &Capture, image: ObjectId, mask: u32) -> Vec<u32> {
    let format = match capture.objects.get(image).map(|entry| &entry.object) {
        Some(Object::Image(record)) => PixelFormat::from_vulkan_raw(record.effective_format()),
        _ => None,
    };
    let Some(format) = format else {
        return Vec::new();
    };
    let joint = format.combines_depth_stencil()
        && mask & godray_model::vulkan::layout::ASPECT_DEPTH_STENCIL
            == godray_model::vulkan::layout::ASPECT_DEPTH_STENCIL;
    let mut aspects = Vec::new();
    if joint {
        aspects.push(godray_model::vulkan::layout::ASPECT_DEPTH_STENCIL);
    }
    for aspect in godray_image::ImageAspect::ALL {
        let flag = godray_model::vulkan::layout::aspect_flag(aspect);
        if mask & flag == 0 {
            continue;
        }
        if joint
            && matches!(
                aspect,
                godray_image::ImageAspect::Depth | godray_image::ImageAspect::Stencil
            )
        {
            continue;
        }
        aspects.push(flag);
    }
    aspects
}

fn copy_buffer_region_span(
    capture: &Capture,
    buffer: ObjectId,
    image: ObjectId,
    region: &godray_model::vulkan::BufferImageCopy,
) -> Result<ResourceSpan, crate::frame::Error> {
    let Some(format) = (match capture.objects.get(image).map(|entry| &entry.object) {
        Some(Object::Image(record)) => PixelFormat::from_vulkan_raw(record.effective_format()),
        _ => None,
    }) else {
        return Ok(ResourceSpan::Whole);
    };
    let aspects = copy_aspects(capture, image, region.image_subresource.aspect);
    if aspects.is_empty() {
        return Ok(ResourceSpan::Whole);
    }
    let mut end: u64 = 0;
    for aspect in aspects {
        let plane_count = if aspect == godray_model::vulkan::layout::ASPECT_DEPTH_STENCIL {
            2
        } else {
            1
        };
        for plane in 0..plane_count {
            let plane_aspect = match (aspect, plane) {
                (godray_model::vulkan::layout::ASPECT_DEPTH_STENCIL, 0) => {
                    godray_image::ImageAspect::Depth
                }
                (godray_model::vulkan::layout::ASPECT_DEPTH_STENCIL, _) => {
                    godray_image::ImageAspect::Stencil
                }
                _ => {
                    let mut found = None;
                    for candidate in godray_image::ImageAspect::ALL {
                        if godray_model::vulkan::layout::aspect_flag(candidate) == aspect {
                            found = Some(candidate);
                        }
                    }
                    match found {
                        Some(candidate) => candidate,
                        None => continue,
                    }
                }
            };
            let Some(layout) = format.aspect_layout(plane_aspect) else {
                continue;
            };
            let block = if layout.plane().is_some() {
                [1, 1, 1]
            } else {
                [
                    layout.subsample_width,
                    layout.subsample_height,
                    layout.element_depth,
                ]
            };
            let row_len = if region.buffer_row_length == 0 {
                region.image_extent[0]
            } else {
                region.buffer_row_length.max(region.image_extent[0])
            };
            let image_height = if region.buffer_image_height == 0 {
                region.image_extent[1]
            } else {
                region.buffer_image_height.max(region.image_extent[1])
            };
            let row_blocks = u64::from(row_len.div_ceil(block[0]));
            let height_blocks = u64::from(image_height.div_ceil(block[1]));
            let depth_blocks = u64::from(region.image_extent[2].div_ceil(block[2]));
            let element = u64::from(layout.element_bytes);
            let row_bytes = row_blocks.saturating_mul(element);
            let slice_bytes = row_bytes.saturating_mul(height_blocks);
            let layer_bytes = slice_bytes.saturating_mul(depth_blocks);
            let layers = capture
                .image_levels(image)
                .map(|(mip_levels, array_layers)| {
                    u64::from(
                        SubresourceRange::of_layers(region.image_subresource)
                            .normalized(mip_levels, array_layers)
                            .layer_count,
                    )
                })
                .unwrap_or_else(|| u64::from(region.image_subresource.layer_count.max(1)));
            let last = layer_bytes
                .saturating_mul(layers.saturating_sub(1))
                .saturating_add(slice_bytes.saturating_mul(depth_blocks.saturating_sub(1)))
                .saturating_add(row_bytes.saturating_mul(height_blocks.saturating_sub(1)))
                .saturating_add(
                    u64::from(region.image_extent[0].div_ceil(block[0])).saturating_mul(element),
                );
            end = end.max(last);
        }
    }
    if end == 0 {
        return Ok(ResourceSpan::Whole);
    }
    buffer_span(capture, buffer, region.buffer_offset, Some(end))
}

pub(crate) fn captured_buffer_range(
    capture: &Capture,
    address: u64,
    size: u64,
) -> Option<(ObjectId, u64)> {
    let end = address.checked_add(size)?;
    let mut best: Option<(u64, ObjectId, u64)> = None;
    for (&buffer, &base) in &capture.buffer_addresses {
        let Some(Object::Buffer(record)) = capture.objects.get(buffer).map(|entry| &entry.object)
        else {
            continue;
        };
        let buffer_end = base.checked_add(record.size)?;
        if address >= base
            && end <= buffer_end
            && best.is_none_or(|(best_base, _, _)| base >= best_base)
        {
            best = Some((base, buffer, address - base));
        }
    }
    best.map(|(_, buffer, offset)| (buffer, offset))
}

fn read_le_u32(bytes: &[u8], offset: u64) -> Option<u32> {
    let start = usize::try_from(offset).ok()?;
    let end = start.checked_add(4)?;
    Some(u32::from_le_bytes(
        bytes.get(start..end)?.try_into().expect("four bytes"),
    ))
}

fn read_le_u64(bytes: &[u8], offset: u64) -> Option<u64> {
    let start = usize::try_from(offset).ok()?;
    let end = start.checked_add(8)?;
    Some(u64::from_le_bytes(
        bytes.get(start..end)?.try_into().expect("eight bytes"),
    ))
}

fn image_region_span(
    capture: &Capture,
    image: ObjectId,
    layers: SubresourceLayers,
    offset: [i32; 3],
    extent: [u32; 3],
) -> ResourceSpan {
    let Some((mip_levels, array_layers)) = capture.image_levels(image) else {
        return ResourceSpan::Whole;
    };
    let range = SubresourceRange::of_layers(layers).normalized(mip_levels, array_layers);
    let offset = offset.map(|value| u32::try_from(value).unwrap_or(0));
    ResourceSpan::image_region(range, offset, extent)
}

fn blit_extent(offsets: [[i32; 3]; 2]) -> ([u32; 3], [u32; 3]) {
    let mut offset = [0u32; 3];
    let mut extent = [0u32; 3];
    for axis in 0..3 {
        let low = offsets[0][axis].min(offsets[1][axis]);
        let high = offsets[0][axis].max(offsets[1][axis]);
        offset[axis] = u32::try_from(low).unwrap_or(0);
        extent[axis] = u32::try_from(high.saturating_sub(low)).unwrap_or(0);
    }
    (offset, extent)
}

pub(crate) fn image_span(
    capture: &Capture,
    image: ObjectId,
    range: Option<SubresourceRange>,
) -> ResourceSpan {
    let Some(range) = range else {
        return ResourceSpan::Whole;
    };
    match capture.image_layout_levels(image) {
        Some((mip_levels, array_layers)) => {
            ResourceSpan::subresource(range.normalized(mip_levels, array_layers))
        }
        None => ResourceSpan::Whole,
    }
}

fn view_span(capture: &Capture, view: ObjectId) -> ResourceSpan {
    let Some(image) = capture.image_of_view(view) else {
        return ResourceSpan::Whole;
    };
    image_span(capture, image, view_subresource(capture, view))
}

fn address_flags_suffix(flags: u32) -> String {
    match flags {
        0 => String::new(),
        _ => format!(", addressFlags={flags:#x}"),
    }
}

const fn mutates_state(command: &Command) -> bool {
    matches!(
        command,
        Command::BindPipeline { .. }
            | Command::BindPipelineShaderGroup { .. }
            | Command::BindDescriptorSets { .. }
            | Command::SetDescriptorBufferOffsets { .. }
            | Command::BindDescriptorBufferEmbeddedSamplers { .. }
            | Command::PushDescriptorSet { .. }
            | Command::BindResourceHeap { .. }
            | Command::BindSamplerHeap { .. }
            | Command::PushData { .. }
            | Command::BindVertexBuffers { .. }
            | Command::BindIndexBuffer { .. }
            | Command::PushConstants { .. }
            | Command::SetViewport { .. }
            | Command::SetScissor { .. }
            | Command::SetDynamic(_)
            | Command::BindShaders { .. }
            | Command::BindShadingRateImage { .. }
            | Command::BindInvocationMask { .. }
            | Command::BeginVideoCoding { .. }
            | Command::ControlVideoCoding { .. }
            | Command::DecodeVideo { .. }
            | Command::EncodeVideo { .. }
            | Command::EndVideoCoding { .. }
    )
}

impl Event {
    pub fn descriptors(&self, capture: &Capture) -> Vec<ResolvedBinding> {
        let Some(state) = self.state.as_ref() else {
            return Vec::new();
        };
        let sequence = capture.descriptor_sequence(self.submission);
        state.descriptors_at(self.bind_point, capture, sequence)
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct FrameStats {
    pub events: usize,
    pub markers: usize,
    pub passes: usize,
    pub draws: usize,
    pub dispatches: usize,
    pub copies: usize,
    pub clears: usize,
    pub barriers: usize,
    pub queries: usize,
    pub queues: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct QueueDependency {
    pub producer: u32,
    pub semaphore: ObjectId,
    pub value: u64,
    pub wait_stage: u64,
}

#[derive(Clone, Debug)]
pub struct QueueTree {
    pub queue: u32,
    pub label: String,
    pub depth: u32,
    pub family: u32,
    pub index: u32,
    pub dependencies: Vec<QueueDependency>,
}

fn last_device_submission(capture: &Capture, frame: u32) -> Option<(u32, u64)> {
    capture
        .frame_ops_for(frame)
        .filter_map(|operation| match operation {
            FrameOp::Submit(submission) => Some((submission.queue, submission.sequence)),
            _ => None,
        })
        .last()
}

fn bda_write_edge(edge: &ResourceEdge) -> bool {
    edge.span == ResourceSpan::Whole
        && edge.access == ResourceAccess::Write
        && edge.detail.reads == crate::frame::access::bits::NONE
        && edge.detail.writes == crate::frame::access::bits::SHADER_STORAGE_WRITE
}

fn dedup_bda_writes(events: &mut [Event]) {
    let mut emitted: BTreeMap<(u64, ObjectId), (usize, usize)> = BTreeMap::new();
    let mut removals: Vec<(usize, usize)> = Vec::new();
    for (index, event) in events.iter().enumerate() {
        for (edge_index, edge) in event.edges.iter().enumerate() {
            if !bda_write_edge(edge) {
                continue;
            }
            let key = (event.submission, edge.resource);
            if let Some(removal) = emitted.insert(key, (index, edge_index)) {
                removals.push(removal);
            }
        }
    }
    removals.sort_unstable_by(|left, right| right.cmp(left));
    for (event_index, edge_index) in removals {
        events[event_index].edges.remove(edge_index);
    }
}

fn host_acceleration_edges(kind: &godray_model::vulkan::HostEventKind) -> Vec<ResourceEdge> {
    let mut edges = Vec::new();
    macro_rules! read {
        ($resource:expr, $detail:expr) => {{
            let resource: ObjectId = $resource;
            if !resource.is_none() {
                edges.push(ResourceEdge::read(resource).detailed($detail));
            }
        }};
    }
    macro_rules! write {
        ($resource:expr, $detail:expr) => {{
            let resource: ObjectId = $resource;
            if !resource.is_none() {
                edges.push(ResourceEdge::write(resource).detailed($detail));
            }
        }};
    }
    match kind {
        godray_model::vulkan::HostEventKind::BuildAccelerationStructures { builds } => {
            for build in builds {
                write!(
                    build.destination,
                    crate::frame::access::AS_BUILD_WRITE_DETAIL
                );
            }
        }
        godray_model::vulkan::HostEventKind::CopyAccelerationStructure {
            source,
            destination,
            ..
        } => {
            read!(*source, crate::frame::access::AS_COPY_READ_DETAIL);
            write!(*destination, crate::frame::access::AS_COPY_WRITE_DETAIL);
        }
        godray_model::vulkan::HostEventKind::CopyAccelerationStructureToMemory {
            source, ..
        } => read!(*source, crate::frame::access::AS_COPY_READ_DETAIL),
        godray_model::vulkan::HostEventKind::CopyMemoryToAccelerationStructure {
            destination,
            ..
        } => write!(*destination, crate::frame::access::AS_COPY_WRITE_DETAIL),
        godray_model::vulkan::HostEventKind::BuildMicromaps { micromaps } => {
            for micromap in micromaps {
                write!(
                    micromap.destination,
                    crate::frame::access::MICROMAP_BUILD_WRITE_DETAIL
                );
            }
        }
        godray_model::vulkan::HostEventKind::CopyMicromap {
            source,
            destination,
            ..
        } => {
            read!(*source, crate::frame::access::MICROMAP_COPY_READ_DETAIL);
            write!(
                *destination,
                crate::frame::access::MICROMAP_COPY_WRITE_DETAIL
            );
        }
        godray_model::vulkan::HostEventKind::CopyMicromapToMemory { source, .. } => {
            read!(*source, crate::frame::access::MICROMAP_COPY_READ_DETAIL);
        }
        godray_model::vulkan::HostEventKind::CopyMemoryToMicromap { destination, .. } => {
            write!(
                *destination,
                crate::frame::access::MICROMAP_COPY_WRITE_DETAIL
            );
        }
        godray_model::vulkan::HostEventKind::WriteAccelerationStructuresProperties {
            structures,
            ..
        } => {
            for structure in structures {
                read!(*structure, crate::frame::access::AS_COPY_READ_DETAIL);
            }
        }
        godray_model::vulkan::HostEventKind::WriteMicromapsProperties { micromaps, .. } => {
            for micromap in micromaps {
                read!(*micromap, crate::frame::access::MICROMAP_COPY_READ_DETAIL);
            }
        }
        _ => {}
    }
    merge_edges(edges)
}

fn host_image_event(
    capture: &Capture,
    event: &HostImageEvent,
) -> (String, Vec<ResourceEdge>, Vec<SyncPoint>, Vec<DataFlow>) {
    let mut edges = Vec::new();
    let mut syncs = Vec::new();
    let mut flows = Vec::new();
    match &event.op {
        HostImageOp::Transition(transitions) => {
            for transition in transitions {
                syncs.push(SyncPoint::transition(
                    transition.image,
                    image_span(capture, transition.image, Some(transition.range)),
                    transition.old_layout,
                    transition.new_layout,
                ));
            }
        }
        HostImageOp::Upload(writes) => {
            for write in writes {
                edges.push(
                    ResourceEdge::write_span(
                        write.image,
                        image_span(
                            capture,
                            write.image,
                            Some(SubresourceRange::of_layers(write.subresource)),
                        ),
                    )
                    .detailed(crate::frame::access::HOST_WRITE_DETAIL),
                );
            }
        }
        HostImageOp::Download(ranges) => {
            for range in ranges {
                edges.push(
                    ResourceEdge::read_span(
                        range.image,
                        image_span(
                            capture,
                            range.image,
                            Some(SubresourceRange::of_layers(range.subresource)),
                        ),
                    )
                    .detailed(crate::frame::access::HOST_READ_DETAIL),
                );
            }
        }
        HostImageOp::Copy(regions) => {
            for region in regions {
                let source_span = image_span(
                    capture,
                    region.source,
                    Some(SubresourceRange::of_layers(region.source_subresource)),
                );
                let destination_span = image_span(
                    capture,
                    region.destination,
                    Some(SubresourceRange::of_layers(region.destination_subresource)),
                );
                edges.push(
                    ResourceEdge::read_span(region.source, source_span)
                        .detailed(crate::frame::access::HOST_READ_DETAIL),
                );
                edges.push(
                    ResourceEdge::write_span(region.destination, destination_span)
                        .detailed(crate::frame::access::HOST_WRITE_DETAIL),
                );
                flows.push(DataFlow::mixing(
                    region.source,
                    source_span,
                    region.destination,
                    destination_span,
                ));
            }
        }
    }
    let first = event
        .images()
        .first()
        .copied()
        .map(|image| capture.object_label(image))
        .unwrap_or_else(|| "no image".to_owned());
    let label = match &event.op {
        HostImageOp::Transition(transitions) => {
            format!("TransitionImageLayout({} on the host)", transitions.len())
        }
        HostImageOp::Upload(writes) => format!(
            "CopyMemoryToImage({} region(s) into {first}, on the host)",
            writes.len()
        ),
        HostImageOp::Download(ranges) => format!(
            "CopyImageToMemory({} region(s) from {first}, on the host)",
            ranges.len()
        ),
        HostImageOp::Copy(regions) => format!(
            "CopyImageToImage({} region(s) into {first}, on the host)",
            regions.len()
        ),
    };
    (label, merge_edges(edges), merge_syncs(syncs), flows)
}

fn link_dependencies(capture: &Capture, frame: u32, queues: &mut [QueueTree]) {
    let operations: Vec<&FrameOp> = capture.frame_ops_for(frame).collect();
    let mut producers: BTreeMap<ObjectId, Vec<(u64, u32, u64)>> = BTreeMap::new();
    for operation in &operations {
        match operation {
            FrameOp::Submit(submission) => {
                for signal in &submission.signals {
                    producers.entry(signal.semaphore).or_default().push((
                        submission.sequence,
                        submission.queue,
                        signal.value,
                    ));
                }
            }
            FrameOp::Acquire(acquire) => {
                if let Some(semaphore) = acquire.semaphore {
                    producers.entry(semaphore).or_default().push((
                        acquire.sequence,
                        acquire.queue,
                        0,
                    ));
                }
            }
            FrameOp::Present(_)
            | FrameOp::HostEvent(_)
            | FrameOp::EventStates(_)
            | FrameOp::HostImage(_)
            | FrameOp::HostWrite(_)
            | FrameOp::QueryPoolReset(_)
            | FrameOp::SparseBind(_) => {}
        }
    }
    for candidates in producers.values_mut() {
        candidates.sort_by_key(|(sequence, _, _)| *sequence);
    }
    let mut consumers: Vec<(u64, u32, &godray_model::vulkan::SemaphoreSignal)> = Vec::new();
    for operation in &operations {
        match operation {
            FrameOp::Submit(submission) => {
                for wait in &submission.waits {
                    consumers.push((submission.sequence, submission.queue, wait));
                }
            }
            FrameOp::Present(present) => {
                for wait in &present.waits {
                    consumers.push((present.sequence, present.queue, wait));
                }
            }
            FrameOp::Acquire(_)
            | FrameOp::HostEvent(_)
            | FrameOp::EventStates(_)
            | FrameOp::HostImage(_)
            | FrameOp::HostWrite(_)
            | FrameOp::QueryPoolReset(_)
            | FrameOp::SparseBind(_) => {}
        }
    }
    consumers.sort_by_key(|(sequence, _, _)| *sequence);
    let timeline: std::collections::BTreeSet<ObjectId> = capture
        .objects
        .iter()
        .filter_map(|entry| match &entry.object {
            Object::Semaphore(semaphore) if semaphore.timeline => Some(entry.id),
            _ => None,
        })
        .collect();
    let mut consumed: BTreeMap<ObjectId, std::collections::BTreeSet<u64>> = BTreeMap::new();
    for (sequence, queue, wait) in consumers {
        let Some(tree) = queues.iter_mut().find(|tree| tree.queue == queue) else {
            continue;
        };
        let Some(candidates) = producers.get(&wait.semaphore) else {
            continue;
        };
        let is_timeline = timeline.contains(&wait.semaphore);
        let producer = if is_timeline {
            candidates
                .iter()
                .filter(|(candidate_sequence, _, value)| {
                    *candidate_sequence < sequence && *value >= wait.value
                })
                .min_by_key(|(candidate_sequence, _, value)| (*value, *candidate_sequence))
                .map(|(candidate_sequence, _, _)| *candidate_sequence)
        } else {
            let picked = candidates
                .iter()
                .filter(|(candidate_sequence, _, _)| *candidate_sequence < sequence)
                .filter(|(candidate_sequence, _, _)| {
                    !consumed
                        .get(&wait.semaphore)
                        .is_some_and(|used| used.contains(candidate_sequence))
                })
                .min_by_key(|(candidate_sequence, _, _)| *candidate_sequence)
                .map(|(candidate_sequence, queue, _)| (*candidate_sequence, *queue));
            if let Some((candidate_sequence, _)) = picked {
                consumed
                    .entry(wait.semaphore)
                    .or_default()
                    .insert(candidate_sequence);
            }
            picked.map(|(candidate_sequence, _)| candidate_sequence)
        };
        let producer = producer.and_then(|candidate_sequence| {
            candidates
                .iter()
                .find(|(sequence, _, _)| *sequence == candidate_sequence)
                .map(|(_, queue, _)| *queue)
        });
        let Some(producer) = producer else {
            continue;
        };
        if producer == queue {
            continue;
        }
        if tree
            .dependencies
            .iter()
            .any(|entry| entry.semaphore == wait.semaphore && entry.value == wait.value)
        {
            continue;
        }
        tree.dependencies.push(QueueDependency {
            producer,
            semaphore: wait.semaphore,
            value: wait.value,
            wait_stage: wait.stage_mask,
        });
    }
}

pub struct Frame {
    pub frame: u32,
    pub events: Vec<Event>,
    pub roots: Vec<usize>,
    pub draws: Vec<usize>,
    pub queues: Vec<QueueTree>,
    pub warnings: Vec<String>,
    pub unordered: Vec<UnorderedSpan>,
    pub address_patches: Vec<crate::frame::heap::AddressPatch>,
}

type DiscardedSubresource = (ObjectId, godray_image::ImageAspect, u32, u32);

fn apply_pass_discard(
    discarded: &mut std::collections::BTreeSet<DiscardedSubresource>,
    attachments: &[EventAttachment],
) {
    use godray_image::ImageAspect;
    for attachment in attachments {
        if attachment.image.is_none() {
            continue;
        }
        if attachment.usage.contains(AttachmentUsage::COLOR) {
            mark(
                discarded,
                attachment,
                ImageAspect::Color,
                attachment.store_op,
            );
        }
        if attachment.usage.contains(AttachmentUsage::DEPTH_STENCIL) {
            mark(
                discarded,
                attachment,
                ImageAspect::Depth,
                attachment.store_op,
            );
            mark(
                discarded,
                attachment,
                ImageAspect::Stencil,
                attachment.stencil_store_op,
            );
        }
        if let (Some(resolve), Some(range)) = (attachment.resolve, attachment.resolve_subresource) {
            discarded.retain(|key| {
                !(key.0 == resolve
                    && key.1 == ImageAspect::Color
                    && range.covers(godray_model::vulkan::layout::ASPECT_COLOR, key.2, key.3))
            });
        }
    }
}

fn mark(
    discarded: &mut std::collections::BTreeSet<DiscardedSubresource>,
    attachment: &EventAttachment,
    aspect: godray_image::ImageAspect,
    store_op: u32,
) {
    let Some(range) = attachment.subresource else {
        return;
    };
    if range.aspect & aspect_flag(aspect) == 0 {
        return;
    }
    let mip_end = range
        .base_mip_level
        .saturating_add(range.level_count.max(1));
    let layer_end = range
        .base_array_layer
        .saturating_add(range.layer_count.max(1));
    for mip_level in range.base_mip_level..mip_end {
        for array_layer in range.base_array_layer..layer_end {
            let key = (attachment.image, aspect, mip_level, array_layer);
            if store_op == ATTACHMENT_STORE_DONT_CARE {
                discarded.insert(key);
            } else {
                discarded.remove(&key);
            }
        }
    }
}

impl Frame {
    pub fn event(&self, id: u32) -> Option<&Event> {
        self.events
            .binary_search_by_key(&id, |event| event.id.raw())
            .ok()
            .map(|index| &self.events[index])
    }

    pub fn discarded_subresources(&self) -> std::collections::BTreeSet<DiscardedSubresource> {
        let mut discarded: std::collections::BTreeSet<DiscardedSubresource> =
            std::collections::BTreeSet::new();
        let mut open: Vec<usize> = Vec::new();
        for (index, event) in self.events.iter().enumerate() {
            while let Some(&top) = open.last() {
                if event.depth > self.events[top].depth {
                    break;
                }
                open.pop();
                apply_pass_discard(&mut discarded, &self.events[top].attachments);
            }
            if matches!(event.kind, EventKind::Clear | EventKind::HostImage) {
                for edge in &event.edges {
                    if !edge.access.writes() {
                        continue;
                    }
                    let ResourceSpan::Subresource(range) = edge.span else {
                        continue;
                    };
                    let keys: Vec<DiscardedSubresource> = discarded
                        .iter()
                        .filter(|key| {
                            key.0 == edge.resource && range.covers(aspect_flag(key.1), key.2, key.3)
                        })
                        .copied()
                        .collect();
                    for key in keys {
                        discarded.remove(&key);
                    }
                }
            }
            if let EventKind::Pass = event.kind {
                open.push(index);
            }
        }
        while let Some(index) = open.pop() {
            apply_pass_discard(&mut discarded, &self.events[index].attachments);
        }
        discarded
    }

    pub fn build(capture: &Capture, frame: u32) -> Result<Self, crate::frame::Error> {
        let mut walker = Walker::new(capture);
        walker.capture_frame = frame;
        walker.walk_operations(frame, true)?;
        validate_event_bindings(capture, &walker.events)?;
        dedup_bda_writes(&mut walker.events);
        let mut queues = walker.queues;
        link_dependencies(capture, frame, &mut queues);
        if let Some(budget) = walker.budget {
            return Err(crate::frame::Error::CommandBudget {
                recording: budget.recording,
                ordinal: budget.ordinal,
                limit: MAX_EXECUTED_COMMANDS,
            });
        }
        let mut warnings = walker.warnings;
        let unordered =
            crate::frame::order::analyze(capture, frame, &walker.events, &mut warnings)?;
        let address_patches = walker.heap.address_patches();
        Ok(Self {
            frame,
            events: walker.events,
            roots: walker.roots,
            draws: walker.draws,
            queues,
            warnings,
            unordered,
            address_patches,
        })
    }

    pub(crate) fn walk_events(
        capture: &Capture,
        frame: u32,
    ) -> Result<Vec<Event>, crate::frame::Error> {
        let mut walker = Walker::new(capture);
        walker.capture_frame = frame;
        walker.walk_operations(frame, false)?;
        validate_event_bindings(capture, &walker.events)?;
        if let Some(budget) = walker.budget {
            return Err(crate::frame::Error::CommandBudget {
                recording: budget.recording,
                ordinal: budget.ordinal,
                limit: MAX_EXECUTED_COMMANDS,
            });
        }
        Ok(walker.events)
    }

    pub fn queue_of(&self, event: usize) -> Option<&QueueTree> {
        let queue = self.events.get(event)?.queue;
        self.queues.iter().find(|tree| tree.queue == queue)
    }

    pub fn root_of(&self, event: usize) -> Option<usize> {
        let mut cursor = event;
        loop {
            let parent = self.events.get(cursor)?.parent;
            match parent {
                Some(parent) => cursor = parent,
                None => return Some(cursor),
            }
        }
    }

    pub fn stats(&self) -> FrameStats {
        let mut stats = FrameStats::default();
        for event in &self.events {
            stats.events += 1;
            match event.kind {
                EventKind::Marker => stats.markers += 1,
                EventKind::Pass | EventKind::Subpass => stats.passes += 1,
                EventKind::Draw => stats.draws += 1,
                EventKind::Dispatch => stats.dispatches += 1,
                EventKind::Copy => stats.copies += 1,
                EventKind::Clear => stats.clears += 1,
                EventKind::Barrier => stats.barriers += 1,
                EventKind::Query => stats.queries += 1,
                EventKind::Queue => stats.queues += 1,
                EventKind::Event
                | EventKind::Condition
                | EventKind::Execute
                | EventKind::Label
                | EventKind::Acquire
                | EventKind::Present
                | EventKind::SparseBind
                | EventKind::HostImage
                | EventKind::HostWrite
                | EventKind::Bind
                | EventKind::Snapshot
                | EventKind::Video => {}
            }
        }
        stats
    }

    pub fn draws(&self) -> impl Iterator<Item = &Event> {
        self.draws.iter().map(|index| &self.events[*index])
    }
}

struct CachedState {
    serial: u64,
    state: std::sync::Arc<DrawState>,
}

struct SavedState {
    state: DrawState,
    serial: u64,
}

struct PassLayout {
    image: ObjectId,
    span: ResourceSpan,
    layout: u32,
    final_layout: u32,
}

struct Walker<'a> {
    capture: &'a Capture,
    events: Vec<Event>,
    roots: Vec<usize>,
    draws: Vec<usize>,
    stack: Vec<(usize, EventKind)>,
    state: DrawState,
    state_serial: u64,
    cached_state: Option<CachedState>,
    saved: Vec<SavedState>,
    targets: Vec<ObjectId>,
    depth_target: Option<ObjectId>,
    attachments: Vec<EventAttachment>,
    pass_layouts: BTreeMap<u32, PassLayout>,
    current_render_pass: Option<ObjectId>,
    current_framebuffer: Option<ObjectId>,
    current_attachments: Vec<ObjectId>,
    current_subpass: u32,
    pass_clear_values: Vec<godray_image::ClearValue>,
    render_area: [u32; 4],
    view_mask: u32,
    layer_count: u32,
    custom_resolve: bool,
    next_event: u32,
    visiting: Vec<u32>,
    queue: u32,
    submission: u64,
    secondary_depth: u32,
    queue_roots: BTreeMap<u32, usize>,
    queues: Vec<QueueTree>,
    command_ordinal: Option<u32>,
    ordinal_count: u32,
    recording: u32,
    recording_index: u32,
    command_key: Option<(u32, u32)>,
    budget: Option<CommandBudget>,
    capture_frame: u32,
    snapshots_injected: bool,
    warnings: Vec<String>,
    warning_seen: std::collections::HashSet<String>,
    bda: crate::frame::bda::BdaModel,
    heap: crate::frame::heap::HeapModel,
    acceleration_structures: BTreeMap<u64, ObjectId>,
    optical_flow_bindings: BTreeMap<ObjectId, [Option<(ObjectId, u32)>; 9]>,
}

impl<'a> Walker<'a> {
    fn new(capture: &'a Capture) -> Self {
        let mut acceleration_structures = BTreeMap::new();
        for entry in capture.objects.iter() {
            let Object::AccelerationStructure(structure) = &entry.object else {
                continue;
            };
            if structure.device_address != 0 {
                acceleration_structures.insert(structure.device_address, entry.id);
            }
            if let Some(nv) = &structure.nv
                && nv.handle != 0
            {
                acceleration_structures.insert(nv.handle, entry.id);
            }
        }
        Self {
            capture,
            events: Vec::new(),
            roots: Vec::new(),
            draws: Vec::new(),
            stack: Vec::new(),
            state: DrawState::default(),
            state_serial: 0,
            cached_state: None,
            saved: Vec::new(),
            targets: Vec::new(),
            depth_target: None,
            attachments: Vec::new(),
            pass_layouts: BTreeMap::new(),
            current_render_pass: None,
            current_framebuffer: None,
            current_attachments: Vec::new(),
            current_subpass: 0,
            pass_clear_values: Vec::new(),
            render_area: [0; 4],
            view_mask: 0,
            layer_count: 0,
            custom_resolve: false,
            next_event: 0,
            visiting: Vec::new(),
            queue: 0,
            submission: 0,
            secondary_depth: 0,
            queue_roots: BTreeMap::new(),
            queues: Vec::new(),
            command_ordinal: None,
            ordinal_count: 0,
            recording: 0,
            recording_index: 0,
            command_key: None,
            budget: None,
            capture_frame: 0,
            snapshots_injected: false,
            warnings: Vec::new(),
            warning_seen: std::collections::HashSet::new(),
            bda: crate::frame::bda::BdaModel::build(capture),
            heap: crate::frame::heap::HeapModel::new(capture),
            acceleration_structures,
            optical_flow_bindings: BTreeMap::new(),
        }
    }

    fn build_range_parameters(
        &self,
        build: &AccelerationStructureBuild,
        geometry_index: usize,
    ) -> Option<(u32, u32)> {
        match &build.ranges {
            BuildRanges::Direct(ranges) => ranges
                .get(geometry_index)
                .map(|range| (range.primitive_count, range.primitive_offset)),
            BuildRanges::Indirect {
                indirect,
                max_primitive_counts,
            } => {
                let maximum = max_primitive_counts.get(geometry_index).copied()?;
                let content = self.heap.buffer_bytes(
                    self.capture,
                    self.capture_frame,
                    self.submission,
                    indirect.address.buffer,
                )?;
                let base = indirect.address.offset.checked_add(
                    u64::try_from(geometry_index)
                        .ok()?
                        .checked_mul(u64::from(indirect.stride))?,
                )?;
                let count = read_le_u32(&content, base)?.min(maximum);
                let offset = read_le_u32(&content, base.checked_add(4)?)?;
                Some((count, offset))
            }
        }
    }

    fn buffer_content(&self, buffer: ObjectId) -> Option<std::rc::Rc<Vec<u8>>> {
        if let Some(content) =
            self.heap
                .buffer_bytes(self.capture, self.capture_frame, self.submission, buffer)
        {
            return Some(content);
        }
        let snapshot = self
            .capture
            .resource_content(self.capture_frame, buffer)?
            .preferred()?;
        match &snapshot.content {
            godray_model::vulkan::Content::Buffer { data, .. } => {
                Some(std::rc::Rc::new(data.clone()))
            }
            _ => None,
        }
    }

    fn instance_reference_buffer(
        &self,
        references: &mut BTreeSet<ObjectId>,
        instances: &BufferSlice,
        array_of_pointers: bool,
        primitive_index: u64,
    ) {
        let Some(content) = self.buffer_content(instances.buffer) else {
            return;
        };
        let reference = if array_of_pointers {
            let Some(pointer_offset) = instances
                .offset
                .checked_add(primitive_index.saturating_mul(8))
            else {
                return;
            };
            let Some(pointer) = read_le_u64(&content, pointer_offset) else {
                return;
            };
            let Some((buffer, offset)) = captured_buffer_range(self.capture, pointer, 64) else {
                return;
            };
            let Some(target) = self.buffer_content(buffer) else {
                return;
            };
            let Some(reference) = read_le_u64(&target, offset.saturating_add(56)) else {
                return;
            };
            reference
        } else {
            let Some(offset) = instances
                .offset
                .checked_add(primitive_index.saturating_mul(64))
                .and_then(|offset| offset.checked_add(56))
            else {
                return;
            };
            let Some(reference) = read_le_u64(&content, offset) else {
                return;
            };
            reference
        };
        if let Some(&structure) = self.acceleration_structures.get(&reference) {
            references.insert(structure);
        }
    }

    fn acceleration_structure_references(
        &self,
        build: &AccelerationStructureBuild,
    ) -> BTreeSet<ObjectId> {
        let mut references = BTreeSet::new();
        for (geometry_index, geometry) in build.geometries.iter().enumerate() {
            let BuildGeometry::Instances {
                instances,
                array_of_pointers,
                ..
            } = geometry
            else {
                continue;
            };
            if instances.buffer.is_none() {
                continue;
            }
            let Some((count, offset)) = self.build_range_parameters(build, geometry_index) else {
                continue;
            };
            for index in 0..u64::from(count) {
                let Some(primitive_index) = u64::from(offset).checked_add(index) else {
                    break;
                };
                self.instance_reference_buffer(
                    &mut references,
                    instances,
                    *array_of_pointers,
                    primitive_index,
                );
            }
        }
        references
    }

    fn walk_operations(
        &mut self,
        frame: u32,
        inject_snapshots: bool,
    ) -> Result<(), crate::frame::Error> {
        let capture = self.capture;
        for operation in capture.frame_ops_for(frame) {
            if inject_snapshots
                && !self.snapshots_injected
                && matches!(operation, FrameOp::Present(_))
            {
                self.inject_snapshot_reads(capture, frame);
                self.snapshots_injected = true;
            }
            if self.budget.is_some() {
                break;
            }
            let (queue, submission) = match operation {
                FrameOp::Submit(submission) => (submission.queue, submission.sequence),
                FrameOp::Acquire(acquire) => (acquire.queue, acquire.sequence),
                FrameOp::Present(present) => (present.queue, present.sequence),
                FrameOp::HostEvent(event) => (HOST_QUEUE, event.sequence),
                FrameOp::EventStates(states) => (HOST_QUEUE, states.sequence),
                FrameOp::HostImage(event) => (HOST_QUEUE, event.sequence),
                FrameOp::HostWrite(write) => (HOST_QUEUE, write.sequence),
                FrameOp::QueryPoolReset(reset) => (HOST_QUEUE, reset.sequence),
                FrameOp::SparseBind(bind) => (bind.queue, bind.sequence),
            };
            self.command_ordinal = None;
            self.enter_queue(queue, submission);
            self.heap.advance_to(submission);
            match operation {
                FrameOp::Submit(submission) => {
                    for recording in &submission.command_buffers {
                        self.begin_command_buffer();
                        self.walk_recording(recording.recording)?;
                    }
                }
                FrameOp::Acquire(acquire) => {
                    self.begin_command_buffer();
                    let label = format!(
                        "Acquire {} image {}",
                        capture.object_label(acquire.swapchain),
                        acquire.image_index
                    );
                    let edges = if acquire.image.is_none() {
                        Vec::new()
                    } else {
                        vec![ResourceEdge::write(acquire.image)]
                    };
                    self.push_leaf_with(EventKind::Acquire, label, edges);
                }
                FrameOp::Present(present) => {
                    self.begin_command_buffer();
                    let label = if present.swapchains.len() == 1 {
                        let entry = present.swapchains[0];
                        format!(
                            "Present {} image {}",
                            capture.object_label(entry.swapchain),
                            entry.image_index
                        )
                    } else {
                        format!("Present {} swapchains", present.swapchains.len())
                    };
                    let edges: Vec<ResourceEdge> = present
                        .swapchains
                        .iter()
                        .filter(|entry| !entry.image.is_none())
                        .map(|entry| ResourceEdge::read(entry.image))
                        .collect();
                    self.push_leaf_with(EventKind::Present, label, edges);
                }
                FrameOp::HostEvent(event) => {
                    if let godray_model::vulkan::HostEventKind::OpticalFlowBind {
                        session,
                        binding,
                        view,
                        layout,
                    } = &event.kind
                    {
                        let slots = self
                            .optical_flow_bindings
                            .entry(*session)
                            .or_insert([None; 9]);
                        if *binding >= 1 && *binding < 9 {
                            slots[*binding as usize] =
                                (!view.is_none()).then_some((*view, *layout));
                        }
                        if event.frame_index != frame {
                            continue;
                        }
                    }
                    self.begin_command_buffer();
                    let (kind, label) = match &event.kind {
                        godray_model::vulkan::HostEventKind::Event { event: target, set } => {
                            let action = if *set { "SetEvent" } else { "ResetEvent" };
                            (
                                EventKind::Event,
                                format!("{action} {} on the host", capture.object_label(*target)),
                            )
                        }
                        godray_model::vulkan::HostEventKind::FenceWait { fences, all } => {
                            let names = fences
                                .iter()
                                .filter(|fence| !fence.is_none())
                                .map(|fence| capture.object_label(*fence))
                                .collect::<Vec<_>>()
                                .join(" ");
                            (
                                EventKind::Event,
                                format!(
                                    "Wait for {} fence(s) {names} on the host",
                                    if *all { "all" } else { "any" }
                                ),
                            )
                        }
                        godray_model::vulkan::HostEventKind::SemaphoreWait { semaphores } => {
                            let names = semaphores
                                .iter()
                                .map(|(semaphore, value)| {
                                    format!("{} to {}", capture.object_label(*semaphore), value)
                                })
                                .collect::<Vec<_>>()
                                .join(" ");
                            (
                                EventKind::Event,
                                format!("Wait for semaphore(s) {names} on the host"),
                            )
                        }
                        godray_model::vulkan::HostEventKind::QueueIdle { queue } => (
                            EventKind::Event,
                            format!("Wait for queue {queue} idle on the host"),
                        ),
                        godray_model::vulkan::HostEventKind::SemaphoreSignal {
                            semaphore,
                            value,
                        } => (
                            EventKind::Event,
                            format!(
                                "Signal semaphore {} to {value} on the host",
                                capture.object_label(*semaphore)
                            ),
                        ),
                        godray_model::vulkan::HostEventKind::FenceReset { fences } => {
                            let names = fences
                                .iter()
                                .filter(|fence| !fence.is_none())
                                .map(|fence| capture.object_label(*fence))
                                .collect::<Vec<_>>()
                                .join(" ");
                            (
                                EventKind::Event,
                                format!("Reset fence(s) {names} on the host"),
                            )
                        }
                        godray_model::vulkan::HostEventKind::EventWait { event: target } => (
                            EventKind::Event,
                            format!(
                                "Wait for event {} on the host",
                                capture.object_label(*target)
                            ),
                        ),
                        godray_model::vulkan::HostEventKind::OpticalFlowBind {
                            session,
                            binding,
                            view,
                            layout,
                        } => (
                            EventKind::Event,
                            format!(
                                "Bind {} to binding point {binding} of {} with layout {layout} on the host",
                                capture.object_label(*view),
                                capture.object_label(*session)
                            ),
                        ),
                        godray_model::vulkan::HostEventKind::VideoSessionParametersUpdate {
                            parameters,
                            update,
                        } => (
                            EventKind::Video,
                            format!(
                                "Update {} video session parameters to sequence {} on the host",
                                capture.object_label(*parameters),
                                update.update_sequence_count
                            ),
                        ),
                        godray_model::vulkan::HostEventKind::GpaClockMode { device, info } => (
                            EventKind::Query,
                            format!(
                                "Set device {device} GPA clock mode {} (memory {}, engine {}) on the host",
                                godray_model::vulkan::gpa::clock_mode_name(info.clock_mode),
                                info.memory_clock_ratio_to_peak,
                                info.engine_clock_ratio_to_peak
                            ),
                        ),
                        godray_model::vulkan::HostEventKind::GpaDeviceClockInfo {
                            device,
                            info,
                        } => (
                            EventKind::Query,
                            format!(
                                "Query device {device} GPA clocks memory {} MHz ({}) engine {} MHz ({}) on the host",
                                info.memory_clock_frequency,
                                info.memory_clock_ratio_to_peak,
                                info.engine_clock_frequency,
                                info.engine_clock_ratio_to_peak
                            ),
                        ),
                        godray_model::vulkan::HostEventKind::GpaSessionReset { session } => (
                            EventKind::Query,
                            format!("Reset {} on the host", capture.object_label(*session)),
                        ),
                        godray_model::vulkan::HostEventKind::GpaSessionStatus {
                            session,
                            status,
                        } => {
                            let status_text = match *status {
                                0 => "ready",
                                1 => "not ready",
                                _ => "failed",
                            };
                            (
                                EventKind::Query,
                                format!(
                                    "Query {} status {status_text} on the host",
                                    capture.object_label(*session)
                                ),
                            )
                        }
                        godray_model::vulkan::HostEventKind::GpaSessionResults {
                            session,
                            sample_id,
                            size,
                            data,
                        } => (
                            EventKind::Query,
                            format!(
                                "Read {} sample {sample_id} results ({size} bytes, {} captured) on the host",
                                capture.object_label(*session),
                                data.len()
                            ),
                        ),
                        godray_model::vulkan::HostEventKind::BuildAccelerationStructures {
                            builds,
                        } => (
                            EventKind::Copy,
                            format!(
                                "BuildAccelerationStructures({} structures) on the host",
                                builds.len()
                            ),
                        ),
                        godray_model::vulkan::HostEventKind::CopyAccelerationStructure {
                            source,
                            destination,
                            mode,
                        } => (
                            EventKind::Copy,
                            format!(
                                "CopyAccelerationStructure(mode {mode}) from {} to {} on the host",
                                capture.object_label(*source),
                                capture.object_label(*destination)
                            ),
                        ),
                        godray_model::vulkan::HostEventKind::CopyAccelerationStructureToMemory {
                            source,
                            mode,
                            size,
                        } => (
                            EventKind::Copy,
                            format!(
                                "CopyAccelerationStructureToMemory(mode {mode}, {size} bytes) from {} on the host",
                                capture.object_label(*source)
                            ),
                        ),
                        godray_model::vulkan::HostEventKind::CopyMemoryToAccelerationStructure {
                            destination,
                            mode,
                            data,
                        } => (
                            EventKind::Copy,
                            format!(
                                "CopyMemoryToAccelerationStructure(mode {mode}, {} bytes) to {} on the host",
                                data.len(),
                                capture.object_label(*destination)
                            ),
                        ),
                        godray_model::vulkan::HostEventKind::BuildMicromaps { micromaps } => (
                            EventKind::Copy,
                            format!(
                                "BuildMicromaps({} micromaps) on the host",
                                micromaps.len()
                            ),
                        ),
                        godray_model::vulkan::HostEventKind::CopyMicromap {
                            source,
                            destination,
                            mode,
                        } => (
                            EventKind::Copy,
                            format!(
                                "CopyMicromap(mode {mode}) from {} to {} on the host",
                                capture.object_label(*source),
                                capture.object_label(*destination)
                            ),
                        ),
                        godray_model::vulkan::HostEventKind::CopyMicromapToMemory {
                            source,
                            mode,
                            size,
                        } => (
                            EventKind::Copy,
                            format!(
                                "CopyMicromapToMemory(mode {mode}, {size} bytes) from {} on the host",
                                capture.object_label(*source)
                            ),
                        ),
                        godray_model::vulkan::HostEventKind::CopyMemoryToMicromap {
                            destination,
                            mode,
                            data,
                        } => (
                            EventKind::Copy,
                            format!(
                                "CopyMemoryToMicromap(mode {mode}, {} bytes) to {} on the host",
                                data.len(),
                                capture.object_label(*destination)
                            ),
                        ),
                        godray_model::vulkan::HostEventKind::WriteAccelerationStructuresProperties {
                            structures,
                            query_type,
                            values,
                        } => (
                            EventKind::Query,
                            format!(
                                "WriteAccelerationStructuresProperties({} structures, type {query_type}, {} values) on the host",
                                structures.len(),
                                values.len()
                            ),
                        ),
                        godray_model::vulkan::HostEventKind::WriteMicromapsProperties {
                            micromaps,
                            query_type,
                            values,
                        } => (
                            EventKind::Query,
                            format!(
                                "WriteMicromapsProperties({} micromaps, type {query_type}, {} values) on the host",
                                micromaps.len(),
                                values.len()
                            ),
                        ),
                        godray_model::vulkan::HostEventKind::ExternalComputeQueueData {
                            queue,
                            device_index,
                            data,
                        } => (
                            EventKind::Query,
                            format!(
                                "Read external compute queue {} data for device {device_index} ({} bytes) on the host",
                                capture.object_label(*queue),
                                data.len()
                            ),
                        ),
                        godray_model::vulkan::HostEventKind::DeferredOperationCreate { operation } => (
                            EventKind::Event,
                            format!("Create {} on the host", capture.object_label(*operation)),
                        ),
                        godray_model::vulkan::HostEventKind::DeferredOperationDestroy {
                            operation,
                        } => (
                            EventKind::Event,
                            format!("Destroy {} on the host", capture.object_label(*operation)),
                        ),
                        godray_model::vulkan::HostEventKind::DeferredOperationSubmit {
                            operation,
                            kind,
                            count,
                        } => (
                            EventKind::Copy,
                            format!(
                                "Submit deferred {} ({count} item(s)) to {} on the host",
                                kind.name(),
                                capture.object_label(*operation)
                            ),
                        ),
                        godray_model::vulkan::HostEventKind::DeferredOperationMaxConcurrency {
                            operation,
                            concurrency,
                        } => (
                            EventKind::Query,
                            format!(
                                "Query max concurrency {concurrency} of {} on the host",
                                capture.object_label(*operation)
                            ),
                        ),
                        godray_model::vulkan::HostEventKind::DeferredOperationJoin {
                            operation,
                            result,
                        } => (
                            EventKind::Event,
                            format!(
                                "Join {} returned result {result} on the host",
                                capture.object_label(*operation)
                            ),
                        ),
                        godray_model::vulkan::HostEventKind::DeferredOperationResult {
                            operation,
                            result,
                        } => (
                            EventKind::Query,
                            format!(
                                "Query {} result {result} on the host",
                                capture.object_label(*operation)
                            ),
                        ),
                    };
                    let edges = host_acceleration_edges(&event.kind);
                    let index = self.push_leaf_with(kind, label, edges);
                    if let godray_model::vulkan::HostEventKind::Event { event: target, set } =
                        &event.kind
                    {
                        self.events[index].device_event = match set {
                            true => Some(DeviceEvent::HostSet { event: *target }),
                            false => Some(DeviceEvent::HostReset { event: *target }),
                        };
                    }
                    if let godray_model::vulkan::HostEventKind::EventWait { event: target } =
                        &event.kind
                    {
                        self.events[index].device_event =
                            Some(DeviceEvent::HostWait { event: *target });
                    }
                }
                FrameOp::EventStates(states) => {
                    self.begin_command_buffer();
                    let signaled = states.states.iter().filter(|(_, set)| *set).count();
                    let label = format!(
                        "Event states at frame start ({signaled} of {} signaled)",
                        states.states.len()
                    );
                    self.push_leaf_with(EventKind::Marker, label, Vec::new());
                }
                FrameOp::HostImage(event) => {
                    self.begin_command_buffer();
                    let (label, edges, syncs, flows) = host_image_event(capture, event);
                    let index = self.push_leaf_syncs(EventKind::HostImage, label, edges, syncs);
                    self.events[index].flows = flows;
                }
                FrameOp::HostWrite(write) => {
                    self.begin_command_buffer();
                    let label = format!(
                        "write {} byte(s) at {} of {} on the host",
                        write.data.len(),
                        write.offset,
                        capture.object_label(write.resource)
                    );
                    let span = buffer_span(
                        capture,
                        write.resource,
                        write.offset,
                        Some(write.data.len() as u64),
                    )?;
                    self.push_leaf_with(
                        EventKind::HostWrite,
                        label,
                        vec![
                            ResourceEdge::write_span(write.resource, span)
                                .detailed(crate::frame::access::HOST_WRITE_DETAIL),
                        ],
                    );
                }
                FrameOp::QueryPoolReset(reset) => {
                    self.begin_command_buffer();
                    let label = format!(
                        "Reset {} queries of {} on the host",
                        reset.count,
                        capture.object_label(reset.pool)
                    );
                    self.push_leaf_with(EventKind::Query, label, Vec::new());
                }
                FrameOp::SparseBind(bind) => {
                    if bind.frame_index != frame {
                        continue;
                    }
                    self.begin_command_buffer();
                    let count = bind.buffers.len() + bind.opaque_images.len() + bind.images.len();
                    let label = format!("Bind sparse memory for {count} resources");
                    self.push_leaf_with(EventKind::SparseBind, label, Vec::new());
                }
            }
        }
        if inject_snapshots && !self.snapshots_injected {
            self.inject_snapshot_reads(capture, frame);
        }
        Ok(())
    }

    fn begin_command_buffer(&mut self) {
        if self
            .stack
            .iter()
            .any(|(_, kind)| *kind != EventKind::Marker)
        {
            self.warning(
                "a command buffer begins while marker, pass or condition events are still open, so they were closed"
                    .to_owned(),
            );
            self.stack.clear();
        }
        self.state_serial = self.state_serial.wrapping_add(1);
        self.state = DrawState::default();
        self.saved.clear();
        self.clear_pass();
    }

    fn enter_queue(&mut self, queue: u32, submission: u64) {
        if queue != self.queue && !self.stack.is_empty() {
            self.warning(
                "the frame leaves marker or pass events open across submissions, so they were closed"
                    .to_owned(),
            );
            self.stack.clear();
        }
        self.queue = queue;
        self.submission = submission;
        if self.queue_roots.contains_key(&queue) {
            return;
        }
        let info = self.capture.queues.get(&queue);
        let label = match info {
            Some(info) => format!(
                "queue {} (family {}, index {})",
                queue, info.family, info.index
            ),
            None if queue == HOST_QUEUE => "host".to_owned(),
            None => format!("queue {queue}"),
        };
        let tree = QueueTree {
            queue,
            label: label.clone(),
            depth: 0,
            family: info.map(|info| info.family).unwrap_or(0),
            index: info.map(|info| info.index).unwrap_or(0),
            dependencies: Vec::new(),
        };
        let index = self.push_event(EventKind::Queue, label);
        self.queue_roots.insert(queue, index);
        self.queues.push(tree);
    }

    fn pass_scope(&self) -> Option<(usize, u32)> {
        let (pass, _) = self
            .stack
            .iter()
            .rev()
            .find(|(_, kind)| *kind == EventKind::Pass)?;
        Some((*pass, self.current_subpass))
    }

    fn push_event(&mut self, kind: EventKind, label: String) -> usize {
        let parent = self
            .stack
            .last()
            .map(|(index, _)| *index)
            .or_else(|| self.queue_roots.get(&self.queue).copied());
        let depth = match parent {
            None => 0,
            Some(_) => self.stack.len() as u32 + 1,
        };
        let index = self.events.len();
        let command_end = self
            .command_ordinal
            .map_or(self.ordinal_count, |ordinal| ordinal.saturating_add(1));
        self.events.push(Event {
            id: EventId::from_raw(self.next_event),
            parent,
            depth,
            kind,
            label,
            queue: self.queue,
            submission: self.submission,
            command: self.command_key,
            pipeline: None,
            bind_point: GRAPHICS_BIND_POINT,
            targets: if carries_pass(kind) {
                self.targets.clone()
            } else {
                Vec::new()
            },
            depth_target: if carries_pass(kind) {
                self.depth_target
            } else {
                None
            },
            attachments: if carries_pass(kind) {
                self.attachments.clone()
            } else {
                Vec::new()
            },
            render_area: self.render_area,
            view_mask: if carries_pass(kind) {
                self.view_mask
            } else {
                0
            },
            layer_count: if carries_pass(kind) {
                self.layer_count
            } else {
                0
            },
            edges: Vec::new(),
            syncs: Vec::new(),
            close_edges: Vec::new(),
            close_syncs: Vec::new(),
            flows: Vec::new(),
            state: None,
            query: None,
            draw: None,
            pass: self.pass_scope(),
            render_pass: None,
            framebuffer: None,
            device_event: None,
            optical_flow_regions: None,
            command_end,
            close_command_end: command_end,
            in_secondary: self.secondary_depth > 0,
        });
        self.next_event += 1;
        if parent.is_none() {
            self.roots.push(index);
        }
        index
    }

    fn push_leaf(&mut self, kind: EventKind, label: String) -> usize {
        let bind_point = match kind {
            EventKind::Dispatch => COMPUTE_BIND_POINT,
            _ => GRAPHICS_BIND_POINT,
        };
        self.push_leaf_at(kind, label, bind_point)
    }

    fn push_leaf_at(&mut self, kind: EventKind, label: String, bind_point: u32) -> usize {
        let index = self.push_event(kind, label);
        self.events[index].bind_point = bind_point;
        if kind == EventKind::Draw || kind == EventKind::Dispatch {
            self.draws.push(index);
            let snapshot = self.snapshot();
            self.events[index].pipeline = snapshot.pipeline_at(bind_point);
            self.events[index].state = Some(snapshot);
        }
        index
    }

    fn snapshot(&mut self) -> std::sync::Arc<DrawState> {
        if let Some(cached) = self.cached_state.as_ref()
            && cached.serial == self.state_serial
        {
            return std::sync::Arc::clone(&cached.state);
        }
        let state = std::sync::Arc::new(self.state.clone());
        self.cached_state = Some(CachedState {
            serial: self.state_serial,
            state: std::sync::Arc::clone(&state),
        });
        state
    }

    fn push_leaf_with(
        &mut self,
        kind: EventKind,
        label: String,
        edges: Vec<ResourceEdge>,
    ) -> usize {
        self.heap.apply_event_writes(self.capture, &edges);
        let index = self.push_leaf(kind, label);
        self.events[index].edges = edges;
        index
    }

    fn push_leaf_with_at(
        &mut self,
        kind: EventKind,
        label: String,
        edges: Vec<ResourceEdge>,
        bind_point: u32,
    ) -> usize {
        self.heap.apply_event_writes(self.capture, &edges);
        let index = self.push_leaf_at(kind, label, bind_point);
        self.events[index].edges = edges;
        index
    }

    fn push_leaf_syncs(
        &mut self,
        kind: EventKind,
        label: String,
        edges: Vec<ResourceEdge>,
        syncs: Vec<SyncPoint>,
    ) -> usize {
        let index = self.push_leaf_with(kind, label, edges);
        self.events[index].syncs = syncs;
        index
    }

    fn open(&mut self, kind: EventKind, label: String) {
        let index = self.push_event(kind, label);
        self.stack.push((index, kind));
    }

    fn open_with(&mut self, kind: EventKind, label: String, edges: Vec<ResourceEdge>) -> usize {
        self.heap.apply_event_writes(self.capture, &edges);
        let index = self.push_event(kind, label);
        self.events[index].edges = edges;
        self.stack.push((index, kind));
        index
    }

    fn open_subpass_with(&mut self, edges: Vec<ResourceEdge>, syncs: Vec<SyncPoint>) {
        let label = format!(
            "Subpass {} ({})",
            self.current_subpass,
            self.target_labels()
        );
        let index = self.open_with(EventKind::Subpass, label, edges);
        self.events[index].syncs = syncs;
    }

    fn close_if_open(&mut self, kind: EventKind) {
        if self.stack.iter().any(|(_, candidate)| *candidate == kind) {
            self.close(kind);
        }
    }

    fn close(&mut self, kind: EventKind) {
        match self
            .stack
            .iter()
            .rposition(|(_, candidate)| *candidate == kind)
        {
            Some(position) => {
                if position + 1 < self.stack.len() {
                    let skipped = self.stack.len() - position - 1;
                    self.warning(format!(
                        "{kind_name} ended while {skipped} nested event(s) were still open, so they were closed",
                        kind_name = kind.name()
                    ));
                }
                let closed: Vec<usize> = self
                    .stack
                    .drain(position..)
                    .map(|(index, _)| index)
                    .collect();
                self.stamp_close(closed);
            }
            None => {
                self.push_leaf(
                    EventKind::Label,
                    format!("unbalanced {} end with no matching begin", kind.name()),
                );
            }
        }
    }

    fn stamp_close(&mut self, closed: impl IntoIterator<Item = usize>) {
        let ordinal = self
            .command_ordinal
            .map_or(self.ordinal_count, |ordinal| ordinal.saturating_add(1));
        for index in closed {
            if let Some(event) = self.events.get_mut(index) {
                event.close_command_end = ordinal;
            }
        }
    }

    fn inject_snapshot_reads(&mut self, capture: &Capture, frame: u32) {
        let resources = crate::frame::bda::end_snapshot_resources(capture, frame);
        if resources.is_empty() {
            return;
        }
        let mut device_edges = Vec::new();
        let mut device_syncs = Vec::new();
        let mut host_edges = Vec::new();
        let masks = SyncMasks::of(
            crate::frame::access::stage::ALL_COMMANDS,
            crate::frame::access::bits::MEMORY_WRITE,
            0,
            crate::frame::access::stage::TRANSFER,
            crate::frame::access::bits::TRANSFER_READ,
            0,
        );
        for (resource, route) in resources {
            match route {
                crate::frame::bda::SnapshotRoute::Device => {
                    device_edges.push(
                        ResourceEdge::read(resource)
                            .detailed(crate::frame::access::TRANSFER_READ_DETAIL),
                    );
                    device_syncs.push(SyncPoint::masked(resource, ResourceSpan::Whole, masks));
                }
                crate::frame::bda::SnapshotRoute::Host => {
                    host_edges.push(
                        ResourceEdge::read(resource)
                            .detailed(crate::frame::access::HOST_READ_DETAIL),
                    );
                }
            }
        }
        self.stack.clear();
        if !device_edges.is_empty() {
            let anchor = last_device_submission(capture, frame).or_else(|| {
                let queue = capture.queues.keys().copied().min()?;
                let latest = capture
                    .frame_ops_for(frame)
                    .map(FrameOp::sequence)
                    .max()
                    .unwrap_or(0);
                Some((queue, latest.saturating_add(1)))
            });
            if let Some((queue, submission)) = anchor {
                self.enter_queue(queue, submission);
                let barrier_label = format!(
                    "capture snapshot visibility for {} device-routed resource(s)",
                    device_edges.len()
                );
                self.push_leaf_syncs(EventKind::Snapshot, barrier_label, Vec::new(), device_syncs);
                let label = format!(
                    "capture snapshot reads {} device-routed resource(s)",
                    device_edges.len()
                );
                self.push_leaf_syncs(EventKind::Snapshot, label, device_edges, Vec::new());
            }
        }
        if !host_edges.is_empty() {
            let latest = capture
                .frame_ops_for(frame)
                .map(FrameOp::sequence)
                .max()
                .unwrap_or(0);
            self.enter_queue(HOST_QUEUE, latest.saturating_add(1));
            let label = format!(
                "capture snapshot reads {} host-routed resource(s)",
                host_edges.len()
            );
            self.push_leaf_with(EventKind::Snapshot, label, host_edges);
        }
    }

    fn walk_recording(&mut self, recording: u32) -> Result<(), crate::frame::Error> {
        if self.budget.is_some() {
            return Ok(());
        }
        if !self.capture.recordings.contains_key(&recording) {
            return Err(crate::frame::Error::MissingRecording { recording });
        }
        if self.visiting.contains(&recording) {
            return Err(crate::frame::Error::RecursiveRecording { recording });
        }
        if self.visiting.len() >= MAX_EXECUTION_DEPTH {
            return Err(crate::frame::Error::ExecutionDepth {
                depth: self.visiting.len() as u32,
            });
        }
        let mut stream = self.capture.command_stream(recording)?;
        self.visiting.push(recording);
        let recording_before = self.recording;
        let index_before = self.recording_index;
        self.recording = recording;
        self.recording_index = 0;
        while let Some(command) = stream.next_command() {
            if self.ordinal_count >= MAX_EXECUTED_COMMANDS {
                self.budget = Some(CommandBudget {
                    recording,
                    ordinal: self.ordinal_count,
                });
                break;
            }
            let command = command?;
            self.walk_command(&command)?;
        }
        self.recording = recording_before;
        self.recording_index = index_before;
        self.visiting.pop();
        self.command_ordinal = None;
        self.command_key = None;
        Ok(())
    }

    fn command_layout(
        &self,
    ) -> Result<&godray_model::vulkan::ExecutionLayout, crate::frame::Error> {
        let Some(key) = self.command_key else {
            return Err(crate::frame::Error::MissingAccelerationLayout {
                recording: self.recording,
                command: self.ordinal_count,
            });
        };
        self.capture.indirect_acceleration_layouts.get(&key).ok_or(
            crate::frame::Error::MissingAccelerationLayout {
                recording: key.0,
                command: key.1,
            },
        )
    }

    fn walk_command(&mut self, command: &Command) -> Result<(), crate::frame::Error> {
        self.command_ordinal = Some(self.ordinal_count);
        self.command_key = Some((self.recording, self.recording_index));
        self.recording_index = self.recording_index.saturating_add(1);
        self.ordinal_count = self.ordinal_count.saturating_add(1);
        if mutates_state(command) {
            self.state_serial = self.state_serial.wrapping_add(1);
        }
        match command {
            Command::MarkerBegin { name, .. } => {
                let name = name.clone();
                self.open(EventKind::Marker, name);
            }
            Command::MarkerEnd => self.close(EventKind::Marker),
            Command::InsertLabel { name } => {
                let name = name.clone();
                self.push_leaf(EventKind::Label, name);
            }
            Command::BeginRenderPass {
                framebuffer,
                render_pass,
                render_area,
                clear_values,
                attachments,
                ..
            } => {
                self.render_area = [
                    render_area.offset[0].max(0) as u32,
                    render_area.offset[1].max(0) as u32,
                    render_area.extent[0],
                    render_area.extent[1],
                ];
                self.current_framebuffer = Some(*framebuffer);
                self.current_subpass = 0;
                self.custom_resolve = false;
                self.pass_clear_values = clear_values.clone();
                self.current_render_pass = Some(*render_pass);
                self.view_mask = self.subpass_view_mask(*render_pass, 0);
                self.layer_count = self.framebuffer_layers(*framebuffer);
                self.current_attachments = attachments.clone();
                self.attachments = self.render_pass_attachments(
                    *framebuffer,
                    *render_pass,
                    clear_values,
                    0,
                    attachments,
                );
                self.collect_pass_targets();
                let syncs = self.record_pass_transitions();
                let label = format!("RenderPass ({})", self.target_labels());
                let index = self.open_with(EventKind::Pass, label, Vec::new());
                self.events[index].syncs = syncs;
                self.events[index].render_pass = Some(*render_pass);
                self.events[index].framebuffer = Some(*framebuffer);
                let mut subpass = self.attachment_subpass_edges();
                let loads = self.load_edges_for_subpass(0);
                merge_edges_into(&mut subpass, loads);
                self.open_subpass_with(subpass, Vec::new());
            }
            Command::NextSubpass { .. } => {
                let closing = self.subpass_close_edges(self.current_subpass);
                self.extend_open_subpass_close_edges(closing);
                self.close_if_open(EventKind::Subpass);
                self.current_subpass += 1;
                self.custom_resolve = false;
                if let (Some(framebuffer), Some(render_pass)) =
                    (self.current_framebuffer, self.current_render_pass)
                {
                    self.view_mask = self.subpass_view_mask(render_pass, self.current_subpass);
                    self.layer_count = self.framebuffer_layers(framebuffer);
                    let clear_values = self.pass_clear_values.clone();
                    let attachments = self.current_attachments.clone();
                    self.attachments = self.render_pass_attachments(
                        framebuffer,
                        render_pass,
                        &clear_values,
                        self.current_subpass as usize,
                        &attachments,
                    );
                    self.collect_pass_targets();
                    let syncs = self.record_pass_transitions();
                    let mut edges = self.attachment_subpass_edges();
                    let loads = self.load_edges_for_subpass(self.current_subpass);
                    merge_edges_into(&mut edges, loads);
                    self.extend_pass_attachments();
                    self.open_subpass_with(edges, syncs);
                }
            }
            Command::EndRenderPass { .. } => {
                let closing = self.subpass_close_edges(self.current_subpass);
                self.extend_open_subpass_close_edges(closing);
                let syncs = self.finish_pass_transitions();
                self.extend_pass_close_syncs(syncs);
                self.close_if_open(EventKind::Subpass);
                self.close(EventKind::Pass);
                self.clear_pass();
            }
            Command::BeginRendering {
                flags,
                layer_count,
                area,
                view_mask,
                colors,
                depth,
                stencil,
                shading_rate,
                density_map,
                tile_shading: _,
                multisampled_render_to_single_sampled: _,
                device_group: _,
                performance_counters: _,
            } => {
                self.current_render_pass = None;
                self.current_framebuffer = None;
                self.current_subpass = 0;
                self.custom_resolve = false;
                self.pass_clear_values.clear();
                self.attachments = Vec::new();
                for (index, color) in colors.iter().enumerate() {
                    self.push_attachment(rendering_attachment(
                        self.capture,
                        color,
                        index as u32,
                        AttachmentUsage::COLOR,
                    ));
                }
                let mut index = colors.len() as u32;
                if let Some(depth) = depth {
                    self.push_attachment(rendering_attachment(
                        self.capture,
                        depth,
                        index,
                        AttachmentUsage::DEPTH_STENCIL,
                    ));
                    index += 1;
                }
                if let Some(stencil) = stencil {
                    self.push_attachment(rendering_attachment(
                        self.capture,
                        stencil,
                        index,
                        AttachmentUsage::DEPTH_STENCIL,
                    ));
                    index += 1;
                }
                if let Some(rate) = shading_rate {
                    self.push_attachment(rate_attachment(
                        self.capture,
                        rate.view,
                        rate.layout,
                        index,
                        AttachmentUsage::SHADING_RATE,
                    ));
                    index += 1;
                }
                if let Some(map) = density_map {
                    self.push_attachment(rate_attachment(
                        self.capture,
                        map.view,
                        map.layout,
                        index,
                        AttachmentUsage::DENSITY_MAP,
                    ));
                }
                for (position, attachment) in self.attachments.iter_mut().enumerate() {
                    attachment.index = position as u32;
                }
                self.depth_target = depth_target_of(&self.attachments);
                self.view_mask = *view_mask;
                self.layer_count = *layer_count;
                self.render_area = [
                    area.offset[0].max(0) as u32,
                    area.offset[1].max(0) as u32,
                    area.extent[0],
                    area.extent[1],
                ];
                self.collect_targets();
                let edges = self.attachment_edges();
                let mut label = format!("RenderPass ({})", self.target_labels());
                if *flags & godray_model::vulkan::RENDERING_SUSPENDING != 0 {
                    label.push_str(" suspended");
                }
                if *flags & godray_model::vulkan::RENDERING_RESUMING != 0 {
                    label.push_str(" resumed");
                }
                self.open_with(EventKind::Pass, label, edges);
            }
            Command::EndRendering { .. } => {
                let closing = self.subpass_close_edges(0);
                self.extend_open_pass_close_edges(closing);
                self.close(EventKind::Pass);
                self.clear_pass();
            }
            Command::BeginCustomResolve => {
                self.custom_resolve = true;
                self.push_leaf(EventKind::Marker, "BeginCustomResolve".to_owned());
            }
            Command::BeginShaderInstrumentation { instrumentation } => {
                let label = format!(
                    "BeginShaderInstrumentation({})",
                    self.capture.object_label(*instrumentation)
                );
                self.push_leaf(EventKind::Marker, label);
            }
            Command::EndShaderInstrumentation => {
                self.push_leaf(EventKind::Marker, "EndShaderInstrumentation".to_owned());
            }
            Command::BindPipelineShaderGroup {
                bind_point,
                pipeline,
                group,
            } => {
                match *bind_point {
                    GRAPHICS_BIND_POINT => self.state.pipeline = Some(*pipeline),
                    COMPUTE_BIND_POINT => self.state.compute_pipeline = Some(*pipeline),
                    RAY_TRACING_BIND_POINT => self.state.ray_tracing_pipeline = Some(*pipeline),
                    SUBPASS_SHADING_BIND_POINT => self.state.subpass_pipeline = Some(*pipeline),
                    DATA_GRAPH_BIND_POINT => self.state.data_graph_pipeline = Some(*pipeline),
                    EXECUTION_GRAPH_BIND_POINT => {
                        self.state.execution_graph_pipeline = Some(*pipeline)
                    }
                    _ => {}
                }
                self.state.shader_groups.insert(*bind_point, *group);
                self.push_leaf_with(
                    EventKind::Bind,
                    format!("BindPipelineShaderGroup(#{pipeline}, {group})"),
                    Vec::new(),
                );
            }
            Command::DataGraphDispatch {
                session,
                flags,
                optical_flow,
            } => {
                let mut label = format!(
                    "DataGraphDispatch({}, flags {flags:#x}",
                    self.capture.object_label(*session)
                );
                if let Some(flow) = optical_flow {
                    label.push_str(&format!(
                        ", optical flow flags {:#x} hint {}",
                        flow.flags, flow.mean_flow_l1_norm_hint
                    ));
                }
                label.push(')');
                let edges = self.dispatch_edges(DATA_GRAPH_BIND_POINT)?;
                self.push_leaf_with_at(EventKind::Dispatch, label, edges, DATA_GRAPH_BIND_POINT);
            }
            Command::InitializeGraphScratchMemory {
                pipeline,
                scratch,
                scratch_size,
            } => {
                let mut edges = Vec::new();
                if !scratch.buffer.is_none() {
                    edges.push(
                        ResourceEdge::accessed_span(
                            scratch.buffer,
                            ResourceAccess::ReadWrite,
                            buffer_span(
                                self.capture,
                                scratch.buffer,
                                scratch.offset,
                                Some(*scratch_size),
                            )?,
                        )
                        .detailed(
                            crate::frame::access::storage_readwrite_detail(
                                crate::frame::access::stage::COMPUTE_SHADER,
                            ),
                        ),
                    );
                }
                let label = format!(
                    "InitializeGraphScratchMemory({}, #{}+{}, size {scratch_size})",
                    self.capture.object_label(*pipeline),
                    scratch.buffer,
                    scratch.offset
                );
                self.push_leaf_with(EventKind::Copy, label, edges);
            }
            Command::DispatchGraph {
                scratch,
                scratch_size,
                infos,
            } => {
                let mut edges = self.dispatch_edges(EXECUTION_GRAPH_BIND_POINT)?;
                if !scratch.buffer.is_none() {
                    edges.push(
                        ResourceEdge::accessed_span(
                            scratch.buffer,
                            ResourceAccess::ReadWrite,
                            buffer_span(
                                self.capture,
                                scratch.buffer,
                                scratch.offset,
                                Some(*scratch_size),
                            )?,
                        )
                        .detailed(
                            crate::frame::access::storage_readwrite_detail(
                                crate::frame::access::stage::COMPUTE_SHADER,
                            ),
                        ),
                    );
                }
                let label = format!(
                    "DispatchGraph(#{}+{}, size {scratch_size}, {} infos)",
                    scratch.buffer,
                    scratch.offset,
                    infos.len()
                );
                let index =
                    self.push_leaf_at(EventKind::Dispatch, label, EXECUTION_GRAPH_BIND_POINT);
                self.events[index].edges = merge_edges(edges);
            }
            Command::DispatchGraphIndirect {
                scratch,
                scratch_size,
                count,
                infos,
                stride,
            } => {
                let mut edges = self.dispatch_edges(EXECUTION_GRAPH_BIND_POINT)?;
                if !scratch.buffer.is_none() {
                    edges.push(
                        ResourceEdge::accessed_span(
                            scratch.buffer,
                            ResourceAccess::ReadWrite,
                            buffer_span(
                                self.capture,
                                scratch.buffer,
                                scratch.offset,
                                Some(*scratch_size),
                            )?,
                        )
                        .detailed(
                            crate::frame::access::storage_readwrite_detail(
                                crate::frame::access::stage::COMPUTE_SHADER,
                            ),
                        ),
                    );
                }
                if !infos.buffer.is_none() && *count > 0 {
                    let size = u64::from(*count).checked_mul(*stride);
                    edges.push(
                        ResourceEdge::read_span(
                            infos.buffer,
                            buffer_span(self.capture, infos.buffer, infos.offset, size)?,
                        )
                        .detailed(crate::frame::access::INDIRECT_READ),
                    );
                }
                let label = format!(
                    "DispatchGraphIndirect(#{}+{}, size {scratch_size}, {count} infos at #{}+{} stride {stride})",
                    scratch.buffer, scratch.offset, infos.buffer, infos.offset
                );
                let index =
                    self.push_leaf_at(EventKind::Dispatch, label, EXECUTION_GRAPH_BIND_POINT);
                self.events[index].edges = merge_edges(edges);
            }
            Command::DispatchGraphIndirectCount {
                scratch,
                scratch_size,
                count_info,
            } => {
                let mut edges = self.dispatch_edges(EXECUTION_GRAPH_BIND_POINT)?;
                if !scratch.buffer.is_none() {
                    edges.push(
                        ResourceEdge::accessed_span(
                            scratch.buffer,
                            ResourceAccess::ReadWrite,
                            buffer_span(
                                self.capture,
                                scratch.buffer,
                                scratch.offset,
                                Some(*scratch_size),
                            )?,
                        )
                        .detailed(
                            crate::frame::access::storage_readwrite_detail(
                                crate::frame::access::stage::COMPUTE_SHADER,
                            ),
                        ),
                    );
                }
                if !count_info.buffer.is_none() {
                    edges.push(
                        ResourceEdge::read_span(
                            count_info.buffer,
                            buffer_span(
                                self.capture,
                                count_info.buffer,
                                count_info.offset,
                                Some(24),
                            )?,
                        )
                        .detailed(crate::frame::access::INDIRECT_READ),
                    );
                }
                let label = format!(
                    "DispatchGraphIndirectCount(#{}+{}, size {scratch_size}, count info #{}+{})",
                    scratch.buffer, scratch.offset, count_info.buffer, count_info.offset
                );
                let index =
                    self.push_leaf_at(EventKind::Dispatch, label, EXECUTION_GRAPH_BIND_POINT);
                self.events[index].edges = merge_edges(edges);
            }
            Command::BindPipeline {
                bind_point,
                pipeline,
            } => match *bind_point {
                GRAPHICS_BIND_POINT => {
                    self.state.pipeline = Some(*pipeline);
                    self.state.shader_groups.remove(bind_point);
                    self.seed_viewport_state(*pipeline);
                }
                COMPUTE_BIND_POINT => {
                    self.state.compute_pipeline = Some(*pipeline);
                    self.state.shader_groups.remove(bind_point);
                }
                RAY_TRACING_BIND_POINT => {
                    self.state.ray_tracing_pipeline = Some(*pipeline);
                    self.state.shader_groups.remove(bind_point);
                }
                SUBPASS_SHADING_BIND_POINT => {
                    self.state.subpass_pipeline = Some(*pipeline);
                    self.state.shader_groups.remove(bind_point);
                }
                DATA_GRAPH_BIND_POINT => {
                    self.state.data_graph_pipeline = Some(*pipeline);
                    self.state.shader_groups.remove(bind_point);
                }
                EXECUTION_GRAPH_BIND_POINT => {
                    self.state.execution_graph_pipeline = Some(*pipeline);
                    self.state.shader_groups.remove(bind_point);
                }
                _ => self.warning(format!(
                    "BindPipeline used {} bind point {}, which the frame model does not hold",
                    *bind_point,
                    bind_point_name(*bind_point)
                )),
            },
            Command::BindDescriptorSets {
                bind_point,
                first_set,
                sets,
                dynamic_offsets,
                ..
            } => {
                if !binds_descriptors(*bind_point) {
                    self.warning(format!(
                        "BindDescriptorSets used {} bind point {}, which the frame model does not hold",
                        *bind_point,
                        bind_point_name(*bind_point)
                    ));
                    return Ok(());
                }
                self.state.heap.invalidate_heaps();
                let mut counts: Vec<u32> = Vec::with_capacity(sets.len());
                for set in sets {
                    match self.capture.dynamic_count(*set) {
                        Some(count) => counts.push(count),
                        None if dynamic_offsets.is_empty() => counts.push(0),
                        None => {
                            return Err(crate::frame::Error::MissingDescriptorLayout { set: *set });
                        }
                    }
                }
                let expected: usize = counts.iter().map(|count| *count as usize).sum();
                if expected != dynamic_offsets.len() {
                    return Err(crate::frame::Error::DynamicCountMismatch {
                        expected,
                        actual: dynamic_offsets.len(),
                    });
                }
                let mut consumed = 0usize;
                for (index, set) in sets.iter().enumerate() {
                    let Some(slot) = first_set.checked_add(index as u32) else {
                        return Err(crate::frame::Error::DescriptorSlotOutOfRange {
                            first_set: *first_set,
                            position: index as u32,
                        });
                    };
                    let count = counts.get(index).copied().unwrap_or(0) as usize;
                    let end = consumed.checked_add(count).ok_or(
                        crate::frame::Error::DynamicCountMismatch {
                            expected,
                            actual: dynamic_offsets.len(),
                        },
                    )?;
                    if end > dynamic_offsets.len() {
                        return Err(crate::frame::Error::DynamicCountMismatch {
                            expected,
                            actual: dynamic_offsets.len(),
                        });
                    }
                    let offsets = dynamic_offsets[consumed..end].to_vec();
                    consumed = end;
                    self.state.install_slot(
                        *bind_point,
                        DescriptorSlotState {
                            slot,
                            source: DescriptorSource::Set(*set),
                            pushed: BTreeMap::new(),
                            dynamic_offsets: offsets,
                        },
                    );
                }
            }
            Command::SetDescriptorBufferOffsets {
                bind_point, sets, ..
            } => {
                if !binds_descriptors(*bind_point) {
                    self.warning(format!(
                        "SetDescriptorBufferOffsets used {} bind point {}, which the frame model does not hold",
                        *bind_point,
                        bind_point_name(*bind_point)
                    ));
                    return Ok(());
                }
                self.state.heap.invalidate_heaps();
                for set in sets.iter() {
                    self.state.install_slot(
                        *bind_point,
                        DescriptorSlotState {
                            slot: set.set,
                            source: DescriptorSource::Buffer {
                                buffer: set.buffer,
                                offset: set.offset,
                                layout: set.layout,
                            },
                            pushed: BTreeMap::new(),
                            dynamic_offsets: Vec::new(),
                        },
                    );
                }
            }
            Command::BindDescriptorBufferEmbeddedSamplers {
                bind_point,
                layout,
                set,
            } => {
                if !binds_descriptors(*bind_point) {
                    self.warning(format!(
                        "BindDescriptorBufferEmbeddedSamplers used {} bind point {}, which the frame model does not hold",
                        *bind_point,
                        bind_point_name(*bind_point)
                    ));
                    return Ok(());
                }
                self.state.heap.invalidate_heaps();
                self.state.install_slot(
                    *bind_point,
                    DescriptorSlotState {
                        slot: *set,
                        source: DescriptorSource::EmbeddedSamplers(*layout),
                        pushed: BTreeMap::new(),
                        dynamic_offsets: Vec::new(),
                    },
                );
            }
            Command::PushDescriptorSet {
                bind_point,
                set,
                bindings,
                ..
            } => {
                if !binds_descriptors(*bind_point) {
                    self.warning(format!(
                        "PushDescriptorSet used {} bind point {}, which the frame model does not hold",
                        *bind_point,
                        bind_point_name(*bind_point)
                    ));
                    return Ok(());
                }
                self.state.heap.invalidate_heaps();
                self.state.heap.invalidate_push_data();
                let slot = *set;
                let target = self
                    .state
                    .slots_at_mut(*bind_point)
                    .expect("godray validated the descriptor bind point");
                match target.iter_mut().find(|existing| existing.slot == slot) {
                    Some(existing) => {
                        for write in bindings {
                            existing
                                .pushed
                                .insert((write.binding, write.array_index), write.clone());
                        }
                    }
                    None => {
                        let position = target.partition_point(|existing| existing.slot < slot);
                        target.insert(
                            position,
                            DescriptorSlotState {
                                slot,
                                source: DescriptorSource::Set(ObjectId::NONE),
                                pushed: bindings
                                    .iter()
                                    .map(|write| {
                                        ((write.binding, write.array_index), write.clone())
                                    })
                                    .collect(),
                                dynamic_offsets: Vec::new(),
                            },
                        );
                    }
                }
            }
            Command::BindVertexBuffers {
                first_binding,
                buffers,
            } => {
                for (index, binding) in buffers.iter().enumerate() {
                    let binding_index = first_binding.saturating_add(index as u32);
                    self.state
                        .vertex_buffers
                        .retain(|existing| existing.binding != binding_index);
                    let position = self
                        .state
                        .vertex_buffers
                        .partition_point(|existing| existing.binding < binding_index);
                    self.state.vertex_buffers.insert(
                        position,
                        VertexBindingState {
                            binding: binding_index,
                            buffer: binding.buffer,
                            offset: binding.offset,
                            size: binding.size,
                            stride: binding.stride,
                            address_flags: binding.address_flags,
                        },
                    );
                }
            }
            Command::BindIndexBuffer {
                buffer,
                offset,
                index_type,
                size,
                address_flags,
            } => {
                self.state.index_buffer = Some(IndexBindingState {
                    buffer: *buffer,
                    offset: *offset,
                    index_type: *index_type,
                    size: *size,
                    address_flags: *address_flags,
                });
                self.state
                    .dynamic
                    .retain(|state| state.kind() != DynamicKind::PrimitiveRestartIndex);
            }
            Command::BindTransformFeedbackBuffers {
                first_binding,
                buffers,
            } => {
                for (index, binding) in buffers.iter().enumerate() {
                    let binding_index = first_binding.saturating_add(index as u32);
                    self.state
                        .transform_feedback
                        .retain(|existing| existing.binding != binding_index);
                    let position = self
                        .state
                        .transform_feedback
                        .partition_point(|existing| existing.binding < binding_index);
                    self.state.transform_feedback.insert(
                        position,
                        TransformFeedbackBindingState {
                            binding: binding_index,
                            buffer: binding.buffer,
                            offset: binding.offset,
                            size: binding.size,
                        },
                    );
                }
            }
            Command::BeginTransformFeedback { counters, .. } => {
                let edges = self.transform_feedback_counter_edges(counters, false)?;
                let label = format!("BeginTransformFeedback({} counters)", counters.len());
                self.push_leaf_with(EventKind::Marker, label, merge_edges(edges));
                self.state.transform_feedback_active = true;
            }
            Command::EndTransformFeedback { counters, .. } => {
                let edges = self.transform_feedback_counter_edges(counters, true)?;
                let label = format!("EndTransformFeedback({} counters)", counters.len());
                self.push_leaf_with(EventKind::Marker, label, merge_edges(edges));
                self.state.transform_feedback_active = false;
            }
            Command::PushConstants {
                stages,
                offset,
                bank,
                data,
                ..
            } => {
                self.state.heap.invalidate_push_data_bank(*bank);
                push_constant_ranges(
                    &mut self.state.push_constants,
                    *stages,
                    *offset,
                    *bank,
                    data,
                );
            }
            Command::SetViewport {
                first,
                viewports,
                counted: _,
            } => {
                let Some(range) = viewport_range(*first, viewports.len()) else {
                    self.warning(format!(
                        "SetViewport targets {} viewports from index {first}, beyond the supported viewport range",
                        viewports.len()
                    ));
                    return Ok(());
                };
                if self.state.viewports.len() < range.1 {
                    self.state.viewports.resize(range.1, Viewport::default());
                }
                self.state.viewports[range.0..range.1].copy_from_slice(viewports);
                self.state.viewport_source = StateSource::Dynamic;
            }
            Command::SetScissor {
                first,
                scissors,
                counted: _,
            } => {
                let Some(range) = viewport_range(*first, scissors.len()) else {
                    self.warning(format!(
                        "SetScissor targets {} scissors from index {first}, beyond the supported viewport range",
                        scissors.len()
                    ));
                    return Ok(());
                };
                if self.state.scissors.len() < range.1 {
                    self.state.scissors.resize(range.1, Rect::default());
                }
                self.state.scissors[range.0..range.1].copy_from_slice(scissors);
                self.state.scissor_source = StateSource::Dynamic;
            }
            Command::SetDynamic(state) => {
                self.state.apply_dynamic(state.clone());
            }
            Command::BindShadingRateImage { view, layout } => {
                self.state.shading_rate_image = Some(ShadingRateImageState {
                    view: *view,
                    layout: *layout,
                });
            }
            Command::BindInvocationMask { view, layout } => {
                self.state.invocation_mask = (!view.is_none()).then_some(ShadingRateImageState {
                    view: *view,
                    layout: *layout,
                });
            }
            Command::SetCheckpoint { marker } => {
                self.push_leaf(EventKind::Marker, format!("SetCheckpointNV({marker:#x})"));
            }
            Command::DrawCluster { group_count } => {
                let label = format!(
                    "DrawClusterHUAWEI({} x {} x {})",
                    group_count[0], group_count[1], group_count[2]
                );
                self.push_draw(
                    label,
                    false,
                    DrawCall::Cluster {
                        group_count: *group_count,
                    },
                )?;
            }
            Command::DrawClusterIndirect { buffer, offset } => {
                let label = format!(
                    "DrawClusterIndirectHUAWEI({}, offset {offset})",
                    self.capture.object_label(*buffer)
                );
                self.push_draw_with(
                    label,
                    false,
                    vec![
                        ResourceEdge::read_span(
                            *buffer,
                            buffer_span(self.capture, *buffer, *offset, Some(12))?,
                        )
                        .detailed(crate::frame::access::INDIRECT_READ),
                    ],
                    DrawCall::ClusterIndirect {
                        buffer: *buffer,
                        offset: *offset,
                    },
                )?;
            }
            Command::SubpassShading => {
                self.push_dispatch_at(
                    SUBPASS_SHADING_BIND_POINT,
                    "SubpassShadingHUAWEI".to_owned(),
                )?;
            }
            Command::DispatchTile => {
                self.push_dispatch_at(COMPUTE_BIND_POINT, "DispatchTileQCOM".to_owned())?;
            }
            Command::BeginPerTileExecution => {
                self.push_leaf(EventKind::Marker, "BeginPerTileExecutionQCOM".to_owned());
            }
            Command::EndPerTileExecution => {
                self.push_leaf(EventKind::Marker, "EndPerTileExecutionQCOM".to_owned());
            }
            Command::BindTileMemory { memory } => {
                let label = match memory {
                    Some(memory) => {
                        format!("BindTileMemoryQCOM({})", self.capture.object_label(*memory))
                    }
                    None => "BindTileMemoryQCOM(unbind)".to_owned(),
                };
                self.push_leaf(EventKind::Bind, label);
            }
            Command::ClearAttachments { attachments, .. } => {
                let mut edges = Vec::new();
                for clear in attachments {
                    if let Some(attachment) = self.cleared_attachment(clear) {
                        edges.push(
                            ResourceEdge::write_span(
                                attachment.image,
                                self.attachment_span(&attachment),
                            )
                            .detailed(crate::frame::access::COLOR_ATTACHMENT_WRITE_DETAIL),
                        );
                    }
                }
                let label = format!("ClearAttachments({} attachments)", attachments.len());
                self.push_leaf_with(EventKind::Clear, label, merge_edges(edges));
            }
            Command::Draw {
                vertex_count,
                instance_count,
                first_vertex,
                first_instance,
            } => {
                let label = format!(
                    "Draw({vertex_count} vertices, {instance_count} instances, first {first_vertex}, base {first_instance})"
                );
                self.push_draw(
                    label,
                    false,
                    DrawCall::Vertices {
                        vertex_count: *vertex_count,
                        instance_count: *instance_count,
                        first_vertex: *first_vertex,
                        first_instance: *first_instance,
                    },
                )?;
            }
            Command::DrawIndexed {
                index_count,
                instance_count,
                first_index,
                vertex_offset,
                first_instance,
            } => {
                let label = format!(
                    "DrawIndexed({index_count} indices, {instance_count} instances, first {first_index}, vertex offset {vertex_offset}, base {first_instance})"
                );
                self.push_draw(
                    label,
                    true,
                    DrawCall::Indexed {
                        index_count: *index_count,
                        instance_count: *instance_count,
                        first_index: *first_index,
                        vertex_offset: *vertex_offset,
                        first_instance: *first_instance,
                    },
                )?;
            }
            Command::DrawIndirectByteCount {
                instance_count,
                first_instance,
                counter,
                counter_offset,
                counter_value_offset,
                vertex_stride,
                address_flags,
            } => {
                let label = format!(
                    "DrawIndirectByteCount({instance_count} instances, base {first_instance}{})",
                    address_flags_suffix(*address_flags)
                );
                self.push_draw_with(
                    label,
                    false,
                    vec![
                        ResourceEdge::read_span(
                            *counter,
                            buffer_span(self.capture, *counter, *counter_offset, Some(4))?,
                        )
                        .detailed(crate::frame::access::INDIRECT_READ),
                    ],
                    DrawCall::Bytes {
                        instance_count: *instance_count,
                        first_instance: *first_instance,
                        counter: *counter,
                        counter_offset: *counter_offset,
                        counter_value_offset: *counter_value_offset,
                        vertex_stride: *vertex_stride,
                    },
                )?;
            }
            Command::DrawIndirect {
                buffer,
                offset,
                draw_count,
                stride,
                indexed,
                address_flags,
            } => {
                let kind = if *indexed {
                    "DrawIndexedIndirect"
                } else {
                    "DrawIndirect"
                };
                let label = format!(
                    "{kind}({draw_count} draws{})",
                    address_flags_suffix(*address_flags)
                );
                let commands = u64::from(*draw_count).saturating_mul(*stride);
                self.push_draw_with(
                    label,
                    *indexed,
                    vec![
                        ResourceEdge::read_span(
                            *buffer,
                            buffer_span(self.capture, *buffer, *offset, Some(commands))?,
                        )
                        .detailed(crate::frame::access::INDIRECT_READ),
                    ],
                    DrawCall::Indirect {
                        buffer: *buffer,
                        offset: *offset,
                        draw_count: *draw_count,
                        stride: *stride,
                        indexed: *indexed,
                    },
                )?;
            }
            Command::DrawIndirectCount {
                buffer,
                offset,
                count_buffer,
                count_offset,
                max_draw_count,
                stride,
                indexed,
                address_flags,
                count_address_flags,
            } => {
                let kind = if *indexed {
                    "DrawIndexedIndirectCount"
                } else {
                    "DrawIndirectCount"
                };
                let label = format!(
                    "{kind}(up to {max_draw_count} draws{}{})",
                    address_flags_suffix(*address_flags),
                    address_flags_suffix(*count_address_flags)
                );
                let commands = u64::from(*max_draw_count).saturating_mul(*stride);
                self.push_draw_with(
                    label,
                    *indexed,
                    vec![
                        ResourceEdge::read_span(
                            *buffer,
                            buffer_span(self.capture, *buffer, *offset, Some(commands))?,
                        )
                        .detailed(crate::frame::access::INDIRECT_READ),
                        ResourceEdge::read_span(
                            *count_buffer,
                            buffer_span(self.capture, *count_buffer, *count_offset, Some(4))?,
                        )
                        .detailed(crate::frame::access::INDIRECT_READ),
                    ],
                    DrawCall::IndirectCount {
                        buffer: *buffer,
                        offset: *offset,
                        count_buffer: *count_buffer,
                        count_offset: *count_offset,
                        max_draw_count: *max_draw_count,
                        stride: *stride,
                        indexed: *indexed,
                    },
                )?;
            }
            Command::DrawMulti {
                draws,
                instances,
                first_instance,
            } => {
                let label = format!(
                    "DrawMulti({} draws, {instances} instances, base {first_instance})",
                    draws.len()
                );
                let segments: std::sync::Arc<[MultiDrawSegment]> = draws
                    .iter()
                    .map(|draw| MultiDrawSegment {
                        first: draw.first,
                        count: draw.count,
                        vertex_offset: 0,
                    })
                    .collect::<Vec<_>>()
                    .into();
                self.push_draw(
                    label,
                    false,
                    DrawCall::Multi {
                        segments,
                        instances: *instances,
                        first_instance: *first_instance,
                        indexed: false,
                    },
                )?;
            }
            Command::DrawMultiIndexed {
                draws,
                instances,
                first_instance,
                vertex_offset,
            } => {
                let label = format!(
                    "DrawMultiIndexed({} draws, {instances} instances, base {first_instance})",
                    draws.len()
                );
                let segments: std::sync::Arc<[MultiDrawSegment]> = draws
                    .iter()
                    .map(|draw| MultiDrawSegment {
                        first: draw.first_index,
                        count: draw.index_count,
                        vertex_offset: match vertex_offset {
                            Some(base) => *base,
                            None => draw.vertex_offset,
                        },
                    })
                    .collect::<Vec<_>>()
                    .into();
                self.push_draw(
                    label,
                    true,
                    DrawCall::Multi {
                        segments,
                        instances: *instances,
                        first_instance: *first_instance,
                        indexed: true,
                    },
                )?;
            }
            Command::WriteBufferMarker {
                stage,
                buffer,
                offset,
                marker,
            } => {
                let label = format!(
                    "WriteBufferMarker({}, offset {offset}, marker {marker}, stage {stage})",
                    self.capture.object_label(*buffer)
                );
                self.push_leaf_with(
                    EventKind::Marker,
                    label,
                    vec![
                        ResourceEdge::write_span(
                            *buffer,
                            buffer_span(self.capture, *buffer, *offset, Some(4))?,
                        )
                        .detailed(crate::frame::access::TRANSFER_WRITE_DETAIL),
                    ],
                );
            }
            Command::WriteBufferMarker2 {
                stage,
                buffer,
                offset,
                marker,
            } => {
                let label = format!(
                    "WriteBufferMarker2({}, offset {offset}, marker {marker}, stage {stage:#x})",
                    self.capture.object_label(*buffer)
                );
                self.push_leaf_with(
                    EventKind::Marker,
                    label,
                    vec![
                        ResourceEdge::write_span(
                            *buffer,
                            buffer_span(self.capture, *buffer, *offset, Some(4))?,
                        )
                        .detailed(crate::frame::access::TRANSFER_WRITE_DETAIL),
                    ],
                );
            }
            Command::DrawMeshTasks {
                group_count_x,
                group_count_y,
                group_count_z,
            } => {
                let label =
                    format!("DrawMeshTasks({group_count_x} x {group_count_y} x {group_count_z})");
                self.push_draw(
                    label,
                    false,
                    DrawCall::MeshTasks {
                        group_count: [*group_count_x, *group_count_y, *group_count_z],
                    },
                )?;
            }
            Command::DrawMeshTasksNv {
                task_count,
                first_task,
            } => {
                let label = format!("DrawMeshTasksNV({task_count} tasks from {first_task})");
                self.push_draw(
                    label,
                    false,
                    DrawCall::MeshTasksNv {
                        task_count: *task_count,
                        first_task: *first_task,
                    },
                )?;
            }
            Command::DrawMeshTasksIndirect {
                buffer,
                offset,
                draw_count,
                stride,
                address_flags,
            } => {
                let label = format!(
                    "DrawMeshTasksIndirect({draw_count} draws{})",
                    address_flags_suffix(*address_flags)
                );
                let commands = u64::from(*draw_count).saturating_mul(*stride);
                self.push_draw_with(
                    label,
                    false,
                    vec![
                        ResourceEdge::read_span(
                            *buffer,
                            buffer_span(self.capture, *buffer, *offset, Some(commands))?,
                        )
                        .detailed(crate::frame::access::INDIRECT_READ),
                    ],
                    DrawCall::MeshTasksIndirect {
                        buffer: *buffer,
                        offset: *offset,
                        draw_count: *draw_count,
                        stride: *stride,
                    },
                )?;
            }
            Command::DrawMeshTasksIndirectCount {
                buffer,
                offset,
                count_buffer,
                count_offset,
                max_draw_count,
                stride,
                address_flags,
                count_address_flags,
            } => {
                let label = format!(
                    "DrawMeshTasksIndirectCount(up to {max_draw_count} draws{}{})",
                    address_flags_suffix(*address_flags),
                    address_flags_suffix(*count_address_flags)
                );
                let commands = u64::from(*max_draw_count).saturating_mul(*stride);
                self.push_draw_with(
                    label,
                    false,
                    vec![
                        ResourceEdge::read_span(
                            *buffer,
                            buffer_span(self.capture, *buffer, *offset, Some(commands))?,
                        )
                        .detailed(crate::frame::access::INDIRECT_READ),
                        ResourceEdge::read_span(
                            *count_buffer,
                            buffer_span(self.capture, *count_buffer, *count_offset, Some(4))?,
                        )
                        .detailed(crate::frame::access::INDIRECT_READ),
                    ],
                    DrawCall::MeshTasksIndirectCount {
                        buffer: *buffer,
                        offset: *offset,
                        count_buffer: *count_buffer,
                        count_offset: *count_offset,
                        max_draw_count: *max_draw_count,
                        stride: *stride,
                    },
                )?;
            }
            Command::Dispatch { x, y, z } => {
                let label = format!("Dispatch({x} x {y} x {z})");
                self.push_dispatch(label)?;
            }
            Command::DispatchBase {
                base_x,
                base_y,
                base_z,
                group_count_x,
                group_count_y,
                group_count_z,
            } => {
                let label = format!(
                    "DispatchBase({group_count_x} x {group_count_y} x {group_count_z} from {base_x}, {base_y}, {base_z})"
                );
                self.push_dispatch(label)?;
            }
            Command::DispatchIndirect {
                buffer,
                offset,
                address_flags,
            } => {
                let mut edges = self.dispatch_edges(COMPUTE_BIND_POINT)?;
                edges.push(
                    ResourceEdge::read_span(
                        *buffer,
                        buffer_span(self.capture, *buffer, *offset, Some(12))?,
                    )
                    .detailed(crate::frame::access::INDIRECT_READ),
                );
                let index = self.push_leaf_at(
                    EventKind::Dispatch,
                    format!("DispatchIndirect{}", address_flags_suffix(*address_flags)),
                    COMPUTE_BIND_POINT,
                );
                self.events[index].edges = edges;
            }
            Command::TraceRays {
                raygen,
                miss,
                hit,
                callable,
                width,
                height,
                depth,
            }
            | Command::TraceRaysNv {
                raygen,
                miss,
                hit,
                callable,
                width,
                height,
                depth,
            } => {
                let regions = [*raygen, *miss, *hit, *callable];
                let mut edges =
                    self.dispatch_edges_with_sbt(RAY_TRACING_BIND_POINT, Some(&regions))?;
                for region in [raygen, miss, hit, callable] {
                    if !region.buffer.is_none() {
                        edges.push(
                            ResourceEdge::read_span(
                                region.buffer,
                                buffer_span(
                                    self.capture,
                                    region.buffer,
                                    region.offset,
                                    Some(region.size),
                                )?,
                            )
                            .detailed(crate::frame::access::RAY_TRACING_READ_DETAIL),
                        );
                    }
                }
                if let Some(mask) = self.invocation_mask_edge() {
                    edges.push(mask);
                }
                let index = self.push_leaf_at(
                    EventKind::Dispatch,
                    format!("TraceRays({width} x {height} x {depth})"),
                    RAY_TRACING_BIND_POINT,
                );
                self.events[index].edges = merge_edges(edges);
            }
            Command::TraceRaysIndirect {
                raygen,
                miss,
                hit,
                callable,
                dispatch,
            } => {
                let regions = [*raygen, *miss, *hit, *callable];
                let mut edges =
                    self.dispatch_edges_with_sbt(RAY_TRACING_BIND_POINT, Some(&regions))?;
                for region in [raygen, miss, hit, callable] {
                    if !region.buffer.is_none() {
                        edges.push(
                            ResourceEdge::read_span(
                                region.buffer,
                                buffer_span(
                                    self.capture,
                                    region.buffer,
                                    region.offset,
                                    Some(region.size),
                                )?,
                            )
                            .detailed(crate::frame::access::RAY_TRACING_READ_DETAIL),
                        );
                    }
                }
                if !dispatch.buffer.is_none() {
                    edges.push(
                        ResourceEdge::read_span(
                            dispatch.buffer,
                            buffer_span(self.capture, dispatch.buffer, dispatch.offset, None)?,
                        )
                        .detailed(crate::frame::access::INDIRECT_READ),
                    );
                }
                if let Some(mask) = self.invocation_mask_edge() {
                    edges.push(mask);
                }
                let index = self.push_leaf_at(
                    EventKind::Dispatch,
                    format!(
                        "TraceRaysIndirect(#{}, +{})",
                        dispatch.buffer, dispatch.offset
                    ),
                    RAY_TRACING_BIND_POINT,
                );
                self.events[index].edges = merge_edges(edges);
            }
            Command::TraceRaysIndirect2 { dispatch } => {
                let declaration = self
                    .command_key
                    .and_then(|key| self.capture.indirect2_layouts.get(&key));
                let declared_regions = declaration.map(|declaration| declaration.regions());
                let mut edges = self.dispatch_edges_with_sbt(
                    RAY_TRACING_BIND_POINT,
                    declared_regions.as_ref().map(|regions| regions.as_slice()),
                )?;
                if !dispatch.buffer.is_none() {
                    edges.push(
                        ResourceEdge::read_span(
                            dispatch.buffer,
                            buffer_span(self.capture, dispatch.buffer, dispatch.offset, None)?,
                        )
                        .detailed(crate::frame::access::INDIRECT_READ),
                    );
                }
                let mut label = format!(
                    "TraceRaysIndirect2(#{}, +{})",
                    dispatch.buffer, dispatch.offset
                );
                if let Some(declaration) = declaration {
                    label = format!(
                        "TraceRaysIndirect2({} x {} x {})",
                        declaration.width, declaration.height, declaration.depth
                    );
                    for region in declaration.regions() {
                        if !region.buffer.is_none() {
                            edges.push(ResourceEdge::read_span(
                                region.buffer,
                                buffer_span(
                                    self.capture,
                                    region.buffer,
                                    region.offset,
                                    Some(region.size),
                                )?,
                            ));
                        }
                    }
                }
                if let Some(mask) = self.invocation_mask_edge() {
                    edges.push(mask);
                }
                let index = self.push_leaf_at(EventKind::Dispatch, label, RAY_TRACING_BIND_POINT);
                self.events[index].edges = merge_edges(edges);
            }
            Command::BuildClusterAccelerationStructure { build } => {
                let layout = self.command_layout()?;
                let mut edges = Vec::with_capacity(layout.ranges.len());
                for range in &layout.ranges {
                    edges.push(layout_edge(self.capture, range)?);
                }
                self.push_leaf_with(
                    EventKind::Copy,
                    format!(
                        "BuildClusterAccelerationStructure({}, {})",
                        godray_model::vulkan::acceleration::cluster_op_type_name(build.op_type),
                        godray_model::vulkan::acceleration::cluster_op_mode_name(build.op_mode)
                    ),
                    merge_edges(edges),
                );
            }
            Command::BuildPartitionedAccelerationStructures { build } => {
                let layout = self.command_layout()?;
                let mut edges = Vec::with_capacity(layout.ranges.len());
                for range in &layout.ranges {
                    edges.push(layout_edge(self.capture, range)?);
                }
                self.push_leaf_with(
                    EventKind::Copy,
                    format!(
                        "BuildPartitionedAccelerationStructures({} instances, {} partitions)",
                        build.instance_count, build.partition_count
                    ),
                    merge_edges(edges),
                );
            }
            Command::BuildAccelerationStructures { builds } => {
                let mut edges = Vec::new();
                for build in builds {
                    let references = self.acceleration_structure_references(build);
                    for reference in references {
                        edges.push(
                            ResourceEdge::read(reference)
                                .detailed(crate::frame::access::AS_BUILD_READ_DETAIL),
                        );
                    }
                    for geometry in &build.geometries {
                        for slice in geometry_buffers(geometry) {
                            edges.push(
                                ResourceEdge::read_span(
                                    slice.buffer,
                                    buffer_span(self.capture, slice.buffer, slice.offset, None)?,
                                )
                                .detailed(crate::frame::access::AS_BUILD_INPUT_READ_DETAIL),
                            );
                        }
                        if let BuildGeometry::Triangles {
                            micromap: Some(micromap),
                            ..
                        } = geometry
                            && !micromap.micromap.is_none()
                        {
                            let detail = if micromap.khr {
                                crate::frame::access::AS_BUILD_READ_DETAIL
                            } else {
                                crate::frame::access::AS_BUILD_MICROMAP_READ_DETAIL
                            };
                            edges.push(ResourceEdge::read(micromap.micromap).detailed(detail));
                        }
                    }
                    if let Some((indirect, _)) = build.ranges.indirect()
                        && !indirect.address.buffer.is_none()
                    {
                        let commands = u64::from(indirect.geometry_count)
                            .saturating_mul(u64::from(indirect.stride));
                        edges.push(
                            ResourceEdge::read_span(
                                indirect.address.buffer,
                                buffer_span(
                                    self.capture,
                                    indirect.address.buffer,
                                    indirect.address.offset,
                                    Some(commands),
                                )?,
                            )
                            .detailed(crate::frame::access::AS_BUILD_INDIRECT_READ_DETAIL),
                        );
                    }
                    if let Some(source) = build.source.filter(|source| !source.is_none()) {
                        edges.push(
                            ResourceEdge::read(source)
                                .detailed(crate::frame::access::AS_BUILD_READ_DETAIL),
                        );
                    }
                    if !build.destination.is_none() {
                        edges.push(
                            ResourceEdge::write(build.destination)
                                .detailed(crate::frame::access::AS_BUILD_WRITE_DETAIL),
                        );
                    }
                }
                self.push_leaf_with(
                    EventKind::Copy,
                    format!("BuildAccelerationStructures({} builds)", builds.len()),
                    merge_edges(edges),
                );
            }
            Command::CopyAccelerationStructure {
                source,
                destination,
                mode,
            } => {
                self.push_leaf_with(
                    EventKind::Copy,
                    format!("CopyAccelerationStructure(mode {mode})"),
                    vec![
                        ResourceEdge::read(*source)
                            .detailed(crate::frame::access::AS_COPY_READ_DETAIL),
                        ResourceEdge::write(*destination)
                            .detailed(crate::frame::access::AS_COPY_WRITE_DETAIL),
                    ],
                );
            }
            Command::CopyAccelerationStructureToMemory {
                source,
                destination,
                mode,
            } => {
                let mut edges = vec![
                    ResourceEdge::read(*source).detailed(crate::frame::access::AS_COPY_READ_DETAIL),
                ];
                if !destination.buffer.is_none() {
                    edges.push(
                        ResourceEdge::write_span(
                            destination.buffer,
                            buffer_span(
                                self.capture,
                                destination.buffer,
                                destination.offset,
                                None,
                            )?,
                        )
                        .detailed(crate::frame::access::AS_TRANSFER_WRITE_DETAIL),
                    );
                }
                self.push_leaf_with(
                    EventKind::Copy,
                    format!("CopyAccelerationStructureToMemory(mode {mode})"),
                    merge_edges(edges),
                );
            }
            Command::CopyMemoryToAccelerationStructure {
                source,
                destination,
                mode,
            } => {
                let mut edges = vec![
                    ResourceEdge::write(*destination)
                        .detailed(crate::frame::access::AS_COPY_WRITE_DETAIL),
                ];
                if !source.buffer.is_none() {
                    edges.push(
                        ResourceEdge::read_span(
                            source.buffer,
                            buffer_span(self.capture, source.buffer, source.offset, None)?,
                        )
                        .detailed(crate::frame::access::AS_TRANSFER_READ_DETAIL),
                    );
                }
                self.push_leaf_with(
                    EventKind::Copy,
                    format!("CopyMemoryToAccelerationStructure(mode {mode})"),
                    merge_edges(edges),
                );
            }
            Command::BuildMicromaps { builds } => {
                let mut edges = Vec::new();
                for build in builds {
                    for slice in [build.data, build.triangle_array] {
                        if !slice.buffer.is_none() {
                            edges.push(
                                ResourceEdge::read_span(
                                    slice.buffer,
                                    buffer_span(self.capture, slice.buffer, slice.offset, None)?,
                                )
                                .detailed(crate::frame::access::MICROMAP_BUILD_READ_DETAIL),
                            );
                        }
                    }
                    if !build.scratch.buffer.is_none() {
                        edges.push(
                            ResourceEdge::write_span(
                                build.scratch.buffer,
                                buffer_span(
                                    self.capture,
                                    build.scratch.buffer,
                                    build.scratch.offset,
                                    None,
                                )?,
                            )
                            .detailed(crate::frame::access::MICROMAP_BUILD_WRITE_DETAIL),
                        );
                    }
                    if !build.destination.is_none() {
                        edges.push(
                            ResourceEdge::write(build.destination)
                                .detailed(crate::frame::access::MICROMAP_BUILD_WRITE_DETAIL),
                        );
                    }
                }
                self.push_leaf_with(
                    EventKind::Copy,
                    format!("BuildMicromaps({} builds)", builds.len()),
                    merge_edges(edges),
                );
            }
            Command::CopyMicromap {
                source,
                destination,
                mode,
            } => {
                self.push_leaf_with(
                    EventKind::Copy,
                    format!("CopyMicromap(mode {mode})"),
                    vec![
                        ResourceEdge::read(*source)
                            .detailed(crate::frame::access::MICROMAP_COPY_READ_DETAIL),
                        ResourceEdge::write(*destination)
                            .detailed(crate::frame::access::MICROMAP_COPY_WRITE_DETAIL),
                    ],
                );
            }
            Command::CopyMicromapToMemory {
                source,
                destination,
                mode,
            } => {
                let mut edges = vec![
                    ResourceEdge::read(*source)
                        .detailed(crate::frame::access::MICROMAP_COPY_READ_DETAIL),
                ];
                if !destination.buffer.is_none() {
                    edges.push(
                        ResourceEdge::write_span(
                            destination.buffer,
                            buffer_span(
                                self.capture,
                                destination.buffer,
                                destination.offset,
                                None,
                            )?,
                        )
                        .detailed(crate::frame::access::TRANSFER_WRITE_DETAIL),
                    );
                }
                self.push_leaf_with(
                    EventKind::Copy,
                    format!("CopyMicromapToMemory(mode {mode})"),
                    merge_edges(edges),
                );
            }
            Command::CopyMemoryToMicromap {
                source,
                destination,
                mode,
            } => {
                let mut edges = vec![
                    ResourceEdge::write(*destination)
                        .detailed(crate::frame::access::MICROMAP_COPY_WRITE_DETAIL),
                ];
                if !source.buffer.is_none() {
                    edges.push(
                        ResourceEdge::read_span(
                            source.buffer,
                            buffer_span(self.capture, source.buffer, source.offset, None)?,
                        )
                        .detailed(crate::frame::access::TRANSFER_READ_DETAIL),
                    );
                }
                self.push_leaf_with(
                    EventKind::Copy,
                    format!("CopyMemoryToMicromap(mode {mode})"),
                    merge_edges(edges),
                );
            }
            Command::WriteMicromapsProperties {
                micromaps,
                query_type,
                pool,
                first,
            } => {
                let mut edges = Vec::new();
                for micromap in micromaps {
                    if !micromap.is_none() {
                        edges.push(
                            ResourceEdge::read(*micromap)
                                .detailed(crate::frame::access::MICROMAP_COPY_READ_DETAIL),
                        );
                    }
                }
                let label = format!(
                    "WriteMicromapsProperties({} micromaps, type {query_type}, {} from {first})",
                    micromaps.len(),
                    self.capture.object_label(*pool)
                );
                self.push_leaf_with(EventKind::Query, label, merge_edges(edges));
            }
            Command::SetRayTracingPipelineStackSize { .. } => {}
            Command::UpdatePipelineIndirectBuffer { pipeline } => {
                let indirect = match self
                    .capture
                    .objects
                    .get(*pipeline)
                    .map(|entry| &entry.object)
                {
                    Some(godray_model::vulkan::Object::ComputePipeline(pipeline)) => {
                        pipeline.indirect
                    }
                    _ => None,
                };
                let edges = match indirect {
                    Some(indirect) if !indirect.buffer.is_none() => vec![
                        ResourceEdge::write_span(
                            indirect.buffer,
                            buffer_span(
                                self.capture,
                                indirect.buffer,
                                indirect.offset,
                                Some(indirect.size),
                            )?,
                        )
                        .detailed(crate::frame::access::TRANSFER_WRITE_DETAIL),
                    ],
                    _ => Vec::new(),
                };
                self.push_leaf_with(
                    EventKind::Copy,
                    format!("UpdatePipelineIndirectBuffer(#{pipeline})"),
                    edges,
                );
            }
            Command::WriteAccelerationStructuresProperties {
                structures,
                query_type,
                pool,
                first,
            } => {
                let mut edges = Vec::new();
                for structure in structures {
                    if !structure.is_none() {
                        edges.push(
                            ResourceEdge::read(*structure)
                                .detailed(crate::frame::access::AS_COPY_READ_DETAIL),
                        );
                    }
                }
                let label = format!(
                    "WriteAccelerationStructuresProperties({} structures, type {query_type}, {} from {first})",
                    structures.len(),
                    self.capture.object_label(*pool)
                );
                self.push_leaf_with(EventKind::Query, label, merge_edges(edges));
            }
            Command::CopyBuffer {
                source,
                destination,
                regions,
            } => {
                let label = format!("CopyBuffer({} regions)", regions.len());
                let copied = self.heap.copy_snapshot(
                    self.capture,
                    &regions
                        .iter()
                        .map(|region| {
                            (
                                *source,
                                region.source_offset,
                                *destination,
                                region.destination_offset,
                                region.size,
                            )
                        })
                        .collect::<Vec<_>>(),
                );
                let mut edges = Vec::new();
                let mut flows = Vec::new();
                for region in regions {
                    let source_span = buffer_span(
                        self.capture,
                        *source,
                        region.source_offset,
                        Some(region.size),
                    )?;
                    let destination_span = buffer_span(
                        self.capture,
                        *destination,
                        region.destination_offset,
                        Some(region.size),
                    )?;
                    edges.push(
                        ResourceEdge::read_span(*source, source_span)
                            .detailed(crate::frame::access::TRANSFER_READ_DETAIL),
                    );
                    edges.push(
                        ResourceEdge::write_span(*destination, destination_span)
                            .detailed(crate::frame::access::TRANSFER_WRITE_DETAIL),
                    );
                    if let (
                        ResourceSpan::Bytes {
                            offset: source_start,
                            ..
                        },
                        ResourceSpan::Bytes {
                            offset: destination_start,
                            size: length,
                        },
                    ) = (source_span, destination_span)
                    {
                        flows.push(DataFlow::bytes(
                            *source,
                            source_start,
                            *destination,
                            destination_start,
                            length,
                        ));
                    } else {
                        flows.push(DataFlow::mixing(
                            *source,
                            source_span,
                            *destination,
                            destination_span,
                        ));
                    }
                }
                let index = self.push_leaf_with(EventKind::Copy, label, merge_edges(edges));
                self.events[index].flows = flows;
                self.heap.apply_copied(copied);
            }
            Command::CopyBufferImage {
                buffer,
                image,
                to_image,
                regions,
                ..
            } => {
                let kind = if *to_image {
                    "CopyBufferToImage"
                } else {
                    "CopyImageToBuffer"
                };
                let label = format!("{kind}({} regions)", regions.len());
                let mut edges = Vec::new();
                let mut flows = Vec::new();
                for region in regions {
                    let span = image_region_span(
                        self.capture,
                        *image,
                        region.image_subresource,
                        region.image_offset,
                        region.image_extent,
                    );
                    let bytes = copy_buffer_region_span(self.capture, *buffer, *image, region)?;
                    match *to_image {
                        true => {
                            edges.push(
                                ResourceEdge::read_span(*buffer, bytes)
                                    .detailed(crate::frame::access::TRANSFER_READ_DETAIL),
                            );
                            edges.push(
                                ResourceEdge::write_span(*image, span)
                                    .detailed(crate::frame::access::TRANSFER_WRITE_DETAIL),
                            );
                            flows.push(DataFlow::mixing(*buffer, bytes, *image, span));
                        }
                        false => {
                            edges.push(
                                ResourceEdge::read_span(*image, span)
                                    .detailed(crate::frame::access::TRANSFER_READ_DETAIL),
                            );
                            edges.push(
                                ResourceEdge::write_span(*buffer, bytes)
                                    .detailed(crate::frame::access::TRANSFER_WRITE_DETAIL),
                            );
                            flows.push(DataFlow::mixing(*image, span, *buffer, bytes));
                        }
                    }
                }
                let index = self.push_leaf_with(EventKind::Copy, label, merge_edges(edges));
                self.events[index].flows = flows;
            }
            Command::CopyImage {
                source,
                destination,
                regions,
                ..
            } => {
                let label = format!("CopyImage({} regions)", regions.len());
                let mut edges = Vec::new();
                let mut flows = Vec::new();
                for region in regions {
                    let source_span = image_region_span(
                        self.capture,
                        *source,
                        region.source_subresource,
                        region.source_offset,
                        region.extent,
                    );
                    let destination_span = image_region_span(
                        self.capture,
                        *destination,
                        region.destination_subresource,
                        region.destination_offset,
                        region.extent,
                    );
                    edges.push(
                        ResourceEdge::read_span(*source, source_span)
                            .detailed(crate::frame::access::TRANSFER_READ_DETAIL),
                    );
                    edges.push(
                        ResourceEdge::write_span(*destination, destination_span)
                            .detailed(crate::frame::access::TRANSFER_WRITE_DETAIL),
                    );
                    flows.push(DataFlow::mixing(
                        *source,
                        source_span,
                        *destination,
                        destination_span,
                    ));
                }
                let index = self.push_leaf_with(EventKind::Copy, label, merge_edges(edges));
                self.events[index].flows = flows;
            }
            Command::BlitImage {
                source,
                destination,
                regions,
                ..
            } => {
                let label = format!("BlitImage({} regions)", regions.len());
                let mut edges = Vec::new();
                let mut flows = Vec::new();
                for region in regions {
                    let (source_offset, source_extent) = blit_extent(region.source_offsets);
                    let (destination_offset, destination_extent) =
                        blit_extent(region.destination_offsets);
                    let source_span = image_region_span(
                        self.capture,
                        *source,
                        region.source_subresource,
                        source_offset.map(|value| value as i32),
                        source_extent,
                    );
                    let destination_span = image_region_span(
                        self.capture,
                        *destination,
                        region.destination_subresource,
                        destination_offset.map(|value| value as i32),
                        destination_extent,
                    );
                    edges.push(
                        ResourceEdge::read_span(*source, source_span)
                            .detailed(crate::frame::access::BLIT_READ_DETAIL),
                    );
                    edges.push(
                        ResourceEdge::write_span(*destination, destination_span)
                            .detailed(crate::frame::access::BLIT_WRITE_DETAIL),
                    );
                    flows.push(DataFlow::mixing(
                        *source,
                        source_span,
                        *destination,
                        destination_span,
                    ));
                }
                let index = self.push_leaf_with(EventKind::Copy, label, merge_edges(edges));
                self.events[index].flows = flows;
            }
            Command::ResolveImage {
                source,
                destination,
                regions,
                ..
            } => {
                let label = format!("ResolveImage({} regions)", regions.len());
                let mut edges = Vec::new();
                let mut flows = Vec::new();
                for region in regions {
                    let source_span = image_region_span(
                        self.capture,
                        *source,
                        region.source_subresource,
                        region.source_offset,
                        region.extent,
                    );
                    let destination_span = image_region_span(
                        self.capture,
                        *destination,
                        region.destination_subresource,
                        region.destination_offset,
                        region.extent,
                    );
                    edges.push(
                        ResourceEdge::read_span(*source, source_span)
                            .detailed(crate::frame::access::RESOLVE_READ_DETAIL),
                    );
                    edges.push(
                        ResourceEdge::write_span(*destination, destination_span)
                            .detailed(crate::frame::access::RESOLVE_WRITE_DETAIL),
                    );
                    flows.push(DataFlow::mixing(
                        *source,
                        source_span,
                        *destination,
                        destination_span,
                    ));
                }
                let index = self.push_leaf_with(EventKind::Copy, label, merge_edges(edges));
                self.events[index].flows = flows;
            }
            Command::ClearColorImage { image, ranges, .. } => {
                let label = format!(
                    "ClearColorImage({}, {} ranges)",
                    self.capture.object_label(*image),
                    ranges.len()
                );
                let edges = ranges
                    .iter()
                    .map(|range| {
                        ResourceEdge::write_span(
                            *image,
                            image_span(self.capture, *image, Some(*range)),
                        )
                        .detailed(crate::frame::access::CLEAR_TRANSFER_WRITE_DETAIL)
                    })
                    .collect::<Vec<_>>();
                self.push_leaf_with(EventKind::Clear, label, merge_edges(edges));
            }
            Command::ClearDepthStencilImage { image, ranges, .. } => {
                let label = format!(
                    "ClearDepthStencilImage({}, {} ranges)",
                    self.capture.object_label(*image),
                    ranges.len()
                );
                let edges = ranges
                    .iter()
                    .map(|range| {
                        ResourceEdge::write_span(
                            *image,
                            image_span(self.capture, *image, Some(*range)),
                        )
                        .detailed(crate::frame::access::CLEAR_TRANSFER_WRITE_DETAIL)
                    })
                    .collect::<Vec<_>>();
                self.push_leaf_with(EventKind::Clear, label, merge_edges(edges));
            }
            Command::FillBuffer {
                buffer,
                offset,
                size,
                ..
            } => {
                let label = format!(
                    "FillBuffer({}, {size} bytes)",
                    self.capture.object_label(*buffer)
                );
                self.push_leaf_with(
                    EventKind::Copy,
                    label,
                    vec![
                        ResourceEdge::write_span(
                            *buffer,
                            buffer_span(self.capture, *buffer, *offset, Some(*size))?,
                        )
                        .detailed(crate::frame::access::CLEAR_TRANSFER_WRITE_DETAIL),
                    ],
                );
            }
            Command::UpdateBuffer {
                buffer,
                offset,
                data,
                ..
            } => {
                let label = format!(
                    "UpdateBuffer({}, {} bytes)",
                    self.capture.object_label(*buffer),
                    data.len()
                );
                self.push_leaf_with(
                    EventKind::Copy,
                    label,
                    vec![
                        ResourceEdge::write_span(
                            *buffer,
                            buffer_span(self.capture, *buffer, *offset, Some(data.len() as u64))?,
                        )
                        .detailed(crate::frame::access::CLEAR_TRANSFER_WRITE_DETAIL),
                    ],
                );
            }
            Command::Barrier {
                dependency_flags,
                buffer_barriers,
                image_barriers,
                memory_barriers,
                tensor_barriers,
                ..
            } => {
                let label = format!(
                    "PipelineBarrier({} buffers, {} images, {} memory, {} tensors)",
                    buffer_barriers.len(),
                    image_barriers.len(),
                    memory_barriers.len(),
                    tensor_barriers.len()
                );
                let mut syncs = Vec::new();
                for barrier in memory_barriers {
                    syncs.push(
                        SyncPoint::masked(
                            ObjectId::NONE,
                            ResourceSpan::Whole,
                            SyncMasks::of(
                                barrier.source_stage,
                                barrier.source_access,
                                barrier.source_access_3,
                                barrier.destination_stage,
                                barrier.destination_access,
                                barrier.destination_access_3,
                            ),
                        )
                        .with_flags(*dependency_flags),
                    );
                }
                for barrier in buffer_barriers {
                    if let Some(buffer) = barrier.buffer
                        && !buffer.is_none()
                    {
                        let span =
                            buffer_span(self.capture, buffer, barrier.offset, Some(barrier.size))?;
                        let transfer = ownership_transfer(
                            barrier.source_queue_family,
                            barrier.destination_queue_family,
                        );
                        let masks = ownership_masks(
                            barrier.source_stage,
                            barrier.source_access,
                            barrier.source_access_3,
                            barrier.destination_stage,
                            barrier.destination_access,
                            barrier.destination_access_3,
                            transfer.is_some(),
                            *dependency_flags,
                        );
                        let point = match transfer {
                            Some(transfer) => SyncPoint::transferring_masked(
                                buffer,
                                span,
                                transfer.source_family,
                                transfer.destination_family,
                                masks,
                            ),
                            None => SyncPoint::masked(buffer, span, masks),
                        };
                        syncs.push(point.with_flags(*dependency_flags));
                    }
                }
                for barrier in image_barriers {
                    if let Some(image) = barrier.image
                        && !image.is_none()
                    {
                        let span = image_span(self.capture, image, Some(barrier.range));
                        let transfer = ownership_transfer(
                            barrier.source_queue_family,
                            barrier.destination_queue_family,
                        );
                        let masks = ownership_masks(
                            barrier.source_stage,
                            barrier.source_access,
                            barrier.source_access_3,
                            barrier.destination_stage,
                            barrier.destination_access,
                            barrier.destination_access_3,
                            transfer.is_some(),
                            *dependency_flags,
                        );
                        let point = match (transfer, barrier.old_layout != barrier.new_layout) {
                            (Some(transfer), _) => SyncPoint::transferring_masked(
                                image,
                                span,
                                transfer.source_family,
                                transfer.destination_family,
                                masks,
                            ),
                            (None, true) => SyncPoint::transition_masked(
                                image,
                                span,
                                barrier.old_layout,
                                barrier.new_layout,
                                masks,
                            ),
                            (None, false) => SyncPoint::masked(image, span, masks),
                        };
                        syncs.push(point.with_flags(*dependency_flags));
                    }
                }
                for barrier in tensor_barriers {
                    if let Some(tensor) = barrier.tensor
                        && !tensor.is_none()
                    {
                        let masks = SyncMasks::of(
                            barrier.source_stage,
                            barrier.source_access,
                            0,
                            barrier.destination_stage,
                            barrier.destination_access,
                            0,
                        );
                        syncs.push(
                            SyncPoint::masked(tensor, ResourceSpan::Whole, masks)
                                .with_flags(*dependency_flags),
                        );
                    }
                }
                self.push_leaf_syncs(EventKind::Barrier, label, Vec::new(), merge_syncs(syncs));
            }
            Command::ExecuteCommands { command_buffers } => {
                let label = format!("ExecuteCommands({})", command_buffers.len());
                self.state_serial = self.state_serial.wrapping_add(1);
                self.open(EventKind::Execute, label);
                for recording in command_buffers {
                    self.saved.push(SavedState {
                        state: std::mem::take(&mut self.state),
                        serial: self.state_serial,
                    });
                    self.state_serial = self.state_serial.wrapping_add(1);
                    self.secondary_depth = self.secondary_depth.saturating_add(1);
                    self.walk_recording(recording.recording)?;
                    self.secondary_depth = self.secondary_depth.saturating_sub(1);
                    let saved = self.saved.pop().expect("godray saved state is balanced");
                    self.state = saved.state;
                    self.state_serial = saved.serial;
                    self.cached_state = None;
                }
                self.close(EventKind::Execute);
            }
            Command::ResetQueryPool { pool, first, count } => {
                let label = format!(
                    "ResetQueryPool({}, {count} queries from {first})",
                    self.capture.object_label(*pool)
                );
                self.push_leaf(EventKind::Query, label);
            }
            Command::BeginQuery { pool, query, .. } => {
                let label = format!(
                    "BeginQuery({}, query {query})",
                    self.capture.object_label(*pool)
                );
                let index = self.push_leaf(EventKind::Query, label);
                self.annotate_query(index, *pool, *query, QueryPhase::Begin);
            }
            Command::EndQuery { pool, query, .. } => {
                let label = format!(
                    "EndQuery({}, query {query})",
                    self.capture.object_label(*pool)
                );
                let index = self.push_leaf(EventKind::Query, label);
                self.annotate_query(index, *pool, *query, QueryPhase::End);
            }
            Command::WriteTimestamp {
                stage, pool, query, ..
            } => {
                let mut label = format!(
                    "WriteTimestamp({}, query {query}, stage {stage:#x})",
                    self.capture.object_label(*pool)
                );
                if let Some(elapsed) = self
                    .capture
                    .query_elapsed(self.capture_frame, *pool, *query)
                {
                    label.push_str(&format!(" at {elapsed:.3} ns"));
                }
                let index = self.push_leaf(EventKind::Query, label);
                self.annotate_query(index, *pool, *query, QueryPhase::Point);
            }
            Command::CopyQueryPoolResults {
                pool,
                first,
                count,
                destination,
                offset,
                stride,
                ..
            } => {
                let label = format!(
                    "CopyQueryPoolResults({}, {count} from {first} to {})",
                    self.capture.object_label(*pool),
                    self.capture.object_label(*destination)
                );
                let size = u64::from(*count).saturating_mul(*stride);
                self.push_leaf_with(
                    EventKind::Copy,
                    label,
                    vec![
                        ResourceEdge::write_span(
                            *destination,
                            buffer_span(self.capture, *destination, *offset, Some(size))?,
                        )
                        .detailed(crate::frame::access::TRANSFER_WRITE_DETAIL),
                    ],
                );
            }
            Command::SetEvent {
                event, dependency, ..
            } => {
                let label = format!("SetEvent({})", self.capture.object_label(*event));
                let stage = dependency.as_ref().map_or(0, |dependency| {
                    dependency.source_stage
                        | dependency
                            .memory_barriers
                            .iter()
                            .fold(0u64, |stages, barrier| stages | barrier.source_stage)
                        | dependency
                            .buffer_barriers
                            .iter()
                            .fold(0u64, |stages, barrier| stages | barrier.source_stage)
                        | dependency
                            .image_barriers
                            .iter()
                            .fold(0u64, |stages, barrier| stages | barrier.source_stage)
                        | dependency
                            .tensor_barriers
                            .iter()
                            .fold(0u64, |stages, barrier| stages | barrier.source_stage)
                });
                let index = self.push_leaf(EventKind::Event, label);
                self.events[index].device_event = Some(DeviceEvent::Set {
                    event: *event,
                    stage,
                });
            }
            Command::ResetEvent { event, stage, .. } => {
                let label = format!("ResetEvent({})", self.capture.object_label(*event));
                let index = self.push_leaf(EventKind::Event, label);
                self.events[index].device_event = Some(DeviceEvent::Reset {
                    event: *event,
                    stage: *stage,
                });
            }
            Command::WaitEvents {
                events,
                dependencies,
                ..
            } => {
                let mut syncs = Vec::new();
                let mut buffers = 0usize;
                let mut images = 0usize;
                let mut tensors = 0usize;
                for dependency in dependencies {
                    buffers += dependency.buffer_barriers.len();
                    images += dependency.image_barriers.len();
                    tensors += dependency.tensor_barriers.len();
                    for barrier in &dependency.memory_barriers {
                        syncs.push(
                            SyncPoint::masked(
                                ObjectId::NONE,
                                ResourceSpan::Whole,
                                SyncMasks::of(
                                    barrier.source_stage,
                                    barrier.source_access,
                                    barrier.source_access_3,
                                    barrier.destination_stage,
                                    barrier.destination_access,
                                    barrier.destination_access_3,
                                ),
                            )
                            .with_flags(dependency.dependency_flags),
                        );
                    }
                    for barrier in &dependency.buffer_barriers {
                        if let Some(buffer) = barrier.buffer
                            && !buffer.is_none()
                        {
                            let span = buffer_span(
                                self.capture,
                                buffer,
                                barrier.offset,
                                Some(barrier.size),
                            )?;
                            let transfer = ownership_transfer(
                                barrier.source_queue_family,
                                barrier.destination_queue_family,
                            );
                            let masks = ownership_masks(
                                barrier.source_stage,
                                barrier.source_access,
                                barrier.source_access_3,
                                barrier.destination_stage,
                                barrier.destination_access,
                                barrier.destination_access_3,
                                transfer.is_some(),
                                dependency.dependency_flags,
                            );
                            let point = match transfer {
                                Some(transfer) => SyncPoint::transferring_masked(
                                    buffer,
                                    span,
                                    transfer.source_family,
                                    transfer.destination_family,
                                    masks,
                                ),
                                None => SyncPoint::masked(buffer, span, masks),
                            };
                            syncs.push(point.with_flags(dependency.dependency_flags));
                        }
                    }
                    for barrier in &dependency.image_barriers {
                        if let Some(image) = barrier.image
                            && !image.is_none()
                        {
                            let span = image_span(self.capture, image, Some(barrier.range));
                            let transfer = ownership_transfer(
                                barrier.source_queue_family,
                                barrier.destination_queue_family,
                            );
                            let masks = ownership_masks(
                                barrier.source_stage,
                                barrier.source_access,
                                barrier.source_access_3,
                                barrier.destination_stage,
                                barrier.destination_access,
                                barrier.destination_access_3,
                                transfer.is_some(),
                                dependency.dependency_flags,
                            );
                            let point = match (transfer, barrier.old_layout != barrier.new_layout) {
                                (Some(transfer), _) => SyncPoint::transferring_masked(
                                    image,
                                    span,
                                    transfer.source_family,
                                    transfer.destination_family,
                                    masks,
                                ),
                                (None, true) => SyncPoint::transition_masked(
                                    image,
                                    span,
                                    barrier.old_layout,
                                    barrier.new_layout,
                                    masks,
                                ),
                                (None, false) => SyncPoint::masked(image, span, masks),
                            };
                            syncs.push(point.with_flags(dependency.dependency_flags));
                        }
                    }
                    for barrier in &dependency.tensor_barriers {
                        if let Some(tensor) = barrier.tensor
                            && !tensor.is_none()
                        {
                            let masks = SyncMasks::of(
                                barrier.source_stage,
                                barrier.source_access,
                                0,
                                barrier.destination_stage,
                                barrier.destination_access,
                                0,
                            );
                            syncs.push(
                                SyncPoint::masked(tensor, ResourceSpan::Whole, masks)
                                    .with_flags(dependency.dependency_flags),
                            );
                        }
                    }
                }
                let label = format!(
                    "WaitEvents({} events, {buffers} buffers, {images} images, {tensors} tensors)",
                    events.len()
                );
                let index =
                    self.push_leaf_syncs(EventKind::Barrier, label, Vec::new(), merge_syncs(syncs));
                self.events[index].device_event = Some(DeviceEvent::Wait {
                    events: events.clone(),
                });
            }
            Command::ConditionalRenderingBegin {
                buffer,
                offset,
                flags,
                address_flags,
            } => {
                let label = format!(
                    "ConditionalRendering({}, offset {offset}, flags {flags}{})",
                    self.capture.object_label(*buffer),
                    address_flags_suffix(*address_flags)
                );
                self.open_with(
                    EventKind::Condition,
                    label,
                    vec![
                        ResourceEdge::read_span(
                            *buffer,
                            buffer_span(self.capture, *buffer, *offset, Some(4))?,
                        )
                        .detailed(crate::frame::access::TRANSFER_READ_DETAIL),
                    ],
                );
            }
            Command::ConditionalRenderingEnd => self.close(EventKind::Condition),
            Command::BindDescriptorBuffers { .. } => {}
            Command::BindResourceHeap {
                buffer,
                offset,
                size,
                reserved_offset,
                reserved_size,
            } => {
                self.state
                    .heap
                    .bind_resource_heap(crate::frame::heap::HeapBinding {
                        buffer: *buffer,
                        offset: *offset,
                        size: *size,
                        reserved_offset: *reserved_offset,
                        reserved_size: *reserved_size,
                    });
                self.state.descriptor_sets.clear();
                self.state.compute_descriptor_sets.clear();
                self.state.ray_tracing_descriptor_sets.clear();
                self.state.subpass_descriptor_sets.clear();
            }
            Command::BindSamplerHeap {
                buffer,
                offset,
                size,
                reserved_offset,
                reserved_size,
            } => {
                self.state
                    .heap
                    .bind_sampler_heap(crate::frame::heap::HeapBinding {
                        buffer: *buffer,
                        offset: *offset,
                        size: *size,
                        reserved_offset: *reserved_offset,
                        reserved_size: *reserved_size,
                    });
                self.state.descriptor_sets.clear();
                self.state.compute_descriptor_sets.clear();
                self.state.ray_tracing_descriptor_sets.clear();
                self.state.subpass_descriptor_sets.clear();
            }
            Command::PushData { offset, bank, data } => {
                self.state
                    .push_constants
                    .retain(|range| range.bank != *bank);
                for slots in [
                    &mut self.state.descriptor_sets,
                    &mut self.state.compute_descriptor_sets,
                    &mut self.state.ray_tracing_descriptor_sets,
                    &mut self.state.subpass_descriptor_sets,
                ] {
                    for slot in slots.iter_mut() {
                        slot.pushed.clear();
                    }
                }
                self.state.heap.push_data(*bank, *offset, data);
            }
            Command::BindShaders { stages, shaders } => {
                for (stage, shader) in stages.iter().zip(shaders.iter()) {
                    if shader.is_none() {
                        self.state.shader_objects.remove(stage);
                    } else {
                        self.state.shader_objects.insert(*stage, *shader);
                    }
                }
                let label = format!(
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
                );
                self.push_leaf(EventKind::Bind, label);
            }
            Command::SetDeviceMask { mask } => {
                self.push_leaf(EventKind::Label, format!("SetDeviceMask({mask:#x})"));
            }
            Command::ConvertCooperativeVectorMatrix { conversions } => {
                let label = format!(
                    "ConvertCooperativeVectorMatrix({} conversions)",
                    conversions.len()
                );
                let mut edges = Vec::new();
                let mut flows = Vec::new();
                for conversion in conversions {
                    let source = conversion.source.buffer;
                    let source_span = buffer_span(
                        self.capture,
                        source,
                        conversion.source.offset,
                        Some(conversion.source_size),
                    )?;
                    let destination = conversion.destination.buffer;
                    let destination_span = buffer_span(
                        self.capture,
                        destination,
                        conversion.destination.offset,
                        Some(conversion.destination_size),
                    )?;
                    edges.push(
                        ResourceEdge::read_span(source, source_span)
                            .detailed(crate::frame::access::TRANSFER_READ_DETAIL),
                    );
                    edges.push(
                        ResourceEdge::write_span(destination, destination_span)
                            .detailed(crate::frame::access::TRANSFER_WRITE_DETAIL),
                    );
                    flows.push(DataFlow::mixing(
                        source,
                        source_span,
                        destination,
                        destination_span,
                    ));
                }
                let index = self.push_leaf_with(EventKind::Copy, label, merge_edges(edges));
                self.events[index].flows = flows;
            }
            Command::CopyMemory { regions } => {
                let label = format!("CopyMemory({} regions)", regions.len());
                let copied = self.heap.copy_snapshot(
                    self.capture,
                    &regions
                        .iter()
                        .map(|region| {
                            (
                                region.source.buffer,
                                region.source.offset,
                                region.destination.buffer,
                                region.destination.offset,
                                region.source_size.min(region.destination_size),
                            )
                        })
                        .collect::<Vec<_>>(),
                );
                let mut edges = Vec::new();
                let mut flows = Vec::new();
                for region in regions {
                    let source = region.source.buffer;
                    let destination = region.destination.buffer;
                    let source_span = buffer_span(
                        self.capture,
                        source,
                        region.source.offset,
                        Some(region.source_size),
                    )?;
                    let destination_span = buffer_span(
                        self.capture,
                        destination,
                        region.destination.offset,
                        Some(region.source_size.min(region.destination_size)),
                    )?;
                    edges.push(
                        ResourceEdge::read_span(source, source_span)
                            .detailed(crate::frame::access::TRANSFER_READ_DETAIL),
                    );
                    edges.push(
                        ResourceEdge::write_span(destination, destination_span)
                            .detailed(crate::frame::access::TRANSFER_WRITE_DETAIL),
                    );
                    if let (
                        ResourceSpan::Bytes {
                            offset: source_start,
                            ..
                        },
                        ResourceSpan::Bytes {
                            offset: destination_start,
                            size: length,
                        },
                    ) = (source_span, destination_span)
                    {
                        flows.push(DataFlow::bytes(
                            source,
                            source_start,
                            destination,
                            destination_start,
                            length,
                        ));
                    } else {
                        flows.push(DataFlow::mixing(
                            source,
                            source_span,
                            destination,
                            destination_span,
                        ));
                    }
                }
                let index = self.push_leaf_with(EventKind::Copy, label, merge_edges(edges));
                self.events[index].flows = flows;
                self.heap.apply_copied(copied);
            }
            Command::CopyMemoryImage {
                image,
                to_image,
                regions,
            } => {
                let kind = if *to_image {
                    "CopyMemoryToImage"
                } else {
                    "CopyImageToMemory"
                };
                let label = format!("{kind}({} regions)", regions.len());
                let mut edges = Vec::new();
                let mut flows = Vec::new();
                for region in regions {
                    let buffer = region.buffer.buffer;
                    let span = image_span(
                        self.capture,
                        *image,
                        Some(SubresourceRange::of_layers(region.image_subresource)),
                    );
                    let legacy = godray_model::vulkan::BufferImageCopy {
                        buffer_offset: region.buffer.offset,
                        buffer_row_length: region.buffer_row_length,
                        buffer_image_height: region.buffer_image_height,
                        image_subresource: region.image_subresource,
                        image_offset: region.image_offset,
                        image_extent: region.image_extent,
                    };
                    let bytes = copy_buffer_region_span(self.capture, buffer, *image, &legacy)?;
                    match *to_image {
                        true => {
                            edges.push(
                                ResourceEdge::read_span(buffer, bytes)
                                    .detailed(crate::frame::access::TRANSFER_READ_DETAIL),
                            );
                            edges.push(
                                ResourceEdge::write_span(*image, span)
                                    .detailed(crate::frame::access::TRANSFER_WRITE_DETAIL),
                            );
                            flows.push(DataFlow::mixing(buffer, bytes, *image, span));
                        }
                        false => {
                            edges.push(
                                ResourceEdge::read_span(*image, span)
                                    .detailed(crate::frame::access::TRANSFER_READ_DETAIL),
                            );
                            edges.push(
                                ResourceEdge::write_span(buffer, bytes)
                                    .detailed(crate::frame::access::TRANSFER_WRITE_DETAIL),
                            );
                            flows.push(DataFlow::mixing(*image, span, buffer, bytes));
                        }
                    }
                }
                let index = self.push_leaf_with(EventKind::Copy, label, merge_edges(edges));
                self.events[index].flows = flows;
            }
            Command::CopyMemoryIndirect {
                commands,
                copy_count,
                stride,
                ..
            } => {
                let label = format!("CopyMemoryIndirect({copy_count} copies, stride {stride})");
                let commands_bytes = u64::from(*copy_count).saturating_mul(*stride);
                let mut edges = Vec::new();
                if !commands.buffer.is_none() {
                    edges.push(
                        ResourceEdge::read_span(
                            commands.buffer,
                            buffer_span(
                                self.capture,
                                commands.buffer,
                                commands.offset,
                                Some(commands_bytes),
                            )?,
                        )
                        .detailed(crate::frame::access::TRANSFER_READ_DETAIL),
                    );
                }
                let mut flows = Vec::new();
                let mut copied_regions = Vec::new();
                if let Some(content) = self.heap.buffer_bytes(
                    self.capture,
                    self.capture_frame,
                    self.submission,
                    commands.buffer,
                ) {
                    for index in 0..u64::from(*copy_count) {
                        let base = commands
                            .offset
                            .saturating_add(index.saturating_mul(*stride));
                        let Some(source_address) = read_le_u64(&content, base) else {
                            break;
                        };
                        let Some(destination_address) = read_le_u64(&content, base + 8) else {
                            break;
                        };
                        let Some(size) = read_le_u64(&content, base + 16) else {
                            break;
                        };
                        let Some((source, source_offset)) =
                            captured_buffer_range(self.capture, source_address, size)
                        else {
                            continue;
                        };
                        let Some((destination, destination_offset)) =
                            captured_buffer_range(self.capture, destination_address, size)
                        else {
                            continue;
                        };
                        let source_span =
                            buffer_span(self.capture, source, source_offset, Some(size))?;
                        let destination_span =
                            buffer_span(self.capture, destination, destination_offset, Some(size))?;
                        edges.push(
                            ResourceEdge::read_span(source, source_span)
                                .detailed(crate::frame::access::TRANSFER_READ_DETAIL),
                        );
                        edges.push(
                            ResourceEdge::write_span(destination, destination_span)
                                .detailed(crate::frame::access::TRANSFER_WRITE_DETAIL),
                        );
                        flows.push(DataFlow::bytes(
                            source,
                            source_offset,
                            destination,
                            destination_offset,
                            size,
                        ));
                        copied_regions.push((
                            source,
                            source_offset,
                            destination,
                            destination_offset,
                            size,
                        ));
                    }
                }
                let copied = self.heap.copy_snapshot(self.capture, &copied_regions);
                let index = self.push_leaf_with(EventKind::Copy, label, merge_edges(edges));
                self.events[index].flows = flows;
                self.heap.apply_copied(copied);
            }
            Command::CopyMemoryToImageIndirect {
                commands,
                copy_count,
                stride,
                image,
                subresources,
                ..
            } => {
                let label = format!(
                    "CopyMemoryToImageIndirect({}, {copy_count} copies, stride {stride})",
                    self.capture.object_label(*image)
                );
                let commands_bytes = u64::from(*copy_count).saturating_mul(*stride);
                let mut edges = Vec::new();
                if !commands.buffer.is_none() {
                    edges.push(
                        ResourceEdge::read_span(
                            commands.buffer,
                            buffer_span(
                                self.capture,
                                commands.buffer,
                                commands.offset,
                                Some(commands_bytes),
                            )?,
                        )
                        .detailed(crate::frame::access::TRANSFER_READ_DETAIL),
                    );
                }
                let mut flows = Vec::new();
                let content = self.heap.buffer_bytes(
                    self.capture,
                    self.capture_frame,
                    self.submission,
                    commands.buffer,
                );
                for (index, subresource) in subresources.iter().enumerate() {
                    let span = image_span(
                        self.capture,
                        *image,
                        Some(SubresourceRange::of_layers(*subresource)),
                    );
                    edges.push(
                        ResourceEdge::write_span(*image, span)
                            .detailed(crate::frame::access::TRANSFER_WRITE_DETAIL),
                    );
                    if (index as u64) >= u64::from(*copy_count) {
                        continue;
                    }
                    let Some(content) = content.as_ref() else {
                        continue;
                    };
                    let base = commands
                        .offset
                        .saturating_add((index as u64).saturating_mul(*stride));
                    let Some(source_address) = read_le_u64(content, base) else {
                        continue;
                    };
                    let Some((source, source_offset)) =
                        captured_buffer_range(self.capture, source_address, 0)
                    else {
                        continue;
                    };
                    let source_span = buffer_span(self.capture, source, source_offset, None)?;
                    edges.push(
                        ResourceEdge::read_span(source, source_span)
                            .detailed(crate::frame::access::TRANSFER_READ_DETAIL),
                    );
                    flows.push(DataFlow::mixing(source, source_span, *image, span));
                }
                let index = self.push_leaf_with(EventKind::Copy, label, merge_edges(edges));
                self.events[index].flows = flows;
            }
            Command::DecompressMemory { regions } => {
                let label = format!("DecompressMemory({} regions)", regions.len());
                let mut edges = Vec::new();
                let mut flows = Vec::new();
                for region in regions {
                    let source = region.source.buffer;
                    let destination = region.destination.buffer;
                    let source_span = buffer_span(
                        self.capture,
                        source,
                        region.source.offset,
                        Some(region.compressed_size),
                    )?;
                    let destination_span = buffer_span(
                        self.capture,
                        destination,
                        region.destination.offset,
                        Some(region.decompressed_size),
                    )?;
                    edges.push(
                        ResourceEdge::read_span(source, source_span)
                            .detailed(crate::frame::access::TRANSFER_READ_DETAIL),
                    );
                    edges.push(
                        ResourceEdge::write_span(destination, destination_span)
                            .detailed(crate::frame::access::TRANSFER_WRITE_DETAIL),
                    );
                    flows.push(DataFlow::mixing(
                        source,
                        source_span,
                        destination,
                        destination_span,
                    ));
                }
                let index = self.push_leaf_with(EventKind::Copy, label, merge_edges(edges));
                self.events[index].flows = flows;
            }
            Command::DecompressMemoryIndirect {
                commands,
                count,
                stride,
                method,
                max_count,
            } => {
                let label = format!(
                    "DecompressMemoryIndirect(stride {stride}, method {method:?}, max {max_count:?})"
                );
                let mut edges = Vec::new();
                if !commands.buffer.is_none() {
                    let commands_bytes = max_count
                        .map(|maximum| u64::from(maximum).saturating_mul(u64::from(*stride)));
                    edges.push(
                        ResourceEdge::read_span(
                            commands.buffer,
                            buffer_span(
                                self.capture,
                                commands.buffer,
                                commands.offset,
                                commands_bytes,
                            )?,
                        )
                        .detailed(crate::frame::access::TRANSFER_READ_DETAIL),
                    );
                }
                if !count.buffer.is_none() {
                    edges.push(
                        ResourceEdge::read_span(
                            count.buffer,
                            buffer_span(self.capture, count.buffer, count.offset, Some(4))?,
                        )
                        .detailed(crate::frame::access::TRANSFER_READ_DETAIL),
                    );
                }
                let mut flows = Vec::new();
                let count_value = self
                    .heap
                    .buffer_bytes(
                        self.capture,
                        self.capture_frame,
                        self.submission,
                        count.buffer,
                    )
                    .and_then(|bytes| read_le_u32(&bytes, count.offset));
                if let (Some(content), Some(mut regions)) = (
                    self.heap.buffer_bytes(
                        self.capture,
                        self.capture_frame,
                        self.submission,
                        commands.buffer,
                    ),
                    count_value,
                ) {
                    if let Some(maximum) = max_count {
                        regions = regions.min(*maximum);
                    }
                    let entry_size = if method.is_some() { 32u64 } else { 40u64 };
                    for index in 0..u64::from(regions) {
                        let base = commands
                            .offset
                            .saturating_add(index.saturating_mul(u64::from(*stride)));
                        let Some(source_address) = read_le_u64(&content, base) else {
                            break;
                        };
                        let Some(destination_address) = read_le_u64(&content, base + 8) else {
                            break;
                        };
                        let Some(compressed) = read_le_u64(&content, base + 16) else {
                            break;
                        };
                        let Some(decompressed) = read_le_u64(&content, base + 24) else {
                            break;
                        };
                        if entry_size == 40 && read_le_u64(&content, base + 32).is_none() {
                            break;
                        }
                        let Some((source, source_offset)) =
                            captured_buffer_range(self.capture, source_address, compressed)
                        else {
                            continue;
                        };
                        let Some((destination, destination_offset)) =
                            captured_buffer_range(self.capture, destination_address, decompressed)
                        else {
                            continue;
                        };
                        let source_span =
                            buffer_span(self.capture, source, source_offset, Some(compressed))?;
                        let destination_span = buffer_span(
                            self.capture,
                            destination,
                            destination_offset,
                            Some(decompressed),
                        )?;
                        edges.push(
                            ResourceEdge::read_span(source, source_span)
                                .detailed(crate::frame::access::TRANSFER_READ_DETAIL),
                        );
                        edges.push(
                            ResourceEdge::write_span(destination, destination_span)
                                .detailed(crate::frame::access::TRANSFER_WRITE_DETAIL),
                        );
                        flows.push(DataFlow::mixing(
                            source,
                            source_span,
                            destination,
                            destination_span,
                        ));
                    }
                }
                let index = self.push_leaf_with(EventKind::Copy, label, merge_edges(edges));
                self.events[index].flows = flows;
            }
            Command::SetPerformanceMarkerIntel { marker } => {
                self.push_leaf(
                    EventKind::Label,
                    format!("SetPerformanceMarkerINTEL({marker:#x})"),
                );
            }
            Command::SetPerformanceOverrideIntel {
                ty,
                enable,
                parameter,
            } => {
                self.push_leaf(
                    EventKind::Label,
                    format!(
                        "SetPerformanceOverrideINTEL(type {ty}, enable {enable}, parameter {parameter:#x})"
                    ),
                );
            }
            Command::SetPerformanceStreamMarkerIntel { marker } => {
                self.push_leaf(
                    EventKind::Label,
                    format!("SetPerformanceStreamMarkerINTEL({marker:#x})"),
                );
            }
            Command::FillMemory {
                destination,
                size,
                data,
                flags,
            } => {
                let buffer = destination.buffer;
                let label = format!(
                    "FillMemory({}, +{}, {size} bytes, {data:#x}{})",
                    self.capture.object_label(buffer),
                    destination.offset,
                    address_flags_suffix(*flags)
                );
                self.push_leaf_with(
                    EventKind::Copy,
                    label,
                    vec![
                        ResourceEdge::write_span(
                            buffer,
                            buffer_span(self.capture, buffer, destination.offset, Some(*size))?,
                        )
                        .detailed(crate::frame::access::TRANSFER_WRITE_DETAIL),
                    ],
                );
            }
            Command::UpdateMemory {
                destination,
                data,
                flags,
            } => {
                let buffer = destination.buffer;
                let label = format!(
                    "UpdateMemory({}, +{}, {} bytes{})",
                    self.capture.object_label(buffer),
                    destination.offset,
                    data.len(),
                    address_flags_suffix(*flags)
                );
                self.push_leaf_with(
                    EventKind::Copy,
                    label,
                    vec![
                        ResourceEdge::write_span(
                            buffer,
                            buffer_span(
                                self.capture,
                                buffer,
                                destination.offset,
                                Some(data.len() as u64),
                            )?,
                        )
                        .detailed(crate::frame::access::TRANSFER_WRITE_DETAIL),
                    ],
                );
            }
            Command::CopyQueryPoolResultsMemory {
                pool,
                first,
                count,
                destination,
                stride,
                address_flags,
                ..
            } => {
                let label = format!(
                    "CopyQueryPoolResultsMemory({}, {count} from {first} to {}{})",
                    self.capture.object_label(*pool),
                    self.capture.object_label(destination.buffer),
                    address_flags_suffix(*address_flags)
                );
                let size = u64::from(*count).saturating_mul(*stride);
                self.push_leaf_with(
                    EventKind::Copy,
                    label,
                    vec![
                        ResourceEdge::write_span(
                            destination.buffer,
                            buffer_span(
                                self.capture,
                                destination.buffer,
                                destination.offset,
                                Some(size),
                            )?,
                        )
                        .detailed(crate::frame::access::TRANSFER_WRITE_DETAIL),
                    ],
                );
            }
            Command::WriteMemoryMarker {
                stage,
                destination,
                marker,
                flags,
            } => {
                let buffer = destination.buffer;
                let label = format!(
                    "WriteMemoryMarker({}, +{}, marker {marker}, stage {stage:#x}{})",
                    self.capture.object_label(buffer),
                    destination.offset,
                    address_flags_suffix(*flags)
                );
                self.push_leaf_with(
                    EventKind::Marker,
                    label,
                    vec![
                        ResourceEdge::write_span(
                            buffer,
                            buffer_span(self.capture, buffer, destination.offset, Some(4))?,
                        )
                        .detailed(crate::frame::access::TRANSFER_WRITE_DETAIL),
                    ],
                );
            }
            Command::OpticalFlowExecute {
                session,
                flags,
                regions,
            } => {
                let bindings = self
                    .optical_flow_bindings
                    .get(session)
                    .copied()
                    .unwrap_or([None; 9]);
                let mut edges = Vec::new();
                for (index, binding) in bindings.iter().enumerate() {
                    let Some((view, _)) = binding else {
                        continue;
                    };
                    let Some(image) = self.capture.image_of_view(*view) else {
                        continue;
                    };
                    let span = view_span(self.capture, *view);
                    if matches!(index, 4..=8) {
                        edges.push(
                            ResourceEdge::write_span(image, span)
                                .detailed(crate::frame::access::OPTICAL_FLOW_WRITE_DETAIL),
                        );
                    } else {
                        edges.push(
                            ResourceEdge::read_span(image, span)
                                .detailed(crate::frame::access::OPTICAL_FLOW_READ_DETAIL),
                        );
                    }
                }
                let label = format!(
                    "OpticalFlowExecute({}, {} regions, flags {flags:#x})",
                    self.capture.object_label(*session),
                    regions.len()
                );
                let index = self.push_leaf_with(EventKind::Dispatch, label, edges);
                self.events[index].optical_flow_regions = Some(regions.clone());
            }
            Command::CudaLaunchKernel {
                grid,
                block,
                params,
                resources,
                ..
            }
            | Command::CuLaunchKernel {
                grid,
                block,
                params,
                resources,
                ..
            } => {
                let api = if matches!(command, Command::CuLaunchKernel { .. }) {
                    "CuLaunchKernel"
                } else {
                    "CudaLaunchKernel"
                };
                let mut edges = Vec::new();
                for resource in resources {
                    if resource.is_none() {
                        continue;
                    }
                    edges.push(
                        ResourceEdge::accessed_span(
                            *resource,
                            ResourceAccess::ReadWrite,
                            ResourceSpan::Whole,
                        )
                        .detailed(
                            crate::frame::access::storage_readwrite_detail(
                                crate::frame::access::stage::COMPUTE_SHADER,
                            ),
                        ),
                    );
                }
                let label = format!(
                    "{api}({} x {} x {}, block {} x {} x {}, {} params, {} buffers)",
                    grid[0],
                    grid[1],
                    grid[2],
                    block[0],
                    block[1],
                    block[2],
                    params.len(),
                    resources.len()
                );
                self.push_leaf_with(EventKind::Dispatch, label, merge_edges(edges));
            }
            Command::CopyTensor {
                source,
                destination,
                regions,
            } => {
                let label = format!(
                    "CopyTensor({}, {}, {} regions)",
                    self.capture.object_label(*source),
                    self.capture.object_label(*destination),
                    regions.len()
                );
                self.push_leaf_with(
                    EventKind::Copy,
                    label,
                    merge_edges(vec![
                        ResourceEdge::read(*source)
                            .detailed(crate::frame::access::TRANSFER_READ_DETAIL),
                        ResourceEdge::write(*destination)
                            .detailed(crate::frame::access::TRANSFER_WRITE_DETAIL),
                    ]),
                );
            }
            Command::ExecuteGeneratedCommands { info } => {
                let layout_id = info.layout();
                let layout = self
                    .capture
                    .objects
                    .get(layout_id)
                    .map(|entry| &entry.object);
                let (action, label, reads) = match info {
                    godray_model::vulkan::GeneratedCommandsInfo::Ext(info) => {
                        let Some(Object::IndirectCommandsLayoutExt(layout)) = layout else {
                            return Err(crate::frame::Error::InvalidGeneratedCommands(layout_id));
                        };
                        let action = layout
                            .action()
                            .ok_or(crate::frame::Error::InvalidGeneratedCommands(layout_id))?;
                        let label = format!(
                            "ExecuteGeneratedCommandsExt({}, {}, {} sequences, {})",
                            self.capture.object_label(layout_id),
                            if info.execution_set.is_none() {
                                "bound pipeline".to_owned()
                            } else {
                                self.capture.object_label(info.execution_set)
                            },
                            info.max_sequence_count,
                            action.name()
                        );
                        let mut reads = Vec::new();
                        if !info.indirect.buffer.is_none() && info.indirect_size != 0 {
                            reads.push(
                                ResourceEdge::read_span(
                                    info.indirect.buffer,
                                    buffer_span(
                                        self.capture,
                                        info.indirect.buffer,
                                        info.indirect.offset,
                                        Some(info.indirect_size),
                                    )?,
                                )
                                .detailed(crate::frame::access::INDIRECT_READ),
                            );
                        }
                        if let Some(sequence_count) = info.sequence_count
                            && !sequence_count.buffer.is_none()
                        {
                            reads.push(
                                ResourceEdge::read_span(
                                    sequence_count.buffer,
                                    buffer_span(
                                        self.capture,
                                        sequence_count.buffer,
                                        sequence_count.offset,
                                        Some(4),
                                    )?,
                                )
                                .detailed(crate::frame::access::INDIRECT_READ),
                            );
                        }
                        (action, label, reads)
                    }
                    godray_model::vulkan::GeneratedCommandsInfo::Nv(info) => {
                        let Some(Object::IndirectCommandsLayoutNv(layout)) = layout else {
                            return Err(crate::frame::Error::InvalidGeneratedCommands(layout_id));
                        };
                        let action = layout
                            .action()
                            .ok_or(crate::frame::Error::InvalidGeneratedCommands(layout_id))?;
                        let label = format!(
                            "ExecuteGeneratedCommandsNv({}, {}, {} streams, {} sequences, {})",
                            self.capture.object_label(layout_id),
                            if info.pipeline.is_none() {
                                "no pipeline".to_owned()
                            } else {
                                self.capture.object_label(info.pipeline)
                            },
                            info.streams.len(),
                            info.sequences_count,
                            action.name()
                        );
                        let mut reads = Vec::new();
                        for (index, stream) in info.streams.iter().enumerate() {
                            if stream.buffer.is_none() {
                                continue;
                            }
                            let stride =
                                u64::from(layout.stream_strides.get(index).copied().unwrap_or(0));
                            let token_end = layout
                                .tokens
                                .iter()
                                .filter(|token| token.stream as usize == index)
                                .map(|token| {
                                    u64::from(token.offset)
                                        .saturating_add(nv_token_bytes(token.kind, token))
                                })
                                .max()
                                .unwrap_or(0);
                            let sequences = u64::from(info.sequences_count);
                            let size = sequences
                                .saturating_sub(1)
                                .saturating_mul(stride)
                                .saturating_add(token_end);
                            if size == 0 {
                                continue;
                            }
                            reads.push(
                                ResourceEdge::read_span(
                                    stream.buffer,
                                    buffer_span(
                                        self.capture,
                                        stream.buffer,
                                        stream.offset,
                                        Some(size),
                                    )?,
                                )
                                .detailed(crate::frame::access::INDIRECT_READ),
                            );
                        }
                        for (buffer, width) in [
                            (info.count_buffer, 4u64),
                            (
                                info.index_buffer,
                                u64::from(info.sequences_count).saturating_mul(4),
                            ),
                        ] {
                            let Some(buffer) = buffer.filter(|buffer| !buffer.buffer.is_none())
                            else {
                                continue;
                            };
                            if width == 0 {
                                continue;
                            }
                            reads.push(
                                ResourceEdge::read_span(
                                    buffer.buffer,
                                    buffer_span(
                                        self.capture,
                                        buffer.buffer,
                                        buffer.offset,
                                        Some(width),
                                    )?,
                                )
                                .detailed(crate::frame::access::INDIRECT_READ),
                            );
                        }
                        (action, label, reads)
                    }
                };
                let invocation = match info {
                    godray_model::vulkan::GeneratedCommandsInfo::Ext(info) => {
                        std::sync::Arc::new(crate::frame::dgc::GeneratedInvocation::Ext {
                            layout: layout_id,
                            execution_set: info.execution_set,
                            indirect: info.indirect,
                            indirect_size: info.indirect_size,
                            max_sequence_count: info.max_sequence_count,
                            sequence_count: info.sequence_count,
                            max_draw_count: info.max_draw_count,
                        })
                    }
                    godray_model::vulkan::GeneratedCommandsInfo::Nv(info) => {
                        std::sync::Arc::new(crate::frame::dgc::GeneratedInvocation::Nv {
                            layout: layout_id,
                            streams: info.streams.clone(),
                            sequences_count: info.sequences_count,
                            count_buffer: info.count_buffer,
                            index_buffer: info.index_buffer,
                        })
                    }
                };
                if action.is_dispatch() {
                    let mut edges = self.dispatch_edges(COMPUTE_BIND_POINT)?;
                    edges.extend(reads);
                    let index = self.push_leaf_at(EventKind::Dispatch, label, COMPUTE_BIND_POINT);
                    self.events[index].edges = merge_edges(edges);
                } else if action.is_ray_tracing() {
                    let mut edges = self.dispatch_edges(RAY_TRACING_BIND_POINT)?;
                    edges.extend(reads);
                    let index =
                        self.push_leaf_at(EventKind::Dispatch, label, RAY_TRACING_BIND_POINT);
                    self.events[index].edges = merge_edges(edges);
                } else {
                    let sequences = match info {
                        godray_model::vulkan::GeneratedCommandsInfo::Ext(info) => {
                            info.max_sequence_count
                        }
                        godray_model::vulkan::GeneratedCommandsInfo::Nv(info) => {
                            info.sequences_count
                        }
                    };
                    self.push_draw_with(
                        label,
                        action.indexed(),
                        reads,
                        DrawCall::Generated {
                            sequences,
                            action,
                            invocation,
                        },
                    )?;
                }
            }
            Command::BeginVideoCoding { info } => {
                let label = format!(
                    "BeginVideoCoding({}, {} reference slots, flags {:#x})",
                    self.capture.object_label(info.session),
                    info.reference_slots.len(),
                    info.flags
                );
                self.push_leaf(EventKind::Video, label);
            }
            Command::ControlVideoCoding { info } => {
                let label = format!("ControlVideoCoding(flags {:#x})", info.flags);
                self.push_leaf(EventKind::Video, label);
            }
            Command::DecodeVideo { info } => {
                let mut edges = Vec::new();
                if !info.src_buffer.is_none() {
                    let span = buffer_span(
                        self.capture,
                        info.src_buffer,
                        info.src_buffer_offset,
                        Some(info.src_buffer_range),
                    )?;
                    edges.push(
                        ResourceEdge::read_span(info.src_buffer, span)
                            .detailed(crate::frame::access::VIDEO_DECODE_READ_DETAIL),
                    );
                }
                let mut picture_write = |resource_view: ObjectId| {
                    if let Some(image) = self.capture.image_of_view(resource_view) {
                        edges.push(
                            ResourceEdge::write_span(image, view_span(self.capture, resource_view))
                                .detailed(crate::frame::access::VIDEO_DECODE_WRITE_DETAIL),
                        );
                    }
                };
                picture_write(info.dst_picture.image_view);
                if let Some(slot) = &info.setup_reference_slot
                    && let Some(picture) = &slot.picture
                {
                    picture_write(picture.image_view);
                }
                for slot in &info.reference_slots {
                    if let Some(picture) = &slot.picture
                        && let Some(image) = self.capture.image_of_view(picture.image_view)
                    {
                        edges.push(
                            ResourceEdge::read_span(
                                image,
                                view_span(self.capture, picture.image_view),
                            )
                            .detailed(crate::frame::access::VIDEO_DECODE_READ_DETAIL),
                        );
                    }
                }
                let label = format!(
                    "DecodeVideo({}, {:#x}, {} bytes, {} reference slots, view #{})",
                    self.capture.object_label(info.src_buffer),
                    info.flags,
                    info.src_buffer_range,
                    info.reference_slots.len(),
                    info.dst_picture.image_view
                );
                self.push_leaf_with(EventKind::Video, label, merge_edges(edges));
            }
            Command::EncodeVideo { info } => {
                let mut edges = Vec::new();
                if !info.dst_buffer.is_none() && info.dst_buffer_range > 0 {
                    let span = buffer_span(
                        self.capture,
                        info.dst_buffer,
                        info.dst_buffer_offset,
                        Some(info.dst_buffer_range),
                    )?;
                    edges.push(
                        ResourceEdge::write_span(info.dst_buffer, span)
                            .detailed(crate::frame::access::VIDEO_ENCODE_WRITE_DETAIL),
                    );
                }
                if let Some(image) = self.capture.image_of_view(info.src_picture.image_view) {
                    edges.push(
                        ResourceEdge::read_span(
                            image,
                            view_span(self.capture, info.src_picture.image_view),
                        )
                        .detailed(crate::frame::access::VIDEO_ENCODE_READ_DETAIL),
                    );
                }
                if let Some(slot) = &info.setup_reference_slot
                    && let Some(picture) = &slot.picture
                    && let Some(image) = self.capture.image_of_view(picture.image_view)
                {
                    edges.push(
                        ResourceEdge::write_span(
                            image,
                            view_span(self.capture, picture.image_view),
                        )
                        .detailed(crate::frame::access::VIDEO_ENCODE_WRITE_DETAIL),
                    );
                }
                let mut reference_read = |view: ObjectId| {
                    if let Some(image) = self.capture.image_of_view(view) {
                        edges.push(
                            ResourceEdge::read_span(image, view_span(self.capture, view))
                                .detailed(crate::frame::access::VIDEO_ENCODE_READ_DETAIL),
                        );
                    }
                };
                for slot in &info.reference_slots {
                    if let Some(picture) = &slot.picture {
                        reference_read(picture.image_view);
                    }
                }
                if let Some(map) = &info.quantization_map {
                    reference_read(map.view);
                }
                if let Some(downsampled) = &info.downsampled {
                    for picture in &downsampled.pictures {
                        reference_read(picture.image_view);
                    }
                }
                let label = format!(
                    "EncodeVideo({}, {:#x}, {} bytes, {} reference slots, view #{})",
                    self.capture.object_label(info.dst_buffer),
                    info.flags,
                    info.dst_buffer_range,
                    info.reference_slots.len(),
                    info.src_picture.image_view
                );
                self.push_leaf_with(EventKind::Video, label, merge_edges(edges));
            }
            Command::EndVideoCoding { flags } => {
                let label = format!("EndVideoCoding(flags {flags:#x})");
                self.push_leaf(EventKind::Video, label);
            }
            Command::BeginGpaSession { session } => {
                let label = format!("BeginGpaSession({})", self.capture.object_label(*session));
                self.push_leaf(EventKind::Query, label);
            }
            Command::EndGpaSession { session } => {
                let label = format!("EndGpaSession({})", self.capture.object_label(*session));
                self.push_leaf(EventKind::Query, label);
            }
            Command::BeginGpaSample {
                session,
                info,
                sample_id,
            } => {
                let label = format!(
                    "BeginGpaSample({}, sample {sample_id}, {}, {} counters)",
                    self.capture.object_label(*session),
                    godray_model::vulkan::gpa::sample_type_name(info.sample_type),
                    info.perf_counters.len()
                );
                self.push_leaf(EventKind::Query, label);
            }
            Command::EndGpaSample { session, sample_id } => {
                let label = format!(
                    "EndGpaSample({}, sample {sample_id})",
                    self.capture.object_label(*session)
                );
                self.push_leaf(EventKind::Query, label);
            }
            Command::CopyGpaSessionResults { session } => {
                let label = format!(
                    "CopyGpaSessionResults({})",
                    self.capture.object_label(*session)
                );
                self.push_leaf(EventKind::Query, label);
            }
        }
        Ok(())
    }

    fn annotate_query(&mut self, index: usize, pool: ObjectId, query: u32, phase: QueryPhase) {
        match self.capture.query_kind(pool) {
            Some(kind) => {
                self.events[index].query = Some(QueryAnnotation {
                    pool,
                    query,
                    kind,
                    phase,
                });
            }
            None => self.warning(format!(
                "query pool {pool} is recorded but the capture does not hold it, so query {query} is not decoded"
            )),
        }
    }

    fn push_attachment(&mut self, attachment: EventAttachment) {
        if let Some(existing) = self
            .attachments
            .iter_mut()
            .find(|existing| existing.view == attachment.view)
        {
            existing.usage |= attachment.usage;
            existing.color_index = existing.color_index.or(attachment.color_index);
            return;
        }
        self.attachments.push(attachment);
    }

    fn attachment_format(&self, view: ObjectId) -> Option<godray_image::PixelFormat> {
        let image = self.capture.image_of_view(view)?;
        match self.capture.objects.get(image).map(|entry| &entry.object) {
            Some(Object::Image(image)) => {
                godray_image::PixelFormat::from_vulkan_raw(image.effective_format())
            }
            _ => None,
        }
    }

    fn cleared_attachment(
        &self,
        clear: &godray_model::vulkan::ClearAttachment,
    ) -> Option<EventAttachment> {
        const DEPTH: u32 = 0x2;
        const STENCIL: u32 = 0x4;
        let depth_stencil = clear.aspect & (DEPTH | STENCIL) != 0;
        let target = if depth_stencil {
            self.attachments.iter().find(|attachment| {
                attachment.usage.contains(AttachmentUsage::DEPTH_STENCIL)
                    && attachment.format.is_some_and(|format| {
                        let aspect = if clear.aspect & STENCIL != 0 {
                            ImageAspect::Stencil
                        } else {
                            ImageAspect::Depth
                        };
                        format.aspect_bytes(aspect).is_some()
                    })
            })
        } else {
            self.attachments
                .iter()
                .find(|attachment| attachment.color_index == Some(clear.color_attachment))
        }?;
        (!target.image.is_none()).then_some(*target)
    }

    fn invocation_mask_edge(&self) -> Option<ResourceEdge> {
        let binding = self.state.invocation_mask?;
        let image = self.capture.image_of_view(binding.view)?;
        Some(
            ResourceEdge::read_span(image, view_span(self.capture, binding.view))
                .detailed(crate::frame::access::INVOCATION_MASK_READ_DETAIL),
        )
    }

    fn push_draw(
        &mut self,
        label: String,
        indexed: bool,
        draw: DrawCall,
    ) -> Result<(), crate::frame::Error> {
        self.push_draw_with(label, indexed, Vec::new(), draw)
    }

    fn push_draw_with(
        &mut self,
        label: String,
        indexed: bool,
        extra: Vec<ResourceEdge>,
        draw: DrawCall,
    ) -> Result<(), crate::frame::Error> {
        let mut edges = self.draw_edges(indexed)?;
        edges.extend(self.transform_feedback_edges()?);
        if let Some(binding) = self.state.shading_rate_image
            && let Some(image) = self.capture.image_of_view(binding.view)
        {
            edges.push(
                ResourceEdge::read_span(image, view_span(self.capture, binding.view))
                    .detailed(crate::frame::access::SHADING_RATE_READ_DETAIL),
            );
        }
        edges.extend(extra);
        let index = self.push_leaf_with(EventKind::Draw, label, merge_edges(edges));
        self.events[index].draw = Some(draw);
        Ok(())
    }

    fn transform_feedback_edges(&self) -> Result<Vec<ResourceEdge>, crate::frame::Error> {
        if !self.state.transform_feedback_active {
            return Ok(Vec::new());
        }
        let mut edges = Vec::new();
        for binding in &self.state.transform_feedback {
            if binding.buffer.is_none() {
                continue;
            }
            edges.push(
                ResourceEdge::write_span(
                    binding.buffer,
                    buffer_span(self.capture, binding.buffer, binding.offset, binding.size)?,
                )
                .detailed(crate::frame::access::TRANSFORM_FEEDBACK_WRITE_DETAIL),
            );
        }
        Ok(edges)
    }

    fn transform_feedback_counter_edges(
        &self,
        counters: &[godray_model::vulkan::TransformFeedbackCounter],
        write: bool,
    ) -> Result<Vec<ResourceEdge>, crate::frame::Error> {
        let mut edges = Vec::new();
        for counter in counters {
            if counter.buffer.is_none() {
                continue;
            }
            let span = buffer_span(self.capture, counter.buffer, counter.offset, Some(4))?;
            edges.push(match write {
                true => ResourceEdge::write_span(counter.buffer, span)
                    .detailed(crate::frame::access::TRANSFORM_FEEDBACK_COUNTER_WRITE_DETAIL),
                false => ResourceEdge::read_span(counter.buffer, span)
                    .detailed(crate::frame::access::TRANSFORM_FEEDBACK_COUNTER_READ_DETAIL),
            });
        }
        Ok(edges)
    }

    fn push_dispatch(&mut self, label: String) -> Result<(), crate::frame::Error> {
        self.push_dispatch_at(COMPUTE_BIND_POINT, label)
    }

    fn push_dispatch_at(
        &mut self,
        bind_point: u32,
        label: String,
    ) -> Result<(), crate::frame::Error> {
        let edges = self.dispatch_edges(bind_point)?;
        self.push_leaf_with_at(EventKind::Dispatch, label, edges, bind_point);
        Ok(())
    }

    fn dispatch_edges(&self, bind_point: u32) -> Result<Vec<ResourceEdge>, crate::frame::Error> {
        self.dispatch_edges_with_sbt(bind_point, None)
    }

    fn dispatch_edges_with_sbt(
        &self,
        bind_point: u32,
        sbt_regions: Option<&[godray_model::vulkan::SbtRegion]>,
    ) -> Result<Vec<ResourceEdge>, crate::frame::Error> {
        let mut edges = Vec::new();
        let reflected = self
            .heap
            .reflected_bindings(self.capture, &self.state, bind_point);
        for slot in self.state.slots_at(bind_point) {
            self.slot_edges(slot, bind_point, &reflected, &mut edges)?;
        }
        self.bda_edges(bind_point, &mut edges);
        self.heap.add_edges(
            self.capture,
            &self.state,
            bind_point,
            self.capture_frame,
            self.submission,
            sbt_regions,
            &mut edges,
        )?;
        Ok(edges)
    }

    fn slot_edges(
        &self,
        slot: &DescriptorSlotState,
        bind_point: u32,
        reflected: &crate::frame::heap::ReflectedBindings,
        edges: &mut Vec<ResourceEdge>,
    ) -> Result<(), crate::frame::Error> {
        let sequence = self.capture.descriptor_sequence(self.submission);
        let entries = slot.entries(self.capture, sequence);
        for binding in &entries {
            let resolved = match reflected.bindings.get(&(slot.slot, binding.binding)) {
                Some(entry) => match entry.resolved(binding.array_index) {
                    Some(resolved) => Some(resolved),
                    None => continue,
                },
                None => {
                    if reflected.complete && is_reflected_descriptor(binding.descriptor_type) {
                        continue;
                    }
                    None
                }
            };
            let dynamic = self.state.dynamic_offset(slot, self.capture, binding)?;
            self.binding_edge(binding, dynamic, bind_point, resolved, edges)?;
        }
        Ok(())
    }

    fn attachment_access(&self, attachment: &EventAttachment) -> (bool, bool) {
        let discard = self
            .dynamic_flag(DynamicKind::RasterizerDiscardEnable)
            .or_else(|| {
                self.graphics_pipeline()
                    .map(|pipeline| pipeline.rasterizer_discard)
            })
            .unwrap_or(false);
        if discard {
            return (false, false);
        }
        let input = attachment.usage.contains(AttachmentUsage::INPUT);
        let rate = attachment.usage.contains(AttachmentUsage::SHADING_RATE)
            || attachment.usage.contains(AttachmentUsage::DENSITY_MAP);
        let mut reads = input || rate;
        let mut writes = false;
        if attachment.usage.contains(AttachmentUsage::COLOR) {
            let pipeline = self.graphics_pipeline();
            let index = attachment.color_index;
            let blend = pipeline
                .zip(index)
                .and_then(|(pipeline, index)| pipeline.color_attachments.get(index as usize));
            let mut color_writes = blend.is_none_or(|blend| blend.write_mask != 0);
            let logic_op = self
                .dynamic_flag(DynamicKind::LogicOpEnable)
                .or_else(|| pipeline.map(|pipeline| pipeline.logic_op_enable))
                .unwrap_or(false);
            let mut color_reads = logic_op || blend.is_some_and(|blend| blend.blend_enable);
            if let (Some(index), Some(DynamicState::ColorWriteMask { first, masks })) =
                (index, self.dynamic_value(DynamicKind::ColorWriteMask))
                && let Some(value) = index
                    .checked_sub(*first)
                    .and_then(|offset| masks.get(offset as usize))
            {
                color_writes = *value != 0;
            }
            let color_write_enable =
                match (index, self.dynamic_value(DynamicKind::ColorWriteEnable)) {
                    (Some(index), Some(DynamicState::ColorWriteEnable { enables })) => {
                        enables.get(index as usize).map(|enable| *enable != 0)
                    }
                    _ => pipeline.zip(index).and_then(|(pipeline, index)| {
                        pipeline
                            .color_write_enable
                            .as_ref()
                            .and_then(|enables| enables.get(index as usize))
                            .copied()
                    }),
                };
            if let Some(enable) = color_write_enable {
                color_writes &= enable;
            }
            if let (Some(index), Some(DynamicState::ColorBlendEnable { first, masks })) =
                (index, self.dynamic_value(DynamicKind::ColorBlendEnable))
                && let Some(value) = index
                    .checked_sub(*first)
                    .and_then(|offset| masks.get(offset as usize))
            {
                color_reads = logic_op || *value != 0;
            }
            reads |= color_reads;
            writes |= color_writes;
        }
        if attachment.usage.contains(AttachmentUsage::DEPTH_STENCIL) {
            let pipeline = self.graphics_pipeline();
            if self.state.pipeline.is_some() && pipeline.is_none() {
                reads = true;
                writes = true;
            } else {
                let depth_test = self
                    .dynamic_flag(DynamicKind::DepthTestEnable)
                    .or_else(|| pipeline.map(|pipeline| pipeline.depth_test))
                    .unwrap_or(false);
                let depth_write = self
                    .dynamic_flag(DynamicKind::DepthWriteEnable)
                    .or_else(|| pipeline.map(|pipeline| pipeline.depth_write))
                    .unwrap_or(false);
                let stencil_test = self
                    .dynamic_flag(DynamicKind::StencilTestEnable)
                    .or_else(|| pipeline.map(|pipeline| pipeline.stencil_test))
                    .unwrap_or(false);
                let stencil_write_capable = self.stencil_write_capable(pipeline);
                let has_depth = attachment
                    .format
                    .is_none_or(|format| format.aspect_bytes(ImageAspect::Depth).is_some());
                let has_stencil = attachment
                    .format
                    .is_none_or(|format| format.aspect_bytes(ImageAspect::Stencil).is_some());
                let depth_writes =
                    has_depth && depth_test && depth_write && !depth_read_only(attachment.layout);
                let stencil_writes = has_stencil
                    && stencil_test
                    && stencil_write_capable
                    && !stencil_read_only(attachment.layout);
                reads |= (has_depth && depth_test) || (has_stencil && stencil_test);
                writes |= depth_writes || stencil_writes;
            }
        }
        (reads, writes)
    }

    fn stencil_write_capable(
        &self,
        pipeline: Option<&godray_model::vulkan::GraphicsPipeline>,
    ) -> bool {
        const STENCIL_FACE_FRONT: u32 = 1;
        const STENCIL_FACE_BACK: u32 = 2;
        const STENCIL_KEEP: u32 = 0;
        let ops_write = |write_mask: u32, fail: u32, pass: u32, depth_fail: u32| {
            write_mask != 0
                && (fail != STENCIL_KEEP || pass != STENCIL_KEEP || depth_fail != STENCIL_KEEP)
        };
        let mut front_mask: Option<u32> = None;
        let mut back_mask: Option<u32> = None;
        let mut front_ops: Option<(u32, u32, u32)> = None;
        let mut back_ops: Option<(u32, u32, u32)> = None;
        for state in &self.state.dynamic {
            match state {
                DynamicState::StencilWriteMask { faces, mask } => {
                    if faces & STENCIL_FACE_FRONT != 0 {
                        front_mask = Some(*mask);
                    }
                    if faces & STENCIL_FACE_BACK != 0 {
                        back_mask = Some(*mask);
                    }
                }
                DynamicState::StencilOp {
                    faces,
                    fail_op,
                    pass_op,
                    depth_fail_op,
                    ..
                } => {
                    if faces & STENCIL_FACE_FRONT != 0 {
                        front_ops = Some((*fail_op, *pass_op, *depth_fail_op));
                    }
                    if faces & STENCIL_FACE_BACK != 0 {
                        back_ops = Some((*fail_op, *pass_op, *depth_fail_op));
                    }
                }
                _ => {}
            }
        }
        let face_capable = |front: bool| -> bool {
            let dynamic_mask = if front { front_mask } else { back_mask };
            let dynamic_ops = if front { front_ops } else { back_ops };
            let recorded = pipeline.map(|pipeline| {
                if front {
                    pipeline.stencil_front
                } else {
                    pipeline.stencil_back
                }
            });
            let write_mask = match (dynamic_mask, recorded) {
                (Some(mask), _) => mask,
                (None, Some(state)) => state.write_mask,
                (None, None) => return true,
            };
            let (fail, pass, depth_fail) = match (dynamic_ops, recorded) {
                (Some(ops), _) => ops,
                (None, Some(state)) => (state.fail_op, state.pass_op, state.depth_fail_op),
                (None, None) => return true,
            };
            ops_write(write_mask, fail, pass, depth_fail)
        };
        face_capable(true) || face_capable(false)
    }

    fn dynamic_value(&self, kind: DynamicKind) -> Option<&DynamicState> {
        if let Some(vulkan) = kind.vulkan() {
            let pipeline = self.graphics_pipeline()?;
            if !pipeline.dynamic_states.contains(&vulkan) {
                return None;
            }
        }
        self.state.dynamic(kind)
    }

    fn dynamic_flag(&self, kind: DynamicKind) -> Option<bool> {
        match self.dynamic_value(kind)? {
            DynamicState::DepthTestEnable(value)
            | DynamicState::DepthWriteEnable(value)
            | DynamicState::StencilTestEnable(value)
            | DynamicState::RasterizerDiscardEnable(value)
            | DynamicState::LogicOpEnable(value) => Some(*value),
            _ => None,
        }
    }

    fn graphics_pipeline(&self) -> Option<&godray_model::vulkan::GraphicsPipeline> {
        let pipeline = self.state.pipeline?;
        match self
            .capture
            .objects
            .get(pipeline)
            .map(|entry| &entry.object)
        {
            Some(godray_model::vulkan::Object::GraphicsPipeline(pipeline)) => Some(pipeline),
            _ => None,
        }
    }

    fn pipeline_libraries(
        &self,
        pipeline: ObjectId,
    ) -> Vec<&'a godray_model::vulkan::GraphicsPipeline> {
        let mut libraries = Vec::new();
        let mut pending = vec![pipeline];
        let mut visited = BTreeSet::new();
        while let Some(id) = pending.pop() {
            if !visited.insert(id) {
                continue;
            }
            let Some(godray_model::vulkan::Object::GraphicsPipeline(pipeline)) =
                self.capture.objects.get(id).map(|entry| &entry.object)
            else {
                continue;
            };
            libraries.push(pipeline.as_ref());
            pending.extend(pipeline.libraries.iter().copied());
        }
        libraries
    }

    fn declares_dynamic(&self, pipeline: ObjectId, states: &[u32]) -> bool {
        self.pipeline_libraries(pipeline).iter().any(|pipeline| {
            pipeline
                .dynamic_states
                .iter()
                .any(|state| states.contains(state))
        })
    }

    fn static_viewports(&self, pipeline: ObjectId) -> Option<Vec<Viewport>> {
        self.pipeline_libraries(pipeline)
            .into_iter()
            .find(|recorded| {
                recorded.has_state(pipeline_state::VIEWPORT) && !recorded.viewports.is_empty()
            })
            .map(|recorded| recorded.viewports.clone())
    }

    fn static_scissors(&self, pipeline: ObjectId) -> Option<Vec<Rect>> {
        self.pipeline_libraries(pipeline)
            .into_iter()
            .find(|recorded| {
                recorded.has_state(pipeline_state::VIEWPORT) && !recorded.scissors.is_empty()
            })
            .map(|recorded| recorded.scissors.clone())
    }

    fn seed_viewport_state(&mut self, pipeline: ObjectId) {
        if self.capture.objects.get(pipeline).is_none() {
            self.warning(format!(
                "pipeline {} is bound but the capture does not hold it, so its viewport and scissor state stays unknown",
                pipeline
            ));
        }
        let viewport_dynamic = self.declares_dynamic(
            pipeline,
            &[
                godray_model::vulkan::dynamic_state::VIEWPORT,
                godray_model::vulkan::dynamic_state::VIEWPORT_WITH_COUNT,
            ],
        );
        let scissor_dynamic = self.declares_dynamic(
            pipeline,
            &[
                godray_model::vulkan::dynamic_state::SCISSOR,
                godray_model::vulkan::dynamic_state::SCISSOR_WITH_COUNT,
            ],
        );
        let viewports = (!viewport_dynamic)
            .then(|| self.static_viewports(pipeline))
            .flatten();
        let scissors = (!scissor_dynamic)
            .then(|| self.static_scissors(pipeline))
            .flatten();
        if let Some(viewports) = viewports {
            self.state.viewports = viewports;
            self.state.viewport_source = StateSource::Static;
        }
        if let Some(scissors) = scissors {
            self.state.scissors = scissors;
            self.state.scissor_source = StateSource::Static;
        }
    }

    fn subpass_view_mask(&self, render_pass: ObjectId, subpass: u32) -> u32 {
        match self
            .capture
            .objects
            .get(render_pass)
            .map(|entry| &entry.object)
        {
            Some(Object::RenderPass(pass)) => pass
                .subpasses
                .get(subpass as usize)
                .map_or(0, |subpass| subpass.view_mask),
            _ => 0,
        }
    }

    fn framebuffer_layers(&self, framebuffer: ObjectId) -> u32 {
        match self
            .capture
            .objects
            .get(framebuffer)
            .map(|entry| &entry.object)
        {
            Some(Object::Framebuffer(framebuffer)) => framebuffer.layers,
            _ => 0,
        }
    }

    fn attachment_span(&self, attachment: &EventAttachment) -> ResourceSpan {
        image_span(self.capture, attachment.image, attachment.subresource)
    }

    fn attachment_span_in_area(
        &self,
        attachment: &EventAttachment,
        clipped: Option<(u32, u32, u32, u32)>,
    ) -> ResourceSpan {
        if attachment.image.is_none() || attachment.subresource.is_none() {
            return self.attachment_span(attachment);
        }
        let Some((mip_levels, array_layers)) = self.capture.image_layout_levels(attachment.image)
        else {
            return self.attachment_span(attachment);
        };
        let range = attachment
            .subresource
            .expect("checked above")
            .normalized(mip_levels, array_layers);
        if range.level_count != 1 {
            return self.attachment_span(attachment);
        }
        let [x, y, width, height] = self.render_area;
        if width == 0 || height == 0 {
            return self.attachment_span(attachment);
        }
        let (x, y, width, height) = match clipped {
            Some(area) => area,
            None => (x, y, width, height),
        };
        ResourceSpan::image_region(range, [x, y, 0], [width, height, 1])
    }

    fn draw_attachment_area(&self, attachment: &EventAttachment) -> ResourceSpan {
        let narrow = attachment.usage.contains(AttachmentUsage::COLOR)
            || attachment.usage.contains(AttachmentUsage::DEPTH_STENCIL);
        if !narrow {
            return self.attachment_span(attachment);
        }
        let [x, y, width, height] = self.render_area;
        if width == 0 || height == 0 {
            return self.attachment_span_in_area(attachment, None);
        }
        if self.state.scissors.is_empty() {
            return self.attachment_span_in_area(attachment, None);
        }
        let left = i64::from(x);
        let top = i64::from(y);
        let right = left + i64::from(width);
        let bottom = top + i64::from(height);
        let mut bounds: Option<(i64, i64, i64, i64)> = None;
        for scissor in &self.state.scissors {
            if scissor.extent[0] == 0 || scissor.extent[1] == 0 {
                continue;
            }
            let left = left.max(i64::from(scissor.offset[0]));
            let top = top.max(i64::from(scissor.offset[1]));
            let right = right.min(i64::from(scissor.offset[0]) + i64::from(scissor.extent[0]));
            let bottom = bottom.min(i64::from(scissor.offset[1]) + i64::from(scissor.extent[1]));
            if left >= right || top >= bottom {
                continue;
            }
            bounds = Some(match bounds {
                None => (left, top, right, bottom),
                Some((l, t, r, b)) => (l.min(left), t.min(top), r.max(right), b.max(bottom)),
            });
        }
        let Some((left, top, right, bottom)) = bounds else {
            return self.attachment_span_in_area(attachment, Some((0, 0, 0, 0)));
        };
        self.attachment_span_in_area(
            attachment,
            Some((
                left as u32,
                top as u32,
                (right - left) as u32,
                (bottom - top) as u32,
            )),
        )
    }

    fn attachment_render_span(&self, attachment: &EventAttachment) -> ResourceSpan {
        self.attachment_span_in_area(attachment, None)
    }

    fn resolve_render_span(&self, attachment: &EventAttachment, resolve: ObjectId) -> ResourceSpan {
        let mut span_attachment = *attachment;
        span_attachment.image = resolve;
        span_attachment.subresource = attachment.resolve_subresource.or(attachment.subresource);
        self.attachment_span_in_area(&span_attachment, None)
    }

    fn attachment_access_edge(&self, attachment: &EventAttachment, edges: &mut Vec<ResourceEdge>) {
        if attachment.image.is_none() {
            return;
        }
        let (reads, writes) = self.attachment_access(attachment);
        let access = match (reads, writes) {
            (true, true) => ResourceAccess::ReadWrite,
            (true, false) => ResourceAccess::Read,
            (false, true) => ResourceAccess::Write,
            (false, false) => return,
        };
        let mut detail = crate::frame::access::AccessDetail::of(
            crate::frame::access::stage::NONE,
            crate::frame::access::bits::NONE,
            crate::frame::access::bits::NONE,
        );
        if attachment.usage.contains(AttachmentUsage::DEPTH_STENCIL) {
            detail = detail.combine(crate::frame::access::AccessDetail::of(
                crate::frame::access::stage::EARLY_FRAGMENT_TESTS
                    | crate::frame::access::stage::LATE_FRAGMENT_TESTS,
                match reads {
                    true => crate::frame::access::bits::DEPTH_STENCIL_ATTACHMENT_READ,
                    false => crate::frame::access::bits::NONE,
                },
                match writes {
                    true => crate::frame::access::bits::DEPTH_STENCIL_ATTACHMENT_WRITE,
                    false => crate::frame::access::bits::NONE,
                },
            ));
        }
        if attachment.usage.contains(AttachmentUsage::COLOR) {
            detail = detail.combine(crate::frame::access::AccessDetail::of(
                crate::frame::access::stage::COLOR_ATTACHMENT_OUTPUT,
                match reads {
                    true => crate::frame::access::bits::COLOR_ATTACHMENT_READ,
                    false => crate::frame::access::bits::NONE,
                },
                match writes {
                    true => crate::frame::access::bits::COLOR_ATTACHMENT_WRITE,
                    false => crate::frame::access::bits::NONE,
                },
            ));
        }
        if attachment.usage.contains(AttachmentUsage::INPUT) && reads {
            detail = detail.combine(crate::frame::access::INPUT_ATTACHMENT_READ_DETAIL);
        }
        if (attachment.usage.contains(AttachmentUsage::SHADING_RATE)
            || attachment.usage.contains(AttachmentUsage::DENSITY_MAP))
            && reads
        {
            detail = detail.combine(crate::frame::access::SHADING_RATE_READ_DETAIL);
        }
        edges.push(
            ResourceEdge::accessed_span(
                attachment.image,
                access,
                self.draw_attachment_area(attachment),
            )
            .detailed(detail),
        );
    }

    fn record_pass_transitions(&mut self) -> Vec<SyncPoint> {
        let attachments = self.attachments.clone();
        let mut syncs = Vec::new();
        for attachment in &attachments {
            if attachment.image.is_none() {
                continue;
            }
            let previous = self
                .pass_layouts
                .get(&attachment.index)
                .map(|entry| entry.layout)
                .unwrap_or(attachment.initial_layout);
            if previous != attachment.layout {
                syncs.push(SyncPoint::transition(
                    attachment.image,
                    self.attachment_span(attachment),
                    previous,
                    attachment.layout,
                ));
            }
            self.pass_layouts.insert(
                attachment.index,
                PassLayout {
                    image: attachment.image,
                    span: self.attachment_span(attachment),
                    layout: attachment.layout,
                    final_layout: attachment.final_layout,
                },
            );
        }
        merge_syncs(syncs)
    }

    fn finish_pass_transitions(&mut self) -> Vec<SyncPoint> {
        let mut syncs = Vec::new();
        for (_, entry) in std::mem::take(&mut self.pass_layouts) {
            if entry.layout != entry.final_layout {
                syncs.push(SyncPoint::transition(
                    entry.image,
                    entry.span,
                    entry.layout,
                    entry.final_layout,
                ));
            }
        }
        merge_syncs(syncs)
    }

    fn load_edges_for_subpass(&self, subpass: u32) -> Vec<ResourceEdge> {
        let mut edges = Vec::new();
        for attachment in &self.attachments {
            if attachment.first_use != subpass
                || attachment.image.is_none()
                || attachment.usage.contains(AttachmentUsage::SHADING_RATE)
                || attachment.usage.contains(AttachmentUsage::DENSITY_MAP)
            {
                continue;
            }
            let depth = depth_format_attachment(attachment);
            let write_detail = match depth {
                true => crate::frame::access::DEPTH_STENCIL_WRITE_DETAIL,
                false => crate::frame::access::COLOR_ATTACHMENT_WRITE_DETAIL,
            };
            let read_detail = match depth {
                true => crate::frame::access::DEPTH_STENCIL_READ_DETAIL,
                false => crate::frame::access::COLOR_ATTACHMENT_READ_DETAIL,
            };
            let span = self.attachment_render_span(attachment);
            let mut loads = vec![attachment.load_op];
            if attachment_has_stencil(attachment) {
                loads.push(attachment.stencil_load_op);
            }
            if loads.contains(&ATTACHMENT_LOAD_CLEAR) {
                edges.push(ResourceEdge::write_span(attachment.image, span).detailed(write_detail));
            }
            if loads.contains(&ATTACHMENT_LOAD_LOAD) {
                edges.push(ResourceEdge::read_span(attachment.image, span).detailed(read_detail));
            }
        }
        merge_edges(edges)
    }

    fn store_edges_for_subpass(&self, subpass: u32) -> Vec<ResourceEdge> {
        let mut edges = Vec::new();
        for attachment in &self.attachments {
            if attachment.last_use != subpass
                || attachment.image.is_none()
                || attachment.usage.contains(AttachmentUsage::SHADING_RATE)
                || attachment.usage.contains(AttachmentUsage::DENSITY_MAP)
            {
                continue;
            }
            let depth = depth_format_attachment(attachment);
            let write_detail = match depth {
                true => crate::frame::access::DEPTH_STENCIL_WRITE_DETAIL,
                false => crate::frame::access::COLOR_ATTACHMENT_WRITE_DETAIL,
            };
            let span = self.attachment_render_span(attachment);
            let mut stores = vec![attachment.store_op];
            if attachment_has_stencil(attachment) {
                stores.push(attachment.stencil_store_op);
            }
            if stores.contains(&ATTACHMENT_STORE_STORE) {
                edges.push(ResourceEdge::write_span(attachment.image, span).detailed(write_detail));
            }
        }
        merge_edges(edges)
    }

    fn attachment_edges(&self) -> Vec<ResourceEdge> {
        let mut edges = self.load_edges_for_subpass(0);
        merge_edges_into(&mut edges, self.attachment_subpass_edges());
        for attachment in &self.attachments {
            if attachment.image.is_none() {
                continue;
            }
            if attachment.usage.contains(AttachmentUsage::SHADING_RATE)
                || attachment.usage.contains(AttachmentUsage::DENSITY_MAP)
            {
                edges.push(
                    ResourceEdge::read_span(attachment.image, self.attachment_span(attachment))
                        .detailed(crate::frame::access::SHADING_RATE_READ_DETAIL),
                );
            }
        }
        merge_edges(edges)
    }

    fn attachment_subpass_edges(&self) -> Vec<ResourceEdge> {
        let mut edges = Vec::new();
        for attachment in &self.attachments {
            if attachment.image.is_none() {
                continue;
            }
            let span = self.attachment_render_span(attachment);
            if attachment.usage.contains(AttachmentUsage::INPUT) {
                edges.push(
                    ResourceEdge::read_span(attachment.image, span)
                        .detailed(crate::frame::access::INPUT_ATTACHMENT_READ_DETAIL),
                );
            }
            if attachment.usage.contains(AttachmentUsage::DEPTH_STENCIL)
                && depth_read_only(attachment.layout)
            {
                edges.push(
                    ResourceEdge::read_span(attachment.image, span)
                        .detailed(crate::frame::access::DEPTH_STENCIL_READ_DETAIL),
                );
            }
        }
        merge_edges(edges)
    }

    fn subpass_close_edges(&self, subpass: u32) -> Vec<ResourceEdge> {
        let mut edges = self.store_edges_for_subpass(subpass);
        if !self.custom_resolve {
            for attachment in &self.attachments {
                if attachment.image.is_none() {
                    continue;
                }
                let Some(resolve) = attachment.resolve.filter(|resolve| !resolve.is_none()) else {
                    continue;
                };
                let depth = attachment.usage.contains(AttachmentUsage::DEPTH_STENCIL);
                let read_detail = match depth {
                    true => crate::frame::access::DEPTH_STENCIL_READ_DETAIL,
                    false => crate::frame::access::COLOR_ATTACHMENT_READ_DETAIL,
                };
                let write_detail = match depth {
                    true => crate::frame::access::DEPTH_STENCIL_WRITE_DETAIL,
                    false => crate::frame::access::COLOR_ATTACHMENT_WRITE_DETAIL,
                };
                edges.push(
                    ResourceEdge::read_span(
                        attachment.image,
                        self.attachment_render_span(attachment),
                    )
                    .detailed(read_detail),
                );
                edges.push(
                    ResourceEdge::write_span(
                        resolve,
                        self.resolve_render_span(attachment, resolve),
                    )
                    .detailed(write_detail),
                );
            }
        }
        merge_edges(edges)
    }

    fn extend_open_pass_close_edges(&mut self, extra: Vec<ResourceEdge>) {
        if extra.is_empty() {
            return;
        }
        let Some((index, _)) = self
            .stack
            .iter()
            .rev()
            .find(|(_, kind)| *kind == EventKind::Pass)
            .copied()
        else {
            return;
        };
        let mut edges = std::mem::take(&mut self.events[index].close_edges);
        merge_edges_into(&mut edges, extra);
        self.events[index].close_edges = edges;
    }

    fn extend_open_subpass_close_edges(&mut self, extra: Vec<ResourceEdge>) {
        if extra.is_empty() {
            return;
        }
        let Some((index, _)) = self
            .stack
            .iter()
            .rev()
            .find(|(_, kind)| *kind == EventKind::Subpass)
            .copied()
        else {
            return;
        };
        let mut edges = std::mem::take(&mut self.events[index].close_edges);
        merge_edges_into(&mut edges, extra);
        self.events[index].close_edges = edges;
    }

    fn extend_pass_attachments(&mut self) {
        let Some((index, _)) = self
            .stack
            .iter()
            .rev()
            .find(|(_, kind)| *kind == EventKind::Pass)
            .copied()
        else {
            return;
        };
        let attachments = self.attachments.clone();
        let depth_target = self.depth_target;
        let event = &mut self.events[index];
        for attachment in attachments {
            if attachment.image.is_none() {
                continue;
            }
            if attachment.usage.contains(AttachmentUsage::COLOR)
                && !event.targets.contains(&attachment.image)
            {
                event.targets.push(attachment.image);
            }
            if event
                .attachments
                .iter()
                .any(|existing| existing.index == attachment.index)
            {
                continue;
            }
            event.attachments.push(attachment);
        }
        if event.depth_target.is_none() {
            event.depth_target = depth_target;
        }
    }

    fn extend_pass_close_syncs(&mut self, extra: Vec<SyncPoint>) {
        let Some((index, _)) = self
            .stack
            .iter()
            .rev()
            .find(|(_, kind)| *kind == EventKind::Pass)
            .copied()
        else {
            return;
        };
        let mut syncs = std::mem::take(&mut self.events[index].close_syncs);
        merge_syncs_into(&mut syncs, extra);
        self.events[index].close_syncs = syncs;
    }

    fn draw_edges(&self, indexed: bool) -> Result<Vec<ResourceEdge>, crate::frame::Error> {
        let mut edges: Vec<ResourceEdge> = Vec::new();
        for attachment in &self.attachments {
            if self.custom_resolve
                && let Some(resolve) = attachment.resolve
                && !resolve.is_none()
                && (attachment.usage.contains(AttachmentUsage::COLOR)
                    || attachment.usage.contains(AttachmentUsage::DEPTH_STENCIL))
            {
                let (reads, writes) = self.attachment_access(attachment);
                let depth = attachment.usage.contains(AttachmentUsage::DEPTH_STENCIL);
                let read_detail = match depth {
                    true => crate::frame::access::DEPTH_STENCIL_READ_DETAIL,
                    false => crate::frame::access::COLOR_ATTACHMENT_READ_DETAIL,
                };
                let write_detail = match depth {
                    true => crate::frame::access::DEPTH_STENCIL_WRITE_DETAIL,
                    false => crate::frame::access::COLOR_ATTACHMENT_WRITE_DETAIL,
                };
                if reads {
                    edges.push(
                        ResourceEdge::read_span(
                            attachment.image,
                            self.attachment_render_span(attachment),
                        )
                        .detailed(read_detail),
                    );
                }
                if writes {
                    edges.push(
                        ResourceEdge::write_span(
                            resolve,
                            self.resolve_render_span(attachment, resolve),
                        )
                        .detailed(write_detail),
                    );
                }
                continue;
            }
            self.attachment_access_edge(attachment, &mut edges);
        }
        for vertex in &self.state.vertex_buffers {
            if !vertex.buffer.is_none() {
                edges.push(
                    ResourceEdge::read_span(
                        vertex.buffer,
                        buffer_span(self.capture, vertex.buffer, vertex.offset, vertex.size)?,
                    )
                    .detailed(crate::frame::access::VERTEX_INPUT_READ),
                );
            }
        }
        if indexed
            && let Some(index) = &self.state.index_buffer
            && !index.buffer.is_none()
        {
            edges.push(
                ResourceEdge::read_span(
                    index.buffer,
                    buffer_span(self.capture, index.buffer, index.offset, index.size)?,
                )
                .detailed(crate::frame::access::INDEX_INPUT_READ),
            );
        }
        let reflected =
            self.heap
                .reflected_bindings(self.capture, &self.state, GRAPHICS_BIND_POINT);
        for slot in &self.state.descriptor_sets {
            self.slot_edges(slot, GRAPHICS_BIND_POINT, &reflected, &mut edges)?;
        }
        self.bda_edges(GRAPHICS_BIND_POINT, &mut edges);
        self.heap.add_edges(
            self.capture,
            &self.state,
            GRAPHICS_BIND_POINT,
            self.capture_frame,
            self.submission,
            None,
            &mut edges,
        )?;
        Ok(edges)
    }

    fn bda_edges(&self, bind_point: u32, edges: &mut Vec<ResourceEdge>) {
        if self.bda.is_empty() {
            return;
        }
        let pipeline = self.state.pipeline_at(bind_point);
        let write = self.bda.writes(pipeline, &self.state.shader_objects);
        if write.stages == crate::frame::access::stage::NONE {
            return;
        }
        let detail = crate::frame::access::AccessDetail::of(
            write.stages,
            crate::frame::access::bits::NONE,
            crate::frame::access::bits::SHADER_STORAGE_WRITE,
        );
        let mut targets: Vec<ObjectId> = Vec::new();
        let mut fallback = write.push_offsets.is_none();
        if let Some(offsets) = &write.push_offsets {
            for &(stage, offset) in offsets {
                let Some(address) = self.push_constant_u64(stage, offset) else {
                    fallback = true;
                    break;
                };
                if address == 0 {
                    continue;
                }
                match captured_buffer_range(self.capture, address, 1) {
                    Some((buffer, _)) => targets.push(buffer),
                    None => {
                        fallback = true;
                        break;
                    }
                }
            }
        }
        if fallback {
            targets.extend_from_slice(&self.bda.buffers);
        }
        targets.sort_unstable();
        targets.dedup();
        for buffer in targets {
            edges.push(ResourceEdge::write(buffer).detailed(detail));
        }
    }

    fn push_constant_u64(&self, stage: u32, offset: u32) -> Option<u64> {
        let end = offset.checked_add(8)?;
        let mut bytes = [0u8; 8];
        let mut covered = 0u8;
        for range in self.state.push_constants.iter().rev() {
            if range.bank != 0 || range.stages & stage == 0 {
                continue;
            }
            let start = u64::from(range.offset);
            let stop = start + range.data.len() as u64;
            let first = start.max(u64::from(offset));
            let last = stop.min(u64::from(end));
            if last <= first {
                continue;
            }
            let destination = usize::try_from(first - u64::from(offset)).ok()?;
            let source = usize::try_from(first - start).ok()?;
            let len = usize::try_from(last - first).ok()?;
            for index in 0..len {
                let slot = destination + index;
                if covered & (1 << slot) == 0 {
                    bytes[slot] = range.data[source + index];
                    covered |= 1 << slot;
                }
            }
            if covered == u8::MAX {
                return Some(u64::from_le_bytes(bytes));
            }
        }
        None
    }

    fn pipeline_shader_stages(&self, bind_point: u32) -> u64 {
        let Some(pipeline) = self.state.pipeline_at(bind_point) else {
            return match bind_point {
                COMPUTE_BIND_POINT => crate::frame::access::stage::COMPUTE_SHADER,
                RAY_TRACING_BIND_POINT => crate::frame::access::stage::RAY_TRACING_SHADER,
                SUBPASS_SHADING_BIND_POINT => crate::frame::access::stage::SUBPASS_SHADING,
                _ => crate::frame::access::stage::GRAPHICS_CORE,
            };
        };
        match self
            .capture
            .objects
            .get(pipeline)
            .map(|entry| &entry.object)
        {
            Some(godray_model::vulkan::Object::GraphicsPipeline(pipeline)) => pipeline
                .stages
                .iter()
                .fold(crate::frame::access::stage::NONE, |bits, stage| {
                    bits | crate::frame::access::shader_stage_bits(stage.stage)
                }),
            Some(godray_model::vulkan::Object::ComputePipeline(pipeline)) => {
                crate::frame::access::shader_stage_bits(pipeline.stage.stage)
            }
            Some(godray_model::vulkan::Object::RayTracingPipeline(_)) => {
                crate::frame::access::stage::RAY_TRACING_SHADER
            }
            Some(godray_model::vulkan::Object::DataGraphPipeline(_)) => {
                crate::frame::access::stage::COMPUTE_SHADER
            }
            Some(godray_model::vulkan::Object::ExecutionGraphPipeline(graph)) => {
                let mut stages = graph
                    .stages
                    .iter()
                    .fold(crate::frame::access::stage::NONE, |bits, stage| {
                        bits | crate::frame::access::shader_stage_bits(stage.stage)
                    });
                let mut pending = graph.libraries.clone();
                let mut visited = std::collections::BTreeSet::new();
                while let Some(library) = pending.pop() {
                    if !visited.insert(library) {
                        continue;
                    }
                    match self.capture.objects.get(library).map(|entry| &entry.object) {
                        Some(godray_model::vulkan::Object::GraphicsPipeline(library)) => {
                            for stage in &library.stages {
                                stages |= crate::frame::access::shader_stage_bits(stage.stage);
                            }
                        }
                        Some(godray_model::vulkan::Object::ComputePipeline(library)) => {
                            stages |= crate::frame::access::shader_stage_bits(library.stage.stage);
                        }
                        Some(godray_model::vulkan::Object::ExecutionGraphPipeline(library)) => {
                            for stage in &library.stages {
                                stages |= crate::frame::access::shader_stage_bits(stage.stage);
                            }
                            pending.extend(library.libraries.iter().copied());
                        }
                        _ => {}
                    }
                }
                if stages == crate::frame::access::stage::NONE {
                    crate::frame::access::stage::COMPUTE_SHADER
                } else {
                    stages
                }
            }
            _ => match bind_point {
                COMPUTE_BIND_POINT => crate::frame::access::stage::COMPUTE_SHADER,
                RAY_TRACING_BIND_POINT => crate::frame::access::stage::RAY_TRACING_SHADER,
                _ => crate::frame::access::stage::GRAPHICS_CORE,
            },
        }
    }

    fn binding_edge(
        &self,
        binding: &DescriptorBindingContent,
        dynamic: Option<u32>,
        bind_point: u32,
        reflected: Option<crate::frame::heap::ReflectedUse>,
        edges: &mut Vec<ResourceEdge>,
    ) -> Result<(), crate::frame::Error> {
        let stages = match reflected {
            Some(reflected) => reflected.stages,
            None => self.pipeline_shader_stages(bind_point),
        };
        let (access, detail) = match reflected.map(|reflected| reflected.usage) {
            Some(crate::frame::heap::BindingUse::StorageWrite) => (
                ResourceAccess::ReadWrite,
                crate::frame::access::storage_readwrite_detail(stages),
            ),
            Some(crate::frame::heap::BindingUse::StorageAtomicWrite) => (
                ResourceAccess::Write,
                crate::frame::access::storage_atomic_write_detail(stages),
            ),
            Some(crate::frame::heap::BindingUse::StorageWriteOnly) => (
                ResourceAccess::Write,
                crate::frame::access::storage_write_detail(stages),
            ),
            Some(crate::frame::heap::BindingUse::StorageRead) => (
                ResourceAccess::Read,
                crate::frame::access::storage_read_detail(stages),
            ),
            Some(crate::frame::heap::BindingUse::Uniform) => (
                ResourceAccess::Read,
                crate::frame::access::uniform_read_detail(stages),
            ),
            Some(crate::frame::heap::BindingUse::InputAttachment) => (
                ResourceAccess::Read,
                crate::frame::access::INPUT_ATTACHMENT_READ_DETAIL,
            ),
            Some(
                crate::frame::heap::BindingUse::Sampled | crate::frame::heap::BindingUse::Sampler,
            ) => (
                ResourceAccess::Read,
                crate::frame::access::sampled_read_detail(stages),
            ),
            Some(crate::frame::heap::BindingUse::AccelerationStructure) => (
                ResourceAccess::Read,
                crate::frame::access::AccessDetail::of(
                    stages,
                    crate::frame::access::bits::ACCELERATION_STRUCTURE_READ,
                    crate::frame::access::bits::NONE,
                ),
            ),
            None => {
                let access = if binding.descriptor_type.writable() {
                    ResourceAccess::ReadWrite
                } else {
                    ResourceAccess::Read
                };
                let detail = match binding.descriptor_type {
                    godray_model::vulkan::DescriptorKind::UniformBuffer
                    | godray_model::vulkan::DescriptorKind::UniformBufferDynamic
                    | godray_model::vulkan::DescriptorKind::InlineUniformBlock => {
                        crate::frame::access::uniform_read_detail(stages)
                    }
                    godray_model::vulkan::DescriptorKind::Sampler
                    | godray_model::vulkan::DescriptorKind::CombinedImageSampler
                    | godray_model::vulkan::DescriptorKind::SampledImage
                    | godray_model::vulkan::DescriptorKind::UniformTexelBuffer => {
                        crate::frame::access::sampled_read_detail(stages)
                    }
                    godray_model::vulkan::DescriptorKind::InputAttachment => {
                        crate::frame::access::INPUT_ATTACHMENT_READ_DETAIL
                    }
                    godray_model::vulkan::DescriptorKind::AccelerationStructure
                    | godray_model::vulkan::DescriptorKind::AccelerationStructureNv
                    | godray_model::vulkan::DescriptorKind::PartitionedAccelerationStructure => {
                        crate::frame::access::AccessDetail::of(
                            stages,
                            crate::frame::access::bits::ACCELERATION_STRUCTURE_READ,
                            crate::frame::access::bits::NONE,
                        )
                    }
                    godray_model::vulkan::DescriptorKind::StorageImage
                    | godray_model::vulkan::DescriptorKind::StorageTexelBuffer
                    | godray_model::vulkan::DescriptorKind::StorageBuffer
                    | godray_model::vulkan::DescriptorKind::StorageBufferDynamic
                    | godray_model::vulkan::DescriptorKind::Tensor
                    | godray_model::vulkan::DescriptorKind::Mutable => {
                        crate::frame::access::storage_readwrite_detail(stages)
                    }
                };
                (access, detail)
            }
        };
        let (resource, span) = match &binding.content {
            DescriptorContent::Buffer {
                buffer,
                offset,
                size,
            } => {
                let offset = offset.checked_add(u64::from(dynamic.unwrap_or(0))).ok_or(
                    crate::frame::Error::OffsetOverflow {
                        offset: *offset,
                        addition: u64::from(dynamic.unwrap_or(0)),
                    },
                )?;
                (
                    *buffer,
                    descriptor_buffer_span(self.capture, *buffer, offset, *size),
                )
            }
            DescriptorContent::Image { view, .. } => (
                self.capture.image_of_view(*view).unwrap_or(ObjectId::NONE),
                view_span(self.capture, *view),
            ),
            DescriptorContent::TexelBuffer { view } => (
                self.capture.buffer_of_view(*view).unwrap_or(ObjectId::NONE),
                ResourceSpan::Whole,
            ),
            DescriptorContent::TexelBufferRange {
                buffer,
                offset,
                size,
                ..
            } => (
                *buffer,
                descriptor_buffer_span(self.capture, *buffer, *offset, *size),
            ),
            DescriptorContent::AccelerationStructure {
                acceleration_structure,
            } => (*acceleration_structure, ResourceSpan::Whole),
            DescriptorContent::DeviceAddress { buffer, offset } => {
                (*buffer, buffer_span(self.capture, *buffer, *offset, None)?)
            }
            DescriptorContent::Tensor { view } => (
                self.capture.tensor_of_view(*view).unwrap_or(ObjectId::NONE),
                ResourceSpan::Whole,
            ),
            DescriptorContent::InlineUniform { .. } | DescriptorContent::Unused => {
                (ObjectId::NONE, ResourceSpan::Whole)
            }
        };
        if !resource.is_none() {
            if let Some(mask) = reflected.and_then(|use_| use_.write_layers)
                && let ResourceSpan::Subresource(range) = span
                && range.layer_count > 0
            {
                let mut emitted = false;
                for layer in 0..64u32 {
                    if mask & (1u64 << layer) == 0 || layer >= range.layer_count {
                        continue;
                    }
                    let mut single = range;
                    single.base_array_layer += layer;
                    single.layer_count = 1;
                    edges.push(
                        ResourceEdge::accessed_span(
                            resource,
                            access,
                            ResourceSpan::subresource(single),
                        )
                        .detailed(detail),
                    );
                    emitted = true;
                }
                if emitted {
                    return Ok(());
                }
            }
            edges.push(ResourceEdge::accessed_span(resource, access, span).detailed(detail));
        }
        Ok(())
    }

    fn collect_pass_targets(&mut self) {
        let subpass = self.current_subpass as usize;
        let depth = self
            .current_render_pass
            .and_then(|render_pass| self.capture.render_pass(render_pass))
            .and_then(|pass| pass.subpasses.get(subpass))
            .and_then(|subpass| subpass.depth_stencil)
            .and_then(|reference| {
                self.attachments
                    .iter()
                    .find(|attachment| attachment.index == reference.attachment)
            })
            .copied();
        self.depth_target = depth
            .filter(|attachment| {
                !attachment.image.is_none()
                    && attachment
                        .format
                        .is_some_and(|format| format.aspect_bytes(ImageAspect::Depth).is_some())
            })
            .map(|attachment| attachment.image);
        self.collect_targets();
    }

    fn collect_targets(&mut self) {
        self.targets.clear();
        for attachment in &self.attachments {
            if attachment.image.is_none()
                || !attachment.usage.contains(AttachmentUsage::COLOR)
                || self.targets.contains(&attachment.image)
            {
                continue;
            }
            self.targets.push(attachment.image);
        }
    }

    fn clear_pass(&mut self) {
        self.targets.clear();
        self.depth_target = None;
        self.attachments.clear();
        self.pass_layouts.clear();
        self.current_render_pass = None;
        self.current_framebuffer = None;
        self.current_attachments.clear();
        self.current_subpass = 0;
        self.pass_clear_values.clear();
        self.render_area = [0, 0, 0, 0];
        self.view_mask = 0;
        self.layer_count = 0;
        self.custom_resolve = false;
    }

    fn render_pass_attachments(
        &mut self,
        framebuffer: ObjectId,
        render_pass: ObjectId,
        clear_values: &[godray_image::ClearValue],
        subpass_index: usize,
        attachments: &[ObjectId],
    ) -> Vec<EventAttachment> {
        let framebuffer_attachments = match self.capture.framebuffer(framebuffer) {
            Some(framebuffer) => framebuffer.attachments.clone(),
            None => {
                self.warning(format!(
                    "framebuffer {framebuffer} is referenced but the capture does not hold it, so the pass attachments stay unknown"
                ));
                Vec::new()
            }
        };
        let Some(pass) = self.capture.render_pass(render_pass) else {
            self.warning(format!(
                "render pass {render_pass} is referenced but the capture does not hold it, so the pass attachments stay unknown"
            ));
            return Vec::new();
        };
        self.current_render_pass = Some(render_pass);
        let subpass = pass
            .subpasses
            .get(subpass_index)
            .cloned()
            .unwrap_or_default();
        self.custom_resolve = subpass.flags & 0x8 != 0;
        let views: &[ObjectId] = if attachments.is_empty() {
            &framebuffer_attachments
        } else {
            attachments
        };
        let mut entries: Vec<(u32, AttachmentUsage, Option<u32>)> = Vec::new();
        for reference in &subpass.input {
            if reference.attachment != u32::MAX {
                entries.push((reference.attachment, AttachmentUsage::INPUT, None));
            }
        }
        for (ordinal, reference) in subpass.colors.iter().enumerate() {
            if reference.attachment != u32::MAX {
                entries.push((
                    reference.attachment,
                    AttachmentUsage::COLOR,
                    Some(ordinal as u32),
                ));
            }
        }
        if let Some(depth) = subpass.depth_stencil
            && depth.attachment != u32::MAX
        {
            entries.push((depth.attachment, AttachmentUsage::DEPTH_STENCIL, None));
        }
        if let Some(rate) = subpass.shading_rate
            && rate.reference.attachment != u32::MAX
        {
            entries.push((
                rate.reference.attachment,
                AttachmentUsage::SHADING_RATE,
                None,
            ));
        }
        let mut merged: Vec<(u32, AttachmentUsage, Option<u32>)> = Vec::new();
        for (index, usage, color_index) in entries {
            if (index as usize) >= views.len() {
                self.warning(format!(
                    "render pass {render_pass} references attachment {index}, which the framebuffer does not provide"
                ));
                continue;
            }
            match merged
                .iter_mut()
                .find(|(candidate, _, _)| *candidate == index)
            {
                Some(slot) => {
                    slot.1 |= usage;
                    slot.2 = slot.2.or(color_index);
                }
                None => merged.push((index, usage, color_index)),
            }
        }
        let mut pending: Vec<String> = Vec::new();
        let attachments: Vec<EventAttachment> = merged
            .into_iter()
            .map(|(index, usage, color_index)| {
                let view = views[index as usize];
                if self.capture.image_of_view(view).is_none() {
                    pending.push(format!(
                        "attachment {index} names view {view}, which carries no image in the capture, so its content and layout stay unknown"
                    ));
                }
                let description = pass.attachments.get(index as usize);
                let subpass_layout = subpass
                    .input
                    .iter()
                    .chain(subpass.colors.iter())
                    .chain(subpass.depth_stencil.iter())
                    .chain(subpass.resolves.iter())
                    .chain(subpass.shading_rate.iter().map(|rate| &rate.reference))
                    .find(|reference| reference.attachment == index)
                    .map(|reference| reference.layout);
                let depth_resolve = subpass
                    .depth_stencil
                    .filter(|depth| depth.attachment == index)
                    .and(subpass.depth_stencil_resolve);
                let resolve_view = resolve_attachment(&subpass, index).and_then(|reference| {
                    views.get(reference.attachment as usize).copied()
                });
                let resolve = resolve_view
                    .and_then(|view| self.capture.image_of_view(view));
                let (first_use, last_use, resolve_use) = pass_attachment_usage(pass, index);
                EventAttachment {
                    index,
                    color_index,
                    view,
                    image: self.capture.image_of_view(view).unwrap_or(ObjectId::NONE),
                    subresource: view_subresource(self.capture, view),
                    resolve,
                    resolve_subresource: resolve_view
                        .and_then(|view| view_subresource(self.capture, view)),
                    resolve_mode: depth_resolve.map(|resolve| resolve.depth_mode),
                    format: self.attachment_format(view),
                    usage,
                    layout: subpass_layout
                        .or_else(|| description.map(|value| value.initial_layout))
                        .unwrap_or(0),
                    initial_layout: description
                        .map(|value| value.initial_layout)
                        .unwrap_or_else(|| subpass_layout.unwrap_or(0)),
                    final_layout: description
                        .map(|value| value.final_layout)
                        .unwrap_or_else(|| subpass_layout.unwrap_or(0)),
                    load_op: description.map(|value| value.load_op).unwrap_or(0),
                    store_op: description.map(|value| value.store_op).unwrap_or(0),
                    stencil_load_op: description.map(|value| value.stencil_load_op).unwrap_or(0),
                    stencil_store_op: description.map(|value| value.stencil_store_op).unwrap_or(0),
                    clear: clear_values
                        .get(index as usize)
                        .copied()
                        .unwrap_or(godray_image::ClearValue::ZERO),
                    first_use,
                    last_use,
                    resolve_use,
                }
            })
            .collect();
        for message in pending {
            self.warning(message);
        }
        attachments
    }

    fn target_labels(&self) -> String {
        self.attachments
            .iter()
            .map(|attachment| self.capture.object_label(attachment.image))
            .collect::<Vec<_>>()
            .join(", ")
    }

    fn warning(&mut self, message: String) {
        if self.warning_seen.contains(&message) {
            return;
        }
        self.warning_seen.insert(message.clone());
        self.warnings.push(message);
    }
}

fn view_subresource(capture: &Capture, view: ObjectId) -> Option<SubresourceRange> {
    let image_view = capture.image_view(view)?;
    let (mip_levels, array_layers) = capture.image_layout_levels(image_view.image)?;
    let aspect = match capture
        .objects
        .get(image_view.image)
        .map(|entry| &entry.object)
    {
        Some(Object::Image(image)) => {
            let format = godray_image::PixelFormat::from_vulkan_raw(image.effective_format());
            match format {
                Some(format)
                    if image_view.aspects & 1 != 0
                        && format
                            .plane_layout(godray_image::ImageAspect::Plane0)
                            .is_some() =>
                {
                    (image_view.aspects & !1) | godray_model::vulkan::layout::aspect_mask(format)
                }
                _ => image_view.aspects,
            }
        }
        _ => image_view.aspects,
    };
    Some(
        SubresourceRange {
            aspect,
            base_mip_level: image_view.base_mip_level,
            level_count: image_view.level_count,
            base_array_layer: image_view.base_array_layer,
            layer_count: image_view.layer_count,
        }
        .normalized(mip_levels, array_layers),
    )
}

fn rendering_attachment(
    capture: &Capture,
    attachment: &Attachment,
    index: u32,
    usage: AttachmentUsage,
) -> EventAttachment {
    let image = capture
        .image_of_view(attachment.view)
        .unwrap_or(ObjectId::NONE);
    let format = match capture.objects.get(image).map(|entry| &entry.object) {
        Some(Object::Image(image)) => {
            godray_image::PixelFormat::from_vulkan_raw(image.effective_format())
        }
        _ => None,
    };
    let resolve = attachment
        .resolve_view
        .filter(|view| attachment.resolve_mode != 0 && !view.is_none())
        .and_then(|view| capture.image_of_view(view));
    EventAttachment {
        index,
        color_index: (usage == AttachmentUsage::COLOR).then_some(index),
        view: attachment.view,
        image,
        subresource: view_subresource(capture, attachment.view),
        resolve,
        resolve_subresource: attachment
            .resolve_view
            .filter(|view| attachment.resolve_mode != 0 && !view.is_none())
            .and_then(|view| view_subresource(capture, view)),
        resolve_mode: Some(attachment.resolve_mode),
        format,
        usage,
        layout: attachment.layout,
        initial_layout: attachment.layout,
        final_layout: attachment.layout,
        load_op: attachment.load_op,
        store_op: attachment.store_op,
        stencil_load_op: attachment.load_op,
        stencil_store_op: attachment.store_op,
        clear: attachment.clear,
        first_use: 0,
        last_use: 0,
        resolve_use: attachment
            .resolve_view
            .filter(|view| attachment.resolve_mode != 0 && !view.is_none())
            .map(|_| 0),
    }
}

fn rate_attachment(
    capture: &Capture,
    view: ObjectId,
    layout: u32,
    index: u32,
    usage: AttachmentUsage,
) -> EventAttachment {
    let image = capture.image_of_view(view).unwrap_or(ObjectId::NONE);
    let format = match capture.objects.get(image).map(|entry| &entry.object) {
        Some(Object::Image(image)) => {
            godray_image::PixelFormat::from_vulkan_raw(image.effective_format())
        }
        _ => None,
    };
    EventAttachment {
        index,
        color_index: None,
        view,
        image,
        subresource: view_subresource(capture, view),
        resolve: None,
        resolve_subresource: None,
        resolve_mode: None,
        format,
        usage,
        layout,
        initial_layout: layout,
        final_layout: layout,
        load_op: ATTACHMENT_LOAD_DONT_CARE,
        store_op: ATTACHMENT_STORE_DONT_CARE,
        stencil_load_op: ATTACHMENT_LOAD_DONT_CARE,
        stencil_store_op: ATTACHMENT_STORE_DONT_CARE,
        clear: godray_image::ClearValue::ZERO,
        first_use: 0,
        last_use: 0,
        resolve_use: None,
    }
}

fn dynamic_faces(state: &DynamicState) -> Option<u32> {
    match state {
        DynamicState::StencilOp { faces, .. }
        | DynamicState::StencilCompareMask { faces, .. }
        | DynamicState::StencilWriteMask { faces, .. }
        | DynamicState::StencilReference { faces, .. } => Some(*faces),
        _ => None,
    }
}

fn with_dynamic_faces(state: &DynamicState, faces: u32) -> DynamicState {
    match state {
        DynamicState::StencilOp {
            fail_op,
            pass_op,
            depth_fail_op,
            compare_op,
            ..
        } => DynamicState::StencilOp {
            faces,
            fail_op: *fail_op,
            pass_op: *pass_op,
            depth_fail_op: *depth_fail_op,
            compare_op: *compare_op,
        },
        DynamicState::StencilCompareMask { mask, .. } => {
            DynamicState::StencilCompareMask { faces, mask: *mask }
        }
        DynamicState::StencilWriteMask { mask, .. } => {
            DynamicState::StencilWriteMask { faces, mask: *mask }
        }
        DynamicState::StencilReference { reference, .. } => DynamicState::StencilReference {
            faces,
            reference: *reference,
        },
        state => state.clone(),
    }
}

fn merge_range<T: Clone + Default>(
    first: &mut u32,
    values: &mut Vec<T>,
    incoming_first: u32,
    incoming: Vec<T>,
) {
    let base = (*first).min(incoming_first);
    let end = (*first as usize + values.len()).max(incoming_first as usize + incoming.len());
    let mut buffer = vec![T::default(); end - base as usize];
    let offset = (*first - base) as usize;
    buffer[offset..offset + values.len()].clone_from_slice(values);
    let offset = (incoming_first - base) as usize;
    buffer[offset..offset + incoming.len()].clone_from_slice(&incoming);
    *first = base;
    *values = buffer;
}

fn push_constant_ranges(
    ranges: &mut Vec<PushConstantRange>,
    stages: u32,
    offset: u32,
    bank: u32,
    data: &[u8],
) {
    let end = u64::from(offset) + data.len() as u64;
    let mut replaced: Vec<PushConstantRange> = Vec::with_capacity(ranges.len() + 1);
    for existing in ranges.drain(..) {
        let start = u64::from(existing.offset);
        let stop = start + existing.data.len() as u64;
        if existing.stages != stages
            || existing.bank != bank
            || stop <= u64::from(offset)
            || start >= end
        {
            replaced.push(existing);
            continue;
        }
        if start < u64::from(offset) {
            let keep = usize::try_from(u64::from(offset) - start).unwrap_or(0);
            replaced.push(PushConstantRange {
                stages,
                offset: existing.offset,
                bank,
                data: existing.data[..keep].to_vec(),
            });
        }
        if stop > end {
            let skip = usize::try_from(end - start).unwrap_or(0);
            replaced.push(PushConstantRange {
                stages,
                offset: u32::try_from(end).unwrap_or(u32::MAX),
                bank,
                data: existing.data[skip..].to_vec(),
            });
        }
    }
    replaced.push(PushConstantRange {
        stages,
        offset,
        bank,
        data: data.to_vec(),
    });
    *ranges = replaced;
}

fn viewport_range(first: u32, count: usize) -> Option<(usize, usize)> {
    const MAX_VIEWPORT_SLOTS: usize = 64;
    let start = usize::try_from(first).ok()?;
    let end = start.checked_add(count)?;
    (end <= MAX_VIEWPORT_SLOTS).then_some((start, end))
}

pub(crate) fn pass_attachment_usage(
    pass: &godray_model::vulkan::RenderPass,
    attachment: u32,
) -> (u32, u32, Option<u32>) {
    let mut first = u32::MAX;
    let mut last = 0u32;
    let mut resolve = None;
    for (position, subpass) in pass.subpasses.iter().enumerate() {
        let ordinal = position as u32;
        let uses = subpass
            .input
            .iter()
            .any(|reference| reference.attachment == attachment)
            || subpass
                .colors
                .iter()
                .any(|reference| reference.attachment == attachment)
            || subpass
                .depth_stencil
                .is_some_and(|reference| reference.attachment == attachment)
            || subpass
                .resolves
                .iter()
                .any(|reference| reference.attachment == attachment)
            || subpass
                .depth_stencil_resolve
                .is_some_and(|resolve| resolve.reference.attachment == attachment)
            || subpass
                .shading_rate
                .is_some_and(|rate| rate.reference.attachment == attachment);
        if uses {
            first = first.min(ordinal);
            last = last.max(ordinal);
        }
        if resolve_attachment(subpass, attachment).is_some() {
            resolve = Some(ordinal);
        }
    }
    (first, last, resolve)
}

pub(crate) fn resolve_attachment(
    subpass: &RenderPassSubpass,
    attachment: u32,
) -> Option<AttachmentReference> {
    if subpass
        .depth_stencil
        .is_some_and(|depth| depth.attachment == attachment)
        && let Some(resolve) = subpass.depth_stencil_resolve
        && resolve.reference.attachment != u32::MAX
    {
        return Some(resolve.reference);
    }
    let position = subpass
        .colors
        .iter()
        .position(|reference| reference.attachment == attachment)?;
    subpass
        .resolves
        .get(position)
        .copied()
        .filter(|reference| reference.attachment != u32::MAX)
}

fn geometry_buffers(geometry: &BuildGeometry) -> Vec<BufferSlice> {
    match geometry {
        BuildGeometry::Triangles {
            vertex,
            index,
            transform,
            micromap,
            ..
        } => {
            let mut slices: Vec<BufferSlice> = [Some(*vertex), *index, *transform]
                .into_iter()
                .flatten()
                .collect();
            if let Some(micromap) = micromap
                && let Some(index) = micromap.index_buffer
            {
                slices.push(index);
            }
            slices
                .into_iter()
                .filter(|slice| !slice.buffer.is_none())
                .collect()
        }
        BuildGeometry::Aabbs { aabbs, .. } => (!aabbs.buffer.is_none())
            .then_some(*aabbs)
            .into_iter()
            .collect(),
        BuildGeometry::Instances { instances, .. } => (!instances.buffer.is_none())
            .then_some(*instances)
            .into_iter()
            .collect(),
        BuildGeometry::Micromap {
            data,
            triangle_array,
            ..
        } => [data, triangle_array]
            .into_iter()
            .filter(|slice| !slice.buffer.is_none())
            .copied()
            .collect(),
        BuildGeometry::Spheres {
            vertex,
            radius,
            index,
            ..
        } => [Some(*vertex), Some(*radius), *index]
            .into_iter()
            .flatten()
            .filter(|slice| !slice.buffer.is_none())
            .collect(),
        BuildGeometry::LinearSweptSpheres {
            vertex,
            radius,
            index,
            ..
        } => [Some(*vertex), Some(*radius), *index]
            .into_iter()
            .flatten()
            .filter(|slice| !slice.buffer.is_none())
            .collect(),
        BuildGeometry::DenseGeometryFormatTriangles {
            compressed_data, ..
        } => (!compressed_data.buffer.is_none())
            .then_some(*compressed_data)
            .into_iter()
            .collect(),
    }
}

fn nv_token_bytes(kind: u32, token: &godray_model::vulkan::NvIndirectCommandsToken) -> u64 {
    use godray_model::vulkan::indirect::{
        TOKEN_NV_DISPATCH, TOKEN_NV_DRAW, TOKEN_NV_DRAW_INDEXED, TOKEN_NV_DRAW_MESH_TASKS,
        TOKEN_NV_DRAW_TASKS, TOKEN_NV_INDEX_BUFFER, TOKEN_NV_PIPELINE, TOKEN_NV_PUSH_CONSTANT,
        TOKEN_NV_SHADER_GROUP, TOKEN_NV_STATE_FLAGS, TOKEN_NV_VERTEX_BUFFER,
    };
    match kind {
        TOKEN_NV_SHADER_GROUP | TOKEN_NV_STATE_FLAGS => 4,
        TOKEN_NV_INDEX_BUFFER | TOKEN_NV_VERTEX_BUFFER | TOKEN_NV_DRAW => 16,
        TOKEN_NV_DRAW_INDEXED => 20,
        TOKEN_NV_DRAW_TASKS | TOKEN_NV_DRAW_MESH_TASKS | TOKEN_NV_DISPATCH => 12,
        TOKEN_NV_PUSH_CONSTANT => token.push_constant.map_or(0, |push| u64::from(push.size)),
        TOKEN_NV_PIPELINE => 8,
        _ => 0,
    }
}
