use crate::dxil::module::{IrType, MdOperand, Module};
use crate::error::Result;
use crate::interface::{ScalarKind, ScalarType};
use crate::layout::{LayoutMember, LayoutOrigin, LayoutType};

const MAX_RECURSION: u32 = 32;

pub const FIELD_S_NORM: i64 = 0;
pub const FIELD_U_NORM: i64 = 1;
pub const FIELD_MATRIX: i64 = 2;
pub const FIELD_CBUFFER_OFFSET: i64 = 3;
pub const FIELD_SEMANTIC_STRING: i64 = 4;
pub const FIELD_INTERPOLATION_MODE: i64 = 5;
pub const FIELD_FIELD_NAME: i64 = 6;
pub const FIELD_COMP_TYPE: i64 = 7;
pub const FIELD_PRECISE: i64 = 8;
pub const FIELD_CB_USED: i64 = 9;
pub const FIELD_RES_PROP: i64 = 10;
pub const FIELD_BIT_FIELDS: i64 = 11;
pub const FIELD_BIT_FIELD_WIDTH: i64 = 12;
pub const FIELD_VECTOR_SIZE: i64 = 13;

pub const COMP_TYPE_INVALID: i64 = 0;
pub const COMP_TYPE_I1: i64 = 1;
pub const COMP_TYPE_I16: i64 = 2;
pub const COMP_TYPE_U16: i64 = 3;
pub const COMP_TYPE_I32: i64 = 4;
pub const COMP_TYPE_U32: i64 = 5;
pub const COMP_TYPE_I64: i64 = 6;
pub const COMP_TYPE_U64: i64 = 7;
pub const COMP_TYPE_F16: i64 = 8;
pub const COMP_TYPE_F32: i64 = 9;
pub const COMP_TYPE_F64: i64 = 10;
pub const COMP_TYPE_I8: i64 = 19;
pub const COMP_TYPE_U8: i64 = 20;
pub const COMP_TYPE_F8_E4M3: i64 = 21;
pub const COMP_TYPE_F8_E5M2: i64 = 22;
pub const COMP_TYPE_BFLOAT16: i64 = 23;

pub const NODE_LAUNCH_TYPE: i64 = 13;
pub const NODE_IS_PROGRAM_ENTRY: i64 = 14;
pub const NODE_ID: i64 = 15;
pub const NODE_LOCAL_ROOT_ARGUMENTS_TABLE_INDEX: i64 = 16;
pub const NODE_SHARE_INPUT_OF: i64 = 17;
pub const NODE_DISPATCH_GRID: i64 = 18;
pub const NODE_MAX_RECURSION_DEPTH: i64 = 19;
pub const NODE_INPUTS: i64 = 20;
pub const NODE_OUTPUTS: i64 = 21;
pub const NODE_MAX_DISPATCH_GRID: i64 = 22;

pub const NODE_IO_ID: i64 = 0;
pub const NODE_IO_FLAGS: i64 = 1;
pub const NODE_IO_RECORD_TYPE: i64 = 2;
pub const NODE_IO_MAX_RECORDS: i64 = 3;
pub const NODE_IO_MAX_RECORDS_SHARED_WITH: i64 = 4;
pub const NODE_IO_OUTPUT_ARRAY_SIZE: i64 = 5;
pub const NODE_IO_ALLOW_SPARSE_NODES: i64 = 6;

pub const ENTRY_NUM_THREADS: i64 = 4;
pub const ENTRY_SHADER_KIND: i64 = 8;
pub const ENTRY_GROUP_SHARED_LIMIT: i64 = 24;

