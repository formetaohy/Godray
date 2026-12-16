use std::collections::BTreeMap;
use std::ffi::CString;

use lampas_core::ObjectId;
use lampas_model::direct3d11 as md;
use lampas_shader::dxbc::signature::{StreamOutputLayout, stream_output_layout};
use windows::Win32::Graphics::Direct3D11::*;
use windows::core::{Interface, PCSTR};

use super::replay::{Scene, execute_frame, windows_error};
use crate::d3d11::Capture;
use crate::file::Error;

pub const TOPOLOGY_CONTROL_POINT_PATCH_LIST_BASE: u32 = 33;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum StreamPrimitiveKind {
    Point,
    Line,
    Triangle,
}

impl StreamPrimitiveKind {
    pub fn vertices(self) -> u32 {
        match self {
            StreamPrimitiveKind::Point => 1,
            StreamPrimitiveKind::Line => 2,
            StreamPrimitiveKind::Triangle => 3,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct StreamPrimitive {
    pub kind: StreamPrimitiveKind,
    pub count: u32,
}

#[derive(Clone, Debug)]
pub struct MeshCapture {
    pub stride: u32,
    pub vertices: u32,
    pub bytes: Vec<u8>,
    pub signature: lampas_shader::dxbc::signature::Signature,
    pub layout: StreamOutputLayout,
    pub primitive: StreamPrimitive,
    pub instances: u32,
    pub topology: u32,
    pub tessellated: bool,
}

#[derive(Clone, Default)]
struct ScanState {
    shaders: [Option<ObjectId>; 6],
    topology: Option<u32>,
}

fn stage_index(stage: md::ShaderStage) -> usize {
    stage.code() as usize
}

fn scan_state(capture: &Capture, state: &mut ScanState, command: &md::Command, depth: u32) {
    match command {
        md::Command::SetShader {
            stage,
            shader,
            class_instances,
        } => {
            let slot = &mut state.shaders[stage_index(*stage)];
            *slot = if class_instances.is_empty() {
                *shader
            } else {
                class_instances.iter().flatten().next().copied()
            };
        }
        md::Command::SetPrimitiveTopology(topology) => state.topology = Some(*topology),
        md::Command::ClearState => *state = ScanState::default(),
        md::Command::ExecuteCommandList {
            list,
            restore_state,
        } => {
            if depth < 8
                && let Some(definition) = capture.command_lists.get(list)
            {
                let mut inner = state.clone();
                for command in &definition.commands {
                    scan_state(capture, &mut inner, command, depth + 1);
                }
                if !*restore_state {
                    *state = inner;
                }
            }
        }
        _ => {}
    }
}

fn resolve_draw_state(
    capture: &Capture,
    state: &ScanState,
    command: &md::Command,
    depth: u32,
) -> Result<ScanState, Error> {
    let mut resolved = state.clone();
    if let md::Command::ExecuteCommandList { list, .. } = command {
        if depth >= 8 {
            return Err(windows_error(
                "Direct3D 11 command list nesting exceeds 8 levels",
            ));
        }
        let definition = capture.command_lists.get(list).ok_or_else(|| {
            windows_error(format!(
                "Direct3D 11 command list {} is missing in capture",
                list.raw()
            ))
        })?;
        for inner in &definition.commands {
            scan_state(capture, &mut resolved, inner, depth + 1);
        }
    }
    Ok(resolved)
}

fn draw_vertices(command: &md::Command) -> Option<(u32, u32)> {
    match command {
        md::Command::Draw {
            vertex_count,
            start_vertex: _,
        } => Some((*vertex_count, 1)),
        md::Command::DrawIndexed { index_count, .. } => Some((*index_count, 1)),
        md::Command::DrawInstanced {
            vertex_count_per_instance,
            instance_count,
            ..
        } => Some((*vertex_count_per_instance, *instance_count)),
        md::Command::DrawIndexedInstanced {
            index_count_per_instance,
            instance_count,
            ..
        } => Some((*index_count_per_instance, *instance_count)),
        _ => None,
    }
}

fn is_mesh_draw(command: &md::Command) -> bool {
    draw_vertices(command).is_some()
        || matches!(
            command,
            md::Command::DrawAuto
                | md::Command::DrawInstancedIndirect { .. }
                | md::Command::DrawIndexedInstancedIndirect { .. }
                | md::Command::ExecuteCommandList { .. }
        )
}

fn primitive_of(topology: u32) -> Option<StreamPrimitive> {
    let (kind, count) = match topology {
        1 => (StreamPrimitiveKind::Point, 1),
        2 | 3 => (StreamPrimitiveKind::Line, 2),
        4 | 5 => (StreamPrimitiveKind::Triangle, 3),
        10 | 11 => (StreamPrimitiveKind::Line, 2),
        12 | 13 => (StreamPrimitiveKind::Triangle, 3),
        _ => return None,
    };
    Some(StreamPrimitive { kind, count })
}

fn gs_stream_primitive(capture: &Capture, gs: ObjectId) -> Result<StreamPrimitive, Error> {
    let shader = capture.shaders.get(&gs).ok_or_else(|| {
        windows_error(format!(
            "Direct3D 11 geometry shader {} is missing in capture",
            gs.raw()
        ))
    })?;
    let vertices = lampas_shader::dxbc::geometry_output_vertices_per_primitive(&shader.bytecode)
        .ok_or_else(|| {
            windows_error(format!(
                "Direct3D 11 geometry shader {} stream output topology cannot be decoded",
                gs.raw()
            ))
        })?;
    let kind = match vertices {
        1 => StreamPrimitiveKind::Point,
        2 => StreamPrimitiveKind::Line,
        _ => StreamPrimitiveKind::Triangle,
    };
    Ok(StreamPrimitive { kind, count: 1 })
}

fn tessellation_primitive(code: &[u8]) -> Result<StreamPrimitive, Error> {
    let domain = lampas_shader::dxbc::tessellator_domain(code).ok_or_else(|| {
        windows_error("Direct3D 11 hull shader tessellator domain cannot be decoded")
    })?;
    let output = lampas_shader::dxbc::tessellator_output_primitive(code).ok_or_else(|| {
        windows_error("Direct3D 11 hull shader tessellator output primitive cannot be decoded")
    })?;
    let kind = match (domain, output) {
        (1, _) | (_, 1) => match output {
            1 => StreamPrimitiveKind::Point,
            _ => StreamPrimitiveKind::Line,
        },
        (_, 2) => StreamPrimitiveKind::Line,
        _ => StreamPrimitiveKind::Triangle,
    };
    if output == 1 {
        return Ok(StreamPrimitive {
            kind: StreamPrimitiveKind::Point,
            count: 1,
        });
    }
    if domain == 1 {
        return Ok(StreamPrimitive {
            kind: StreamPrimitiveKind::Line,
            count: 1,
        });
    }
    Ok(StreamPrimitive { kind, count: 1 })
}

fn read_buffer_region(
    device: &ID3D11Device,
    context: &ID3D11DeviceContext,
    source: &ID3D11Buffer,
    offset: u32,
    bytes: u32,
) -> Result<Vec<u8>, Error> {
    let desc = D3D11_BUFFER_DESC {
        ByteWidth: bytes.max(16),
        Usage: D3D11_USAGE_STAGING,
        BindFlags: D3D11_BIND_FLAG(0),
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
                    "Direct3D 11 staging buffer creation failed: {error}"
                ))
            })?;
    }
    let staging = staging.ok_or_else(|| windows_error("Direct3D 11 created no staging buffer"))?;
    let copy = D3D11_BOX {
        left: offset,
        top: 0,
        front: 0,
        right: offset.saturating_add(bytes),
        bottom: 1,
        back: 1,
    };
    let context_raw = Interface::as_raw(context);
    let vtable = unsafe { &**(context_raw as *const *const ID3D11DeviceContext_Vtbl) };
    unsafe {
        (vtable.CopySubresourceRegion)(
            context_raw,
            Interface::as_raw(&staging),
            0,
            0,
            0,
            0,
            Interface::as_raw(source),
            0,
            &copy,
        );
    }
    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
    unsafe {
        (vtable.Map)(
            context_raw,
            Interface::as_raw(&staging),
            0,
            D3D11_MAP_READ,
            0,
            Some(&mut mapped),
        )
        .map_err(|error| windows_error(format!("Direct3D 11 staging map failed: {error}")))?;
    }
    let mut out = vec![0u8; bytes as usize];
    unsafe {
        std::ptr::copy_nonoverlapping(
            (mapped.pData as *const u8).add(0),
            out.as_mut_ptr(),
            bytes as usize,
        );
        (vtable.Unmap)(context_raw, Interface::as_raw(&staging), 0);
    }
    Ok(out)
}

