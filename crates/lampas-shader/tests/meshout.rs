use lampas_shader::meshout::{
    DEFAULT_SPEC_ID, MESH_COUNTS_OFFSET, MESH_HEADER_BYTES, TASK_COUNTS_OFFSET, TASK_PAYLOAD_OFFSET,
};
use lampas_shader::rewrite::load_module;
use lampas_shader::{
    Error, InstrumentConfig, LeafKind, MeshBuiltIn, ScalarKind, ScalarType, instrument,
};
use rspirv::dr::Operand;
use rspirv::spirv::{
    AddressingModel, BuiltIn, Capability, Decoration, ExecutionMode, ExecutionModel, Op,
};

const HEADER: [u32; 5] = [0x0723_0203, 0x0001_0000, 0, 100, 0];
const MESH_EXT: u32 = 5365;
const TASK_EXT: u32 = 5364;
const STORAGE_OUTPUT: u32 = 3;
const STORAGE_TASK_PAYLOAD: u32 = 5402;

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

fn module(model: u32, interface: &[u32]) -> Vec<u32> {
    let mut words = HEADER.to_vec();
    words.extend(inst(Op::Capability, &[Capability::Shader as u32]));
    words.extend(inst(Op::MemoryModel, &[0, 1]));
    let mut entry = vec![model, 1];
    entry.extend(pack_name("main"));
    entry.extend_from_slice(interface);
    words.extend(inst(Op::EntryPoint, &entry));
    words
}

fn name_instruction(target: u32, name: &str) -> Vec<u32> {
    let mut operands = vec![target];
    operands.extend(pack_name(name));
    inst(Op::Name, &operands)
}

fn add_mesh_modes(words: &mut Vec<u32>, max_vertices: u32, max_primitives: u32) {
    words.extend(inst(
        Op::ExecutionMode,
        &[1, ExecutionMode::OutputTrianglesEXT as u32],
    ));
    words.extend(inst(
        Op::ExecutionMode,
        &[1, ExecutionMode::OutputVertices as u32, max_vertices],
    ));
    words.extend(inst(
        Op::ExecutionMode,
        &[1, ExecutionMode::OutputPrimitivesEXT as u32, max_primitives],
    ));
    words.extend(inst(
        Op::ExecutionMode,
        &[1, ExecutionMode::LocalSize as u32, 32, 1, 1],
    ));
}

#[test]
fn instrument_rejects_invalid_modules_and_incompatible_configurations() {
    let compute = module(ExecutionModel::GLCompute as u32, &[]);
    assert!(matches!(
        instrument(&compute, &InstrumentConfig::default()),
        Err(Error::NoStageEntry {
            stage: "mesh or task"
        })
    ));

    let missing_modes = module(MESH_EXT, &[]);
    assert!(matches!(
        instrument(&missing_modes, &InstrumentConfig::default()),
        Err(Error::NoExecutionMode {
            mode: "OutputTrianglesEXT/OutputLinesEXT/OutputPoints"
        })
    ));

    let mut existing_spec = module(MESH_EXT, &[]);
    add_mesh_modes(&mut existing_spec, 3, 1);
    existing_spec.extend(inst(Op::TypeVoid, &[2]));
    existing_spec.extend(inst(Op::TypeInt, &[3, 32, 0]));
    existing_spec.extend(inst(Op::SpecConstant, &[3, 4, 1]));
    existing_spec.extend(inst(Op::TypeFunction, &[5, 2]));
    existing_spec.extend(inst(
        Op::Decorate,
        &[4, Decoration::SpecId as u32, DEFAULT_SPEC_ID],
    ));
    existing_spec.extend(inst(Op::Function, &[2, 1, 0, 5]));
    existing_spec.extend(inst(Op::Label, &[6]));
    existing_spec.extend(inst(Op::Return, &[]));
    existing_spec.extend(inst(Op::FunctionEnd, &[]));
    let conflict = InstrumentConfig {
        spec_id: Some(DEFAULT_SPEC_ID),
        ..InstrumentConfig::default()
    };
    assert!(matches!(
        instrument(&existing_spec, &conflict),
        Err(Error::SpecIdConflict { spec_id }) if spec_id == DEFAULT_SPEC_ID
    ));
    let incremented = instrument(&existing_spec, &InstrumentConfig::default()).unwrap();
    assert_eq!(
        incremented.mesh_output.unwrap().spec_id,
        DEFAULT_SPEC_ID + 1
    );

    let mut escaping = module(MESH_EXT, &[8]);
    add_mesh_modes(&mut escaping, 3, 1);
    escaping.extend(inst(Op::TypeVoid, &[2]));
    escaping.extend(inst(Op::TypeInt, &[3, 32, 0]));
    escaping.extend(inst(Op::TypeFloat, &[4, 32]));
    escaping.extend(inst(Op::Constant, &[3, 5, 3]));
    escaping.extend(inst(Op::TypeArray, &[6, 4, 5]));
    escaping.extend(inst(Op::TypePointer, &[7, STORAGE_OUTPUT, 6]));
    escaping.extend(inst(Op::Variable, &[7, 8, STORAGE_OUTPUT]));
    escaping.extend(inst(Op::TypePointer, &[9, STORAGE_OUTPUT, 4]));
    escaping.extend(inst(Op::Constant, &[3, 10, 0]));
    escaping.extend(inst(Op::TypeFunction, &[11, 2]));
    escaping.extend(inst(Op::Decorate, &[8, Decoration::Location as u32, 0]));
    escaping.extend(inst(Op::Function, &[2, 1, 0, 11]));
    escaping.extend(inst(Op::Label, &[12]));
    escaping.extend(inst(Op::PtrAccessChain, &[9, 13, 8, 10]));
    escaping.extend(inst(Op::Return, &[]));
    escaping.extend(inst(Op::FunctionEnd, &[]));
    assert!(matches!(
        instrument(&escaping, &InstrumentConfig::default()),
        Err(Error::UnmirrorableStore { variable: 8 })
    ));
}

