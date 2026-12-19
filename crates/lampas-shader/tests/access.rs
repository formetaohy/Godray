use lampas_shader::access::{self, Binding, BindingClass};
use rspirv::spirv::{Capability, Decoration, ExecutionModel, Op, StorageClass};

const HEADER: [u32; 5] = [0x0723_0203, 0x0001_0000, 0, 100, 0];

fn inst(op: Op, operands: &[u32]) -> Vec<u32> {
    let mut words = vec![((operands.len() as u32 + 1) << 16) | op as u32];
    words.extend_from_slice(operands);
    words
}

fn pack_name(name: &str) -> Vec<u32> {
    let mut bytes = name.as_bytes().to_vec();
    bytes.push(0);
    bytes.resize(bytes.len().div_ceil(4) * 4, 0);
    bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|chunk| u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]))
        .collect()
}

fn spirv_module(store: bool) -> Vec<u32> {
    let mut words = HEADER.to_vec();
    words.extend(inst(Op::Capability, &[Capability::Shader as u32]));
    words.extend(inst(Op::MemoryModel, &[0, 1]));
    let mut entry = vec![ExecutionModel::GLCompute as u32, 7];
    entry.extend(pack_name("main"));
    entry.push(5);
    words.extend(inst(Op::EntryPoint, &entry));
    words.extend(inst(Op::ExecutionMode, &[7, 17, 1, 1, 1]));
    words.extend(inst(
        Op::Decorate,
        &[5, Decoration::DescriptorSet as u32, 0],
    ));
    words.extend(inst(Op::Decorate, &[5, Decoration::Binding as u32, 3]));
    words.extend(inst(Op::TypeVoid, &[1]));
    words.extend(inst(Op::TypeFunction, &[2, 1]));
    words.extend(inst(Op::TypeInt, &[3, 32, 0]));
    words.extend(inst(
        Op::TypePointer,
        &[4, StorageClass::StorageBuffer as u32, 3],
    ));
    words.extend(inst(
        Op::Variable,
        &[4, 5, StorageClass::StorageBuffer as u32],
    ));
    words.extend(inst(Op::Constant, &[3, 6, 0]));
    words.extend(inst(Op::Function, &[1, 7, 0, 2]));
    words.extend(inst(Op::Label, &[8]));
    words.extend(inst(Op::AccessChain, &[4, 9, 5, 6]));
    words.extend(inst(Op::Load, &[3, 10, 9]));
    if store {
        words.extend(inst(Op::Store, &[9, 10]));
    }
    words.extend(inst(Op::Return, &[]));
    words.extend(inst(Op::FunctionEnd, &[]));
    words
}

#[test]
fn spirv_access_distinguishes_read_only_and_written_storage_bindings() {
    let key = Binding::new(BindingClass::UnorderedAccess, 0, 3);
    let read_only = access::spirv(&spirv_module(false)).expect("read-only module parses");
    assert!(read_only.complete);
    assert!(read_only.reads.contains(&key));
    assert!(!read_only.writes.contains(&key));

    let written = access::spirv(&spirv_module(true)).expect("written module parses");
    assert!(written.complete);
    assert!(written.writes.contains(&key));
}

#[test]
fn dxbc_access_reports_written_and_read_unordered_access_registers() {
    let code = include_bytes!("fixtures/dxbc_uav_probe.cso");
    let result = access::dxbc(code).expect("dxbc parses");
    assert!(result.complete);
    assert!(
        result
            .writes
            .contains(&Binding::new(BindingClass::UnorderedAccess, 0, 0))
    );
    assert!(
        result
            .reads
            .contains(&Binding::new(BindingClass::UnorderedAccess, 0, 1))
    );
    assert!(
        !result
            .writes
            .contains(&Binding::new(BindingClass::UnorderedAccess, 0, 1))
    );
}

#[test]
fn dxbc_access_reports_constant_buffer_reads_and_roles() {
    let code = include_bytes!("fixtures/dxbc_flow_probe.cso");
    let result = access::dxbc(code).expect("dxbc parses");
    assert!(result.complete);
    let key = Binding::new(BindingClass::ConstantBuffer, 0, 0);
    assert!(result.reads.contains(&key));
    assert!(!result.writes.contains(&key));
    assert_eq!(
        result.access(BindingClass::ConstantBuffer, 0, 0),
        Some(lampas_shader::access::BindingAccess::from_bools(
            true, false
        ))
    );
    assert_eq!(
        result.access(BindingClass::ConstantBuffer, 0, 1),
        Some(lampas_shader::access::BindingAccess::from_bools(
            false, false
        ))
    );
}

