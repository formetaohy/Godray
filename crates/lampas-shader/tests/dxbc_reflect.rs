use lampas_shader::direct3d::reflection_with_pdb;
use lampas_shader::dxbc::reflect::{parse_rdef, reflection};
use lampas_shader::reflect::ShaderStage;
use lampas_shader::{BindingKind, LayoutOrigin, LayoutType, ScalarKind, ScalarType};

struct Rdef {
    data: Vec<u8>,
}

impl Rdef {
    fn new() -> Self {
        Self {
            data: vec![0u8; 60],
        }
    }

    fn put_u32(&mut self, offset: usize, value: u32) {
        if self.data.len() < offset + 4 {
            self.data.resize(offset + 4, 0);
        }
        self.data[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
    }

    fn push_u32(&mut self, value: u32) -> usize {
        let offset = self.data.len();
        self.put_u32(offset, value);
        offset
    }

    fn align4(&mut self) {
        while !self.data.len().is_multiple_of(4) {
            self.data.push(0);
        }
    }

    fn string(&mut self, text: &str) -> u32 {
        let offset = self.data.len();
        let mut bytes = text.as_bytes().to_vec();
        bytes.push(0);
        self.data.extend_from_slice(&bytes);
        offset as u32
    }

    fn type_record(
        &mut self,
        class: u16,
        var_type: u16,
        rows: u16,
        columns: u16,
        elements: u16,
        name_offset: u32,
    ) -> u32 {
        let offset = self.data.len();
        self.push_u32(u32::from(class) | (u32::from(var_type) << 16));
        self.push_u32(u32::from(rows) | (u32::from(columns) << 16));
        self.push_u32(u32::from(elements));
        self.push_u32(0);
        for _ in 0..4 {
            self.push_u32(0);
        }
        self.push_u32(name_offset);
        offset as u32
    }
}

fn build_rdef() -> Vec<u8> {
    let mut rdef = Rdef::new();
    rdef.put_u32(0, 1);
    rdef.put_u32(8, 2);
    rdef.put_u32(16, 0xfffe_0500);
    rdef.data[28..32].copy_from_slice(b"RD11");
    rdef.put_u32(36, 24);
    rdef.put_u32(40, 32);
    rdef.put_u32(44, 40);
    rdef.put_u32(48, 36);
    rdef.put_u32(52, 12);
    let factor = rdef.string("factor");
    let color = rdef.string("color");
    let values = rdef.string("values");
    let float_name = rdef.string("float");
    let float3_name = rdef.string("float3");
    let params_name = rdef.string("Params");
    let tex_name = rdef.string("tex");
    rdef.align4();

    let bind_offset = rdef.data.len();
    rdef.put_u32(12, bind_offset as u32);
    let bindings = [(params_name, 0u32, 0u32), (tex_name, 2u32, 2u32)];
    for (name, input_type, register) in bindings {
        rdef.push_u32(name);
        rdef.push_u32(input_type);
        rdef.push_u32(0);
        rdef.push_u32(0);
        rdef.push_u32(0);
        rdef.push_u32(register);
        rdef.push_u32(1);
        rdef.push_u32(0);
    }

    let cb_offset = rdef.data.len();
    rdef.put_u32(4, cb_offset as u32);
    let variables_offset = cb_offset + 24;
    rdef.push_u32(params_name);
    rdef.push_u32(3);
    rdef.push_u32(variables_offset as u32);
    rdef.push_u32(80);
    rdef.push_u32(0);
    rdef.push_u32(0);

    let mut type_slots = Vec::new();
    for (name, start) in [(factor, 0u32), (color, 16u32), (values, 32u32)] {
        rdef.push_u32(name);
        rdef.push_u32(start);
        rdef.push_u32(0);
        rdef.push_u32(2);
        let slot = rdef.data.len();
        rdef.push_u32(0);
        type_slots.push(slot);
        for _ in 0..5 {
            rdef.push_u32(0);
        }
    }

    let scalar_float = rdef.type_record(0, 3, 1, 1, 0, float_name);
    let vector_float3 = rdef.type_record(1, 3, 1, 3, 0, float3_name);
    let array_float3 = rdef.type_record(0, 3, 1, 1, 3, float_name);
    for (slot, type_offset) in
        type_slots
            .into_iter()
            .zip([scalar_float, vector_float3, array_float3])
    {
        rdef.put_u32(slot, type_offset);
    }
    rdef.align4();
    rdef.data
}

fn dxbc_with_rdef(rdef: &[u8]) -> Vec<u8> {
    let chunk_offset = 32 + 4;
    let mut code = vec![0u8; chunk_offset + 8 + rdef.len()];
    code[..4].copy_from_slice(b"DXBC");
    code[28..32].copy_from_slice(&1u32.to_le_bytes());
    code[32..36].copy_from_slice(&(chunk_offset as u32).to_le_bytes());
    code[chunk_offset..chunk_offset + 4].copy_from_slice(b"RDEF");
    code[chunk_offset + 4..chunk_offset + 8].copy_from_slice(&(rdef.len() as u32).to_le_bytes());
    code[chunk_offset + 8..].copy_from_slice(rdef);
    code
}

#[test]
fn synthetic_rdef_is_parsed_with_layouts_and_bindings() {
    let rdef = build_rdef();
    let parsed = parse_rdef(&rdef).unwrap();
    assert_eq!(parsed.stage, ShaderStage::Vertex);
    assert_eq!(parsed.bindings.len(), 2);
    assert_eq!(parsed.bindings[0].name, "Params");
    assert_eq!(parsed.bindings[0].kind, BindingKind::UniformBuffer);
    assert_eq!(parsed.bindings[0].register, 0);
    assert_eq!(parsed.bindings[0].space, 0);
    assert_eq!(parsed.bindings[1].name, "tex");
    assert_eq!(
        parsed.bindings[1].kind,
        BindingKind::SampledImage {
            depth: false,
            arrayed: false,
            multisampled: false,
            combined: false,
        }
    );
    assert_eq!(parsed.bindings[1].register, 2);

    assert_eq!(parsed.constant_buffers.len(), 1);
    let buffer = &parsed.constant_buffers[0];
    assert_eq!(buffer.name, "Params");
    assert_eq!(buffer.register, 0);
    assert_eq!(buffer.layout.size(), 80);
    let members = buffer.layout.members();
    assert_eq!(members.len(), 3);
    assert_eq!(members[0].name, "factor");
    assert_eq!(members[0].offset, 0);
    assert_eq!(
        members[0].ty,
        LayoutType::Scalar(ScalarType {
            kind: ScalarKind::Float,
            width: 32,
        })
    );
    assert_eq!(members[1].name, "color");
    assert_eq!(members[1].offset, 16);
    assert_eq!(
        members[1].ty,
        LayoutType::Vector {
            scalar: ScalarType {
                kind: ScalarKind::Float,
                width: 32,
            },
            count: 3,
        }
    );
    assert_eq!(members[2].name, "values");
    assert_eq!(members[2].offset, 32);
    assert_eq!(
        members[2].ty,
        LayoutType::Array {
            element: Box::new(LayoutType::Scalar(ScalarType {
                kind: ScalarKind::Float,
                width: 32,
            })),
            length: Some(3),
            stride: 16,
        }
    );

    let container = dxbc_with_rdef(&rdef);
    let from_container = reflection(&container).unwrap().unwrap();
    assert_eq!(from_container, parsed);
}

fn dxbc_with_shader_tokens(tokens: &[u32]) -> Vec<u8> {
    let mut program = Vec::new();
    for token in tokens {
        program.extend_from_slice(&token.to_le_bytes());
    }
    let header_size = 32 + 4;
    let total = header_size + 8 + program.len();
    let mut code = Vec::with_capacity(total);
    code.extend_from_slice(b"DXBC");
    code.extend_from_slice(&[0u8; 16]);
    code.extend_from_slice(&1u32.to_le_bytes());
    code.extend_from_slice(&(total as u32).to_le_bytes());
    code.extend_from_slice(&1u32.to_le_bytes());
    code.extend_from_slice(&(header_size as u32).to_le_bytes());
    code.extend_from_slice(b"SHEX");
    code.extend_from_slice(&(program.len() as u32).to_le_bytes());
    code.extend_from_slice(&program);
    code
}

const STRIPPED_CBUFFER: &[u8] = include_bytes!("fixtures/stripped_cbuffer_vs.cso");

#[test]
fn stripped_dxbc_infers_scalar_vector_and_array_constant_layout() {
    let reflection = reflection(STRIPPED_CBUFFER)
        .unwrap()
        .expect("recovered reflection is present");
    assert_eq!(reflection.stage, ShaderStage::Vertex);
    let uniform = reflection
        .bindings
        .iter()
        .find(|binding| binding.kind == BindingKind::UniformBuffer)
        .expect("constant buffer binding");
    assert_eq!(uniform.name, "cb2");
    assert_eq!(uniform.register, 2);
    let buffer = &reflection.constant_buffers[0];
    assert_eq!(buffer.name, "cb2");
    assert_eq!(buffer.layout.size(), 9 * 16);
    let members = buffer.layout.members();
    assert_eq!(members.len(), 4);
    assert_eq!(members[0].name, "cb2[0]");
    assert_eq!(members[0].offset, 0);
    assert_eq!(members[0].origin, LayoutOrigin::Inferred);
    assert_eq!(
        members[0].ty,
        LayoutType::Vector {
            scalar: ScalarType {
                kind: ScalarKind::Float,
                width: 32,
            },
            count: 4,
        }
    );
    let matrix = &members[1];
    assert_eq!(matrix.name, "cb2[1]");
    assert_eq!(matrix.offset, 16);
    assert_eq!(matrix.origin, LayoutOrigin::Inferred);
    assert_eq!(
        matrix.ty,
        LayoutType::Matrix {
            scalar: ScalarType {
                kind: ScalarKind::Float,
                width: 32,
            },
            rows: 4,
            columns: 4,
            stride: 16,
            row_major: false,
        }
    );
    let array = &members[2];
    assert_eq!(array.name, "cb2[5]");
    assert_eq!(array.offset, 80);
    assert_eq!(
        array.ty,
        LayoutType::Array {
            element: Box::new(LayoutType::Scalar(ScalarType {
                kind: ScalarKind::Float,
                width: 32,
            })),
            length: Some(4),
            stride: 16,
        }
    );
    let packed = &members[3];
    assert_eq!(packed.name, "cb2[8].z");
    assert_eq!(packed.offset, 8 * 16 + 8);
    assert_eq!(
        packed.ty,
        LayoutType::Scalar(ScalarType {
            kind: ScalarKind::Float,
            width: 32,
        })
    );
}

#[test]
fn stripped_dxbc_infers_integer_kinds_and_matrix_from_usage() {
    let mut tokens = vec![0x0001_0040, 0, (4u32 << 24) | 89, 0x0020_8e46, 2, 9];
    let mut emit = |opcode: u32, operands: &[u32]| {
        tokens.push(((operands.len() as u32 + 1) << 24) | opcode);
        tokens.extend_from_slice(operands);
    };
    let temp_dest = [0x0010_0012, 0];
    let cb_scalar = |component: u32, slot: u32| [0x0020_800a | (component << 4), 2, slot];
    emit(
        30,
        &[temp_dest.as_slice(), &cb_scalar(0, 0), &[0x0000_4001, 1]].concat(),
    );
    emit(
        79,
        &[temp_dest.as_slice(), &cb_scalar(1, 0), &[0x0000_4001, 0]].concat(),
    );
    emit(27, &[temp_dest.as_slice(), &cb_scalar(2, 0)].concat());
    let vector_dest = [0x0010_00f2, 1];
    for slot in 1..=4u32 {
        let vector_cb = [0x0020_8e46, 2, slot];
        emit(
            0,
            &[vector_dest.as_slice(), &vector_cb, &vector_cb].concat(),
        );
    }
    emit(62, &[]);
    tokens[1] = tokens.len() as u32;
    let code = dxbc_with_shader_tokens(&tokens);
    let reflection = reflection(&code)
        .unwrap()
        .expect("recovered reflection is present");
    let buffer = &reflection.constant_buffers[0];
    let members = buffer.layout.members();
    assert_eq!(members.len(), 4);
    assert_eq!(members[0].name, "cb2[0]");
    assert_eq!(members[0].offset, 0);
    assert_eq!(members[0].origin, LayoutOrigin::Inferred);
    assert_eq!(
        members[0].ty,
        LayoutType::Scalar(ScalarType {
            kind: ScalarKind::SignedInt,
            width: 32,
        })
    );
    assert_eq!(members[1].name, "cb2[0].y");
    assert_eq!(members[1].offset, 4);
    assert_eq!(
        members[1].ty,
        LayoutType::Scalar(ScalarType {
            kind: ScalarKind::UnsignedInt,
            width: 32,
        })
    );
    assert_eq!(members[2].name, "cb2[0].z");
    assert_eq!(members[2].offset, 8);
    assert_eq!(
        members[2].ty,
        LayoutType::Scalar(ScalarType {
            kind: ScalarKind::Float,
            width: 32,
        })
    );
    assert_eq!(members[3].name, "cb2[1]");
    assert_eq!(members[3].offset, 16);
    assert_eq!(
        members[3].ty,
        LayoutType::Matrix {
            scalar: ScalarType {
                kind: ScalarKind::Float,
                width: 32,
            },
            rows: 4,
            columns: 4,
            stride: 16,
            row_major: false,
        }
    );
}

#[test]
fn stripped_dxbc_recovers_bindings_and_constant_layout_from_declarations() {
    let tokens = [
        0x0001_0040,
        17,
        (4u32 << 24) | 89,
        0x0020_8e46,
        1,
        5,
        (4u32 << 24) | (3 << 11) | 88,
        0x0010_7000,
        2,
        0x0000_5555,
        (3u32 << 24) | 90,
        0x0010_6000,
        0,
        (6u32 << 24) | 54,
        0x0010_00f2,
        0,
        0x0020_8e46,
        1,
        2,
    ];
    let code = dxbc_with_shader_tokens(&tokens);
    let reflection = reflection(&code)
        .unwrap()
        .expect("recovered reflection is present");
    assert_eq!(reflection.stage, ShaderStage::Vertex);
    let uniform = reflection
        .bindings
        .iter()
        .find(|binding| binding.kind == BindingKind::UniformBuffer)
        .expect("constant buffer binding");
    assert_eq!(uniform.name, "cb1");
    assert_eq!(uniform.register, 1);
    let texture = reflection
        .bindings
        .iter()
        .find(|binding| matches!(binding.kind, BindingKind::SampledImage { .. }))
        .expect("sampled image binding");
    assert_eq!(texture.name, "t2");
    assert_eq!(texture.register, 2);
    assert!(
        reflection
            .bindings
            .iter()
            .any(|binding| binding.kind == BindingKind::Sampler { comparison: false })
    );
    assert_eq!(reflection.constant_buffers.len(), 1);
    let buffer = &reflection.constant_buffers[0];
    assert_eq!(buffer.name, "cb1");
    assert_eq!(buffer.layout.size(), 80);
    let members = buffer.layout.members();
    assert_eq!(members.len(), 1);
    assert_eq!(members[0].name, "cb1[2]");
    assert_eq!(members[0].offset, 32);
    assert_eq!(
        members[0].ty,
        LayoutType::Vector {
            scalar: ScalarType {
                kind: ScalarKind::Float,
                width: 32,
            },
            count: 4,
        }
    );
}

const PROBE_CODE: &[u8] = include_bytes!("fixtures/dxbc_stripped_probe.cso");
const PROBE_PDB: &[u8] = include_bytes!("fixtures/dxbc_stripped_probe.pdb");
const BRANCH_CODE: &[u8] = include_bytes!("fixtures/dxbc_branch_probe.cso");
const BRANCH_PDB: &[u8] = include_bytes!("fixtures/dxbc_branch_probe.pdb");

#[test]
fn real_stripped_shader_infers_bounded_dynamic_array_and_trailing_member() {
    let inferred = reflection(PROBE_CODE)
        .unwrap()
        .expect("inferred reflection");
    let declared = reflection_with_pdb(PROBE_CODE, ShaderStage::Fragment, PROBE_PDB)
        .unwrap()
        .expect("declared reflection");
    let buffer = &inferred.constant_buffers[0];
    let members = buffer.layout.members();
    let world = members
        .iter()
        .find(|member| member.offset == 48)
        .expect("world matrix");
    let declared_world = declared.constant_buffers[0]
        .layout
        .members()
        .iter()
        .find(|member| member.name == "world")
        .expect("declared world");
    assert_eq!(world.ty, declared_world.ty);
    let values = members
        .iter()
        .find(|member| member.offset == 128)
        .expect("values array");
    let declared_values = declared.constant_buffers[0]
        .layout
        .members()
        .iter()
        .find(|member| member.name == "values")
        .expect("declared values");
    assert_eq!(values.ty, declared_values.ty);
    let basis = inferred.constant_buffers[0]
        .layout
        .members()
        .iter()
        .find(|member| member.offset == 0)
        .expect("leading row-major matrix");
    let declared_basis = declared.constant_buffers[0]
        .layout
        .members()
        .iter()
        .find(|member| member.name == "basis")
        .expect("declared basis");
    assert_eq!(basis.ty, declared_basis.ty);
    let marker = members
        .iter()
        .find(|member| member.offset == 192)
        .expect("trailing marker");
    let declared_marker = declared.constant_buffers[0]
        .layout
        .members()
        .iter()
        .find(|member| member.name == "marker")
        .expect("declared marker");
    assert_eq!(marker.ty, declared_marker.ty);
}

const STRUCTURED_CODE: &[u8] = include_bytes!("fixtures/structured_cs51.cso");

#[test]
fn dxbc_structured_buffer_bindings_carry_element_layouts() {
    let parsed = reflection(STRUCTURED_CODE)
        .unwrap()
        .expect("structured shader reflection");
    let binding = parsed
        .bindings
        .iter()
        .find(|binding| binding.name == "particles")
        .expect("particles binding");
    assert_eq!(binding.kind, BindingKind::StorageBuffer { read_only: true });
    assert_eq!((binding.register, binding.space), (0, 1));
    let layout = binding.layout.as_ref().expect("particles element layout");
    let LayoutType::Struct {
        name,
        members,
        size,
    } = layout
    else {
        panic!("expected particle struct layout, got {layout:?}");
    };
    assert_eq!(name, "Particle");
    assert_eq!(*size, 28);
    assert_eq!(members.len(), 4);
    assert_eq!((members[0].name.as_str(), members[0].offset), ("pos", 0));
    assert_eq!(members[0].ty.size(), 12);
    assert_eq!((members[1].name.as_str(), members[1].offset), ("age", 12));
    assert_eq!((members[2].name.as_str(), members[2].offset), ("flags", 16));
    assert_eq!(
        members[2].ty,
        LayoutType::Scalar(ScalarType {
            kind: ScalarKind::UnsignedInt,
            width: 32,
        })
    );
    assert_eq!(
        (members[3].name.as_str(), members[3].offset),
        ("weights", 20)
    );
    assert_eq!(
        members[3].ty,
        LayoutType::Array {
            element: Box::new(LayoutType::Scalar(ScalarType {
                kind: ScalarKind::UnsignedInt,
                width: 32,
            })),
            length: Some(2),
            stride: 4,
        }
    );
    let results = parsed
        .bindings
        .iter()
        .find(|binding| binding.name == "results")
        .expect("results binding");
    assert_eq!(
        results.kind,
        BindingKind::StorageBuffer { read_only: false }
    );
    assert_eq!(results.layout.as_ref().map(LayoutType::size), Some(28));
    let counts = parsed
        .bindings
        .iter()
        .find(|binding| binding.name == "counts")
        .expect("counts binding");
    assert_eq!(counts.layout.as_ref().map(LayoutType::size), Some(4));
    assert!(
        parsed.constant_buffers.is_empty(),
        "structured buffer bind info must not appear as constant buffers"
    );
}

const MATRIX_PROBE: &[u8] = include_bytes!("fixtures/dxbc_matrix_probe.cso");
const MATRIX_PROBE_PDB: &[u8] = include_bytes!("fixtures/dxbc_matrix_probe.pdb");

#[test]
fn real_stripped_shader_infers_matrix_orientation_and_unused_columns() {
    let inferred = reflection(MATRIX_PROBE)
        .unwrap()
        .expect("inferred reflection");
    let declared = reflection_with_pdb(MATRIX_PROBE, ShaderStage::Fragment, MATRIX_PROBE_PDB)
        .unwrap()
        .expect("declared reflection");
    let inferred = inferred.constant_buffers[0].layout.members();
    let declared = declared.constant_buffers[0].layout.members();
    assert_eq!(inferred.len(), declared.len());
    for (member, expected) in inferred.iter().zip(declared) {
        assert_eq!(member.offset, expected.offset);
        assert_eq!(member.ty, expected.ty, "{}", expected.name);
    }
}

const FLOW_CODE: &[u8] = include_bytes!("fixtures/dxbc_flow_probe.cso");
const FLOW_PDB: &[u8] = include_bytes!("fixtures/dxbc_flow_probe.pdb");

#[test]
fn real_stripped_loops_branches_and_partial_matrix_match_declared_layout() {
    let inferred = reflection(FLOW_CODE).unwrap().expect("inferred reflection");
    let declared = reflection_with_pdb(FLOW_CODE, ShaderStage::Fragment, FLOW_PDB)
        .unwrap()
        .expect("declared reflection");
    let inferred = inferred.constant_buffers[0].layout.members();
    let declared = declared.constant_buffers[0].layout.members();
    assert_eq!(inferred.len(), declared.len());
    for (member, expected) in inferred.iter().zip(declared) {
        assert_eq!(member.offset, expected.offset, "{}", expected.name);
        assert_eq!(member.ty, expected.ty, "{}", expected.name);
    }
}

#[test]
fn real_stripped_branch_merges_temp_types_across_paths() {
    let inferred = reflection(BRANCH_CODE)
        .unwrap()
        .expect("inferred reflection");
    let declared = reflection_with_pdb(BRANCH_CODE, ShaderStage::Fragment, BRANCH_PDB)
        .unwrap()
        .expect("declared reflection");
    let members = inferred.constant_buffers[0].layout.members();
    let declared_members = declared.constant_buffers[0].layout.members();
    assert_eq!(members.len(), 3);
    for (member, expected) in members.iter().zip(declared_members) {
        assert_eq!(member.offset, expected.offset);
        assert_eq!(member.ty, expected.ty);
        assert_eq!(
            member.ty,
            LayoutType::Scalar(ScalarType {
                kind: ScalarKind::SignedInt,
                width: 32,
            })
        );
    }
}