fn assert_instrumented_module(spirv: &[u32], spec_id: u32) {
    let loaded = load_module(spirv).unwrap();
    let capabilities: Vec<Capability> = loaded
        .capabilities
        .iter()
        .filter_map(|instruction| match instruction.operands.first() {
            Some(Operand::Capability(capability)) => Some(*capability),
            _ => None,
        })
        .collect();
    assert!(capabilities.contains(&Capability::PhysicalStorageBufferAddresses));
    assert!(capabilities.contains(&Capability::Int64));
    assert!(loaded.extensions.iter().any(|instruction| {
        matches!(
            instruction.operands.first(),
            Some(Operand::LiteralString(extension)) if extension == "SPV_KHR_physical_storage_buffer"
        )
    }));
    let addressing =
        loaded
            .memory_model
            .as_ref()
            .and_then(|instruction| match instruction.operands.first() {
                Some(Operand::AddressingModel(model)) => Some(*model),
                _ => None,
            });
    assert_eq!(addressing, Some(AddressingModel::PhysicalStorageBuffer64));
    assert!(loaded.annotations.iter().any(|instruction| {
        instruction.class.opcode == Op::Decorate
            && matches!(
                instruction.operands.as_slice(),
                [
                    Operand::IdRef(_),
                    Operand::Decoration(Decoration::SpecId),
                    Operand::LiteralBit32(value)
                ] if *value == spec_id
            )
    }));
}

