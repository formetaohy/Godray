use lampas_shader::access::{self, Binding, BindingClass};
use lampas_shader::access_trace;
use lampas_shader::reflect::ShaderStage;
use lampas_shader::rewrite::load_module;
use lampas_shader::spirv_counts;
use lampas_shader::{BindingKind, Disassembly, Reflection};
use rspirv::spirv::{
    Capability, Decoration, Dim, ExecutionMode, ExecutionModel, ImageFormat, Op, StorageClass,
};

const HEADER: [u32; 5] = [0x0723_0203, 0x0001_0600, 0, 200, 0];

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

fn tile_image_module() -> Vec<u32> {
    let mut words = HEADER.to_vec();
    words.extend(inst(Op::Capability, &[Capability::Shader as u32]));
    words.extend(inst(
        Op::Capability,
        &[Capability::TileImageColorReadAccessEXT as u32],
    ));
    words.extend(inst(
        Op::Capability,
        &[Capability::TileImageDepthReadAccessEXT as u32],
    ));
    let mut extension = vec![];
    extension.extend(pack_name("SPV_EXT_shader_tile_image"));
    words.extend(inst(Op::Extension, &extension));
    words.extend(inst(Op::MemoryModel, &[0, 1]));
    let mut entry = vec![ExecutionModel::Fragment as u32, 1];
    entry.extend(pack_name("main"));
    entry.extend_from_slice(&[12, 16]);
    words.extend(inst(Op::EntryPoint, &entry));
    words.extend(inst(
        Op::ExecutionMode,
        &[1, ExecutionMode::OriginUpperLeft as u32],
    ));
    words.extend(inst(Op::Decorate, &[12, Decoration::Location as u32, 0]));
    words.extend(inst(Op::Decorate, &[16, Decoration::Location as u32, 0]));
    words.extend(inst(Op::TypeVoid, &[2]));
    words.extend(inst(Op::TypeFunction, &[3, 2]));
    words.extend(inst(Op::TypeFloat, &[4, 32]));
    words.extend(inst(Op::TypeVector, &[5, 4, 4]));
    words.extend(inst(
        Op::TypeImage,
        &[
            6,
            4,
            Dim::DimTileImageDataEXT as u32,
            0,
            0,
            0,
            2,
            ImageFormat::Unknown as u32,
        ],
    ));
    words.extend(inst(
        Op::TypePointer,
        &[7, StorageClass::TileImageEXT as u32, 6],
    ));
    words.extend(inst(
        Op::Variable,
        &[7, 12, StorageClass::TileImageEXT as u32],
    ));
    words.extend(inst(Op::TypePointer, &[8, StorageClass::Output as u32, 5]));
    words.extend(inst(Op::Variable, &[8, 16, StorageClass::Output as u32]));
    words.extend(inst(Op::Function, &[2, 1, 0, 3]));
    words.extend(inst(Op::Label, &[20]));
    words.extend(inst(Op::Load, &[6, 21, 12]));
    words.extend(inst(Op::ColorAttachmentReadEXT, &[5, 22, 21]));
    words.extend(inst(Op::DepthAttachmentReadEXT, &[4, 23]));
    words.extend(inst(Op::CompositeConstruct, &[5, 24, 23, 23, 23, 23]));
    words.extend(inst(Op::FAdd, &[5, 25, 22, 24]));
    words.extend(inst(Op::Store, &[16, 25]));
    words.extend(inst(Op::Return, &[]));
    words.extend(inst(Op::FunctionEnd, &[]));
    words
}

fn invocation_reorder_module() -> Vec<u32> {
    let mut words = HEADER.to_vec();
    words.extend(inst(Op::Capability, &[Capability::Shader as u32]));
    words.extend(inst(Op::Capability, &[Capability::RayTracingKHR as u32]));
    words.extend(inst(
        Op::Capability,
        &[Capability::ShaderInvocationReorderEXT as u32],
    ));
    for name in ["SPV_KHR_ray_tracing", "SPV_EXT_shader_invocation_reorder"] {
        let mut extension = vec![];
        extension.extend(pack_name(name));
        words.extend(inst(Op::Extension, &extension));
    }
    words.extend(inst(Op::MemoryModel, &[0, 1]));
    let mut entry = vec![ExecutionModel::RayGenerationKHR as u32, 1];
    entry.extend(pack_name("main"));
    entry.extend_from_slice(&[10, 20, 22, 30]);
    words.extend(inst(Op::EntryPoint, &entry));
    words.extend(inst(
        Op::Decorate,
        &[10, Decoration::DescriptorSet as u32, 0],
    ));
    words.extend(inst(Op::Decorate, &[10, Decoration::Binding as u32, 1]));
    words.extend(inst(Op::TypeVoid, &[2]));
    words.extend(inst(Op::TypeFunction, &[3, 2]));
    words.extend(inst(Op::TypeInt, &[4, 32, 0]));
    words.extend(inst(Op::TypeFloat, &[6, 32]));
    words.extend(inst(Op::TypeVector, &[7, 6, 3]));
    words.extend(inst(Op::TypeAccelerationStructureKHR, &[8]));
    words.extend(inst(
        Op::TypePointer,
        &[9, StorageClass::UniformConstant as u32, 8],
    ));
    words.extend(inst(
        Op::Variable,
        &[9, 10, StorageClass::UniformConstant as u32],
    ));
    words.extend(inst(
        Op::TypePointer,
        &[16, StorageClass::RayPayloadKHR as u32, 7],
    ));
    words.extend(inst(
        Op::Variable,
        &[16, 20, StorageClass::RayPayloadKHR as u32],
    ));
    words.extend(inst(Op::Constant, &[4, 11, 0]));
    words.extend(inst(Op::Constant, &[4, 12, 1]));
    words.extend(inst(Op::Constant, &[4, 13, 0xff]));
    words.extend(inst(Op::Constant, &[6, 14, 0]));
    words.extend(inst(Op::Constant, &[6, 15, 0x3f80_0000]));
    words.extend(inst(Op::ConstantComposite, &[7, 17, 14, 14, 14]));
    words.extend(inst(Op::ConstantComposite, &[7, 18, 14, 14, 15]));
    words.extend(inst(Op::TypeHitObjectEXT, &[19]));
    words.extend(inst(
        Op::TypePointer,
        &[21, StorageClass::Private as u32, 19],
    ));
    words.extend(inst(Op::Variable, &[21, 22, StorageClass::Private as u32]));
    words.extend(inst(Op::Function, &[2, 1, 0, 3]));
    words.extend(inst(Op::Label, &[40]));
    words.extend(inst(Op::HitObjectRecordEmptyEXT, &[22]));
    words.extend(inst(Op::Load, &[8, 41, 10]));
    words.extend(inst(
        Op::HitObjectTraceRayEXT,
        &[22, 41, 11, 13, 11, 11, 11, 17, 14, 18, 15, 20],
    ));
    words.extend(inst(
        Op::TraceRayKHR,
        &[41, 11, 13, 11, 11, 11, 17, 14, 18, 15, 20],
    ));
    words.extend(inst(Op::HitObjectGetWorldRayOriginEXT, &[7, 42, 22]));
    words.extend(inst(Op::Store, &[20, 42]));
    words.extend(inst(Op::Return, &[]));
    words.extend(inst(Op::FunctionEnd, &[]));
    words
}

