use lampas_core::binary::{Reader, Writer};
use lampas_core::{CallStack, CaptureEnvironment, ObjectId};
use lampas_format::Category;
use lampas_format::ChunkId;
use lampas_format::FormatVersion;
use lampas_format::ids;

use crate::codec::{get_vec, put_vec};
use crate::error::Result;
use crate::vulkan::Command;
use crate::vulkan::content::{ContentSamples, ContentSnapshot, ContentStage};
use crate::vulkan::layout::ImageLayout;
use crate::vulkan::{
    Acquire, CaptureInfo, DescriptorBindingContent, DescriptorSetContent, DeviceFaultEvent,
    DeviceInfo, DriverState, HostEvent, InstanceInfo, MemoryBinding, Object, PhysicalDeviceInfo,
    Present, PresentTimingEvent, QueueInfo, RecordingBegin, Submission,
};

#[derive(Clone, Copy, Debug)]
pub struct CommandRun {
    pub recording: u32,
    pub offset: u64,
    pub commands: u32,
}

impl CommandRun {
    pub fn encode(&self, writer: &mut Writer) {
        writer.u32(self.recording);
        writer.u64(self.offset);
        writer.u32(self.commands);
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            recording: reader.u32()?,
            offset: reader.u64()?,
            commands: reader.u32()?,
        })
    }
}

pub const COMMAND_BLOCK_TARGET_BYTES: usize = 256 << 10;

pub struct CommandBlockEncoder {
    writer: Writer,
    commands: usize,
    bytes: usize,
}

impl CommandBlockEncoder {
    pub const HEADER_BYTES: usize = 8;

    pub fn new(recording: u32) -> Self {
        Self::with_capacity(recording, 0)
    }

    pub fn with_capacity(recording: u32, capacity: usize) -> Self {
        let mut writer = Writer::with_capacity(capacity.max(Self::HEADER_BYTES));
        writer.u32(recording);
        writer.u32(0);
        Self {
            writer,
            commands: 0,
            bytes: 0,
        }
    }

    pub fn commands(&self) -> usize {
        self.commands
    }

    pub fn bytes(&self) -> usize {
        self.bytes
    }

    pub fn emit<R>(&mut self, write: impl FnOnce(&mut Writer) -> R) -> R {
        let marker = self.writer.len();
        self.writer.u32(0);
        let result = write(&mut self.writer);
        let length = self.writer.len() - marker - 4;
        let length = u32::try_from(length).expect("lampas command fits the capture format");
        self.writer
            .patch_u32(marker, length)
            .expect("lampas command length patch must succeed");
        self.bytes += length as usize;
        self.commands += 1;
        result
    }

    pub fn finish(mut self) -> Vec<u8> {
        let commands =
            u32::try_from(self.commands).expect("lampas command count fits the capture format");
        self.writer
            .patch_u32(4, commands)
            .expect("lampas command count patch must succeed");
        self.writer.finish()
    }
}

pub struct CommandBlockDecoder {
    data: Vec<u8>,
    position: usize,
    remaining: usize,
    recording: u32,
}

impl CommandBlockDecoder {
    pub fn new(data: Vec<u8>) -> Result<Self> {
        let mut reader = Reader::new(&data);
        let recording = reader.u32()?;
        let remaining = reader.count()?;
        let position = reader.position();
        Ok(Self {
            data,
            position,
            remaining,
            recording,
        })
    }

    pub fn recording(&self) -> u32 {
        self.recording
    }

    pub fn remaining(&self) -> usize {
        self.remaining
    }
}

impl Iterator for CommandBlockDecoder {
    type Item = Result<Command>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.remaining == 0 {
            return None;
        }
        self.remaining -= 1;
        let mut reader = Reader::new(&self.data[self.position..]);
        let result = (|| {
            let length = reader.count()?;
            let body = reader.slice(length)?;
            Command::decode(&mut Reader::new(body))
        })();
        self.position += reader.position();
        Some(result)
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        (self.remaining, Some(self.remaining))
    }
}

impl ExactSizeIterator for CommandBlockDecoder {}

pub struct CommandBlockScanner<'a> {
    data: &'a [u8],
    position: usize,
    remaining: usize,
}

