use lampas_core::ObjectId;
use lampas_model::direct3d as md;

use super::trace::{self as d3d_trace, ShaderBinding};
use crate::file::Error;

fn windows_error(message: impl Into<String>) -> Error {
    Error::Windows(message.into())
}

const DXGI_FORMAT_R16_UINT: u32 = 87;
const DXGI_FORMAT_R32_UINT: u32 = 42;

#[derive(Clone, Debug)]
pub struct MeshExtraction {
    pub plan: MeshPlan,
    pub bytes: Vec<u8>,
}

#[derive(Clone, Debug)]
pub struct MeshPlan {
    pub event: u32,
    pub pipeline: ObjectId,
    pub root_signature: ObjectId,
    pub root_parameter: u32,
    pub vertex_count: u32,
    pub instance_count: u32,
    pub vertex_base: u32,
    pub instance_base: u32,
    pub indexed: bool,
    pub base_vertex: i32,
    pub first_index: u32,
    pub first_vertex: u32,
    pub topology: u32,
    pub span: u32,
    pub index_bytes: Vec<u8>,
    pub index_format16: bool,
    pub strip_cut: u32,
    pub instrumented: lampas_shader::dxil::meshout::InstrumentedOutput,
    pub bytecode: Vec<u8>,
    pub buffer_bytes: u64,
}

#[derive(Clone, Debug)]
pub struct DrawScan {
    pub indexed: bool,
    pub vertex_count: u32,
    pub instance_count: u32,
    pub first_vertex: u32,
    pub first_index: u32,
    pub base_vertex: i32,
    pub start_instance: u32,
    pub topology: u32,
    pub index_view: Option<md::IndexBufferView>,
}

pub fn scan_draw(
    capture: &crate::file::Capture,
    frame: u32,
    event: u32,
) -> Result<DrawScan, Error> {
    let frame_entry = capture.check_replayable(frame)?;
    if event == 0 {
        return Err(windows_error(
            "Direct3D 12 mesh capture event ids start at 1",
        ));
    }
    let commands: Vec<&md::Command> = frame_entry.commands().collect();
    let index = usize::try_from(event - 1)
        .ok()
        .filter(|index| *index < commands.len())
        .ok_or_else(|| windows_error(format!("Direct3D 12 frame {frame} has no event {event}")))?;
    let command = commands[index];
    let mut topology = 0u32;
    let mut index_view = None;
    for command in &commands[..index] {
        match command {
            md::Command::IASetPrimitiveTopology { topology: value } => topology = *value,
            md::Command::IASetIndexBuffer { view } => index_view = Some(*view),
            md::Command::ClearState { .. } => {
                topology = 0;
                index_view = None;
            }
            _ => {}
        }
    }
    match command {
        md::Command::DrawInstanced {
            vertex_count_per_instance,
            instance_count,
            start_vertex_location,
            start_instance_location,
        } => Ok(DrawScan {
            indexed: false,
            vertex_count: *vertex_count_per_instance,
            instance_count: (*instance_count).max(1),
            first_vertex: *start_vertex_location,
            first_index: 0,
            base_vertex: 0,
            start_instance: *start_instance_location,
            topology,
            index_view: None,
        }),
        md::Command::DrawIndexedInstanced {
            index_count_per_instance,
            instance_count,
            start_index_location,
            base_vertex_location,
            start_instance_location,
        } => Ok(DrawScan {
            indexed: true,
            vertex_count: *index_count_per_instance,
            instance_count: (*instance_count).max(1),
            first_vertex: 0,
            first_index: *start_index_location,
            base_vertex: *base_vertex_location,
            start_instance: *start_instance_location,
            topology,
            index_view,
        }),
        md::Command::ExecuteIndirect { .. } => Err(windows_error(format!(
            "Direct3D 12 mesh capture of indirect event {event} is not supported; capture a direct draw"
        ))),
        _ => Err(windows_error(format!(
            "Direct3D 12 mesh capture requires a draw event, but event {event} is not a draw"
        ))),
    }
}

