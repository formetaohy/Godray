use std::path::Path;

use lampas_shader::direct3d::{
    library_reflection_with_debug, reflection, reflection_with_pdb, reflection_with_search_path,
};
use lampas_shader::dxil::pdb;
use lampas_shader::layout::{LayoutOrigin, LayoutType};
use lampas_shader::reflect::ShaderStage;
use lampas_shader::{ScalarKind, ScalarType};

const DXIL: &[u8] = include_bytes!("fixtures/debug_cbuffer.dxil");
const PDB: &[u8] = include_bytes!("fixtures/debug_cbuffer_stripped.pdb");

fn scalar(kind: ScalarKind, width: u32) -> ScalarType {
    ScalarType { kind, width }
}

#[test]
fn external_pdb_restores_declared_cbuffer_layout_for_stripped_dxil() {
    assert_eq!(
        pdb::debug_path(DXIL).as_deref(),
        Some("debug_cbuffer_stripped.pdb")
    );
    assert!(pdb::debug_container(PDB).is_some());

    let restored = reflection_with_pdb(DXIL, ShaderStage::Fragment, PDB)
        .expect("pdb reflection parses")
        .expect("reflection is present");
    assert_eq!(restored.stage, ShaderStage::Fragment);
    let binding = restored
        .bindings
        .iter()
        .find(|binding| {
            binding.kind == lampas_shader::BindingKind::UniformBuffer && binding.register == 0
        })
        .expect("constant buffer binding");
    assert_eq!(binding.name, "Frame");
    assert_eq!(binding.space, 1);
    let buffer = restored
        .constant_buffers
        .iter()
        .find(|buffer| buffer.register == 0 && buffer.space == 1)
        .expect("constant buffer layout");
    assert_eq!(buffer.name, "Frame");
    let LayoutType::Struct {
        name,
        members,
        size,
    } = &buffer.layout
    else {
        panic!("expected struct layout");
    };
    assert_eq!(name, "Frame");
    assert_eq!(*size, 96);
    assert_eq!(members.len(), 4);
    assert_eq!(members[0].name, "world");
    assert_eq!(members[0].offset, 0);
    assert_eq!(members[0].origin, LayoutOrigin::Declared);
    assert_eq!(
        members[0].ty,
        LayoutType::Matrix {
            scalar: scalar(ScalarKind::Float, 32),
            rows: 4,
            columns: 4,
            stride: 16,
            row_major: false,
        }
    );
    assert_eq!(members[1].name, "offset");
    assert_eq!(members[1].offset, 64);
    assert_eq!(
        members[1].ty,
        LayoutType::Vector {
            scalar: scalar(ScalarKind::Float, 32),
            count: 4,
        }
    );
    assert_eq!(members[2].name, "color");
    assert_eq!(members[2].offset, 80);
    assert_eq!(
        members[2].ty,
        LayoutType::Vector {
            scalar: scalar(ScalarKind::Float, 32),
            count: 3,
        }
    );
    assert_eq!(members[3].name, "mode");
    assert_eq!(members[3].offset, 92);
    assert_eq!(
        members[3].ty,
        LayoutType::Scalar(scalar(ScalarKind::SignedInt, 32))
    );
}

#[test]
fn debug_search_path_resolves_container_pdb_relative_to_capture() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let restored = reflection_with_search_path(DXIL, ShaderStage::Fragment, Some(&root))
        .expect("search reflection parses")
        .expect("reflection is present");
    let buffer = restored
        .constant_buffers
        .iter()
        .find(|buffer| buffer.register == 0)
        .expect("constant buffer layout");
    assert_eq!(buffer.name, "Frame");
    assert!(
        buffer
            .layout
            .members()
            .iter()
            .any(|member| member.name == "world")
    );
}

const LIBRARY: &[u8] = include_bytes!("fixtures/stripped_library.dxil");
const LIBRARY_PDB: &[u8] = include_bytes!("fixtures/stripped_library.pdb");
const NODE_LIBRARY: &[u8] = include_bytes!("fixtures/stripped_node_library.dxil");
const NODE_LIBRARY_PDB: &[u8] = include_bytes!("fixtures/stripped_node_library.pdb");

#[test]
fn stripped_dxil_libraries_restore_declared_layouts_from_sidecar_pdb() {
    assert_eq!(
        pdb::debug_path(LIBRARY).as_deref(),
        Some("stripped_library.pdb")
    );
    assert_eq!(
        pdb::debug_path(NODE_LIBRARY).as_deref(),
        Some("stripped_node_library.pdb")
    );
    let files = [("stripped_library.pdb", LIBRARY_PDB)];
    let library = library_reflection_with_debug(LIBRARY, ShaderStage::RayGeneration, &files, &[])
        .expect("library reflection parses")
        .expect("library reflection is present");
    let buffer = &library.reflection.constant_buffers[0];
    assert_eq!(buffer.name, "Frame");
    assert_eq!(
        buffer
            .layout
            .members()
            .iter()
            .map(|member| (member.name.as_str(), member.origin))
            .collect::<Vec<_>>(),
        [
            ("world", LayoutOrigin::Declared),
            ("uv", LayoutOrigin::Declared)
        ]
    );
    assert_eq!(library.functions[0].unmangled_name, "main");
    assert_eq!(library.functions[0].shader_kind, 7);

    let files = [("stripped_node_library.pdb", NODE_LIBRARY_PDB)];
    let library = library_reflection_with_debug(NODE_LIBRARY, ShaderStage::Node, &files, &[])
        .expect("node library reflection parses")
        .expect("node library reflection is present");
    let buffer = &library.reflection.constant_buffers[0];
    assert_eq!(buffer.name, "Frame");
    assert_eq!(
        buffer
            .layout
            .members()
            .iter()
            .map(|member| (member.name.as_str(), member.origin))
            .collect::<Vec<_>>(),
        [
            ("scale", LayoutOrigin::Declared),
            ("offset", LayoutOrigin::Declared)
        ]
    );
    assert_eq!(library.functions[0].unmangled_name, "main");
    assert_eq!(library.functions[0].shader_kind, 15);
}

#[test]
fn stripped_dxil_without_pdb_keeps_inferred_reflection() {
    let base = reflection(DXIL, ShaderStage::Fragment)
        .expect("base reflection parses")
        .expect("reflection is present");
    let buffer = base
        .constant_buffers
        .iter()
        .find(|buffer| buffer.register == 0)
        .expect("constant buffer layout");
    assert_eq!(buffer.name, "Frame");
    let members = buffer.layout.members();
    assert_eq!(members[0].name, "member0");
    assert_eq!(members[0].origin, LayoutOrigin::Inferred);
}
