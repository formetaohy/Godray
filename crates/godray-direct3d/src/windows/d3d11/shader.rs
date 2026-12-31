use std::ffi::{CString, c_void};

use godray_core::ObjectId;
use godray_model::direct3d11 as md;
use godray_shader::trace::TraceStage;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_R32_TYPELESS;
use windows::core::Interface;

use crate::file::Error;

use super::replay::windows_error;

pub(super) enum InstrumentedShader {
    Vertex(ID3D11VertexShader),
    Geometry(ID3D11GeometryShader),
    Hull(ID3D11HullShader),
    Domain(ID3D11DomainShader),
    Pixel(ID3D11PixelShader),
    Compute(ID3D11ComputeShader),
}

impl InstrumentedShader {
    pub(super) fn raw(&self) -> *mut c_void {
        match self {
            Self::Vertex(shader) => Interface::as_raw(shader),
            Self::Geometry(shader) => Interface::as_raw(shader),
            Self::Hull(shader) => Interface::as_raw(shader),
            Self::Domain(shader) => Interface::as_raw(shader),
            Self::Pixel(shader) => Interface::as_raw(shader),
            Self::Compute(shader) => Interface::as_raw(shader),
        }
    }
}

pub(super) struct ProbeBuffer {
    pub(super) uav: ID3D11UnorderedAccessView,
    buffer: ID3D11Buffer,
    staging: ID3D11Buffer,
    total_bytes: u32,
}

pub(super) fn trace_stage(stage: md::ShaderStage) -> TraceStage {
    match stage {
        md::ShaderStage::Vertex => TraceStage::Vertex,
        md::ShaderStage::Geometry => TraceStage::Geometry,
        md::ShaderStage::Hull => TraceStage::TessellationControl,
        md::ShaderStage::Domain => TraceStage::TessellationEvaluation,
        md::ShaderStage::Pixel => TraceStage::Fragment,
        md::ShaderStage::Compute => TraceStage::Compute,
    }
}

fn is_compute_dispatch(command: &md::Command) -> bool {
    matches!(
        command,
        md::Command::Dispatch { .. } | md::Command::DispatchIndirect { .. }
    )
}

pub(super) fn scan_bound_shader(
    capture: &crate::d3d11::Capture,
    commands: &[md::Command],
    stage: md::ShaderStage,
    purpose: &str,
    bound: &mut Option<ObjectId>,
) -> Result<(), Error> {
    for command in commands {
        match command {
            md::Command::SetShader {
                stage: candidate,
                shader,
                ..
            } if *candidate == stage => {
                *bound = *shader;
            }
            md::Command::ClearState => {
                *bound = None;
            }
            md::Command::ExecuteCommandList {
                list,
                restore_state,
            } => {
                let definition = capture.command_lists.get(list).ok_or_else(|| {
                    windows_error(format!(
                        "Direct3D 11 command list {} is missing in capture",
                        list.raw()
                    ))
                })?;
                let saved = *bound;
                scan_bound_shader(capture, &definition.commands, stage, purpose, bound)?;
                if *restore_state {
                    *bound = saved;
                }
            }
            md::Command::SwapDeviceContextState { .. } => {
                return Err(windows_error(format!(
                    "{purpose} cannot follow a device context state swap"
                )));
            }
            _ => {}
        }
    }
    Ok(())
}

pub(super) fn resolve_bound_shader(
    capture: &crate::d3d11::Capture,
    frame: u32,
    event: u32,
    stage: md::ShaderStage,
    purpose: &str,
) -> Result<ObjectId, Error> {
    bound_shader(capture, frame, event, stage, purpose)?.ok_or_else(|| {
        windows_error(format!(
            "Direct3D 11 event {event} has no bound {} shader",
            stage.name()
        ))
    })
}