#[test]
fn instrument_rewrites_mesh_output_and_assigns_aligned_slot_layout() {
    let mut words = module(MESH_EXT, &[11, 14, 18]);
    words.extend(name_instruction(11, "vertex"));
    words.extend(name_instruction(14, "indices"));
    words.extend(name_instruction(18, "primitive"));
    add_mesh_modes(&mut words, 3, 1);
    words.extend(inst(Op::TypeVoid, &[2]));
    words.extend(inst(Op::TypeInt, &[3, 32, 0]));
    words.extend(inst(Op::TypeFloat, &[4, 32]));
    words.extend(inst(Op::TypeVector, &[5, 4, 4]));
    words.extend(inst(Op::TypeVector, &[6, 4, 2]));
    words.extend(inst(Op::TypeStruct, &[7, 5, 6]));
    words.extend(inst(Op::Constant, &[3, 8, 3]));
    words.extend(inst(Op::TypeArray, &[9, 7, 8]));
    words.extend(inst(Op::TypePointer, &[10, STORAGE_OUTPUT, 9]));
    words.extend(inst(Op::Variable, &[10, 11, STORAGE_OUTPUT]));
    words.extend(inst(Op::TypeArray, &[12, 3, 8]));
    words.extend(inst(Op::TypePointer, &[13, STORAGE_OUTPUT, 12]));
    words.extend(inst(Op::Variable, &[13, 14, STORAGE_OUTPUT]));
    words.extend(inst(Op::Constant, &[3, 15, 1]));
    words.extend(inst(Op::TypeArray, &[16, 3, 15]));
    words.extend(inst(Op::TypePointer, &[17, STORAGE_OUTPUT, 16]));
    words.extend(inst(Op::Variable, &[17, 18, STORAGE_OUTPUT]));
    words.extend(inst(Op::TypeFunction, &[19, 2]));
    words.extend(inst(Op::Decorate, &[11, Decoration::Location as u32, 0]));
    words.extend(inst(
        Op::Decorate,
        &[
            14,
            Decoration::BuiltIn as u32,
            BuiltIn::PrimitiveTriangleIndicesEXT as u32,
        ],
    ));
    words.extend(inst(Op::Decorate, &[18, Decoration::Location as u32, 1]));
    words.extend(inst(Op::Decorate, &[18, Decoration::Flat as u32]));
    words.extend(inst(
        Op::Decorate,
        &[18, Decoration::PerPrimitiveEXT as u32],
    ));
    words.extend(inst(Op::Function, &[2, 1, 0, 19]));
    words.extend(inst(Op::Label, &[20]));
    words.extend(inst(Op::SetMeshOutputsEXT, &[8, 15]));
    words.extend(inst(Op::Return, &[]));
    words.extend(inst(Op::FunctionEnd, &[]));

    let instrumented = instrument(&words, &InstrumentConfig::default()).unwrap();
    assert!(instrumented.task_output.is_none());
    let layout = instrumented.mesh_output.unwrap();
    assert_eq!(layout.spec_id, DEFAULT_SPEC_ID);
    assert_eq!(layout.counts_offset, MESH_COUNTS_OFFSET);
    assert_eq!(layout.indices_offset, MESH_HEADER_BYTES);
    assert_eq!(layout.indices_bytes, 16);
    assert_eq!(layout.vertex_data_offset, 48);
    assert_eq!(layout.primitive_data_offset, 144);
    assert_eq!(layout.indices_per_primitive, 3);
    assert_eq!(layout.max_vertices, 3);
    assert_eq!(layout.max_primitives, 1);
    assert_eq!(layout.meshlet_stride, 148);

    assert_eq!(layout.index_slot.as_ref().unwrap().variable, 14);
    let index_slot = layout.index_slot.unwrap();
    assert_eq!(index_slot.name, "indices");
    assert_eq!(
        index_slot.built_in,
        Some(MeshBuiltIn::PrimitiveTriangleIndices)
    );
    assert_eq!(index_slot.offset, 32);
    assert_eq!(index_slot.stride, 4);
    assert_eq!(index_slot.array_length, 3);
    assert_eq!(
        index_slot.leaf,
        vec![lampas_shader::OutputLeaf {
            path: vec![],
            offset: 0,
            kind: LeafKind::Scalar(ScalarType {
                kind: ScalarKind::UnsignedInt,
                width: 32
            }),
            member_built_in: None,
        }]
    );

    assert_eq!(layout.vertex_slot.len(), 1);
    let vertex = &layout.vertex_slot[0];
    assert_eq!(vertex.variable, 11);
    assert_eq!(vertex.name, "vertex");
    assert_eq!(vertex.location, Some(0));
    assert_eq!(vertex.offset, 48);
    assert_eq!(vertex.stride, 32);
    assert_eq!(vertex.array_length, 3);
    assert_eq!(vertex.leaf.len(), 2);
    assert_eq!(vertex.leaf[0].path, vec![0]);
    assert_eq!(vertex.leaf[0].offset, 0);
    assert_eq!(
        vertex.leaf[0].kind,
        LeafKind::Vector {
            scalar: ScalarType {
                kind: ScalarKind::Float,
                width: 32
            },
            count: 4
        }
    );
    assert_eq!(vertex.leaf[1].path, vec![1]);
    assert_eq!(vertex.leaf[1].offset, 16);
    assert_eq!(
        vertex.leaf[1].kind,
        LeafKind::Vector {
            scalar: ScalarType {
                kind: ScalarKind::Float,
                width: 32
            },
            count: 2
        }
    );

    assert_eq!(layout.primitive_slot.len(), 1);
    let primitive = &layout.primitive_slot[0];
    assert_eq!(primitive.variable, 18);
    assert_eq!(primitive.name, "primitive");
    assert_eq!(primitive.location, Some(1));
    assert!(primitive.flat);
    assert_eq!(primitive.offset, 144);
    assert_eq!(primitive.stride, 4);
    assert_eq!(primitive.array_length, 1);
    assert_eq!(
        primitive.leaf[0].kind,
        LeafKind::Scalar(ScalarType {
            kind: ScalarKind::UnsignedInt,
            width: 32
        })
    );

    assert_instrumented_module(&instrumented.spirv, layout.spec_id);
}

fn contains_words(haystack: &[u32], needle: &[u32]) -> bool {
    haystack
        .windows(needle.len())
        .any(|window| window == needle)
}