fn scan_mesh_binding(
    capture: &crate::file::Capture,
    commands: &[&md::Command],
    index: usize,
) -> Result<(ObjectId, ObjectId), Error> {
    match d3d_trace::scan_binding(
        capture,
        commands,
        index,
        lampas_shader::trace::TraceStage::Vertex,
    )? {
        ShaderBinding::Pipeline {
            pipeline,
            root_signature,
        } => Ok((pipeline, root_signature)),
        ShaderBinding::GenericProgram { .. } => Err(windows_error(
            "Direct3D 12 mesh capture does not support generic programs; capture a pipeline-state draw",
        )),
    }
}

fn index_stream(
    bytes: &[u8],
    format: u32,
    first_index: u32,
    count: u32,
) -> Result<Vec<u32>, Error> {
    let width = match format {
        DXGI_FORMAT_R16_UINT => 2usize,
        DXGI_FORMAT_R32_UINT => 4usize,
        other => {
            return Err(windows_error(format!(
                "Direct3D 12 mesh capture cannot decode index buffer format {other}"
            )));
        }
    };
    let mut stream = Vec::with_capacity(count as usize);
    for ordinal in 0..count {
        let start = (first_index as usize)
            .saturating_add(ordinal as usize)
            .saturating_mul(width);
        let Some(bytes) = bytes.get(start..start + width) else {
            return Err(windows_error(
                "Direct3D 12 index buffer view ends before the draw indices complete",
            ));
        };
        let value = match width {
            2 => u32::from(u16::from_le_bytes(bytes.try_into().expect("two bytes"))),
            _ => u32::from_le_bytes(bytes.try_into().expect("four bytes")),
        };
        stream.push(value);
    }
    Ok(stream)
}

pub fn plan_mesh_capture(
    capture: &crate::file::Capture,
    frame: u32,
    event: u32,
    validate_ir: bool,
    scan: &DrawScan,
    index_bytes: &[u8],
    index_format: u32,
) -> Result<MeshPlan, Error> {
    if scan.vertex_count == 0 {
        return Err(windows_error(format!(
            "Direct3D 12 mesh capture of event {event} has no vertices"
        )));
    }
    let frame_entry = capture.check_replayable(frame)?;
    let commands: Vec<&md::Command> = frame_entry.commands().collect();
    let index = usize::try_from(event - 1)
        .ok()
        .filter(|index| *index < commands.len())
        .ok_or_else(|| windows_error(format!("Direct3D 12 frame {frame} has no event {event}")))?;
    let (pipeline, root_signature) = scan_mesh_binding(capture, &commands, index)?;
    let description = capture
        .pipelines
        .get(&pipeline)
        .ok_or(Error::MissingPipeline {
            pipeline: pipeline.raw(),
        })?;
    let md::PipelineDesc::Graphics(graphics) = description else {
        return Err(windows_error(format!(
            "Direct3D 12 mesh capture of event {event} requires a graphics pipeline"
        )));
    };
    if graphics.vs.is_empty() {
        return Err(windows_error(format!(
            "Direct3D 12 pipeline {} has no vertex shader for mesh capture",
            pipeline.raw()
        )));
    }
    if !graphics.ds.is_empty() || !graphics.hs.is_empty() || !graphics.gs.is_empty() {
        return Err(windows_error(
            "Direct3D 12 mesh capture of tessellation or geometry pipelines is not supported; capture a vertex-only pipeline",
        ));
    }
    if !lampas_shader::dxil::is_dxil_container(&graphics.vs) {
        return Err(windows_error(format!(
            "Direct3D 12 pipeline {} uses DXBC shader model 5 vertex bytecode, which mesh capture cannot instrument",
            pipeline.raw()
        )));
    }
    let root = capture
        .root_signatures
        .get(&root_signature)
        .ok_or(Error::MissingRootSignature {
            root_signature: root_signature.raw(),
        })?;
    if root.library.is_some() {
        return Err(windows_error(format!(
            "Direct3D 12 root signature {} is created from a library and cannot be extended for mesh capture",
            root_signature.raw()
        )));
    }
    let (root_parameter, occupied) = d3d_trace::inspect_root_signature(&root.blob)?;
    let strip_cut = graphics.ib_strip_cut_value;

    let stream = if scan.indexed {
        index_stream(
            index_bytes,
            index_format,
            scan.first_index,
            scan.vertex_count,
        )?
    } else {
        (0..scan.vertex_count).collect()
    };
    let cut_value = if scan.indexed && strip_cut != 0 {
        match index_format {
            DXGI_FORMAT_R16_UINT => Some(0xffffu32),
            DXGI_FORMAT_R32_UINT => Some(u32::MAX),
            _ => None,
        }
    } else {
        None
    };
    let adjusted: Vec<u32> = if scan.indexed {
        stream
            .iter()
            .filter(|raw| Some(**raw) != cut_value)
            .map(|raw| raw.wrapping_add(scan.base_vertex as u32))
            .collect()
    } else {
        stream
            .iter()
            .map(|raw| raw.wrapping_add(scan.first_vertex))
            .collect()
    };
    let low = adjusted.iter().copied().min().unwrap_or(0);
    let high = adjusted.iter().copied().max().unwrap_or(0);
    let span = high.wrapping_sub(low).wrapping_add(1);
    if span == 0 {
        return Err(windows_error(
            "Direct3D 12 mesh capture found an empty vertex range",
        ));
    }
    let total = u64::from(span) * u64::from(scan.instance_count);
    if total > (1u64 << 31) {
        return Err(windows_error(
            "Direct3D 12 mesh capture invocation count exceeds memory bounds",
        ));
    }
    let vertex_base = low;
    let ir = super::dxc::disassemble_ir(&graphics.vs).map_err(windows_error)?;
    let mapping = lampas_shader::dxil::meshout::OutputMapping {
        span,
        vertex_base,
        instance_base: scan.start_instance,
    };
    let instrumented = lampas_shader::dxil::meshout::instrument_output(&ir, mapping, occupied)
        .map_err(|error| {
            windows_error(format!("Direct3D 12 mesh capture instrumentation: {error}"))
        })?;
    let bytecode = super::dxc::assemble_container(&instrumented.ir).map_err(windows_error)?;
    let _ = validate_ir;
    let stride = u64::from(instrumented.output.stride.max(16));
    let buffer_bytes = total
        .checked_mul(stride)
        .and_then(|bytes| bytes.checked_add(256))
        .ok_or_else(|| windows_error("Direct3D 12 mesh capture buffer size overflow"))?;
    Ok(MeshPlan {
        event,
        pipeline,
        root_signature,
        root_parameter,
        vertex_count: scan.vertex_count,
        instance_count: scan.instance_count,
        vertex_base,
        instance_base: scan.start_instance,
        indexed: scan.indexed,
        base_vertex: scan.base_vertex,
        first_index: scan.first_index,
        first_vertex: scan.first_vertex,
        topology: scan.topology,
        span,
        index_bytes: index_bytes.to_vec(),
        index_format16: index_format == DXGI_FORMAT_R16_UINT,
        strip_cut,
        instrumented,
        bytecode,
        buffer_bytes,
    })
}

