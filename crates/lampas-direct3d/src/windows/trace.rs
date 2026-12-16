use std::ffi::c_void;

use lampas_core::ObjectId;
use lampas_model::direct3d as md;
use lampas_shader::dxbc::trace as dxbc_trace;
use lampas_shader::trace::{Invocation, Trace, TracePoint, TraceStage, decode_records};
use windows::Win32::Graphics::Direct3D::ID3DBlob;
use windows::Win32::Graphics::Direct3D12::*;
use windows::core::Interface;

use crate::file::Error;

fn windows_error(message: impl Into<String>) -> Error {
    Error::Windows(message.into())
}

pub(super) struct TracedShader {
    pub bytecode: Vec<u8>,
    pub points: Vec<TracePoint>,
    pub uav_slot: u32,
    pub buffer_bytes: u64,
    pub counter_offset: Option<u64>,
}

pub(super) struct TracePlan {
    pub event: u32,
    pub stage: TraceStage,
    pub pipeline: ObjectId,
    pub root_signature: ObjectId,
    pub invocation: Invocation,
    pub capacity: u32,
    pub instrumented: TracedShader,
    pub root_parameter: u32,
}

fn supports_dxbc_stage(stage: TraceStage) -> bool {
    matches!(
        stage,
        TraceStage::Vertex
            | TraceStage::TessellationControl
            | TraceStage::TessellationEvaluation
            | TraceStage::Geometry
            | TraceStage::Fragment
            | TraceStage::Compute
    )
}

fn is_graphics_stage(stage: TraceStage) -> bool {
    stage != TraceStage::Compute
}

fn graphics_stage_shader(graphics: &md::GraphicsPipeline, stage: TraceStage) -> &[u8] {
    match stage {
        TraceStage::Vertex => &graphics.vs,
        TraceStage::TessellationControl => &graphics.hs,
        TraceStage::TessellationEvaluation => &graphics.ds,
        TraceStage::Geometry => &graphics.gs,
        TraceStage::Fragment => &graphics.ps,
        _ => &[],
    }
}

fn stream_stage_shader(stream: &md::StreamPipeline, stage: TraceStage) -> Option<&[u8]> {
    stream
        .subobjects
        .iter()
        .find_map(|subobject| match (stage, subobject) {
            (TraceStage::Vertex, md::PipelineSubobject::VertexShader(bytes))
            | (TraceStage::TessellationControl, md::PipelineSubobject::HullShader(bytes))
            | (TraceStage::TessellationEvaluation, md::PipelineSubobject::DomainShader(bytes))
            | (TraceStage::Geometry, md::PipelineSubobject::GeometryShader(bytes))
            | (TraceStage::Fragment, md::PipelineSubobject::PixelShader(bytes))
            | (TraceStage::Compute, md::PipelineSubobject::ComputeShader(bytes)) => {
                Some(bytes.as_slice())
            }
            _ => None,
        })
}

fn pipeline_bytecode(
    pipeline: ObjectId,
    stage: TraceStage,
    description: &md::PipelineDesc,
) -> Result<Vec<u8>, Error> {
    let bytecode = match description {
        md::PipelineDesc::Graphics(graphics) if is_graphics_stage(stage) => {
            graphics_stage_shader(graphics, stage)
        }
        md::PipelineDesc::Compute(compute) if stage == TraceStage::Compute => &compute.cs,
        md::PipelineDesc::Stream(stream) => stream_stage_shader(stream, stage).unwrap_or(&[]),
        _ => {
            return Err(windows_error(format!(
                "Direct3D 12 pipeline {} cannot run a {} shader trace",
                pipeline.raw(),
                stage.name()
            )));
        }
    };
    if bytecode.is_empty() {
        return Err(windows_error(format!(
            "Direct3D 12 pipeline {} has no {} shader",
            pipeline.raw(),
            stage.name()
        )));
    }
    Ok(bytecode.to_vec())
}

