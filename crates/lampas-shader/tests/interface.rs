use lampas_shader::{
    Error, LeafKind, MeshBuiltIn, MeshInterface, OutputVariable, ScalarKind, ScalarType,
    SpecOverride, StructMember, Topology, TypeShape,
};
use rspirv::spirv::{Decoration, Op};

const HEADER: [u32; 5] = [0x0723_0203, 0x0001_0000, 0, 100, 0];
const MESH_EXT: u32 = 5365;
const TASK_EXT: u32 = 5364;
const MODE_LOCAL_SIZE: u32 = 17;
const MODE_OUTPUT_VERTICES: u32 = 26;
const MODE_OUTPUT_TRIANGLES_EXT: u32 = 5298;
const MODE_OUTPUT_LINES_EXT: u32 = 5269;
const MODE_OUTPUT_POINTS: u32 = 27;
const MODE_OUTPUT_PRIMITIVES_EXT: u32 = 5270;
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
    words.extend(inst(Op::Capability, &[1]));
    words.extend(inst(Op::MemoryModel, &[0, 1]));
    let mut entry = vec![model, 1];
    entry.extend(pack_name("main"));
    entry.extend_from_slice(interface);
    words.extend(inst(Op::EntryPoint, &entry));
    words
}

fn mesh_modes(words: &mut Vec<u32>, topology_mode: u32) {
    words.extend(inst(Op::ExecutionMode, &[1, topology_mode]));
    words.extend(inst(Op::ExecutionMode, &[1, MODE_OUTPUT_VERTICES, 64]));
    words.extend(inst(
        Op::ExecutionMode,
        &[1, MODE_OUTPUT_PRIMITIVES_EXT, 126],
    ));
    words.extend(inst(Op::ExecutionMode, &[1, MODE_LOCAL_SIZE, 32, 1, 1]));
}

fn name_instruction(target: u32, name: &str) -> Vec<u32> {
    let mut operands = vec![target];
    operands.extend(pack_name(name));
    inst(Op::Name, &operands)
}

fn analyze(words: &[u32]) -> Result<MeshInterface, Error> {
    MeshInterface::analyze(words, &SpecOverride::none())
}

#[test]
fn mesh_interface_analyzes_task_and_mesh_modules_with_required_modes() {
    assert!(SpecOverride::none().values.is_empty());
    let override_spec = SpecOverride::of(&[(3, 10), (7, 20), (3, 30)]);
    assert_eq!(override_spec.values.len(), 2);
    assert_eq!(override_spec.values.get(&3), Some(&30));
    assert_eq!(override_spec.values.get(&7), Some(&20));

    assert!(matches!(
        analyze(&module(5, &[])),
        Err(Error::NoStageEntry {
            stage: "mesh or task"
        })
    ));

    let mut words = module(MESH_EXT, &[]);
    words.extend(inst(Op::ExecutionMode, &[1, MODE_LOCAL_SIZE, 32, 1, 1]));
    assert!(matches!(
        analyze(&words),
        Err(Error::NoExecutionMode {
            mode: "OutputTrianglesEXT/OutputLinesEXT/OutputPoints"
        })
    ));

    let mut words = module(MESH_EXT, &[]);
    words.extend(inst(Op::ExecutionMode, &[1, MODE_OUTPUT_TRIANGLES_EXT]));
    assert!(matches!(
        analyze(&words),
        Err(Error::NoExecutionMode {
            mode: "OutputVertices"
        })
    ));

    let mut words = module(MESH_EXT, &[]);
    words.extend(inst(Op::ExecutionMode, &[1, MODE_OUTPUT_TRIANGLES_EXT]));
    words.extend(inst(Op::ExecutionMode, &[1, MODE_OUTPUT_VERTICES, 64]));
    assert!(matches!(
        analyze(&words),
        Err(Error::NoExecutionMode {
            mode: "OutputPrimitivesEXT"
        })
    ));

    for (mode, topology) in [
        (MODE_OUTPUT_TRIANGLES_EXT, Topology::Triangle),
        (MODE_OUTPUT_LINES_EXT, Topology::Line),
        (MODE_OUTPUT_POINTS, Topology::Point),
    ] {
        let mut words = module(MESH_EXT, &[]);
        mesh_modes(&mut words, mode);
        let interface = analyze(&words).unwrap();
        assert!(!interface.task);
        assert_eq!(interface.topology, Some(topology));
        assert_eq!(interface.max_vertices, 64);
        assert_eq!(interface.max_primitives, 126);
        assert_eq!(interface.local_size, [32, 1, 1]);
        assert!(interface.output.is_empty());
        assert!(interface.payload.is_none());
    }

    let mut task = module(TASK_EXT, &[]);
    task.extend(inst(Op::ExecutionMode, &[1, MODE_LOCAL_SIZE, 8, 2, 1]));
    let interface = analyze(&task).unwrap();
    assert!(interface.task);
    assert_eq!(interface.topology, None);
    assert_eq!(interface.max_vertices, 0);
    assert_eq!(interface.max_primitives, 0);
    assert_eq!(interface.local_size, [8, 2, 1]);
    assert!(interface.output.is_empty());
    assert!(interface.payload.is_none());
}

