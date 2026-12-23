use godray_core::ObjectId;
use godray_model::direct3d as md;
use godray_shader::dxil::meshout::OutputMirror;

use super::trace::{self as d3d_trace, ShaderBinding};
use crate::file::Error;

fn windows_error(message: impl Into<String>) -> Error {
    Error::Windows(message.into())
}

const DXGI_FORMAT_R16_UINT: u32 = 57;
const DXGI_FORMAT_R32_UINT: u32 = 42;
const D3D_PRIMITIVE_TOPOLOGY_POINTLIST: u32 = 1;
const D3D_PRIMITIVE_TOPOLOGY_LINELIST: u32 = 2;
const D3D_PRIMITIVE_TOPOLOGY_LINESTRIP: u32 = 3;
const D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST: u32 = 4;
const D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP: u32 = 5;
const D3D_PRIMITIVE_TOPOLOGY_PATCH_BASE: u32 = 33;
const PASS_ALIGNMENT: u64 = 256;

#[derive(Clone, Debug)]
pub struct MeshExtraction {
    pub plan: MeshPlan,
    pub bytes: Vec<u8>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MeshDrawPlan {
    Draw {
        vertex_count: u32,
        instance_count: u32,
        start_vertex: u32,
        start_instance: u32,
    },
    DrawIndexed {
        index_count: u32,
        instance_count: u32,
        start_index: u32,
        base_vertex: i32,
        start_instance: u32,
    },
}

impl MeshDrawPlan {
    fn command(&self, per_instance: bool, instance: u32) -> md::Command {
        match self {
            Self::Draw {
                vertex_count,
                instance_count,
                start_vertex,
                start_instance,
            } => md::Command::DrawInstanced {
                vertex_count_per_instance: *vertex_count,
                instance_count: if per_instance { 1 } else { *instance_count },
                start_vertex_location: *start_vertex,
                start_instance_location: start_instance.wrapping_add(if per_instance {
                    instance
                } else {
                    0
                }),
            },
            Self::DrawIndexed {
                index_count,
                instance_count,
                start_index,
                base_vertex,
                start_instance,
            } => md::Command::DrawIndexedInstanced {
                index_count_per_instance: *index_count,
                instance_count: if per_instance { 1 } else { *instance_count },
                start_index_location: *start_index,
                base_vertex_location: *base_vertex,
                start_instance_location: start_instance.wrapping_add(if per_instance {
                    instance
                } else {
                    0
                }),
            },
        }
    }

    pub fn passes(&self, per_instance: bool, instances: u32) -> Vec<md::Command> {
        if per_instance {
            (0..instances)
                .map(|instance| self.command(true, instance))
                .collect()
        } else {
            vec![self.command(false, 0)]
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct TessellationPlan {
    pub domain: u32,
    pub partitioning: u32,
    pub output_primitive: u32,
    pub patches: u32,
    pub output_control_points: u32,
    pub capacity: u32,
    pub max_tess_factor: f32,
}

#[derive(Clone, Debug)]
pub enum MirrorStage {
    Vertex {
        output: OutputMirror,
        span: u32,
        vertex_base: u32,
    },
    Geometry {
        output: OutputMirror,
        max_vertices: u32,
        output_topology: u32,
        ticketed: bool,
        capacity: u32,
        data_offset: u32,
        metadata_offset: u32,
    },
    Domain {
        output: OutputMirror,
        tessellation: TessellationPlan,
        data_offset: u32,
        meta_offset: u32,
        meta_stride: u32,
    },
    Hull {
        output: OutputMirror,
        patches: u32,
        output_control_points: u32,
    },
}

impl MirrorStage {
    pub fn output(&self) -> &OutputMirror {
        match self {
            Self::Vertex { output, .. }
            | Self::Geometry { output, .. }
            | Self::Domain { output, .. }
            | Self::Hull { output, .. } => output,
        }
    }

    pub fn per_instance_passes(&self) -> bool {
        !matches!(self, Self::Vertex { .. })
    }
}

#[derive(Clone, Debug)]
pub struct GenericProgramExport {
    pub export_name: String,
    pub original_name: String,
    pub stage: godray_shader::trace::TraceStage,
    pub owner: ObjectId,
    pub subobject: usize,
}

impl From<d3d_trace::ExportCandidate> for GenericProgramExport {
    fn from(candidate: d3d_trace::ExportCandidate) -> Self {
        Self {
            export_name: candidate.export_name,
            original_name: candidate.original_name,
            stage: candidate.stage,
            owner: candidate.owner,
            subobject: candidate.subobject,
        }
    }
}

#[derive(Clone, Debug)]
pub enum MeshTarget {
    Pipeline {
        pipeline: ObjectId,
        root_signature: ObjectId,
    },
    GenericProgram {
        state_object: ObjectId,
        program_name: String,
        target: GenericProgramExport,
        vertex: GenericProgramExport,
    },
}

#[derive(Clone, Debug)]
pub struct MeshPlan {
    pub event: u32,
    pub target: MeshTarget,
    pub root_parameter: u32,
    pub vertex_count: u32,
    pub instance_count: u32,
    pub indexed: bool,
    pub base_vertex: i32,
    pub first_index: u32,
    pub first_vertex: u32,
    pub topology: u32,
    pub index_bytes: Vec<u8>,
    pub index_format16: bool,
    pub strip_cut: u32,
    pub stage: MirrorStage,
    pub bytecode: Vec<u8>,
    pub draw: MeshDrawPlan,
    pub pass_bytes: u64,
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

#[derive(Clone, Copy, Debug)]
pub struct IndirectDrawScan {
    pub indexed: bool,
    pub max_command_count: u32,
    pub argument_buffer: ObjectId,
    pub argument_buffer_offset: u64,
    pub count_buffer: Option<ObjectId>,
    pub count_buffer_offset: u64,
}

#[derive(Clone, Debug)]
pub enum DrawEventScan {
    Direct(DrawScan),
    Indirect {
        topology: u32,
        index_view: Option<md::IndexBufferView>,
        scan: IndirectDrawScan,
    },
}

fn indirect_draw_scan(
    capture: &crate::file::Capture,
    command: &md::Command,
    topology: u32,
    index_view: Option<md::IndexBufferView>,
) -> Result<DrawEventScan, Error> {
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
            "Direct3D 12 indirect draw scan requires an ExecuteIndirect command",
        ));
    };
    let signature = capture.command_signatures.get(command_signature).ok_or(
        Error::MissingCommandSignature {
            signature: command_signature.raw(),
        },
    )?;
    if signature.arguments.len() != 1 {
        return Err(windows_error(format!(
            "Direct3D 12 post-transform capture of ExecuteIndirect signature {} requires exactly one draw argument, found {}",
            command_signature.raw(),
            signature.arguments.len()
        )));
    }
    let (indexed, argument_bytes) = match signature.arguments[0] {
        md::IndirectArgument::Draw => (false, 16u32),
        md::IndirectArgument::DrawIndexed => (true, 20u32),
        ref other => {
            return Err(windows_error(format!(
                "Direct3D 12 post-transform capture requires a Draw or DrawIndexed indirect argument, found {other:?}"
            )));
        }
    };
    if signature.byte_stride < argument_bytes {
        return Err(windows_error(format!(
            "Direct3D 12 command signature {} stride {} truncates its draw argument",
            command_signature.raw(),
            signature.byte_stride
        )));
    }
    Ok(DrawEventScan::Indirect {
        topology,
        index_view,
        scan: IndirectDrawScan {
            indexed,
            max_command_count: *max_command_count,
            argument_buffer: *argument_buffer,
            argument_buffer_offset: *argument_buffer_offset,
            count_buffer: *count_buffer,
            count_buffer_offset: *count_buffer_offset,
        },
    })
}

pub fn decode_indirect_draw(
    bytes: &[u8],
    scan: &IndirectDrawScan,
    count_value: Option<u32>,
    topology: u32,
    index_view: Option<md::IndexBufferView>,
) -> Result<DrawScan, Error> {
    let count = match count_value {
        Some(value) => value.min(scan.max_command_count),
        None => scan.max_command_count,
    };
    if count == 0 {
        return Err(windows_error(
            "Direct3D 12 indirect draw executes no commands",
        ));
    }
    if count > 1 {
        return Err(windows_error(format!(
            "Direct3D 12 indirect post-transform capture supports one draw command, got {count}"
        )));
    }
    let start = usize::try_from(scan.argument_buffer_offset)
        .map_err(|_| windows_error("Direct3D 12 indirect argument offset overflows the host"))?;
    let width = if scan.indexed { 20usize } else { 16usize };
    let entry = bytes.get(start..start + width).ok_or_else(|| {
        windows_error("Direct3D 12 indirect argument buffer readback is truncated")
    })?;
    let read = |offset: usize| -> u32 {
        u32::from_le_bytes(entry[offset..offset + 4].try_into().expect("four bytes"))
    };
    if scan.indexed {
        Ok(DrawScan {
            indexed: true,
            vertex_count: read(0),
            instance_count: read(4).max(1),
            first_vertex: 0,
            first_index: read(8),
            base_vertex: read(12) as i32,
            start_instance: read(16),
            topology,
            index_view,
        })
    } else {
        Ok(DrawScan {
            indexed: false,
            vertex_count: read(0),
            instance_count: read(4).max(1),
            first_vertex: read(8),
            first_index: 0,
            base_vertex: 0,
            start_instance: read(12),
            topology,
            index_view: None,
        })
    }
}

pub fn scan_draw(
    capture: &crate::file::Capture,
    frame: u32,
    event: u32,
) -> Result<DrawEventScan, Error> {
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
            md::Command::IASetIndexBuffer { view } => index_view = *view,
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
        } => Ok(DrawEventScan::Direct(DrawScan {
            indexed: false,
            vertex_count: *vertex_count_per_instance,
            instance_count: (*instance_count).max(1),
            first_vertex: *start_vertex_location,
            first_index: 0,
            base_vertex: 0,
            start_instance: *start_instance_location,
            topology,
            index_view: None,
        })),
        md::Command::DrawIndexedInstanced {
            index_count_per_instance,
            instance_count,
            start_index_location,
            base_vertex_location,
            start_instance_location,
        } => Ok(DrawEventScan::Direct(DrawScan {
            indexed: true,
            vertex_count: *index_count_per_instance,
            instance_count: (*instance_count).max(1),
            first_vertex: 0,
            first_index: *start_index_location,
            base_vertex: *base_vertex_location,
            start_instance: *start_instance_location,
            topology,
            index_view,
        })),
        md::Command::ExecuteIndirect { .. } => {
            indirect_draw_scan(capture, command, topology, index_view)
        }
        _ => Err(windows_error(format!(
            "Direct3D 12 mesh capture requires a draw event, but event {event} is not a draw"
        ))),
    }
}

