use lampas_shader::dxil::rdat;
use lampas_shader::dxil::signature::{
    COMPONENT_TYPE_FLOAT32, COMPONENT_TYPE_INT32, DeclEntry, PostTransformStage,
    SEMANTIC_KIND_ARBITRARY, SEMANTIC_KIND_POSITION, declared_layout, output_stage,
    signature_layout,
};

struct Strings {
    data: Vec<u8>,
}

impl Strings {
    fn new() -> Self {
        Strings { data: Vec::new() }
    }

    fn push(&mut self, value: &str) -> u32 {
        let offset = self.data.len() as u32;
        self.data.extend_from_slice(value.as_bytes());
        self.data.push(0);
        offset
    }
}

fn index_array(values: &[u32]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&(values.len() as u32).to_le_bytes());
    for value in values {
        out.extend_from_slice(&value.to_le_bytes());
    }
    out
}

fn index_table(rows: &[Vec<u8>]) -> (Vec<u8>, Vec<u32>) {
    let mut data = Vec::new();
    let mut offsets = Vec::new();
    for row in rows {
        offsets.push((data.len() / 4) as u32);
        data.extend_from_slice(row);
    }
    (data, offsets)
}

fn table(records: &[Vec<u8>], stride: u32) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&(records.len() as u32).to_le_bytes());
    out.extend_from_slice(&stride.to_le_bytes());
    for record in records {
        let start = out.len();
        out.extend_from_slice(record);
        let padded = stride.max(4) as usize;
        out.resize(start + padded.max(record.len()), 0);
    }
    out
}

fn rdat(parts: &[(u32, Vec<u8>)]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&0x10u32.to_le_bytes());
    out.extend_from_slice(&(parts.len() as u32).to_le_bytes());
    let offsets_at = out.len();
    out.resize(out.len() + parts.len() * 4, 0);
    for (index, (kind, body)) in parts.iter().enumerate() {
        let offset = out.len() as u32;
        out[offsets_at + index * 4..offsets_at + index * 4 + 4]
            .copy_from_slice(&offset.to_le_bytes());
        out.extend_from_slice(&kind.to_le_bytes());
        out.extend_from_slice(&(body.len() as u32).to_le_bytes());
        out.extend_from_slice(body);
    }
    out
}

fn signature_element_record(
    semantic: u32,
    indices: u32,
    kind: u8,
    component: u8,
    start_row: u8,
    columns: u8,
    start_column: u8,
    stream: u8,
) -> Vec<u8> {
    let mut record = Vec::new();
    record.extend_from_slice(&semantic.to_le_bytes());
    record.extend_from_slice(&indices.to_le_bytes());
    record.push(kind);
    record.push(component);
    record.push(0);
    record.push(start_row);
    record.push((columns - 1) | (start_column << 2) | (stream << 4));
    record.push(0x0f);
    record.resize(16, 0);
    record
}

fn function_record(shader_kind: u32, extension_ref: u32) -> Vec<u8> {
    let mut record = Vec::new();
    for value in [
        0u32,
        0,
        u32::MAX,
        u32::MAX,
        shader_kind,
        0,
        0,
        0,
        0,
        0,
        0,
        0,
    ] {
        record.extend_from_slice(&value.to_le_bytes());
    }
    record.truncate(44);
    record.resize(56, 0);
    record[48..52].copy_from_slice(&extension_ref.to_le_bytes());
    record[52..56].copy_from_slice(&u32::MAX.to_le_bytes());
    record
}

fn vertex_signature_parts() -> Vec<(u32, Vec<u8>)> {
    let mut strings = Strings::new();
    let position = strings.push("SV_Position");
    let texcoord = strings.push("TEXCOORD");
    let indices = index_table(&[index_array(&[0]), index_array(&[0]), index_array(&[0, 1])]);
    let elements = table(
        &[
            signature_element_record(
                position,
                indices.1[0],
                SEMANTIC_KIND_POSITION,
                COMPONENT_TYPE_FLOAT32,
                0,
                4,
                0,
                0,
            ),
            signature_element_record(
                texcoord,
                indices.1[2],
                SEMANTIC_KIND_ARBITRARY,
                COMPONENT_TYPE_FLOAT32,
                1,
                2,
                0,
                0,
            ),
        ],
        16,
    );
    let vertex_info = {
        let mut record = Vec::new();
        record.extend_from_slice(&u32::MAX.to_le_bytes());
        record.extend_from_slice(&indices.1[2].to_le_bytes());
        record.resize(16, 0);
        record[0..4].copy_from_slice(&u32::MAX.to_le_bytes());
        record[4..8].copy_from_slice(&indices.1[2].to_le_bytes());
        table(&[record], 16)
    };
    let functions = table(&[function_record(1, 0)], 56);
    vec![
        (1, strings.data),
        (2, indices.0),
        (13, elements),
        (14, vertex_info),
        (4, functions),
    ]
}