impl<'a> CommandBlockScanner<'a> {
    pub fn new(data: &'a [u8]) -> Result<(Self, u32)> {
        let mut reader = Reader::new(data);
        let recording = reader.u32()?;
        let commands = reader.count()?;
        let position = reader.position();
        Ok((
            Self {
                data,
                position,
                remaining: commands,
            },
            recording,
        ))
    }

    pub fn entries(&self) -> usize {
        self.remaining
    }
}

impl<'a> Iterator for CommandBlockScanner<'a> {
    type Item = Result<&'a [u8]>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.remaining == 0 {
            return None;
        }
        self.remaining -= 1;
        let start = self.position;
        let mut reader = Reader::new(&self.data[start..]);
        let result: Result<&'a [u8]> = (|| {
            let length = reader.count()?;
            reader.slice(length)?;
            Ok(&self.data[start..start + reader.position()])
        })();
        match result {
            Ok(bytes) => {
                self.position += reader.position();
                Some(Ok(bytes))
            }
            Err(error) => {
                self.remaining = 0;
                Some(Err(error))
            }
        }
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        (self.remaining, Some(self.remaining))
    }
}

impl<'a> ExactSizeIterator for CommandBlockScanner<'a> {}

#[derive(Clone, Debug)]
pub enum Record {
    CaptureInfo(CaptureInfo),
    CaptureEnvironment(CaptureEnvironment),
    Instance(InstanceInfo),
    PhysicalDevice(PhysicalDeviceInfo),
    DriverState(DriverState),
    Device(DeviceInfo),
    Queue(QueueInfo),
    ObjectCreated {
        id: ObjectId,
        device: Option<u32>,
        name: String,
        object: Box<Object>,
    },
    ObjectDestroyed(ObjectId),
    ObjectNamed {
        id: ObjectId,
        name: String,
    },
    ObjectMemory {
        id: ObjectId,
        binding: MemoryBinding,
    },
    BufferAddress {
        buffer: ObjectId,
        address: u64,
    },
    ImageViewHandle(crate::vulkan::ImageViewHandle),
    ImageViewAddress(crate::vulkan::ImageViewAddress),
    CombinedImageSamplerIndex(crate::vulkan::CombinedImageSamplerIndex),
    InternalHandle(crate::vulkan::InternalHandle),
    DeviceFault(DeviceFaultEvent),
    Diagnostic(crate::DiagnosticMessage),
    ShaderInstrumentationValues(crate::vulkan::ShaderInstrumentationValues),
    PresentTiming(PresentTimingEvent),
    DescriptorSetSnapshot {
        set: ObjectId,
        sequence: u64,
        bindings: Vec<DescriptorBindingContent>,
    },
    DescriptorBufferSet {
        buffer: ObjectId,
        offset: u64,
        layout: ObjectId,
        sequence: u64,
        set: DescriptorSetContent,
    },
    ImageLayout(ImageLayout),
    LinearImageMemory(crate::vulkan::layout::LinearImageMemory),
    SparseImageMemory(crate::vulkan::SparseImageMemory),
    SparseBufferMemory(crate::vulkan::SparseBufferMemory),
    Content(ContentSnapshot),
    ContentHeader {
        resource: ObjectId,
        stage: ContentStage,
        frame: u32,
    },
    ContentSummary {
        resource: ObjectId,
        stage: ContentStage,
        frame: u32,
        bytes: u64,
        source_samples: u32,
        samples: ContentSamples,
    },
    ContentStats {
        frame: u32,
        stats: crate::ContentCaptureStats,
    },
    CommandBuffer {
        id: ObjectId,
        recording: u32,
        level: u32,
        begin: RecordingBegin,
    },
    CommandIndex {
        runs: Vec<CommandRun>,
    },
    Submit(Submission),
    Acquire(Acquire),
    Present(Present),
    HostEvent(HostEvent),
    EventStates(crate::vulkan::EventStates),
    QueryPoolReset(crate::vulkan::QueryPoolReset),
    FrameBegin(u32),
    FrameEnd(u32),
    FrameSemaphores {
        frame: u32,
        signaled: Vec<ObjectId>,
    },
    FrameTimeline {
        frame: u32,
        values: Vec<(ObjectId, u64)>,
    },
    SemaphoreExternal(crate::vulkan::SemaphoreExternal),
    QueryResult(crate::vulkan::query::QueryResult),
    QueryClock(crate::vulkan::query::QueryClock),
    ShaderGroupHandles {
        pipeline: ObjectId,
        first: u32,
        groups: u32,
        data: Vec<u8>,
    },
    AccelerationStructureBuilds {
        structure: ObjectId,
        builds: Vec<crate::vulkan::AccelerationStructureBuild>,
    },
    MicromapBuilds {
        micromap: ObjectId,
        builds: Vec<crate::vulkan::MicromapBuild>,
    },
    SparseBind(crate::vulkan::SparseBind),
    HostImage(crate::vulkan::HostImageEvent),
    HostDescriptor(crate::vulkan::HostDescriptorWrite),
    HostBorderColor(crate::vulkan::CustomBorderColorEvent),
    HostWrite(crate::vulkan::HostWrite),
    Indirect2Layout {
        recording: u32,
        command: u32,
        dispatch: crate::vulkan::Indirect2Dispatch,
    },
    IndirectAccelerationLayout {
        recording: u32,
        command: u32,
        layout: crate::vulkan::ExecutionLayout,
    },
    ReplayBlocker(String),
    CaptureOverhead(crate::vulkan::CaptureOverhead),
    Warning(String),
    CallStack {
        id: u32,
        stack: CallStack,
    },
    ResourceStack {
        resource: ObjectId,
        stack: u32,
    },
    CommandStack {
        recording: u32,
        command: u32,
        stack: u32,
    },
}