pub(super) fn bound_shader(
    capture: &crate::d3d11::Capture,
    frame: u32,
    event: u32,
    stage: md::ShaderStage,
    purpose: &str,
) -> Result<Option<ObjectId>, Error> {
    let frame_entry = capture.check_replayable(frame)?;
    if event == 0 {
        return Err(windows_error(format!("{purpose} event ids start at 1")));
    }
    let index = usize::try_from(event - 1)
        .ok()
        .filter(|index| *index < frame_entry.commands.len())
        .ok_or_else(|| windows_error(format!("Direct3D 11 frame {frame} has no event {event}")))?;
    let command = &frame_entry.commands[index];
    match stage {
        md::ShaderStage::Compute if !is_compute_dispatch(command) => {
            return Err(windows_error(format!(
                "{purpose} requires a dispatch event, but event {event} is not a dispatch"
            )));
        }
        md::ShaderStage::Pixel
        | md::ShaderStage::Vertex
        | md::ShaderStage::Geometry
        | md::ShaderStage::Hull
        | md::ShaderStage::Domain
            if !super::replay::is_draw_command(command) =>
        {
            return Err(windows_error(format!(
                "{purpose} requires a draw event, but event {event} is not a draw"
            )));
        }
        _ => {}
    }
    let mut bound = None;
    scan_bound_shader(
        capture,
        &frame_entry.commands[..index],
        stage,
        purpose,
        &mut bound,
    )?;
    Ok(bound)
}

pub(super) fn resolve_on_demand_stage_shader<'a>(
    capture: &'a crate::d3d11::Capture,
    frame: u32,
    event: u32,
    stage: md::ShaderStage,
    purpose: &str,
) -> Result<Option<(ObjectId, &'a md::Shader)>, Error> {
    let Some(shader_id) = bound_shader(capture, frame, event, stage, purpose)? else {
        return Ok(None);
    };
    let shader = capture.shaders.get(&shader_id).ok_or_else(|| {
        windows_error(format!("Direct3D 11 shader {} is missing", shader_id.raw()))
    })?;
    if shader.stage != stage {
        return Err(windows_error(format!(
            "Direct3D 11 shader {} is a {} shader, not {}",
            shader_id.raw(),
            shader.stage.name(),
            stage.name()
        )));
    }
    Ok(Some((shader_id, shader)))
}

pub(super) fn resolve_stage_shader<'a>(
    capture: &'a crate::d3d11::Capture,
    frame: u32,
    event: u32,
    stage: md::ShaderStage,
    purpose: &str,
) -> Result<(ObjectId, &'a md::Shader), Error> {
    let shader_id = resolve_bound_shader(capture, frame, event, stage, purpose)?;
    let shader = capture.shaders.get(&shader_id).ok_or_else(|| {
        windows_error(format!("Direct3D 11 shader {} is missing", shader_id.raw()))
    })?;
    if shader.stage != stage {
        return Err(windows_error(format!(
            "Direct3D 11 shader {} is a {} shader, not {}",
            shader_id.raw(),
            shader.stage.name(),
            stage.name()
        )));
    }
    Ok((shader_id, shader))
}

pub(super) fn create_instrumented_pixel_shader(
    device: &ID3D11Device,
    bytecode: &[u8],
    linkage: Option<&ID3D11ClassLinkage>,
) -> Result<InstrumentedShader, Error> {
    let sanitized = godray_shader::dxbc::message::sanitize(bytecode).map_err(|error| {
        windows_error(format!(
            "Direct3D 11 shader message stripping failed: {error}"
        ))
    })?;
    let mut out: Option<ID3D11PixelShader> = None;
    unsafe {
        device
            .CreatePixelShader(sanitized.as_slice(), linkage, Some(&mut out))
            .map_err(|error| {
                windows_error(format!(
                    "Direct3D 11 instrumented pixel shader creation failed: {error}"
                ))
            })?;
    }
    Ok(InstrumentedShader::Pixel(out.ok_or_else(|| {
        windows_error("Direct3D 11 created no instrumented pixel shader")
    })?))
}