fn scan_binding(
    commands: &[&md::Command],
    index: usize,
    stage: TraceStage,
) -> Result<(ObjectId, ObjectId), Error> {
    let mut pipeline = None;
    let mut state_object = None;
    let mut graphics_root = None;
    let mut compute_root = None;
    for command in &commands[..index] {
        match command {
            md::Command::SetPipelineState { pipeline: value } => {
                pipeline = *value;
                state_object = None;
            }
            md::Command::SetStateObject {
                state_object: value,
            } => {
                pipeline = None;
                state_object = *value;
            }
            md::Command::ClearState { pipeline: value } => {
                pipeline = *value;
                state_object = None;
                graphics_root = None;
                compute_root = None;
            }
            md::Command::SetGraphicsRootSignature { root_signature } => {
                graphics_root = *root_signature;
            }
            md::Command::SetComputeRootSignature { root_signature } => {
                compute_root = *root_signature;
            }
            _ => {}
        }
    }
    if state_object.is_some() {
        return Err(windows_error(format!(
            "Direct3D 12 {} shader trace does not support state objects",
            stage.name()
        )));
    }
    let pipeline = pipeline.ok_or_else(|| {
        windows_error(format!(
            "Direct3D 12 event has no bound pipeline for {} trace",
            stage.name()
        ))
    })?;
    let root_signature = if is_graphics_stage(stage) {
        graphics_root
    } else {
        compute_root
    }
    .ok_or_else(|| {
        windows_error(format!(
            "Direct3D 12 event has no bound root signature for {} trace",
            stage.name()
        ))
    })?;
    Ok((pipeline, root_signature))
}

pub(super) fn plan_trace(
    capture: &crate::file::Capture,
    frame: u32,
    event: u32,
    stage: TraceStage,
    invocation: Invocation,
    capacity: u32,
) -> Result<TracePlan, Error> {
    if !supports_dxbc_stage(stage) {
        return Err(windows_error(format!(
            "Direct3D 12 shader trace supports only vertex, tessellation control, tessellation evaluation, geometry, fragment and compute stages, not {}",
            stage.name()
        )));
    }
    if invocation.stage() != stage {
        return Err(windows_error(
            "Direct3D 12 shader trace stage does not match its invocation",
        ));
    }
    let frame_entry = capture.check_replayable(frame)?;
    if event == 0 {
        return Err(windows_error(
            "Direct3D 12 shader trace event ids start at 1",
        ));
    }
    let commands: Vec<&md::Command> = frame_entry.commands().collect();
    let index = usize::try_from(event - 1)
        .ok()
        .filter(|index| *index < commands.len())
        .ok_or_else(|| windows_error(format!("Direct3D 12 frame {frame} has no event {event}")))?;
    let command = commands[index];
    match stage {
        TraceStage::Compute
            if !matches!(
                command,
                md::Command::Dispatch { .. } | md::Command::ExecuteIndirect { .. }
            ) =>
        {
            return Err(windows_error(format!(
                "Direct3D 12 compute shader trace requires a dispatch event, but event {event} is not a dispatch"
            )));
        }
        stage
            if is_graphics_stage(stage)
                && !matches!(
                    command,
                    md::Command::DrawInstanced { .. }
                        | md::Command::DrawIndexedInstanced { .. }
                        | md::Command::ExecuteIndirect { .. }
                ) =>
        {
            return Err(windows_error(format!(
                "Direct3D 12 {} shader trace requires a draw event, but event {event} is not a draw",
                stage.name()
            )));
        }
        _ => {}
    }
    let (pipeline, root_signature) = scan_binding(&commands, index, stage)?;
    let pipeline_desc = capture
        .pipelines
        .get(&pipeline)
        .ok_or(Error::MissingPipeline {
            pipeline: pipeline.raw(),
        })?;
    let bytecode = pipeline_bytecode(pipeline, stage, pipeline_desc)?;
    let root = capture
        .root_signatures
        .get(&root_signature)
        .ok_or(Error::MissingRootSignature {
            root_signature: root_signature.raw(),
        })?;
    if root.library.is_some() {
        return Err(windows_error(format!(
            "Direct3D 12 root signature {} is created from a library and cannot be extended for shader trace",
            root_signature.raw()
        )));
    }
    let (root_parameter, occupied) = inspect_root_signature(&root.blob)?;
    let instrumented = if lampas_shader::dxil::is_dxil_container(&bytecode) {
        let ir = super::dxc::disassemble_ir(&bytecode).map_err(windows_error)?;
        let instrumented =
            lampas_shader::dxil::trace::instrument(&ir, invocation, capacity, occupied).map_err(
                |error| windows_error(format!("Direct3D 12 shader trace instrumentation: {error}")),
            )?;
        let assembled = super::dxc::assemble_container(&instrumented.ir).map_err(windows_error)?;
        TracedShader {
            bytecode: assembled,
            points: instrumented.points,
            uav_slot: instrumented.uav_slot,
            buffer_bytes: instrumented.buffer_bytes,
            counter_offset: Some(instrumented.counter_offset),
        }
    } else {
        let instrumented =
            dxbc_trace::instrument_reserved(&bytecode, invocation, capacity, occupied).map_err(
                |error| windows_error(format!("Direct3D 12 shader trace instrumentation: {error}")),
            )?;
        TracedShader {
            bytecode: instrumented.bytecode,
            points: instrumented.points,
            uav_slot: instrumented.uav_slot,
            buffer_bytes: (u64::from(capacity) + 1)
                * u64::from(lampas_shader::dxbc::trace::RECORD_BYTES),
            counter_offset: None,
        }
    };
    Ok(TracePlan {
        event,
        stage,
        pipeline,
        root_signature,
        invocation,
        capacity,
        instrumented,
        root_parameter,
    })
}