#[derive(Clone)]
struct StageShader {
    bytes: Vec<u8>,
    export: Option<String>,
    label: String,
}

impl StageShader {
    fn pipeline(bytes: &[u8], label: String) -> Self {
        Self {
            bytes: bytes.to_vec(),
            export: None,
            label,
        }
    }

    fn library(
        capture: &crate::file::Capture,
        candidate: &d3d_trace::ExportCandidate,
        label: String,
    ) -> Result<Self, Error> {
        let library = capture
            .state_objects
            .get(&candidate.owner)
            .and_then(|object| object.desc.subobjects.get(candidate.subobject))
            .and_then(|subobject| match subobject {
                md::StateSubobject::DxilLibrary { library, .. } => Some(library.clone()),
                _ => None,
            })
            .ok_or_else(|| {
                windows_error(format!(
                    "Direct3D 12 state object {} library subobject {} is missing",
                    candidate.owner.raw(),
                    candidate.subobject
                ))
            })?;
        Ok(Self {
            bytes: library,
            export: Some(candidate.original_name.clone()),
            label,
        })
    }

    fn is_dxil(&self) -> bool {
        godray_shader::dxil::is_dxil_container(&self.bytes)
    }

    fn is_dxbc(&self) -> bool {
        godray_shader::dxbc::is_container(&self.bytes)
    }

    fn ir(&self) -> Result<String, Error> {
        super::dxc::disassemble_ir(&self.bytes).map_err(windows_error)
    }
}

fn hull_metadata(
    shader: &StageShader,
    capability: &str,
) -> Result<godray_shader::output_mirror::HullStageInfo, Error> {
    if shader.is_dxil() {
        let ir = shader.ir()?;
        let result = match shader.export.as_deref() {
            Some(export) => godray_shader::dxil::meshout::library_hull_stage_info(&ir, export),
            None => godray_shader::dxil::meshout::hull_stage_info(&ir),
        };
        return result.map_err(|error| {
            windows_error(format!("{} {capability} metadata: {error}", shader.label))
        });
    }
    if shader.is_dxbc() {
        return godray_shader::dxbc::meshstage::hull_stage_info(&shader.bytes).map_err(|error| {
            windows_error(format!("{} {capability} metadata: {error}", shader.label))
        });
    }
    Err(windows_error(format!(
        "{} {capability} is not a DXIL or DXBC container",
        shader.label
    )))
}

fn geometry_metadata(
    shader: &StageShader,
) -> Result<godray_shader::output_mirror::GeometryStageInfo, Error> {
    if shader.is_dxil() {
        let ir = shader.ir()?;
        let result = match shader.export.as_deref() {
            Some(export) => godray_shader::dxil::meshout::library_geometry_stage_info(&ir, export),
            None => godray_shader::dxil::meshout::geometry_stage_info(&ir),
        };
        return result.map_err(|error| {
            windows_error(format!(
                "{} geometry shader metadata: {error}",
                shader.label
            ))
        });
    }
    if shader.is_dxbc() {
        return godray_shader::dxbc::meshstage::geometry_stage_info(&shader.bytes).map_err(
            |error| {
                windows_error(format!(
                    "{} geometry shader metadata: {error}",
                    shader.label
                ))
            },
        );
    }
    Err(windows_error(format!(
        "{} geometry shader is not a DXIL or DXBC container",
        shader.label
    )))
}

