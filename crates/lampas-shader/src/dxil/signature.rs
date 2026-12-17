use crate::dxbc::signature::{
    ComponentKind, Signature, SignatureParameter, StreamOutputEntry, StreamOutputLayout,
};
use crate::dxil::module::Module;
use crate::dxil::rdat::{RuntimeData, SignatureElement, StageExtension};
use crate::error::{Error, Result};
use crate::interface::{ScalarKind, ScalarType};

pub const SEMANTIC_KIND_ARBITRARY: u8 = 0;
pub const SEMANTIC_KIND_VERTEX_ID: u8 = 1;
pub const SEMANTIC_KIND_INSTANCE_ID: u8 = 2;
pub const SEMANTIC_KIND_POSITION: u8 = 3;
pub const SEMANTIC_KIND_RENDER_TARGET_ARRAY_INDEX: u8 = 4;
pub const SEMANTIC_KIND_VIEWPORT_ARRAY_INDEX: u8 = 5;
pub const SEMANTIC_KIND_CLIP_DISTANCE: u8 = 6;
pub const SEMANTIC_KIND_CULL_DISTANCE: u8 = 7;
pub const SEMANTIC_KIND_OUTPUT_CONTROL_POINT_ID: u8 = 8;
pub const SEMANTIC_KIND_DOMAIN_LOCATION: u8 = 9;
pub const SEMANTIC_KIND_PRIMITIVE_ID: u8 = 10;
pub const SEMANTIC_KIND_GS_INSTANCE_ID: u8 = 11;
pub const SEMANTIC_KIND_SAMPLE_INDEX: u8 = 12;
pub const SEMANTIC_KIND_IS_FRONT_FACE: u8 = 13;
pub const SEMANTIC_KIND_COVERAGE: u8 = 14;
pub const SEMANTIC_KIND_TARGET: u8 = 16;
pub const SEMANTIC_KIND_DEPTH: u8 = 17;
pub const SEMANTIC_KIND_DEPTH_LESS_EQUAL: u8 = 18;
pub const SEMANTIC_KIND_DEPTH_GREATER_EQUAL: u8 = 19;

pub const COMPONENT_TYPE_UNKNOWN: u8 = 0;
pub const COMPONENT_TYPE_UINT32: u8 = 5;
pub const COMPONENT_TYPE_INT32: u8 = 4;
pub const COMPONENT_TYPE_FLOAT32: u8 = 9;
pub const COMPONENT_TYPE_UINT16: u8 = 3;
pub const COMPONENT_TYPE_INT16: u8 = 2;
pub const COMPONENT_TYPE_FLOAT16: u8 = 8;
pub const COMPONENT_TYPE_FLOAT64: u8 = 10;
pub const COMPONENT_TYPE_UINT64: u8 = 7;
pub const COMPONENT_TYPE_INT64: u8 = 6;

fn system_value(kind: u8) -> u32 {
    use crate::dxbc::signature::{
        SYSTEM_VALUE_CLIP_DISTANCE, SYSTEM_VALUE_CULL_DISTANCE, SYSTEM_VALUE_DEPTH,
        SYSTEM_VALUE_INSTANCE_ID, SYSTEM_VALUE_POSITION, SYSTEM_VALUE_PRIMITIVE_ID,
        SYSTEM_VALUE_RENDER_TARGET_ARRAY_INDEX, SYSTEM_VALUE_VERTEX_ID,
        SYSTEM_VALUE_VIEWPORT_ARRAY_INDEX,
    };
    match kind {
        SEMANTIC_KIND_POSITION => SYSTEM_VALUE_POSITION,
        SEMANTIC_KIND_CLIP_DISTANCE => SYSTEM_VALUE_CLIP_DISTANCE,
        SEMANTIC_KIND_CULL_DISTANCE => SYSTEM_VALUE_CULL_DISTANCE,
        SEMANTIC_KIND_RENDER_TARGET_ARRAY_INDEX => SYSTEM_VALUE_RENDER_TARGET_ARRAY_INDEX,
        SEMANTIC_KIND_VIEWPORT_ARRAY_INDEX => SYSTEM_VALUE_VIEWPORT_ARRAY_INDEX,
        SEMANTIC_KIND_VERTEX_ID => SYSTEM_VALUE_VERTEX_ID,
        SEMANTIC_KIND_PRIMITIVE_ID => SYSTEM_VALUE_PRIMITIVE_ID,
        SEMANTIC_KIND_INSTANCE_ID => SYSTEM_VALUE_INSTANCE_ID,
        SEMANTIC_KIND_DEPTH
        | SEMANTIC_KIND_DEPTH_GREATER_EQUAL
        | SEMANTIC_KIND_DEPTH_LESS_EQUAL => SYSTEM_VALUE_DEPTH,
        _ => 0,
    }
}

