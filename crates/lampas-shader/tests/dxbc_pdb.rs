use lampas_shader::BindingKind;
use lampas_shader::direct3d::{
    debug_line_table, debug_path, reflection, reflection_with_pdb, reflection_with_search_path,
};
use lampas_shader::dxbc::spdb::LineTable;
use lampas_shader::dxil::pdb;
use lampas_shader::layout::{LayoutOrigin, LayoutType};
use lampas_shader::reflect::ShaderStage;
use lampas_shader::trace::Invocation;
use lampas_shader::{ScalarKind, ScalarType};

const EMBEDDED: &[u8] = include_bytes!("fixtures/dxbc_debug_embedded.cso");
const STRIPPED: &[u8] = include_bytes!("fixtures/dxbc_debug_stripped.cso");
const PDB: &[u8] = include_bytes!("fixtures/dxbc_debug.pdb");
const FLOW: &[u8] = include_bytes!("fixtures/dxbc_flow_probe.cso");
const FLOW_PDB: &[u8] = include_bytes!("fixtures/dxbc_flow_probe.pdb");

fn scalar(kind: ScalarKind, width: u32) -> ScalarType {
    ScalarType { kind, width }
}

fn float32() -> ScalarType {
    scalar(ScalarKind::Float, 32)
}

fn assert_probe_reflection(reflection: &lampas_shader::dxbc::reflect::Reflection) {
    assert_eq!(reflection.stage, ShaderStage::Fragment);
    let sampler = reflection
        .bindings
        .iter()
        .find(|binding| binding.kind == BindingKind::Sampler { comparison: false })
        .expect("sampler binding");
    assert_eq!(sampler.name, "linearSampler");
    assert_eq!(sampler.register, 2);
    assert_eq!(sampler.space, 0);
    let texture = reflection
        .bindings
        .iter()
        .find(|binding| matches!(binding.kind, BindingKind::SampledImage { .. }))
        .expect("sampled image binding");
    assert_eq!(texture.name, "albedoTexture");
    assert_eq!(texture.register, 1);
    assert_eq!(texture.space, 0);

    let frame = reflection
        .constant_buffers
        .iter()
        .find(|buffer| buffer.space == 0 && buffer.register == 0)
        .expect("Frame constant buffer");
    assert_eq!(frame.name, "Frame");
    let LayoutType::Struct {
        name: layout_name,
        members,
        size,
    } = &frame.layout
    else {
        panic!("Frame layout is a struct");
    };
    assert_eq!(layout_name, "Frame");
    assert_eq!(*size, 272);
    let names: Vec<&str> = members.iter().map(|member| member.name.as_str()).collect();
    assert_eq!(
        names,
        [
            "world",
            "offset",
            "color",
            "mode",
            "accents",
            "projection",
            "basis",
            "packed"
        ]
    );
    assert!(
        members
            .iter()
            .all(|member| member.origin == LayoutOrigin::Declared)
    );
    assert_eq!(members[0].offset, 0);
    assert_eq!(
        members[0].ty,
        LayoutType::Matrix {
            scalar: float32(),
            rows: 4,
            columns: 4,
            stride: 16,
            row_major: false,
        }
    );
    assert_eq!(
        members[1].ty,
        LayoutType::Vector {
            scalar: float32(),
            count: 4,
        }
    );
    assert_eq!(
        members[2].ty,
        LayoutType::Vector {
            scalar: float32(),
            count: 3,
        }
    );
    assert_eq!(members[3].offset, 92);
    assert_eq!(
        members[3].ty,
        LayoutType::Scalar(scalar(ScalarKind::SignedInt, 32))
    );
    assert_eq!(members[4].offset, 96);
    assert_eq!(
        members[4].ty,
        LayoutType::Array {
            element: Box::new(LayoutType::Vector {
                scalar: float32(),
                count: 4,
            }),
            length: Some(2),
            stride: 16,
        }
    );
    assert_eq!(members[5].offset, 128);
    assert_eq!(
        members[5].ty,
        LayoutType::Matrix {
            scalar: float32(),
            rows: 2,
            columns: 3,
            stride: 16,
            row_major: false,
        }
    );
    assert_eq!(members[6].offset, 176);
    assert_eq!(
        members[6].ty,
        LayoutType::Matrix {
            scalar: float32(),
            rows: 3,
            columns: 2,
            stride: 16,
            row_major: true,
        }
    );
    let LayoutType::Struct {
        name: packed_name,
        members: packed_members,
        size: packed_size,
    } = &members[7].ty
    else {
        panic!("Packed layout is a struct");
    };
    assert_eq!(packed_name, "Packed");
    assert_eq!(*packed_size, 48);
    assert_eq!(
        packed_members
            .iter()
            .map(|member| (member.name.as_str(), member.offset, member.ty.clone()))
            .collect::<Vec<_>>(),
        [
            ("scale", 0, LayoutType::Scalar(float32())),
            (
                "direction",
                4,
                LayoutType::Vector {
                    scalar: float32(),
                    count: 2,
                }
            ),
            (
                "samples",
                16,
                LayoutType::Array {
                    element: Box::new(LayoutType::Scalar(float32())),
                    length: Some(2),
                    stride: 16,
                }
            ),
        ]
    );

    let extra = reflection
        .constant_buffers
        .iter()
        .find(|buffer| buffer.space == 1 && buffer.register == 2)
        .expect("Extra constant buffer");
    assert_eq!(extra.name, "Extra");
    let LayoutType::Struct {
        name: extra_name,
        members,
        size,
    } = &extra.layout
    else {
        panic!("Extra layout is a struct");
    };
    assert_eq!(extra_name, "Extra");
    assert_eq!(*size, 96);
    assert_eq!(
        members
            .iter()
            .map(|member| (member.name.as_str(), member.offset))
            .collect::<Vec<_>>(),
        [("tint", 0), ("count", 16), ("tail", 32), ("marker", 80)]
    );
    assert_eq!(
        members[2].ty,
        LayoutType::Array {
            element: Box::new(LayoutType::Scalar(float32())),
            length: Some(3),
            stride: 16,
        }
    );
    assert!(
        members
            .iter()
            .all(|member| member.origin == LayoutOrigin::Declared)
    );
    let uniform_names: Vec<&str> = reflection
        .bindings
        .iter()
        .filter(|binding| binding.kind == BindingKind::UniformBuffer)
        .map(|binding| binding.name.as_str())
        .collect();
    assert!(uniform_names.contains(&"Frame"), "{uniform_names:?}");
    assert!(uniform_names.contains(&"Extra"), "{uniform_names:?}");
}

