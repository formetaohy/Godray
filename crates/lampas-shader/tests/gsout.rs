use lampas_shader::gsout::{
    GeometryTopology, InputPrimitive, RECORD_DATA_OFFSET, forward_instance, geometry_modes,
    instrument_geometry,
};
use lampas_shader::rewrite::load_module;
use rspirv::dr::Operand;
use rspirv::spirv::{
    AddressingModel, BuiltIn, Capability, Decoration, ExecutionMode, ExecutionModel, MemoryAccess,
    Op,
};

const HEADER: [u32; 5] = [0x0723_0203, 0x0001_0000, 0, 200, 0];
const STORAGE_OUTPUT: u32 = 3;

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

fn name(target: u32, text: &str) -> Vec<u32> {
    let mut operands = vec![target];
    operands.extend(pack_name(text));
    inst(Op::Name, &operands)
}

fn geometry_module() -> Vec<u32> {
    let mut words = HEADER.to_vec();
    words.extend(inst(Op::Capability, &[Capability::Shader as u32]));
    words.extend(inst(Op::Capability, &[Capability::Geometry as u32]));
    words.extend(inst(Op::MemoryModel, &[0, 1]));
    let mut entry = vec![ExecutionModel::Geometry as u32, 1];
    entry.extend(pack_name("main"));
    entry.extend_from_slice(&[50, 60]);
    words.extend(inst(Op::EntryPoint, &entry));
    words.extend(inst(
        Op::ExecutionMode,
        &[1, ExecutionMode::Triangles as u32],
    ));
    words.extend(inst(
        Op::ExecutionMode,
        &[1, ExecutionMode::OutputTriangleStrip as u32],
    ));
    words.extend(inst(
        Op::ExecutionMode,
        &[1, ExecutionMode::OutputVertices as u32, 3],
    ));
    words.extend(name(50, "texcoord"));
    words.extend(name(60, "position"));
    words.extend(inst(Op::Decorate, &[50, Decoration::Location as u32, 0]));
    words.extend(inst(
        Op::Decorate,
        &[60, Decoration::BuiltIn as u32, BuiltIn::Position as u32],
    ));
    words.extend(inst(Op::TypeVoid, &[2]));
    words.extend(inst(Op::TypeInt, &[3, 32, 0]));
    words.extend(inst(Op::TypeFloat, &[4, 32]));
    words.extend(inst(Op::TypeVector, &[5, 4, 4]));
    words.extend(inst(Op::TypeVector, &[6, 4, 2]));
    words.extend(inst(Op::TypePointer, &[51, STORAGE_OUTPUT, 6]));
    words.extend(inst(Op::Variable, &[51, 50, STORAGE_OUTPUT]));
    words.extend(inst(Op::TypePointer, &[61, STORAGE_OUTPUT, 5]));
    words.extend(inst(Op::Variable, &[61, 60, STORAGE_OUTPUT]));
    words.extend(inst(Op::TypeFunction, &[15, 2]));
    words.extend(inst(Op::Constant, &[4, 16, 0]));
    words.extend(inst(Op::ConstantComposite, &[5, 17, 16, 16, 16, 16]));
    words.extend(inst(Op::ConstantComposite, &[6, 18, 16, 16]));
    words.extend(inst(Op::Function, &[2, 1, 0, 15]));
    words.extend(inst(Op::Label, &[20]));
    words.extend(inst(Op::Store, &[50, 18]));
    words.extend(inst(Op::Store, &[60, 17]));
    words.extend(inst(Op::EmitVertex, &[]));
    words.extend(inst(Op::EndPrimitive, &[]));
    words.extend(inst(Op::Return, &[]));
    words.extend(inst(Op::FunctionEnd, &[]));
    words
}

