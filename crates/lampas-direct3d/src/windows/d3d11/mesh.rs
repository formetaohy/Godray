use std::ffi::CString;

use lampas_core::ObjectId;
use lampas_model::direct3d11 as md;
use lampas_shader::dxbc::signature::{StreamOutputLayout, stream_output_layout};
use windows::Win32::Graphics::Direct3D11::*;
use windows::core::{Interface, PCSTR};

use super::replay::{
    Scene, SceneHullMirror, SceneVertexMirror, execute_frame, stream_output_vertices, windows_error,
};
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
    pub stage: &'static str,
    pub cage_control_points: Option<u32>,
}

#[derive(Clone, Default)]
struct ScanState {
    shaders: [Option<ObjectId>; 6],
    topology: Option<u32>,
    index_buffer: Option<ObjectId>,
    index_format: u32,
    index_offset: u32,
    vertex_buffer0: Option<ObjectId>,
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
        md::Command::SetVertexBuffers { start_slot, slots } => {
            if *start_slot == 0 {
                state.vertex_buffer0 = if slots.is_empty() {
                    None
                } else {
                    slots
                        .first()
                        .and_then(|slot| slot.map(|slot| slot.resource))
                };
            }
        }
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

#[derive(Clone, Copy, Debug)]
struct IndirectDraw {
    count: u32,
    instances: u32,
    start_index: u32,
    first_vertex: u32,
    base_vertex: i32,
    start_instance: u32,
}

#[derive(Clone, Copy, Debug)]
struct ResolvedDraw {
    indexed: bool,
    count: u32,
    instances: u32,
    start: u32,
    base_vertex: i32,
    start_instance: u32,
}

impl ResolvedDraw {
    fn command_for_instance(&self, instance: u32) -> md::Command {
        if self.indexed {
            md::Command::DrawIndexedInstanced {
                index_count_per_instance: self.count,
                instance_count: 1,
                start_index: self.start,
                base_vertex: self.base_vertex,
                start_instance: self.start_instance.wrapping_add(instance),
            }
        } else {
            md::Command::DrawInstanced {
                vertex_count_per_instance: self.count,
                instance_count: 1,
                start_vertex: self.start,
                start_instance: self.start_instance.wrapping_add(instance),
            }
        }
    }
}

fn resolve_draw(
    target: &md::Command,
    indirect: Option<IndirectDraw>,
) -> Result<ResolvedDraw, Error> {
    if let Some(indirect) = indirect {
        return Ok(ResolvedDraw {
            indexed: matches!(target, md::Command::DrawIndexedInstancedIndirect { .. }),
            count: indirect.count,
            instances: indirect.instances,
            start: if matches!(target, md::Command::DrawIndexedInstancedIndirect { .. }) {
                indirect.start_index
            } else {
                indirect.first_vertex
            },
            base_vertex: indirect.base_vertex,
            start_instance: indirect.start_instance,
        });
    }
    match target {
        md::Command::Draw {
            vertex_count,
            start_vertex,
        } => Ok(ResolvedDraw {
            indexed: false,
            count: *vertex_count,
            instances: 1,
            start: *start_vertex,
            base_vertex: 0,
            start_instance: 0,
        }),
        md::Command::DrawIndexed {
            index_count,
            start_index,
            base_vertex,
        } => Ok(ResolvedDraw {
            indexed: true,
            count: *index_count,
            instances: 1,
            start: *start_index,
            base_vertex: *base_vertex,
            start_instance: 0,
        }),
        md::Command::DrawInstanced {
            vertex_count_per_instance,
            instance_count,
            start_vertex,
            start_instance,
        } => Ok(ResolvedDraw {
            indexed: false,
            count: *vertex_count_per_instance,
            instances: *instance_count,
            start: *start_vertex,
            base_vertex: 0,
            start_instance: *start_instance,
        }),
        md::Command::DrawIndexedInstanced {
            index_count_per_instance,
            instance_count,
            start_index,
            base_vertex,
            start_instance,
        } => Ok(ResolvedDraw {
            indexed: true,
            count: *index_count_per_instance,
            instances: *instance_count,
            start: *start_index,
            base_vertex: *base_vertex,
            start_instance: *start_instance,
        }),
        _ => Err(windows_error(
            "Direct3D 11 event is not a resolved draw command",
        )),
    }
}

fn indirect_arguments(scene: &Scene, command: &md::Command) -> Result<Option<IndirectDraw>, Error> {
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
        u32::from_le_bytes(bytes[8..12].try_into().expect("four bytes"))
    } else {
        0
    };
    let first_vertex = if indexed {
        0
    } else {
        u32::from_le_bytes(bytes[8..12].try_into().expect("four bytes"))
    };
    let base_vertex = if indexed {
        u32::from_le_bytes(bytes[12..16].try_into().expect("four bytes")) as i32
    } else {
        0
    };
    let start_instance = if indexed {
        u32::from_le_bytes(bytes[16..20].try_into().expect("four bytes"))
    } else {
        u32::from_le_bytes(bytes[12..16].try_into().expect("four bytes"))
    };
    Ok(Some(IndirectDraw {
        count,
        instances,
        start_index,
        first_vertex,
        base_vertex,
        start_instance,
    }))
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
    clear_tessellation: bool,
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
    if clear_tessellation {
        unsafe {
            (vtable.HSSetShader)(context_raw, std::ptr::null_mut(), std::ptr::null(), 0);
            (vtable.DSSetShader)(context_raw, std::ptr::null_mut(), std::ptr::null(), 0);
        }
    }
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

#[allow(clippy::too_many_arguments)]
fn capture_hull_cage(
    capture: &Capture,
    frame: u32,
    validate: bool,
    commands: &[md::Command],
    vs: ObjectId,
    hs: ObjectId,
    topology: u32,
    draw: ResolvedDraw,
    input_control_points: u32,
) -> Result<MeshCapture, Error> {
    let vertex_shader = capture.shaders.get(&vs).ok_or_else(|| {
        windows_error(format!(
            "Direct3D 11 vertex shader {} is missing in capture",
            vs.raw()
        ))
    })?;
    let vertex_specialize =
        draw.instances > 1 && lampas_shader::dxbc::reads_instance_id(&vertex_shader.bytecode);
    let shader = capture.shaders.get(&hs).ok_or_else(|| {
        windows_error(format!(
            "Direct3D 11 hull shader {} is missing in capture",
            hs.raw()
        ))
    })?;
    let declarations =
        lampas_shader::dxbc::hull_declarations(&shader.bytecode).ok_or_else(|| {
            windows_error(format!(
                "Direct3D 11 hull shader {} declarations cannot be decoded",
                hs.raw()
            ))
        })?;
    let mirror = lampas_shader::dxbc::trace::instrument_hull_output(&shader.bytecode, 0).map_err(
        |error| {
            windows_error(format!(
                "Direct3D 11 control cage hull shader instrumentation: {error}"
            ))
        },
    )?;
    let output_control_points = mirror.output_control_points;
    if input_control_points == 0 || !draw.count.is_multiple_of(input_control_points) {
        return Err(windows_error(
            "Direct3D 11 control cage export found a partial input patch",
        ));
    }
    let patches = draw.count / input_control_points;
    if patches == 0 {
        return Err(windows_error(
            "Direct3D 11 control cage export found no complete patch",
        ));
    }
    let slots = patches
        .checked_mul(output_control_points)
        .ok_or_else(|| windows_error("Direct3D 11 control cage vertex count overflows"))?;
    let stride = mirror.layout.stride;
    let byte_count = slots
        .checked_mul(stride)
        .filter(|bytes| *bytes > 0)
        .ok_or_else(|| windows_error("Direct3D 11 control cage buffer size overflows"))?;
    let combined_len =
        usize::try_from(u64::from(byte_count).saturating_mul(u64::from(draw.instances)))
            .map_err(|_| windows_error("Direct3D 11 control cage buffer size does not fit host"))?;
    let mut combined = Vec::with_capacity(combined_len);
    for instance in 0..draw.instances {
        let mut scene = Scene::new(capture, validate)?;
        scene.apply_initial_tile_mappings(capture, frame)?;
        scene.upload_start(capture, frame)?;
        let linkage = match shader.class_linkage {
            Some(id) => Some(scene.class_linkage(id)?),
            None => None,
        };
        let mut alternate: Option<ID3D11HullShader> = None;
        unsafe {
            scene
                .device
                .CreateHullShader(&mirror.bytecode, linkage.as_ref(), Some(&mut alternate))
        }
        .map_err(|error| {
            windows_error(format!(
                "Direct3D 11 instrumented hull shader creation failed: {error}"
            ))
        })?;
        let alternate = alternate
            .ok_or_else(|| windows_error("Direct3D 11 created no instrumented hull shader"))?;
        let mut alternate_vertex: Option<ID3D11VertexShader> = None;
        if vertex_specialize {
            let specialized = lampas_shader::dxbc::meshstage::specialize_instance_id(
                &vertex_shader.bytecode,
                instance,
            )
            .map_err(|error| {
                windows_error(format!(
                    "Direct3D 11 vertex shader instance specialization: {error}"
                ))
            })?
            .ok_or_else(|| {
                windows_error(format!(
                    "Direct3D 11 vertex shader {} reads SV_InstanceID but could not be specialized",
                    vs.raw()
                ))
            })?;
            let vertex_linkage = match vertex_shader.class_linkage {
                Some(id) => Some(scene.class_linkage(id)?),
                None => None,
            };
            let mut created: Option<ID3D11VertexShader> = None;
            unsafe {
                scene.device.CreateVertexShader(
                    &specialized,
                    vertex_linkage.as_ref(),
                    Some(&mut created),
                )
            }
            .map_err(|error| {
                windows_error(format!(
                    "Direct3D 11 specialized vertex shader creation failed: {error}"
                ))
            })?;
            alternate_vertex = Some(created.ok_or_else(|| {
                windows_error("Direct3D 11 created no specialized vertex shader")
            })?);
        }
        let desc = D3D11_BUFFER_DESC {
            ByteWidth: byte_count,
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_UNORDERED_ACCESS.0 as u32,
            CPUAccessFlags: 0,
            MiscFlags: D3D11_RESOURCE_MISC_BUFFER_ALLOW_RAW_VIEWS.0 as u32,
            StructureByteStride: 0,
        };
        let mut buffer: Option<ID3D11Buffer> = None;
        unsafe { scene.device.CreateBuffer(&desc, None, Some(&mut buffer)) }.map_err(|error| {
            windows_error(format!(
                "Direct3D 11 control cage buffer creation failed: {error}"
            ))
        })?;
        let buffer =
            buffer.ok_or_else(|| windows_error("Direct3D 11 created no control cage buffer"))?;
        let mut view_desc = D3D11_UNORDERED_ACCESS_VIEW_DESC {
            Format: windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_R32_TYPELESS,
            ViewDimension: D3D11_UAV_DIMENSION_BUFFER,
            ..Default::default()
        };
        view_desc.Anonymous.Buffer.FirstElement = 0;
        view_desc.Anonymous.Buffer.NumElements = byte_count / 4;
        view_desc.Anonymous.Buffer.Flags = D3D11_BUFFER_UAV_FLAG_RAW.0 as u32;
        let mut uav: Option<ID3D11UnorderedAccessView> = None;
        unsafe {
            scene
                .device
                .CreateUnorderedAccessView(&buffer, Some(&view_desc), Some(&mut uav))
        }
        .map_err(|error| {
            windows_error(format!(
                "Direct3D 11 control cage UAV creation failed: {error}"
            ))
        })?;
        let uav = uav.ok_or_else(|| windows_error("Direct3D 11 created no control cage UAV"))?;
        scene.hull_mirror = Some(SceneHullMirror {
            shader: hs,
            alternate,
            uav,
            slot: mirror.uav_slot,
            event: commands.len(),
        });
        scene.vertex_mirror = alternate_vertex.map(|alternate| SceneVertexMirror {
            shader: vs,
            alternate,
        });
        let mut instance_commands = commands.to_vec();
        let target = instance_commands
            .last_mut()
            .ok_or_else(|| windows_error("Direct3D 11 control cage event has no command"))?;
        *target = draw.command_for_instance(instance);
        execute_frame(&mut scene, capture, &instance_commands)?;
        if let Some(report) = scene.validation()
            && report.errors > 0
        {
            return Err(windows_error(format!(
                "Direct3D 11 control cage capture raised {} validation error(s): {}",
                report.errors,
                report.messages.join("\n")
            )));
        }
        let bytes = read_buffer_region_raw(
            &scene.device,
            &scene.context,
            Interface::as_raw(&buffer),
            0,
            byte_count,
        )?;
        combined.extend_from_slice(&bytes);
    }
    let primitive = tessellation_primitive(Some(&declarations))?;
    Ok(MeshCapture {
        stride,
        vertices: slots
            .checked_mul(draw.instances)
            .ok_or_else(|| windows_error("Direct3D 11 control cage vertex count overflows"))?,
        bytes: combined,
        signature: mirror.signature,
        layout: mirror.layout,
        primitive,
        vertices_per_instance: u64::from(slots),
        instances: draw.instances,
        topology,
        tessellated: true,
        stage: "tessellation-control",
        cage_control_points: Some(output_control_points),
    })
}

struct DrawPlan {
    prefix: Vec<md::Command>,
    target: md::Command,
}

fn expand_command_list(
    capture: &Capture,
    list_id: ObjectId,
    mut prefix: Vec<md::Command>,
    plans: &mut Vec<DrawPlan>,
    depth: u32,
) -> Result<(), Error> {
    if depth >= 8 {
        return Err(windows_error(
            "Direct3D 11 command list nesting exceeds 8 levels",
        ));
    }
    let definition = capture.command_lists.get(&list_id).ok_or_else(|| {
        windows_error(format!(
            "Direct3D 11 command list {} is missing in capture",
            list_id.raw()
        ))
    })?;
    for command in &definition.commands {
        match command {
            md::Command::ExecuteCommandList { list, .. } => {
                expand_command_list(capture, *list, prefix.clone(), plans, depth + 1)?;
                prefix.push(command.clone());
            }
            _ if is_mesh_draw(command) => {
                plans.push(DrawPlan {
                    prefix: prefix.clone(),
                    target: command.clone(),
                });
                prefix.push(command.clone());
            }
            _ => prefix.push(command.clone()),
        }
    }
    Ok(())
}

fn capture_draw_mesh(
    capture: &Capture,
    frame: u32,
    event: u32,
    validate: bool,
    requested_stage: Option<lampas_shader::reflect::ShaderStage>,
    prefix: &[md::Command],
    target: &md::Command,
) -> Result<MeshCapture, Error> {
    let mut scan = ScanState::default();
    for command in prefix {
        scan_state(capture, &mut scan, command, 0);
    }
    let state = scan;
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
    let target_stage = match requested_stage {
        Some(
            stage @ (lampas_shader::reflect::ShaderStage::Vertex
            | lampas_shader::reflect::ShaderStage::TessellationControl
            | lampas_shader::reflect::ShaderStage::TessellationEvaluation
            | lampas_shader::reflect::ShaderStage::Geometry),
        ) => stage,
        Some(other) => {
            return Err(windows_error(format!(
                "Direct3D 11 mesh capture cannot export the {} shader stage",
                other.name()
            )));
        }
        None => {
            if gs.is_some() {
                lampas_shader::reflect::ShaderStage::Geometry
            } else if ds.is_some() {
                lampas_shader::reflect::ShaderStage::TessellationEvaluation
            } else {
                lampas_shader::reflect::ShaderStage::Vertex
            }
        }
    };
    let tessellated =
        target_stage == lampas_shader::reflect::ShaderStage::TessellationEvaluation && hs.is_some();
    let capture_topology = if target_stage == lampas_shader::reflect::ShaderStage::Vertex
        && topology >= TOPOLOGY_CONTROL_POINT_PATCH_LIST_BASE
    {
        1
    } else {
        topology
    };
    let source_shader = match target_stage {
        lampas_shader::reflect::ShaderStage::Geometry => gs.ok_or_else(|| {
            windows_error("Direct3D 11 geometry export requires a geometry shader bound")
        })?,
        lampas_shader::reflect::ShaderStage::TessellationEvaluation => ds.ok_or_else(|| {
            windows_error(
                "Direct3D 11 tessellation evaluation export requires a domain shader bound",
            )
        })?,
        _ => vs,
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
    let hull = hs
        .and_then(|hs| capture.shaders.get(&hs))
        .and_then(|shader| lampas_shader::dxbc::hull_declarations(&shader.bytecode));
    let primitive = match target_stage {
        lampas_shader::reflect::ShaderStage::Geometry => {
            if let Some(shader) = gs.and_then(|gs| capture.shaders.get(&gs))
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
            gs_stream_primitive(
                capture,
                gs.ok_or_else(|| {
                    windows_error("Direct3D 11 geometry export requires a geometry shader bound")
                })?,
            )?
        }
        lampas_shader::reflect::ShaderStage::TessellationEvaluation => {
            if topology < TOPOLOGY_CONTROL_POINT_PATCH_LIST_BASE {
                return Err(windows_error(
                    "Direct3D 11 tessellated draw does not use a patch list topology",
                ));
            }
            if hs.is_none() {
                return Err(windows_error(
                    "Direct3D 11 tessellation evaluation export requires a hull shader bound",
                ));
            }
            tessellation_primitive(hull.as_ref())?
        }
        _ if capture_topology >= TOPOLOGY_CONTROL_POINT_PATCH_LIST_BASE => StreamPrimitive {
            kind: StreamPrimitiveKind::Point,
            strip: false,
        },
        _ => input_primitive(capture_topology)?,
    };
    let mut scene = Scene::new(capture, validate)?;
    scene.apply_initial_tile_mappings(capture, frame)?;
    scene.upload_start(capture, frame)?;
    execute_frame(&mut scene, capture, prefix)?;
    let resolved_target = match target {
        md::Command::DrawAuto => {
            let buffer = state.vertex_buffer0.ok_or_else(|| {
                windows_error(format!(
                    "Direct3D 11 event {event} draw-auto has no vertex buffer bound at slot 0"
                ))
            })?;
            let vertices = stream_output_vertices(capture, frame, validate, prefix)?;
            let count = vertices.get(&buffer).copied().unwrap_or(0);
            let vertex_count = u32::try_from(count)
                .map_err(|_| windows_error("Direct3D 11 DrawAuto vertex count overflow"))?;
            md::Command::Draw {
                vertex_count,
                start_vertex: 0,
            }
        }
        _ => target.clone(),
    };
    let indirect = if draw_vertices(&resolved_target).is_none() {
        let Some(arguments) = indirect_arguments(&scene, target)? else {
            return Err(windows_error(format!(
                "Direct3D 11 event {event} is not a draw"
            )));
        };
        Some(arguments)
    } else {
        None
    };
    let draw = resolve_draw(&resolved_target, indirect)?;
    let input_vertices = draw.count;
    let instances = draw.instances;
    if instances == 0 {
        return Err(windows_error("Direct3D 11 draw has zero instances"));
    }
    if input_vertices == 0 {
        return Err(windows_error("Direct3D 11 draw has zero vertices"));
    }
    if target_stage == lampas_shader::reflect::ShaderStage::TessellationControl {
        let hs = hs.ok_or_else(|| {
            windows_error("Direct3D 11 tessellation control export requires a hull shader")
        })?;
        if topology < TOPOLOGY_CONTROL_POINT_PATCH_LIST_BASE {
            return Err(windows_error(
                "Direct3D 11 tessellation control export requires patch list topology",
            ));
        }
        let input_control_points = topology - TOPOLOGY_CONTROL_POINT_PATCH_LIST_BASE + 1;
        let mut full_commands = prefix.to_vec();
        full_commands.push(resolved_target.clone());
        return capture_hull_cage(
            capture,
            frame,
            validate,
            &full_commands,
            vs,
            hs,
            topology,
            draw,
            input_control_points,
        );
    }
    let indirect_start_index = draw.indexed.then_some(draw.start);
    let input_control_points = if tessellated {
        topology - TOPOLOGY_CONTROL_POINT_PATCH_LIST_BASE + 1
    } else {
        0
    };
    let cage_control_points = None;
    let budget = match target_stage {
        lampas_shader::reflect::ShaderStage::Geometry => {
            let input_per_primitive = input_width(topology)?.max(1);
            let gs_bytecode = &gs
                .and_then(|gs| capture.shaders.get(&gs))
                .ok_or_else(|| {
                    windows_error("Direct3D 11 geometry export requires a geometry shader bound")
                })?
                .bytecode;
            let max_out =
                lampas_shader::dxbc::geometry_max_output_vertices(gs_bytecode).unwrap_or(64);
            let input_primitives = u64::from(input_vertices).div_ceil(input_per_primitive);
            input_primitives.saturating_mul(u64::from(max_out.max(1)))
        }
        lampas_shader::reflect::ShaderStage::TessellationEvaluation if tessellated => {
            let patches = u64::from(input_vertices) / u64::from(input_control_points.max(1));
            let budget = hull.map(|hull| hull.vertex_budget()).unwrap_or(4096);
            patches.saturating_mul(budget.max(1)).max(16)
        }
        _ if capture_topology >= TOPOLOGY_CONTROL_POINT_PATCH_LIST_BASE => {
            u64::from(input_vertices)
                .saturating_mul(u64::from(instances))
                .max(16)
        }
        _ => {
            let shape = input_shape(capture_topology)?;
            let expanded = input_streamed_vertices(u64::from(input_vertices), shape);
            expanded.saturating_mul(u64::from(instances)).max(16)
        }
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
            &resolved_target,
            capture_topology,
            &entries,
            &strides,
            &shader.bytecode,
            layout.stride,
            capacity,
            primitive.kind.vertices().max(1),
            target_stage == lampas_shader::reflect::ShaderStage::Vertex,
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
    let stream_vertices_per_instance = if target_stage
        == lampas_shader::reflect::ShaderStage::Vertex
        && capture_topology < TOPOLOGY_CONTROL_POINT_PATCH_LIST_BASE
    {
        let shape = input_shape(capture_topology)?;
        let expected = if shape.strip_vertices != 0 && is_indexed_draw(&resolved_target) {
            strip_cut_streamed_vertices(
                &scene,
                &resolved_target,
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
    let stage = match target_stage {
        lampas_shader::reflect::ShaderStage::Geometry => "geometry",
        lampas_shader::reflect::ShaderStage::TessellationEvaluation => "tessellation-evaluation",
        _ => "vertex",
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
        stage,
        cage_control_points,
    })
}

pub fn capture_meshes(
    capture: &Capture,
    frame: u32,
    event: u32,
    validate: bool,
    stage: Option<lampas_shader::reflect::ShaderStage>,
) -> Result<Vec<MeshCapture>, Error> {
    let frame_entry = capture.check_replayable(frame)?;
    if event == 0 || event as usize > frame_entry.commands.len() {
        return Err(windows_error(format!(
            "Direct3D 11 frame {frame} has no event {event}"
        )));
    }
    let commands = &frame_entry.commands;
    let target = &commands[event as usize - 1];
    let mut plans = Vec::new();
    if let md::Command::ExecuteCommandList { list, .. } = target {
        expand_command_list(
            capture,
            *list,
            commands[..event as usize - 1].to_vec(),
            &mut plans,
            0,
        )?;
        if plans.is_empty() {
            return Err(windows_error(format!("event {event} issues no draw")));
        }
    } else if is_mesh_draw(target) {
        plans.push(DrawPlan {
            prefix: commands[..event as usize - 1].to_vec(),
            target: target.clone(),
        });
    } else {
        return Err(windows_error(format!(
            "Direct3D 11 event {event} is not a draw"
        )));
    }
    let mut captures = Vec::with_capacity(plans.len());
    for plan in plans {
        captures.push(capture_draw_mesh(
            capture,
            frame,
            event,
            validate,
            stage,
            &plan.prefix,
            &plan.target,
        )?);
    }
    Ok(captures)
}

pub fn capture_mesh(
    capture: &Capture,
    frame: u32,
    event: u32,
    validate: bool,
    stage: Option<lampas_shader::reflect::ShaderStage>,
) -> Result<MeshCapture, Error> {
    let mut captures = capture_meshes(capture, frame, event, validate, stage)?;
    if captures.len() == 1 {
        Ok(captures.remove(0))
    } else {
        Err(windows_error(format!(
            "Direct3D 11 event {event} issues {} draws; use multi-draw mesh export",
            captures.len()
        )))
    }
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