fn domain_metadata(shader: &StageShader) -> Result<(u32, u32), Error> {
    if shader.is_dxil() {
        let ir = shader.ir()?;
        let result = match shader.export.as_deref() {
            Some(export) => godray_shader::dxil::meshout::library_domain_stage_info(&ir, export),
            None => godray_shader::dxil::meshout::domain_stage_info(&ir),
        };
        let info = result.map_err(|error| {
            windows_error(format!("{} domain shader metadata: {error}", shader.label))
        })?;
        return Ok((info.domain, info.input_control_points));
    }
    if shader.is_dxbc() {
        let info =
            godray_shader::dxbc::meshstage::domain_stage_info(&shader.bytes).map_err(|error| {
                windows_error(format!("{} domain shader metadata: {error}", shader.label))
            })?;
        return Ok((info.domain, info.input_control_points));
    }
    Err(windows_error(format!(
        "{} domain shader is not a DXIL or DXBC container",
        shader.label
    )))
}

struct OutputInstrumentation {
    output: godray_shader::dxil::meshout::OutputMirror,
    bytecode: Vec<u8>,
}

fn instrument_output_stage(
    shader: &StageShader,
    mapping: godray_shader::dxil::meshout::OutputMapping,
    occupied: &godray_shader::dxil::UavRanges,
    capability: &str,
) -> Result<OutputInstrumentation, Error> {
    if shader.is_dxil() {
        let ir = shader.ir()?;
        let instrumented = match shader.export.as_deref() {
            Some(export) => godray_shader::dxil::meshout::instrument_library_output(
                &ir, export, mapping, occupied,
            ),
            None => godray_shader::dxil::meshout::instrument_output(&ir, mapping, occupied),
        }
        .map_err(|error| windows_error(format!("{capability}: {error}")))?;
        let bytecode = super::dxc::assemble_container(&instrumented.ir)
            .map_err(|error| windows_error(format!("{capability} assembly: {error}")))?;
        return Ok(OutputInstrumentation {
            output: instrumented.output,
            bytecode,
        });
    }
    if shader.is_dxbc() {
        let instrumented = godray_shader::dxbc::meshout::instrument_vertex_output(
            &shader.bytes,
            mapping,
            occupied.bitmask(),
        )
        .map_err(|error| windows_error(format!("{capability}: {error}")))?;
        return Ok(OutputInstrumentation {
            output: instrumented.output,
            bytecode: instrumented.bytecode,
        });
    }
    Err(windows_error(format!(
        "{capability}: {} has no DXIL or DXBC container",
        shader.label
    )))
}

fn instrument_hull_stage(
    shader: &StageShader,
    output_control_points: u32,
    occupied: &godray_shader::dxil::UavRanges,
    capability: &str,
) -> Result<OutputInstrumentation, Error> {
    if shader.is_dxil() {
        let ir = shader.ir()?;
        let instrumented = match shader.export.as_deref() {
            Some(export) => godray_shader::dxil::meshout::instrument_library_control_output(
                &ir,
                export,
                output_control_points,
                occupied,
            ),
            None => godray_shader::dxil::meshout::instrument_control_output(
                &ir,
                output_control_points,
                occupied,
            ),
        }
        .map_err(|error| windows_error(format!("{capability}: {error}")))?;
        let bytecode = super::dxc::assemble_container(&instrumented.ir)
            .map_err(|error| windows_error(format!("{capability} assembly: {error}")))?;
        return Ok(OutputInstrumentation {
            output: instrumented.output,
            bytecode,
        });
    }
    if shader.is_dxbc() {
        let instrumented = godray_shader::dxbc::meshstage::instrument_control_output(
            &shader.bytes,
            output_control_points,
            occupied.bitmask(),
        )
        .map_err(|error| windows_error(format!("{capability}: {error}")))?;
        return Ok(OutputInstrumentation {
            output: instrumented.output,
            bytecode: instrumented.bytecode,
        });
    }
    Err(windows_error(format!(
        "{capability}: {} has no DXIL or DXBC container",
        shader.label
    )))
}

struct GeometryInstrumentation {
    output: godray_shader::dxil::meshout::OutputMirror,
    bytecode: Vec<u8>,
    max_vertices: u32,
    slot_count: u32,
    data_offset: u32,
    metadata_offset: u32,
    metadata_bytes: u32,
}

fn instrument_geometry_stage(
    shader: &StageShader,
    addressing: godray_shader::output_mirror::GeometryAddressing,
    occupied: &godray_shader::dxil::UavRanges,
    capability: &str,
) -> Result<GeometryInstrumentation, Error> {
    if shader.is_dxil() {
        let ir = shader.ir()?;
        let instrumented = match shader.export.as_deref() {
            Some(export) => godray_shader::dxil::meshout::instrument_library_geometry_output(
                &ir, export, addressing, occupied,
            ),
            None => {
                godray_shader::dxil::meshout::instrument_geometry_output(&ir, addressing, occupied)
            }
        }
        .map_err(|error| windows_error(format!("{capability}: {error}")))?;
        let bytecode = super::dxc::assemble_container(&instrumented.ir)
            .map_err(|error| windows_error(format!("{capability} assembly: {error}")))?;
        return Ok(GeometryInstrumentation {
            output: instrumented.output,
            bytecode,
            max_vertices: instrumented.max_vertices,
            slot_count: instrumented.slot_count,
            data_offset: instrumented.data_offset,
            metadata_offset: instrumented.metadata_offset,
            metadata_bytes: instrumented.metadata_bytes,
        });
    }
    if shader.is_dxbc() {
        let instrumented = godray_shader::dxbc::meshstage::instrument_geometry_output(
            &shader.bytes,
            addressing,
            occupied.bitmask(),
        )
        .map_err(|error| windows_error(format!("{capability}: {error}")))?;
        return Ok(GeometryInstrumentation {
            output: instrumented.output,
            bytecode: instrumented.bytecode,
            max_vertices: instrumented.max_vertices,
            slot_count: instrumented.slot_count,
            data_offset: instrumented.data_offset,
            metadata_offset: instrumented.metadata_offset,
            metadata_bytes: instrumented.metadata_bytes,
        });
    }
    Err(windows_error(format!(
        "{capability}: {} has no DXIL or DXBC container",
        shader.label
    )))
}

struct DomainInstrumentation {
    output: godray_shader::dxil::meshout::OutputMirror,
    bytecode: Vec<u8>,
    data_offset: u32,
    meta_offset: u32,
    meta_stride: u32,
    buffer_bytes: u64,
}