#[test]
fn dxil_ir_access_tracks_handle_bindings_through_annotation() {
    let ir = r#"
define void @main() {
  %1 = call %dx.types.Handle @dx.op.createHandleFromBinding(i32 217, %dx.types.ResBind { i32 0, i32 0, i32 0, i8 1 }, i32 0, i1 false)
  %2 = call %dx.types.Handle @dx.op.annotateHandle(i32 216, %dx.types.Handle %1, %dx.types.ResourceProperties { i32 4107, i32 0 })
  %3 = call %dx.types.Handle @dx.op.createHandleFromBinding(i32 217, %dx.types.ResBind { i32 1, i32 1, i32 0, i8 1 }, i32 1, i1 false)
  %4 = call %dx.types.Handle @dx.op.annotateHandle(i32 216, %dx.types.Handle %3, %dx.types.ResourceProperties { i32 4107, i32 0 })
  call void @dx.op.rawBufferStore.f32(i32 140, %dx.types.Handle %2, i32 0, i32 0, float 0.0, float undef, float undef, float undef, i8 1, i32 4)
  %5 = call float @dx.op.rawBufferLoad.f32(i32 139, %dx.types.Handle %4, i32 0, i32 0, i8 1, i32 4)
  ret void
}
"#;
    let result = access::dxil_ir(ir).expect("dxil parses");
    assert!(result.complete);
    assert!(
        result
            .writes
            .contains(&Binding::new(BindingClass::UnorderedAccess, 0, 0))
    );
    assert!(
        result
            .reads
            .contains(&Binding::new(BindingClass::UnorderedAccess, 0, 1))
    );
    assert!(
        !result
            .writes
            .contains(&Binding::new(BindingClass::UnorderedAccess, 0, 1))
    );
}

#[test]
fn msl_access_ignores_read_only_use_of_writable_texture_and_buffer() {
    let source = r#"
#include <metal_stdlib>
using namespace metal;
kernel void shade(
    device float* output [[buffer(0)]],
    const device float* input [[buffer(1)]],
    constant float* params [[buffer(2)]],
    texture2d<float, access::read_write> image [[texture(0)]],
    texture2d<float, access::sample> sampled [[texture(1)]],
    uint gid [[thread_position_in_grid]])
{
    output[gid] = input[gid] + params[0] + image.read(gid) + sampled.read(gid);
}
"#;
    let result = access::msl(source, "shade", &Default::default()).expect("msl parses");
    assert!(result.complete);
    assert_eq!(
        result.writes,
        std::collections::BTreeSet::from([Binding::new(BindingClass::Buffer, 0, 0)])
    );
    for expected in [
        Binding::new(BindingClass::Buffer, 0, 1),
        Binding::new(BindingClass::Buffer, 0, 2),
        Binding::new(BindingClass::Texture, 0, 0),
        Binding::new(BindingClass::Texture, 0, 1),
    ] {
        assert!(result.reads.contains(&expected), "{expected:?}");
    }
}

#[test]
fn msl_access_tracks_texture_write_method() {
    let source = r#"
#include <metal_stdlib>
using namespace metal;
kernel void shade(texture2d<float, access::read_write> image [[texture(0)]], uint2 gid [[thread_position_in_grid]])
{
    image.write(float4(1.0), gid);
}
"#;
    let result = access::msl(source, "shade", &Default::default()).expect("msl parses");
    assert!(result.complete);
    assert!(
        result
            .writes
            .contains(&Binding::new(BindingClass::Texture, 0, 0))
    );
}

#[test]
fn air_access_tracks_buffer_argument_stores() {
    let bitcode = lampas_shader::metallib::fixture::air_kernel_bitcode();
    let module = lampas_shader::metallib::air::decode(&bitcode).expect("air decodes");
    let result = access::air(&module, "main").expect("air interface resolves");
    assert!(result.complete);
    assert!(
        result
            .writes
            .contains(&Binding::new(BindingClass::Buffer, 0, 0))
    );
    assert!(
        result
            .reads
            .contains(&Binding::new(BindingClass::Buffer, 0, 0))
    );

    let library = lampas_shader::metallib::fixture::library_with_bitcode(&[
        lampas_shader::metallib::fixture::FixtureFunctionBitcode {
            name: "main".to_owned(),
            program: 2,
            reflection: None,
            bitcode: Some(bitcode),
        },
    ]);
    let result = access::metallib(&library, "main").expect("metallib access resolves");
    assert!(
        result
            .writes
            .contains(&Binding::new(BindingClass::Buffer, 0, 0))
    );
}
