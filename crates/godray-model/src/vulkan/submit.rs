use godray_core::ObjectId;
use godray_core::binary::{Reader, Writer};

use crate::codec::{get_bytes, get_option_u32, get_vec, put_bytes, put_option_u32, put_vec};
use crate::error::Result;
use crate::vulkan::HostSerializedStructure;
use crate::vulkan::RenderPassTileShading;
use crate::vulkan::deferred::DeferredOperationKind;
use crate::vulkan::gpa::{GpaClockModeInfo, GpaDeviceClockInfo, MAX_GPA_RESULT_BYTES};
use crate::vulkan::object::{
    CustomResolve, RenderingAttachmentLocation, RenderingInputAttachmentIndex,
    get_optional_rendering_attachment_location, get_optional_rendering_input_attachment_index,
    put_optional_rendering_attachment_location, put_optional_rendering_input_attachment_index,
};
use crate::vulkan::video::VideoSessionParametersUpdate;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FrameBoundary {
    pub flags: u32,
    pub frame_id: u64,
    pub images: Vec<ObjectId>,
    pub buffers: Vec<ObjectId>,
    pub tag_name: u64,
    pub tag: Vec<u8>,
}

impl FrameBoundary {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u32(self.flags);
        writer.u64(self.frame_id);
        put_vec(writer, &self.images, |writer, image| {
            writer.u32(image.raw());
            Ok(())
        })?;
        put_vec(writer, &self.buffers, |writer, buffer| {
            writer.u32(buffer.raw());
            Ok(())
        })?;
        writer.u64(self.tag_name);
        put_bytes(writer, &self.tag)?;
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            flags: reader.u32()?,
            frame_id: reader.u64()?,
            images: get_vec(reader, |reader| Ok(ObjectId::from_raw(reader.u32()?)))?,
            buffers: get_vec(reader, |reader| Ok(ObjectId::from_raw(reader.u32()?)))?,
            tag_name: reader.u64()?,
            tag: get_bytes(reader)?,
        })
    }
}

fn put_optional_frame_boundary(
    writer: &mut Writer,
    boundary: Option<&FrameBoundary>,
) -> Result<()> {
    match boundary {
        Some(boundary) => {
            writer.bool(true);
            boundary.encode(writer)?;
        }
        None => writer.bool(false),
    }
    Ok(())
}

fn get_optional_frame_boundary(reader: &mut Reader<'_>) -> Result<Option<FrameBoundary>> {
    Ok(match reader.bool()? {
        true => Some(FrameBoundary::decode(reader)?),
        false => None,
    })
}

fn put_option_object(writer: &mut Writer, value: Option<ObjectId>) {
    put_option_u32(writer, value.map(|id| id.raw()));
}

fn get_option_object(reader: &mut Reader<'_>) -> Result<Option<ObjectId>> {
    Ok(get_option_u32(reader)?.map(ObjectId::from_raw))
}

#[derive(Clone, Debug, Default)]
pub struct RenderingInheritance {
    pub flags: u32,
    pub view_mask: u32,
    pub color_formats: Vec<u32>,
    pub depth_format: u32,
    pub stencil_format: u32,
    pub rasterization_samples: u32,
}

impl RenderingInheritance {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u32(self.flags);
        writer.u32(self.view_mask);
        writer.u32(self.depth_format);
        writer.u32(self.stencil_format);
        writer.u32(self.rasterization_samples);
        put_vec(writer, &self.color_formats, |writer, format| {
            writer.u32(*format);
            Ok(())
        })
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            flags: reader.u32()?,
            view_mask: reader.u32()?,
            depth_format: reader.u32()?,
            stencil_format: reader.u32()?,
            rasterization_samples: reader.u32()?,
            color_formats: get_vec(reader, |reader| Ok(reader.u32()?))?,
        })
    }
}

#[derive(Clone, Debug)]
pub struct RecordingInheritance {
    pub render_pass: ObjectId,
    pub subpass: u32,
    pub framebuffer: ObjectId,
    pub occlusion_query: bool,
    pub query_flags: u32,
    pub pipeline_statistics: u32,
    pub rendering: Option<RenderingInheritance>,
    pub tile_shading: Option<RenderPassTileShading>,
    pub custom_resolve: Option<CustomResolve>,
    pub attachment_location: Option<RenderingAttachmentLocation>,
    pub input_attachment_index: Option<RenderingInputAttachmentIndex>,
}