fn instrument_domain_stage(
    shader: &StageShader,
    capacity: u32,
    occupied: &godray_shader::dxil::UavRanges,
    capability: &str,
) -> Result<DomainInstrumentation, Error> {
    if shader.is_dxil() {
        let ir = shader.ir()?;
        let instrumented = match shader.export.as_deref() {
            Some(export) => godray_shader::dxil::meshout::instrument_library_domain_output(
                &ir, export, capacity, occupied,
            ),
            None => godray_shader::dxil::meshout::instrument_domain_output(&ir, capacity, occupied),
        }
        .map_err(|error| windows_error(format!("{capability}: {error}")))?;
        let bytecode = super::dxc::assemble_container(&instrumented.ir)
            .map_err(|error| windows_error(format!("{capability} assembly: {error}")))?;
        return Ok(DomainInstrumentation {
            output: instrumented.output,
            bytecode,
            data_offset: instrumented.data_offset,
            meta_offset: instrumented.meta_offset,
            meta_stride: instrumented.meta_stride,
            buffer_bytes: instrumented.buffer_bytes,
        });
    }
    if shader.is_dxbc() {
        let instrumented = godray_shader::dxbc::meshstage::instrument_domain_output(
            &shader.bytes,
            capacity,
            occupied.bitmask(),
        )
        .map_err(|error| windows_error(format!("{capability}: {error}")))?;
        return Ok(DomainInstrumentation {
            output: instrumented.output,
            bytecode: instrumented.bytecode,
            data_offset: instrumented.data_offset,
            meta_offset: instrumented.meta_offset,
            meta_stride: instrumented.meta_stride,
            buffer_bytes: instrumented.buffer_bytes,
        });
    }
    Err(windows_error(format!(
        "{capability}: {} has no DXIL or DXBC container",
        shader.label
    )))
}

fn find_generic_program_subobjects(
    capture: &crate::file::Capture,
    state_object: ObjectId,
    program_name: &str,
    depth: usize,
) -> Result<Option<(ObjectId, Vec<u32>)>, Error> {
    if depth > 16 {
        return Err(windows_error(format!(
            "Direct3D 12 state object {state_object} nests collections too deeply for mesh capture",
            state_object = state_object.raw()
        )));
    }
    let object = capture
        .state_objects
        .get(&state_object)
        .ok_or(Error::MissingStateObject {
            state_object: state_object.raw(),
        })?;
    for subobject in &object.desc.subobjects {
        if let md::StateSubobject::GenericProgram {
            program_name: name,
            subobjects,
            ..
        } = subobject
            && name == program_name
        {
            return Ok(Some((state_object, subobjects.clone())));
        }
    }
    if let Some(base) = object.base
        && let Some(found) =
            find_generic_program_subobjects(capture, base, program_name, depth + 1)?
    {
        return Ok(Some(found));
    }
    for subobject in &object.desc.subobjects {
        if let md::StateSubobject::ExistingCollection {
            collection: Some(collection),
            ..
        } = subobject
            && let Some(found) =
                find_generic_program_subobjects(capture, *collection, program_name, depth + 1)?
        {
            return Ok(Some(found));
        }
    }
    Ok(None)
}

fn generic_program_strip_cut(
    capture: &crate::file::Capture,
    state_object: ObjectId,
    program_name: &str,
) -> Result<u32, Error> {
    let Some((owner, subobjects)) =
        find_generic_program_subobjects(capture, state_object, program_name, 0)?
    else {
        return Ok(0);
    };
    let object = capture
        .state_objects
        .get(&owner)
        .ok_or(Error::MissingStateObject {
            state_object: owner.raw(),
        })?;
    for index in subobjects {
        let Some(md::StateSubobject::Graphics(subobject)) =
            object.desc.subobjects.get(index as usize)
        else {
            continue;
        };
        if let md::PipelineSubobject::IbStripCutValue(value) = subobject.as_ref() {
            return Ok(*value);
        }
    }
    Ok(0)
}