pub fn component_scalar(kind: u8) -> Result<ScalarType> {
    let (scalar_kind, width) = match kind {
        COMPONENT_TYPE_UINT32 => (ScalarKind::UnsignedInt, 32),
        COMPONENT_TYPE_INT32 => (ScalarKind::SignedInt, 32),
        COMPONENT_TYPE_FLOAT32 => (ScalarKind::Float, 32),
        COMPONENT_TYPE_UINT16 => (ScalarKind::UnsignedInt, 16),
        COMPONENT_TYPE_INT16 => (ScalarKind::SignedInt, 16),
        COMPONENT_TYPE_FLOAT16 => (ScalarKind::Float, 16),
        COMPONENT_TYPE_FLOAT64 => (ScalarKind::Float, 64),
        COMPONENT_TYPE_UINT64 => (ScalarKind::UnsignedInt, 64),
        COMPONENT_TYPE_INT64 => (ScalarKind::SignedInt, 64),
        other => {
            return Err(Error::DxilUnsupported(format!(
                "signature component type {other}"
            )));
        }
    };
    Ok(ScalarType {
        kind: scalar_kind,
        width,
    })
}

fn component_kind(kind: u8) -> Result<ComponentKind> {
    let scalar = component_scalar(kind)?;
    if scalar.width != 32 {
        return Err(Error::DxilUnsupported(format!(
            "signature component width {} is not stream output compatible",
            scalar.width
        )));
    }
    Ok(match scalar.kind {
        ScalarKind::UnsignedInt => ComponentKind::UnsignedInt,
        ScalarKind::SignedInt => ComponentKind::SignedInt,
        _ => ComponentKind::Float,
    })
}

pub fn signature_of(elements: &[SignatureElement]) -> Result<Signature> {
    let mut parameter = Vec::new();
    for element in elements {
        if element.semantic_indices.is_empty() {
            return Err(Error::DxilMalformed(
                "signature element declares no semantic indices",
            ));
        }
        let mut mask = 0u8;
        for column in element.start_column..element.start_column + element.columns {
            if column > 3 {
                return Err(Error::DxilMalformed(
                    "signature element column exceeds four components",
                ));
            }
            mask |= 1 << column;
        }
        for (row, index) in element.semantic_indices.iter().enumerate() {
            let register = u32::from(element.start_row) + row as u32;
            parameter.push(SignatureParameter {
                semantic: element.semantic_name.clone(),
                index: *index,
                system_value: system_value(element.semantic_kind),
                component: component_kind(element.component_type)?,
                register,
                mask,
                written_mask: mask,
                stream: u32::from(element.output_stream),
            });
        }
    }
    if parameter.is_empty() {
        return Err(Error::DxilMalformed("shader output signature is empty"));
    }
    Ok(Signature { parameter })
}

fn pick_output<'a>(
    data: &'a RuntimeData,
    select: impl Fn(&'a StageExtension) -> Option<&'a [SignatureElement]>,
) -> Option<&'a [SignatureElement]> {
    data.functions
        .iter()
        .filter_map(|function| function.extension.as_ref().and_then(&select))
        .find(|elements| !elements.is_empty())
}

