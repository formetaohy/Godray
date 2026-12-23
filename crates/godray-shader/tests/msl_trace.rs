use godray_shader::msl::{self, CompileOptions, TraceConfig};
use godray_shader::trace::{
    SubgroupOp, SubgroupOperation, Trace, TraceAccess, TraceMemory, TracePoint, TraceRecord,
    TraceRole, TraceScope, TraceStage,
};

#[test]
fn msl_workgroup_trace_resolves_subgroup_operands_and_shared_accesses() {
    let source = r#"
#include <metal_stdlib>
using namespace metal;
kernel void cs(device uint* out [[buffer(0)]],
               uint lane [[thread_index_in_simdgroup]],
               uint tid [[thread_index_in_threadgroup]]) {
    threadgroup uint4 shared[4];
    shared[tid] = uint4(1u, 2u, 3u, 4u);
    shared[tid].xy = uint2(tid, lane);
    uint value = shared[tid].x;
    threadgroup_barrier(mem_flags::mem_threadgroup | mem_flags::mem_device);
    uint shuffled = simd_shuffle(value, lane);
    atomic_fetch_add_explicit(&shared[tid].z, 1u, memory_order_relaxed);
    uint summed = simd_sum(5u);
    out[tid] = shuffled + summed;
}
"#;
    let config = TraceConfig {
        function: "cs".to_owned(),
        stage: TraceStage::Compute,
        scope: TraceScope::Workgroup {
            workgroup: [0, 0, 0],
        },
        capacity: 64,
        reserved_buffers: Vec::new(),
    };
    let instrumented = msl::instrument(source, &config, &CompileOptions::default()).unwrap();
    let points = &instrumented.points;
    let shared_write = points
        .iter()
        .find(|point| {
            point.memory == TraceMemory::Workgroup
                && point.access == TraceAccess::Write
                && point.components == 2
        })
        .expect("swizzled composite shared write");
    assert_eq!(shared_write.kind, godray_shader::trace::ScalarKind::Uint32);
    let shared_atomic = points
        .iter()
        .find(|point| point.memory == TraceMemory::Workgroup && point.access == TraceAccess::Atomic)
        .expect("atomic shared access");
    assert_eq!(shared_atomic.components, 1);
    let shuffle = points
        .iter()
        .find(|point| {
            point
                .subgroup
                .is_some_and(|op| op.op == SubgroupOp::Shuffle)
        })
        .expect("simd_shuffle point");
    let operation = shuffle.subgroup.unwrap();
    assert!(operation.source.is_some(), "shuffle source is not linked");
    assert!(
        operation.lane_source.is_some(),
        "dynamic shuffle lane is not linked"
    );
    let sum = points
        .iter()
        .find(|point| point.subgroup.is_some_and(|op| op.op == SubgroupOp::Add))
        .expect("simd_sum point");
    let sum = sum.subgroup.unwrap();
    let source_point = points
        .get(sum.source.expect("literal source point") as usize)
        .expect("source point exists");
    assert_eq!(source_point.instruction, "simdgroup source 5u");
    assert!(instrumented.source.contains("auto __godray_trace_arg"));
    assert!(instrumented.source.contains("+ 3u] = 2u;"));
    assert!(instrumented.source.contains("+ 5u] = 1283u;"));
}