impl RecordingInheritance {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u32(self.render_pass.raw());
        writer.u32(self.subpass);
        writer.u32(self.framebuffer.raw());
        writer.bool(self.occlusion_query);
        writer.u32(self.query_flags);
        writer.u32(self.pipeline_statistics);
        match &self.rendering {
            Some(rendering) => {
                writer.bool(true);
                rendering.encode(writer)?;
            }
            None => writer.bool(false),
        }
        match self.tile_shading {
            Some(tile) => {
                writer.bool(true);
                writer.u32(tile.flags);
                writer.u32(tile.apron[0]);
                writer.u32(tile.apron[1]);
            }
            None => writer.bool(false),
        }
        match &self.custom_resolve {
            Some(custom) => {
                writer.bool(true);
                custom.encode_embedded(writer)?;
            }
            None => writer.bool(false),
        }
        put_optional_rendering_attachment_location(writer, self.attachment_location.as_ref())?;
        put_optional_rendering_input_attachment_index(
            writer,
            self.input_attachment_index.as_ref(),
        )?;
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            render_pass: ObjectId::from_raw(reader.u32()?),
            subpass: reader.u32()?,
            framebuffer: ObjectId::from_raw(reader.u32()?),
            occlusion_query: reader.bool()?,
            query_flags: reader.u32()?,
            pipeline_statistics: reader.u32()?,
            rendering: if reader.bool()? {
                Some(RenderingInheritance::decode(reader)?)
            } else {
                None
            },
            tile_shading: if reader.bool()? {
                Some(RenderPassTileShading {
                    flags: reader.u32()?,
                    apron: [reader.u32()?, reader.u32()?],
                })
            } else {
                None
            },
            custom_resolve: if reader.bool()? {
                Some(CustomResolve::decode_embedded(reader)?)
            } else {
                None
            },
            attachment_location: get_optional_rendering_attachment_location(reader)?,
            input_attachment_index: get_optional_rendering_input_attachment_index(reader)?,
        })
    }
}

#[derive(Clone, Debug, Default)]
pub struct RecordingBegin {
    pub usage: u32,
    pub inheritance: Option<RecordingInheritance>,
    pub device_mask: Option<u32>,
}

impl RecordingBegin {
    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u32(self.usage);
        match &self.inheritance {
            Some(inheritance) => {
                writer.bool(true);
                inheritance.encode(writer)?;
            }
            None => writer.bool(false),
        }
        put_option_u32(writer, self.device_mask);
        Ok(())
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            usage: reader.u32()?,
            inheritance: if reader.bool()? {
                Some(RecordingInheritance::decode(reader)?)
            } else {
                None
            },
            device_mask: get_option_u32(reader)?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Recording {
    pub buffer: ObjectId,
    pub recording: u32,
}

impl Recording {
    fn encode(&self, writer: &mut Writer) {
        writer.u32(self.buffer.raw());
        writer.u32(self.recording);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            buffer: ObjectId::from_raw(reader.u32()?),
            recording: reader.u32()?,
        })
    }
}

#[derive(Clone, Copy, Debug)]
pub struct SparseMemoryBind {
    pub resource_offset: u64,
    pub size: u64,
    pub memory: Option<ObjectId>,
    pub memory_offset: u64,
}

impl SparseMemoryBind {
    fn encode(&self, writer: &mut Writer) {
        writer.u64(self.resource_offset);
        writer.u64(self.size);
        put_option_object(writer, self.memory);
        writer.u64(self.memory_offset);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            resource_offset: reader.u64()?,
            size: reader.u64()?,
            memory: get_option_object(reader)?,
            memory_offset: reader.u64()?,
        })
    }
}

#[derive(Clone, Copy, Debug)]
pub struct SparseImageBind {
    pub aspect: u32,
    pub mip_level: u32,
    pub array_layer: u32,
    pub offset: [i32; 3],
    pub extent: [u32; 3],
    pub memory: Option<ObjectId>,
    pub memory_offset: u64,
    pub metadata: bool,
}

impl SparseImageBind {
    fn encode(&self, writer: &mut Writer) {
        writer.u32(self.aspect);
        writer.u32(self.mip_level);
        writer.u32(self.array_layer);
        for value in self.offset {
            writer.i32(value);
        }
        for value in self.extent {
            writer.u32(value);
        }
        put_option_object(writer, self.memory);
        writer.u64(self.memory_offset);
        writer.bool(self.metadata);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            aspect: reader.u32()?,
            mip_level: reader.u32()?,
            array_layer: reader.u32()?,
            offset: [reader.i32()?, reader.i32()?, reader.i32()?],
            extent: [reader.u32()?, reader.u32()?, reader.u32()?],
            memory: get_option_object(reader)?,
            memory_offset: reader.u64()?,
            metadata: reader.bool()?,
        })
    }
}

#[derive(Clone, Debug)]
pub struct SparseBindBatch {
    pub resource: ObjectId,
    pub binds: Vec<SparseMemoryBind>,
}

impl SparseBindBatch {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u32(self.resource.raw());
        put_vec(writer, &self.binds, |writer, bind| {
            bind.encode(writer);
            Ok(())
        })
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            resource: ObjectId::from_raw(reader.u32()?),
            binds: get_vec(reader, SparseMemoryBind::decode)?,
        })
    }
}

#[derive(Clone, Debug)]
pub struct SparseImageBatch {
    pub resource: ObjectId,
    pub binds: Vec<SparseImageBind>,
}

impl SparseImageBatch {
    fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u32(self.resource.raw());
        put_vec(writer, &self.binds, |writer, bind| {
            bind.encode(writer);
            Ok(())
        })
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            resource: ObjectId::from_raw(reader.u32()?),
            binds: get_vec(reader, SparseImageBind::decode)?,
        })
    }
}

#[derive(Clone, Debug)]
pub struct SparseBind {
    pub sequence: u64,
    pub queue: u32,
    pub frame_index: u32,
    pub resource_device_index: u32,
    pub memory_device_index: u32,
    pub buffers: Vec<SparseBindBatch>,
    pub opaque_images: Vec<SparseBindBatch>,
    pub images: Vec<SparseImageBatch>,
    pub waits: Vec<SemaphoreSignal>,
    pub signals: Vec<SemaphoreSignal>,
    pub frame_boundary: Option<FrameBoundary>,
}

