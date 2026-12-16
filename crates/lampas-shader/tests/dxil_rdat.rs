use lampas_shader::BindingKind;
use lampas_shader::dxil::rdat::{self, SubobjectKind, SubobjectPayload};
use lampas_shader::dxil::reflect;
use lampas_shader::reflect::ShaderStage;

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

fn table(records: &[Vec<u8>]) -> Vec<u8> {
    let stride = records.iter().map(Vec::len).max().unwrap_or(0) as u32;
    let mut out = Vec::new();
    out.extend_from_slice(&(records.len() as u32).to_le_bytes());
    out.extend_from_slice(&stride.to_le_bytes());
    for record in records {
        out.extend_from_slice(record);
        out.resize(out.len() + (stride as usize - record.len()), 0);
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

fn container(chunks: &[(&[u8; 4], Vec<u8>)]) -> Vec<u8> {
    let mut out = vec![0u8; 32 + chunks.len() * 4];
    out[..4].copy_from_slice(b"DXBC");
    out[28..32].copy_from_slice(&(chunks.len() as u32).to_le_bytes());
    for (index, (fourcc, body)) in chunks.iter().enumerate() {
        let offset = out.len() as u32;
        out[32 + index * 4..36 + index * 4].copy_from_slice(&offset.to_le_bytes());
        out.extend_from_slice(fourcc.as_slice());
        out.extend_from_slice(&(body.len() as u32).to_le_bytes());
        out.extend_from_slice(body);
    }
    out
}

fn resource_record(
    class: u32,
    kind: u32,
    id: u32,
    space: u32,
    lower: u32,
    upper: u32,
    name: u32,
    flags: u32,
) -> Vec<u8> {
    let mut out = Vec::new();
    for value in [class, kind, id, space, lower, upper, name, flags] {
        out.extend_from_slice(&value.to_le_bytes());
    }
    out
}

fn function_record(
    name: u32,
    unmangled: u32,
    resources: u32,
    dependencies: u32,
    shader_kind: u32,
) -> Vec<u8> {
    let mut out = Vec::new();
    for value in [name, unmangled, resources, dependencies] {
        out.extend_from_slice(&value.to_le_bytes());
    }
    for value in [shader_kind, 32, 16, 0x4001, 0, 1 << 7, 0x62] {
        out.extend_from_slice(&value.to_le_bytes());
    }
    out
}

fn sample_parts() -> (Vec<(u32, Vec<u8>)>, Strings) {
    let mut strings = Strings::new();
    let tex = strings.push("g_texture");
    let buf = strings.push("g_buffer");
    let acc = strings.push("g_accel");
    let sampler = strings.push("g_sampler");
    let cb = strings.push("g_constants");
    let main = strings.push("main");
    let helper = strings.push("helper");
    let hit_group = strings.push("MyHitGroup");
    let closest = strings.push("myClosestHit");
    let association_name = strings.push("config");
    let export = strings.push("myRayGen");
    let resources = table(&[
        resource_record(0, 2, 0, 0, 3, 3, tex, 0),
        resource_record(1, 12, 1, 0, 5, 9, buf, 2),
        resource_record(0, 16, 2, 2, 0, 0, acc, 0),
        resource_record(3, 14, 3, 0, 1, 1, sampler, 0),
        resource_record(2, 13, 4, 0, 0, 0, cb, 0),
    ]);
    let (index_data, offsets) = index_table(&[index_array(&[0, 1, 4]), index_array(&[export])]);
    let functions = table(&[
        function_record(main, main, offsets[0], offsets[1], 10),
        function_record(helper, helper, u32::MAX, u32::MAX, 16),
    ]);
    let hit_group_record = {
        let mut record = Vec::new();
        record.extend_from_slice(&11u32.to_le_bytes());
        record.extend_from_slice(&hit_group.to_le_bytes());
        record.extend_from_slice(&0u32.to_le_bytes());
        record.extend_from_slice(&u32::MAX.to_le_bytes());
        record.extend_from_slice(&closest.to_le_bytes());
        record.extend_from_slice(&u32::MAX.to_le_bytes());
        record
    };
    let config1_record = {
        let mut record = Vec::new();
        record.extend_from_slice(&12u32.to_le_bytes());
        record.extend_from_slice(&u32::MAX.to_le_bytes());
        record.extend_from_slice(&3u32.to_le_bytes());
        record.extend_from_slice(&0x300u32.to_le_bytes());
        record.resize(24, 0);
        record
    };
    let shader_config_record = {
        let mut record = Vec::new();
        record.extend_from_slice(&9u32.to_le_bytes());
        record.extend_from_slice(&association_name.to_le_bytes());
        record.extend_from_slice(&64u32.to_le_bytes());
        record.extend_from_slice(&32u32.to_le_bytes());
        record.resize(24, 0);
        record
    };
    let association_record = {
        let mut record = Vec::new();
        record.extend_from_slice(&8u32.to_le_bytes());
        record.extend_from_slice(&u32::MAX.to_le_bytes());
        record.extend_from_slice(&association_name.to_le_bytes());
        record.extend_from_slice(&offsets[1].to_le_bytes());
        record.resize(24, 0);
        record
    };
    let subobjects = table(&[
        hit_group_record,
        config1_record,
        shader_config_record,
        association_record,
    ]);
    let mut string_body = strings.data.clone();
    if string_body.is_empty() {
        string_body.push(0);
    }
    (
        vec![
            (1, string_body),
            (2, index_data),
            (3, resources),
            (4, functions),
            (6, subobjects),
        ],
        strings,
    )
}

#[test]
fn parses_resource_table_entries() {
    let (parts, _) = sample_parts();
    let data = rdat::parse(&rdat(&parts)).expect("valid rdat");
    assert_eq!(data.resources.len(), 5);
    let texture = &data.resources[0];
    assert_eq!(texture.name, "g_texture");
    assert_eq!(texture.class, 0);
    assert_eq!(texture.kind, 2);
    assert_eq!(texture.space, 0);
    assert_eq!(texture.lower_bound, 3);
    assert_eq!(texture.count(), 1);
    let buffer = &data.resources[1];
    assert_eq!(buffer.name, "g_buffer");
    assert_eq!(buffer.count(), 5);
    assert_eq!(buffer.flags, 2);
    let accel = &data.resources[2];
    assert_eq!(accel.space, 2);
    let sampler = &data.resources[3];
    assert_eq!(sampler.kind, 14);
    let constants = &data.resources[4];
    assert_eq!(constants.class, 2);
}

#[test]
fn parses_function_table_with_index_arrays() {
    let (parts, _) = sample_parts();
    let data = rdat::parse(&rdat(&parts)).expect("valid rdat");
    assert_eq!(data.functions.len(), 2);
    let entry = &data.functions[0];
    assert_eq!(entry.name, "main");
    assert_eq!(entry.resources, vec![0, 1, 4]);
    assert_eq!(entry.dependencies, vec!["myRayGen".to_owned()]);
    assert_eq!(entry.shader_kind, 10);
    assert_eq!(entry.payload_size, 32);
    assert_eq!(entry.attribute_size, 16);
    assert_eq!(entry.feature_info1, 0x4001);
    let helper = &data.functions[1];
    assert_eq!(helper.resources.len(), 0);
    assert_eq!(helper.dependencies.len(), 0);
}

#[test]
fn parses_subobject_table_payloads() {
    let (parts, _) = sample_parts();
    let data = rdat::parse(&rdat(&parts)).expect("valid rdat");
    assert_eq!(data.subobjects.len(), 4);
    let hit_group = &data.subobjects[0];
    assert_eq!(hit_group.kind, SubobjectKind::HitGroup);
    assert_eq!(hit_group.name, "MyHitGroup");
    assert_eq!(
        hit_group.payload,
        SubobjectPayload::HitGroup {
            hit_group_type: 0,
            any_hit: String::new(),
            closest_hit: "myClosestHit".to_owned(),
            intersection: String::new(),
        }
    );
    let config1 = &data.subobjects[1];
    assert_eq!(config1.kind, SubobjectKind::RaytracingPipelineConfig1);
    assert_eq!(
        config1.payload,
        SubobjectPayload::RaytracingPipelineConfig1 {
            max_trace_recursion_depth: 3,
            flags: 0x300,
        }
    );
    let shader_config = &data.subobjects[2];
    assert_eq!(
        shader_config.payload,
        SubobjectPayload::RaytracingShaderConfig {
            max_payload_size: 64,
            max_attribute_size: 32,
        }
    );
    let association = &data.subobjects[3];
    assert_eq!(
        association.payload,
        SubobjectPayload::ExportsAssociation {
            subobject: "config".to_owned(),
            exports: vec!["myRayGen".to_owned()],
        }
    );
}

#[test]
fn reflects_container_resources_into_binding_model() {
    let (parts, _) = sample_parts();
    let dxil_part = {
        let mut part = Vec::new();
        let token = (7u32 << 16) | 6 << 4;
        part.extend_from_slice(&token.to_le_bytes());
        part.extend_from_slice(&0u32.to_le_bytes());
        part.extend_from_slice(&1u32.to_le_bytes());
        part.extend_from_slice(&0u32.to_le_bytes());
        part
    };
    let code = container(&[(b"DXIL", dxil_part), (b"RDAT", rdat(&parts))]);
    let reflection = reflect::reflection(&code)
        .expect("valid reflection")
        .expect("rdat chunk present");
    assert_eq!(reflection.stage, ShaderStage::RayGeneration);
    assert_eq!(reflection.bindings.len(), 5);
    let texture = &reflection.bindings[0];
    assert_eq!(texture.name, "g_texture");
    assert_eq!(texture.register, 3);
    assert!(matches!(
        texture.kind,
        BindingKind::SampledImage {
            depth: false,
            arrayed: false,
            multisampled: false,
            combined: false
        }
    ));
    let buffer = &reflection.bindings[1];
    assert!(matches!(
        buffer.kind,
        BindingKind::StorageBuffer { read_only: false }
    ));
    assert_eq!(buffer.count, 5);
    let accel = &reflection.bindings[2];
    assert_eq!(accel.kind, BindingKind::AccelerationStructure);
    let sampler = &reflection.bindings[3];
    assert!(matches!(sampler.kind, BindingKind::Sampler { .. }));
    let constants = &reflection.bindings[4];
    assert_eq!(constants.kind, BindingKind::UniformBuffer);
}

#[test]
fn reflects_library_functions_and_subobjects() {
    let (parts, _) = sample_parts();
    let code = container(&[(b"RDAT", rdat(&parts))]);
    let library = reflect::library_reflection(&code, ShaderStage::Compute)
        .expect("valid library reflection")
        .expect("rdat chunk present");
    assert_eq!(library.functions.len(), 2);
    assert_eq!(library.subobjects.len(), 4);
    assert_eq!(library.reflection.bindings.len(), 5);
}

#[test]
fn reports_missing_rdat_chunk() {
    let code = container(&[(b"SHEX", vec![0u8; 8])]);
    assert_eq!(reflect::reflection(&code).expect("no error"), None);
    assert!(
        reflect::parse_runtime_data(&code)
            .expect("no error")
            .is_none()
    );
    assert!(
        reflect::library_reflection(&code, ShaderStage::Compute)
            .expect("no error")
            .is_none()
    );
}

#[test]
fn rejects_malformed_runtime_data() {
    assert!(rdat::parse(&[]).is_err());
    assert!(rdat::parse(&[0u8; 7]).is_err());
    let mut bad_version = vec![0u8; 8];
    bad_version[..4].copy_from_slice(&1u32.to_le_bytes());
    assert!(rdat::parse(&bad_version).is_err());
    let truncated_string = {
        let mut parts = Vec::new();
        parts.push((1u32, b"name".to_vec()));
        let mut resource = resource_record(0, 2, 0, 0, 0, 0, 0, 0);
        let resources = table(&[std::mem::take(&mut resource)]);
        parts.push((3u32, resources));
        rdat(&parts)
    };
    assert!(rdat::parse(&truncated_string).is_err());
    let out_of_bounds = {
        let mut resource = resource_record(0, 2, 0, 0, 0, 0, 500, 0);
        let resources = table(&[std::mem::take(&mut resource)]);
        rdat(&[(1u32, b"a\0".to_vec()), (3u32, resources)])
    };
    assert!(rdat::parse(&out_of_bounds).is_err());
    let small_stride = {
        let mut body = Vec::new();
        body.extend_from_slice(&1u32.to_le_bytes());
        body.extend_from_slice(&8u32.to_le_bytes());
        body.extend_from_slice(&[0u8; 8]);
        rdat(&[(3u32, body)])
    };
    assert!(rdat::parse(&small_stride).is_err());
}

#[test]
fn parses_root_signature_subobject_bytes() {
    let mut strings = Strings::new();
    let name = strings.push("root");
    let raw = vec![1u8, 2, 3, 4, 5, 6];
    let mut record = Vec::new();
    record.extend_from_slice(&1u32.to_le_bytes());
    record.extend_from_slice(&name.to_le_bytes());
    record.extend_from_slice(&0u32.to_le_bytes());
    record.extend_from_slice(&(raw.len() as u32).to_le_bytes());
    let subobjects = table(&[record]);
    let data = rdat::parse(&rdat(&[
        (1, strings.data.clone()),
        (5, raw.clone()),
        (6, subobjects),
    ]))
    .expect("valid rdat");
    assert_eq!(data.subobjects.len(), 1);
    assert_eq!(data.subobjects[0].kind, SubobjectKind::GlobalRootSignature);
    assert_eq!(
        data.subobjects[0].payload,
        SubobjectPayload::RootSignature { data: raw }
    );
}

#[test]
fn tolerates_unknown_subobject_kinds() {
    let mut strings = Strings::new();
    let name = strings.push("custom");
    let mut record = Vec::new();
    record.extend_from_slice(&99u32.to_le_bytes());
    record.extend_from_slice(&name.to_le_bytes());
    record.extend_from_slice(&0u32.to_le_bytes());
    let subobjects = table(&[record]);
    let data =
        rdat::parse(&rdat(&[(1, strings.data.clone()), (6, subobjects)])).expect("valid rdat");
    assert_eq!(data.subobjects.len(), 1);
    assert_eq!(data.subobjects[0].kind, SubobjectKind::Unknown(99));
    assert_eq!(data.subobjects[0].payload, SubobjectPayload::Unknown);
}

#[test]
fn parses_real_dxc_library_output() {
    let code = std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/data/lib_closesthit.dxil"
    ))
    .expect("real dxil sample");
    let library = reflect::library_reflection(&code, ShaderStage::Compute)
        .expect("parseable rdat")
        .expect("real dxc output carries rdat");
    let names: Vec<&str> = library
        .reflection
        .bindings
        .iter()
        .map(|binding| binding.name.as_str())
        .collect();
    assert!(names.contains(&"g_texture"), "bindings: {names:?}");
    assert!(names.contains(&"g_sampler"), "bindings: {names:?}");
    assert!(names.contains(&"Constants"), "bindings: {names:?}");
    let texture = library
        .reflection
        .bindings
        .iter()
        .find(|binding| binding.name == "g_texture")
        .expect("texture binding");
    assert_eq!(texture.register, 3);
    assert!(matches!(texture.kind, BindingKind::SampledImage { .. }));
    let constants = library
        .reflection
        .bindings
        .iter()
        .find(|binding| binding.name == "Constants")
        .expect("constant buffer binding");
    assert_eq!(constants.kind, BindingKind::UniformBuffer);
    let entries: Vec<&str> = library
        .functions
        .iter()
        .map(|function| function.unmangled_name.as_str())
        .collect();
    assert!(entries.contains(&"myClosestHit"), "functions: {entries:?}");
    let hit = library
        .functions
        .iter()
        .find(|function| function.unmangled_name == "myClosestHit")
        .expect("closest hit function");
    assert_eq!(hit.shader_kind, 10);
}

#[test]
fn reflects_stage_from_program_header() {
    let (parts, _) = sample_parts();
    for (kind, expected) in [
        (0u32, ShaderStage::Fragment),
        (1, ShaderStage::Vertex),
        (5, ShaderStage::Compute),
        (13, ShaderStage::Mesh),
        (14, ShaderStage::Task),
    ] {
        let mut dxil_part = Vec::new();
        dxil_part.extend_from_slice(&((kind << 16) | 6 << 4).to_le_bytes());
        dxil_part.extend_from_slice(&[0u8; 12]);
        let code = container(&[(b"DXIL", dxil_part), (b"RDAT", rdat(&parts))]);
        let reflection = reflect::reflection(&code)
            .expect("valid reflection")
            .expect("rdat chunk present");
        assert_eq!(reflection.stage, expected, "kind {kind}");
    }
}