#[test]
fn end_to_end_rdat_vertex_output_signature() {
    let parts = vertex_signature_parts();
    let data = rdat::parse(&rdat(&parts)).expect("rdat parses");
    let (stage, signature) = output_stage(&data).expect("output stage");
    assert_eq!(stage, PostTransformStage::Vertex);
    assert_eq!(signature.parameter.len(), 3);
    assert_eq!(signature.parameter[0].semantic, "SV_Position");
    assert_eq!(signature.parameter[0].register, 0);
    assert_eq!(signature.parameter[0].mask, 0x0f);
    assert_eq!(signature.parameter[1].semantic, "TEXCOORD");
    assert_eq!(signature.parameter[1].register, 1);
    assert_eq!(signature.parameter[1].mask, 0x03);
    assert_eq!(signature.parameter[2].index, 1);
    assert_eq!(signature.parameter[2].register, 2);
    let layout = signature_layout(&signature).expect("layout");
    assert_eq!(layout.stride, 32);
    assert_eq!(layout.entry.len(), 3);
    assert_eq!(layout.entry[0].component_count, 4);
    assert_eq!(layout.entry[1].component_count, 2);
}

#[test]
fn end_to_end_declared_layout_against_rdat_signature() {
    let parts = vertex_signature_parts();
    let data = rdat::parse(&rdat(&parts)).expect("rdat parses");
    let (_, signature) = output_stage(&data).expect("output stage");
    let entries = vec![
        DeclEntry {
            stream: 0,
            semantic: "SV_Position".to_owned(),
            index: 0,
            start_component: 0,
            component_count: 4,
            output_slot: 0,
        },
        DeclEntry {
            stream: 0,
            semantic: "TEXCOORD".to_owned(),
            index: 1,
            start_component: 0,
            component_count: 2,
            output_slot: 0,
        },
    ];
    let layout = declared_layout(&entries, 0, 0, &signature).expect("declared layout");
    assert_eq!(layout.stride, 24);
    assert_eq!(layout.entry.len(), 2);
    assert_eq!(layout.entry[0].semantic, "SV_Position");
    assert_eq!(layout.entry[1].index, 1);
    let missing = vec![DeclEntry {
        stream: 0,
        semantic: "NORMAL".to_owned(),
        index: 0,
        start_component: 0,
        component_count: 3,
        output_slot: 0,
    }];
    assert!(declared_layout(&missing, 0, 0, &signature).is_err());
}

#[test]
fn integer_semantic_maps_to_signed_component() {
    let mut strings = Strings::new();
    let id = strings.push("SV_InstanceID");
    let indices = index_table(&[index_array(&[0]), index_array(&[0])]);
    let elements = table(
        &[signature_element_record(
            id,
            indices.1[0],
            lampas_shader::dxil::signature::SEMANTIC_KIND_INSTANCE_ID,
            COMPONENT_TYPE_INT32,
            0,
            1,
            0,
            0,
        )],
        16,
    );
    let vertex_info = {
        let mut record = Vec::new();
        record.extend_from_slice(&u32::MAX.to_le_bytes());
        record.extend_from_slice(&indices.1[1].to_le_bytes());
        record.resize(16, 0);
        table(&[record], 16)
    };
    let functions = table(&[function_record(1, 0)], 56);
    let parts = vec![
        (1, strings.data),
        (2, indices.0),
        (13, elements),
        (14, vertex_info),
        (4, functions),
    ];
    let data = rdat::parse(&rdat(&parts)).expect("rdat parses");
    let (_, signature) = output_stage(&data).expect("output stage");
    assert_eq!(signature.parameter.len(), 1);
    assert_eq!(
        signature.parameter[0].component,
        lampas_shader::dxbc::signature::ComponentKind::SignedInt
    );
    assert_eq!(
        signature.parameter[0].system_value,
        lampas_shader::dxbc::signature::SYSTEM_VALUE_INSTANCE_ID
    );
}