impl SparseBind {
    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u64(self.sequence);
        writer.u32(self.queue);
        writer.u32(self.frame_index);
        writer.u32(self.resource_device_index);
        writer.u32(self.memory_device_index);
        put_vec(writer, &self.buffers, |writer, batch| batch.encode(writer))?;
        put_vec(writer, &self.opaque_images, |writer, batch| {
            batch.encode(writer)
        })?;
        put_vec(writer, &self.images, |writer, batch| batch.encode(writer))?;
        put_vec(writer, &self.waits, |writer, wait| {
            wait.encode(writer);
            Ok(())
        })?;
        put_vec(writer, &self.signals, |writer, signal| {
            signal.encode(writer);
            Ok(())
        })?;
        put_optional_frame_boundary(writer, self.frame_boundary.as_ref())
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            sequence: reader.u64()?,
            queue: reader.u32()?,
            frame_index: reader.u32()?,
            resource_device_index: reader.u32()?,
            memory_device_index: reader.u32()?,
            buffers: get_vec(reader, SparseBindBatch::decode)?,
            opaque_images: get_vec(reader, SparseBindBatch::decode)?,
            images: get_vec(reader, SparseImageBatch::decode)?,
            waits: get_vec(reader, SemaphoreSignal::decode)?,
            signals: get_vec(reader, SemaphoreSignal::decode)?,
            frame_boundary: get_optional_frame_boundary(reader)?,
        })
    }
}

#[derive(Clone, Copy, Debug)]
pub struct SemaphoreSignal {
    pub semaphore: ObjectId,
    pub value: u64,
    pub stage_mask: u64,
    pub device_index: u32,
}

