use std::collections::BTreeMap;
use std::ffi::c_void;

use godray_core::ObjectId;
use godray_model::direct3d::{Rect, Viewport};
use godray_model::direct3d11 as md;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT;
use windows::core::{BOOL, Interface};

fn tracked(
    objects: &BTreeMap<usize, u32>,
    pointer: *mut c_void,
    what: &str,
) -> Result<Option<ObjectId>, String> {
    if pointer.is_null() {
        return Ok(None);
    }
    objects
        .get(&(pointer as usize))
        .copied()
        .map(|id| Some(ObjectId::from_raw(id)))
        .ok_or_else(|| {
            format!(
                "Direct3D 11 initial frame state references untracked {what} 0x{:x}",
                pointer as usize
            )
        })
}

fn collect<T: Interface>(
    objects: &BTreeMap<usize, u32>,
    values: &[Option<T>],
    what: &str,
) -> Result<Vec<Option<ObjectId>>, String> {
    values
        .iter()
        .map(|value| match value {
            Some(value) => tracked(objects, Interface::as_raw(value), what),
            None => Ok(None),
        })
        .collect()
}

fn push_runs(
    commands: &mut Vec<md::Command>,
    ids: &[Option<ObjectId>],
    mut build: impl FnMut(u32, Vec<Option<ObjectId>>) -> md::Command,
) {
    let mut index = 0;
    while index < ids.len() {
        if ids[index].is_none() {
            index += 1;
            continue;
        }
        let start = index;
        let mut run = Vec::new();
        while index < ids.len() {
            let Some(id) = ids[index] else {
                break;
            };
            run.push(Some(id));
            index += 1;
        }
        commands.push(build(start as u32, run));
    }
}

fn push_shader<T: Interface>(
    commands: &mut Vec<md::Command>,
    objects: &BTreeMap<usize, u32>,
    stage: md::ShaderStage,
    shader: Option<T>,
    what: &str,
) -> Result<(), String> {
    let Some(shader) = shader else {
        return Ok(());
    };
    let Some(id) = tracked(objects, Interface::as_raw(&shader), what)? else {
        return Ok(());
    };
    commands.push(md::Command::SetShader {
        stage,
        shader: Some(id),
        class_instances: Vec::new(),
    });
    Ok(())
}

fn collect_constant_buffers(
    commands: &mut Vec<md::Command>,
    objects: &BTreeMap<usize, u32>,
    stage: md::ShaderStage,
    get: impl FnOnce(&mut [Option<ID3D11Buffer>]),
    what: &str,
) -> Result<(), String> {
    let mut buffers: [Option<ID3D11Buffer>;
        D3D11_COMMONSHADER_CONSTANT_BUFFER_API_SLOT_COUNT as usize] = std::array::from_fn(|_| None);
    get(&mut buffers[..]);
    let ids = collect(objects, &buffers, what)?;
    push_runs(commands, &ids, |start_slot, buffers| {
        md::Command::SetConstantBuffers {
            stage,
            start_slot,
            buffers,
        }
    });
    Ok(())
}

fn collect_shader_resources(
    commands: &mut Vec<md::Command>,
    objects: &BTreeMap<usize, u32>,
    stage: md::ShaderStage,
    get: impl FnOnce(&mut [Option<ID3D11ShaderResourceView>]),
    what: &str,
) -> Result<(), String> {
    let mut views: [Option<ID3D11ShaderResourceView>;
        D3D11_COMMONSHADER_INPUT_RESOURCE_SLOT_COUNT as usize] = std::array::from_fn(|_| None);
    get(&mut views[..]);
    let ids = collect(objects, &views, what)?;
    push_runs(commands, &ids, |start_slot, views| {
        md::Command::SetShaderResources {
            stage,
            start_slot,
            views,
        }
    });
    Ok(())
}

fn collect_samplers(
    commands: &mut Vec<md::Command>,
    objects: &BTreeMap<usize, u32>,
    stage: md::ShaderStage,
    get: impl FnOnce(&mut [Option<ID3D11SamplerState>]),
    what: &str,
) -> Result<(), String> {
    let mut samplers: [Option<ID3D11SamplerState>; D3D11_COMMONSHADER_SAMPLER_SLOT_COUNT as usize] =
        std::array::from_fn(|_| None);
    get(&mut samplers[..]);
    let ids = collect(objects, &samplers, what)?;
    push_runs(commands, &ids, |start_slot, samplers| {
        md::Command::SetSamplers {
            stage,
            start_slot,
            samplers,
        }
    });
    Ok(())
}