pub(super) fn create_instrumented_shader(
    device: &ID3D11Device,
    shader: &md::Shader,
    bytecode: &[u8],
    linkage: Option<&ID3D11ClassLinkage>,
) -> Result<InstrumentedShader, Error> {
    let sanitized = godray_shader::dxbc::message::sanitize(bytecode).map_err(|error| {
        windows_error(format!(
            "Direct3D 11 shader message stripping failed: {error}"
        ))
    })?;
    let bytecode = sanitized.as_slice();
    let stage = shader.stage;
    match stage {
        md::ShaderStage::Vertex => {
            let mut out: Option<ID3D11VertexShader> = None;
            unsafe {
                device
                    .CreateVertexShader(bytecode, linkage, Some(&mut out))
                    .map_err(|error| {
                        windows_error(format!(
                            "Direct3D 11 instrumented vertex shader creation failed: {error}"
                        ))
                    })?;
            }
            Ok(InstrumentedShader::Vertex(out.ok_or_else(|| {
                windows_error("Direct3D 11 created no instrumented vertex shader")
            })?))
        }
        md::ShaderStage::Geometry => {
            let mut out: Option<ID3D11GeometryShader> = None;
            if let Some(declaration) = &shader.stream_output {
                let names: Vec<CString> = declaration
                    .elements
                    .iter()
                    .map(|element| {
                        CString::new(element.semantic_name.as_str()).map_err(|_| {
                            windows_error(
                                "Direct3D 11 instrumented geometry shader has an embedded NUL in a stream output semantic",
                            )
                        })
                    })
                    .collect::<Result<_, _>>()?;
                let elements: Vec<D3D11_SO_DECLARATION_ENTRY> = declaration
                    .elements
                    .iter()
                    .zip(names.iter())
                    .map(|(element, name)| D3D11_SO_DECLARATION_ENTRY {
                        Stream: element.stream,
                        SemanticName: windows::core::PCSTR(name.as_ptr().cast()),
                        SemanticIndex: element.semantic_index,
                        StartComponent: element.start_component,
                        ComponentCount: element.component_count,
                        OutputSlot: element.output_slot,
                    })
                    .collect();
                unsafe {
                    device
                        .CreateGeometryShaderWithStreamOutput(
                            bytecode,
                            if elements.is_empty() {
                                None
                            } else {
                                Some(&elements)
                            },
                            if declaration.strides.is_empty() {
                                None
                            } else {
                                Some(&declaration.strides)
                            },
                            declaration.rasterized_stream,
                            linkage,
                            Some(&mut out),
                        )
                        .map_err(|error| {
                            windows_error(format!(
                                "Direct3D 11 instrumented geometry shader creation failed: {error}"
                            ))
                        })?;
                }
            } else {
                unsafe {
                    device
                        .CreateGeometryShader(bytecode, linkage, Some(&mut out))
                        .map_err(|error| {
                            windows_error(format!(
                                "Direct3D 11 instrumented geometry shader creation failed: {error}"
                            ))
                        })?;
                }
            }
            Ok(InstrumentedShader::Geometry(out.ok_or_else(|| {
                windows_error("Direct3D 11 created no instrumented geometry shader")
            })?))
        }
        md::ShaderStage::Hull => {
            let mut out: Option<ID3D11HullShader> = None;
            unsafe {
                device
                    .CreateHullShader(bytecode, linkage, Some(&mut out))
                    .map_err(|error| {
                        windows_error(format!(
                            "Direct3D 11 instrumented hull shader creation failed: {error}"
                        ))
                    })?;
            }
            Ok(InstrumentedShader::Hull(out.ok_or_else(|| {
                windows_error("Direct3D 11 created no instrumented hull shader")
            })?))
        }
        md::ShaderStage::Domain => {
            let mut out: Option<ID3D11DomainShader> = None;
            unsafe {
                device
                    .CreateDomainShader(bytecode, linkage, Some(&mut out))
                    .map_err(|error| {
                        windows_error(format!(
                            "Direct3D 11 instrumented domain shader creation failed: {error}"
                        ))
                    })?;
            }
            Ok(InstrumentedShader::Domain(out.ok_or_else(|| {
                windows_error("Direct3D 11 created no instrumented domain shader")
            })?))
        }
        md::ShaderStage::Pixel => {
            let mut out: Option<ID3D11PixelShader> = None;
            unsafe {
                device
                    .CreatePixelShader(bytecode, linkage, Some(&mut out))
                    .map_err(|error| {
                        windows_error(format!(
                            "Direct3D 11 instrumented pixel shader creation failed: {error}"
                        ))
                    })?;
            }
            Ok(InstrumentedShader::Pixel(out.ok_or_else(|| {
                windows_error("Direct3D 11 created no instrumented pixel shader")
            })?))
        }
        md::ShaderStage::Compute => {
            let mut out: Option<ID3D11ComputeShader> = None;
            unsafe {
                device
                    .CreateComputeShader(bytecode, linkage, Some(&mut out))
                    .map_err(|error| {
                        windows_error(format!(
                            "Direct3D 11 instrumented compute shader creation failed: {error}"
                        ))
                    })?;
            }
            Ok(InstrumentedShader::Compute(out.ok_or_else(|| {
                windows_error("Direct3D 11 created no instrumented compute shader")
            })?))
        }
    }
}

