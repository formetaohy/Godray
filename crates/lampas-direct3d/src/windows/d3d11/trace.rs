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
    Pixel(ID3D11PixelShader),
    Compute(ID3D11ComputeShader),
}

impl TraceShader {
    fn raw(&self) -> *mut c_void {
        match self {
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
        md::ShaderStage::Pixel if !is_draw_command(command) => {
            return Err(windows_error(format!(
                "Direct3D 11 pixel shader trace requires a draw event, but event {event} is not a draw"
            )));
        }
        md::ShaderStage::Compute if !is_compute_dispatch(command) => {
            return Err(windows_error(format!(
                "Direct3D 11 compute shader trace requires a dispatch event, but event {event} is not a dispatch"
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
    stage: md::ShaderStage,
    bytecode: &[u8],
) -> Result<TraceShader, Error> {
    match stage {
        md::ShaderStage::Pixel => {
            let mut shader: Option<ID3D11PixelShader> = None;
            unsafe {
                device
                    .CreatePixelShader(bytecode, None::<&ID3D11ClassLinkage>, Some(&mut shader))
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
                    .CreateComputeShader(bytecode, None::<&ID3D11ClassLinkage>, Some(&mut shader))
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
        other => Err(windows_error(format!(
            "Direct3D 11 shader trace does not support {} shaders",
            other.name()
        ))),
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
    if !matches!(stage, md::ShaderStage::Pixel | md::ShaderStage::Compute) {
        return Err(windows_error(format!(
            "Direct3D 11 shader trace supports only pixel and compute stages, not {}",
            stage.name()
        )));
    }
    let expected = match stage {
        md::ShaderStage::Pixel => TraceStage::Fragment,
        md::ShaderStage::Compute => TraceStage::Compute,
        _ => unreachable!("validated shader stage"),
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
    if shader.class_linkage.is_some() {
        return Err(windows_error(format!(
            "Direct3D 11 shader {} uses class linkage, which shader trace does not support",
            shader_id.raw()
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
    let alternate = create_trace_shader(&scene.device, stage, &instrumented.bytecode)?;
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