#[test]
fn simulation_verifies_dynamic_subgroup_lane_sources() {
    let points = vec![
        TracePoint {
            result_id: 0,
            instruction: "source".to_owned(),
            kind: godray_shader::trace::ScalarKind::Uint32,
            components: 1,
            memory: TraceMemory::Register,
            access: TraceAccess::Value,
            role: TraceRole::Value,
            subgroup: None,
            source: None,
        },
        TracePoint {
            result_id: 1,
            instruction: "simd_shuffle".to_owned(),
            kind: godray_shader::trace::ScalarKind::Uint32,
            components: 1,
            memory: TraceMemory::Register,
            access: TraceAccess::Value,
            role: TraceRole::Value,
            subgroup: Some(SubgroupOperation {
                op: SubgroupOp::Shuffle,
                source: Some(0),
                lane: None,
                lane_source: Some(2),
            }),
            source: None,
        },
        TracePoint {
            result_id: 2,
            instruction: "lane operand".to_owned(),
            kind: godray_shader::trace::ScalarKind::Uint32,
            components: 1,
            memory: TraceMemory::Register,
            access: TraceAccess::Value,
            role: TraceRole::Value,
            subgroup: None,
            source: None,
        },
        TracePoint {
            result_id: 3,
            instruction: "thread_index_in_simdgroup".to_owned(),
            kind: godray_shader::trace::ScalarKind::Uint32,
            components: 1,
            memory: TraceMemory::Register,
            access: TraceAccess::Value,
            role: TraceRole::SubgroupLane,
            subgroup: None,
            source: None,
        },
    ];
    let mut records = Vec::new();
    for lane in 0u32..2 {
        let chosen = 1 - lane;
        let source = lane * 10 + 10;
        records.push(TraceRecord::point(
            Some(lane),
            3,
            vec![godray_shader::trace::ScalarValue::Uint32(lane)],
        ));
        records.push(TraceRecord::point(
            Some(lane),
            0,
            vec![godray_shader::trace::ScalarValue::Uint32(source)],
        ));
        records.push(TraceRecord::point(
            Some(lane),
            2,
            vec![godray_shader::trace::ScalarValue::Uint32(chosen)],
        ));
        records.push(TraceRecord::point(
            Some(lane),
            1,
            vec![godray_shader::trace::ScalarValue::Uint32(chosen * 10 + 10)],
        ));
    }
    let trace = Trace {
        pipeline: godray_core::ObjectId::from_raw(1),
        shader: godray_core::ObjectId::from_raw(2),
        shader_object: false,
        stage: TraceStage::Compute,
        group: None,
        scope: TraceScope::Workgroup {
            workgroup: [0, 0, 0],
        },
        points,
        records,
        capacity: 16,
        truncated: false,
    };
    let simulation = trace.simulate().expect("workgroup simulation");
    assert!(simulation.consistent, "{:?}", simulation.diagnostics);
    assert_eq!(simulation.subgroups.len(), 1);
    assert_eq!(simulation.subgroups[0].verified, 1);
    assert!(simulation.subgroups[0].diagnostics.is_empty());
}

