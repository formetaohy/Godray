use std::ffi::c_void;

use lampas_core::ObjectId;
use lampas_model::direct3d11 as md;
use lampas_shader::dxbc::trace as dxbc_trace;
use lampas_shader::trace::{Invocation, Trace, TraceStage, decode_records};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_R32_TYPELESS;
use windows::core::Interface;

use crate::file::Error;

use super::replay::{Scene, SceneTrace, is_draw_command};

fn windows_error(message: impl Into<String>) -> Error {
    Error::Windows(message.into())
}

enum TraceShader {
    Vertex(ID3D11VertexShader),
    Geometry(ID3D11GeometryShader),
    Hull(ID3D11HullShader),
    Domain(ID3D11DomainShader),
    Pixel(ID3D11PixelShader),
    Compute(ID3D11ComputeShader),
}

impl TraceShader {
    fn raw(&self) -> *mut c_void {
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

fn is_compute_dispatch(command: &md::Command) -> bool {
    matches!(
        command,
        md::Command::Dispatch { .. } | md::Command::DispatchIndirect { .. }
    )
}

fn scan_bound_shader(
    capture: &crate::d3d11::Capture,
    commands: &[md::Command],
    stage: md::ShaderStage,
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
                scan_bound_shader(capture, &definition.commands, stage, bound)?;
                if *restore_state {
                    *bound = saved;
                }
            }
            md::Command::SwapDeviceContextState { .. } => {
                return Err(windows_error(
                    "Direct3D 11 shader trace cannot follow a device context state swap",
                ));
            }
            _ => {}
        }
    }
    Ok(())
}

fn resolve_bound_shader(
    capture: &crate::d3d11::Capture,
    frame: u32,
    event: u32,
    stage: md::ShaderStage,
) -> Result<ObjectId, Error> {
    let frame_entry = capture.check_replayable(frame)?;
    if event == 0 {
        return Err(windows_error(
            "Direct3D 11 shader trace event ids start at 1",
        ));
    }
    let index = usize::try_from(event - 1)
        .ok()
        .filter(|index| *index < frame_entry.commands.len())
        .ok_or_else(|| windows_error(format!("Direct3D 11 frame {frame} has no event {event}")))?;
    let command = &frame_entry.commands[index];
    match stage {
        md::ShaderStage::Compute if !is_compute_dispatch(command) => {
            return Err(windows_error(format!(
                "Direct3D 11 {} shader trace requires a dispatch event, but event {event} is not a dispatch",
                stage.name()
            )));
        }
        md::ShaderStage::Pixel
        | md::ShaderStage::Vertex
        | md::ShaderStage::Geometry
        | md::ShaderStage::Hull
        | md::ShaderStage::Domain
            if !is_draw_command(command) =>
        {
            return Err(windows_error(format!(
                "Direct3D 11 {} shader trace requires a draw event, but event {event} is not a draw",
                stage.name()
            )));
        }
        _ => {}
    }
    let mut bound = None;
    scan_bound_shader(capture, &frame_entry.commands[..index], stage, &mut bound)?;
    bound.ok_or_else(|| {
        windows_error(format!(
            "Direct3D 11 event {event} has no bound {} shader",
            stage.name()
        ))
    })
}