#[test]
fn embedded_spdb_restores_declared_layout_without_rdef() {
    let restored = reflection(EMBEDDED, ShaderStage::Fragment)
        .expect("spdb reflection parses")
        .expect("reflection is present");
    assert_probe_reflection(&restored);
}

#[test]
fn external_pdb_restores_declared_layout_for_stripped_dxbc() {
    let restored = reflection_with_pdb(STRIPPED, ShaderStage::Fragment, PDB)
        .expect("pdb reflection parses")
        .expect("reflection is present");
    assert_probe_reflection(&restored);
}

#[test]
fn stripped_dxbc_loads_external_pdb_next_to_capture() {
    let name = pdb::debug_path(STRIPPED).expect("ILDN debug path");
    let root = std::env::temp_dir().join(format!("lampas-dxbc-pdb-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join(&name), PDB).unwrap();
    let restored = reflection_with_search_path(STRIPPED, ShaderStage::Fragment, Some(&root))
        .expect("search reflection parses")
        .expect("reflection is present");
    assert_probe_reflection(&restored);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn pdb_line_table_maps_program_offsets_source_and_language() {
    let table = LineTable::parse(PDB).expect("line table");
    assert_eq!(table.language(), Some("hlsl"));
    let source = table.source().expect("embedded source");
    assert!(source.contains("cbuffer Frame"), "{source}");
    assert!(source.contains("float4 main"), "{source}");
    let location = table.lookup(0xa8).expect("statement location");
    assert_eq!(location.line, 24);
    assert_eq!(location.column, 5);
    assert!(
        location
            .file
            .as_deref()
            .is_some_and(|file| file.ends_with("dxbc_debug_probe.hlsl"))
    );
    assert_eq!(table.lookup(0x1d0).expect("second line").line, 25);
    assert_eq!(table.lookup(0x28c).expect("third line").line, 26);
    assert!(table.lookup(0).is_none());
    assert_eq!(table.entries().len(), 25);
}

#[test]
fn embedded_spdb_and_external_pdb_resolve_line_tables() {
    let embedded = debug_line_table(EMBEDDED, &[], &[]).expect("embedded spdb lines");
    assert_eq!(embedded.language(), Some("hlsl"));
    assert!(
        embedded
            .source()
            .is_some_and(|source| source.contains("cbuffer Frame"))
    );
    assert_eq!(embedded.lookup(0xa8).expect("embedded location").line, 24);
    let name = debug_path(STRIPPED).expect("debug path");
    let external = debug_line_table(STRIPPED, &[(&name, PDB)], &[]).expect("external pdb lines");
    assert_eq!(external.lookup(0xa8).expect("external location").line, 24);
    assert!(
        external
            .source()
            .is_some_and(|source| source.contains("cbuffer Frame"))
    );
}

#[test]
fn dxbc_trace_points_use_external_pdb_source_lines() {
    let table = LineTable::parse(FLOW_PDB).expect("flow line table");
    let instrumented = lampas_shader::dxbc::trace::instrument_with_lines(
        FLOW,
        Invocation::Fragment { x: 0, y: 0 },
        8,
        Some(&table),
    )
    .expect("trace instrumentation");
    assert!(!instrumented.points.is_empty());
    let lines: Vec<u32> = instrumented
        .points
        .iter()
        .filter_map(|point| point.source.as_ref().map(|source| source.line))
        .collect();
    assert!(!lines.is_empty());
    assert!(
        lines.iter().all(|line| (8..=27).contains(line)),
        "{lines:?}"
    );
    assert!(lines.contains(&8), "{lines:?}");
    assert!(lines.contains(&27), "{lines:?}");
    for point in &instrumented.points {
        if let Some(source) = &point.source {
            assert!(
                source
                    .file
                    .as_deref()
                    .is_some_and(|file| file.ends_with("dxbc_flow_probe.hlsl")),
                "{source:?}"
            );
        }
    }
}

#[test]
fn dxbc_counts_plan_uses_external_pdb_source_lines() {
    let table = LineTable::parse(FLOW_PDB).expect("flow line table");
    let instrumented =
        lampas_shader::dxbc::counts::instrument_reserved_with_lines(FLOW, 0, Some(&table))
            .expect("count instrumentation");
    let lines: Vec<u32> = instrumented
        .plan
        .instructions
        .iter()
        .filter_map(|instruction| instruction.source.as_ref().map(|source| source.line))
        .collect();
    assert!(!lines.is_empty());
    assert!(
        lines.iter().all(|line| (8..=27).contains(line)),
        "{lines:?}"
    );
    for instruction in &instrumented.plan.instructions {
        if let Some(source) = &instruction.source {
            assert!(
                source
                    .file
                    .as_deref()
                    .is_some_and(|file| file.ends_with("dxbc_flow_probe.hlsl")),
                "{source:?}"
            );
        }
    }
}

#[test]
fn stripped_dxbc_without_pdb_keeps_inferred_reflection() {
    let base = reflection(STRIPPED, ShaderStage::Fragment)
        .expect("base reflection parses")
        .expect("reflection is present");
    let frame = base
        .constant_buffers
        .iter()
        .find(|buffer| buffer.register == 0 && buffer.space == 0)
        .expect("inferred constant buffer");
    assert!(
        frame
            .layout
            .members()
            .iter()
            .any(|member| member.origin == LayoutOrigin::Inferred)
    );
    let world = frame
        .layout
        .members()
        .iter()
        .find(|member| member.offset == 0)
        .expect("leading matrix");
    assert_eq!(
        world.ty,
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
    let offset = frame
        .layout
        .members()
        .iter()
        .find(|member| member.offset == 64)
        .expect("trailing vector");
    assert_eq!(
        offset.ty,
        LayoutType::Vector {
            scalar: ScalarType {
                kind: ScalarKind::Float,
                width: 32,
            },
            count: 4,
        }
    );
}