pub(super) fn conclude_trace(plan: &TracePlan, bytes: &[u8]) -> Result<Trace, Error> {
    let (records, truncated) = decode_records(&plan.instrumented.points, bytes, plan.capacity)
        .map_err(|error| windows_error(format!("Direct3D 12 shader trace decoding: {error}")))?;
    Ok(Trace {
        pipeline: plan.pipeline,
        shader: ObjectId::NONE,
        stage: plan.stage,
        invocation: plan.invocation,
        points: plan.instrumented.points.clone(),
        records,
        capacity: plan.capacity,
        truncated,
    })
}

fn deserializer(blob: &[u8]) -> Result<ID3D12VersionedRootSignatureDeserializer, Error> {
    if blob.is_empty() {
        return Err(windows_error("Direct3D 12 root signature blob is empty"));
    }
    let mut raw: *mut c_void = std::ptr::null_mut();
    unsafe {
        D3D12CreateVersionedRootSignatureDeserializer(
            blob.as_ptr().cast(),
            blob.len(),
            &ID3D12VersionedRootSignatureDeserializer::IID,
            &mut raw,
        )
    }
    .map_err(|error| {
        windows_error(format!(
            "Direct3D 12 root signature deserialization failed: {error}"
        ))
    })?;
    if raw.is_null() {
        return Err(windows_error(
            "Direct3D 12 root signature deserializer returned no object",
        ));
    }
    Ok(unsafe { ID3D12VersionedRootSignatureDeserializer::from_raw(raw) })
}

fn mark_uav_range(occupied: &mut u32, base: u32, count: u32) {
    if base >= 8 {
        return;
    }
    if count == u32::MAX {
        *occupied |= 0xff & !((1u32 << base) - 1);
        return;
    }
    let end = base.saturating_add(count).min(8);
    for slot in base..end {
        *occupied |= 1 << slot;
    }
}

