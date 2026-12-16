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

const VERTEX_CAPACITY_LIMIT: u64 = 1 << 24;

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
    pub strip: bool,
}

#[derive(Clone, Debug)]
pub struct MeshCapture {
    pub stride: u32,
    pub vertices: u32,
    pub bytes: Vec<u8>,
    pub signature: lampas_shader::dxbc::signature::Signature,
    pub layout: StreamOutputLayout,
    pub primitive: StreamPrimitive,
    pub vertices_per_instance: u64,
    pub instances: u32,
    pub topology: u32,
    pub tessellated: bool,
    pub cage_control_points: Option<u32>,
}

#[derive(Clone, Default)]
struct ScanState {
    shaders: [Option<ObjectId>; 6],
    topology: Option<u32>,
    index_buffer: Option<ObjectId>,
    index_format: u32,
    index_offset: u32,
    instanced: bool,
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
            if class_instances.is_empty() {
                *slot = *shader;
            } else {
                *slot = None;
                state.instanced = true;
            }
        }
        md::Command::SetPrimitiveTopology(topology) => state.topology = Some(*topology),
        md::Command::SetIndexBuffer {
            resource,
            format,
            offset,
        } => {
            state.index_buffer = *resource;
            state.index_format = *format;
            state.index_offset = *offset;
        }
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
        md::Command::Draw { vertex_count, .. } => Some((*vertex_count, 1)),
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
        )
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct InputShape {
    pub kind: StreamPrimitiveKind,
    pub strip_vertices: u32,
}

fn input_shape(topology: u32) -> Result<InputShape, Error> {
    let (kind, strip_vertices) = match topology {
        1 => (StreamPrimitiveKind::Point, 0),
        2 => (StreamPrimitiveKind::Line, 0),
        3 => (StreamPrimitiveKind::Line, 2),
        4 => (StreamPrimitiveKind::Triangle, 0),
        5 => (StreamPrimitiveKind::Triangle, 3),
        other => {
            return Err(windows_error(format!(
                "Direct3D 11 primitive topology {other} cannot be exported"
            )));
        }
    };
    Ok(InputShape {
        kind,
        strip_vertices,
    })
}

fn input_primitive(topology: u32) -> Result<StreamPrimitive, Error> {
    let shape = input_shape(topology)?;
    Ok(StreamPrimitive {
        kind: shape.kind,
        strip: shape.strip_vertices != 0,
    })
}

pub fn strip_streamed_vertices(indices: &[u32], strip_vertices: u32, restart: u32) -> u64 {
    let width = u64::from(strip_vertices.max(1));
    let mut run = 0u64;
    let mut streamed = 0u64;
    for &index in indices {
        if index == restart {
            run = 0;
            continue;
        }
        run += 1;
        if run >= width {
            streamed += width;
        }
    }
    streamed
}

pub fn input_streamed_vertices(elements: u64, shape: InputShape) -> u64 {
    let width = u64::from(shape.strip_vertices.max(shape.kind.vertices()).max(1));
    if shape.strip_vertices == 0 {
        elements / width * width
    } else if elements >= width {
        (elements - (width - 1)) * width
    } else {
        0
    }
}

fn input_width(topology: u32) -> Result<u64, Error> {
    let width = match topology {
        1 => 1,
        2 | 3 => 2,
        4 | 5 => 3,
        10 | 11 => 4,
        12 | 13 => 6,
        33..=64 => u64::from(topology - 32),
        other => {
            return Err(windows_error(format!(
                "Direct3D 11 primitive topology {other} cannot be exported"
            )));
        }
    };
    Ok(width)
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
    let strip = lampas_shader::dxbc::geometry_output_is_strip(&shader.bytecode).unwrap_or(true);
    let kind = match vertices {
        1 => StreamPrimitiveKind::Point,
        2 => StreamPrimitiveKind::Line,
        _ => StreamPrimitiveKind::Triangle,
    };
    Ok(StreamPrimitive { kind, strip })
}