pub const NODE_RECORD_SIZE: i64 = 0;
pub const NODE_RECORD_SV_DISPATCH_GRID: i64 = 1;
pub const NODE_RECORD_ALIGNMENT: i64 = 2;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FieldAnnotation {
    pub name: Option<String>,
    pub matrix: Option<(u32, u32, bool)>,
    pub cbuffer_offset: Option<u32>,
    pub semantic: Option<String>,
    pub comp_type: Option<i64>,
    pub precise: bool,
    pub cb_used: bool,
    pub vector_size: Option<u32>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StructAnnotation {
    pub ty: u32,
    pub cbuffer_size: u32,
    pub fields: Vec<FieldAnnotation>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CBufferResource {
    pub name: String,
    pub space: u32,
    pub register: u32,
    pub count: u32,
    pub size: u32,
    pub ty: Option<u32>,
    pub tbuffer: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TextureResource {
    pub class: u32,
    pub name: String,
    pub space: u32,
    pub register: u32,
    pub count: u32,
    pub kind: u32,
    pub sample_count: u32,
    pub globally_coherent: bool,
    pub has_counter: bool,
    pub rov: bool,
    pub ty: Option<u32>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NodeIo {
    pub id: Vec<u32>,
    pub flags: u32,
    pub record_size: u32,
    pub record_alignment: u32,
    pub sv_dispatch_grid: bool,
    pub max_records: u32,
    pub output_array_size: u32,
    pub allow_sparse_nodes: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NodeReflection {
    pub entry: String,
    pub launch_type: u32,
    pub program_entry: bool,
    pub id: String,
    pub dispatch_grid: [u32; 3],
    pub max_dispatch_grid: Option<[u32; 3]>,
    pub max_recursion_depth: u32,
    pub local_root_arguments_table_index: i64,
    pub inputs: Vec<NodeIo>,
    pub outputs: Vec<NodeIo>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SamplerResource {
    pub name: String,
    pub space: u32,
    pub register: u32,
    pub count: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EntryProperties {
    pub name: String,
    pub shader_kind: Option<u32>,
    pub num_threads: Option<[u32; 3]>,
    pub group_shared_limit: Option<u32>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DxilMetadata {
    pub validator: (i64, i64),
    pub shader_model: String,
    pub shader_model_version: (u32, u32),
    pub entry_points: Vec<String>,
    pub cbuffers: Vec<CBufferResource>,
    pub textures: Vec<TextureResource>,
    pub samplers: Vec<SamplerResource>,
    pub structs: Vec<StructAnnotation>,
    pub nodes: Vec<NodeReflection>,
    pub linalg_matrices: Vec<crate::dxil::linalg::MatrixType>,
    pub entry_properties: Vec<EntryProperties>,
    pub features: Vec<String>,
}

fn tags(module: &Module, index: u64) -> Vec<(i64, u64)> {
    let mut out = Vec::new();
    let Some(fields) = module.md_node(index) else {
        return out;
    };
    let mut cursor = 0;
    while cursor + 1 < fields.len() {
        if let Some(tag) = module.md_int(fields[cursor]) {
            out.push((tag, fields[cursor + 1]));
        }
        cursor += 2;
    }
    out
}

fn parse_field_annotation(module: &Module, index: u64) -> FieldAnnotation {
    let mut annotation = FieldAnnotation::default();
    for (tag, value) in tags(module, index) {
        match tag {
            FIELD_FIELD_NAME => annotation.name = module.md_string(value),
            FIELD_MATRIX => {
                if let Some(matrix) = module.md_node(value)
                    && matrix.len() >= 3
                    && let (Some(rows), Some(columns), Some(orientation)) = (
                        module.md_int(matrix[0]),
                        module.md_int(matrix[1]),
                        module.md_int(matrix[2]),
                    )
                {
                    annotation.matrix = Some((rows as u32, columns as u32, orientation == 1));
                }
            }
            FIELD_CBUFFER_OFFSET => {
                annotation.cbuffer_offset = module.md_int(value).map(|v| v as u32);
            }
            FIELD_SEMANTIC_STRING => annotation.semantic = module.md_string(value),
            FIELD_COMP_TYPE => annotation.comp_type = module.md_int(value),
            FIELD_PRECISE => annotation.precise = module.md_int(value).unwrap_or(0) != 0,
            FIELD_CB_USED => annotation.cb_used = module.md_int(value).unwrap_or(0) != 0,
            FIELD_VECTOR_SIZE => {
                annotation.vector_size = module.md_int(value).map(|v| v as u32);
            }
            _ => {}
        }
    }
    annotation
}

pub fn type_annotations(module: &Module) -> Vec<StructAnnotation> {
    let mut out = Vec::new();
    for tuple in module.named("dx.typeAnnotations") {
        let Some(fields) = module.md_node(u64::from(tuple)) else {
            continue;
        };
        let Some(tag) = fields.first().and_then(|v| module.md_int(*v)) else {
            continue;
        };
        if tag != 0 {
            continue;
        }
        let mut cursor = 1;
        while cursor + 1 < fields.len() {
            let ty = match module.md_operand(fields[cursor]) {
                MdOperand::Value { ty, .. } => Some(ty),
                _ => None,
            };
            let node = fields[cursor + 1];
            cursor += 2;
            let Some(ty) = ty else {
                continue;
            };
            let Some(structure) = module.md_node(node) else {
                continue;
            };
            let mut annotation = StructAnnotation {
                ty,
                ..StructAnnotation::default()
            };
            if let Some(size) = structure.first().and_then(|v| module.md_int(*v)) {
                annotation.cbuffer_size = size as u32;
            }
            let field_count = if let Some(IrType::Struct { elements, .. }) = module.ty(ty) {
                elements.len()
            } else {
                0
            };
            for field in 0..field_count.min(structure.len().saturating_sub(1)) {
                annotation
                    .fields
                    .push(parse_field_annotation(module, structure[field + 1]));
            }
            out.push(annotation);
        }
    }
    out
}

fn cbuffer_resources(module: &Module) -> Vec<CBufferResource> {
    let mut out = Vec::new();
    for tuple in module.named("dx.resources") {
        let Some(top) = module.md_node(u64::from(tuple)) else {
            continue;
        };
        if top.len() < 3 {
            continue;
        }
        let Some(cbuffers) = module.md_node(top[2]) else {
            continue;
        };
        for entry in cbuffers {
            let Some(record) = module.md_node(entry) else {
                continue;
            };
            if record.len() < 7 {
                continue;
            }
            let ty = match module.md_operand(record[1]) {
                MdOperand::Value { ty, .. } => module.peel_pointer(ty, 2),
                _ => None,
            };
            let mut tbuffer = false;
            if record.len() > 7 {
                for (tag, value) in tags(module, record[7]) {
                    if tag == 0 && module.md_int(value).unwrap_or(0) != 0 {
                        tbuffer = true;
                    }
                }
            }
            let count = match module.md_int(record[5]) {
                Some(-1) => u32::MAX,
                Some(count) => count.max(0) as u32,
                None => 0,
            };
            out.push(CBufferResource {
                name: module.md_string(record[2]).unwrap_or_default(),
                space: module.md_int(record[3]).unwrap_or(0) as u32,
                register: module.md_int(record[4]).unwrap_or(0) as u32,
                count,
                size: module.md_int(record[6]).unwrap_or(0) as u32,
                ty,
                tbuffer,
            });
        }
    }
    out
}

fn texture_resources(module: &Module) -> Vec<TextureResource> {
    let mut out = Vec::new();
    for tuple in module.named("dx.resources") {
        let Some(top) = module.md_node(u64::from(tuple)) else {
            continue;
        };
        for class in 0..2u32 {
            let Some(list_index) = top.get(class as usize) else {
                continue;
            };
            let Some(list) = module.md_node(*list_index) else {
                continue;
            };
            for entry in list {
                let Some(record) = module.md_node(entry) else {
                    continue;
                };
                if record.len() < 7 {
                    continue;
                }
                let ty = match module.md_operand(record[1]) {
                    MdOperand::Value { ty, .. } => module.peel_pointer(ty, 2),
                    _ => None,
                };
                let resource = TextureResource {
                    class,
                    name: module.md_string(record[2]).unwrap_or_default(),
                    space: module.md_int(record[3]).unwrap_or(0) as u32,
                    register: module.md_int(record[4]).unwrap_or(0) as u32,
                    count: module.md_int(record[5]).unwrap_or(0) as u32,
                    kind: module.md_int(record[6]).unwrap_or(0) as u32,
                    sample_count: if class == 0 {
                        module
                            .md_int(record.get(7).copied().unwrap_or(0))
                            .unwrap_or(0) as u32
                    } else {
                        0
                    },
                    globally_coherent: class == 1
                        && module
                            .md_int(record.get(7).copied().unwrap_or(0))
                            .unwrap_or(0)
                            != 0,
                    has_counter: class == 1
                        && module
                            .md_int(record.get(8).copied().unwrap_or(0))
                            .unwrap_or(0)
                            != 0,
                    rov: class == 1
                        && module
                            .md_int(record.get(9).copied().unwrap_or(0))
                            .unwrap_or(0)
                            != 0,
                    ty,
                };
                out.push(resource);
            }
        }
    }
    out
}

fn validator_version(module: &Module) -> (i64, i64) {
    for tuple in module.named("dx.valver") {
        if let Some(node) = module.md_node(u64::from(tuple))
            && node.len() >= 2
            && let (Some(major), Some(minor)) = (module.md_int(node[0]), module.md_int(node[1]))
        {
            return (major, minor);
        }
    }
    (1, 0)
}

fn shader_model(module: &Module) -> String {
    for tuple in module.named("dx.shaderModel") {
        if let Some(node) = module.md_node(u64::from(tuple))
            && !node.is_empty()
            && let Some(kind) = module.md_string(node[0])
        {
            return kind;
        }
    }
    String::new()
}

fn shader_model_version(module: &Module) -> (u32, u32) {
    for tuple in module.named("dx.shaderModel") {
        if let Some(node) = module.md_node(u64::from(tuple))
            && node.len() >= 3
            && let (Some(major), Some(minor)) = (module.md_int(node[1]), module.md_int(node[2]))
        {
            return (major as u32, minor as u32);
        }
    }
    (6, 0)
}

fn entry_properties(module: &Module) -> Vec<EntryProperties> {
    let mut out = Vec::new();
    for tuple in module.named("dx.entryPoints") {
        let Some(entry) = module.md_node(u64::from(tuple)) else {
            continue;
        };
        if entry.len() < 5 {
            continue;
        }
        let Some(raw_name) = module.md_string(entry[1]) else {
            continue;
        };
        if raw_name.is_empty() {
            continue;
        }
        let name = crate::dxil::text::entry_export_name(&raw_name);
        let mut properties = EntryProperties {
            name,
            ..EntryProperties::default()
        };
        for (tag, value) in tags(module, entry[4]) {
            match tag {
                ENTRY_SHADER_KIND => {
                    properties.shader_kind = module.md_int(value).map(|kind| kind as u32);
                }
                ENTRY_NUM_THREADS => {
                    if let Some(node) = module.md_node(value)
                        && node.len() >= 3
                        && let (Some(x), Some(y), Some(z)) = (
                            module.md_int(node[0]),
                            module.md_int(node[1]),
                            module.md_int(node[2]),
                        )
                    {
                        properties.num_threads = Some([x as u32, y as u32, z as u32]);
                    }
                }
                ENTRY_GROUP_SHARED_LIMIT => {
                    properties.group_shared_limit = module.md_int(value).map(|limit| limit as u32);
                }
                _ => {}
            }
        }
        out.push(properties);
    }
    out
}

const DX_OP_CANDIDATE_CLUSTER_ID: i64 = 315;
const DX_OP_COMMITTED_CLUSTER_ID: i64 = 316;
const DX_OP_HIT_OBJECT_CLUSTER_ID: i64 = 317;
const DX_OP_HIT_OBJECT_TRIANGLE_OBJECT_POSITION: i64 = 321;

fn feature_name(class: &str) -> Option<&'static str> {
    Some(match class {
        "triangleObjectPosition" => "triangleObjectPositions",
        "rayQuery_CandidateTriangleObjectPosition" => "rayQueryCandidateTriangleObjectPositions",
        "rayQuery_CommittedTriangleObjectPosition" => "rayQueryCommittedTriangleObjectPositions",
        "clusterID" => "clusterID",
        "getGroupWaveIndex" => "groupWaveIndex",
        "getGroupWaveCount" => "groupWaveCount",
        _ => return None,
    })
}

fn features(module: &Module) -> Vec<String> {
    let mut features = std::collections::BTreeSet::new();
    let literals = &module.integer_literals;
    for name in module.value_names.values() {
        let Some(rest) = name.strip_prefix("dx.op.") else {
            continue;
        };
        let class = rest.split('.').next().unwrap_or(rest);
        if let Some(feature) = feature_name(class) {
            features.insert(feature.to_owned());
        }
        match class {
            "rayQuery_StateScalar" => {
                if literals.contains(&DX_OP_CANDIDATE_CLUSTER_ID) {
                    features.insert("rayQueryCandidateClusterID".to_owned());
                }
                if literals.contains(&DX_OP_COMMITTED_CLUSTER_ID) {
                    features.insert("rayQueryCommittedClusterID".to_owned());
                }
            }
            "hitObject_StateScalar" if literals.contains(&DX_OP_HIT_OBJECT_CLUSTER_ID) => {
                features.insert("hitObjectClusterID".to_owned());
            }
            "hitObject_StateVector"
                if literals.contains(&DX_OP_HIT_OBJECT_TRIANGLE_OBJECT_POSITION) =>
            {
                features.insert("hitObjectTriangleObjectPositions".to_owned());
            }
            _ => {}
        }
    }
    features.into_iter().collect()
}

fn entry_points(module: &Module) -> Vec<String> {
    let mut names = Vec::new();
    for tuple in module.named("dx.entryPoints") {
        let Some(entry) = module.md_node(u64::from(tuple)) else {
            continue;
        };
        if entry.len() < 5 {
            continue;
        }
        if let Some(name) = module.md_string(entry[1])
            && !name.is_empty()
        {
            names.push(name);
        }
    }
    names
}

fn parse_record_type(module: &Module, index: u64, io: &mut NodeIo) {
    for (tag, value) in tags(module, index) {
        match tag {
            NODE_RECORD_SIZE => io.record_size = module.md_int(value).unwrap_or(0) as u32,
            NODE_RECORD_ALIGNMENT => {
                io.record_alignment = module.md_int(value).unwrap_or(0) as u32;
            }
            NODE_RECORD_SV_DISPATCH_GRID => {
                io.sv_dispatch_grid = module.md_int(value).unwrap_or(0) != 0;
            }
            _ => {}
        }
    }
}

fn parse_node_io(module: &Module, index: u64) -> NodeIo {
    let mut io = NodeIo::default();
    for (tag, value) in tags(module, index) {
        match tag {
            NODE_IO_ID => {
                if let Some(node) = module.md_node(value) {
                    io.id = node
                        .iter()
                        .filter_map(|v| module.md_int(*v).map(|x| x as u32))
                        .collect();
                }
            }
            NODE_IO_FLAGS => io.flags = module.md_int(value).unwrap_or(0) as u32,
            NODE_IO_RECORD_TYPE => parse_record_type(module, value, &mut io),
            NODE_IO_MAX_RECORDS => {
                io.max_records = module.md_int(value).unwrap_or(0) as u32;
            }
            NODE_IO_OUTPUT_ARRAY_SIZE => {
                io.output_array_size = module.md_int(value).unwrap_or(0) as u32;
            }
            NODE_IO_ALLOW_SPARSE_NODES => {
                io.allow_sparse_nodes = module.md_int(value).unwrap_or(0) != 0;
            }
            _ => {}
        }
    }
    io
}

fn grid(module: &Module, index: u64) -> Option<[u32; 3]> {
    let node = module.md_node(index)?;
    if node.len() < 3 {
        return None;
    }
    let x = module.md_int(node[0])? as u32;
    let y = module.md_int(node[1])? as u32;
    let z = module.md_int(node[2])? as u32;
    Some([x, y, z])
}

fn parse_node_props(module: &Module, name: String, index: u64) -> NodeReflection {
    let mut node = NodeReflection {
        entry: name,
        ..NodeReflection::default()
    };
    for (tag, value) in tags(module, index) {
        match tag {
            NODE_LAUNCH_TYPE => node.launch_type = module.md_int(value).unwrap_or(0) as u32,
            NODE_IS_PROGRAM_ENTRY => {
                node.program_entry = module.md_int(value).unwrap_or(0) != 0;
            }
            NODE_ID => {
                node.id = module.md_string(value).unwrap_or_default();
            }
            NODE_DISPATCH_GRID => {
                if let Some(components) = grid(module, value) {
                    node.dispatch_grid = components;
                }
            }
            NODE_MAX_DISPATCH_GRID => node.max_dispatch_grid = grid(module, value),
            NODE_MAX_RECURSION_DEPTH => {
                node.max_recursion_depth = module.md_int(value).unwrap_or(0) as u32;
            }
            NODE_LOCAL_ROOT_ARGUMENTS_TABLE_INDEX => {
                node.local_root_arguments_table_index = module.md_int(value).unwrap_or(-1);
            }
            NODE_INPUTS => {
                if let Some(list) = module.md_node(value) {
                    node.inputs = list.iter().map(|v| parse_node_io(module, *v)).collect();
                }
            }
            NODE_OUTPUTS => {
                if let Some(list) = module.md_node(value) {
                    node.outputs = list.iter().map(|v| parse_node_io(module, *v)).collect();
                }
            }
            _ => {}
        }
    }
    node
}

fn node_reflections(module: &Module) -> Vec<NodeReflection> {
    let mut out = Vec::new();
    for tuple in module.named("dx.entryPoints") {
        let Some(entry) = module.md_node(u64::from(tuple)) else {
            continue;
        };
        if entry.len() < 5 {
            continue;
        }
        let name = module.md_string(entry[1]).unwrap_or_default();
        let Some(props) = module.md_node(entry[4]) else {
            continue;
        };
        if props.len() < 2 {
            continue;
        }
        let tag = props.iter().step_by(2).find_map(|v| module.md_int(*v));
        let has_node_tags = {
            let mut found = false;
            let mut cursor = 0;
            while cursor + 1 < props.len() {
                if let Some(tag) = module.md_int(props[cursor])
                    && (NODE_LAUNCH_TYPE..=NODE_OUTPUTS).contains(&tag)
                {
                    found = true;
                }
                cursor += 2;
            }
            found
        };
        let _ = tag;
        if !has_node_tags {
            continue;
        }
        let node = parse_node_props(module, name, entry[4]);
        out.push(node);
    }
    out
}

fn sampler_resources(module: &Module) -> Vec<SamplerResource> {
    let mut out = Vec::new();
    for tuple in module.named("dx.resources") {
        let Some(top) = module.md_node(u64::from(tuple)) else {
            continue;
        };
        let Some(list) = top.get(3).and_then(|entry| module.md_node(*entry)) else {
            continue;
        };
        for entry in list {
            let Some(record) = module.md_node(entry) else {
                continue;
            };
            if record.len() < 6 {
                continue;
            }
            out.push(SamplerResource {
                name: module.md_string(record[2]).unwrap_or_default(),
                space: module.md_int(record[3]).unwrap_or(0) as u32,
                register: module.md_int(record[4]).unwrap_or(0) as u32,
                count: module.md_int(record[5]).unwrap_or(0) as u32,
            });
        }
    }
    out
}

fn linalg_matrices(module: &Module) -> Vec<crate::dxil::linalg::MatrixType> {
    let mut out = Vec::new();
    for tuple in module.named("dx.targetTypes") {
        let Some(node) = module.md_node(u64::from(tuple)) else {
            continue;
        };
        if node.len() < 6 {
            continue;
        }
        let (Some(component), Some(rows), Some(columns), Some(usage), Some(scope)) = (
            module.md_int(node[1]),
            module.md_int(node[2]),
            module.md_int(node[3]),
            module.md_int(node[4]),
            module.md_int(node[5]),
        ) else {
            continue;
        };
        let entry = crate::dxil::linalg::MatrixType {
            component: component as u32,
            rows: rows as u32,
            columns: columns as u32,
            usage: usage as u32,
            scope: scope as u32,
        };
        if !out.contains(&entry) {
            out.push(entry);
        }
    }
    out
}

pub fn decode(module: &Module) -> Result<DxilMetadata> {
    Ok(DxilMetadata {
        validator: validator_version(module),
        shader_model: shader_model(module),
        shader_model_version: shader_model_version(module),
        entry_points: entry_points(module),
        cbuffers: cbuffer_resources(module),
        textures: texture_resources(module),
        samplers: sampler_resources(module),
        structs: type_annotations(module),
        nodes: node_reflections(module),
        linalg_matrices: linalg_matrices(module),
        entry_properties: entry_properties(module),
        features: features(module),
    })
}

pub fn scalar_for(comp_type: i64) -> Option<ScalarType> {
    Some(match comp_type {
        COMP_TYPE_I1 => ScalarType {
            kind: ScalarKind::Bool,
            width: 32,
        },
        COMP_TYPE_I16 => ScalarType {
            kind: ScalarKind::SignedInt,
            width: 16,
        },
        COMP_TYPE_U16 => ScalarType {
            kind: ScalarKind::UnsignedInt,
            width: 16,
        },
        COMP_TYPE_I32 => ScalarType {
            kind: ScalarKind::SignedInt,
            width: 32,
        },
        COMP_TYPE_U32 => ScalarType {
            kind: ScalarKind::UnsignedInt,
            width: 32,
        },
        COMP_TYPE_I64 => ScalarType {
            kind: ScalarKind::SignedInt,
            width: 64,
        },
        COMP_TYPE_U64 => ScalarType {
            kind: ScalarKind::UnsignedInt,
            width: 64,
        },
        COMP_TYPE_F16 => ScalarType {
            kind: ScalarKind::Float,
            width: 16,
        },
        COMP_TYPE_F32 => ScalarType {
            kind: ScalarKind::Float,
            width: 32,
        },
        COMP_TYPE_F64 => ScalarType {
            kind: ScalarKind::Float,
            width: 64,
        },
        COMP_TYPE_I8 => ScalarType {
            kind: ScalarKind::SignedInt,
            width: 8,
        },
        COMP_TYPE_U8 => ScalarType {
            kind: ScalarKind::UnsignedInt,
            width: 8,
        },
        COMP_TYPE_F8_E4M3 => ScalarType {
            kind: ScalarKind::Float8E4M3,
            width: 8,
        },
        COMP_TYPE_F8_E5M2 => ScalarType {
            kind: ScalarKind::Float8E5M2,
            width: 8,
        },
        COMP_TYPE_BFLOAT16 => ScalarType {
            kind: ScalarKind::BFloat16,
            width: 16,
        },
        _ => return None,
    })
}

fn scalar_of_type(module: &Module, ty: u32) -> Option<ScalarType> {
    match module.ty(ty) {
        Some(IrType::Integer(32)) | Some(IrType::Integer(1)) => Some(ScalarType {
            kind: if matches!(module.ty(ty), Some(IrType::Integer(1))) {
                ScalarKind::Bool
            } else {
                ScalarKind::UnsignedInt
            },
            width: 32,
        }),
        Some(IrType::Integer(width)) if matches!(*width, 8 | 16 | 64) => Some(ScalarType {
            kind: ScalarKind::SignedInt,
            width: *width,
        }),
        Some(IrType::Half) => Some(ScalarType {
            kind: ScalarKind::Float,
            width: 16,
        }),
        Some(IrType::BFloat) => Some(ScalarType {
            kind: ScalarKind::BFloat16,
            width: 16,
        }),
        Some(IrType::Float) => Some(ScalarType {
            kind: ScalarKind::Float,
            width: 32,
        }),
        Some(IrType::Double) => Some(ScalarType {
            kind: ScalarKind::Float,
            width: 64,
        }),
        _ => None,
    }
}

fn align16(value: u32) -> u32 {
    (value + 15) & !15
}

struct LayoutCtx<'a> {
    module: &'a Module,
    annotations: &'a [StructAnnotation],
    depth: u32,
}

fn footprint(ty: &LayoutType) -> u32 {
    match ty {
        LayoutType::Scalar(scalar) => scalar.size(),
        LayoutType::Vector { scalar, count } => crate::layout::packed_bytes(*scalar, *count),
        LayoutType::BlockScaled { .. } => ty.size(),
        LayoutType::Matrix {
            scalar,
            rows,
            columns,
            stride,
            row_major,
        } => {
            let vectors = if *row_major { *rows } else { *columns };
            let lanes = if *row_major { *columns } else { *rows };
            stride
                .saturating_mul(vectors.saturating_sub(1))
                .saturating_add(crate::layout::packed_bytes(*scalar, lanes))
        }
        LayoutType::Array {
            stride,
            length,
            element,
        } => match length {
            None | Some(0) => 0,
            Some(length) => stride
                .saturating_mul(length - 1)
                .saturating_add(footprint(element)),
        },
        LayoutType::Struct { size, .. } => *size,
        LayoutType::Opaque { size, .. } => *size,
        LayoutType::Padded { size, .. } => *size,
    }
}

fn member_align(ty: &LayoutType) -> u32 {
    match ty {
        LayoutType::Scalar(scalar) => scalar.size().max(1),
        LayoutType::Vector { scalar, .. } => scalar.size().max(1),
        LayoutType::BlockScaled { .. } => 1,
        _ => 16,
    }
}

fn place_member(cursor: u32, ty: &LayoutType) -> u32 {
    let align = member_align(ty);
    let mut offset = cursor.div_ceil(align) * align;
    if matches!(ty, LayoutType::Scalar(_) | LayoutType::Vector { .. })
        && offset % 16 + footprint(ty) > 16
    {
        offset = align16(offset);
    }
    offset
}

impl LayoutCtx<'_> {
    fn struct_annotation(&self, ty: u32) -> Option<&StructAnnotation> {
        self.annotations
            .iter()
            .find(|annotation| annotation.ty == ty)
    }

    fn clean_name(name: &str) -> String {
        let mut name = name;
        for prefix in ["dx.alignment.legacy.", "hostlayout.", "struct."] {
            if let Some(rest) = name.strip_prefix(prefix) {
                name = rest;
            }
        }
        name.to_owned()
    }

    fn shape(&mut self, ty: u32, annotation: Option<&FieldAnnotation>) -> Option<LayoutType> {
        if self.depth >= MAX_RECURSION {
            return None;
        }
        self.depth += 1;
        let result = self.shape_inner(ty, annotation);
        self.depth -= 1;
        result
    }

    fn scalar(&self, ty: u32, annotation: Option<&FieldAnnotation>) -> Option<ScalarType> {
        match annotation.and_then(|a| a.comp_type).and_then(scalar_for) {
            Some(scalar) => Some(scalar),
            None => scalar_of_type(self.module, ty),
        }
    }

    fn shape_inner(&mut self, ty: u32, annotation: Option<&FieldAnnotation>) -> Option<LayoutType> {
        if let Some(annotation) = annotation
            && let Some((rows, columns, row_major)) = annotation.matrix
        {
            let scalar = self.scalar(ty, Some(annotation)).unwrap_or(ScalarType {
                kind: ScalarKind::Float,
                width: 32,
            });
            return Some(LayoutType::Matrix {
                scalar,
                rows,
                columns,
                stride: 16,
                row_major,
            });
        }
        if let Some(annotation) = annotation
            && let Some(size) = annotation.vector_size
            && size > 1
        {
            let scalar = self.scalar(ty, Some(annotation))?;
            return Some(LayoutType::Vector {
                scalar,
                count: size,
            });
        }
        match self.module.ty(ty)?.clone() {
            IrType::Integer(_) | IrType::Half | IrType::BFloat | IrType::Float | IrType::Double => {
                Some(LayoutType::Scalar(self.scalar(ty, annotation)?))
            }
            IrType::Vector { count, element } => {
                let scalar = self.scalar(element, annotation)?;
                if count == 0 || count > 4 {
                    return None;
                }
                Some(LayoutType::Vector {
                    scalar,
                    count: count as u32,
                })
            }
            IrType::Array { count, element } => {
                let inner = self.shape(element, annotation)?;
                let stride = match &inner {
                    LayoutType::Struct { size, .. } => align16(*size),
                    _ => align16(footprint(&inner).max(1)),
                };
                let length = match u32::try_from(count) {
                    Ok(0) => None,
                    Ok(length) => Some(length),
                    Err(_) => return None,
                };
                if annotation.is_none()
                    && stride == 16
                    && let LayoutType::Vector {
                        scalar,
                        count: rows,
                    } = &inner
                    && scalar.kind == ScalarKind::Float
                    && scalar.width == 32
                    && (2..=4).contains(rows)
                    && let Some(columns) = length
                    && (2..=4).contains(&columns)
                {
                    return Some(LayoutType::Matrix {
                        scalar: *scalar,
                        rows: *rows,
                        columns,
                        stride: 16,
                        row_major: false,
                    });
                }
                Some(LayoutType::Array {
                    stride,
                    length,
                    element: Box::new(inner),
                })
            }
            IrType::Struct { name, elements, .. } => {
                let struct_annotation = self.struct_annotation(ty).cloned();
                let annotated = struct_annotation
                    .as_ref()
                    .is_some_and(|s| s.fields.iter().any(|f| f.cbuffer_offset.is_some()));
                let mut members = Vec::new();
                let mut cursor = 0u32;
                for (index, element) in elements.iter().enumerate() {
                    let field = struct_annotation.as_ref().and_then(|s| s.fields.get(index));
                    let child = self.shape(*element, field)?;
                    let offset = if annotated {
                        field.and_then(|f| f.cbuffer_offset).unwrap_or(cursor)
                    } else {
                        place_member(cursor, &child)
                    };
                    cursor = cursor.max(offset.saturating_add(footprint(&child)));
                    let declared_name = field
                        .and_then(|f| f.name.clone())
                        .filter(|name| !name.is_empty());
                    let (name, origin) = match declared_name {
                        Some(name) => (name, LayoutOrigin::Declared),
                        None => (format!("member{index}"), LayoutOrigin::Inferred),
                    };
                    members.push(LayoutMember {
                        name,
                        offset,
                        ty: child,
                        origin,
                    });
                }
                let has_runtime = members.iter().any(|member| member.ty.has_runtime_array());
                Some(LayoutType::Struct {
                    name: Self::clean_name(&name),
                    size: if has_runtime { cursor } else { align16(cursor) },
                    members,
                })
            }
            _ => None,
        }
    }
}

pub fn cbuffer_layout(
    module: &Module,
    annotations: &[StructAnnotation],
    resource: &CBufferResource,
) -> Option<LayoutType> {
    let mut ty = resource.ty?;
    while let Some(IrType::Array { element, .. }) = module.ty(ty) {
        ty = *element;
    }
    let mut ctx = LayoutCtx {
        module,
        annotations,
        depth: 0,
    };
    let mut inner = ctx.shape(ty, None)?;
    let has_declared_members = matches!(
        &inner,
        LayoutType::Struct { members, .. }
            if members.iter().any(|member| !member.origin.is_inferred())
    );
    if !has_declared_members
        && inner.size() > resource.size
        && let Some(packed) = crate::dxil::reflect::natural_layout(module, ty, 0)
        && packed.size() < inner.size()
    {
        inner = packed;
    }
    if let LayoutType::Struct {
        name,
        members,
        size,
    } = inner
    {
        return Some(LayoutType::Struct {
            name: if name.is_empty() {
                resource.name.clone()
            } else {
                name
            },
            members,
            size: resource.size.max(size),
        });
    }
    Some(LayoutType::Struct {
        name: resource.name.clone(),
        members: vec![LayoutMember {
            name: resource.name.clone(),
            offset: 0,
            ty: inner,
            origin: LayoutOrigin::Declared,
        }],
        size: resource.size,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cbuffer_layout_falls_back_to_packed_types_when_declared_size_is_smaller() {
        let mut module = Module::default();
        let float = 0;
        module.types.push(IrType::Float);
        let array = 1;
        module.types.push(IrType::Array {
            count: 24,
            element: float,
        });
        let state = 2;
        module.types.push(IrType::Struct {
            name: "state".to_owned(),
            packed: false,
            elements: vec![array],
        });
        let resource = CBufferResource {
            name: "state".to_owned(),
            space: 0,
            register: 100000,
            count: 1,
            size: 96,
            ty: Some(state),
            tbuffer: false,
        };
        let layout = cbuffer_layout(&module, &[], &resource).expect("packed cbuffer layout");
        assert_eq!(layout.size(), 96);
        let LayoutType::Struct { members, .. } = layout else {
            panic!("cbuffer layout is a struct");
        };
        let LayoutType::Array { stride, .. } = members[0].ty else {
            panic!("state member is an array");
        };
        assert_eq!(stride, 4);

        let vector = 3;
        module.types.push(IrType::Vector {
            count: 4,
            element: float,
        });
        let legacy = 4;
        module.types.push(IrType::Struct {
            name: "legacy".to_owned(),
            packed: false,
            elements: vec![array, vector],
        });
        let resource = CBufferResource {
            name: "legacy".to_owned(),
            size: 400,
            ty: Some(legacy),
            ..resource
        };
        let layout = cbuffer_layout(&module, &[], &resource).expect("legacy cbuffer layout");
        assert_eq!(layout.size(), 400);
        let LayoutType::Struct { members, .. } = layout else {
            panic!("cbuffer layout is a struct");
        };
        let LayoutType::Array { stride, .. } = members[0].ty else {
            panic!("array member is an array");
        };
        assert_eq!(stride, 16);
        assert_eq!(members[1].offset, 384);

        let uint = 5;
        module.types.push(IrType::Integer(32));
        let root_constants = 6;
        module.types.push(IrType::Struct {
            name: "LocalParams".to_owned(),
            packed: false,
            elements: vec![uint, uint],
        });
        let annotation = StructAnnotation {
            ty: root_constants,
            cbuffer_size: 8,
            fields: vec![
                FieldAnnotation {
                    name: Some("localBase".to_owned()),
                    cbuffer_offset: Some(0),
                    ..FieldAnnotation::default()
                },
                FieldAnnotation {
                    name: Some("localScale".to_owned()),
                    cbuffer_offset: Some(4),
                    ..FieldAnnotation::default()
                },
            ],
        };
        let resource = CBufferResource {
            name: "LocalParams".to_owned(),
            register: 1,
            size: 8,
            ty: Some(root_constants),
            ..resource
        };
        let layout =
            cbuffer_layout(&module, &[annotation], &resource).expect("annotated cbuffer layout");
        let LayoutType::Struct { members, .. } = layout else {
            panic!("annotated cbuffer layout is a struct");
        };
        assert_eq!(members[0].name, "localBase");
        assert_eq!(members[1].name, "localScale");
        assert_eq!(members[1].offset, 4);
        assert!(!members[0].origin.is_inferred());
    }
}