fn inspect_root_signature(blob: &[u8]) -> Result<(u32, u32), Error> {
    let deserializer = deserializer(blob)?;
    let pointer = unsafe { deserializer.GetUnconvertedRootSignatureDesc() };
    if pointer.is_null() {
        return Err(windows_error(
            "Direct3D 12 root signature deserializer returned no description",
        ));
    }
    let desc = unsafe { &*pointer };
    let mut occupied = 0u32;
    let count = if desc.Version == D3D_ROOT_SIGNATURE_VERSION_1_0 {
        let desc = unsafe { &desc.Anonymous.Desc_1_0 };
        let params = if desc.NumParameters == 0 {
            &[][..]
        } else {
            if desc.pParameters.is_null() {
                return Err(windows_error(
                    "Direct3D 12 root signature description has null parameters",
                ));
            }
            unsafe { std::slice::from_raw_parts(desc.pParameters, desc.NumParameters as usize) }
        };
        for parameter in params {
            match parameter.ParameterType {
                D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE => unsafe {
                    let table = &parameter.Anonymous.DescriptorTable;
                    if table.NumDescriptorRanges != 0 && table.pDescriptorRanges.is_null() {
                        return Err(windows_error(
                            "Direct3D 12 root signature descriptor table has null ranges",
                        ));
                    }
                    let ranges = if table.NumDescriptorRanges == 0 {
                        &[][..]
                    } else {
                        std::slice::from_raw_parts(
                            table.pDescriptorRanges,
                            table.NumDescriptorRanges as usize,
                        )
                    };
                    for range in ranges {
                        if range.RangeType == D3D12_DESCRIPTOR_RANGE_TYPE_UAV
                            && range.RegisterSpace == 0
                        {
                            mark_uav_range(
                                &mut occupied,
                                range.BaseShaderRegister,
                                range.NumDescriptors,
                            );
                        }
                    }
                },
                D3D12_ROOT_PARAMETER_TYPE_UAV => unsafe {
                    let descriptor = &parameter.Anonymous.Descriptor;
                    if descriptor.RegisterSpace == 0 {
                        mark_uav_range(&mut occupied, descriptor.ShaderRegister, 1);
                    }
                },
                _ => {}
            }
        }
        desc.NumParameters
    } else {
        let (count, params) = match desc.Version {
            version if version == D3D_ROOT_SIGNATURE_VERSION_1_2 => {
                let desc = unsafe { &desc.Anonymous.Desc_1_2 };
                (desc.NumParameters, desc.pParameters)
            }
            version if version == D3D_ROOT_SIGNATURE_VERSION_1_1 => {
                let desc = unsafe { &desc.Anonymous.Desc_1_1 };
                (desc.NumParameters, desc.pParameters)
            }
            _ => {
                return Err(windows_error(format!(
                    "Direct3D 12 root signature version {} is not supported",
                    desc.Version.0
                )));
            }
        };
        let params = if count == 0 {
            &[][..]
        } else {
            if params.is_null() {
                return Err(windows_error(
                    "Direct3D 12 root signature description has null parameters",
                ));
            }
            unsafe { std::slice::from_raw_parts(params, count as usize) }
        };
        for parameter in params {
            match parameter.ParameterType {
                D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE => unsafe {
                    let table = &parameter.Anonymous.DescriptorTable;
                    if table.NumDescriptorRanges != 0 && table.pDescriptorRanges.is_null() {
                        return Err(windows_error(
                            "Direct3D 12 root signature descriptor table has null ranges",
                        ));
                    }
                    let ranges = if table.NumDescriptorRanges == 0 {
                        &[][..]
                    } else {
                        std::slice::from_raw_parts(
                            table.pDescriptorRanges,
                            table.NumDescriptorRanges as usize,
                        )
                    };
                    for range in ranges {
                        if range.RangeType == D3D12_DESCRIPTOR_RANGE_TYPE_UAV
                            && range.RegisterSpace == 0
                        {
                            mark_uav_range(
                                &mut occupied,
                                range.BaseShaderRegister,
                                range.NumDescriptors,
                            );
                        }
                    }
                },
                D3D12_ROOT_PARAMETER_TYPE_UAV => unsafe {
                    let descriptor = &parameter.Anonymous.Descriptor;
                    if descriptor.RegisterSpace == 0 {
                        mark_uav_range(&mut occupied, descriptor.ShaderRegister, 1);
                    }
                },
                _ => {}
            }
        }
        count
    };
    Ok((count, occupied))
}

struct OwnedRootSignature {
    version: D3D_ROOT_SIGNATURE_VERSION,
    flags: D3D12_ROOT_SIGNATURE_FLAGS,
    params: Vec<D3D12_ROOT_PARAMETER1>,
    ranges: Vec<Vec<D3D12_DESCRIPTOR_RANGE1>>,
    samplers: Vec<D3D12_STATIC_SAMPLER_DESC>,
    samplers2: Vec<D3D12_STATIC_SAMPLER_DESC1>,
}