fn tessellation_primitive(
    hull: Option<&lampas_shader::dxbc::HullDeclarations>,
) -> Result<StreamPrimitive, Error> {
    let declarations = hull
        .ok_or_else(|| windows_error("Direct3D 11 hull shader declarations cannot be decoded"))?;
    let shape = declarations.output_shape().ok_or_else(|| {
        windows_error("Direct3D 11 hull shader tessellator output primitive cannot be decoded")
    })?;
    let kind = match shape {
        1 => StreamPrimitiveKind::Point,
        2 => StreamPrimitiveKind::Line,
        _ => StreamPrimitiveKind::Triangle,
    };
    Ok(StreamPrimitive { kind, strip: false })
}

fn read_buffer_region_raw(
    device: &ID3D11Device,
    context: &ID3D11DeviceContext,
    source: *mut std::ffi::c_void,
    offset: u32,
    bytes: u32,
) -> Result<Vec<u8>, Error> {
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
            source,
            0,
            &copy,
        );
    }
    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
    let result = unsafe {
        (vtable.Map)(
            context_raw,
            Interface::as_raw(&staging),
            0,
            D3D11_MAP_READ,
            0,
            &mut mapped,
        )
    };
    if result.is_err() {
        return Err(windows_error(format!(
            "Direct3D 11 staging map failed: {result}"
        )));
    }
    let mut out = vec![0u8; bytes as usize];
    unsafe {
        std::ptr::copy_nonoverlapping(mapped.pData.cast::<u8>(), out.as_mut_ptr(), bytes as usize);
        (vtable.Unmap)(context_raw, Interface::as_raw(&staging), 0);
    }
    Ok(out)
}

fn indirect_arguments(
    scene: &Scene,
    command: &md::Command,
) -> Result<Option<(u32, u32, Option<u32>)>, Error> {
    let (buffer, offset, indexed) = match command {
        md::Command::DrawInstancedIndirect { buffer, offset } => (*buffer, *offset, false),
        md::Command::DrawIndexedInstancedIndirect { buffer, offset } => (*buffer, *offset, true),
        _ => return Ok(None),
    };
    let raw = scene.resource_raw(buffer)?;
    let bytes = read_buffer_region_raw(
        &scene.device,
        &scene.context,
        raw,
        offset,
        if indexed { 20 } else { 16 },
    )?;
    let count = u32::from_le_bytes(bytes[0..4].try_into().expect("four bytes"));
    let instances = u32::from_le_bytes(bytes[4..8].try_into().expect("four bytes"));
    let start_index = if indexed {
        Some(u32::from_le_bytes(
            bytes[8..12].try_into().expect("four bytes"),
        ))
    } else {
        None
    };
    Ok(Some((count, instances, start_index)))
}

fn create_stream_object(
    scene: &Scene,
    bytecode: &[u8],
    entries: &[D3D11_SO_DECLARATION_ENTRY],
    strides: &[u32],
) -> Result<ID3D11GeometryShader, Error> {
    let mut shader: Option<ID3D11GeometryShader> = None;
    unsafe {
        scene
            .device
            .CreateGeometryShaderWithStreamOutput(
                bytecode,
                Some(entries),
                Some(strides),
                D3D11_SO_NO_RASTERIZED_STREAM,
                None::<&ID3D11ClassLinkage>,
                Some(&mut shader as *mut Option<ID3D11GeometryShader>),
            )
            .map_err(|error| {
                windows_error(format!(
                    "Direct3D 11 stream output shader creation failed: {error}"
                ))
            })?;
    }
    shader.ok_or_else(|| windows_error("Direct3D 11 created no stream output shader"))
}

fn bind_stream_object(
    vtable: &ID3D11DeviceContext_Vtbl,
    context_raw: *mut std::ffi::c_void,
    shader: &ID3D11GeometryShader,
) {
    unsafe {
        (vtable.GSSetShader)(context_raw, Interface::as_raw(shader), std::ptr::null(), 0);
        (vtable.PSSetShader)(context_raw, std::ptr::null_mut(), std::ptr::null(), 0);
    }
}

fn unbind_stream_object(vtable: &ID3D11DeviceContext_Vtbl, context_raw: *mut std::ffi::c_void) {
    unsafe {
        (vtable.GSSetShader)(context_raw, std::ptr::null_mut(), std::ptr::null(), 0);
    }
}