fn air_trace_fixture() -> Vec<u8> {
    use air::ir::*;
    use godray_shader::metallib::air;

    let mut module = Module {
        triple: "air64_v26-apple-macosx14.0.0".to_owned(),
        datalayout: "e-p:64:64:64".to_owned(),
        ..Module::default()
    };
    let void_ty = module.ensure_type(Type::Void);
    let i32_ty = module.ensure_type(Type::Integer(32));
    let vec3 = module.ensure_type(Type::Vector {
        count: 3,
        element: i32_ty,
        scalable: false,
    });
    let ptr1 = module.ensure_type(Type::TypedPointer {
        pointee: i32_ty,
        address_space: 1,
    });
    let main_ty = module.ensure_type(Type::Function {
        vararg: false,
        result: void_ty,
        params: vec![ptr1, vec3, i32_ty, i32_ty, i32_ty, i32_ty],
    });
    let broadcast_ty = module.ensure_type(Type::Function {
        vararg: false,
        result: i32_ty,
        params: vec![i32_ty, i32_ty],
    });
    let barrier_ty = module.ensure_type(Type::Function {
        vararg: false,
        result: void_ty,
        params: vec![i32_ty, i32_ty],
    });
    let pointer_to = |module: &mut Module, ty| {
        module.ensure_type(Type::TypedPointer {
            pointee: ty,
            address_space: 0,
        })
    };
    let main_ptr = pointer_to(&mut module, main_ty);
    let broadcast_ptr = pointer_to(&mut module, broadcast_ty);
    let barrier_ptr = pointer_to(&mut module, barrier_ty);
    let mut global = |name: &str, ty: u32, is_proto: bool| -> u32 {
        let index = module.globals.len() as u32;
        module.globals.push(GlobalValue {
            kind: GlobalKind::Function,
            name: name.to_owned(),
            type_id: ty,
            constant: false,
            initializer: None,
            linkage: 0,
            visibility: 0,
            unnamed_addr: 0,
            thread_local: 0,
            alignment: 0,
            section: None,
            dll_storage: 0,
            comdat: None,
            attributes: 0,
            dso_local: 0,
            is_proto,
            calling_convention: 0,
            aliasee: 0,
            address_space: 0,
            metadata: Vec::new(),
        });
        module.value_kinds.push(ValueKind::Global(index as usize));
        index
    };
    let main_global = global("main", main_ty, false);
    module.value_types.push(main_ptr);
    let broadcast_global = global("air.simd_broadcast", broadcast_ty, true);
    module.value_types.push(broadcast_ptr);
    let barrier_global = global("air.wg.barrier", barrier_ty, true);
    module.value_types.push(barrier_ptr);
    for value in [0i64, 1, 2, 3] {
        module.constants.push(ConstantEntry {
            ty: i32_ty,
            constant: Constant::Integer { value, width: 32 },
        });
        module
            .value_kinds
            .push(ValueKind::Constant(Constant::Integer { value, width: 32 }));
        module.value_types.push(i32_ty);
    }
    let module_count = module.module_value_count();
    let result = module_count + 6;
    module.functions.push(FunctionBody {
        slot: main_global,
        first_local: module_count,
        block_count: 1,
        local_constants: Vec::new(),
        local_kinds: vec![
            ValueKind::Argument,
            ValueKind::Argument,
            ValueKind::Argument,
            ValueKind::Argument,
            ValueKind::Argument,
            ValueKind::Argument,
            ValueKind::Instruction,
        ],
        local_types: vec![ptr1, vec3, i32_ty, i32_ty, i32_ty, i32_ty, i32_ty],
        instructions: vec![
            Instruction::Call {
                calling_convention: 0,
                tail_kind: 0,
                fast_math: 0,
                function_ty: broadcast_ty,
                callee: broadcast_global,
                args: vec![module_count + 4, module_count + 5],
                varargs: Vec::new(),
            },
            Instruction::Call {
                calling_convention: 0,
                tail_kind: 0,
                fast_math: 0,
                function_ty: barrier_ty,
                callee: barrier_global,
                args: vec![5, 4],
                varargs: Vec::new(),
            },
            Instruction::Ret { operand: None },
        ],
        instruction_values: vec![Some(result), None, None],
        instruction_sources: Vec::new(),
        value_names: Vec::new(),
        block_names: Vec::new(),
    });
    let make_int = |module: &mut Module, value: i64| -> MdRef {
        let id = module
            .constants
            .iter()
            .position(|entry| {
                matches!(entry.constant, Constant::Integer { value: entry_value, .. } if entry_value == value)
            })
            .map(|index| (module.globals.len() + index) as u32)
            .expect("fixture constant");
        module.i32_metadata(id)
    };
    let string = |module: &mut Module, text: &str| module.metadata_string(text);
    let buffer_fields = vec![
        make_int(&mut module, 0),
        string(&mut module, "air.buffer"),
        string(&mut module, "air.location_index"),
        make_int(&mut module, 0),
        make_int(&mut module, 1),
        string(&mut module, "air.read_write"),
        string(&mut module, "air.address_space"),
        make_int(&mut module, 1),
    ];
    let buffer_node = module.metadata.node(buffer_fields);
    let mut inputs = vec![MdRef::Item(buffer_node)];
    for (param, kind) in [
        (1u32, "air.threadgroup_position_in_grid"),
        (2, "air.thread_index_in_threadgroup"),
        (3, "air.thread_index_in_simdgroup"),
    ] {
        let param_ref = make_int(&mut module, i64::from(param));
        let kind_ref = string(&mut module, kind);
        let node = module.metadata.node(vec![param_ref, kind_ref]);
        inputs.push(MdRef::Item(node));
    }
    let inputs = module.metadata.node(inputs);
    let outputs = module.metadata.node(Vec::new());
    let function_value = module.metadata.value(main_ptr, 0);
    let entry = module.metadata.node(vec![
        MdRef::Item(function_value),
        MdRef::Item(outputs),
        MdRef::Item(inputs),
    ]);
    module
        .metadata
        .named
        .push(("air.kernel".to_owned(), vec![MdRef::Item(entry)]));
    air::encode(&module).expect("fixture encodes")
}

#[test]
fn air_workgroup_trace_links_subgroup_operands_and_barrier_semantics() {
    use godray_shader::metallib::air;
    let bitcode = air_trace_fixture();
    let instrumented = air::instrument::instrument_trace(
        &bitcode,
        "main",
        TraceStage::Compute,
        TraceScope::Workgroup {
            workgroup: [0, 0, 0],
        },
        16,
        &[],
    )
    .expect("AIR trace instrumentation");
    let operation = instrumented
        .points
        .iter()
        .find_map(|point| point.subgroup)
        .expect("subgroup operation");
    assert_eq!(operation.op, SubgroupOp::Broadcast);
    let source = instrumented
        .points
        .get(operation.source.expect("source point") as usize)
        .expect("source exists");
    let lane = instrumented
        .points
        .get(operation.lane_source.expect("lane source point") as usize)
        .expect("lane source exists");
    assert_eq!(source.instruction, "air.simd_broadcast source");
    assert_eq!(lane.instruction, "air.simd_broadcast lane");
    assert!(
        instrumented
            .points
            .iter()
            .any(|point| point.role == TraceRole::SubgroupLane)
    );
    let module = air::decode(&instrumented.bitcode).expect("decode instrumented AIR");
    assert!(
        module.constants.iter().any(|entry| {
            matches!(entry.constant, godray_shader::metallib::air::ir::Constant::Integer { value, .. } if value == 1282)
        }),
        "barrier semantics are missing from instrumented constants"
    );
}