#[test]
fn real_dxc_vertex_container_exposes_osg1_output() {
    let code = include_bytes!("fixtures/vs60.dxil");
    let signature =
        lampas_shader::dxbc::signature::output_signature(code).expect("OSG1 output signature");
    assert_eq!(signature.parameter.len(), 3);
    assert_eq!(
        signature.parameter[0].semantic.to_uppercase(),
        "SV_POSITION"
    );
    assert_eq!(signature.parameter[1].semantic.to_uppercase(), "TEXCOORD");
    let layout = lampas_shader::dxbc::signature::stream_output_layout(&signature).expect("layout");
    assert_eq!(layout.stride, 4 * 4 + 2 * 4 + 3 * 4);
    assert_eq!(layout.entry.len(), 3);
}

#[test]
fn real_dxc_mesh_container_exposes_output_signature_and_state() {
    let code = include_bytes!("fixtures/ms65.dxil");
    let output = lampas_shader::dxil::signature::container_mesh_output(code)
        .expect("mesh output parses")
        .expect("mesh output present");
    assert_eq!(output.vertices.parameter.len(), 2);
    assert_eq!(
        output.vertices.parameter[0].semantic.to_uppercase(),
        "SV_POSITION"
    );
    assert_eq!(output.vertices.parameter[1].mask, 0x03);
    let primitives = output.primitives.expect("primitive signature");
    assert_eq!(primitives.parameter.len(), 1);
    assert_eq!(
        primitives.parameter[0].semantic.to_uppercase(),
        "SV_PRIMITIVEID"
    );
    assert_eq!(
        primitives.parameter[0].component,
        lampas_shader::dxbc::signature::ComponentKind::UnsignedInt
    );
    assert_eq!(output.max_vertices, 4);
    assert_eq!(output.max_primitives, 2);
    assert_eq!(
        output.topology,
        lampas_shader::dxil::signature::MeshTopology::Triangle
    );
    let state = lampas_shader::dxil::signature::mesh_state(code)
        .expect("mesh state parses")
        .expect("mesh state present");
    assert_eq!(state.num_threads, [4, 1, 1]);
}

#[test]
fn real_dxc_vertex_container_has_no_mesh_output() {
    let code = include_bytes!("fixtures/vs60.dxil");
    assert!(
        lampas_shader::dxil::signature::container_mesh_output(code)
            .expect("no error")
            .is_none()
    );
}

#[test]
fn real_dxc_geometry_container_decodes_multi_stream_output() {
    let code = include_bytes!("fixtures/gs60.dxil");
    let signature =
        lampas_shader::dxbc::signature::output_signature(code).expect("OSG1 output signature");
    assert_eq!(signature.parameter.len(), 3);
    let position = &signature.parameter[0];
    assert_eq!(position.semantic.to_uppercase(), "SV_POSITION");
    assert_eq!(position.stream, 0);
    let uv = &signature.parameter[1];
    assert_eq!(uv.stream, 0);
    let extra = &signature.parameter[2];
    assert_eq!(extra.index, 1);
    assert_eq!(extra.stream, 1);
    assert_eq!(extra.mask, 0x07);
    let layout = lampas_shader::dxbc::signature::stream_output_layout(&signature).expect("layout");
    assert_eq!(layout.entry.len(), 2);
    assert!(
        layout
            .entry
            .iter()
            .all(|entry| entry.semantic != "TEXCOORD1" || entry.index == 0)
    );
    assert_eq!(layout.stride, 24);
}
#[test]
fn real_dxc_hull_container_decodes_control_point_output() {
    let code = include_bytes!("fixtures/hs60.dxil");
    let signature =
        lampas_shader::dxbc::signature::output_signature(code).expect("OSG1 output signature");
    assert_eq!(signature.parameter.len(), 2);
    assert_eq!(signature.parameter[0].semantic.to_uppercase(), "POSITION");
    assert_eq!(signature.parameter[0].mask, 0x0f);
    assert_eq!(signature.parameter[1].mask, 0x03);
    let patch = lampas_shader::dxbc::signature::signature_chunk(code, b"PSG1").expect("PSG1 chunk");
    let patch_signature =
        lampas_shader::dxbc::signature::parse_signature(patch).expect("PSG1 parses");
    assert_eq!(patch_signature.parameter.len(), 4);
    for (index, parameter) in patch_signature.parameter.iter().take(3).enumerate() {
        assert_eq!(parameter.semantic.to_uppercase(), "SV_TESSFACTOR");
        assert_eq!(parameter.index, index as u32);
    }
    assert_eq!(
        patch_signature.parameter[3].semantic.to_uppercase(),
        "SV_INSIDETESSFACTOR"
    );
}