fn dispatch_draw(
    scene: &Scene,
    vtable: &ID3D11DeviceContext_Vtbl,
    context_raw: *mut std::ffi::c_void,
    topology: u32,
    command: &md::Command,
) -> Result<(), Error> {
    unsafe {
        (vtable.IASetPrimitiveTopology)(
            context_raw,
            windows::Win32::Graphics::Direct3D::D3D_PRIMITIVE_TOPOLOGY(topology as i32),
        );
    }
    match command {
        md::Command::Draw {
            vertex_count,
            start_vertex,
        } => unsafe { (vtable.Draw)(context_raw, *vertex_count, *start_vertex) },
        md::Command::DrawIndexed {
            index_count,
            start_index,
            base_vertex,
        } => unsafe { (vtable.DrawIndexed)(context_raw, *index_count, *start_index, *base_vertex) },
        md::Command::DrawInstanced {
            vertex_count_per_instance,
            instance_count,
            start_vertex,
            start_instance,
        } => unsafe {
            (vtable.DrawInstanced)(
                context_raw,
                *vertex_count_per_instance,
                *instance_count,
                *start_vertex,
                *start_instance,
            )
        },
        md::Command::DrawIndexedInstanced {
            index_count_per_instance,
            instance_count,
            start_index,
            base_vertex,
            start_instance,
        } => unsafe {
            (vtable.DrawIndexedInstanced)(
                context_raw,
                *index_count_per_instance,
                *instance_count,
                *start_index,
                *base_vertex,
                *start_instance,
            )
        },
        md::Command::DrawInstancedIndirect { buffer, offset } => {
            let raw = scene.resource_raw(*buffer)?;
            unsafe { (vtable.DrawInstancedIndirect)(context_raw, raw, *offset) };
        }
        md::Command::DrawIndexedInstancedIndirect { buffer, offset } => {
            let raw = scene.resource_raw(*buffer)?;
            unsafe { (vtable.DrawIndexedInstancedIndirect)(context_raw, raw, *offset) };
        }
        _ => {
            return Err(windows_error(
                "Direct3D 11 post-transform export of draws inside command lists is not supported",
            ));
        }
    }
    Ok(())
}

struct CapturePass {
    vertices: u32,
    bytes: Vec<u8>,
    overflowed: bool,
}