pub(super) struct ProbeLogBuffer {
    pub(super) uav: ID3D11UnorderedAccessView,
    buffer: ID3D11Buffer,
}

fn create_staging_buffer(device: &ID3D11Device, bytes: u32) -> Result<ID3D11Buffer, Error> {
    let desc = D3D11_BUFFER_DESC {
        ByteWidth: bytes.max(16),
        Usage: D3D11_USAGE_STAGING,
        BindFlags: 0,
        CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
        MiscFlags: 0,
        StructureByteStride: 0,
    };
    let mut staging: Option<ID3D11Buffer> = None;
    unsafe {
        device
            .CreateBuffer(&desc, None, Some(&mut staging))
            .map_err(|error| {
                windows_error(format!(
                    "Direct3D 11 overdraw log staging buffer creation failed: {error}"
                ))
            })?;
    }
    staging.ok_or_else(|| windows_error("Direct3D 11 created no overdraw log staging buffer"))
}

fn read_buffer_region(
    device: &ID3D11Device,
    context: &ID3D11DeviceContext,
    buffer: &ID3D11Buffer,
    bytes: u32,
) -> Result<Vec<u8>, Error> {
    let staging = create_staging_buffer(device, bytes)?;
    let copy = D3D11_BOX {
        left: 0,
        top: 0,
        front: 0,
        right: bytes,
        bottom: 1,
        back: 1,
    };
    unsafe {
        context.CopySubresourceRegion(&staging, 0, 0, 0, 0, buffer, 0, Some(&copy));
    }
    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
    unsafe {
        context
            .Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
            .map_err(|error| {
                windows_error(format!("Direct3D 11 overdraw log Map failed: {error}"))
            })?;
    }
    let outcome = if mapped.pData.is_null() {
        Err(windows_error(
            "Direct3D 11 overdraw log Map returned a null pointer",
        ))
    } else {
        Ok(
            unsafe { std::slice::from_raw_parts(mapped.pData.cast::<u8>(), bytes as usize) }
                .to_vec(),
        )
    };
    unsafe { context.Unmap(&staging, 0) };
    outcome
}

