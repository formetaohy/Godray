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

const SENTINEL: u8 = 0xff;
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
    pub vertices_per_instance: u32,
    pub primitives_per_instance: u32,
    pub instances: u32,
    pub topology: u32,
    pub tessellated: bool,
    pub cage_control_points: Option<u32>,
}

#[derive(Clone, Default)]
struct ScanState {
    shaders: [Option<ObjectId>; 6],
    topology: Option<u32>,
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

fn input_primitive(topology: u32) -> Result<StreamPrimitive, Error> {
    let kind = match topology {
        1 => StreamPrimitiveKind::Point,
        2 | 3 | 10 | 11 => StreamPrimitiveKind::Line,
        4 | 5 | 12 | 13 => StreamPrimitiveKind::Triangle,
        _ => {
            return Err(windows_error(format!(
                "Direct3D 11 primitive topology {topology} cannot be exported"
            )));
        }
    };
    let strip = matches!(topology, 3 | 5 | 11 | 13);
    Ok(StreamPrimitive { kind, strip })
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

fn indirect_arguments(scene: &Scene, command: &md::Command) -> Result<Option<(u32, u32)>, Error> {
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
    Ok(Some((count, instances)))
}

type CreateWithStreamOutput = unsafe extern "system" fn(
    *mut std::ffi::c_void,
    *const std::ffi::c_void,
    usize,
    *const D3D11_SO_DECLARATION_ENTRY,
    u32,
    *const u32,
    u32,
    u32,
    *mut std::ffi::c_void,
    *mut *mut std::ffi::c_void,
) -> windows::core::HRESULT;

const VTABLE_CREATE_VERTEX_SO: usize = 12;
const VTABLE_CREATE_GEOMETRY_SO: usize = 15;
const VTABLE_CREATE_HULL_SO: usize = 17;
const VTABLE_CREATE_DOMAIN_SO: usize = 18;

unsafe fn device_vtable_entry(device: &ID3D11Device, slot: usize) -> CreateWithStreamOutput {
    let vtable = unsafe { *(Interface::as_raw(device) as *const *const usize) };
    unsafe { std::mem::transmute::<usize, CreateWithStreamOutput>(*vtable.add(slot)) }
}

enum StreamShader {
    Vertex(ID3D11VertexShader),
    Hull(ID3D11HullShader),
    Domain(ID3D11DomainShader),
    Geometry(ID3D11GeometryShader),
}

fn create_stream_shader(
    scene: &Scene,
    stage: md::ShaderStage,
    bytecode: &[u8],
    entries: &[D3D11_SO_DECLARATION_ENTRY],
    strides: &[u32],
) -> Result<StreamShader, Error> {
    let slot = match stage {
        md::ShaderStage::Vertex => VTABLE_CREATE_VERTEX_SO,
        md::ShaderStage::Geometry => VTABLE_CREATE_GEOMETRY_SO,
        md::ShaderStage::Hull => VTABLE_CREATE_HULL_SO,
        md::ShaderStage::Domain => VTABLE_CREATE_DOMAIN_SO,
        other => {
            return Err(windows_error(format!(
                "Direct3D 11 stream output capture does not support the {other:?} stage"
            )));
        }
    };
    let create = unsafe { device_vtable_entry(&scene.device, slot) };
    let mut raw: *mut std::ffi::c_void = std::ptr::null_mut();
    let result = unsafe {
        create(
            Interface::as_raw(&scene.device),
            bytecode.as_ptr().cast(),
            bytecode.len(),
            entries.as_ptr(),
            u32::try_from(entries.len()).unwrap_or(0),
            strides.as_ptr(),
            u32::try_from(strides.len()).unwrap_or(0),
            0,
            std::ptr::null_mut(),
            &mut raw,
        )
    };
    if result.is_err() || raw.is_null() {
        return Err(windows_error(format!(
            "Direct3D 11 stream output shader creation failed: {result}"
        )));
    }
    let shader = match stage {
        md::ShaderStage::Vertex => {
            StreamShader::Vertex(unsafe { ID3D11VertexShader::from_raw(raw) })
        }
        md::ShaderStage::Geometry => {
            StreamShader::Geometry(unsafe { ID3D11GeometryShader::from_raw(raw) })
        }
        md::ShaderStage::Hull => StreamShader::Hull(unsafe { ID3D11HullShader::from_raw(raw) }),
        md::ShaderStage::Domain => {
            StreamShader::Domain(unsafe { ID3D11DomainShader::from_raw(raw) })
        }
        other => {
            return Err(windows_error(format!(
                "Direct3D 11 stream output capture does not support the {other:?} stage"
            )));
        }
    };
    Ok(shader)
}

fn bind_stream_shader(
    vtable: &ID3D11DeviceContext_Vtbl,
    context_raw: *mut std::ffi::c_void,
    shader: &StreamShader,
) {
    unsafe {
        match shader {
            StreamShader::Vertex(shader) => {
                (vtable.VSSetShader)(context_raw, Interface::as_raw(shader), std::ptr::null(), 0)
            }
            StreamShader::Hull(shader) => {
                (vtable.HSSetShader)(context_raw, Interface::as_raw(shader), std::ptr::null(), 0)
            }
            StreamShader::Domain(shader) => {
                (vtable.DSSetShader)(context_raw, Interface::as_raw(shader), std::ptr::null(), 0)
            }
            StreamShader::Geometry(shader) => {
                (vtable.GSSetShader)(context_raw, Interface::as_raw(shader), std::ptr::null(), 0)
            }
        }
        (vtable.PSSetShader)(context_raw, std::ptr::null_mut(), std::ptr::null(), 0);
    }
}

fn unbind_stream_shaders(vtable: &ID3D11DeviceContext_Vtbl, context_raw: *mut std::ffi::c_void) {
    unsafe {
        (vtable.VSSetShader)(context_raw, std::ptr::null_mut(), std::ptr::null(), 0);
        (vtable.GSSetShader)(context_raw, std::ptr::null_mut(), std::ptr::null(), 0);
        (vtable.HSSetShader)(context_raw, std::ptr::null_mut(), std::ptr::null(), 0);
        (vtable.DSSetShader)(context_raw, std::ptr::null_mut(), std::ptr::null(), 0);
    }
}

fn sentinel_fill(
    scene: &Scene,
    context_raw: *mut std::ffi::c_void,
    vtable: &ID3D11DeviceContext_Vtbl,
    buffer: &ID3D11Buffer,
    bytes: u32,
) -> Result<(), Error> {
    let pattern = vec![SENTINEL; bytes as usize];
    let staging_desc = D3D11_BUFFER_DESC {
        ByteWidth: bytes.max(16),
        Usage: D3D11_USAGE_STAGING,
        BindFlags: 0,
        CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
        MiscFlags: 0,
        StructureByteStride: 0,
    };
    let mut staging: Option<ID3D11Buffer> = None;
    unsafe {
        scene
            .device
            .CreateBuffer(&staging_desc, None, Some(&mut staging))
            .map_err(|error| {
                windows_error(format!(
                    "Direct3D 11 sentinel staging buffer creation failed: {error}"
                ))
            })?;
    }
    let staging = staging.ok_or_else(|| windows_error("Direct3D 11 created no staging buffer"))?;
    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
    let result = unsafe {
        (vtable.Map)(
            context_raw,
            Interface::as_raw(&staging),
            0,
            D3D11_MAP_WRITE,
            0,
            &mut mapped,
        )
    };
    if result.is_err() {
        return Err(windows_error(format!(
            "Direct3D 11 sentinel staging map failed: {result}"
        )));
    }
    unsafe {
        std::ptr::copy_nonoverlapping(pattern.as_ptr(), mapped.pData.cast::<u8>(), bytes as usize);
        (vtable.Unmap)(context_raw, Interface::as_raw(&staging), 0);
        (vtable.CopySubresourceRegion)(
            context_raw,
            Interface::as_raw(buffer),
            0,
            0,
            0,
            0,
            Interface::as_raw(&staging),
            0,
            std::ptr::null(),
        );
    }
    Ok(())
}

pub fn scan_sentinel(bytes: &[u8], stride: u32) -> u32 {
    let stride = stride.max(4) as usize;
    let mut end = bytes.len();
    while end >= 4 && bytes[end - 4..end].iter().all(|byte| *byte == SENTINEL) {
        end -= 4;
    }
    let vertices = end / stride;
    u32::try_from(vertices).unwrap_or(u32::MAX)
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
}

#[allow(clippy::too_many_arguments)]
fn run_pass(
    scene: &mut Scene,
    capture: &Capture,
    commands: &[md::Command],
    event: u32,
    target: &md::Command,
    topology: u32,
    entries: &[D3D11_SO_DECLARATION_ENTRY],
    strides: &[u32],
    stage: md::ShaderStage,
    bytecode: &[u8],
    stride: u32,
    capacity: u64,
) -> Result<CapturePass, Error> {
    execute_frame(scene, capture, &commands[..event as usize - 1])?;
    let shader = create_stream_shader(scene, stage, bytecode, entries, strides)?;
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
    sentinel_fill(scene, context_raw, vtable, &so_buffer, bytes32)?;
    let so_raw = Interface::as_raw(&so_buffer);
    bind_stream_shader(vtable, context_raw, &shader);
    unsafe {
        (vtable.SOSetTargets)(context_raw, 1, &so_raw, &0u32);
    }
    dispatch_draw(scene, vtable, context_raw, topology, target)?;
    unsafe {
        (vtable.SOSetTargets)(context_raw, 0, std::ptr::null(), std::ptr::null());
    }
    unbind_stream_shaders(vtable, context_raw);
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
    let bytes = read_buffer_region_raw(
        &scene.device,
        &context,
        Interface::as_raw(&so_buffer),
        0,
        bytes32,
    )?;
    let vertices = scan_sentinel(&bytes, stride);
    Ok(CapturePass { vertices, bytes })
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
    let tessellated = ds.is_some() && gs.is_none();
    if cage && !tessellated {
        return Err(windows_error(
            "Direct3D 11 control cage export requires a tessellated draw",
        ));
    }
    let (source_shader, source_stage) = match (cage, gs, ds) {
        (true, _, _) => (
            hs.ok_or_else(|| {
                windows_error("Direct3D 11 tessellated draw has no hull shader bound")
            })?,
            md::ShaderStage::Hull,
        ),
        (false, Some(gs), _) => (gs, md::ShaderStage::Geometry),
        (false, None, Some(ds)) => (ds, md::ShaderStage::Domain),
        (false, None, None) => (vs, md::ShaderStage::Vertex),
    };
    let shader = capture.shaders.get(&source_shader).ok_or_else(|| {
        windows_error(format!(
            "Direct3D 11 shader {} is missing in capture",
            source_shader.raw()
        ))
    })?;
    let signature =
        lampas_shader::dxbc::signature::output_signature(&shader.bytecode).map_err(|error| {
            windows_error(format!(
                "Direct3D 11 shader {} output signature cannot be decoded: {error}",
                source_shader.raw()
            ))
        })?;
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
    if vertices_per_instance.is_none() {
        if matches!(target, md::Command::DrawAuto) {
            return Err(windows_error(
                "Direct3D 11 DrawAuto post-transform export is not supported",
            ));
        }
        execute_frame(&mut scene, capture, &commands[..event as usize - 1])?;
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
        let input_per_primitive: u64 = match primitive.kind {
            StreamPrimitiveKind::Point => 1,
            StreamPrimitiveKind::Line => 2,
            StreamPrimitiveKind::Triangle => 3,
        };
        let gs_bytecode = &gs_shader.expect("geometry shader checked").bytecode;
        let max_out = lampas_shader::dxbc::geometry_max_output_vertices(gs_bytecode).unwrap_or(64);
        let input_primitives = u64::from(input_vertices).div_ceil(input_per_primitive.max(1));
        input_primitives.saturating_mul(u64::from(max_out.max(1)))
    } else if tessellated {
        let patches = u64::from(input_vertices) / u64::from(input_control_points.max(1));
        let budget = hull.map(|hull| hull.vertex_budget()).unwrap_or(4096);
        patches.saturating_mul(budget.max(1)).max(16)
    } else {
        u64::from(input_vertices).saturating_mul(u64::from(instances))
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
    let pass = run_pass(
        &mut scene,
        capture,
        commands,
        event,
        target,
        topology,
        &entries,
        &strides,
        source_stage,
        &shader.bytecode,
        layout.stride,
        capacity,
    )?;
    if pass.vertices == 0 {
        return Err(windows_error(
            "Direct3D 11 stream output captured no vertices",
        ));
    }
    let primitives_per_instance = if gs.is_none() && !tessellated && !cage {
        let n = u64::from(input_vertices);
        let count = match topology {
            1 => n,
            2 | 10 | 11 => n / 2,
            3 => n.saturating_sub(1),
            4 | 12 | 13 => n / 3,
            5 => n.saturating_sub(2),
            _ => n,
        };
        u32::try_from(count).unwrap_or(u32::MAX)
    } else {
        let width = primitive.kind.vertices();
        if width == 0 {
            return Err(windows_error("Direct3D 11 stream primitive width is zero"));
        }
        pass.vertices / width
    };
    let width = u64::from(pass.vertices) * u64::from(layout.stride);
    let trimmed = u32::try_from(width)
        .map_err(|_| windows_error("Direct3D 11 stream output readback size overflows"))?;
    let bytes = pass.bytes[..trimmed as usize].to_vec();
    Ok(MeshCapture {
        stride: layout.stride,
        vertices: pass.vertices,
        bytes,
        signature,
        layout,
        primitive,
        vertices_per_instance: input_vertices,
        primitives_per_instance,
        instances,
        topology,
        tessellated,
        cage_control_points,
    })
}