#[allow(clippy::too_many_arguments)]
fn run_pass(
    scene: &mut Scene,
    target: &md::Command,
    topology: u32,
    entries: &[D3D11_SO_DECLARATION_ENTRY],
    strides: &[u32],
    bytecode: &[u8],
    stride: u32,
    capacity: u64,
    vertices_per_primitive: u32,
) -> Result<CapturePass, Error> {
    let shader = create_stream_object(scene, bytecode, entries, strides)?;
    let buffer_bytes = capacity * u64::from(stride);
    let bytes32 = u32::try_from(buffer_bytes)
        .map_err(|_| windows_error("Direct3D 11 stream output buffer size overflows"))?;
    let mut so_buffer: Option<ID3D11Buffer> = None;
    let desc = D3D11_BUFFER_DESC {
        ByteWidth: bytes32,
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
    let context = scene.context.clone();
    let context_raw = Interface::as_raw(&context);
    let vtable = unsafe { &**(context_raw as *const *const ID3D11DeviceContext_Vtbl) };
    let so_raw = Interface::as_raw(&so_buffer);
    let statistics_desc = D3D11_QUERY_DESC {
        Query: D3D11_QUERY_SO_STATISTICS_STREAM0,
        MiscFlags: 0,
    };
    let mut statistics_query: Option<ID3D11Query> = None;
    unsafe {
        scene
            .device
            .CreateQuery(&statistics_desc, Some(&mut statistics_query))
            .map_err(|error| {
                windows_error(format!(
                    "Direct3D 11 stream output statistics query creation failed: {error}"
                ))
            })?;
    }
    let statistics_query = statistics_query
        .ok_or_else(|| windows_error("Direct3D 11 created no stream output statistics query"))?;
    bind_stream_object(vtable, context_raw, &shader);
    unsafe {
        (vtable.SOSetTargets)(context_raw, 1, &so_raw, &0u32);
        (vtable.Begin)(context_raw, Interface::as_raw(&statistics_query));
    }
    dispatch_draw(scene, vtable, context_raw, topology, target)?;
    unsafe {
        (vtable.End)(context_raw, Interface::as_raw(&statistics_query));
        (vtable.SOSetTargets)(context_raw, 0, std::ptr::null(), std::ptr::null());
    }
    unbind_stream_object(vtable, context_raw);
    let event_query = D3D11_QUERY_DESC {
        Query: D3D11_QUERY_EVENT,
        MiscFlags: 0,
    };
    let mut done: Option<ID3D11Query> = None;
    unsafe {
        scene
            .device
            .CreateQuery(&event_query, Some(&mut done))
            .map_err(|error| {
                windows_error(format!(
                    "Direct3D 11 stream output completion query creation failed: {error}"
                ))
            })?;
    }
    let done = done.ok_or_else(|| windows_error("Direct3D 11 created no completion query"))?;
    unsafe {
        (vtable.End)(context_raw, Interface::as_raw(&done));
        (vtable.Flush)(context_raw);
    }
    loop {
        let mut signaled: i32 = 0;
        let result = unsafe {
            (vtable.GetData)(
                context_raw,
                Interface::as_raw(&done),
                (&mut signaled as *mut i32).cast::<std::ffi::c_void>(),
                u32::try_from(std::mem::size_of::<i32>()).expect("bool fits u32"),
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
            "Direct3D 11 stream output completion query failed: 0x{:08x}",
            result.0
        )));
    }
    let statistics = loop {
        let mut statistics_out = D3D11_QUERY_DATA_SO_STATISTICS::default();
        let result = unsafe {
            (vtable.GetData)(
                context_raw,
                Interface::as_raw(&statistics_query),
                (&mut statistics_out as *mut D3D11_QUERY_DATA_SO_STATISTICS)
                    .cast::<std::ffi::c_void>(),
                u32::try_from(std::mem::size_of::<D3D11_QUERY_DATA_SO_STATISTICS>())
                    .expect("Direct3D 11 stream output statistics fit u32"),
                0,
            )
        };
        if result.0 == 0 {
            break statistics_out;
        }
        if result.0 == 1 {
            std::thread::sleep(std::time::Duration::from_micros(10));
            continue;
        }
        return Err(windows_error(format!(
            "Direct3D 11 stream output statistics query failed: 0x{:08x}",
            result.0
        )));
    };
    let vertices64 = statistics
        .NumPrimitivesWritten
        .checked_mul(u64::from(vertices_per_primitive.max(1)))
        .ok_or_else(|| windows_error("Direct3D 11 stream output vertex count overflows"))?;
    let vertices = u32::try_from(vertices64).unwrap_or(u32::MAX);
    let byte_width = u64::from(vertices) * u64::from(stride.max(1));
    let byte_width32 = u32::try_from(byte_width.min(u64::from(u32::MAX)))
        .map_err(|_| windows_error("Direct3D 11 stream output readback size overflows"))?
        .min(bytes32);
    let bytes = if byte_width32 == 0 {
        Vec::new()
    } else {
        read_buffer_region_raw(
            &scene.device,
            &context,
            Interface::as_raw(&so_buffer),
            0,
            byte_width32,
        )?
    };
    let overflowed = statistics.PrimitivesStorageNeeded > statistics.NumPrimitivesWritten;
    Ok(CapturePass {
        vertices,
        bytes,
        overflowed,
    })
}