impl Record {
    pub fn chunk_id(&self) -> ChunkId {
        match self {
            Self::CaptureInfo(_) => ids::CAPTURE_INFO,
            Self::CaptureEnvironment(_) => ids::CAPTURE_ENVIRONMENT,
            Self::Instance(_) => ids::INSTANCE,
            Self::PhysicalDevice(_) => ids::PHYSICAL_DEVICE,
            Self::DriverState(_) => ids::DRIVER_STATE,
            Self::Device(_) => ids::DEVICE,
            Self::Queue(_) => ids::QUEUE,
            Self::ObjectCreated { .. } => ids::OBJECT_CREATED,
            Self::ObjectDestroyed(_) => ids::OBJECT_DESTROYED,
            Self::ObjectNamed { .. } => ids::OBJECT_NAMED,
            Self::ObjectMemory { .. } => ids::OBJECT_MEMORY,
            Self::BufferAddress { .. } => ids::BUFFER_ADDRESS,
            Self::ImageViewHandle(_) => ids::IMAGE_VIEW_HANDLE,
            Self::ImageViewAddress(_) => ids::IMAGE_VIEW_ADDRESS,
            Self::CombinedImageSamplerIndex(_) => ids::COMBINED_IMAGE_SAMPLER_INDEX,
            Self::InternalHandle(_) => ids::INTERNAL_HANDLE,
            Self::DeviceFault(_) => ids::DEVICE_FAULT,
            Self::Diagnostic(_) => ids::DIAGNOSTIC,
            Self::ShaderInstrumentationValues(_) => ids::SHADER_INSTRUMENTATION_VALUES,
            Self::PresentTiming(_) => ids::PRESENT_TIMING,
            Self::DescriptorSetSnapshot { .. } => ids::DESCRIPTOR_WRITE,
            Self::DescriptorBufferSet { .. } => ids::DESCRIPTOR_BUFFER_SET,
            Self::ImageLayout(_) => ids::IMAGE_STATE,
            Self::LinearImageMemory(_) => ids::IMAGE_MEMORY,
            Self::SparseImageMemory(_) => ids::SPARSE_IMAGE_MEMORY,
            Self::SparseBufferMemory(_) => ids::SPARSE_BUFFER_MEMORY,
            Self::Content(_) => ids::CONTENT,
            Self::ContentHeader { .. } => ids::CONTENT_HEADER,
            Self::ContentSummary { .. } => ids::CONTENT_SUMMARY,
            Self::ContentStats { .. } => ids::CONTENT_STATS,
            Self::CommandBuffer { .. } => ids::COMMAND_BUFFER,
            Self::CommandIndex { .. } => ids::COMMAND_INDEX,
            Self::Submit(_) => ids::SUBMIT,
            Self::Acquire(_) => ids::ACQUIRE,
            Self::Present(_) => ids::PRESENT,
            Self::HostEvent(_) => ids::HOST_EVENT,
            Self::EventStates(_) => ids::EVENT_STATES,
            Self::QueryPoolReset(_) => ids::QUERY_POOL_RESET,
            Self::FrameBegin(_) => ids::FRAME_BEGIN,
            Self::FrameEnd(_) => ids::FRAME_END,
            Self::FrameSemaphores { .. } => ids::FRAME_SEMAPHORES,
            Self::FrameTimeline { .. } => ids::FRAME_TIMELINE,
            Self::SemaphoreExternal(_) => ids::SEMAPHORE_EXTERNAL,
            Self::QueryResult(_) => ids::QUERY_RESULT,
            Self::QueryClock(_) => ids::QUERY_CLOCK,
            Self::ShaderGroupHandles { .. } => ids::SHADER_GROUP_HANDLES,
            Self::AccelerationStructureBuilds { .. } => ids::ACCELERATION_STRUCTURE_BUILDS,
            Self::MicromapBuilds { .. } => ids::MICROMAP_BUILDS,
            Self::SparseBind(_) => ids::SPARSE_BIND,
            Self::HostImage(_) => ids::HOST_IMAGE,
            Self::HostDescriptor(_) => ids::HOST_DESCRIPTOR,
            Self::HostBorderColor(_) => ids::HOST_BORDER_COLOR,
            Self::HostWrite(_) => ids::HOST_WRITE,
            Self::Indirect2Layout { .. } => ids::INDIRECT2_LAYOUT,
            Self::IndirectAccelerationLayout { .. } => ids::INDIRECT_ACCELERATION_LAYOUT,
            Self::ReplayBlocker(_) => ids::REPLAY_BLOCKER,
            Self::CaptureOverhead(_) => ids::CAPTURE_OVERHEAD,
            Self::Warning(_) => ids::WARNING,
            Self::CallStack { .. } => ids::CALL_STACK,
            Self::ResourceStack { .. } => ids::RESOURCE_STACK,
            Self::CommandStack { .. } => ids::COMMAND_STACK,
        }
    }