fn indirect_arguments(
    scene: &Scene,
    command: &md::Command,
) -> Result<Option<(u32, u32)>, Error> {
    let (buffer, offset, indexed) = match command {
        md::Command::DrawInstancedIndirect { buffer, offset } => (*buffer, *offset, false),
        md::Command::DrawIndexedInstancedIndirect { buffer, offset } => (*buffer, *offset, true),
        _ => return Ok(None),
    };
    let raw = scene.resource_raw(buffer)?;
    let source = ID3D11Buffer::from_raw_borrowed(&raw)
        .ok_or_else(|| windows_error("Direct3D 11 indirect argument buffer is not a buffer"))?
        .clone();
    let bytes = read_buffer_region(
        &scene.device,
        &scene.context,
        &source,
        offset,
        if indexed { 20 } else { 16 },
    )?;
    let count = u32::from_le_bytes(bytes[0..4].try_into().expect("four bytes"));
    let instances = u32::from_le_bytes(bytes[4..8].try_into().expect("four bytes"));
    Ok(Some((count, instances)))
}

pub fn capture_mesh(
    capture: &Capture,
    frame: u32,
    event: u32,
    validate: bool,
) -> Result<MeshCapture, Error> {
    let frame_entry = capture.check_replayable(frame)?;
    if event == 0 || event as usize > frame_entry.commands.len() {
        return Err(windows_error(format!(
            "Direct3D 11 frame {frame} has no event {event}"
        )));
    }
    let commands = &frame_entry.commands;
    let target = &commands[event as usize - 1];
    if !is_mesh_draw(target) {
        return Err(windows_error(format!(
            "Direct3D 11 event {event} is not a draw"
        )));
    }
    let mut scan = ScanState::default();
    for command in commands.iter().take(event as usize - 1) {
        scan_state(capture, &mut scan, command, 0);
    }
    let state = resolve_draw_state(capture, &scan, target, 0)?;
    let gs = state.shaders[stage_index(md::ShaderStage::Geometry)];
    let ds = state.shaders[stage_index(md::ShaderStage::Domain)];
    let hs = state.shaders[stage_index(md::ShaderStage::Hull)];
    let vs = state
        .shaders[stage_index(md::ShaderStage::Vertex)]
        .ok_or_else(|| windows_error("Direct3D 11 draw has no vertex shader bound"))?;
    let topology = state.topology.ok_or_else(|| {
        windows_error("Direct3D 11 draw has no primitive topology bound")
    })?;
    let (source_shader, source_stage) = match (gs, ds) {
        (Some(gs), _) => (gs, md::ShaderStage::Geometry),
        (None, Some(ds)) => (ds, md::ShaderStage::Domain),
        (None, None) => (vs, md::ShaderStage::Vertex),
    };
    let tessellated = ds.is_some() && gs.is_none();
    let shader = capture.shaders.get(&source_shader).ok_or_else(|| {
        windows_error(format!(
            "Direct3D 11 shader {} is missing in capture",
            source_shader.raw()
        ))
    })?;
    let signature = lampas_shader::dxbc::signature::output_signature(&shader.bytecode)
        .map_err(|error| {
            windows_error(format!(
                "Direct3D 11 shader {} output signature cannot be decoded: {error}",
                source_shader.raw()
            ))
        })?;
    let layout = stream_output_layout(&signature)?;
    let primitive = if gs.is_some() {
        let gs_id = gs.expect("geometry shader checked");
        if let Some(shader) = capture.shaders.get(&gs_id)
            && let Some(declaration) = &shader.stream_output
            && declaration.elements.iter().any(|element| element.stream != 0)
        {
            return Err(windows_error(
                "Direct3D 11 geometry shaders with multiple output streams cannot be exported",
            ));
        }
        gs_stream_primitive(capture, gs.expect("geometry shader checked"))?
    } else if tessellated {
        if topology < TOPOLOGY_CONTROL_POINT_PATCH_LIST_BASE {
            return Err(windows_error(
                "Direct3D 11 tessellated draw does not use a patch list topology",
            ));
        }
        let hs_shader = hs.and_then(|hs| capture.shaders.get(&hs)).ok_or_else(|| {
            windows_error("Direct3D 11 tessellated draw has no hull shader bound")
        })?;
        tessellation_primitive(&hs_shader.bytecode)?
    } else {
        primitive_of(topology).ok_or_else(|| {
            windows_error(format!(
                "Direct3D 11 primitive topology {topology} cannot be exported"
            ))
        })?
    };
    let mut vertices_per_instance = match draw_vertices(target) {
        Some((count, _)) => Some(count),
        None => None,
    };
    let mut instances = match draw_vertices(target) {
        Some((_, count)) => count,
        None => 0,
    };
    let mut scene = Scene::new(capture, validate)?;
    scene.apply_initial_tile_mappings(capture, frame)?;
    scene.upload_start(capture, frame)?;
    execute_frame(&mut scene, capture, &commands[..event as usize - 1])?;
    if vertices_per_instance.is_none() {
        if matches!(target, md::Command::DrawAuto) {
            return Err(windows_error(
                "Direct3D 11 DrawAuto post-transform export is not supported",
            ));
        }
        if matches!(target, md::Command::ExecuteCommandList { .. }) {
            return Err(windows_error(
                "Direct3D 11 post-transform export of draws inside command lists is not supported",
            ));
        }
        let Some((count, count_instances)) = indirect_arguments(&scene, target)? else {
            return Err(windows_error(format!(
                "Direct3D 11 event {event} is not a draw"
            )));
        };
        vertices_per_instance = Some(count);
        instances = count_instances;
    }
    if instances == 0 {
        return Err(windows_error("Direct3D 11 draw has zero instances"));
    }
    let input_vertices = vertices_per_instance.unwrap_or(0);
    let input_primitives = if input_vertices > 0 {
        let per_primitive = u64::from(primitive.kind.vertices());
        let total = u64::from(input_vertices) * u64::from(instances);
        Some(total.div_ceil(per_primitive))
    } else {
        None
    };
    let query_desc = D3D11_QUERY_DESC {
        Query: D3D11_QUERY_SO_STATISTICS_STREAM0,
        MiscFlags: 0,
    };
    let mut query: Option<ID3D11Query> = None;
    unsafe {
        scene
            .device
            .CreateQuery(&query_desc, Some(&mut query))
            .map_err(|error| {
                windows_error(format!(
                    "Direct3D 11 stream output statistics query creation failed: {error}"
                ))
            })?;
    }
    let query = query.ok_or_else(|| {
        windows_error("Direct3D 11 stream output statistics query creation returned no query")
    })?;
    let stride = layout.stride;
    let capacity = match input_primitives {
        Some(primitives) => primitives * u64::from(primitive.kind.vertices()),
        None => u64::from(input_vertices.max(1)) * u64::from(instances) * 64,
    };
    let capacity = capacity.max(1024).min(1u64 << 28);
    let buffer_bytes = capacity * u64::from(stride);
    let mut so_buffer: Option<ID3D11Buffer> = None;
    let desc = D3D11_BUFFER_DESC {
        ByteWidth: u32::try_from(buffer_bytes)
            .map_err(|_| windows_error("Direct3D 11 stream output buffer size overflows"))?,
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: D3D11_BIND_STREAM_OUTPUT.0 as u32,
        CPUAccessFlags: 0,
        MiscFlags: 0,
        StructureByteStride: 0,
    };
    unsafe {
        scene
            .device
            .CreateBuffer(&desc, None, Some(&mut so_buffer))
            .map_err(|error| {
                windows_error(format!(
                    "Direct3D 11 stream output capture buffer creation failed: {error}"
                ))
            })?;
    }
    let so_buffer = so_buffer
        .ok_or_else(|| windows_error("Direct3D 11 created no stream output capture buffer"))?;
    let names: Vec<CString> = layout
        .entry
        .iter()
        .map(|entry| {
            if entry.is_gap() {
                CString::new("$SKIP").expect("static string")
            } else {
                CString::new(entry.semantic.as_str()).map_err(|_| {
                    windows_error("Direct3D 11 output semantic contains an embedded NUL")
                })
            }
        })
        .collect::<Result<_, Error>>()?;
    let entries: Vec<D3D11_SO_DECLARATION_ENTRY> = layout
        .entry
        .iter()
        .zip(names.iter())
        .map(|(entry, name)| D3D11_SO_DECLARATION_ENTRY {
            Stream: 0,
            SemanticName: PCSTR(name.as_ptr().cast()),
            SemanticIndex: entry.index,
            StartComponent: entry.start_component,
            ComponentCount: entry.component_count,
            OutputSlot: 0,
        })
        .collect();
    let strides = [stride];
    let mut so_shader: Option<ID3D11GeometryShader> = None;
    let bytecode: &[u8] = match gs {
        Some(gs) => &capture
            .shaders
            .get(&gs)
            .expect("geometry shader checked")
            .bytecode,
        None => &[],
    };
    unsafe {
        scene
            .device
            .CreateGeometryShaderWithStreamOutput(
                bytecode,
                Some(&entries),
                Some(&strides),
                0,
                None,
                Some(&mut so_shader),
            )
            .map_err(|error| {
                windows_error(format!(
                    "Direct3D 11 stream output geometry shader creation failed: {error}"
                ))
            })?;
    }
    let so_shader = so_shader
        .ok_or_else(|| windows_error("Direct3D 11 created no stream output geometry shader"))?;
    let context = scene.context.clone();
    let context_raw = Interface::as_raw(&context);
    let vtable = unsafe { &**(context_raw as *const *const ID3D11DeviceContext_Vtbl) };
    let so_raw = Interface::as_raw(&so_buffer);
    unsafe {
        (vtable.GSSetShader)(
            context_raw,
            Interface::as_raw(&so_shader),
            std::ptr::null(),
            0,
        );
        (vtable.PSSetShader)(context_raw, std::ptr::null_mut(), std::ptr::null(), 0);
        (vtable.SOSetTargets)(context_raw, 1, &so_raw, &0u32);
        (vtable.Begin)(context_raw, Interface::as_raw(&query));
    }
    execute_frame(&mut scene, capture, std::slice::from_ref(target))?;
    unsafe {
        (vtable.End)(context_raw, Interface::as_raw(&query));
        (vtable.SOSetTargets)(context_raw, 0, std::ptr::null(), std::ptr::null());
        (vtable.GSSetShader)(context_raw, std::ptr::null_mut(), std::ptr::null(), 0);
    }
    let mut statistics = D3D11_QUERY_DATA_SO_STATISTICS::default();
    let size = u32::try_from(std::mem::size_of::<D3D11_QUERY_DATA_SO_STATISTICS>())
        .expect("Direct3D 11 stream output statistics fit u32");
    loop {
        let result = unsafe {
            (vtable.GetData)(
                context_raw,
                Interface::as_raw(&query),
                (&mut statistics as *mut D3D11_QUERY_DATA_SO_STATISTICS).cast::<std::ffi::c_void>(),
                size,
                0,
            )
        };
        if result.0 == 0 {
            break;
        }
        if result.0 == 1 {
            std::thread::sleep(std::time::Duration::from_micros(10));
            continue;
        }
        return Err(windows_error(format!(
            "Direct3D 11 stream output statistics query failed: 0x{:08x}",
            result.0
        )));
    }
    let per_primitive = u64::from(primitive.kind.vertices());
    let vertices64 = statistics
        .NumPrimitivesWritten
        .checked_mul(per_primitive)
        .ok_or_else(|| windows_error("Direct3D 11 stream output vertex count overflow"))?;
    let vertices = u32::try_from(vertices64)
        .map_err(|_| windows_error("Direct3D 11 stream output vertex count overflows u32"))?;
    if vertices == 0 {
        return Err(windows_error(
            "Direct3D 11 stream output captured no primitives",
        ));
    }
    let needed = u64::from(vertices) * u64::from(stride);
    let bytes = read_buffer_region(
        &scene.device,
        &context,
        &so_buffer,
        0,
        u32::try_from(needed)
            .map_err(|_| windows_error("Direct3D 11 stream output readback size overflows"))?,
    )?;
    Ok(MeshCapture {
        stride,
        vertices,
        bytes,
        signature,
        layout,
        primitive: StreamPrimitive {
            kind: primitive.kind,
            count: primitive.count,
        },
        instances,
        topology,
        tessellated,
    })
}