fn geometry_stage_output(data: &RuntimeData) -> Option<&[SignatureElement]> {
    pick_output(data, |extension| match extension {
        StageExtension::Geometry(info) => Some(&info.output),
        _ => None,
    })
}

fn domain_stage_output(data: &RuntimeData) -> Option<&[SignatureElement]> {
    pick_output(data, |extension| match extension {
        StageExtension::Domain(info) => Some(&info.output),
        _ => None,
    })
}

fn vertex_stage_output(data: &RuntimeData) -> Option<&[SignatureElement]> {
    pick_output(data, |extension| match extension {
        StageExtension::Vertex(info) => Some(&info.output),
        _ => None,
    })
}

pub fn output_signature(data: &RuntimeData) -> Result<Signature> {
    let elements = geometry_stage_output(data)
        .or_else(|| domain_stage_output(data))
        .or_else(|| vertex_stage_output(data))
        .ok_or(Error::DxilMalformed(
            "container declares no post-transform output stage",
        ))?;
    signature_of(elements)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PostTransformStage {
    Geometry,
    Domain,
    Vertex,
}

pub fn output_stage(data: &RuntimeData) -> Result<(PostTransformStage, Signature)> {
    if let Some(elements) = geometry_stage_output(data) {
        return Ok((PostTransformStage::Geometry, signature_of(elements)?));
    }
    if let Some(elements) = domain_stage_output(data) {
        return Ok((PostTransformStage::Domain, signature_of(elements)?));
    }
    if let Some(elements) = vertex_stage_output(data) {
        return Ok((PostTransformStage::Vertex, signature_of(elements)?));
    }
    Err(Error::DxilMalformed(
        "container declares no post-transform output stage",
    ))
}

pub fn control_cage_signature(data: &RuntimeData) -> Result<(Signature, u32)> {
    for function in &data.functions {
        if let Some(StageExtension::Hull(info)) = &function.extension
            && !info.output.is_empty()
        {
            return Ok((
                signature_of(&info.output)?,
                u32::from(info.output_control_point_count.max(1)),
            ));
        }
    }
    Err(Error::DxilMalformed(
        "container declares no tessellation control output",
    ))
}

pub fn tessellation_topology(data: &RuntimeData) -> Option<(u8, u8)> {
    data.functions
        .iter()
        .find_map(|function| match &function.extension {
            Some(StageExtension::Hull(info)) => {
                Some((info.tessellator_domain, info.tessellator_output_primitive))
            }
            _ => None,
        })
}

pub fn geometry_topology(data: &RuntimeData) -> Option<(u8, u8)> {
    data.functions
        .iter()
        .find_map(|function| match &function.extension {
            Some(StageExtension::Geometry(info)) => {
                Some((info.output_topology, info.max_vertex_count))
            }
            _ => None,
        })
}

pub fn geometry_single_stream(data: &RuntimeData) -> bool {
    data.functions
        .iter()
        .filter_map(|function| match &function.extension {
            Some(StageExtension::Geometry(info)) => Some(info),
            _ => None,
        })
        .all(|info| info.output.iter().all(|element| element.output_stream == 0))
}

pub fn signature_layout(signature: &Signature) -> Result<StreamOutputLayout> {
    crate::dxbc::signature::stream_output_layout(signature)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MeshTopology {
    Line,
    Triangle,
    Unknown(u8),
}

#[derive(Clone, PartialEq, Debug)]
pub struct MeshOutputSignature {
    pub vertices: Signature,
    pub primitives: Option<Signature>,
    pub max_vertices: u32,
    pub max_primitives: u32,
    pub topology: MeshTopology,
}

pub fn mesh_output_signature(data: &RuntimeData) -> Result<MeshOutputSignature> {
    for function in &data.functions {
        if let Some(StageExtension::Mesh(info)) = &function.extension {
            if info.output.is_empty() {
                return Err(Error::DxilMalformed(
                    "mesh shader declares no vertex output signature",
                ));
            }
            let primitives = if info.primitive_output.is_empty() {
                None
            } else {
                Some(signature_of(&info.primitive_output)?)
            };
            let topology = match info.mesh_output_topology {
                1 => MeshTopology::Line,
                2 => MeshTopology::Triangle,
                other => MeshTopology::Unknown(other),
            };
            return Ok(MeshOutputSignature {
                vertices: signature_of(&info.output)?,
                primitives,
                max_vertices: u32::from(info.max_output_vertices),
                max_primitives: u32::from(info.max_output_primitives),
                topology,
            });
        }
    }
    Err(Error::DxilMalformed(
        "container declares no mesh shader output",
    ))
}

const TAG_SHADER_KIND: i64 = 8;
const TAG_MS_STATE: i64 = 9;
const SHADER_KIND_MESH: i64 = 13;

#[derive(Clone, PartialEq, Debug)]
pub struct MeshState {
    pub num_threads: [u32; 3],
    pub max_vertices: u32,
    pub max_primitives: u32,
    pub topology: MeshTopology,
    pub payload_bytes: u32,
}

fn mesh_state_of(module: &Module, entry_node: u64) -> Option<MeshState> {
    let fields = module.md_node(entry_node)?;
    let properties = fields.get(4).copied()?;
    let operands = module.md_node(properties)?;
    let mut index = 0;
    while index + 1 < operands.len() {
        let tag = module.md_int(operands[index])?;
        if tag != TAG_MS_STATE {
            index += 2;
            continue;
        }
        let state = module.md_node(operands[index + 1])?;
        let threads = module.md_node(state.first().copied()?)?;
        let num_threads = [
            module.md_int(threads.first().copied()?)? as u32,
            module.md_int(threads.get(1).copied()?)? as u32,
            module.md_int(threads.get(2).copied()?)? as u32,
        ];
        let topology = match module.md_int(state.get(3).copied()?)? {
            1 => MeshTopology::Line,
            2 => MeshTopology::Triangle,
            other => MeshTopology::Unknown(other as u8),
        };
        return Some(MeshState {
            num_threads,
            max_vertices: module.md_int(state.get(1).copied()?)? as u32,
            max_primitives: module.md_int(state.get(2).copied()?)? as u32,
            topology,
            payload_bytes: module.md_int(state.get(4).copied()?).unwrap_or(0) as u32,
        });
    }
    None
}

fn mesh_entry_nodes(module: &Module) -> Vec<u64> {
    let mut entries = Vec::new();
    for tuple in module.named("dx.entryPoints") {
        let index = u64::from(tuple);
        let Some(nodes) = module.md_node(index) else {
            continue;
        };
        if nodes.len() >= 5 {
            entries.push(index);
        }
        entries.extend(nodes.iter().copied().filter(|node| {
            module
                .md_node(*node)
                .is_some_and(|fields| fields.len() >= 5)
        }));
    }
    entries
}

fn is_mesh_entry(module: &Module, entry_node: u64) -> bool {
    let Some(fields) = module.md_node(entry_node) else {
        return false;
    };
    let Some(properties) = fields.get(4).copied() else {
        return false;
    };
    let Some(operands) = module.md_node(properties) else {
        return false;
    };
    let mut index = 0;
    while index + 1 < operands.len() {
        match module.md_int(operands[index]) {
            Some(TAG_SHADER_KIND) => {
                return module.md_int(operands[index + 1]) == Some(SHADER_KIND_MESH);
            }
            Some(TAG_MS_STATE) => return true,
            _ => {}
        }
        index += 2;
    }
    false
}

pub fn mesh_state(code: &[u8]) -> Result<Option<MeshState>> {
    if let Some(chunk) = crate::dxbc::signature::signature_chunk(code, b"PSV0")
        && let Some(info) = crate::dxil::psv::mesh_runtime_info(chunk)?
    {
        let topology = match info.topology {
            crate::dxil::psv::MeshPrimitiveTopology::Line => MeshTopology::Line,
            crate::dxil::psv::MeshPrimitiveTopology::Triangle => MeshTopology::Triangle,
            crate::dxil::psv::MeshPrimitiveTopology::Unknown(other) => MeshTopology::Unknown(other),
        };
        return Ok(Some(MeshState {
            num_threads: info.num_threads,
            max_vertices: info.max_vertices,
            max_primitives: info.max_primitives,
            topology,
            payload_bytes: info.payload_bytes,
        }));
    }
    let Some((module, _)) = crate::dxil::reflect::dxil_metadata(code)? else {
        return Ok(None);
    };
    for entry in mesh_entry_nodes(&module) {
        if is_mesh_entry(&module, entry)
            && let Some(state) = mesh_state_of(&module, entry)
        {
            return Ok(Some(state));
        }
    }
    Ok(None)
}

pub fn container_mesh_output(code: &[u8]) -> Result<Option<MeshOutputSignature>> {
    if let Some(data) = crate::dxil::reflect::parse_runtime_data(code)?
        && let Ok(output) = mesh_output_signature(&data)
    {
        return Ok(Some(output));
    }
    let Some(vertices_chunk) = crate::dxbc::signature::signature_chunk(code, b"OSG1") else {
        return Ok(None);
    };
    let vertices = crate::dxbc::signature::parse_signature(vertices_chunk)?;
    let primitives = match crate::dxbc::signature::signature_chunk(code, b"PSG1") {
        Some(chunk) => Some(crate::dxbc::signature::parse_signature(chunk)?),
        None => None,
    };
    let Some(state) = mesh_state(code)? else {
        return Ok(None);
    };
    Ok(Some(MeshOutputSignature {
        vertices,
        primitives,
        max_vertices: state.max_vertices,
        max_primitives: state.max_primitives,
        topology: state.topology,
    }))
}

#[derive(Clone, PartialEq, Debug)]
pub struct DeclEntry {
    pub stream: u32,
    pub semantic: String,
    pub index: u32,
    pub start_component: u8,
    pub component_count: u8,
    pub output_slot: u8,
}

impl DeclEntry {
    pub fn is_gap(&self) -> bool {
        self.semantic.is_empty()
    }
}

fn validate_entry(entry: &DeclEntry, signature: &Signature) -> Result<()> {
    if entry.is_gap() {
        return Ok(());
    }
    if u32::from(entry.start_component) + u32::from(entry.component_count) > 4 {
        return Err(Error::DxbcMalformed(
            "stream output declaration component range exceeds four",
        ));
    }
    let found = signature.parameter.iter().any(|parameter| {
        parameter.semantic.to_uppercase() == entry.semantic.to_uppercase()
            && parameter.index == entry.index
            && parameter.stream == entry.stream
    });
    if !found {
        return Err(Error::DxbcMalformed(
            "stream output declaration semantic is missing in the shader output signature",
        ));
    }
    Ok(())
}

pub fn declared_layout(
    entries: &[DeclEntry],
    slot: u8,
    stride: u32,
    signature: &Signature,
) -> Result<StreamOutputLayout> {
    let slot_entries: Vec<&DeclEntry> = entries
        .iter()
        .filter(|entry| entry.output_slot == slot && entry.stream == 0)
        .collect();
    if slot_entries.is_empty() {
        return Err(Error::DxbcMalformed(
            "stream output declaration writes no components",
        ));
    }
    let mut entry = Vec::new();
    let mut cursor = 0u32;
    for decl in slot_entries {
        validate_entry(decl, signature)?;
        let width = u32::from(decl.component_count) * 4;
        if width == 0 {
            continue;
        }
        cursor = cursor.checked_add(width).ok_or(Error::LayoutOverflow)?;
        if cursor / 4 > 128 {
            return Err(Error::DxbcUnsupported(
                "stream output vertex exceeds the 128 scalar limit".to_owned(),
            ));
        }
        let register = signature
            .parameter
            .iter()
            .find(|parameter| {
                parameter.semantic.to_uppercase() == decl.semantic.to_uppercase()
                    && parameter.index == decl.index
                    && parameter.stream == decl.stream
            })
            .map_or(0, |parameter| parameter.register);
        entry.push(StreamOutputEntry {
            semantic: decl.semantic.clone(),
            index: decl.index,
            start_component: decl.start_component,
            component_count: decl.component_count,
            register,
        });
    }
    let stride = if stride == 0 { cursor } else { stride };
    if stride < cursor {
        return Err(Error::DxbcMalformed(
            "stream output stride is smaller than the declared entries",
        ));
    }
    if entry.is_empty() {
        return Err(Error::DxbcMalformed(
            "stream output declaration writes no components",
        ));
    }
    Ok(StreamOutputLayout { stride, entry })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dxil::rdat::{
        DomainStageInfo, Function, GeometryStageInfo, RuntimeData, VertexStageInfo,
    };

    fn element(
        semantic: &str,
        indices: &[u32],
        kind: u8,
        component: u8,
        start_row: u8,
        columns: u8,
        start_column: u8,
        stream: u8,
    ) -> SignatureElement {
        SignatureElement {
            semantic_name: semantic.to_owned(),
            semantic_indices: indices.to_vec(),
            semantic_kind: kind,
            component_type: component,
            interpolation_mode: 0,
            start_row,
            columns,
            start_column,
            output_stream: stream,
            usage_mask: 0,
            dynamic_index_mask: 0,
        }
    }

    #[test]
    fn signature_expands_rows_per_semantic_index() {
        let elements = vec![
            element(
                "SV_Position",
                &[0],
                SEMANTIC_KIND_POSITION,
                COMPONENT_TYPE_FLOAT32,
                0,
                4,
                0,
                0,
            ),
            element(
                "TEXCOORD",
                &[2, 3],
                SEMANTIC_KIND_ARBITRARY,
                COMPONENT_TYPE_FLOAT32,
                1,
                2,
                0,
                0,
            ),
        ];
        let signature = signature_of(&elements).expect("signature");
        assert_eq!(signature.parameter.len(), 3);
        assert_eq!(signature.parameter[1].index, 2);
        assert_eq!(signature.parameter[1].register, 1);
        assert_eq!(signature.parameter[2].index, 3);
        assert_eq!(signature.parameter[2].register, 2);
        assert_eq!(
            signature.parameter[0].system_value,
            crate::dxbc::signature::SYSTEM_VALUE_POSITION
        );
    }

    #[test]
    fn signature_rejects_narrow_stream_components() {
        let elements = vec![element(
            "DATA",
            &[0],
            SEMANTIC_KIND_ARBITRARY,
            COMPONENT_TYPE_FLOAT16,
            0,
            1,
            0,
            0,
        )];
        assert!(signature_of(&elements).is_err());
    }

    fn function(extension: Option<StageExtension>) -> Function {
        Function {
            name: "main".to_owned(),
            unmangled_name: String::new(),
            resources: Vec::new(),
            dependencies: Vec::new(),
            shader_kind: 0,
            payload_size: 0,
            attribute_size: 0,
            feature_info1: 0,
            feature_info2: 0,
            shader_stage_flag: 0,
            min_shader_target: 0,
            min_wave_lane_count: None,
            max_wave_lane_count: None,
            shader_flags: None,
            extension,
            extended_properties: Vec::new(),
        }
    }

    fn data(functions: Vec<Function>) -> RuntimeData {
        RuntimeData {
            resources: Vec::new(),
            functions,
            subobjects: Vec::new(),
            linear_algebra: crate::dxil::rdat::LinearAlgebraTables::default(),
        }
    }

    #[test]
    fn output_stage_prefers_geometry_then_domain_then_vertex() {
        let vertex = function(Some(StageExtension::Vertex(VertexStageInfo {
            input: Vec::new(),
            output: vec![element(
                "SV_Position",
                &[0],
                SEMANTIC_KIND_POSITION,
                COMPONENT_TYPE_FLOAT32,
                0,
                4,
                0,
                0,
            )],
            view_id_output_mask: Vec::new(),
        })));
        let domain = function(Some(StageExtension::Domain(DomainStageInfo {
            input: Vec::new(),
            output: vec![element(
                "SV_Position",
                &[0],
                SEMANTIC_KIND_POSITION,
                COMPONENT_TYPE_FLOAT32,
                0,
                4,
                0,
                0,
            )],
            patch_constant_input: Vec::new(),
            input_control_point_count: 3,
            tessellator_domain: 1,
        })));
        let geometry = function(Some(StageExtension::Geometry(GeometryStageInfo {
            input: Vec::new(),
            output: vec![element(
                "COLOR",
                &[0],
                SEMANTIC_KIND_ARBITRARY,
                COMPONENT_TYPE_FLOAT32,
                0,
                4,
                0,
                0,
            )],
            input_primitive: 1,
            output_topology: 2,
            max_vertex_count: 3,
            output_stream_mask: 1,
        })));
        let runtime = data(vec![vertex, domain, geometry]);
        let (stage, signature) = output_stage(&runtime).expect("output stage");
        assert_eq!(stage, PostTransformStage::Geometry);
        assert_eq!(signature.parameter[0].semantic, "COLOR");
    }

    #[test]
    fn declared_layout_packs_in_declaration_order_with_gap() {
        let signature = signature_of(&[element(
            "TEXCOORD",
            &[0],
            SEMANTIC_KIND_ARBITRARY,
            COMPONENT_TYPE_FLOAT32,
            0,
            2,
            0,
            0,
        )])
        .expect("signature");
        let entries = vec![
            DeclEntry {
                stream: 0,
                semantic: "TEXCOORD".to_owned(),
                index: 0,
                start_component: 0,
                component_count: 2,
                output_slot: 0,
            },
            DeclEntry {
                stream: 0,
                semantic: String::new(),
                index: 0,
                start_component: 0,
                component_count: 1,
                output_slot: 0,
            },
        ];
        let layout = declared_layout(&entries, 0, 0, &signature).expect("layout");
        assert_eq!(layout.stride, 12);
        assert_eq!(layout.entry.len(), 2);
        assert!(layout.entry[1].is_gap());
    }

    #[test]
    fn declared_layout_rejects_semantics_missing_in_signature() {
        let signature = signature_of(&[element(
            "COLOR",
            &[0],
            SEMANTIC_KIND_ARBITRARY,
            COMPONENT_TYPE_FLOAT32,
            0,
            4,
            0,
            0,
        )])
        .expect("signature");
        let entries = vec![DeclEntry {
            stream: 0,
            semantic: "TEXCOORD".to_owned(),
            index: 0,
            start_component: 0,
            component_count: 4,
            output_slot: 0,
        }];
        assert!(declared_layout(&entries, 0, 0, &signature).is_err());
    }

    #[test]
    fn declared_layout_honors_explicit_stride() {
        let signature = signature_of(&[element(
            "TEXCOORD",
            &[0],
            SEMANTIC_KIND_ARBITRARY,
            COMPONENT_TYPE_FLOAT32,
            0,
            2,
            0,
            0,
        )])
        .expect("signature");
        let entries = vec![DeclEntry {
            stream: 0,
            semantic: "TEXCOORD".to_owned(),
            index: 0,
            start_component: 0,
            component_count: 2,
            output_slot: 0,
        }];
        let layout = declared_layout(&entries, 0, 16, &signature).expect("layout");
        assert_eq!(layout.stride, 16);
        assert!(declared_layout(&entries, 0, 4, &signature).is_err());
    }
}