    pub fn category(&self) -> Category {
        match self {
            Self::CommandBuffer { .. } | Self::CommandIndex { .. } => Category::Command,
            Self::Content(snapshot) => snapshot.content.category(),
            _ => Category::Metadata,
        }
    }

    pub fn encode(&self) -> Result<Vec<u8>> {
        let mut writer = Writer::new();
        match self {
            Self::CaptureInfo(info) => info.encode(&mut writer)?,
            Self::CaptureEnvironment(environment) => environment.encode(&mut writer)?,
            Self::Instance(info) => info.encode(&mut writer)?,
            Self::PhysicalDevice(info) => info.encode(&mut writer)?,
            Self::DriverState(state) => state.encode(&mut writer)?,
            Self::Device(info) => info.encode(&mut writer)?,
            Self::Queue(info) => info.encode(&mut writer)?,
            Self::ObjectCreated {
                id,
                device,
                name,
                object,
            } => {
                writer.u32(id.raw());
                crate::codec::put_option_u32(&mut writer, *device);
                writer.string(name)?;
                object.encode(&mut writer)?;
            }
            Self::ObjectDestroyed(id) => writer.u32(id.raw()),
            Self::ObjectNamed { id, name } => {
                writer.u32(id.raw());
                writer.string(name)?;
            }
            Self::ObjectMemory { id, binding } => {
                writer.u32(id.raw());
                binding.encode(&mut writer);
            }
            Self::BufferAddress { buffer, address } => {
                writer.u32(buffer.raw());
                writer.u64(*address);
            }
            Self::ImageViewHandle(handle) => handle.encode(&mut writer),
            Self::ImageViewAddress(address) => address.encode(&mut writer),
            Self::CombinedImageSamplerIndex(index) => index.encode(&mut writer),
            Self::InternalHandle(handle) => handle.encode(&mut writer)?,
            Self::DeviceFault(fault) => fault.encode(&mut writer)?,
            Self::Diagnostic(message) => message.encode(&mut writer)?,
            Self::ShaderInstrumentationValues(values) => values.encode(&mut writer)?,
            Self::PresentTiming(timing) => timing.encode(&mut writer)?,
            Self::DescriptorSetSnapshot {
                set,
                sequence,
                bindings,
            } => {
                writer.u32(set.raw());
                writer.u64(*sequence);
                put_vec(&mut writer, bindings, |writer, binding| {
                    binding.encode(writer)
                })?;
            }
            Self::DescriptorBufferSet {
                buffer,
                offset,
                layout,
                sequence,
                set,
            } => {
                writer.u32(buffer.raw());
                writer.u64(*offset);
                writer.u32(layout.raw());
                writer.u64(*sequence);
                set.encode(&mut writer)?;
            }
            Self::ImageLayout(layout) => layout.encode(&mut writer)?,
            Self::LinearImageMemory(memory) => memory.encode(&mut writer)?,
            Self::SparseImageMemory(memory) => memory.encode(&mut writer)?,
            Self::SparseBufferMemory(memory) => memory.encode(&mut writer),
            Self::Content(content) => content.encode_into(&mut writer)?,
            Self::ContentHeader {
                resource,
                stage,
                frame,
            } => {
                writer.u32(resource.raw());
                writer.u32(*frame);
                stage.encode(&mut writer);
            }
            Self::ContentSummary {
                resource,
                stage,
                frame,
                bytes,
                source_samples,
                samples,
            } => {
                writer.u32(resource.raw());
                writer.u32(*frame);
                stage.encode(&mut writer);
                writer.u64(*bytes);
                writer.u32(*source_samples);
                samples.encode(&mut writer);
            }
            Self::ContentStats { frame, stats } => {
                writer.u32(*frame);
                stats.encode(&mut writer);
            }
            Self::CommandBuffer {
                id,
                recording,
                level,
                begin,
            } => {
                writer.u32(id.raw());
                writer.u32(*recording);
                writer.u32(*level);
                begin.encode(&mut writer)?;
            }
            Self::CommandIndex { runs } => {
                put_vec(&mut writer, runs, |writer, run| {
                    run.encode(writer);
                    Ok(())
                })?;
            }
            Self::Submit(submission) => submission.encode(&mut writer)?,
            Self::Acquire(acquire) => acquire.encode(&mut writer)?,
            Self::Present(present) => present.encode(&mut writer)?,
            Self::HostEvent(event) => event.encode(&mut writer)?,
            Self::EventStates(states) => states.encode(&mut writer)?,
            Self::QueryPoolReset(reset) => reset.encode(&mut writer),
            Self::FrameBegin(index) | Self::FrameEnd(index) => writer.u32(*index),
            Self::FrameSemaphores { frame, signaled } => {
                writer.u32(*frame);
                put_vec(&mut writer, signaled, |writer, semaphore| {
                    writer.u32(semaphore.raw());
                    Ok(())
                })?;
            }
            Self::FrameTimeline { frame, values } => {
                writer.u32(*frame);
                put_vec(&mut writer, values, |writer, (semaphore, value)| {
                    writer.u32(semaphore.raw());
                    writer.u64(*value);
                    Ok(())
                })?;
            }
            Self::SemaphoreExternal(external) => external.encode(&mut writer),
            Self::QueryResult(result) => result.encode(&mut writer)?,
            Self::QueryClock(clock) => clock.encode(&mut writer)?,
            Self::ShaderGroupHandles {
                pipeline,
                first,
                groups,
                data,
            } => {
                writer.u32(pipeline.raw());
                writer.u32(*first);
                writer.u32(*groups);
                writer.count(data.len())?;
                writer.bytes(data);
            }
            Self::AccelerationStructureBuilds { structure, builds } => {
                writer.u32(structure.raw());
                put_vec(&mut writer, builds, crate::vulkan::command::put_build)?;
            }
            Self::MicromapBuilds { micromap, builds } => {
                writer.u32(micromap.raw());
                put_vec(
                    &mut writer,
                    builds,
                    crate::vulkan::command::put_micromap_build,
                )?;
            }
            Self::SparseBind(bind) => bind.encode(&mut writer)?,
            Self::HostImage(event) => event.encode(&mut writer)?,
            Self::HostDescriptor(event) => event.encode(&mut writer)?,
            Self::HostBorderColor(event) => event.encode(&mut writer)?,
            Self::HostWrite(write) => write.encode(&mut writer)?,
            Self::Indirect2Layout {
                recording,
                command,
                dispatch,
            } => {
                writer.u32(*recording);
                writer.u32(*command);
                crate::vulkan::command::put_indirect2(&mut writer, dispatch);
            }
            Self::IndirectAccelerationLayout {
                recording,
                command,
                layout,
            } => {
                writer.u32(*recording);
                writer.u32(*command);
                crate::vulkan::acceleration::put_indirect_acceleration_layout(&mut writer, layout)?;
            }
            Self::ReplayBlocker(reason) => writer.string(reason)?,
            Self::CaptureOverhead(overhead) => overhead.encode(&mut writer),
            Self::Warning(message) => writer.string(message)?,
            Self::CallStack { id, stack } => {
                writer.u32(*id);
                stack.encode(&mut writer)?;
            }
            Self::ResourceStack { resource, stack } => {
                writer.u32(resource.raw());
                writer.u32(*stack);
            }
            Self::CommandStack {
                recording,
                command,
                stack,
            } => {
                writer.u32(*recording);
                writer.u32(*command);
                writer.u32(*stack);
            }
        }
        Ok(writer.finish())
    }