#[test]
fn instrument_preserves_new_spirv_metadata_and_instructions() {
    let mut words = HEADER.to_vec();
    words.extend(inst(Op::Capability, &[Capability::Shader as u32]));
    words.extend(inst(Op::Capability, &[5453]));
    words.extend(inst(Op::MemoryModel, &[0, 1]));
    let mut entry = vec![MESH_EXT, 1];
    entry.extend(pack_name("main"));
    words.extend(inst(Op::EntryPoint, &entry));
    add_mesh_modes(&mut words, 3, 1);
    words.extend(inst(Op::ExecutionMode, &[1, 5452]));
    words.extend(inst(Op::Decorate, &[1, 5440]));
    words.extend(inst(Op::TypeVoid, &[2]));
    words.extend(inst(Op::TypeInt, &[3, 32, 0]));
    words.extend(inst(Op::TypeFloat, &[4, 32]));
    words.extend(inst(Op::Constant, &[3, 8, 3]));
    words.extend(inst(Op::Constant, &[3, 9, 1]));
    words.extend(inst(Op::TypeFunction, &[5, 2]));
    words.extend(inst(Op::Function, &[2, 1, 0, 5]));
    words.extend(inst(Op::Label, &[7]));
    let unknown = {
        let mut raw = vec![(5u32 << 16) | 5453];
        raw.extend_from_slice(&[4, 6, 3, 3]);
        raw
    };
    let unknown_no_result = {
        let mut raw = vec![(5u32 << 16) | 5454];
        raw.extend_from_slice(&[3, 3, 3, 3]);
        raw
    };
    words.extend_from_slice(&unknown);
    words.extend_from_slice(&unknown_no_result);
    words.extend(inst(Op::SetMeshOutputsEXT, &[8, 9]));
    words.extend(inst(Op::Return, &[]));
    words.extend(inst(Op::FunctionEnd, &[]));
    let instrumented = instrument(&words, &InstrumentConfig::default()).unwrap();
    assert!(contains_words(&instrumented.spirv, &unknown));
    assert!(contains_words(&instrumented.spirv, &unknown_no_result));
    assert!(contains_words(
        &instrumented.spirv,
        &inst(Op::Capability, &[5453])
    ));
    assert!(contains_words(
        &instrumented.spirv,
        &inst(Op::ExecutionMode, &[1, 5452])
    ));
    assert!(contains_words(
        &instrumented.spirv,
        &inst(Op::Decorate, &[1, 5440])
    ));
    assert!(
        instrumented
            .spirv
            .windows(5)
            .any(|window| window == unknown.as_slice())
    );
    let reflected = lampas_shader::Reflection::parse(&instrumented.spirv).unwrap();
    assert_eq!(reflected.entry_points.len(), 1);
}

#[test]
fn instrument_rewrites_task_module_and_assigns_payload_layout() {
    let mut words = module(TASK_EXT, &[9]);
    words.extend(inst(
        Op::ExecutionMode,
        &[1, ExecutionMode::LocalSize as u32, 8, 2, 1],
    ));
    words.extend(inst(Op::TypeVoid, &[2]));
    words.extend(inst(Op::TypeInt, &[3, 32, 0]));
    words.extend(inst(Op::TypeFloat, &[4, 32]));
    words.extend(inst(Op::TypeVector, &[5, 4, 3]));
    words.extend(inst(Op::TypeStruct, &[6, 5, 3]));
    words.extend(inst(Op::TypePointer, &[7, STORAGE_TASK_PAYLOAD, 6]));
    words.extend(inst(Op::Variable, &[7, 9, STORAGE_TASK_PAYLOAD]));
    words.extend(inst(Op::Constant, &[3, 10, 1]));
    words.extend(inst(Op::TypeFunction, &[11, 2]));
    words.extend(inst(Op::Function, &[2, 1, 0, 11]));
    words.extend(inst(Op::Label, &[12]));
    words.extend(inst(Op::EmitMeshTasksEXT, &[10, 10, 10, 9]));
    words.extend(inst(Op::FunctionEnd, &[]));

    let instrumented = instrument(&words, &InstrumentConfig::default()).unwrap();
    assert!(instrumented.mesh_output.is_none());
    let layout = instrumented.task_output.unwrap();
    assert_eq!(layout.spec_id, DEFAULT_SPEC_ID);
    assert_eq!(layout.counts_offset, TASK_COUNTS_OFFSET);
    assert_eq!(layout.payload_offset, TASK_PAYLOAD_OFFSET);
    assert_eq!(layout.payload_bytes, 16);
    assert_eq!(layout.slot_stride, 48);
    assert_eq!(layout.payload_leaf.len(), 2);
    assert_eq!(layout.payload_leaf[0].path, vec![0]);
    assert_eq!(layout.payload_leaf[0].offset, 0);
    assert_eq!(
        layout.payload_leaf[0].kind,
        LeafKind::Vector {
            scalar: ScalarType {
                kind: ScalarKind::Float,
                width: 32
            },
            count: 3
        }
    );
    assert_eq!(layout.payload_leaf[1].path, vec![1]);
    assert_eq!(layout.payload_leaf[1].offset, 12);
    assert_eq!(
        layout.payload_leaf[1].kind,
        LeafKind::Scalar(ScalarType {
            kind: ScalarKind::UnsignedInt,
            width: 32
        })
    );

    assert_instrumented_module(&instrumented.spirv, layout.spec_id);
}