#[test]
fn shader_tile_image_parses_reflects_and_preserves_access_reads() {
    let words = tile_image_module();
    let reflection = Reflection::parse(&words).expect("tile image module reflects");
    assert_eq!(reflection.entry_points.len(), 1);
    assert_eq!(reflection.entry_points[0].stage, ShaderStage::Fragment);
    assert!(reflection.bindings.is_empty());
    let disassembly = Disassembly::parse(&words).expect("tile image module disassembles");
    let text = disassembly.text();
    assert!(text.contains("OpColorAttachmentReadEXT"));
    assert!(text.contains("OpDepthAttachmentReadEXT"));
    assert!(text.contains("TileImageDataEXT"));
    let access = access::spirv(&words).expect("tile image access parses");
    assert!(access.complete);
    assert!(access.reads.is_empty());
    assert!(access.writes.is_empty());

    let counted = spirv_counts::instrument(&words, None).expect("tile image counts");
    let counted = load_module(&counted.spirv).expect("instrumented tile image parses");
    let counted_ops: Vec<Op> = counted
        .functions
        .iter()
        .flat_map(|function| &function.blocks)
        .flat_map(|block| &block.instructions)
        .map(|instruction| instruction.class.opcode)
        .collect();
    assert!(counted_ops.contains(&Op::ColorAttachmentReadEXT));
    assert!(counted_ops.contains(&Op::DepthAttachmentReadEXT));

    let traced = access_trace::instrument(&words, ShaderStage::Fragment, None, 8)
        .expect("tile image access trace instruments");
    assert_eq!(traced.sites, 0);
    let traced = load_module(&traced.spirv).expect("access traced tile image parses");
    let traced_ops: Vec<Op> = traced
        .functions
        .iter()
        .flat_map(|function| &function.blocks)
        .flat_map(|block| &block.instructions)
        .map(|instruction| instruction.class.opcode)
        .collect();
    assert!(traced_ops.contains(&Op::ColorAttachmentReadEXT));
    assert!(traced_ops.contains(&Op::DepthAttachmentReadEXT));
}

#[test]
fn invocation_reorder_reflects_and_tracks_traced_acceleration_reads() {
    let words = invocation_reorder_module();
    let reflection = Reflection::parse(&words).expect("invocation reorder module reflects");
    assert_eq!(reflection.entry_points.len(), 1);
    assert_eq!(reflection.entry_points[0].stage, ShaderStage::RayGeneration);
    assert_eq!(reflection.bindings.len(), 1);
    assert_eq!(
        reflection.bindings[0].kind,
        BindingKind::AccelerationStructure
    );
    assert_eq!(
        (reflection.bindings[0].group, reflection.bindings[0].binding),
        (0, 1)
    );

    let disassembly = Disassembly::parse(&words).expect("invocation reorder module disassembles");
    let text = disassembly.text();
    assert!(text.contains("OpHitObjectTraceRayEXT"));
    assert!(text.contains("OpTraceRayKHR"));
    assert!(text.contains("ShaderInvocationReorderEXT"));

    let key = Binding::new(BindingClass::ShaderResource, 0, 1);
    let access = access::spirv(&words).expect("invocation reorder access parses");
    assert!(access.complete);
    assert!(access.reads.contains(&key));
    assert!(!access.writes.contains(&key));

    let traced = access_trace::instrument(&words, ShaderStage::RayGeneration, None, 8)
        .expect("invocation reorder access trace instruments");
    assert_eq!(traced.sites, 2);
    let traced = load_module(&traced.spirv).expect("instrumented invocation reorder parses");
    let ops: Vec<Op> = traced
        .functions
        .iter()
        .flat_map(|function| &function.blocks)
        .flat_map(|block| &block.instructions)
        .map(|instruction| instruction.class.opcode)
        .collect();
    assert!(ops.contains(&Op::HitObjectTraceRayEXT));
    assert!(ops.contains(&Op::TraceRayKHR));
}