    pub fn decode(id: ChunkId, data: &[u8]) -> Result<Self> {
        Self::decode_versioned(id, data, FormatVersion::LATEST)
    }

    pub fn decode_versioned(id: ChunkId, data: &[u8], version: FormatVersion) -> Result<Self> {
        let mut reader = Reader::new(data);
        let record = if id == ids::CAPTURE_INFO {
            Self::CaptureInfo(CaptureInfo::decode(&mut reader)?)
        } else if id == ids::CAPTURE_ENVIRONMENT {
            Self::CaptureEnvironment(CaptureEnvironment::decode(&mut reader)?)
        } else if id == ids::INSTANCE {
            Self::Instance(InstanceInfo::decode(&mut reader)?)
        } else if id == ids::PHYSICAL_DEVICE {
            Self::PhysicalDevice(PhysicalDeviceInfo::decode(&mut reader, version)?)
        } else if id == ids::DRIVER_STATE {
            Self::DriverState(DriverState::decode(&mut reader)?)
        } else if id == ids::DEVICE {
            Self::Device(DeviceInfo::decode(&mut reader)?)
        } else if id == ids::QUEUE {
            Self::Queue(QueueInfo::decode(&mut reader)?)
        } else if id == ids::OBJECT_CREATED {
            Self::ObjectCreated {
                id: ObjectId::from_raw(reader.u32()?),
                device: crate::codec::get_option_u32(&mut reader)?,
                name: reader.string()?,
                object: Box::new(Object::decode(&mut reader)?),
            }
        } else if id == ids::OBJECT_DESTROYED {
            Self::ObjectDestroyed(ObjectId::from_raw(reader.u32()?))
        } else if id == ids::OBJECT_NAMED {
            Self::ObjectNamed {
                id: ObjectId::from_raw(reader.u32()?),
                name: reader.string()?,
            }
        } else if id == ids::OBJECT_MEMORY {
            Self::ObjectMemory {
                id: ObjectId::from_raw(reader.u32()?),
                binding: MemoryBinding::decode(&mut reader)?,
            }
        } else if id == ids::BUFFER_ADDRESS {
            Self::BufferAddress {
                buffer: ObjectId::from_raw(reader.u32()?),
                address: reader.u64()?,
            }
        } else if id == ids::IMAGE_VIEW_HANDLE {
            Self::ImageViewHandle(crate::vulkan::ImageViewHandle::decode(&mut reader)?)
        } else if id == ids::IMAGE_VIEW_ADDRESS {
            Self::ImageViewAddress(crate::vulkan::ImageViewAddress::decode(&mut reader)?)
        } else if id == ids::COMBINED_IMAGE_SAMPLER_INDEX {
            Self::CombinedImageSamplerIndex(crate::vulkan::CombinedImageSamplerIndex::decode(
                &mut reader,
            )?)
        } else if id == ids::INTERNAL_HANDLE {
            Self::InternalHandle(crate::vulkan::InternalHandle::decode(&mut reader)?)
        } else if id == ids::DEVICE_FAULT {
            Self::DeviceFault(DeviceFaultEvent::decode(&mut reader)?)
        } else if id == ids::DIAGNOSTIC {
            Self::Diagnostic(crate::DiagnosticMessage::decode(&mut reader)?)
        } else if id == ids::SHADER_INSTRUMENTATION_VALUES {
            Self::ShaderInstrumentationValues(crate::vulkan::ShaderInstrumentationValues::decode(
                &mut reader,
            )?)
        } else if id == ids::PRESENT_TIMING {
            Self::PresentTiming(PresentTimingEvent::decode(&mut reader)?)
        } else if id == ids::DESCRIPTOR_WRITE {
            Self::DescriptorSetSnapshot {
                set: ObjectId::from_raw(reader.u32()?),
                sequence: reader.u64()?,
                bindings: get_vec(&mut reader, DescriptorBindingContent::decode)?,
            }
        } else if id == ids::DESCRIPTOR_BUFFER_SET {
            Self::DescriptorBufferSet {
                buffer: ObjectId::from_raw(reader.u32()?),
                offset: reader.u64()?,
                layout: ObjectId::from_raw(reader.u32()?),
                sequence: reader.u64()?,
                set: DescriptorSetContent::decode(&mut reader)?,
            }
        } else if id == ids::IMAGE_STATE {
            Self::ImageLayout(ImageLayout::decode(&mut reader)?)
        } else if id == ids::IMAGE_MEMORY {
            Self::LinearImageMemory(crate::vulkan::layout::LinearImageMemory::decode(
                &mut reader,
            )?)
        } else if id == ids::SPARSE_IMAGE_MEMORY {
            Self::SparseImageMemory(crate::vulkan::SparseImageMemory::decode(&mut reader)?)
        } else if id == ids::SPARSE_BUFFER_MEMORY {
            Self::SparseBufferMemory(crate::vulkan::SparseBufferMemory::decode(&mut reader)?)
        } else if id == ids::CONTENT {
            Self::Content(ContentSnapshot::decode(&mut reader)?)
        } else if id == ids::CONTENT_HEADER {
            Self::ContentHeader {
                resource: ObjectId::from_raw(reader.u32()?),
                frame: reader.u32()?,
                stage: ContentStage::decode(&mut reader)?,
            }
        } else if id == ids::CONTENT_SUMMARY {
            let resource = ObjectId::from_raw(reader.u32()?);
            let frame = reader.u32()?;
            let stage = ContentStage::decode(&mut reader)?;
            let bytes = reader.u64()?;
            let source_samples = reader.u32()?;
            Self::ContentSummary {
                resource,
                stage,
                frame,
                bytes,
                source_samples,
                samples: ContentSamples::decode(&mut reader, source_samples)?,
            }
        } else if id == ids::CONTENT_STATS {
            Self::ContentStats {
                frame: reader.u32()?,
                stats: crate::ContentCaptureStats::decode(&mut reader)?,
            }
        } else if id == ids::COMMAND_BUFFER {
            Self::CommandBuffer {
                id: ObjectId::from_raw(reader.u32()?),
                recording: reader.u32()?,
                level: reader.u32()?,
                begin: RecordingBegin::decode(&mut reader)?,
            }
        } else if id == ids::COMMAND_INDEX {
            Self::CommandIndex {
                runs: get_vec(&mut reader, CommandRun::decode)?,
            }
        } else if id == ids::SUBMIT {
            Self::Submit(Submission::decode(&mut reader)?)
        } else if id == ids::ACQUIRE {
            Self::Acquire(Acquire::decode(&mut reader)?)
        } else if id == ids::PRESENT {
            Self::Present(Present::decode(&mut reader)?)
        } else if id == ids::HOST_EVENT {
            Self::HostEvent(HostEvent::decode(&mut reader)?)
        } else if id == ids::EVENT_STATES {
            Self::EventStates(crate::vulkan::EventStates::decode(&mut reader)?)
        } else if id == ids::QUERY_POOL_RESET {
            Self::QueryPoolReset(crate::vulkan::QueryPoolReset::decode(&mut reader)?)
        } else if id == ids::FRAME_BEGIN {
            Self::FrameBegin(reader.u32()?)
        } else if id == ids::FRAME_END {
            Self::FrameEnd(reader.u32()?)
        } else if id == ids::FRAME_SEMAPHORES {
            Self::FrameSemaphores {
                frame: reader.u32()?,
                signaled: get_vec(&mut reader, |reader| Ok(ObjectId::from_raw(reader.u32()?)))?,
            }
        } else if id == ids::FRAME_TIMELINE {
            Self::FrameTimeline {
                frame: reader.u32()?,
                values: get_vec(&mut reader, |reader| {
                    Ok((ObjectId::from_raw(reader.u32()?), reader.u64()?))
                })?,
            }
        } else if id == ids::SEMAPHORE_EXTERNAL {
            Self::SemaphoreExternal(crate::vulkan::SemaphoreExternal::decode(&mut reader)?)
        } else if id == ids::QUERY_RESULT {
            Self::QueryResult(crate::vulkan::query::QueryResult::decode(&mut reader)?)
        } else if id == ids::QUERY_CLOCK {
            Self::QueryClock(crate::vulkan::query::QueryClock::decode(&mut reader)?)
        } else if id == ids::SHADER_GROUP_HANDLES {
            Self::ShaderGroupHandles {
                pipeline: ObjectId::from_raw(reader.u32()?),
                first: reader.u32()?,
                groups: reader.u32()?,
                data: reader.bytes()?,
            }
        } else if id == ids::ACCELERATION_STRUCTURE_BUILDS {
            Self::AccelerationStructureBuilds {
                structure: ObjectId::from_raw(reader.u32()?),
                builds: get_vec(&mut reader, crate::vulkan::command::get_build)?,
            }
        } else if id == ids::MICROMAP_BUILDS {
            Self::MicromapBuilds {
                micromap: ObjectId::from_raw(reader.u32()?),
                builds: get_vec(&mut reader, crate::vulkan::command::get_micromap_build)?,
            }
        } else if id == ids::SPARSE_BIND {
            Self::SparseBind(crate::vulkan::SparseBind::decode(&mut reader)?)
        } else if id == ids::HOST_IMAGE {
            Self::HostImage(crate::vulkan::HostImageEvent::decode(&mut reader)?)
        } else if id == ids::HOST_DESCRIPTOR {
            Self::HostDescriptor(crate::vulkan::HostDescriptorWrite::decode(&mut reader)?)
        } else if id == ids::HOST_BORDER_COLOR {
            Self::HostBorderColor(crate::vulkan::CustomBorderColorEvent::decode(&mut reader)?)
        } else if id == ids::HOST_WRITE {
            Self::HostWrite(crate::vulkan::HostWrite::decode(&mut reader)?)
        } else if id == ids::INDIRECT2_LAYOUT {
            Self::Indirect2Layout {
                recording: reader.u32()?,
                command: reader.u32()?,
                dispatch: crate::vulkan::command::get_indirect2(&mut reader)?,
            }
        } else if id == ids::INDIRECT_ACCELERATION_LAYOUT {
            Self::IndirectAccelerationLayout {
                recording: reader.u32()?,
                command: reader.u32()?,
                layout: crate::vulkan::acceleration::get_indirect_acceleration_layout(&mut reader)?,
            }
        } else if id == ids::REPLAY_BLOCKER {
            Self::ReplayBlocker(reader.string()?)
        } else if id == ids::CAPTURE_OVERHEAD {
            Self::CaptureOverhead(crate::vulkan::CaptureOverhead::decode(&mut reader)?)
        } else if id == ids::WARNING {
            Self::Warning(reader.string()?)
        } else if id == ids::CALL_STACK {
            Self::CallStack {
                id: reader.u32()?,
                stack: CallStack::decode(&mut reader)?,
            }
        } else if id == ids::RESOURCE_STACK {
            Self::ResourceStack {
                resource: ObjectId::from_raw(reader.u32()?),
                stack: reader.u32()?,
            }
        } else if id == ids::COMMAND_STACK {
            Self::CommandStack {
                recording: reader.u32()?,
                command: reader.u32()?,
                stack: reader.u32()?,
            }
        } else {
            return Err(crate::error::Error::UnknownChunk(id));
        };
        reader.finish()?;
        Ok(record)
    }
}