fn clone_param1(
    parameter: &D3D12_ROOT_PARAMETER1,
) -> (D3D12_ROOT_PARAMETER1, Vec<D3D12_DESCRIPTOR_RANGE1>) {
    let mut copy = *parameter;
    let mut ranges = Vec::new();
    if parameter.ParameterType == D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE {
        let table = unsafe { parameter.Anonymous.DescriptorTable };
        if table.NumDescriptorRanges != 0 {
            if table.pDescriptorRanges.is_null() {
                return (copy, ranges);
            }
            let slice = unsafe {
                std::slice::from_raw_parts(
                    table.pDescriptorRanges,
                    table.NumDescriptorRanges as usize,
                )
            };
            ranges.extend_from_slice(slice);
        }
        copy.Anonymous.DescriptorTable.NumDescriptorRanges = ranges.len() as u32;
        copy.Anonymous.DescriptorTable.pDescriptorRanges = std::ptr::null();
    }
    (copy, ranges)
}

fn clone_param0(
    parameter: &D3D12_ROOT_PARAMETER,
) -> (D3D12_ROOT_PARAMETER1, Vec<D3D12_DESCRIPTOR_RANGE1>) {
    let mut copy = D3D12_ROOT_PARAMETER1 {
        ParameterType: parameter.ParameterType,
        Anonymous: D3D12_ROOT_PARAMETER1_0 {
            DescriptorTable: D3D12_ROOT_DESCRIPTOR_TABLE1::default(),
        },
        ShaderVisibility: parameter.ShaderVisibility,
    };
    let mut ranges = Vec::new();
    match parameter.ParameterType {
        D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE => unsafe {
            let table = &parameter.Anonymous.DescriptorTable;
            if table.NumDescriptorRanges != 0 && !table.pDescriptorRanges.is_null() {
                let slice = std::slice::from_raw_parts(
                    table.pDescriptorRanges,
                    table.NumDescriptorRanges as usize,
                );
                ranges.extend(slice.iter().map(|range| D3D12_DESCRIPTOR_RANGE1 {
                    RangeType: range.RangeType,
                    NumDescriptors: range.NumDescriptors,
                    BaseShaderRegister: range.BaseShaderRegister,
                    RegisterSpace: range.RegisterSpace,
                    Flags: D3D12_DESCRIPTOR_RANGE_FLAGS(0),
                    OffsetInDescriptorsFromTableStart: range.OffsetInDescriptorsFromTableStart,
                }));
            }
            copy.Anonymous.DescriptorTable.NumDescriptorRanges = ranges.len() as u32;
            copy.Anonymous.DescriptorTable.pDescriptorRanges = std::ptr::null();
        },
        D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS => unsafe {
            copy.Anonymous.Constants = parameter.Anonymous.Constants;
        },
        D3D12_ROOT_PARAMETER_TYPE_CBV
        | D3D12_ROOT_PARAMETER_TYPE_SRV
        | D3D12_ROOT_PARAMETER_TYPE_UAV => unsafe {
            let descriptor = parameter.Anonymous.Descriptor;
            copy.Anonymous.Descriptor = D3D12_ROOT_DESCRIPTOR1 {
                ShaderRegister: descriptor.ShaderRegister,
                RegisterSpace: descriptor.RegisterSpace,
                Flags: D3D12_ROOT_DESCRIPTOR_FLAGS(0),
            };
        },
        _ => {}
    }
    (copy, ranges)
}