#[test]
fn mesh_interface_reads_output_variables_payload_and_spec_overrides() {
    let mut words = module(MESH_EXT, &[7, 10, 14]);
    words.extend(name_instruction(7, "positions"));
    words.extend(name_instruction(10, "indices"));
    words.extend(name_instruction(14, "primitive"));
    mesh_modes(&mut words, MODE_OUTPUT_TRIANGLES_EXT);
    words.extend(inst(Op::TypeInt, &[2, 32, 0]));
    words.extend(inst(Op::TypeFloat, &[3, 32]));
    words.extend(inst(Op::Constant, &[2, 4, 3]));
    words.extend(inst(Op::TypeArray, &[5, 3, 4]));
    words.extend(inst(Op::TypePointer, &[6, STORAGE_OUTPUT, 5]));
    words.extend(inst(Op::Variable, &[6, 7, STORAGE_OUTPUT]));
    words.extend(inst(Op::TypeArray, &[8, 2, 4]));
    words.extend(inst(Op::TypePointer, &[9, STORAGE_OUTPUT, 8]));
    words.extend(inst(Op::Variable, &[9, 10, STORAGE_OUTPUT]));
    words.extend(inst(Op::Constant, &[2, 11, 1]));
    words.extend(inst(Op::TypeArray, &[12, 3, 11]));
    words.extend(inst(Op::TypePointer, &[13, STORAGE_OUTPUT, 12]));
    words.extend(inst(Op::Variable, &[13, 14, STORAGE_OUTPUT]));
    words.extend(inst(Op::Decorate, &[7, Decoration::Location as u32, 0]));
    words.extend(inst(
        Op::Decorate,
        &[
            10,
            Decoration::BuiltIn as u32,
            rspirv::spirv::BuiltIn::PrimitiveTriangleIndicesEXT as u32,
        ],
    ));
    words.extend(inst(Op::Decorate, &[14, Decoration::Location as u32, 1]));
    words.extend(inst(Op::Decorate, &[14, Decoration::Flat as u32]));
    words.extend(inst(
        Op::Decorate,
        &[14, Decoration::PerPrimitiveEXT as u32],
    ));

    let interface = analyze(&words).unwrap();
    assert_eq!(interface.output.len(), 3);
    let positions = &interface.output[0];
    assert_eq!(positions.id, 7);
    assert_eq!(positions.name, "positions");
    assert_eq!(positions.location, Some(0));
    assert_eq!(positions.component, None);
    assert_eq!(positions.built_in, None);
    assert!(!positions.flat);
    assert!(!positions.per_primitive);
    assert_eq!(positions.array_length, 3);
    assert_eq!(positions.element_type, 3);
    assert_eq!(positions.array_type, 5);
    assert_eq!(positions.element_stride, 4);
    assert_eq!(
        positions.element,
        TypeShape::Scalar(ScalarType {
            kind: ScalarKind::Float,
            width: 32,
        })
    );
    assert!(!positions.indices());

    let indices = &interface.output[1];
    assert_eq!(indices.id, 10);
    assert_eq!(
        indices.built_in,
        Some(MeshBuiltIn::PrimitiveTriangleIndices)
    );
    assert!(indices.indices());
    assert_eq!(indices.array_length, 3);
    assert_eq!(indices.element_stride, 4);

    let primitive = &interface.output[2];
    assert_eq!(primitive.id, 14);
    assert_eq!(primitive.name, "primitive");
    assert_eq!(primitive.location, Some(1));
    assert!(primitive.flat);
    assert!(primitive.per_primitive);
    assert_eq!(primitive.array_length, 1);
    assert!(!primitive.indices());

    let mut words = module(MESH_EXT, &[7]);
    mesh_modes(&mut words, MODE_OUTPUT_TRIANGLES_EXT);
    words.extend(inst(Op::TypeInt, &[2, 32, 0]));
    words.extend(inst(Op::TypeFloat, &[3, 32]));
    words.extend(inst(Op::SpecConstant, &[2, 4, 2]));
    words.extend(inst(Op::TypeArray, &[5, 3, 4]));
    words.extend(inst(Op::TypePointer, &[6, STORAGE_OUTPUT, 5]));
    words.extend(inst(Op::Variable, &[6, 7, STORAGE_OUTPUT]));
    words.extend(inst(Op::Decorate, &[4, Decoration::SpecId as u32, 7]));
    words.extend(inst(Op::Decorate, &[7, Decoration::Location as u32, 0]));
    let default_length = analyze(&words).unwrap();
    assert_eq!(default_length.output[0].array_length, 2);
    let overridden = MeshInterface::analyze(&words, &SpecOverride::of(&[(7, 5)])).unwrap();
    assert_eq!(overridden.output[0].array_length, 5);

    let mut task = module(TASK_EXT, &[6]);
    task.extend(inst(Op::ExecutionMode, &[1, MODE_LOCAL_SIZE, 4, 1, 1]));
    task.extend(inst(Op::TypeInt, &[2, 32, 0]));
    task.extend(inst(Op::TypeFloat, &[3, 32]));
    task.extend(inst(Op::TypeStruct, &[4, 3, 2]));
    task.extend(inst(Op::TypePointer, &[5, STORAGE_TASK_PAYLOAD, 4]));
    task.extend(inst(Op::Variable, &[5, 6, STORAGE_TASK_PAYLOAD]));
    let interface = analyze(&task).unwrap();
    assert!(interface.task);
    let payload = interface.payload.unwrap();
    assert_eq!(payload.variable, 6);
    assert_eq!(payload.type_id, 4);
    assert_eq!(
        payload.shape,
        TypeShape::Struct {
            member: vec![
                StructMember {
                    shape: TypeShape::Scalar(ScalarType {
                        kind: ScalarKind::Float,
                        width: 32,
                    }),
                    offset: 0,
                    built_in: None,
                    per_primitive: false,
                },
                StructMember {
                    shape: TypeShape::Scalar(ScalarType {
                        kind: ScalarKind::UnsignedInt,
                        width: 32,
                    }),
                    offset: 4,
                    built_in: None,
                    per_primitive: false,
                },
            ],
            size: 8,
        }
    );
}