impl SemaphoreSignal {
    fn encode(&self, writer: &mut Writer) {
        writer.u32(self.semaphore.raw());
        writer.u64(self.value);
        writer.u64(self.stage_mask);
        writer.u32(self.device_index);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            semaphore: ObjectId::from_raw(reader.u32()?),
            value: reader.u64()?,
            stage_mask: reader.u64()?,
            device_index: reader.u32()?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SubmissionKind {
    Submit,
    Submit2,
}

impl SubmissionKind {
    pub fn encode(self, writer: &mut Writer) {
        writer.u8(match self {
            Self::Submit => 0,
            Self::Submit2 => 1,
        });
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        match reader.u8()? {
            0 => Ok(Self::Submit),
            1 => Ok(Self::Submit2),
            tag => Err(crate::error::Error::UnknownTag {
                kind: "queue submission call",
                value: u32::from(tag),
            }),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Submission {
    pub sequence: u64,
    pub queue: u32,
    pub frame_index: u32,
    pub descriptor_sequence: u64,
    pub kind: SubmissionKind,
    pub command_buffers: Vec<Recording>,
    pub command_buffer_device_masks: Vec<u32>,
    pub waits: Vec<SemaphoreSignal>,
    pub signals: Vec<SemaphoreSignal>,
    pub fence: ObjectId,
    pub counter_pass_index: Option<u32>,
    pub frame_boundary: Option<FrameBoundary>,
}

impl Submission {
    pub fn command_buffer_device_mask(&self, index: usize) -> u32 {
        self.command_buffer_device_masks
            .get(index)
            .copied()
            .unwrap_or(1)
    }

    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u64(self.sequence);
        writer.u32(self.queue);
        writer.u32(self.frame_index);
        writer.u64(self.descriptor_sequence);
        self.kind.encode(writer);
        put_vec(writer, &self.command_buffers, |writer, recording| {
            recording.encode(writer);
            Ok(())
        })?;
        put_vec(writer, &self.command_buffer_device_masks, |writer, mask| {
            writer.u32(*mask);
            Ok(())
        })?;
        put_vec(writer, &self.waits, |writer, wait| {
            wait.encode(writer);
            Ok(())
        })?;
        put_vec(writer, &self.signals, |writer, signal| {
            signal.encode(writer);
            Ok(())
        })?;
        writer.u32(self.fence.raw());
        match self.counter_pass_index {
            Some(index) => {
                writer.bool(true);
                writer.u32(index);
            }
            None => writer.bool(false),
        }
        put_optional_frame_boundary(writer, self.frame_boundary.as_ref())
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let sequence = reader.u64()?;
        let queue = reader.u32()?;
        let frame_index = reader.u32()?;
        let descriptor_sequence = reader.u64()?;
        let kind = SubmissionKind::decode(reader)?;
        let command_buffers = get_vec(reader, Recording::decode)?;
        let command_buffer_device_masks = get_vec(reader, |reader| Ok(reader.u32()?))?;
        let waits = get_vec(reader, SemaphoreSignal::decode)?;
        let signals = get_vec(reader, SemaphoreSignal::decode)?;
        let fence = ObjectId::from_raw(reader.u32()?);
        let counter_pass_index = if reader.bool()? {
            Some(reader.u32()?)
        } else {
            None
        };
        let frame_boundary = get_optional_frame_boundary(reader)?;
        Ok(Self {
            sequence,
            queue,
            frame_index,
            descriptor_sequence,
            kind,
            command_buffers,
            command_buffer_device_masks,
            waits,
            signals,
            fence,
            counter_pass_index,
            frame_boundary,
        })
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PresentTimingRequest {
    pub flags: u32,
    pub target_time: u64,
    pub time_domain_id: u64,
    pub present_stage_queries: u32,
    pub target_time_domain_present_stage: u32,
}

impl PresentTimingRequest {
    fn encode(&self, writer: &mut Writer) {
        writer.u32(self.flags);
        writer.u64(self.target_time);
        writer.u64(self.time_domain_id);
        writer.u32(self.present_stage_queries);
        writer.u32(self.target_time_domain_present_stage);
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            flags: reader.u32()?,
            target_time: reader.u64()?,
            time_domain_id: reader.u64()?,
            present_stage_queries: reader.u32()?,
            target_time_domain_present_stage: reader.u32()?,
        })
    }
}

#[derive(Clone, Copy, Debug)]
pub struct PresentSwapchain {
    pub swapchain: ObjectId,
    pub image: ObjectId,
    pub image_index: u32,
    pub device_mask: u32,
    pub timing: Option<PresentTimingRequest>,
}

#[derive(Clone, Copy, Debug)]
pub struct Acquire {
    pub sequence: u64,
    pub queue: u32,
    pub swapchain: ObjectId,
    pub image: ObjectId,
    pub image_index: u32,
    pub semaphore: Option<ObjectId>,
    pub device_mask: u32,
    pub frame_index: u32,
}

impl Acquire {
    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u64(self.sequence);
        writer.u32(self.queue);
        writer.u32(self.swapchain.raw());
        writer.u32(self.image.raw());
        writer.u32(self.image_index);
        put_option_object(writer, self.semaphore);
        writer.u32(self.device_mask);
        writer.u32(self.frame_index);
        Ok(())
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            sequence: reader.u64()?,
            queue: reader.u32()?,
            swapchain: ObjectId::from_raw(reader.u32()?),
            image: ObjectId::from_raw(reader.u32()?),
            image_index: reader.u32()?,
            semaphore: get_option_object(reader)?,
            device_mask: reader.u32()?,
            frame_index: reader.u32()?,
        })
    }
}

#[derive(Clone, Debug)]
pub struct Present {
    pub sequence: u64,
    pub queue: u32,
    pub frame_index: u32,
    pub present_id: u64,
    pub device_group_mode: u32,
    pub swapchains: Vec<PresentSwapchain>,
    pub waits: Vec<SemaphoreSignal>,
    pub frame_boundary: Option<FrameBoundary>,
}

impl Present {
    pub fn presented(&self) -> Option<ObjectId> {
        self.swapchains.iter().rev().map(|entry| entry.image).next()
    }

    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u64(self.sequence);
        writer.u32(self.queue);
        writer.u32(self.frame_index);
        writer.u64(self.present_id);
        writer.u32(self.device_group_mode);
        put_vec(writer, &self.swapchains, |writer, entry| {
            writer.u32(entry.swapchain.raw());
            writer.u32(entry.image.raw());
            writer.u32(entry.image_index);
            writer.u32(entry.device_mask);
            match entry.timing {
                Some(timing) => {
                    writer.bool(true);
                    timing.encode(writer);
                }
                None => writer.bool(false),
            }
            Ok(())
        })?;
        put_vec(writer, &self.waits, |writer, wait| {
            wait.encode(writer);
            Ok(())
        })?;
        put_optional_frame_boundary(writer, self.frame_boundary.as_ref())
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            sequence: reader.u64()?,
            queue: reader.u32()?,
            frame_index: reader.u32()?,
            present_id: reader.u64()?,
            device_group_mode: reader.u32()?,
            swapchains: get_vec(reader, |reader| {
                Ok(PresentSwapchain {
                    swapchain: ObjectId::from_raw(reader.u32()?),
                    image: ObjectId::from_raw(reader.u32()?),
                    image_index: reader.u32()?,
                    device_mask: reader.u32()?,
                    timing: match reader.bool()? {
                        true => Some(PresentTimingRequest::decode(reader)?),
                        false => None,
                    },
                })
            })?,
            waits: get_vec(reader, SemaphoreSignal::decode)?,
            frame_boundary: get_optional_frame_boundary(reader)?,
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum HostEventKind {
    Event {
        event: ObjectId,
        set: bool,
    },
    FenceWait {
        fences: Vec<ObjectId>,
        all: bool,
    },
    SemaphoreWait {
        semaphores: Vec<(ObjectId, u64)>,
    },
    QueueIdle {
        queue: u32,
    },
    SemaphoreSignal {
        semaphore: ObjectId,
        value: u64,
    },
    FenceReset {
        fences: Vec<ObjectId>,
    },
    EventWait {
        event: ObjectId,
    },
    OpticalFlowBind {
        session: ObjectId,
        binding: u32,
        view: ObjectId,
        layout: u32,
    },
    VideoSessionParametersUpdate {
        parameters: ObjectId,
        update: Box<VideoSessionParametersUpdate>,
    },
    GpaClockMode {
        device: u32,
        info: GpaClockModeInfo,
    },
    GpaDeviceClockInfo {
        device: u32,
        info: GpaDeviceClockInfo,
    },
    GpaSessionReset {
        session: ObjectId,
    },
    GpaSessionStatus {
        session: ObjectId,
        status: i32,
    },
    GpaSessionResults {
        session: ObjectId,
        sample_id: u32,
        size: u64,
        data: Vec<u8>,
    },
    BuildAccelerationStructures {
        builds: Vec<HostSerializedStructure>,
    },
    CopyAccelerationStructure {
        source: ObjectId,
        destination: ObjectId,
        mode: u32,
    },
    CopyAccelerationStructureToMemory {
        source: ObjectId,
        mode: u32,
        size: u64,
    },
    CopyMemoryToAccelerationStructure {
        destination: ObjectId,
        mode: u32,
        data: Vec<u8>,
    },
    BuildMicromaps {
        micromaps: Vec<HostSerializedStructure>,
    },
    CopyMicromap {
        source: ObjectId,
        destination: ObjectId,
        mode: u32,
    },
    CopyMicromapToMemory {
        source: ObjectId,
        mode: u32,
        size: u64,
    },
    CopyMemoryToMicromap {
        destination: ObjectId,
        mode: u32,
        data: Vec<u8>,
    },
    WriteAccelerationStructuresProperties {
        structures: Vec<ObjectId>,
        query_type: u32,
        values: Vec<u64>,
    },
    WriteMicromapsProperties {
        micromaps: Vec<ObjectId>,
        query_type: u32,
        values: Vec<u64>,
    },
    ExternalComputeQueueData {
        queue: ObjectId,
        device_index: u32,
        data: Vec<u8>,
    },
    DeferredOperationCreate {
        operation: ObjectId,
    },
    DeferredOperationDestroy {
        operation: ObjectId,
    },
    DeferredOperationSubmit {
        operation: ObjectId,
        kind: DeferredOperationKind,
        count: u32,
    },
    DeferredOperationMaxConcurrency {
        operation: ObjectId,
        concurrency: u32,
    },
    DeferredOperationJoin {
        operation: ObjectId,
        result: i32,
    },
    DeferredOperationResult {
        operation: ObjectId,
        result: i32,
    },
}

impl HostEventKind {
    const EVENT: u8 = 0;
    const FENCE_WAIT: u8 = 1;
    const SEMAPHORE_WAIT: u8 = 2;
    const QUEUE_IDLE: u8 = 3;
    const SEMAPHORE_SIGNAL: u8 = 4;
    const FENCE_RESET: u8 = 5;
    const EVENT_WAIT: u8 = 6;
    const OPTICAL_FLOW_BIND: u8 = 7;
    const VIDEO_SESSION_PARAMETERS_UPDATE: u8 = 8;
    const GPA_CLOCK_MODE: u8 = 9;
    const GPA_DEVICE_CLOCK_INFO: u8 = 10;
    const GPA_SESSION_RESET: u8 = 11;
    const GPA_SESSION_STATUS: u8 = 12;
    const GPA_SESSION_RESULTS: u8 = 13;
    const BUILD_ACCELERATION_STRUCTURES: u8 = 14;
    const COPY_ACCELERATION_STRUCTURE: u8 = 15;
    const COPY_ACCELERATION_STRUCTURE_TO_MEMORY: u8 = 16;
    const COPY_MEMORY_TO_ACCELERATION_STRUCTURE: u8 = 17;
    const BUILD_MICROMAPS: u8 = 18;
    const COPY_MICROMAP: u8 = 19;
    const COPY_MICROMAP_TO_MEMORY: u8 = 20;
    const COPY_MEMORY_TO_MICROMAP: u8 = 21;
    const WRITE_ACCELERATION_STRUCTURES_PROPERTIES: u8 = 22;
    const WRITE_MICROMAPS_PROPERTIES: u8 = 23;
    const EXTERNAL_COMPUTE_QUEUE_DATA: u8 = 24;
    const DEFERRED_OPERATION_CREATE: u8 = 25;
    const DEFERRED_OPERATION_DESTROY: u8 = 26;
    const DEFERRED_OPERATION_SUBMIT: u8 = 27;
    const DEFERRED_OPERATION_MAX_CONCURRENCY: u8 = 28;
    const DEFERRED_OPERATION_JOIN: u8 = 29;
    const DEFERRED_OPERATION_RESULT: u8 = 30;