#[derive(Clone, Copy, Debug)]
pub struct IndirectDispatchScan {
    pub max_command_count: u32,
    pub argument_buffer: ObjectId,
    pub argument_buffer_offset: u64,
    pub count_buffer: Option<ObjectId>,
    pub count_buffer_offset: u64,
    pub dispatch_mesh_offset: u32,
    pub byte_stride: u32,
}

#[derive(Clone, Copy, Debug)]
pub enum MeshShaderDispatch {
    Direct { dims: [u32; 3] },
    Indirect(IndirectDispatchScan),
}

#[derive(Clone, Debug)]
pub struct MeshShaderScan {
    pub dispatch: MeshShaderDispatch,
}

fn indirect_dispatch_scan(
    capture: &crate::file::Capture,
    command: &md::Command,
) -> Result<IndirectDispatchScan, Error> {
    let md::Command::ExecuteIndirect {
        command_signature,
        max_command_count,
        argument_buffer,
        argument_buffer_offset,
        count_buffer,
        count_buffer_offset,
    } = command
    else {
        return Err(windows_error(
            "Direct3D 12 indirect mesh scan requires an ExecuteIndirect command".to_owned(),
        ));
    };
    let signature = capture.command_signatures.get(command_signature).ok_or(
        Error::MissingCommandSignature {
            signature: command_signature.raw(),
        },
    )?;
    let mut dispatch_mesh_offset = None;
    let mut cursor = 0u32;
    for argument in &signature.arguments {
        let bytes = match argument {
            md::IndirectArgument::Draw
            | md::IndirectArgument::DrawIndexed
            | md::IndirectArgument::Dispatch
            | md::IndirectArgument::DispatchMesh
            | md::IndirectArgument::ConstantBufferView { .. }
            | md::IndirectArgument::ShaderResourceView { .. }
            | md::IndirectArgument::UnorderedAccessView { .. }
            | md::IndirectArgument::IndexBuffer => {
                let bytes = match argument {
                    md::IndirectArgument::Draw | md::IndirectArgument::Dispatch => 12,
                    md::IndirectArgument::DrawIndexed => 16,
                    md::IndirectArgument::DispatchMesh => 12,
                    md::IndirectArgument::ConstantBufferView { .. }
                    | md::IndirectArgument::ShaderResourceView { .. }
                    | md::IndirectArgument::UnorderedAccessView { .. } => 8,
                    md::IndirectArgument::IndexBuffer => 16,
                    _ => unreachable!("indirect argument bytes"),
                };
                if matches!(argument, md::IndirectArgument::DispatchMesh) {
                    dispatch_mesh_offset = Some(cursor);
                }
                bytes
            }
            md::IndirectArgument::VertexBuffer { .. } => 16,
            md::IndirectArgument::Constant { count, .. } => count.saturating_mul(4),
            md::IndirectArgument::IncrementingConstant { .. } => 4,
            md::IndirectArgument::DispatchRays => {
                return Err(windows_error(
                    "Direct3D 12 indirect mesh capture does not support a DispatchRays signature"
                        .to_owned(),
                ));
            }
        };
        cursor = cursor.saturating_add(bytes.max(1));
    }
    let dispatch_mesh_offset = dispatch_mesh_offset.ok_or_else(|| {
        windows_error(format!(
            "Direct3D 12 command signature {} holds no DispatchMesh argument for mesh capture",
            command_signature.raw()
        ))
    })?;
    if signature.byte_stride < dispatch_mesh_offset.saturating_add(12) {
        return Err(windows_error(format!(
            "Direct3D 12 command signature {} stride {} truncates the DispatchMesh arguments",
            command_signature.raw(),
            signature.byte_stride
        )));
    }
    Ok(IndirectDispatchScan {
        max_command_count: *max_command_count,
        argument_buffer: *argument_buffer,
        argument_buffer_offset: *argument_buffer_offset,
        count_buffer: *count_buffer,
        count_buffer_offset: *count_buffer_offset,
        dispatch_mesh_offset,
        byte_stride: signature.byte_stride,
    })
}