fn vertex_module() -> Vec<u32> {
    let mut words = HEADER.to_vec();
    words.extend(inst(Op::Capability, &[Capability::Shader as u32]));
    words.extend(inst(Op::MemoryModel, &[0, 1]));
    let mut entry = vec![ExecutionModel::Vertex as u32, 1];
    entry.extend(pack_name("main"));
    words.extend(inst(Op::EntryPoint, &entry));
    words.extend(inst(Op::TypeVoid, &[2]));
    words.extend(inst(Op::TypeFunction, &[15, 2]));
    words.extend(inst(Op::Function, &[2, 1, 0, 15]));
    words.extend(inst(Op::Label, &[20]));
    words.extend(inst(Op::Return, &[]));
    words.extend(inst(Op::FunctionEnd, &[]));
    words
}

#[test]
fn instrument_rejects_vertex_modules() {
    let words = vertex_module();
    let error = instrument_geometry(&words, None, None, 1).expect_err("vertex rejected");
    assert!(matches!(
        error,
        lampas_shader::Error::NoStageEntry { stage: "geometry" }
    ));
}

#[test]
fn instrument_rejects_shader_without_emit() {
    let mut words = geometry_module();
    let mut rewritten: Vec<u32> = HEADER.to_vec();
    let mut cursor = 5usize;
    while cursor < words.len() {
        let word_count = (words[cursor] >> 16) as usize;
        let opcode = words[cursor] & 0xffff;
        let slice = &words[cursor..cursor + word_count];
        if opcode != Op::EmitVertex as u32 {
            rewritten.extend_from_slice(slice);
        }
        cursor += word_count;
    }
    words = rewritten;
    let error = instrument_geometry(&words, None, None, 1).expect_err("no emit rejected");
    assert!(matches!(error, lampas_shader::Error::GeometryNoEmit));
}

#[test]
fn instrument_rejects_stream_variants() {
    let mut words = geometry_module();
    let mut rewritten: Vec<u32> = HEADER.to_vec();
    let mut cursor = 5usize;
    while cursor < words.len() {
        let word_count = (words[cursor] >> 16) as usize;
        let opcode = words[cursor] & 0xffff;
        let slice = &words[cursor..cursor + word_count];
        if opcode == Op::EmitVertex as u32 {
            rewritten.extend(inst(Op::EmitStreamVertex, &[99]));
        } else {
            rewritten.extend_from_slice(slice);
        }
        cursor += word_count;
    }
    words = rewritten;
    let error = instrument_geometry(&words, None, None, 1).expect_err("stream rejected");
    assert!(matches!(error, lampas_shader::Error::GeometryStream));
}

#[test]
fn instrument_assigns_packed_layout_with_record_header() {
    let words = geometry_module();
    let instrumented = instrument_geometry(&words, None, None, 1).expect("instrumented");
    assert_eq!(instrumented.slot.len(), 2);
    let texcoord = instrumented
        .slot
        .iter()
        .find(|slot| slot.name == "texcoord")
        .expect("texcoord slot");
    let position = instrumented
        .slot
        .iter()
        .find(|slot| slot.name == "position")
        .expect("position slot");
    assert_eq!(texcoord.offset, 0);
    assert_eq!(position.offset, 8);
    assert_eq!(instrumented.stride, 32);
    assert!(instrumented.record_bytes >= RECORD_DATA_OFFSET + instrumented.stride);
    assert_eq!(instrumented.record_bytes % 16, 0);
    assert_eq!(instrumented.mode.output, GeometryTopology::TriangleStrip);
    assert_eq!(instrumented.mode.input, InputPrimitive::Triangle);
    assert_eq!(instrumented.mode.max_vertices, 3);
    assert_eq!(instrumented.mode.invocations, 1);
}