#[test]
fn mesh_interface_accepts_new_spirv_metadata_and_rejects_unknown_layout_annotations() {
    fn extended_module(model: u32) -> Vec<u32> {
        let mut words = HEADER.to_vec();
        words.extend(inst(Op::Capability, &[1]));
        words.extend(inst(Op::Capability, &[5453]));
        words.extend(inst(Op::MemoryModel, &[0, 1]));
        let mut entry = vec![model, 1];
        entry.extend(pack_name("main"));
        words.extend(inst(Op::EntryPoint, &entry));
        words
    }
    let mut words = extended_module(MESH_EXT);
    mesh_modes(&mut words, MODE_OUTPUT_TRIANGLES_EXT);
    words.extend(inst(Op::ExecutionMode, &[1, 5452]));
    words.extend(inst(Op::Decorate, &[1, 5440]));
    let interface = analyze(&words).unwrap();
    assert_eq!(interface.topology, Some(Topology::Triangle));
    assert_eq!(interface.max_vertices, 64);

    let mut words = extended_module(MESH_EXT);
    mesh_modes(&mut words, MODE_OUTPUT_TRIANGLES_EXT);
    words.extend(inst(Op::TypeFloat, &[3, 32]));
    words.extend(inst(Op::Decorate, &[3, 5440]));
    assert!(matches!(
        analyze(&words),
        Err(Error::UnsupportedAnnotation { value: 5440 })
    ));

    let mut words = extended_module(MESH_EXT);
    mesh_modes(&mut words, MODE_OUTPUT_TRIANGLES_EXT);
    words.extend(inst(Op::TypeVoid, &[2]));
    let mut raw = vec![(4u32 << 16) | 5451];
    raw.extend_from_slice(&[2, 20, 0]);
    words.extend_from_slice(&raw);
    assert!(matches!(
        analyze(&words),
        Err(Error::UnpreservedInstruction { opcode: 5451 })
    ));
}