pub fn scan_mesh_shader_draw(
    capture: &crate::file::Capture,
    frame: u32,
    event: u32,
) -> Result<MeshShaderScan, Error> {
    let frame_entry = capture.check_replayable(frame)?;
    if event == 0 {
        return Err(windows_error(
            "Direct3D 12 mesh capture event ids start at 1",
        ));
    }
    let commands: Vec<&md::Command> = frame_entry.commands().collect();
    let index = usize::try_from(event - 1)
        .ok()
        .filter(|index| *index < commands.len())
        .ok_or_else(|| windows_error(format!("Direct3D 12 frame {frame} has no event {event}")))?;
    match commands[index] {
        md::Command::DispatchMesh { x, y, z } => Ok(MeshShaderScan {
            dispatch: MeshShaderDispatch::Direct { dims: [*x, *y, *z] },
        }),
        command @ md::Command::ExecuteIndirect { .. } => Ok(MeshShaderScan {
            dispatch: MeshShaderDispatch::Indirect(indirect_dispatch_scan(capture, command)?),
        }),
        _ => Err(windows_error(format!(
            "Direct3D 12 mesh pipeline capture requires a DispatchMesh event, but event {event} is not one"
        ))),
    }
}

pub fn decode_indirect_mesh_segments(
    bytes: &[u8],
    scan: &IndirectDispatchScan,
    argument_buffer_size: u64,
    count_value: Option<u32>,
) -> Result<Vec<[u32; 3]>, Error> {
    let stride = u64::from(scan.byte_stride.max(1));
    let usable = argument_buffer_size.saturating_sub(scan.argument_buffer_offset);
    let available = if usable == 0 {
        0
    } else {
        (usable / stride).min(u64::from(scan.max_command_count))
    };
    let count = match count_value {
        Some(value) => u64::from(value.min(scan.max_command_count)).min(available),
        None => available,
    };
    let mut segments = Vec::new();
    for segment in 0..count {
        let base = scan
            .argument_buffer_offset
            .saturating_add(segment.saturating_mul(stride))
            .saturating_add(u64::from(scan.dispatch_mesh_offset));
        let start = usize::try_from(base).map_err(|_| {
            windows_error("Direct3D 12 indirect argument offset overflows the host")
        })?;
        let entry = bytes.get(start..start + 12).ok_or_else(|| {
            windows_error(format!(
                "Direct3D 12 indirect DispatchMesh argument {segment} escapes the argument buffer readback"
            ))
        })?;
        let dims = [0, 1, 2].map(|index| {
            u32::from_le_bytes(
                entry[index * 4..index * 4 + 4]
                    .try_into()
                    .expect("four bytes"),
            )
        });
        segments.push(dims);
    }
    Ok(segments)
}