#[test]
fn instrumented_module_writes_atomic_records_and_injects_inputs() {
    let words = geometry_module();
    let instrumented = instrument_geometry(&words, None, None, 1).expect("instrumented");
    let loaded = load_module(&instrumented.spirv).expect("instrumented module parses");
    let capabilities: Vec<Capability> = loaded
        .capabilities
        .iter()
        .filter_map(|instruction| match instruction.operands.first() {
            Some(Operand::Capability(capability)) => Some(*capability),
            _ => None,
        })
        .collect();
    assert!(capabilities.contains(&Capability::PhysicalStorageBufferAddresses));
    let addressing =
        loaded
            .memory_model
            .as_ref()
            .and_then(|instruction| match instruction.operands.first() {
                Some(Operand::AddressingModel(model)) => Some(*model),
                _ => None,
            });
    assert_eq!(addressing, Some(AddressingModel::PhysicalStorageBuffer64));
    let mut atomic_count = 0usize;
    let mut aligned_store = 0usize;
    for function in &loaded.functions {
        for block in &function.blocks {
            for instruction in &block.instructions {
                if instruction.class.opcode == Op::AtomicIAdd {
                    atomic_count += 1;
                }
                if instruction.class.opcode == Op::Store
                    && instruction.operands.iter().any(|operand| {
                        matches!(operand, Operand::MemoryAccess(MemoryAccess::ALIGNED))
                    })
                {
                    aligned_store += 1;
                }
            }
        }
    }
    assert!(
        atomic_count >= 2,
        "emit and cut records both grab the atomic cursor: {atomic_count}"
    );
    assert!(
        aligned_store >= 2,
        "record fields and leaf data use aligned stores"
    );
    let mut primitive_input = 0usize;
    for variable in loaded
        .types_global_values
        .iter()
        .filter(|instruction| instruction.class.opcode == Op::Variable)
        .filter_map(|instruction| instruction.result_id)
    {
        if loaded.annotations.iter().any(|annotation| {
            matches!(
                annotation.operands.as_slice(),
                [Operand::IdRef(target), Operand::Decoration(Decoration::BuiltIn), Operand::BuiltIn(BuiltIn::PrimitiveId)]
                    if *target == variable
            )
        }) {
            primitive_input += 1;
        }
    }
    assert_eq!(primitive_input, 1, "PrimitiveId input was injected");
}

#[test]
fn geometry_modes_decode_execution_modes() {
    let words = geometry_module();
    let mode = geometry_modes(&words).expect("modes");
    assert_eq!(mode.input, InputPrimitive::Triangle);
    assert_eq!(mode.output, GeometryTopology::TriangleStrip);
    assert_eq!(mode.invocations, 1);
    assert_eq!(mode.max_vertices, 3);
    assert_eq!(mode.input.vertices(), 3);
}

#[test]
fn forward_instance_injects_named_output() {
    let words = vertex_module();
    let forwarded = forward_instance(&words, 0)
        .expect("forwarded")
        .expect("some forwarding");
    assert_eq!(forwarded.location, 0);
    let loaded = load_module(&forwarded.spirv).expect("forwarded module parses");
    let mut named = 0usize;
    for instruction in &loaded.debug_names {
        if matches!(
            instruction.operands.as_slice(),
            [Operand::IdRef(_), Operand::LiteralString(text)]
                if text == lampas_shader::gsout::INSTANCE_FORWARD_NAME
        ) {
            named += 1;
        }
    }
    assert_eq!(named, 1, "forward output carries the reserved name");
}

#[test]
fn instrument_with_instance_location_injects_array_input() {
    let words = geometry_module();
    let instrumented = instrument_geometry(&words, Some(3), None, 1).expect("instrumented");
    let loaded = load_module(&instrumented.spirv).expect("instrumented module parses");
    let mut forward_input = 0usize;
    for variable in loaded
        .types_global_values
        .iter()
        .filter(|instruction| instruction.class.opcode == Op::Variable)
        .filter_map(|instruction| instruction.result_id)
    {
        if loaded.debug_names.iter().any(|instruction| {
            matches!(
                instruction.operands.as_slice(),
                [Operand::IdRef(target), Operand::LiteralString(text)]
                    if *target == variable && text == lampas_shader::gsout::INSTANCE_FORWARD_NAME
            )
        }) {
            forward_input += 1;
        }
    }
    assert_eq!(forward_input, 1, "forward array input was injected");
}