#[test]
fn mesh_interface_rejects_malformed_output_and_payload_types() {
    let mut words = module(MESH_EXT, &[6]);
    mesh_modes(&mut words, MODE_OUTPUT_TRIANGLES_EXT);
    words.extend(inst(Op::TypeFloat, &[3, 32]));
    words.extend(inst(Op::TypePointer, &[5, STORAGE_OUTPUT, 3]));
    words.extend(inst(Op::Variable, &[5, 6, STORAGE_OUTPUT]));
    assert!(matches!(
        analyze(&words),
        Err(Error::OutputNotArray {
            variable: 6,
            type_id: 3
        })
    ));

    let mut words = module(MESH_EXT, &[6]);
    mesh_modes(&mut words, MODE_OUTPUT_TRIANGLES_EXT);
    words.extend(inst(Op::TypeFloat, &[3, 32]));
    words.extend(inst(Op::TypeRuntimeArray, &[4, 3]));
    words.extend(inst(Op::TypePointer, &[5, STORAGE_OUTPUT, 4]));
    words.extend(inst(Op::Variable, &[5, 6, STORAGE_OUTPUT]));
    assert!(matches!(
        analyze(&words),
        Err(Error::RuntimeArray { type_id: 4 })
    ));

    let mut words = module(MESH_EXT, &[8]);
    mesh_modes(&mut words, MODE_OUTPUT_TRIANGLES_EXT);
    words.extend(inst(Op::TypeInt, &[2, 32, 0]));
    words.extend(inst(Op::Constant, &[2, 3, 1]));
    words.extend(inst(Op::TypeFloat, &[4, 32]));
    words.extend(inst(Op::TypeImage, &[5, 4, 1, 0, 0, 0, 1, 0]));
    words.extend(inst(Op::TypeArray, &[6, 5, 3]));
    words.extend(inst(Op::TypePointer, &[7, STORAGE_OUTPUT, 6]));
    words.extend(inst(Op::Variable, &[7, 8, STORAGE_OUTPUT]));
    assert!(matches!(
        analyze(&words),
        Err(Error::UnmirrorableType { type_id: 5 })
    ));

    let nested = nested_output_module(15);
    let interface = analyze(&nested).unwrap();
    assert_eq!(interface.output.len(), 1);
    assert!(matches!(
        analyze(&nested_output_module(16)),
        Err(Error::TypeNestingLimit { limit: 16 })
    ));
}

fn nested_output_module(depth: u32) -> Vec<u32> {
    let mut words = module(MESH_EXT, &[41]);
    mesh_modes(&mut words, MODE_OUTPUT_TRIANGLES_EXT);
    words.extend(inst(Op::TypeInt, &[2, 32, 0]));
    words.extend(inst(Op::Constant, &[2, 3, 1]));
    words.extend(inst(Op::TypeFloat, &[4, 32]));
    let mut element = 4;
    for index in 0..depth {
        let id = 10 + index;
        words.extend(inst(Op::TypeArray, &[id, element, 3]));
        element = id;
    }
    words.extend(inst(Op::TypePointer, &[40, STORAGE_OUTPUT, element]));
    words.extend(inst(Op::Variable, &[40, 41, STORAGE_OUTPUT]));
    words
}

fn scalar(kind: ScalarKind, width: u32) -> ScalarType {
    ScalarType { kind, width }
}

fn output_variable(built_in: Option<MeshBuiltIn>) -> OutputVariable {
    OutputVariable {
        id: 7,
        name: String::new(),
        location: None,
        component: None,
        built_in,
        flat: false,
        per_primitive: false,
        element: TypeShape::Scalar(scalar(ScalarKind::Float, 32)),
        element_type: 3,
        array_type: 5,
        array_length: 4,
        element_stride: 4,
    }
}

