use lampas_shader::access::{self, Binding, BindingClass};
use lampas_shader::dxil::access_trace;
use lampas_shader::dxil::{counts, linalg, reflect, trace};
use lampas_shader::reflect::ShaderStage;
use lampas_shader::trace::{Invocation, TraceStage};

const DXIL: &[u8] = include_bytes!("fixtures/linalg_cs610.dxil");
const IR: &str = include_str!("fixtures/linalg_cs610.ll");

#[test]
fn linalg_type_names_and_intrinsics_are_classified() {
    let ty = linalg::parse_type_name("%dx.types.LinAlgMatrixC9M16N16U2S1").expect("type name");
    assert_eq!(ty.component, 9);
    assert_eq!((ty.rows, ty.columns), (16, 16));
    assert_eq!((ty.usage, ty.scope), (2, 1));
    assert_eq!(ty.component_name(), "f32");
    assert_eq!(ty.usage_name(), "accumulator");
    assert_eq!(ty.scope_name(), "wave");
    assert!(linalg::is_write_intrinsic("linAlgMatrixStoreToDescriptor"));
    assert!(linalg::is_write_intrinsic(
        "linAlgVectorAccumulateToDescriptor"
    ));
    assert!(!linalg::is_write_intrinsic(
        "linAlgMatrixLoadFromDescriptor"
    ));
}

#[test]
fn linalg_dxil_reflects_matrices_and_descriptor_bindings() {
    let (_, metadata) = reflect::dxil_metadata(DXIL)
        .expect("metadata parses")
        .expect("DXIL metadata present");
    assert_eq!(metadata.shader_model, "cs");
    assert_eq!(metadata.shader_model_version, (6, 10));
    assert_eq!(metadata.linalg_matrices.len(), 3);
    assert_eq!(
        metadata.linalg_matrices[0],
        linalg::MatrixType {
            component: 9,
            rows: 16,
            columns: 16,
            usage: 0,
            scope: 1,
        }
    );
    assert_eq!(metadata.linalg_matrices[2].usage, 2);

    let reflection = reflect::reflection(DXIL)
        .expect("reflection parses")
        .expect("reflection present");
    assert_eq!(reflection.stage, ShaderStage::Compute);
    assert_eq!(reflection.bindings.len(), 2);
    let input = reflection
        .bindings
        .iter()
        .find(|binding| {
            binding.kind == lampas_shader::BindingKind::StorageBuffer { read_only: true }
        })
        .expect("input SRV binding");
    let output = reflection
        .bindings
        .iter()
        .find(|binding| {
            binding.kind == lampas_shader::BindingKind::StorageBuffer { read_only: false }
        })
        .expect("output UAV binding");
    assert_eq!(input.register, 0);
    assert_eq!(output.register, 0);
}

#[test]
fn linalg_static_and_dynamic_access_track_descriptor_reads_and_writes() {
    let access = access::dxil_ir(IR).expect("textual access parses");
    assert!(access.complete, "{access:?}");
    let input = Binding::new(BindingClass::ShaderResource, 0, 0);
    let output = Binding::new(BindingClass::UnorderedAccess, 0, 0);
    assert!(access.reads.contains(&input), "{access:?}");
    assert!(!access.writes.contains(&input), "{access:?}");
    assert!(access.writes.contains(&output), "{access:?}");
    assert!(access.reads.contains(&output), "{access:?}");

    let traced = access_trace::instrument(IR, TraceStage::Compute, 8, 0)
        .expect("LInAlg access trace instruments");
    assert_eq!(traced.sites, 5, "{}", traced.sites);
    assert!(!traced.unresolved);
    assert!(traced.ir.contains("dx.op.linAlgMatrixLoadFromDescriptor"));
    assert!(traced.ir.contains("dx.op.linAlgMatrixStoreToDescriptor"));
    assert!(
        traced
            .ir
            .contains("dx.op.linAlgMatrixAccumulateToDescriptor")
    );
    assert!(
        traced
            .ir
            .contains("dx.op.linAlgVectorAccumulateToDescriptor")
    );
}

#[test]
fn linalg_instruments_counts_and_value_trace() {
    let counted = counts::instrument(IR, 0).expect("LinAlg counts instrument");
    assert!(
        counted
            .plan
            .instructions
            .iter()
            .any(|instruction| instruction.text.contains("linAlgMatrixMultiply"))
    );
    assert!(counted.ir.contains("dx.op.linAlgMatrixStoreToDescriptor"));
    assert!(counted.ir.contains("dx.op.linAlgMatrixLoadFromDescriptor"));

    let traced = trace::instrument(IR, Invocation::Compute { x: 0, y: 0, z: 0 }, 8, 0)
        .expect("LinAlg value trace instruments");
    assert!(traced.ir.contains("dx.op.linAlgMatrixLoadFromDescriptor"));
    assert!(traced.ir.contains("dx.op.linAlgMatrixMultiply"));
    assert!(traced.ir.contains("dx.op.linAlgMatrixStoreToDescriptor"));
}