fn materialize_root_signature(blob: &[u8], slot: u32) -> Result<Vec<u8>, Error> {
    let deserializer = deserializer(blob)?;
    let pointer = unsafe { deserializer.GetUnconvertedRootSignatureDesc() };
    if pointer.is_null() {
        return Err(windows_error(
            "Direct3D 12 root signature deserializer returned no description",
        ));
    }
    let desc = unsafe { &*pointer };
    let mut owned = OwnedRootSignature {
        version: D3D_ROOT_SIGNATURE_VERSION_1_1,
        flags: D3D12_ROOT_SIGNATURE_FLAGS(0),
        params: Vec::new(),
        ranges: Vec::new(),
        samplers: Vec::new(),
        samplers2: Vec::new(),
    };
    if desc.Version == D3D_ROOT_SIGNATURE_VERSION_1_0 {
        let desc = unsafe { &desc.Anonymous.Desc_1_0 };
        let params = if desc.NumParameters == 0 {
            &[][..]
        } else if desc.pParameters.is_null() {
            return Err(windows_error(
                "Direct3D 12 root signature description has null parameters",
            ));
        } else {
            unsafe { std::slice::from_raw_parts(desc.pParameters, desc.NumParameters as usize) }
        };
        owned.params.reserve(params.len() + 1);
        owned.ranges.reserve(params.len() + 1);
        for parameter in params {
            let (copy, ranges) = clone_param0(parameter);
            owned.params.push(copy);
            owned.ranges.push(ranges);
        }
        if desc.NumStaticSamplers != 0 {
            if desc.pStaticSamplers.is_null() {
                return Err(windows_error(
                    "Direct3D 12 root signature description has null static samplers",
                ));
            }
            owned.samplers.extend_from_slice(unsafe {
                std::slice::from_raw_parts(desc.pStaticSamplers, desc.NumStaticSamplers as usize)
            });
        }
        owned.flags = D3D12_ROOT_SIGNATURE_FLAGS(desc.Flags.0 & 0x41);
    } else if desc.Version == D3D_ROOT_SIGNATURE_VERSION_1_2 {
        let desc = unsafe { &desc.Anonymous.Desc_1_2 };
        owned.version = D3D_ROOT_SIGNATURE_VERSION_1_2;
        let params = if desc.NumParameters == 0 {
            &[][..]
        } else if desc.pParameters.is_null() {
            return Err(windows_error(
                "Direct3D 12 root signature description has null parameters",
            ));
        } else {
            unsafe { std::slice::from_raw_parts(desc.pParameters, desc.NumParameters as usize) }
        };
        owned.params.reserve(params.len() + 1);
        owned.ranges.reserve(params.len() + 1);
        for parameter in params {
            let (copy, ranges) = clone_param1(parameter);
            owned.params.push(copy);
            owned.ranges.push(ranges);
        }
        if desc.NumStaticSamplers != 0 {
            if desc.pStaticSamplers.is_null() {
                return Err(windows_error(
                    "Direct3D 12 root signature description has null static samplers",
                ));
            }
            owned.samplers2.extend_from_slice(unsafe {
                std::slice::from_raw_parts(desc.pStaticSamplers, desc.NumStaticSamplers as usize)
            });
        }
        owned.flags = D3D12_ROOT_SIGNATURE_FLAGS(desc.Flags.0 & 0x41);
    } else if desc.Version == D3D_ROOT_SIGNATURE_VERSION_1_1 {
        let desc = unsafe { &desc.Anonymous.Desc_1_1 };
        let params = if desc.NumParameters == 0 {
            &[][..]
        } else if desc.pParameters.is_null() {
            return Err(windows_error(
                "Direct3D 12 root signature description has null parameters",
            ));
        } else {
            unsafe { std::slice::from_raw_parts(desc.pParameters, desc.NumParameters as usize) }
        };
        owned.params.reserve(params.len() + 1);
        owned.ranges.reserve(params.len() + 1);
        for parameter in params {
            let (copy, ranges) = clone_param1(parameter);
            owned.params.push(copy);
            owned.ranges.push(ranges);
        }
        if desc.NumStaticSamplers != 0 {
            if desc.pStaticSamplers.is_null() {
                return Err(windows_error(
                    "Direct3D 12 root signature description has null static samplers",
                ));
            }
            owned.samplers.extend_from_slice(unsafe {
                std::slice::from_raw_parts(desc.pStaticSamplers, desc.NumStaticSamplers as usize)
            });
        }
        owned.flags = D3D12_ROOT_SIGNATURE_FLAGS(desc.Flags.0 & 0x41);
    } else {
        return Err(windows_error(format!(
            "Direct3D 12 root signature version {} is not supported",
            desc.Version.0
        )));
    }
    owned.params.push(D3D12_ROOT_PARAMETER1 {
        ParameterType: D3D12_ROOT_PARAMETER_TYPE_UAV,
        Anonymous: D3D12_ROOT_PARAMETER1_0 {
            Descriptor: D3D12_ROOT_DESCRIPTOR1 {
                ShaderRegister: slot,
                RegisterSpace: 0,
                Flags: D3D12_ROOT_DESCRIPTOR_FLAG_DATA_VOLATILE,
            },
        },
        ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
    });
    owned.ranges.push(Vec::new());
    for (parameter, ranges) in owned.params.iter_mut().zip(owned.ranges.iter()) {
        if parameter.ParameterType == D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE {
            parameter.Anonymous.DescriptorTable.NumDescriptorRanges = ranges.len() as u32;
            parameter.Anonymous.DescriptorTable.pDescriptorRanges = if ranges.is_empty() {
                std::ptr::null()
            } else {
                ranges.as_ptr()
            };
        }
    }
    let desc = if owned.version == D3D_ROOT_SIGNATURE_VERSION_1_2 {
        D3D12_VERSIONED_ROOT_SIGNATURE_DESC {
            Version: D3D_ROOT_SIGNATURE_VERSION_1_2,
            Anonymous: D3D12_VERSIONED_ROOT_SIGNATURE_DESC_0 {
                Desc_1_2: D3D12_ROOT_SIGNATURE_DESC2 {
                    NumParameters: owned.params.len() as u32,
                    pParameters: owned.params.as_ptr(),
                    NumStaticSamplers: owned.samplers2.len() as u32,
                    pStaticSamplers: if owned.samplers2.is_empty() {
                        std::ptr::null()
                    } else {
                        owned.samplers2.as_ptr()
                    },
                    Flags: owned.flags,
                },
            },
        }
    } else {
        D3D12_VERSIONED_ROOT_SIGNATURE_DESC {
            Version: D3D_ROOT_SIGNATURE_VERSION_1_1,
            Anonymous: D3D12_VERSIONED_ROOT_SIGNATURE_DESC_0 {
                Desc_1_1: D3D12_ROOT_SIGNATURE_DESC1 {
                    NumParameters: owned.params.len() as u32,
                    pParameters: owned.params.as_ptr(),
                    NumStaticSamplers: owned.samplers.len() as u32,
                    pStaticSamplers: if owned.samplers.is_empty() {
                        std::ptr::null()
                    } else {
                        owned.samplers.as_ptr()
                    },
                    Flags: owned.flags,
                },
            },
        }
    };
    let mut blob: Option<ID3DBlob> = None;
    let mut error: Option<ID3DBlob> = None;
    unsafe { D3D12SerializeVersionedRootSignature(&desc, &mut blob, Some(&mut error)) }.map_err(
        |failure| {
            let detail = error
                .as_ref()
                .map(|blob| {
                    let pointer = unsafe { blob.GetBufferPointer() };
                    let size = unsafe { blob.GetBufferSize() };
                    if pointer.is_null() || size == 0 {
                        String::new()
                    } else {
                        String::from_utf8_lossy(unsafe {
                            std::slice::from_raw_parts(pointer.cast::<u8>(), size)
                        })
                        .trim()
                        .to_owned()
                    }
                })
                .filter(|detail| !detail.is_empty())
                .unwrap_or_else(|| failure.to_string());
            windows_error(format!(
                "Direct3D 12 traced root signature serialization failed: {detail}"
            ))
        },
    )?;
    let blob = blob.ok_or_else(|| {
        windows_error("Direct3D 12 traced root signature serialization produced no blob")
    })?;
    let pointer = unsafe { blob.GetBufferPointer() };
    let size = unsafe { blob.GetBufferSize() };
    if pointer.is_null() || size == 0 {
        return Err(windows_error(
            "Direct3D 12 traced root signature blob is empty",
        ));
    }
    Ok(unsafe { std::slice::from_raw_parts(pointer.cast::<u8>(), size) }.to_vec())
}

pub(super) fn create_traced_root_signature(
    device: &ID3D12Device,
    root: &md::RootSignature,
    slot: u32,
) -> Result<ID3D12RootSignature, Error> {
    if root.library.is_some() {
        return Err(windows_error(
            "Direct3D 12 root signature libraries cannot be extended for shader trace",
        ));
    }
    let blob = materialize_root_signature(&root.blob, slot)?;
    unsafe { device.CreateRootSignature(root.node_mask, &blob) }.map_err(|error| {
        windows_error(format!(
            "Direct3D 12 CreateRootSignature for traced shader failed: {error}"
        ))
    })
}