pub fn capture_mesh(
    capture: &Capture,
    frame: u32,
    event: u32,
    validate: bool,
    cage: bool,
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
    if state.instanced {
        return Err(windows_error(
            "Direct3D 11 draws bound through shader class instances cannot be exported",
        ));
    }
    let gs = state.shaders[stage_index(md::ShaderStage::Geometry)];
    let ds = state.shaders[stage_index(md::ShaderStage::Domain)];
    let hs = state.shaders[stage_index(md::ShaderStage::Hull)];
    let vs = state.shaders[stage_index(md::ShaderStage::Vertex)]
        .ok_or_else(|| windows_error("Direct3D 11 draw has no vertex shader bound"))?;
    let topology = state
        .topology
        .ok_or_else(|| windows_error("Direct3D 11 draw has no primitive topology bound"))?;
    let tessellated = ds.is_some() && gs.is_none() && hs.is_some();
    if cage {
        return Err(windows_error(
            "Direct3D 11 control cage export is impossible through stream output: hull shader output never reaches the stream output stage",
        ));
    }
    let source_shader = match (gs, ds) {
        (Some(gs), _) => gs,
        (None, Some(ds)) => ds,
        (None, None) => vs,
    };
    let shader = capture.shaders.get(&source_shader).ok_or_else(|| {
        windows_error(format!(
            "Direct3D 11 shader {} is missing in capture",
            source_shader.raw()
        ))
    })?;
    let signature = if lampas_shader::dxil::is_dxil_container(&shader.bytecode) {
        let data = lampas_shader::dxil::reflect::parse_runtime_data(&shader.bytecode)
            .map_err(|error| {
                windows_error(format!(
                    "Direct3D 11 shader {} runtime data cannot be decoded: {error}",
                    source_shader.raw()
                ))
            })?
            .ok_or_else(|| {
                windows_error(format!(
                    "Direct3D 11 shader {} has no runtime data chunk",
                    source_shader.raw()
                ))
            })?;
        lampas_shader::dxil::signature::output_signature(&data).map_err(|error| {
            windows_error(format!(
                "Direct3D 11 shader {} output signature cannot be decoded: {error}",
                source_shader.raw()
            ))
        })?
    } else {
        lampas_shader::dxbc::signature::output_signature(&shader.bytecode).map_err(|error| {
            windows_error(format!(
                "Direct3D 11 shader {} output signature cannot be decoded: {error}",
                source_shader.raw()
            ))
        })?
    };
    let layout = stream_output_layout(&signature).map_err(|error| {
        windows_error(format!(
            "Direct3D 11 shader {} stream output layout cannot be built: {error}",
            source_shader.raw()
        ))
    })?;
    let gs_shader = gs.and_then(|gs| capture.shaders.get(&gs));
    let hull = hs
        .and_then(|hs| capture.shaders.get(&hs))
        .and_then(|shader| lampas_shader::dxbc::hull_declarations(&shader.bytecode));
    let primitive = if let Some(gs_id) = gs {
        if let Some(shader) = gs_shader
            && let Some(declaration) = &shader.stream_output
            && declaration
                .elements
                .iter()
                .any(|element| element.stream != 0)
        {
            return Err(windows_error(
                "Direct3D 11 geometry shaders with multiple output streams cannot be exported",
            ));
        }
        gs_stream_primitive(capture, gs_id)?
    } else if tessellated {
        if topology < TOPOLOGY_CONTROL_POINT_PATCH_LIST_BASE {
            return Err(windows_error(
                "Direct3D 11 tessellated draw does not use a patch list topology",
            ));
        }
        tessellation_primitive(hull.as_ref())?
    } else {
        input_primitive(topology)?
    };
    let mut vertices_per_instance = draw_vertices(target).map(|pair| pair.0);
    let mut instances = draw_vertices(target).map_or(0, |pair| pair.1);
    let mut scene = Scene::new(capture, validate)?;
    scene.apply_initial_tile_mappings(capture, frame)?;
    scene.upload_start(capture, frame)?;
    let mut indirect_start_index: Option<u32> = None;
    execute_frame(&mut scene, capture, &commands[..event as usize - 1])?;
    if vertices_per_instance.is_none() {
        if matches!(target, md::Command::DrawAuto) {
            return Err(windows_error(
                "Direct3D 11 DrawAuto post-transform export is not supported",
            ));
        }
        let Some((count, count_instances, start_index)) = indirect_arguments(&scene, target)?
        else {
            return Err(windows_error(format!(
                "Direct3D 11 event {event} is not a draw"
            )));
        };
        vertices_per_instance = Some(count);
        instances = count_instances;
        indirect_start_index = start_index;
    }
    if instances == 0 {
        return Err(windows_error("Direct3D 11 draw has zero instances"));
    }
    let input_vertices = vertices_per_instance.unwrap_or(0);
    if input_vertices == 0 {
        return Err(windows_error("Direct3D 11 draw has zero vertices"));
    }
    if gs.is_some() && instances > 1 {
        return Err(windows_error(
            "Direct3D 11 geometry shader instanced draws cannot be split per instance",
        ));
    }
    if tessellated && instances > 1 {
        return Err(windows_error(
            "Direct3D 11 tessellated instanced draws cannot be split per instance",
        ));
    }
    let input_control_points = if tessellated {
        topology - TOPOLOGY_CONTROL_POINT_PATCH_LIST_BASE + 1
    } else {
        0
    };
    let cage_control_points = if cage {
        Some(
            hull.and_then(|hull| hull.output_control_points)
                .unwrap_or(input_control_points.max(1))
                .max(1),
        )
    } else {
        None
    };
    let budget = if cage {
        let patches = u64::from(input_vertices) / u64::from(input_control_points.max(1));
        patches
            .saturating_mul(u64::from(cage_control_points.expect("cage control points")))
            .max(16)
    } else if gs.is_some() {
        let input_per_primitive = input_width(topology)?.max(1);
        let gs_bytecode = &gs_shader.expect("geometry shader checked").bytecode;
        let max_out = lampas_shader::dxbc::geometry_max_output_vertices(gs_bytecode).unwrap_or(64);
        let input_primitives = u64::from(input_vertices).div_ceil(input_per_primitive);
        input_primitives.saturating_mul(u64::from(max_out.max(1)))
    } else if tessellated {
        let patches = u64::from(input_vertices) / u64::from(input_control_points.max(1));
        let budget = hull.map(|hull| hull.vertex_budget()).unwrap_or(4096);
        patches.saturating_mul(budget.max(1)).max(16)
    } else {
        let shape = input_shape(topology)?;
        let expanded = input_streamed_vertices(u64::from(input_vertices), shape);
        expanded.saturating_mul(u64::from(instances)).max(16)
    };
    let capacity = budget.clamp(16, VERTEX_CAPACITY_LIMIT);
    let names: Vec<CString> = layout
        .entry
        .iter()
        .map(|entry| {
            let semantic = if entry.is_gap() {
                "$SKIP"
            } else {
                entry.semantic.as_str()
            };
            CString::new(semantic)
                .map_err(|_| windows_error("Direct3D 11 output semantic contains an embedded NUL"))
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
    let strides = [layout.stride];
    let mut capacity = capacity;
    let pass = loop {
        let pass = run_pass(
            &mut scene,
            target,
            topology,
            &entries,
            &strides,
            &shader.bytecode,
            layout.stride,
            capacity,
            primitive.kind.vertices().max(1),
        )?;
        if !pass.overflowed {
            break pass;
        }
        if capacity >= VERTEX_CAPACITY_LIMIT {
            return Err(windows_error(
                "Direct3D 11 stream output capacity exceeds the vertex limit",
            ));
        }
        capacity = capacity.saturating_mul(2).min(VERTEX_CAPACITY_LIMIT);
    };
    if pass.vertices == 0 {
        return Err(windows_error(
            "Direct3D 11 stream output captured no vertices",
        ));
    }
    let stream_vertices_per_instance = if gs.is_none() && !tessellated && !cage {
        let shape = input_shape(topology)?;
        let expected = if shape.strip_vertices != 0 && is_indexed_draw(target) {
            strip_cut_streamed_vertices(
                &scene,
                target,
                &state,
                shape,
                input_vertices,
                indirect_start_index,
            )?
        } else {
            input_streamed_vertices(u64::from(input_vertices), shape)
        };
        if u64::from(pass.vertices) != expected.saturating_mul(u64::from(instances)) {
            return Err(windows_error(
                "Direct3D 11 stream output vertex count does not match the draw expansion",
            ));
        }
        expected
    } else {
        if !u64::from(pass.vertices).is_multiple_of(u64::from(instances)) {
            return Err(windows_error(
                "Direct3D 11 stream output vertex count is not uniform across instances",
            ));
        }
        u64::from(pass.vertices) / u64::from(instances)
    };
    let bytes = pass.bytes;
    Ok(MeshCapture {
        stride: layout.stride,
        vertices: pass.vertices,
        bytes,
        signature,
        layout,
        primitive,
        vertices_per_instance: stream_vertices_per_instance,
        instances,
        topology,
        tessellated,
        cage_control_points,
    })
}

fn is_indexed_draw(command: &md::Command) -> bool {
    matches!(
        command,
        md::Command::DrawIndexed { .. }
            | md::Command::DrawIndexedInstanced { .. }
            | md::Command::DrawIndexedInstancedIndirect { .. }
    )
}

fn first_index(command: &md::Command) -> u32 {
    match command {
        md::Command::DrawIndexed { start_index, .. } => *start_index,
        md::Command::DrawIndexedInstanced { start_index, .. } => *start_index,
        _ => 0,
    }
}

const DXGI_FORMAT_R16_UINT: u32 = 57;
const DXGI_FORMAT_R32_UINT: u32 = 42;

fn strip_cut_streamed_vertices(
    scene: &Scene,
    target: &md::Command,
    state: &ScanState,
    shape: InputShape,
    elements: u32,
    indirect_start_index: Option<u32>,
) -> Result<u64, Error> {
    let Some(buffer) = state.index_buffer else {
        return Err(windows_error(
            "Direct3D 11 indexed strip draw has no index buffer bound",
        ));
    };
    let width = match state.index_format {
        DXGI_FORMAT_R16_UINT => 2u64,
        DXGI_FORMAT_R32_UINT => 4u64,
        other => {
            return Err(windows_error(format!(
                "Direct3D 11 index buffer format {other} cannot be exported"
            )));
        }
    };
    let restart = match width {
        2 => 0xffffu32,
        _ => 0xffff_ffff,
    };
    if elements == 0 {
        return Ok(0);
    }
    let start_index = indirect_start_index.unwrap_or_else(|| first_index(target));
    let byte_offset = u64::from(state.index_offset) + u64::from(start_index) * width;
    let byte_count = u64::from(elements) * width;
    let bytes32 = u32::try_from(byte_count)
        .map_err(|_| windows_error("Direct3D 11 index buffer read size overflows"))?;
    let offset32 = u32::try_from(byte_offset)
        .map_err(|_| windows_error("Direct3D 11 index buffer offset overflows"))?;
    let raw = scene.resource_raw(buffer)?;
    let data = read_buffer_region_raw(&scene.device, &scene.context, raw, offset32, bytes32)?;
    let mut indices = Vec::with_capacity(elements as usize);
    for chunk in data.chunks_exact(width as usize) {
        let value = match width {
            2 => u32::from(u16::from_le_bytes([chunk[0], chunk[1]])),
            _ => u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]),
        };
        indices.push(value);
    }
    Ok(strip_streamed_vertices(
        &indices,
        shape.strip_vertices,
        restart,
    ))
}