#[test]
fn type_shape_and_leaf_metrics_follow_layout_rules() {
    assert_eq!(scalar(ScalarKind::Float, 32).size(), 4);
    assert_eq!(scalar(ScalarKind::Float, 64).size(), 8);
    assert_eq!(scalar(ScalarKind::SignedInt, 16).size(), 2);
    assert_eq!(scalar(ScalarKind::UnsignedInt, 8).size(), 1);
    assert_eq!(scalar(ScalarKind::Bool, 1).size(), 4);
    assert_eq!(scalar(ScalarKind::Bool, 32).size(), 4);

    let scalar_shape = TypeShape::Scalar(scalar(ScalarKind::Float, 32));
    assert_eq!(scalar_shape.size(), 4);
    assert_eq!(scalar_shape.align(), 4);
    let vector = TypeShape::Vector {
        scalar: scalar(ScalarKind::Float, 32),
        count: 3,
    };
    assert_eq!(vector.size(), 12);
    assert_eq!(vector.align(), 4);
    let matrix = TypeShape::Matrix {
        scalar: scalar(ScalarKind::Float, 32),
        column_count: 4,
        row_count: 3,
        column_stride: 16,
    };
    assert_eq!(matrix.size(), 64);
    assert_eq!(matrix.align(), 4);
    let array = TypeShape::Array {
        element: Box::new(TypeShape::Scalar(scalar(ScalarKind::UnsignedInt, 32))),
        length: 5,
        stride: 8,
    };
    assert_eq!(array.size(), 36);
    assert_eq!(array.align(), 4);
    let empty_array = TypeShape::Array {
        element: Box::new(TypeShape::Scalar(scalar(ScalarKind::Float, 64))),
        length: 0,
        stride: 16,
    };
    assert_eq!(empty_array.size(), 0);
    assert_eq!(empty_array.align(), 8);
    let structure = TypeShape::Struct {
        member: vec![
            StructMember {
                shape: TypeShape::Scalar(scalar(ScalarKind::UnsignedInt, 8)),
                offset: 0,
                built_in: None,
                per_primitive: false,
            },
            StructMember {
                shape: TypeShape::Scalar(scalar(ScalarKind::Float, 64)),
                offset: 8,
                built_in: None,
                per_primitive: false,
            },
        ],
        size: 16,
    };
    assert_eq!(structure.size(), 16);
    assert_eq!(structure.align(), 8);
    let empty_struct = TypeShape::Struct {
        member: vec![],
        size: 0,
    };
    assert_eq!(empty_struct.size(), 0);
    assert_eq!(empty_struct.align(), 1);

    let float64 = scalar(ScalarKind::Float, 64);
    let scalar_leaf = LeafKind::Scalar(float64);
    assert_eq!(scalar_leaf.size(), 8);
    assert_eq!(scalar_leaf.align(), 8);
    assert_eq!(scalar_leaf.scalar(), float64);
    let vector_leaf = LeafKind::Vector {
        scalar: scalar(ScalarKind::UnsignedInt, 32),
        count: 3,
    };
    assert_eq!(vector_leaf.size(), 12);
    assert_eq!(vector_leaf.align(), 4);
    assert_eq!(vector_leaf.scalar(), scalar(ScalarKind::UnsignedInt, 32));

    for built_in in [
        MeshBuiltIn::PrimitivePointIndices,
        MeshBuiltIn::PrimitiveLineIndices,
        MeshBuiltIn::PrimitiveTriangleIndices,
    ] {
        assert!(output_variable(Some(built_in)).indices());
    }
    for built_in in [
        Some(MeshBuiltIn::Position),
        Some(MeshBuiltIn::PrimitiveId),
        Some(MeshBuiltIn::Other(99)),
        None,
    ] {
        assert!(!output_variable(built_in).indices());
    }
    assert_eq!(Topology::Point.indices_per_primitive(), 1);
    assert_eq!(Topology::Line.indices_per_primitive(), 2);
    assert_eq!(Topology::Triangle.indices_per_primitive(), 3);
}