fn create_trace_shader(
    device: &ID3D11Device,
    shader: &md::Shader,
    bytecode: &[u8],
    linkage: Option<&ID3D11ClassLinkage>,
) -> Result<TraceShader, Error> {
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
            Ok(TraceShader::Vertex(out.ok_or_else(|| {
                windows_error("Direct3D 11 created no instrumented vertex shader")
            })?))
        }
        md::ShaderStage::Geometry => {
            let mut out: Option<ID3D11GeometryShader> = None;
            if let Some(declaration) = &shader.stream_output {
                let names: Vec<std::ffi::CString> = declaration
                    .elements
                    .iter()
                    .map(|element| {
                        std::ffi::CString::new(element.semantic_name.as_str()).map_err(|_| {
                            windows_error(
                                "Direct3D 11 trace geometry shader has an embedded NUL in a stream output semantic",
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
            Ok(TraceShader::Geometry(out.ok_or_else(|| {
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
            Ok(TraceShader::Hull(out.ok_or_else(|| {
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
            Ok(TraceShader::Domain(out.ok_or_else(|| {
                windows_error("Direct3D 11 created no instrumented domain shader")
            })?))
        }
        md::ShaderStage::Pixel => {
            let mut shader: Option<ID3D11PixelShader> = None;
            unsafe {
                device
                    .CreatePixelShader(bytecode, linkage, Some(&mut shader))
                    .map_err(|error| {
                        windows_error(format!(
                            "Direct3D 11 instrumented pixel shader creation failed: {error}"
                        ))
                    })?;
            }
            Ok(TraceShader::Pixel(shader.ok_or_else(|| {
                windows_error("Direct3D 11 created no instrumented pixel shader")
            })?))
        }
        md::ShaderStage::Compute => {
            let mut shader: Option<ID3D11ComputeShader> = None;
            unsafe {
                device
                    .CreateComputeShader(bytecode, linkage, Some(&mut shader))
                    .map_err(|error| {
                        windows_error(format!(
                            "Direct3D 11 instrumented compute shader creation failed: {error}"
                        ))
                    })?;
            }
            Ok(TraceShader::Compute(shader.ok_or_else(|| {
                windows_error("Direct3D 11 created no instrumented compute shader")
            })?))
        }
    }
}

fn create_trace_buffer(
    device: &ID3D11Device,
    total_bytes: u32,
) -> Result<(ID3D11Buffer, ID3D11UnorderedAccessView, ID3D11Buffer), Error> {
    let sentinel = vec![0xffu8; total_bytes as usize];
    let initial = D3D11_SUBRESOURCE_DATA {
        pSysMem: sentinel.as_ptr().cast(),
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
            .CreateBuffer(&desc, Some(&initial), Some(&mut buffer))
            .map_err(|error| {
                windows_error(format!("Direct3D 11 trace buffer creation failed: {error}"))
            })?;
    }
    let buffer = buffer.ok_or_else(|| windows_error("Direct3D 11 created no trace buffer"))?;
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
                windows_error(format!("Direct3D 11 trace UAV creation failed: {error}"))
            })?;
    }
    let uav = uav.ok_or_else(|| windows_error("Direct3D 11 created no trace UAV"))?;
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
                    "Direct3D 11 trace staging buffer creation failed: {error}"
                ))
            })?;
    }
    let staging =
        staging.ok_or_else(|| windows_error("Direct3D 11 created no trace staging buffer"))?;
    Ok((buffer, uav, staging))
}

fn read_trace_buffer(
    context: &ID3D11DeviceContext,
    buffer: &ID3D11Buffer,
    staging: &ID3D11Buffer,
    total_bytes: u32,
) -> Result<Vec<u8>, Error> {
    unsafe { context.CopyResource(staging, buffer) };
    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
    unsafe {
        context
            .Map(staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
            .map_err(|error| {
                windows_error(format!("Direct3D 11 trace buffer Map failed: {error}"))
            })?;
    }
    let outcome = if mapped.pData.is_null() {
        Err(windows_error(
            "Direct3D 11 trace buffer Map returned a null pointer",
        ))
    } else {
        let data =
            unsafe { std::slice::from_raw_parts(mapped.pData.cast::<u8>(), total_bytes as usize) };
        Ok(data.to_vec())
    };
    unsafe { context.Unmap(staging, 0) };
    outcome
}

pub fn shader_trace(
    capture: &crate::d3d11::Capture,
    frame: u32,
    event: u32,
    stage: md::ShaderStage,
    invocation: Invocation,
    validate: bool,
    capacity: u32,
) -> Result<Trace, Error> {
    let expected = match stage {
        md::ShaderStage::Vertex => TraceStage::Vertex,
        md::ShaderStage::Geometry => TraceStage::Geometry,
        md::ShaderStage::Hull => TraceStage::TessellationControl,
        md::ShaderStage::Domain => TraceStage::TessellationEvaluation,
        md::ShaderStage::Pixel => TraceStage::Fragment,
        md::ShaderStage::Compute => TraceStage::Compute,
    };
    if invocation.stage() != expected {
        return Err(windows_error(
            "Direct3D 11 shader trace stage does not match its invocation",
        ));
    }
    let shader_id = resolve_bound_shader(capture, frame, event, stage)?;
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
    let instrumented =
        dxbc_trace::instrument(&shader.bytecode, invocation, capacity).map_err(|error| {
            windows_error(format!("Direct3D 11 shader trace instrumentation: {error}"))
        })?;
    let frame_entry = capture.check_replayable(frame)?;
    let total_bytes =
        u32::try_from((u64::from(capacity) + 1) * u64::from(dxbc_trace::RECORD_BYTES))
            .map_err(|_| windows_error("Direct3D 11 trace buffer size exceeds 4 GiB"))?;
    let mut scene = Scene::new(capture, validate)?;
    scene.apply_initial_tile_mappings(capture, frame)?;
    scene.upload_start(capture, frame)?;
    let linkage = match shader.class_linkage {
        Some(id) => Some(scene.class_linkage(id)?),
        None => None,
    };
    let alternate = create_trace_shader(
        &scene.device,
        shader,
        &instrumented.bytecode,
        linkage.as_ref(),
    )?;
    let (buffer, uav, staging) = create_trace_buffer(&scene.device, total_bytes)?;
    scene.trace = Some(SceneTrace {
        stage,
        shader: shader_id,
        alternate: alternate.raw(),
        uav,
        slot: instrumented.uav_slot,
        event: event as usize,
    });
    let context = scene.context.clone();
    scene.execute_commands(
        capture,
        &context,
        &frame_entry.commands,
        None,
        Some(event as usize),
        None,
    )?;
    let bytes = read_trace_buffer(&context, &buffer, &staging, total_bytes)?;
    drop(alternate);
    if let Some(report) = scene.validation()
        && report.errors > 0
    {
        return Err(windows_error(format!(
            "Direct3D 11 shader trace raised {} validation error(s): {}",
            report.errors,
            report.messages.join("\n")
        )));
    }
    let (records, truncated) = decode_records(&instrumented.points, &bytes, capacity)
        .map_err(|error| windows_error(format!("Direct3D 11 shader trace decoding: {error}")))?;
    Ok(Trace {
        pipeline: ObjectId::NONE,
        shader: shader_id,
        stage: expected,
        invocation,
        points: instrumented.points,
        records,
        capacity,
        truncated,
    })
}

pub struct VertexOutputOutcome {
    pub output: lampas_shader::vsout::VertexOutput,
    pub bytes: Vec<u8>,
}

pub fn vertex_output(
    capture: &crate::d3d11::Capture,
    frame: u32,
    event: u32,
    validate: bool,
    mapping: &lampas_shader::vsout::VertexMapping,
    slots: u64,
) -> Result<VertexOutputOutcome, Error> {
    let shader_id = resolve_bound_shader(capture, frame, event, md::ShaderStage::Vertex)?;
    let shader = capture.shaders.get(&shader_id).ok_or_else(|| {
        windows_error(format!(
            "Direct3D 11 vertex shader {} is missing",
            shader_id.raw()
        ))
    })?;
    if shader.stage != md::ShaderStage::Vertex {
        return Err(windows_error(format!(
            "Direct3D 11 shader {} is a {} shader, not vertex",
            shader_id.raw(),
            shader.stage.name()
        )));
    }
    let instrumented = lampas_shader::dxbc::vsout::instrument(&shader.bytecode, mapping, 0)
        .map_err(|error| {
            windows_error(format!(
                "Direct3D 11 vertex output instrumentation: {error}"
            ))
        })?;
    let stride = u64::from(instrumented.output.stride.max(1));
    let size = slots
        .checked_mul(stride)
        .ok_or_else(|| windows_error("Direct3D 11 vertex output buffer size overflow"))?;
    let total_bytes = u32::try_from(size.max(1))
        .map_err(|_| windows_error("Direct3D 11 vertex output buffer size exceeds 4 GiB"))?;
    let frame_entry = capture.check_replayable(frame)?;
    let mut scene = Scene::new(capture, validate)?;
    scene.apply_initial_tile_mappings(capture, frame)?;
    scene.upload_start(capture, frame)?;
    let linkage = match shader.class_linkage {
        Some(id) => Some(scene.class_linkage(id)?),
        None => None,
    };
    let alternate = create_trace_shader(
        &scene.device,
        shader,
        &instrumented.bytecode,
        linkage.as_ref(),
    )?;
    let (buffer, uav, staging) = create_trace_buffer(&scene.device, total_bytes)?;
    scene.trace = Some(SceneTrace {
        stage: md::ShaderStage::Vertex,
        shader: shader_id,
        alternate: alternate.raw(),
        uav,
        slot: instrumented.uav_slot,
        event: event as usize,
    });
    let context = scene.context.clone();
    scene.execute_commands(
        capture,
        &context,
        &frame_entry.commands,
        None,
        Some(event as usize),
        None,
    )?;
    let bytes = read_trace_buffer(&context, &buffer, &staging, total_bytes)?;
    drop(alternate);
    if let Some(report) = scene.validation()
        && report.errors > 0
    {
        return Err(windows_error(format!(
            "Direct3D 11 vertex output export raised {} validation error(s): {}",
            report.errors,
            report.messages.join("\n")
        )));
    }
    Ok(VertexOutputOutcome {
        output: instrumented.output,
        bytes,
    })
}