#[cfg(test)]
mod tests {
    use super::{InputShape, input_streamed_vertices, strip_streamed_vertices};
    use super::{StreamPrimitive, StreamPrimitiveKind};

    fn shape(kind: StreamPrimitiveKind, strip_vertices: u32) -> InputShape {
        InputShape {
            kind,
            strip_vertices,
        }
    }

    #[test]
    fn list_streamed_vertices_drop_incomplete_primitives() {
        assert_eq!(
            input_streamed_vertices(7, shape(StreamPrimitiveKind::Triangle, 0)),
            6
        );
        assert_eq!(
            input_streamed_vertices(9, shape(StreamPrimitiveKind::Triangle, 0)),
            9
        );
        assert_eq!(
            input_streamed_vertices(5, shape(StreamPrimitiveKind::Line, 0)),
            4
        );
        assert_eq!(
            input_streamed_vertices(4, shape(StreamPrimitiveKind::Point, 0)),
            4
        );
    }

    #[test]
    fn strip_streamed_vertices_expand_complete_primitives() {
        assert_eq!(
            input_streamed_vertices(4, shape(StreamPrimitiveKind::Triangle, 3)),
            6
        );
        assert_eq!(
            input_streamed_vertices(3, shape(StreamPrimitiveKind::Triangle, 3)),
            3
        );
        assert_eq!(
            input_streamed_vertices(2, shape(StreamPrimitiveKind::Triangle, 3)),
            0
        );
        assert_eq!(
            input_streamed_vertices(5, shape(StreamPrimitiveKind::Line, 2)),
            8
        );
    }

    #[test]
    fn strip_restart_cuts_primitive_runs() {
        let restart = 0xffff_ffff;
        assert_eq!(
            strip_streamed_vertices(&[0, 1, 2, restart, 3, 4, 5], 3, restart),
            6
        );
        assert_eq!(
            strip_streamed_vertices(&[0, 1, restart, 2, 3, 4], 3, restart),
            3
        );
        assert_eq!(strip_streamed_vertices(&[restart, restart], 3, restart), 0);
        assert_eq!(
            strip_streamed_vertices(&[0, 1, 2, 3, restart], 3, restart),
            6
        );
    }

    #[test]
    fn stream_primitive_shapes_cover_lists() {
        let _ = StreamPrimitive {
            kind: StreamPrimitiveKind::Point,
            strip: false,
        };
    }
}