impl MeshShaderScan {
    pub fn indirect(&self) -> bool {
        matches!(self.dispatch, MeshShaderDispatch::Indirect(_))
    }
}

#[derive(Clone, Debug)]
pub struct MeshShaderPlan {
    pub event: u32,
    pub pipeline: ObjectId,
    pub root_signature: ObjectId,
    pub root_parameter: u32,
    pub root_blob: Vec<u8>,
    pub segments: Vec<[u32; 3]>,
    pub indirect: bool,
    pub has_task: bool,
    pub mesh_instrumented: lampas_shader::dxil::msout::InstrumentedMesh,
    pub mesh_bytecode: Vec<u8>,
    pub task_instrumented: Option<lampas_shader::dxil::msout::InstrumentedTask>,
    pub task_bytecode: Option<Vec<u8>>,
    pub task_slots: u64,
    pub task_buffer_bytes: u64,
}

#[derive(Clone, Debug)]
pub struct MeshShaderExtraction {
    pub plan: MeshShaderPlan,
    pub meshlets: u64,
    pub bytes: Vec<u8>,
}

fn stream_shader(stream: &md::StreamPipeline, mesh: bool) -> Option<&[u8]> {
    stream
        .subobjects
        .iter()
        .find_map(|subobject| match (mesh, subobject) {
            (true, md::PipelineSubobject::MeshShader(bytes)) => Some(bytes.as_slice()),
            (false, md::PipelineSubobject::AmplificationShader(bytes)) => Some(bytes.as_slice()),
            _ => None,
        })
}

pub fn mesh_segment_meshlets(segments: &[[u32; 3]]) -> u64 {
    segments.iter().fold(0u64, |total, dims| {
        total.saturating_add(
            u64::from(dims[0])
                .saturating_mul(u64::from(dims[1]))
                .saturating_mul(u64::from(dims[2])),
        )
    })
}