pub(super) fn create_log_probe_buffer(
    device: &ID3D11Device,
    context: &ID3D11DeviceContext,
    total_bytes: u64,
) -> Result<ProbeLogBuffer, Error> {
    let total_bytes = u32::try_from(total_bytes)
        .map_err(|_| windows_error("Direct3D 11 overdraw log buffer exceeds 4 GiB"))?;
    if total_bytes < 8 || !total_bytes.is_multiple_of(4) {
        return Err(windows_error(
            "Direct3D 11 overdraw log buffer size must be a non-zero multiple of four bytes",
        ));
    }
    let desc = D3D11_BUFFER_DESC {
        ByteWidth: total_bytes,
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: D3D11_BIND_UNORDERED_ACCESS.0 as u32,
        CPUAccessFlags: 0,
        MiscFlags: D3D11_RESOURCE_MISC_BUFFER_ALLOW_RAW_VIEWS.0 as u32,
        StructureByteStride: 0,
    };
    let mut buffer: Option<ID3D11Buffer> = None;
    unsafe {
        device
            .CreateBuffer(&desc, None, Some(&mut buffer))
            .map_err(|error| {
                windows_error(format!(
                    "Direct3D 11 overdraw log buffer creation failed: {error}"
                ))
            })?;
    }
    let buffer =
        buffer.ok_or_else(|| windows_error("Direct3D 11 created no overdraw log buffer"))?;
    let header = [0u8; 8];
    let initial = D3D11_SUBRESOURCE_DATA {
        pSysMem: header.as_ptr().cast(),
        SysMemPitch: 0,
        SysMemSlicePitch: 0,
    };
    let source_desc = D3D11_BUFFER_DESC {
        ByteWidth: 8,
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: 0,
        CPUAccessFlags: 0,
        MiscFlags: 0,
        StructureByteStride: 0,
    };
    let mut source: Option<ID3D11Buffer> = None;
    unsafe {
        device
            .CreateBuffer(&source_desc, Some(&initial), Some(&mut source))
            .map_err(|error| {
                windows_error(format!(
                    "Direct3D 11 overdraw log header buffer creation failed: {error}"
                ))
            })?;
    }
    let source =
        source.ok_or_else(|| windows_error("Direct3D 11 created no overdraw log header buffer"))?;
    let copy = D3D11_BOX {
        left: 0,
        top: 0,
        front: 0,
        right: 8,
        bottom: 1,
        back: 1,
    };
    unsafe {
        context.CopySubresourceRegion(&buffer, 0, 0, 0, 0, &source, 0, Some(&copy));
    }
    let mut view_desc = D3D11_UNORDERED_ACCESS_VIEW_DESC {
        Format: DXGI_FORMAT_R32_TYPELESS,
        ViewDimension: D3D11_UAV_DIMENSION_BUFFER,
        ..Default::default()
    };
    view_desc.Anonymous.Buffer.FirstElement = 0;
    view_desc.Anonymous.Buffer.NumElements = total_bytes / 4;
    view_desc.Anonymous.Buffer.Flags = D3D11_BUFFER_UAV_FLAG_RAW.0 as u32;
    let mut uav: Option<ID3D11UnorderedAccessView> = None;
    unsafe {
        device
            .CreateUnorderedAccessView(&buffer, Some(&view_desc), Some(&mut uav))
            .map_err(|error| {
                windows_error(format!(
                    "Direct3D 11 overdraw log UAV creation failed: {error}"
                ))
            })?;
    }
    let uav = uav.ok_or_else(|| windows_error("Direct3D 11 created no overdraw log UAV"))?;
    Ok(ProbeLogBuffer { uav, buffer })
}

pub(super) fn read_log_probe_buffer(
    device: &ID3D11Device,
    context: &ID3D11DeviceContext,
    probe: &ProbeLogBuffer,
    capacity: u32,
) -> Result<Vec<u8>, Error> {
    let header_bytes = godray_shader::overdraw::LOG_HEADER_BYTES as u32;
    let header = read_buffer_region(device, context, &probe.buffer, header_bytes)?;
    let count = u32::from_le_bytes([header[0], header[1], header[2], header[3]]);
    if count == 0 || count > capacity {
        return Ok(header);
    }
    let length = u64::from(header_bytes)
        .checked_add(
            u64::from(count)
                .checked_mul(godray_shader::overdraw::LOG_RECORD_BYTES)
                .ok_or_else(|| windows_error("Direct3D 11 overdraw log length overflows"))?,
        )
        .and_then(|value| u32::try_from(value).ok())
        .ok_or_else(|| windows_error("Direct3D 11 overdraw log length exceeds 4 GiB"))?;
    read_buffer_region(device, context, &probe.buffer, length)
}