pub(super) fn capture(
    objects: &BTreeMap<usize, u32>,
    context: &ID3D11DeviceContext,
) -> Result<Vec<md::Command>, String> {
    let mut commands = Vec::new();

    if let Ok(layout) = unsafe { context.IAGetInputLayout() }
        && let Some(id) = tracked(objects, Interface::as_raw(&layout), "input layout")?
    {
        commands.push(md::Command::SetInputLayout(Some(id)));
    }

    let mut buffers: [Option<ID3D11Buffer>; D3D11_IA_VERTEX_INPUT_RESOURCE_SLOT_COUNT as usize] =
        std::array::from_fn(|_| None);
    let mut strides = [0u32; D3D11_IA_VERTEX_INPUT_RESOURCE_SLOT_COUNT as usize];
    let mut offsets = [0u32; D3D11_IA_VERTEX_INPUT_RESOURCE_SLOT_COUNT as usize];
    unsafe {
        context.IAGetVertexBuffers(
            0,
            D3D11_IA_VERTEX_INPUT_RESOURCE_SLOT_COUNT,
            Some(buffers.as_mut_ptr()),
            Some(strides.as_mut_ptr()),
            Some(offsets.as_mut_ptr()),
        )
    };
    let ids = collect(objects, &buffers[..], "vertex buffer")?;
    if let (Some(first), Some(last)) = (
        ids.iter().position(Option::is_some),
        ids.iter().rposition(Option::is_some),
    ) {
        let slots = (first..=last)
            .map(|index| {
                ids[index].map(|resource| md::VertexBufferSlot {
                    resource,
                    offset: offsets[index],
                    stride: strides[index],
                })
            })
            .collect();
        commands.push(md::Command::SetVertexBuffers {
            start_slot: first as u32,
            slots,
        });
    }

    let mut index_buffer: Option<ID3D11Buffer> = None;
    let mut index_format = DXGI_FORMAT(0);
    let mut index_offset = 0u32;
    unsafe {
        context.IAGetIndexBuffer(
            Some(std::ptr::from_mut(&mut index_buffer)),
            Some(std::ptr::from_mut(&mut index_format)),
            Some(std::ptr::from_mut(&mut index_offset)),
        )
    };
    if let Some(buffer) = index_buffer
        && let Some(id) = tracked(objects, Interface::as_raw(&buffer), "index buffer")?
    {
        commands.push(md::Command::SetIndexBuffer {
            resource: Some(id),
            format: index_format.0 as u32,
            offset: index_offset,
        });
    }

    let topology = unsafe { context.IAGetPrimitiveTopology() };
    if topology.0 != 0 {
        commands.push(md::Command::SetPrimitiveTopology(topology.0 as u32));
    }

    let mut vertex: Option<ID3D11VertexShader> = None;
    unsafe { context.VSGetShader(&mut vertex, None, None) };
    push_shader(
        &mut commands,
        objects,
        md::ShaderStage::Vertex,
        vertex,
        "vertex shader",
    )?;
    let mut pixel: Option<ID3D11PixelShader> = None;
    unsafe { context.PSGetShader(&mut pixel, None, None) };
    push_shader(
        &mut commands,
        objects,
        md::ShaderStage::Pixel,
        pixel,
        "pixel shader",
    )?;
    let mut compute: Option<ID3D11ComputeShader> = None;
    unsafe { context.CSGetShader(&mut compute, None, None) };
    push_shader(
        &mut commands,
        objects,
        md::ShaderStage::Compute,
        compute,
        "compute shader",
    )?;
    let mut geometry: Option<ID3D11GeometryShader> = None;
    unsafe { context.GSGetShader(&mut geometry, None, None) };
    push_shader(
        &mut commands,
        objects,
        md::ShaderStage::Geometry,
        geometry,
        "geometry shader",
    )?;
    let mut hull: Option<ID3D11HullShader> = None;
    unsafe { context.HSGetShader(&mut hull, None, None) };
    push_shader(
        &mut commands,
        objects,
        md::ShaderStage::Hull,
        hull,
        "hull shader",
    )?;
    let mut domain: Option<ID3D11DomainShader> = None;
    unsafe { context.DSGetShader(&mut domain, None, None) };
    push_shader(
        &mut commands,
        objects,
        md::ShaderStage::Domain,
        domain,
        "domain shader",
    )?;

    collect_constant_buffers(
        &mut commands,
        objects,
        md::ShaderStage::Vertex,
        |buffers| unsafe { context.VSGetConstantBuffers(0, Some(buffers)) },
        "vertex shader constant buffer",
    )?;
    collect_constant_buffers(
        &mut commands,
        objects,
        md::ShaderStage::Pixel,
        |buffers| unsafe { context.PSGetConstantBuffers(0, Some(buffers)) },
        "pixel shader constant buffer",
    )?;
    collect_constant_buffers(
        &mut commands,
        objects,
        md::ShaderStage::Geometry,
        |buffers| unsafe { context.GSGetConstantBuffers(0, Some(buffers)) },
        "geometry shader constant buffer",
    )?;
    collect_constant_buffers(
        &mut commands,
        objects,
        md::ShaderStage::Hull,
        |buffers| unsafe { context.HSGetConstantBuffers(0, Some(buffers)) },
        "hull shader constant buffer",
    )?;
    collect_constant_buffers(
        &mut commands,
        objects,
        md::ShaderStage::Domain,
        |buffers| unsafe { context.DSGetConstantBuffers(0, Some(buffers)) },
        "domain shader constant buffer",
    )?;
    collect_constant_buffers(
        &mut commands,
        objects,
        md::ShaderStage::Compute,
        |buffers| unsafe { context.CSGetConstantBuffers(0, Some(buffers)) },
        "compute shader constant buffer",
    )?;

    collect_shader_resources(
        &mut commands,
        objects,
        md::ShaderStage::Vertex,
        |views| unsafe { context.VSGetShaderResources(0, Some(views)) },
        "vertex shader resource view",
    )?;
    collect_shader_resources(
        &mut commands,
        objects,
        md::ShaderStage::Pixel,
        |views| unsafe { context.PSGetShaderResources(0, Some(views)) },
        "pixel shader resource view",
    )?;
    collect_shader_resources(
        &mut commands,
        objects,
        md::ShaderStage::Geometry,
        |views| unsafe { context.GSGetShaderResources(0, Some(views)) },
        "geometry shader resource view",
    )?;
    collect_shader_resources(
        &mut commands,
        objects,
        md::ShaderStage::Hull,
        |views| unsafe { context.HSGetShaderResources(0, Some(views)) },
        "hull shader resource view",
    )?;
    collect_shader_resources(
        &mut commands,
        objects,
        md::ShaderStage::Domain,
        |views| unsafe { context.DSGetShaderResources(0, Some(views)) },
        "domain shader resource view",
    )?;
    collect_shader_resources(
        &mut commands,
        objects,
        md::ShaderStage::Compute,
        |views| unsafe { context.CSGetShaderResources(0, Some(views)) },
        "compute shader resource view",
    )?;

    collect_samplers(
        &mut commands,
        objects,
        md::ShaderStage::Vertex,
        |samplers| unsafe { context.VSGetSamplers(0, Some(samplers)) },
        "vertex shader sampler",
    )?;
    collect_samplers(
        &mut commands,
        objects,
        md::ShaderStage::Pixel,
        |samplers| unsafe { context.PSGetSamplers(0, Some(samplers)) },
        "pixel shader sampler",
    )?;
    collect_samplers(
        &mut commands,
        objects,
        md::ShaderStage::Geometry,
        |samplers| unsafe { context.GSGetSamplers(0, Some(samplers)) },
        "geometry shader sampler",
    )?;
    collect_samplers(
        &mut commands,
        objects,
        md::ShaderStage::Hull,
        |samplers| unsafe { context.HSGetSamplers(0, Some(samplers)) },
        "hull shader sampler",
    )?;
    collect_samplers(
        &mut commands,
        objects,
        md::ShaderStage::Domain,
        |samplers| unsafe { context.DSGetSamplers(0, Some(samplers)) },
        "domain shader sampler",
    )?;
    collect_samplers(
        &mut commands,
        objects,
        md::ShaderStage::Compute,
        |samplers| unsafe { context.CSGetSamplers(0, Some(samplers)) },
        "compute shader sampler",
    )?;

    let mut uavs: [Option<ID3D11UnorderedAccessView>; D3D11_PS_CS_UAV_REGISTER_COUNT as usize] =
        std::array::from_fn(|_| None);
    unsafe { context.CSGetUnorderedAccessViews(0, Some(&mut uavs[..])) };
    let ids = collect(objects, &uavs[..], "unordered access view")?;
    if let Some(last) = ids.iter().rposition(Option::is_some) {
        commands.push(md::Command::SetUnorderedAccessViews {
            start_slot: 0,
            views: ids[..=last].to_vec(),
            initial_counts: Vec::new(),
        });
    }

    let mut targets: [Option<ID3D11RenderTargetView>;
        D3D11_SIMULTANEOUS_RENDER_TARGET_COUNT as usize] = std::array::from_fn(|_| None);
    let mut depth: Option<ID3D11DepthStencilView> = None;
    unsafe {
        context.OMGetRenderTargets(Some(&mut targets[..]), Some(std::ptr::from_mut(&mut depth)))
    };
    let ids = collect(objects, &targets[..], "render target view")?;
    let render_targets = match ids.iter().rposition(Option::is_some) {
        Some(last) => ids[..=last].to_vec(),
        None => Vec::new(),
    };
    let depth_stencil = match &depth {
        Some(view) => tracked(objects, Interface::as_raw(view), "depth stencil view")?,
        None => None,
    };
    if !render_targets.is_empty() || depth_stencil.is_some() {
        commands.push(md::Command::SetRenderTargets {
            render_targets,
            depth_stencil,
        });
    }

    let mut blend: Option<ID3D11BlendState> = None;
    let mut blend_factor = [0.0f32; 4];
    let mut sample_mask = 0u32;
    unsafe {
        context.OMGetBlendState(
            Some(std::ptr::from_mut(&mut blend)),
            Some(&mut blend_factor),
            Some(std::ptr::from_mut(&mut sample_mask)),
        )
    };
    let blend_id = match &blend {
        Some(state) => tracked(objects, Interface::as_raw(state), "blend state")?,
        None => None,
    };
    if blend_id.is_some() || sample_mask != u32::MAX {
        commands.push(md::Command::SetBlendState {
            state: blend_id,
            factor: blend_factor,
            sample_mask,
        });
    }

    let mut depth_stencil_state: Option<ID3D11DepthStencilState> = None;
    let mut stencil_ref = 0u32;
    unsafe {
        context.OMGetDepthStencilState(
            Some(std::ptr::from_mut(&mut depth_stencil_state)),
            Some(std::ptr::from_mut(&mut stencil_ref)),
        )
    };
    if let Some(state) = depth_stencil_state
        && let Some(id) = tracked(objects, Interface::as_raw(&state), "depth stencil state")?
    {
        commands.push(md::Command::SetDepthStencilState {
            state: Some(id),
            stencil_ref,
        });
    }

    if let Ok(rasterizer) = unsafe { context.RSGetState() }
        && let Some(id) = tracked(objects, Interface::as_raw(&rasterizer), "rasterizer state")?
    {
        commands.push(md::Command::SetRasterizerState(Some(id)));
    }

    let mut viewports = [D3D11_VIEWPORT::default(); 16];
    let mut viewport_count = viewports.len() as u32;
    unsafe { context.RSGetViewports(&mut viewport_count, Some(viewports.as_mut_ptr())) };
    let viewport_count = (viewport_count as usize).min(viewports.len());
    if viewport_count != 0 {
        commands.push(md::Command::SetViewports(
            viewports[..viewport_count]
                .iter()
                .map(|viewport| Viewport {
                    top_left_x: viewport.TopLeftX,
                    top_left_y: viewport.TopLeftY,
                    width: viewport.Width,
                    height: viewport.Height,
                    min_depth: viewport.MinDepth,
                    max_depth: viewport.MaxDepth,
                })
                .collect(),
        ));
    }

    let mut rects = [windows::Win32::Foundation::RECT::default(); 16];
    let mut rect_count = rects.len() as u32;
    unsafe { context.RSGetScissorRects(&mut rect_count, Some(rects.as_mut_ptr())) };
    let rect_count = (rect_count as usize).min(rects.len());
    if rect_count != 0 {
        commands.push(md::Command::SetScissorRects(
            rects[..rect_count]
                .iter()
                .map(|rect| Rect {
                    left: rect.left,
                    top: rect.top,
                    right: rect.right,
                    bottom: rect.bottom,
                })
                .collect(),
        ));
    }

    let mut predicate: Option<ID3D11Predicate> = None;
    let mut predicate_value = BOOL(0);
    unsafe {
        context.GetPredication(
            Some(std::ptr::from_mut(&mut predicate)),
            Some(std::ptr::from_mut(&mut predicate_value)),
        )
    };
    if let Some(predicate) = predicate
        && let Some(id) = tracked(objects, Interface::as_raw(&predicate), "predicate")?
    {
        commands.push(md::Command::SetPredication {
            predicate: Some(id),
            value: predicate_value.as_bool(),
        });
    }

    Ok(commands)
}