pub fn plan_mesh_shader_capture(
    capture: &crate::file::Capture,
    frame: u32,
    event: u32,
    scan: &MeshShaderScan,
    segments: &[[u32; 3]],
) -> Result<MeshShaderPlan, Error> {
    let meshlets = mesh_segment_meshlets(segments);
    if meshlets == 0 {
        return Err(windows_error(format!(
            "Direct3D 12 mesh capture of event {event} dispatches no mesh workgroups"
        )));
    }
    let frame_entry = capture.check_replayable(frame)?;
    let commands: Vec<&md::Command> = frame_entry.commands().collect();
    let index = usize::try_from(event - 1)
        .ok()
        .filter(|index| *index < commands.len())
        .ok_or_else(|| windows_error(format!("Direct3D 12 frame {frame} has no event {event}")))?;
    let (pipeline, root_signature) = match d3d_trace::scan_binding(
        capture,
        &commands,
        index,
        lampas_shader::trace::TraceStage::Mesh,
    )? {
        ShaderBinding::Pipeline {
            pipeline,
            root_signature,
        } => (pipeline, root_signature),
        ShaderBinding::GenericProgram { .. } => {
            return Err(windows_error(
                "Direct3D 12 mesh capture does not support generic programs; capture a pipeline-state DispatchMesh",
            ));
        }
    };
    let description = capture
        .pipelines
        .get(&pipeline)
        .ok_or(Error::MissingPipeline {
            pipeline: pipeline.raw(),
        })?;
    let md::PipelineDesc::Stream(stream) = description else {
        return Err(windows_error(format!(
            "Direct3D 12 mesh capture of event {event} requires a pipeline state stream with a mesh shader"
        )));
    };
    let mesh_code = stream_shader(stream, true).ok_or_else(|| {
        windows_error(format!(
            "Direct3D 12 pipeline {} has no mesh shader for mesh capture",
            pipeline.raw()
        ))
    })?;
    if !lampas_shader::dxil::is_dxil_container(mesh_code) {
        return Err(windows_error(format!(
            "Direct3D 12 pipeline {} mesh shader is not a DXIL container and cannot be instrumented",
            pipeline.raw()
        )));
    }
    let task_code = stream_shader(stream, false);
    let has_task = task_code.is_some();
    let root = capture
        .root_signatures
        .get(&root_signature)
        .ok_or(Error::MissingRootSignature {
            root_signature: root_signature.raw(),
        })?;
    if root.library.is_some() {
        return Err(windows_error(format!(
            "Direct3D 12 root signature {} is created from a library and cannot be extended for mesh capture",
            root_signature.raw()
        )));
    }
    let (root_parameter, occupied) = d3d_trace::inspect_root_signature(&root.blob)?;
    let serialized_root = stream.subobjects.iter().position(|subobject| {
        matches!(subobject, md::PipelineSubobject::SerializedRootSignature(_))
    });
    let root_blob = match serialized_root {
        Some(index) => match &stream.subobjects[index] {
            md::PipelineSubobject::SerializedRootSignature(blob) => blob.clone(),
            _ => unreachable!("serialized root signature index"),
        },
        None => root.blob.clone(),
    };
    let first = segments[0];
    let addressing = if has_task || scan.indirect() {
        lampas_shader::dxil::msout::MeshAddressing::Ticket
    } else {
        lampas_shader::dxil::msout::MeshAddressing::Linear { dims: first }
    };
    let mesh_ir = super::dxc::disassemble_ir(mesh_code).map_err(windows_error)?;
    let mesh_instrumented = lampas_shader::dxil::msout::instrument_mesh(
        &mesh_ir, addressing, occupied,
    )
    .map_err(|error| {
        windows_error(format!(
            "Direct3D 12 mesh shader capture instrumentation: {error}"
        ))
    })?;
    let mesh_bytecode =
        super::dxc::assemble_container(&mesh_instrumented.ir).map_err(windows_error)?;
    let (task_instrumented, task_bytecode) = match task_code {
        Some(code) => {
            if !lampas_shader::dxil::is_dxil_container(code) {
                return Err(windows_error(format!(
                    "Direct3D 12 pipeline {} amplification shader is not a DXIL container and cannot be instrumented",
                    pipeline.raw()
                )));
            }
            let task_ir = super::dxc::disassemble_ir(code).map_err(windows_error)?;
            let instrumented =
                lampas_shader::dxil::msout::instrument_task(&task_ir, addressing, occupied)
                    .map_err(|error| {
                        windows_error(format!(
                            "Direct3D 12 amplification shader capture instrumentation: {error}"
                        ))
                    })?;
            let bytecode =
                super::dxc::assemble_container(&instrumented.ir).map_err(windows_error)?;
            (Some(instrumented), Some(bytecode))
        }
        None => (None, None),
    };
    let task_slots = meshlets;
    let task_buffer_bytes = task_slots
        .checked_mul(u64::from(
            task_instrumented
                .as_ref()
                .map(|instrumented| instrumented.slot_stride)
                .unwrap_or(16),
        ))
        .and_then(|bytes| bytes.checked_add(256))
        .ok_or_else(|| windows_error("Direct3D 12 amplification mirror size overflow"))?;
    Ok(MeshShaderPlan {
        event,
        pipeline,
        root_signature,
        root_parameter,
        root_blob,
        segments: segments.to_vec(),
        indirect: scan.indirect(),
        has_task,
        mesh_instrumented,
        mesh_bytecode,
        task_instrumented,
        task_bytecode,
        task_slots,
        task_buffer_bytes,
    })
}