    fn encode(&self, writer: &mut Writer) -> Result<()> {
        match self {
            Self::Event { event, set } => {
                writer.u8(Self::EVENT);
                writer.u32(event.raw());
                writer.bool(*set);
            }
            Self::FenceWait { fences, all } => {
                writer.u8(Self::FENCE_WAIT);
                writer.bool(*all);
                put_vec(writer, fences, |writer, fence| {
                    writer.u32(fence.raw());
                    Ok(())
                })?;
            }
            Self::SemaphoreWait { semaphores } => {
                writer.u8(Self::SEMAPHORE_WAIT);
                put_vec(writer, semaphores, |writer, (semaphore, value)| {
                    writer.u32(semaphore.raw());
                    writer.u64(*value);
                    Ok(())
                })?;
            }
            Self::QueueIdle { queue } => {
                writer.u8(Self::QUEUE_IDLE);
                writer.u32(*queue);
            }
            Self::SemaphoreSignal { semaphore, value } => {
                writer.u8(Self::SEMAPHORE_SIGNAL);
                writer.u32(semaphore.raw());
                writer.u64(*value);
            }
            Self::FenceReset { fences } => {
                writer.u8(Self::FENCE_RESET);
                put_vec(writer, fences, |writer, fence| {
                    writer.u32(fence.raw());
                    Ok(())
                })?;
            }
            Self::EventWait { event } => {
                writer.u8(Self::EVENT_WAIT);
                writer.u32(event.raw());
            }
            Self::OpticalFlowBind {
                session,
                binding,
                view,
                layout,
            } => {
                writer.u8(Self::OPTICAL_FLOW_BIND);
                writer.u32(session.raw());
                writer.u32(*binding);
                writer.u32(view.raw());
                writer.u32(*layout);
            }
            Self::VideoSessionParametersUpdate { parameters, update } => {
                writer.u8(Self::VIDEO_SESSION_PARAMETERS_UPDATE);
                writer.u32(parameters.raw());
                update.encode(writer)?;
            }
            Self::GpaClockMode { device, info } => {
                writer.u8(Self::GPA_CLOCK_MODE);
                writer.u32(*device);
                info.encode(writer);
            }
            Self::GpaDeviceClockInfo { device, info } => {
                writer.u8(Self::GPA_DEVICE_CLOCK_INFO);
                writer.u32(*device);
                info.encode(writer);
            }
            Self::GpaSessionReset { session } => {
                writer.u8(Self::GPA_SESSION_RESET);
                writer.u32(session.raw());
            }
            Self::GpaSessionStatus { session, status } => {
                writer.u8(Self::GPA_SESSION_STATUS);
                writer.u32(session.raw());
                writer.i32(*status);
            }
            Self::GpaSessionResults {
                session,
                sample_id,
                size,
                data,
            } => {
                if data.len() > MAX_GPA_RESULT_BYTES {
                    return Err(crate::error::Error::OutOfRange {
                        kind: "GPA session result bytes",
                        value: data.len() as u64,
                        limit: MAX_GPA_RESULT_BYTES as u64,
                    });
                }
                writer.u8(Self::GPA_SESSION_RESULTS);
                writer.u32(session.raw());
                writer.u32(*sample_id);
                writer.u64(*size);
                writer.count(data.len())?;
                writer.bytes(data);
            }
            Self::BuildAccelerationStructures { builds }
            | Self::BuildMicromaps { micromaps: builds } => {
                writer.u8(
                    if matches!(self, Self::BuildAccelerationStructures { .. }) {
                        Self::BUILD_ACCELERATION_STRUCTURES
                    } else {
                        Self::BUILD_MICROMAPS
                    },
                );
                put_vec(writer, builds, |writer, build| build.encode(writer))?;
            }
            Self::CopyAccelerationStructure {
                source,
                destination,
                mode,
            }
            | Self::CopyMicromap {
                source,
                destination,
                mode,
            } => {
                writer.u8(if matches!(self, Self::CopyAccelerationStructure { .. }) {
                    Self::COPY_ACCELERATION_STRUCTURE
                } else {
                    Self::COPY_MICROMAP
                });
                writer.u32(source.raw());
                writer.u32(destination.raw());
                writer.u32(*mode);
            }
            Self::CopyAccelerationStructureToMemory { source, mode, size }
            | Self::CopyMicromapToMemory { source, mode, size } => {
                writer.u8(
                    if matches!(self, Self::CopyAccelerationStructureToMemory { .. }) {
                        Self::COPY_ACCELERATION_STRUCTURE_TO_MEMORY
                    } else {
                        Self::COPY_MICROMAP_TO_MEMORY
                    },
                );
                writer.u32(source.raw());
                writer.u32(*mode);
                writer.u64(*size);
            }
            Self::CopyMemoryToAccelerationStructure {
                destination,
                mode,
                data,
            }
            | Self::CopyMemoryToMicromap {
                destination,
                mode,
                data,
            } => {
                writer.u8(
                    if matches!(self, Self::CopyMemoryToAccelerationStructure { .. }) {
                        Self::COPY_MEMORY_TO_ACCELERATION_STRUCTURE
                    } else {
                        Self::COPY_MEMORY_TO_MICROMAP
                    },
                );
                writer.u32(destination.raw());
                writer.u32(*mode);
                put_bytes(writer, data)?;
            }
            Self::WriteAccelerationStructuresProperties {
                structures,
                query_type,
                values,
            }
            | Self::WriteMicromapsProperties {
                micromaps: structures,
                query_type,
                values,
            } => {
                writer.u8(
                    if matches!(self, Self::WriteAccelerationStructuresProperties { .. }) {
                        Self::WRITE_ACCELERATION_STRUCTURES_PROPERTIES
                    } else {
                        Self::WRITE_MICROMAPS_PROPERTIES
                    },
                );
                put_vec(writer, structures, |writer, structure| {
                    writer.u32(structure.raw());
                    Ok(())
                })?;
                writer.u32(*query_type);
                put_vec(writer, values, |writer, value| {
                    writer.u64(*value);
                    Ok(())
                })?;
            }
            Self::ExternalComputeQueueData {
                queue,
                device_index,
                data,
            } => {
                if data.len()
                    > crate::vulkan::external_compute::MAX_EXTERNAL_COMPUTE_QUEUE_DATA_BYTES
                {
                    return Err(crate::error::Error::OutOfRange {
                        kind: "external compute queue data bytes",
                        value: data.len() as u64,
                        limit:
                            crate::vulkan::external_compute::MAX_EXTERNAL_COMPUTE_QUEUE_DATA_BYTES
                                as u64,
                    });
                }
                writer.u8(Self::EXTERNAL_COMPUTE_QUEUE_DATA);
                writer.u32(queue.raw());
                writer.u32(*device_index);
                writer.count(data.len())?;
                writer.bytes(data);
            }
            Self::DeferredOperationCreate { operation } => {
                writer.u8(Self::DEFERRED_OPERATION_CREATE);
                writer.u32(operation.raw());
            }
            Self::DeferredOperationDestroy { operation } => {
                writer.u8(Self::DEFERRED_OPERATION_DESTROY);
                writer.u32(operation.raw());
            }
            Self::DeferredOperationSubmit {
                operation,
                kind,
                count,
            } => {
                writer.u8(Self::DEFERRED_OPERATION_SUBMIT);
                writer.u32(operation.raw());
                kind.encode(writer);
                writer.u32(*count);
            }
            Self::DeferredOperationMaxConcurrency {
                operation,
                concurrency,
            } => {
                writer.u8(Self::DEFERRED_OPERATION_MAX_CONCURRENCY);
                writer.u32(operation.raw());
                writer.u32(*concurrency);
            }
            Self::DeferredOperationJoin { operation, result }
            | Self::DeferredOperationResult { operation, result } => {
                writer.u8(if matches!(self, Self::DeferredOperationJoin { .. }) {
                    Self::DEFERRED_OPERATION_JOIN
                } else {
                    Self::DEFERRED_OPERATION_RESULT
                });
                writer.u32(operation.raw());
                writer.i32(*result);
            }
        }
        Ok(())
    }

    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(match reader.u8()? {
            Self::EVENT => Self::Event {
                event: ObjectId::from_raw(reader.u32()?),
                set: reader.bool()?,
            },
            Self::FENCE_WAIT => Self::FenceWait {
                all: reader.bool()?,
                fences: get_vec(reader, |reader| Ok(ObjectId::from_raw(reader.u32()?)))?,
            },
            Self::SEMAPHORE_WAIT => Self::SemaphoreWait {
                semaphores: get_vec(reader, |reader| {
                    Ok((ObjectId::from_raw(reader.u32()?), reader.u64()?))
                })?,
            },
            Self::QUEUE_IDLE => Self::QueueIdle {
                queue: reader.u32()?,
            },
            Self::SEMAPHORE_SIGNAL => Self::SemaphoreSignal {
                semaphore: ObjectId::from_raw(reader.u32()?),
                value: reader.u64()?,
            },
            Self::FENCE_RESET => Self::FenceReset {
                fences: get_vec(reader, |reader| Ok(ObjectId::from_raw(reader.u32()?)))?,
            },
            Self::EVENT_WAIT => Self::EventWait {
                event: ObjectId::from_raw(reader.u32()?),
            },
            Self::OPTICAL_FLOW_BIND => Self::OpticalFlowBind {
                session: ObjectId::from_raw(reader.u32()?),
                binding: reader.u32()?,
                view: ObjectId::from_raw(reader.u32()?),
                layout: reader.u32()?,
            },
            Self::VIDEO_SESSION_PARAMETERS_UPDATE => Self::VideoSessionParametersUpdate {
                parameters: ObjectId::from_raw(reader.u32()?),
                update: Box::new(VideoSessionParametersUpdate::decode(reader)?),
            },
            Self::GPA_CLOCK_MODE => Self::GpaClockMode {
                device: reader.u32()?,
                info: GpaClockModeInfo::decode(reader)?,
            },
            Self::GPA_DEVICE_CLOCK_INFO => Self::GpaDeviceClockInfo {
                device: reader.u32()?,
                info: GpaDeviceClockInfo::decode(reader)?,
            },
            Self::GPA_SESSION_RESET => Self::GpaSessionReset {
                session: ObjectId::from_raw(reader.u32()?),
            },
            Self::GPA_SESSION_STATUS => Self::GpaSessionStatus {
                session: ObjectId::from_raw(reader.u32()?),
                status: reader.i32()?,
            },
            Self::GPA_SESSION_RESULTS => {
                let session = ObjectId::from_raw(reader.u32()?);
                let sample_id = reader.u32()?;
                let size = reader.u64()?;
                let length = reader.count()?;
                if length > MAX_GPA_RESULT_BYTES {
                    return Err(crate::error::Error::OutOfRange {
                        kind: "GPA session result bytes",
                        value: length as u64,
                        limit: MAX_GPA_RESULT_BYTES as u64,
                    });
                }
                Self::GpaSessionResults {
                    session,
                    sample_id,
                    size,
                    data: reader.slice(length)?.to_vec(),
                }
            }
            Self::BUILD_ACCELERATION_STRUCTURES => Self::BuildAccelerationStructures {
                builds: get_vec(reader, HostSerializedStructure::decode)?,
            },
            Self::COPY_ACCELERATION_STRUCTURE => Self::CopyAccelerationStructure {
                source: ObjectId::from_raw(reader.u32()?),
                destination: ObjectId::from_raw(reader.u32()?),
                mode: reader.u32()?,
            },
            Self::COPY_ACCELERATION_STRUCTURE_TO_MEMORY => {
                Self::CopyAccelerationStructureToMemory {
                    source: ObjectId::from_raw(reader.u32()?),
                    mode: reader.u32()?,
                    size: reader.u64()?,
                }
            }
            Self::COPY_MEMORY_TO_ACCELERATION_STRUCTURE => {
                Self::CopyMemoryToAccelerationStructure {
                    destination: ObjectId::from_raw(reader.u32()?),
                    mode: reader.u32()?,
                    data: get_bytes(reader)?,
                }
            }
            Self::BUILD_MICROMAPS => Self::BuildMicromaps {
                micromaps: get_vec(reader, HostSerializedStructure::decode)?,
            },
            Self::COPY_MICROMAP => Self::CopyMicromap {
                source: ObjectId::from_raw(reader.u32()?),
                destination: ObjectId::from_raw(reader.u32()?),
                mode: reader.u32()?,
            },
            Self::COPY_MICROMAP_TO_MEMORY => Self::CopyMicromapToMemory {
                source: ObjectId::from_raw(reader.u32()?),
                mode: reader.u32()?,
                size: reader.u64()?,
            },
            Self::COPY_MEMORY_TO_MICROMAP => Self::CopyMemoryToMicromap {
                destination: ObjectId::from_raw(reader.u32()?),
                mode: reader.u32()?,
                data: get_bytes(reader)?,
            },
            Self::WRITE_ACCELERATION_STRUCTURES_PROPERTIES => {
                Self::WriteAccelerationStructuresProperties {
                    structures: get_vec(reader, |reader| Ok(ObjectId::from_raw(reader.u32()?)))?,
                    query_type: reader.u32()?,
                    values: get_vec(reader, |reader| Ok(reader.u64()?))?,
                }
            }
            Self::WRITE_MICROMAPS_PROPERTIES => Self::WriteMicromapsProperties {
                micromaps: get_vec(reader, |reader| Ok(ObjectId::from_raw(reader.u32()?)))?,
                query_type: reader.u32()?,
                values: get_vec(reader, |reader| Ok(reader.u64()?))?,
            },
            Self::EXTERNAL_COMPUTE_QUEUE_DATA => {
                let queue = ObjectId::from_raw(reader.u32()?);
                let device_index = reader.u32()?;
                let length = reader.count()?;
                if length > crate::vulkan::external_compute::MAX_EXTERNAL_COMPUTE_QUEUE_DATA_BYTES {
                    return Err(crate::error::Error::OutOfRange {
                        kind: "external compute queue data bytes",
                        value: length as u64,
                        limit:
                            crate::vulkan::external_compute::MAX_EXTERNAL_COMPUTE_QUEUE_DATA_BYTES
                                as u64,
                    });
                }
                Self::ExternalComputeQueueData {
                    queue,
                    device_index,
                    data: reader.slice(length)?.to_vec(),
                }
            }
            Self::DEFERRED_OPERATION_CREATE => Self::DeferredOperationCreate {
                operation: ObjectId::from_raw(reader.u32()?),
            },
            Self::DEFERRED_OPERATION_DESTROY => Self::DeferredOperationDestroy {
                operation: ObjectId::from_raw(reader.u32()?),
            },
            Self::DEFERRED_OPERATION_SUBMIT => Self::DeferredOperationSubmit {
                operation: ObjectId::from_raw(reader.u32()?),
                kind: DeferredOperationKind::decode(reader)?,
                count: reader.u32()?,
            },
            Self::DEFERRED_OPERATION_MAX_CONCURRENCY => Self::DeferredOperationMaxConcurrency {
                operation: ObjectId::from_raw(reader.u32()?),
                concurrency: reader.u32()?,
            },
            Self::DEFERRED_OPERATION_JOIN => Self::DeferredOperationJoin {
                operation: ObjectId::from_raw(reader.u32()?),
                result: reader.i32()?,
            },
            Self::DEFERRED_OPERATION_RESULT => Self::DeferredOperationResult {
                operation: ObjectId::from_raw(reader.u32()?),
                result: reader.i32()?,
            },
            kind => {
                return Err(crate::error::Error::UnknownTag {
                    kind: "host event",
                    value: u32::from(kind),
                });
            }
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EventStates {
    pub sequence: u64,
    pub frame_index: u32,
    pub states: Vec<(ObjectId, bool)>,
}

impl EventStates {
    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u64(self.sequence);
        writer.u32(self.frame_index);
        put_vec(writer, &self.states, |writer, (event, signaled)| {
            writer.u32(event.raw());
            writer.bool(*signaled);
            Ok(())
        })?;
        Ok(())
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            sequence: reader.u64()?,
            frame_index: reader.u32()?,
            states: get_vec(reader, |reader| {
                Ok((ObjectId::from_raw(reader.u32()?), reader.bool()?))
            })?,
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct HostEvent {
    pub sequence: u64,
    pub frame_index: u32,
    pub kind: HostEventKind,
}

impl HostEvent {
    pub fn encode(&self, writer: &mut Writer) -> Result<()> {
        writer.u64(self.sequence);
        writer.u32(self.frame_index);
        self.kind.encode(writer)
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            sequence: reader.u64()?,
            frame_index: reader.u32()?,
            kind: HostEventKind::decode(reader)?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct QueryPoolReset {
    pub sequence: u64,
    pub pool: ObjectId,
    pub frame_index: u32,
    pub first: u32,
    pub count: u32,
}

impl QueryPoolReset {
    pub fn encode(&self, writer: &mut Writer) {
        writer.u64(self.sequence);
        writer.u32(self.pool.raw());
        writer.u32(self.frame_index);
        writer.u32(self.first);
        writer.u32(self.count);
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            sequence: reader.u64()?,
            pool: ObjectId::from_raw(reader.u32()?),
            frame_index: reader.u32()?,
            first: reader.u32()?,
            count: reader.u32()?,
        })
    }
}