pub(super) fn create_probe_buffer(
    device: &ID3D11Device,
    initial: &[u8],
) -> Result<ProbeBuffer, Error> {
    let total_bytes = u32::try_from(initial.len())
        .map_err(|_| windows_error("Direct3D 11 probe buffer size exceeds 4 GiB"))?;
    if total_bytes == 0 || !total_bytes.is_multiple_of(4) {
        return Err(windows_error(
            "Direct3D 11 probe buffer size must be a non-zero multiple of four bytes",
        ));
    }
    let initial_data = D3D11_SUBRESOURCE_DATA {
        pSysMem: initial.as_ptr().cast(),
        SysMemPitch: 0,
        SysMemSlicePitch: 0,
    };
    let desc = D3D11_BUFFER_DESC {
        ByteWidth: total_bytes,
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: D3D11_BIND_UNORDERED_ACCESS.0 as u32,
        CPUAccessFlags: 0,
        MiscFlags: D3D11_RESOURCE_MISC_BUFFER_ALLOW_RAW_VIEWS.0 as u32,
        StructureByteStride: 0,
    };
    let mut buffer: Option<ID3D11Buffer> = None;
    unsafe {
        device
            .CreateBuffer(&desc, Some(&initial_data), Some(&mut buffer))
            .map_err(|error| {
                windows_error(format!("Direct3D 11 probe buffer creation failed: {error}"))
            })?;
    }
    let buffer = buffer.ok_or_else(|| windows_error("Direct3D 11 created no probe buffer"))?;
    let mut view_desc = D3D11_UNORDERED_ACCESS_VIEW_DESC {
        Format: DXGI_FORMAT_R32_TYPELESS,
        ViewDimension: D3D11_UAV_DIMENSION_BUFFER,
        ..Default::default()
    };
    view_desc.Anonymous.Buffer.FirstElement = 0;
    view_desc.Anonymous.Buffer.NumElements = total_bytes / 4;
    view_desc.Anonymous.Buffer.Flags = D3D11_BUFFER_UAV_FLAG_RAW.0 as u32;
    let mut uav: Option<ID3D11UnorderedAccessView> = None;
    unsafe {
        device
            .CreateUnorderedAccessView(&buffer, Some(&view_desc), Some(&mut uav))
            .map_err(|error| {
                windows_error(format!("Direct3D 11 probe UAV creation failed: {error}"))
            })?;
    }
    let uav = uav.ok_or_else(|| windows_error("Direct3D 11 created no probe UAV"))?;
    let staging_desc = D3D11_BUFFER_DESC {
        ByteWidth: total_bytes,
        Usage: D3D11_USAGE_STAGING,
        BindFlags: 0,
        CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
        MiscFlags: 0,
        StructureByteStride: 0,
    };
    let mut staging: Option<ID3D11Buffer> = None;
    unsafe {
        device
            .CreateBuffer(&staging_desc, None, Some(&mut staging))
            .map_err(|error| {
                windows_error(format!(
                    "Direct3D 11 probe staging buffer creation failed: {error}"
                ))
            })?;
    }
    let staging =
        staging.ok_or_else(|| windows_error("Direct3D 11 created no probe staging buffer"))?;
    Ok(ProbeBuffer {
        uav,
        buffer,
        staging,
        total_bytes,
    })
}

pub(super) fn read_probe_buffer(
    context: &ID3D11DeviceContext,
    probe: &ProbeBuffer,
) -> Result<Vec<u8>, Error> {
    unsafe { context.CopyResource(&probe.staging, &probe.buffer) };
    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
    unsafe {
        context
            .Map(&probe.staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
            .map_err(|error| {
                windows_error(format!("Direct3D 11 probe buffer Map failed: {error}"))
            })?;
    }
    let outcome = if mapped.pData.is_null() {
        Err(windows_error(
            "Direct3D 11 probe buffer Map returned a null pointer",
        ))
    } else {
        let data = unsafe {
            std::slice::from_raw_parts(mapped.pData.cast::<u8>(), probe.total_bytes as usize)
        };
        Ok(data.to_vec())
    };
    unsafe { context.Unmap(&probe.staging, 0) };
    outcome
}