struct Shaders {
    vs: StageShader,
    hs: Option<StageShader>,
    ds: Option<StageShader>,
    gs: Option<StageShader>,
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

fn input_primitive_count(topology: u32, stream: &[u32], cut: Option<u32>) -> Result<u32, Error> {
    let (width, strip) = match topology {
        D3D_PRIMITIVE_TOPOLOGY_POINTLIST => (1usize, false),
        D3D_PRIMITIVE_TOPOLOGY_LINELIST => (2, false),
        D3D_PRIMITIVE_TOPOLOGY_LINESTRIP => (2, true),
        D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST => (3, false),
        D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP => (3, true),
        other => {
            return Err(windows_error(format!(
                "Direct3D 12 post-transform capture cannot count input primitives for topology {other}"
            )));
        }
    };
    if !strip {
        let count = stream.len() / width;
        return u32::try_from(count)
            .map_err(|_| windows_error("Direct3D 12 input primitive count overflows"));
    }
    let mut count = 0usize;
    let mut run = 0usize;
    let mut flush = |run: &mut usize| {
        if *run >= width {
            count += *run - width + 1;
        }
        *run = 0;
    };
    for index in stream {
        if Some(*index) == cut {
            flush(&mut run);
            continue;
        }
        run += 1;
    }
    flush(&mut run);
    u32::try_from(count).map_err(|_| windows_error("Direct3D 12 input primitive count overflows"))
}

fn tessellation_vertex_bound(domain: u32, max_factor: f32) -> u64 {
    let n = (max_factor.clamp(1.0, 64.0).ceil() as u64) + 2;
    match domain {
        2 => n * (n + 1) / 2,
        3 => n * n,
        _ => n,
    }
}

fn tessellation_primitive_bound(domain: u32, max_factor: f32) -> u64 {
    let n = (max_factor.clamp(1.0, 64.0).ceil() as u64) + 2;
    match domain {
        2 => n * n,
        3 => 2 * n * n,
        _ => 2 * n,
    }
}

fn align_up(value: u64, alignment: u64) -> Result<u64, Error> {
    value
        .checked_add(alignment - 1)
        .map(|value| value / alignment * alignment)
        .ok_or_else(|| windows_error("Direct3D 12 mesh capture buffer size overflow"))
}

pub fn plan_mesh_capture(
    capture: &crate::file::Capture,
    frame: u32,
    event: u32,
    validate_ir: bool,
    requested_stage: Option<godray_shader::reflect::ShaderStage>,
    scan: &DrawScan,
    index_bytes: &[u8],
    index_format: u32,
) -> Result<MeshPlan, Error> {
    if let Some(stage) = requested_stage
        && !matches!(
            stage,
            godray_shader::reflect::ShaderStage::Vertex
                | godray_shader::reflect::ShaderStage::TessellationControl
                | godray_shader::reflect::ShaderStage::TessellationEvaluation
                | godray_shader::reflect::ShaderStage::Geometry
        )
    {
        return Err(windows_error(format!(
            "Direct3D 12 mesh capture cannot export the {} shader stage",
            stage.name()
        )));
    }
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
    let binding = d3d_trace::scan_binding(
        capture,
        &commands,
        index,
        godray_shader::trace::TraceStage::Vertex,
    )?;
    let (target, root_parameter, occupied, strip_cut, shaders) = match binding {
        ShaderBinding::Pipeline {
            pipeline,
            root_signature,
        } => {
            let description = capture
                .pipelines
                .get(&pipeline)
                .ok_or(Error::MissingPipeline {
                    pipeline: pipeline.raw(),
                })?;
            let Some(graphics) = description.graphics() else {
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
            let root = capture.root_signatures.get(&root_signature).ok_or(
                Error::MissingRootSignature {
                    root_signature: root_signature.raw(),
                },
            )?;
            let blob = crate::windows::root_signature::resolve_root_signature_blob(root)
                .map_err(windows_error)?;
            let (root_parameter, occupied) = d3d_trace::inspect_root_signature(&blob)?;
            let label = format!("Direct3D 12 pipeline {}", pipeline.raw());
            let shaders = Shaders {
                vs: StageShader::pipeline(graphics.vs, format!("{label} vertex shader")),
                hs: (!graphics.hs.is_empty())
                    .then(|| StageShader::pipeline(graphics.hs, format!("{label} hull shader"))),
                ds: (!graphics.ds.is_empty())
                    .then(|| StageShader::pipeline(graphics.ds, format!("{label} domain shader"))),
                gs: (!graphics.gs.is_empty()).then(|| {
                    StageShader::pipeline(graphics.gs, format!("{label} geometry shader"))
                }),
            };
            (
                MeshTarget::Pipeline {
                    pipeline,
                    root_signature,
                },
                root_parameter,
                occupied,
                graphics.ib_strip_cut_value,
                shaders,
            )
        }
        ShaderBinding::GenericProgram {
            state_object,
            program_name,
            ..
        } => {
            let object =
                capture
                    .state_objects
                    .get(&state_object)
                    .ok_or(Error::MissingStateObject {
                        state_object: state_object.raw(),
                    })?;
            if object.desc.object_type != 4 {
                return Err(windows_error(format!(
                    "Direct3D 12 generic program {program_name:?} requires an executable state object, got state object {}",
                    state_object.raw()
                )));
            }
            let vertex = d3d_trace::find_generic_program_export(
                capture,
                state_object,
                &program_name,
                godray_shader::trace::TraceStage::Vertex,
            )?
            .ok_or_else(|| {
                windows_error(format!(
                    "Direct3D 12 generic program {program_name:?} has no vertex shader export"
                ))
            })?;
            let hull = d3d_trace::find_generic_program_export(
                capture,
                state_object,
                &program_name,
                godray_shader::trace::TraceStage::TessellationControl,
            )?;
            let domain = d3d_trace::find_generic_program_export(
                capture,
                state_object,
                &program_name,
                godray_shader::trace::TraceStage::TessellationEvaluation,
            )?;
            let geometry = d3d_trace::find_generic_program_export(
                capture,
                state_object,
                &program_name,
                godray_shader::trace::TraceStage::Geometry,
            )?;
            let target_candidate = match requested_stage {
                Some(godray_shader::reflect::ShaderStage::TessellationControl) => {
                    hull.clone().ok_or_else(|| {
                        windows_error(
                            "Direct3D 12 tessellation control export requires a hull shader in the pipeline",
                        )
                    })?
                }
                Some(godray_shader::reflect::ShaderStage::TessellationEvaluation) => {
                    domain.clone().ok_or_else(|| {
                        windows_error(
                            "Direct3D 12 tessellation evaluation export requires a domain shader in the pipeline",
                        )
                    })?
                }
                Some(godray_shader::reflect::ShaderStage::Geometry) => {
                    geometry.clone().ok_or_else(|| {
                        windows_error(
                            "Direct3D 12 geometry export requires a geometry shader in the pipeline",
                        )
                    })?
                }
                _ => {
                    if let Some(geometry) = &geometry
                        && requested_stage.is_none()
                    {
                        geometry.clone()
                    } else if let Some(domain) = &domain
                        && requested_stage.is_none()
                    {
                        domain.clone()
                    } else {
                        vertex.clone()
                    }
                }
            };
            let context = d3d_trace::prepare_state_object_context(
                capture,
                state_object,
                target_candidate.clone(),
                "mesh capture",
            )?;
            let root_parameter = context.root_parameter;
            let occupied = context.occupied_uav_slots;
            let label = format!("Direct3D 12 generic program {program_name:?}");
            let stage_shader = |candidate: &d3d_trace::ExportCandidate,
                                capability: &str|
             -> Result<StageShader, Error> {
                StageShader::library(
                    capture,
                    candidate,
                    format!("{label} {capability} export {:?}", candidate.export_name),
                )
            };
            let shaders = Shaders {
                vs: stage_shader(&vertex, "vertex shader")?,
                hs: hull
                    .as_ref()
                    .map(|candidate| stage_shader(candidate, "hull shader"))
                    .transpose()?,
                ds: domain
                    .as_ref()
                    .map(|candidate| stage_shader(candidate, "domain shader"))
                    .transpose()?,
                gs: geometry
                    .as_ref()
                    .map(|candidate| stage_shader(candidate, "geometry shader"))
                    .transpose()?,
            };
            let strip_cut = generic_program_strip_cut(capture, state_object, &program_name)?;
            (
                MeshTarget::GenericProgram {
                    state_object,
                    program_name,
                    target: target_candidate.into(),
                    vertex: vertex.into(),
                },
                root_parameter,
                occupied,
                strip_cut,
                shaders,
            )
        }
    };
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
            .copied()
            .collect()
    } else {
        (0..scan.vertex_count).collect()
    };
    let low = adjusted.iter().copied().min().unwrap_or(0);
    let high = adjusted.iter().copied().max().unwrap_or(0);
    let span = high.wrapping_sub(low).wrapping_add(1);
    if span == 0 {
        return Err(windows_error(
            "Direct3D 12 mesh capture found an empty vertex range",
        ));
    }
    let draw = if scan.indexed {
        MeshDrawPlan::DrawIndexed {
            index_count: scan.vertex_count,
            instance_count: scan.instance_count,
            start_index: scan.first_index,
            base_vertex: scan.base_vertex,
            start_instance: scan.start_instance,
        }
    } else {
        MeshDrawPlan::Draw {
            vertex_count: scan.vertex_count,
            instance_count: scan.instance_count,
            start_vertex: scan.first_vertex,
            start_instance: scan.start_instance,
        }
    };
    let target_stage = requested_stage.unwrap_or_else(|| {
        if shaders.gs.is_some() {
            godray_shader::reflect::ShaderStage::Geometry
        } else if shaders.ds.is_some() {
            godray_shader::reflect::ShaderStage::TessellationEvaluation
        } else {
            godray_shader::reflect::ShaderStage::Vertex
        }
    });
    let (stage, bytecode, pass_bytes, instance_passes) = match target_stage {
        godray_shader::reflect::ShaderStage::TessellationControl => {
            let Some(hs) = shaders.hs.as_ref() else {
                return Err(windows_error(
                    "Direct3D 12 tessellation control export requires a hull shader in the pipeline",
                ));
            };
            let info = hull_metadata(hs, "hull shader")?;
            if scan.topology < D3D_PRIMITIVE_TOPOLOGY_PATCH_BASE {
                return Err(windows_error(
                    "Direct3D 12 tessellation control export requires patch list topology",
                ));
            }
            let input_control_points = scan.topology - D3D_PRIMITIVE_TOPOLOGY_PATCH_BASE + 1;
            if info.input_control_points != 0 && info.input_control_points != input_control_points {
                return Err(windows_error(format!(
                    "Direct3D 12 hull shader expects {input_control_points} input control points but declares {}",
                    info.input_control_points
                )));
            }
            let elements = stream.len() as u32;
            if input_control_points == 0 || !elements.is_multiple_of(input_control_points) {
                return Err(windows_error(
                    "Direct3D 12 tessellation control export found a partial input patch",
                ));
            }
            let patches = elements / input_control_points;
            if patches == 0 {
                return Err(windows_error(
                    "Direct3D 12 tessellation control export found no complete patch",
                ));
            }
            let output_control_points = info.output_control_points.max(1);
            let OutputInstrumentation { output, bytecode } = instrument_hull_stage(
                hs,
                output_control_points,
                &occupied,
                "Direct3D 12 tessellation control instrumentation",
            )?;
            let stride = u64::from(output.stride);
            let slots = u64::from(patches) * u64::from(output_control_points);
            let per_pass = slots.checked_mul(stride).ok_or_else(|| {
                windows_error("Direct3D 12 tessellation control buffer size overflow")
            })?;
            let pass_bytes = align_up(per_pass, PASS_ALIGNMENT)?;
            (
                MirrorStage::Hull {
                    output,
                    patches,
                    output_control_points,
                },
                bytecode,
                pass_bytes,
                true,
            )
        }
        godray_shader::reflect::ShaderStage::Geometry => {
            let Some(gs) = shaders.gs.as_ref() else {
                return Err(windows_error(
                    "Direct3D 12 geometry export requires a geometry shader in the pipeline",
                ));
            };
            let info = geometry_metadata(gs)?;
            let (addressing, ticketed, capacity) = if scan.topology
                >= D3D_PRIMITIVE_TOPOLOGY_PATCH_BASE
            {
                let Some(hs) = shaders.hs.as_ref() else {
                    return Err(windows_error(
                        "Direct3D 12 geometry shader tessellation capture requires a hull shader",
                    ));
                };
                let input_control_points = scan.topology - D3D_PRIMITIVE_TOPOLOGY_PATCH_BASE + 1;
                let elements = stream.len() as u32;
                if input_control_points == 0 || !elements.is_multiple_of(input_control_points) {
                    return Err(windows_error(
                        "Direct3D 12 geometry shader tessellation capture found a partial input patch",
                    ));
                }
                let patches = elements / input_control_points;
                if patches == 0 {
                    return Err(windows_error(
                        "Direct3D 12 geometry shader tessellation capture found no complete patch",
                    ));
                }
                let hull = hull_metadata(hs, "hull shader")?;
                let bound = tessellation_primitive_bound(
                    hull.domain,
                    hull.max_tess_factor.clamp(1.0, 64.0),
                );
                let capacity = u64::from(patches)
                    .checked_mul(bound)
                    .and_then(|value| u32::try_from(value).ok())
                    .ok_or_else(|| {
                        windows_error("Direct3D 12 geometry shader invocation capacity overflows")
                    })?;
                (
                    godray_shader::output_mirror::GeometryAddressing::Ticket { capacity },
                    true,
                    capacity,
                )
            } else {
                let input_primitives = input_primitive_count(scan.topology, &stream, cut_value)?;
                if input_primitives == 0 {
                    return Err(windows_error(
                        "Direct3D 12 geometry shader capture found no input primitives",
                    ));
                }
                (
                    godray_shader::output_mirror::GeometryAddressing::Primitive {
                        input_primitives,
                    },
                    false,
                    input_primitives,
                )
            };
            let GeometryInstrumentation {
                output,
                bytecode,
                max_vertices,
                slot_count,
                data_offset,
                metadata_offset,
                metadata_bytes,
            } = instrument_geometry_stage(
                gs,
                addressing,
                &occupied,
                "Direct3D 12 geometry shader instrumentation",
            )?;
            let per_pass = u64::from(slot_count)
                .checked_mul(u64::from(output.stride))
                .and_then(|bytes| {
                    bytes
                        .checked_add(u64::from(data_offset))
                        .and_then(|bytes| bytes.checked_add(u64::from(metadata_bytes)))
                })
                .ok_or_else(|| windows_error("Direct3D 12 geometry shader buffer size overflow"))?;
            let pass_bytes = align_up(per_pass, PASS_ALIGNMENT)?;
            (
                MirrorStage::Geometry {
                    output,
                    max_vertices,
                    output_topology: info.output_topology,
                    ticketed,
                    capacity,
                    data_offset,
                    metadata_offset,
                },
                bytecode,
                pass_bytes,
                true,
            )
        }
        godray_shader::reflect::ShaderStage::TessellationEvaluation => {
            let Some(ds) = shaders.ds.as_ref() else {
                return Err(windows_error(
                    "Direct3D 12 tessellation evaluation export requires a domain shader in the pipeline",
                ));
            };
            let Some(hs) = shaders.hs.as_ref() else {
                return Err(windows_error(
                    "Direct3D 12 tessellation evaluation export requires a hull shader alongside the domain shader",
                ));
            };
            let hull = hull_metadata(hs, "hull shader")?;
            let (domain_type, domain_input_control_points) = domain_metadata(ds)?;
            if domain_type != hull.domain {
                return Err(windows_error(
                    "Direct3D 12 hull and domain shaders declare different tessellation domains",
                ));
            }
            if scan.topology < D3D_PRIMITIVE_TOPOLOGY_PATCH_BASE {
                return Err(windows_error(
                    "Direct3D 12 tessellation evaluation export requires patch list topology",
                ));
            }
            let input_control_points = scan.topology - D3D_PRIMITIVE_TOPOLOGY_PATCH_BASE + 1;
            if hull.input_control_points != input_control_points {
                return Err(windows_error(format!(
                    "Direct3D 12 hull shader expects {input_control_points} input control points but declares {}",
                    hull.input_control_points
                )));
            }
            if domain_input_control_points != 0
                && domain_input_control_points != hull.output_control_points
            {
                return Err(windows_error(format!(
                    "Direct3D 12 domain shader expects {domain_input_control_points} input control points but the hull shader outputs {}",
                    hull.output_control_points
                )));
            }
            let elements = stream.len() as u32;
            if !elements.is_multiple_of(input_control_points) {
                return Err(windows_error(
                    "Direct3D 12 tessellation evaluation export found a partial input patch",
                ));
            }
            let patches = elements / input_control_points;
            if patches == 0 {
                return Err(windows_error(
                    "Direct3D 12 tessellation evaluation export found no complete patch",
                ));
            }
            let max_tess_factor = hull.max_tess_factor.clamp(1.0, 64.0);
            let bound = tessellation_vertex_bound(hull.domain, max_tess_factor);
            let capacity = u64::from(patches)
                .checked_mul(bound)
                .and_then(|value| u32::try_from(value).ok())
                .ok_or_else(|| {
                    windows_error("Direct3D 12 tessellation mirror capacity overflows")
                })?;
            if capacity == 0 {
                return Err(windows_error(
                    "Direct3D 12 tessellation mirror capacity is empty",
                ));
            }
            let DomainInstrumentation {
                output,
                bytecode,
                data_offset,
                meta_offset,
                meta_stride,
                buffer_bytes,
            } = instrument_domain_stage(
                ds,
                capacity,
                &occupied,
                "Direct3D 12 domain shader instrumentation",
            )?;
            let pass_bytes = align_up(buffer_bytes, PASS_ALIGNMENT)?;
            (
                MirrorStage::Domain {
                    output,
                    tessellation: TessellationPlan {
                        domain: hull.domain,
                        partitioning: hull.partitioning,
                        output_primitive: hull.output_primitive,
                        patches,
                        output_control_points: hull.output_control_points,
                        capacity,
                        max_tess_factor,
                    },
                    data_offset,
                    meta_offset,
                    meta_stride,
                },
                bytecode,
                pass_bytes,
                true,
            )
        }
        _ => {
            let mapping = godray_shader::output_mirror::OutputMapping {
                span,
                vertex_base: low,
                instance_base: 0,
            };
            let OutputInstrumentation { output, bytecode } = instrument_output_stage(
                &shaders.vs,
                mapping,
                &occupied,
                "Direct3D 12 mesh capture instrumentation",
            )?;
            let stride = u64::from(output.stride.max(16));
            let total_slots = u64::from(span)
                .checked_mul(u64::from(scan.instance_count))
                .ok_or_else(|| {
                    windows_error("Direct3D 12 mesh capture invocation count overflow")
                })?;
            let pass_bytes = total_slots
                .checked_mul(stride)
                .and_then(|bytes| bytes.checked_add(256))
                .ok_or_else(|| windows_error("Direct3D 12 mesh capture buffer size overflow"))?;
            (
                MirrorStage::Vertex {
                    output,
                    span,
                    vertex_base: low,
                },
                bytecode,
                pass_bytes,
                false,
            )
        }
    };
    let _ = validate_ir;
    let passes = if instance_passes {
        u64::from(scan.instance_count)
    } else {
        1
    };
    let buffer_bytes = pass_bytes
        .checked_mul(passes)
        .ok_or_else(|| windows_error("Direct3D 12 mesh capture buffer size overflow"))?;
    if buffer_bytes > (1u64 << 34) {
        return Err(windows_error(
            "Direct3D 12 mesh capture buffer exceeds memory bounds",
        ));
    }
    Ok(MeshPlan {
        event,
        target,
        root_parameter,
        vertex_count: scan.vertex_count,
        instance_count: scan.instance_count,
        indexed: scan.indexed,
        base_vertex: scan.base_vertex,
        first_index: scan.first_index,
        first_vertex: scan.first_vertex,
        topology: scan.topology,
        index_bytes: index_bytes.to_vec(),
        index_format16: index_format == DXGI_FORMAT_R16_UINT,
        strip_cut,
        stage,
        bytecode,
        draw,
        pass_bytes,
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
pub enum MeshShaderTarget {
    Pipeline {
        pipeline: ObjectId,
        root_signature: ObjectId,
        root_blob: Vec<u8>,
        root_parameter: u32,
    },
    GenericProgram {
        state_object: ObjectId,
        program_name: String,
        mesh: GenericProgramPass,
        task: Option<GenericProgramPass>,
    },
}

#[derive(Clone, Debug)]
pub struct GenericProgramPass {
    pub(super) root_parameter: u32,
    pub(super) patches: std::collections::BTreeMap<ObjectId, d3d_trace::StateObjectPatch>,
    pub(super) root_blob: Vec<u8>,
    pub(super) root_node_mask: u32,
}

#[derive(Clone, Debug)]
pub struct MeshShaderPlan {
    pub event: u32,
    pub target: MeshShaderTarget,
    pub segments: Vec<[u32; 3]>,
    pub indirect: bool,
    pub has_task: bool,
    pub mesh_instrumented: godray_shader::dxil::msout::InstrumentedMesh,
    pub mesh_bytecode: Vec<u8>,
    pub task_instrumented: Option<godray_shader::dxil::msout::InstrumentedTask>,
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
    struct GenericProgramSource {
        state_object: ObjectId,
        program_name: String,
        mesh: (d3d_trace::StateObjectStageContext, Vec<u8>),
        task: Option<(d3d_trace::StateObjectStageContext, Vec<u8>)>,
    }
    enum ProgramSource {
        Pipeline {
            pipeline: ObjectId,
            root_signature: ObjectId,
            serialized_root: Option<Vec<u8>>,
            mesh_code: Vec<u8>,
            task_code: Option<Vec<u8>>,
        },
        GenericProgram(Box<GenericProgramSource>),
    }
    let source = match d3d_trace::scan_binding(
        capture,
        &commands,
        index,
        godray_shader::trace::TraceStage::Mesh,
    )? {
        ShaderBinding::Pipeline {
            pipeline,
            root_signature,
        } => {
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
            if !godray_shader::dxil::is_dxil_container(mesh_code) {
                return Err(windows_error(format!(
                    "Direct3D 12 pipeline {} mesh shader is not a DXIL container and cannot be instrumented",
                    pipeline.raw()
                )));
            }
            let task_code = stream_shader(stream, false);
            if let Some(code) = task_code
                && !godray_shader::dxil::is_dxil_container(code)
            {
                return Err(windows_error(format!(
                    "Direct3D 12 pipeline {} amplification shader is not a DXIL container and cannot be instrumented",
                    pipeline.raw()
                )));
            }
            let serialized_root = stream.subobjects.iter().position(|subobject| {
                matches!(subobject, md::PipelineSubobject::SerializedRootSignature(_))
            });
            let serialized_root = match serialized_root {
                Some(index) => match &stream.subobjects[index] {
                    md::PipelineSubobject::SerializedRootSignature(blob) => Some(blob.clone()),
                    _ => unreachable!("serialized root signature index"),
                },
                None => None,
            };
            ProgramSource::Pipeline {
                pipeline,
                root_signature,
                serialized_root,
                mesh_code: mesh_code.to_vec(),
                task_code: task_code.map(<[u8]>::to_vec),
            }
        }
        ShaderBinding::GenericProgram {
            state_object,
            program_name,
            ..
        } => {
            let object =
                capture
                    .state_objects
                    .get(&state_object)
                    .ok_or(Error::MissingStateObject {
                        state_object: state_object.raw(),
                    })?;
            if object.desc.object_type != 4 {
                return Err(windows_error(format!(
                    "Direct3D 12 generic program {program_name:?} requires an executable state object, got state object {}",
                    state_object.raw()
                )));
            }
            let mesh_candidate = d3d_trace::find_generic_program_export(
                capture,
                state_object,
                &program_name,
                godray_shader::trace::TraceStage::Mesh,
            )?
            .ok_or_else(|| {
                windows_error(format!(
                    "Direct3D 12 generic program {program_name:?} has no mesh shader export"
                ))
            })?;
            let mesh_context = d3d_trace::prepare_state_object_context(
                capture,
                state_object,
                mesh_candidate,
                "mesh capture",
            )?;
            let task_candidate = d3d_trace::find_generic_program_export(
                capture,
                state_object,
                &program_name,
                godray_shader::trace::TraceStage::Task,
            )?;
            let task_context = match task_candidate {
                Some(candidate) => Some(d3d_trace::prepare_state_object_context(
                    capture,
                    state_object,
                    candidate,
                    "mesh capture",
                )?),
                None => None,
            };
            let mesh_code = mesh_context.library.clone();
            if !godray_shader::dxil::is_dxil_container(&mesh_code) {
                return Err(windows_error(format!(
                    "Direct3D 12 generic program {program_name:?} mesh shader is not a DXIL container and cannot be instrumented"
                )));
            }
            let task = match task_context {
                Some(context) => {
                    if !godray_shader::dxil::is_dxil_container(&context.library) {
                        return Err(windows_error(format!(
                            "Direct3D 12 generic program {program_name:?} amplification shader is not a DXIL container and cannot be instrumented"
                        )));
                    }
                    let code = context.library.clone();
                    Some((context, code))
                }
                None => None,
            };
            ProgramSource::GenericProgram(Box::new(GenericProgramSource {
                state_object,
                program_name,
                mesh: (mesh_context, mesh_code),
                task,
            }))
        }
    };
    let has_task = match &source {
        ProgramSource::Pipeline { task_code, .. } => task_code.is_some(),
        ProgramSource::GenericProgram(source) => source.task.is_some(),
    };
    let first = segments[0];
    let addressing = if has_task || scan.indirect() {
        godray_shader::dxil::msout::MeshAddressing::Ticket
    } else {
        godray_shader::dxil::msout::MeshAddressing::Linear { dims: first }
    };
    let (mesh_code, mesh_occupied) =
        match &source {
            ProgramSource::Pipeline {
                root_signature,
                mesh_code,
                ..
            } => {
                let root = capture.root_signatures.get(root_signature).ok_or(
                    Error::MissingRootSignature {
                        root_signature: root_signature.raw(),
                    },
                )?;
                let blob = crate::windows::root_signature::resolve_root_signature_blob(root)
                    .map_err(windows_error)?;
                let (_, occupied) = d3d_trace::inspect_root_signature(&blob)?;
                (mesh_code.as_slice(), occupied)
            }
            ProgramSource::GenericProgram(source) => (
                source.mesh.1.as_slice(),
                source.mesh.0.occupied_uav_slots.clone(),
            ),
        };
    let mesh_ir = super::dxc::disassemble_ir(mesh_code).map_err(windows_error)?;
    let mesh_instrumented =
        godray_shader::dxil::msout::instrument_mesh(&mesh_ir, addressing, &mesh_occupied).map_err(
            |error| {
                windows_error(format!(
                    "Direct3D 12 mesh shader capture instrumentation: {error}"
                ))
            },
        )?;
    let mesh_bytecode =
        super::dxc::assemble_container(&mesh_instrumented.ir).map_err(windows_error)?;
    let task_code = match &source {
        ProgramSource::Pipeline { task_code, .. } => task_code.as_deref(),
        ProgramSource::GenericProgram(source) => {
            source.task.as_ref().map(|(_, code)| code.as_slice())
        }
    };
    let task_occupied =
        match &source {
            ProgramSource::Pipeline { root_signature, .. } => {
                let root = capture.root_signatures.get(root_signature).ok_or(
                    Error::MissingRootSignature {
                        root_signature: root_signature.raw(),
                    },
                )?;
                let blob = crate::windows::root_signature::resolve_root_signature_blob(root)
                    .map_err(windows_error)?;
                let (_, occupied) = d3d_trace::inspect_root_signature(&blob)?;
                occupied
            }
            ProgramSource::GenericProgram(source) => source
                .task
                .as_ref()
                .map_or_else(godray_shader::dxil::UavRanges::default, |(context, _)| {
                    context.occupied_uav_slots.clone()
                }),
        };
    let (task_instrumented, task_bytecode) = match task_code {
        Some(code) => {
            let task_ir = super::dxc::disassemble_ir(code).map_err(windows_error)?;
            let instrumented =
                godray_shader::dxil::msout::instrument_task(&task_ir, addressing, &task_occupied)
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
    let target = match source {
        ProgramSource::Pipeline {
            pipeline,
            root_signature,
            serialized_root,
            ..
        } => {
            let root = capture.root_signatures.get(&root_signature).ok_or(
                Error::MissingRootSignature {
                    root_signature: root_signature.raw(),
                },
            )?;
            let resolved = crate::windows::root_signature::resolve_root_signature_blob(root)
                .map_err(windows_error)?;
            let (root_parameter, _) = d3d_trace::inspect_root_signature(&resolved)?;
            let root_blob = serialized_root.unwrap_or(resolved);
            MeshShaderTarget::Pipeline {
                pipeline,
                root_signature,
                root_blob,
                root_parameter,
            }
        }
        ProgramSource::GenericProgram(source) => {
            let GenericProgramSource {
                state_object,
                program_name,
                mesh: (mesh_context, _),
                task,
            } = *source;
            let mesh_patches = d3d_trace::finalize_state_object_patches(
                &mesh_context,
                mesh_bytecode.clone(),
                mesh_instrumented.uav_slot,
            )?;
            let task_patches = match (task, &task_instrumented, &task_bytecode) {
                (Some((task_context, _)), Some(task_instrumented), Some(task_bytecode)) => {
                    Some(d3d_trace::finalize_state_object_patches(
                        &task_context,
                        task_bytecode.clone(),
                        task_instrumented.uav_slot,
                    )?)
                }
                (Some(_), _, _) => {
                    return Err(windows_error(
                        "Direct3D 12 generic program amplification shader was not instrumented"
                            .to_owned(),
                    ));
                }
                (None, _, _) => None,
            };
            MeshShaderTarget::GenericProgram {
                state_object,
                program_name,
                mesh: GenericProgramPass {
                    root_parameter: mesh_patches.root_parameter,
                    patches: mesh_patches.patches,
                    root_blob: mesh_patches.root_blob,
                    root_node_mask: mesh_patches.root_node_mask,
                },
                task: task_patches.map(|patches| GenericProgramPass {
                    root_parameter: patches.root_parameter,
                    patches: patches.patches,
                    root_blob: patches.root_blob,
                    root_node_mask: patches.root_node_mask,
                }),
            }
        }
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
        target,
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
