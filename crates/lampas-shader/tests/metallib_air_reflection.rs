use lampas_shader::BindingKind;
use lampas_shader::metallib::air;
use lampas_shader::metallib::air::interface::Access;
use lampas_shader::metallib::air::ir::*;
use lampas_shader::reflect::ShaderStage;
use lampas_shader::trace::TraceStage;
use lampas_shader::{LayoutType, ScalarKind, ScalarType};

struct Builder {
    module: Module,
    i32_ty: u32,
    void_ty: u32,
    function_ptr: u32,
}

impl Builder {
    fn new() -> Self {
        let mut module = Module {
            triple: "air64_v28-apple-macosx26.0.0".to_owned(),
            datalayout: "e-p:64:64:64".to_owned(),
            ..Module::default()
        };
        let void_ty = module.ensure_type(Type::Void);
        let i32_ty = module.ensure_type(Type::Integer(32));
        let function_ty = module.ensure_type(Type::Function {
            vararg: false,
            result: void_ty,
            params: Vec::new(),
        });
        let function_ptr = module.ensure_type(Type::TypedPointer {
            pointee: function_ty,
            address_space: 0,
        });
        Self {
            module,
            i32_ty,
            void_ty,
            function_ptr,
        }
    }

    fn int(&mut self, value: i64) -> MdRef {
        if !self.module.constants.iter().any(|entry| {
            entry.ty == self.i32_ty && entry.constant == Constant::Integer { value, width: 32 }
        }) {
            let constant = Constant::Integer { value, width: 32 };
            self.module.constants.push(ConstantEntry {
                ty: self.i32_ty,
                constant: constant.clone(),
            });
            self.module
                .value_kinds
                .push(ValueKind::Constant(constant.clone()));
            self.module.value_types.push(self.i32_ty);
        }
        let index = self
            .module
            .constants
            .iter()
            .position(|entry| {
                entry.ty == self.i32_ty && entry.constant == Constant::Integer { value, width: 32 }
            })
            .expect("integer constant exists");
        let id = (self.module.globals.len() + index) as u32;
        self.module.i32_metadata(id)
    }

    fn string(&mut self, text: &str) -> MdRef {
        self.module.metadata_string(text)
    }

    fn function(&mut self, name: &str) -> (u32, MdRef) {
        let slot = self.module.globals.len() as u32;
        let type_id = self.module.ensure_type(Type::Function {
            vararg: false,
            result: self.void_ty,
            params: Vec::new(),
        });
        self.module.globals.push(GlobalValue {
            kind: GlobalKind::Function,
            name: name.to_owned(),
            type_id,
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
            is_proto: false,
            calling_convention: 0,
            aliasee: 0,
            address_space: 0,
            metadata: Vec::new(),
        });
        self.module
            .value_kinds
            .push(ValueKind::Global(slot as usize));
        self.module.value_types.push(self.function_ptr);
        let module_count = self.module.module_value_count();
        self.module.functions.push(FunctionBody {
            slot,
            first_local: module_count,
            block_count: 1,
            local_constants: Vec::new(),
            local_kinds: Vec::new(),
            local_types: Vec::new(),
            instructions: vec![Instruction::Ret { operand: None }],
            instruction_values: vec![None],
            instruction_sources: Vec::new(),
            value_names: Vec::new(),
            block_names: Vec::new(),
        });
        let reference = MdRef::Item(self.module.metadata.value(self.function_ptr, slot));
        (slot, reference)
    }
}

fn argument_start(builder: &mut Builder, param: i64, kind: &str) -> Vec<MdRef> {
    vec![builder.int(param), builder.string(kind)]
}

fn field_tuple(
    builder: &mut Builder,
    offset: i64,
    size: i64,
    array_length: i64,
    type_name: &str,
    name: &str,
) -> Vec<MdRef> {
    vec![
        builder.int(offset),
        builder.int(size),
        builder.int(array_length),
        builder.string(type_name),
        builder.string(name),
    ]
}

fn output_node(builder: &mut Builder, kind: &str, type_name: &str, name: &str) -> u32 {
    let operands = vec![
        builder.string(kind),
        builder.string("air.arg_type_name"),
        builder.string(type_name),
        builder.string("air.arg_name"),
        builder.string(name),
    ];
    builder.module.metadata.node(operands)
}

fn build_module() -> Module {
    let mut builder = Builder::new();
    let (_, main_ref) = builder.function("main");
    let (_, vertex_ref) = builder.function("vs");
    let (_, mesh_ref) = builder.function("ms");

    let nested = {
        let mut operands = field_tuple(&mut builder, 0, 4, 0, "uint", "x");
        operands.extend(field_tuple(&mut builder, 8, 16, 0, "float4", "dir"));
        builder.module.metadata.node(operands)
    };
    let mut layout = vec![builder.string("air.struct_type_info"), MdRef::Item(nested)];
    layout.extend(field_tuple(&mut builder, 0, 24, 0, "Inner", "inner"));
    layout.extend(field_tuple(&mut builder, 24, 4, 3, "uint", "values"));
    layout.extend(field_tuple(&mut builder, 36, 16, 0, "float4", "color"));
    let layout_node = builder.module.metadata.node(layout);

    let mut params = argument_start(&mut builder, 0, "air.buffer");
    params.extend([
        builder.string("air.location_index"),
        builder.int(0),
        builder.int(1),
        builder.string("air.read"),
        builder.string("air.address_space"),
        builder.int(2),
        builder.string("air.struct_type_info"),
        MdRef::Item(layout_node),
        builder.string("air.arg_type_size"),
        builder.int(56),
        builder.string("air.arg_type_align_size"),
        builder.int(16),
        builder.string("air.arg_type_name"),
        builder.string("Params"),
        builder.string("air.arg_name"),
        builder.string("params"),
    ]);
    let params_node = builder.module.metadata.node(params);
    let mut tint = argument_start(&mut builder, 1, "air.constant");
    tint.extend([
        builder.string("air.location_index"),
        builder.int(1),
        builder.int(1),
        builder.string("air.arg_type_size"),
        builder.int(16),
        builder.string("air.arg_type_align_size"),
        builder.int(16),
        builder.string("air.arg_type_name"),
        builder.string("float4"),
        builder.string("air.arg_name"),
        builder.string("tint"),
    ]);
    let tint_node = builder.module.metadata.node(tint);
    let mut texture = argument_start(&mut builder, 2, "air.texture");
    texture.extend([
        builder.string("air.location_index"),
        builder.int(2),
        builder.int(1),
        builder.string("air.write"),
        builder.string("air.arg_type_name"),
        builder.string("texture2d<float, write>"),
        builder.string("air.arg_name"),
        builder.string("outTex"),
    ]);
    let texture_node = builder.module.metadata.node(texture);
    let mut sampler = argument_start(&mut builder, 3, "air.sampler");
    sampler.extend([
        builder.string("air.location_index"),
        builder.int(0),
        builder.int(1),
        builder.string("air.sample"),
        builder.string("air.arg_type_name"),
        builder.string("sampler"),
        builder.string("air.arg_name"),
        builder.string("smp"),
    ]);
    let sampler_node = builder.module.metadata.node(sampler);

    let inputs = builder.module.metadata.node(vec![
        MdRef::Item(params_node),
        MdRef::Item(tint_node),
        MdRef::Item(texture_node),
        MdRef::Item(sampler_node),
    ]);
    let outputs = builder.module.metadata.node(Vec::new());
    let compute_entry =
        builder
            .module
            .metadata
            .node(vec![main_ref, MdRef::Item(outputs), MdRef::Item(inputs)]);

    let position = output_node(&mut builder, "air.position", "float4", "pos");
    let color = {
        let operands = vec![
            builder.string("air.render_target"),
            builder.int(0),
            builder.int(0),
            builder.string("air.arg_type_name"),
            builder.string("float4"),
            builder.string("air.arg_name"),
            builder.string("color"),
        ];
        builder.module.metadata.node(operands)
    };
    let vertex_outputs = builder
        .module
        .metadata
        .node(vec![MdRef::Item(position), MdRef::Item(color)]);
    let vertex_inputs = builder.module.metadata.node(Vec::new());
    let vertex_entry = builder.module.metadata.node(vec![
        vertex_ref,
        MdRef::Item(vertex_outputs),
        MdRef::Item(vertex_inputs),
    ]);

    let mesh_vertex = output_node(&mut builder, "air.position", "float4", "pos");
    let mesh_vertex_data = output_node(&mut builder, "air.mesh_vertex_data", "float4", "col");
    let mesh_vertex_list = builder.module.metadata.node(vec![
        MdRef::Item(mesh_vertex),
        MdRef::Item(mesh_vertex_data),
    ]);
    let mesh_primitive_data =
        output_node(&mut builder, "air.mesh_primitive_data", "float4", "tint");
    let mesh_primitive_list = builder
        .module
        .metadata
        .node(vec![MdRef::Item(mesh_primitive_data)]);
    let mesh_type_info = {
        let operands = vec![
            builder.string("air.mesh_type_info"),
            MdRef::Item(mesh_vertex_list),
            MdRef::Item(mesh_primitive_list),
            builder.int(8),
            builder.int(4),
            builder.string("air.triangle"),
        ];
        builder.module.metadata.node(operands)
    };
    let mut mesh_argument = argument_start(&mut builder, 0, "air.mesh");
    mesh_argument.extend([
        MdRef::Item(mesh_type_info),
        builder.string("air.arg_type_name"),
        builder.string("mesh<V, P, 8, 4, triangle>"),
        builder.string("air.arg_name"),
        builder.string("out"),
    ]);
    let mesh_argument_node = builder.module.metadata.node(mesh_argument);
    let mesh_inputs = builder
        .module
        .metadata
        .node(vec![MdRef::Item(mesh_argument_node)]);
    let mesh_outputs = builder.module.metadata.node(Vec::new());
    let mesh_entry = builder.module.metadata.node(vec![
        mesh_ref,
        MdRef::Item(mesh_outputs),
        MdRef::Item(mesh_inputs),
    ]);

    let version = {
        let operands = vec![builder.int(2), builder.int(8), builder.int(0)];
        builder.module.metadata.node(operands)
    };
    let language = {
        let operands = vec![
            builder.string("Metal"),
            builder.int(3),
            builder.int(1),
            builder.int(0),
        ];
        builder.module.metadata.node(operands)
    };
    builder.module.metadata.named.extend([
        ("air.version".to_owned(), vec![MdRef::Item(version)]),
        (
            "air.language_version".to_owned(),
            vec![MdRef::Item(language)],
        ),
        ("air.kernel".to_owned(), vec![MdRef::Item(compute_entry)]),
        ("air.vertex".to_owned(), vec![MdRef::Item(vertex_entry)]),
        ("air.mesh".to_owned(), vec![MdRef::Item(mesh_entry)]),
    ]);
    builder.module
}

#[test]
fn air_interface_parses_versions_multi_entry_layouts_and_outputs() {
    let module = build_module();
    let bitcode = air::encode(&module).expect("encode");
    let decoded = air::decode(&bitcode).expect("decode");
    let interface = air::interface::parse(&decoded);
    assert_eq!(
        interface.version,
        Some(air::interface::AirVersion {
            major: 2,
            minor: 8,
            patch: 0,
        })
    );
    assert_eq!(
        interface.language_version,
        Some(air::interface::AirLanguageVersion {
            name: "Metal".to_owned(),
            major: 3,
            minor: 1,
            patch: 0,
        })
    );
    assert_eq!(interface.entries.len(), 3);
    let compute = interface.entry("main", Some(ShaderStage::Compute)).unwrap();
    assert_eq!(compute.arguments.len(), 4);
    assert_eq!(compute.arguments[0].kind, "air.buffer");
    assert_eq!(compute.arguments[0].access, Access::Read);
    assert_eq!(compute.arguments[1].kind, "air.constant");
    assert_eq!(compute.arguments[2].access, Access::Write);
    let layout = compute.arguments[0].layout.as_ref().unwrap();
    assert_eq!(layout.fields.len(), 3);
    assert_eq!(layout.fields[0].name, "inner");
    let nested = layout.fields[0].nested.as_ref().unwrap();
    assert_eq!(nested.fields.len(), 2);
    assert_eq!(nested.fields[1].type_name, "float4");
    assert_eq!(layout.fields[1].array_length, 3);
    assert_eq!(layout.fields[1].size, 4);

    let vertex = interface.entry("vs", Some(ShaderStage::Vertex)).unwrap();
    assert_eq!(vertex.outputs.len(), 2);
    assert_eq!(vertex.outputs[0].kind, "air.position");
    assert_eq!(vertex.outputs[0].type_name.as_deref(), Some("float4"));
    assert_eq!(vertex.outputs[0].name.as_deref(), Some("pos"));
    assert_eq!(vertex.outputs[1].kind, "air.render_target");
    assert_eq!(vertex.outputs[1].render_target, Some(0));
    assert_eq!(vertex.outputs[1].name.as_deref(), Some("color"));

    let mesh = interface.entry("ms", Some(ShaderStage::Mesh)).unwrap();
    let mesh_info = mesh.arguments[0].mesh.as_ref().unwrap();
    assert_eq!(mesh.arguments[0].kind, "air.mesh");
    assert_eq!(mesh_info.vertex_outputs.len(), 2);
    assert_eq!(mesh_info.vertex_outputs[0].kind, "air.position");
    assert_eq!(mesh_info.vertex_outputs[1].kind, "air.mesh_vertex_data");
    assert_eq!(mesh_info.primitive_outputs.len(), 1);
    assert_eq!(
        mesh_info.primitive_outputs[0].kind,
        "air.mesh_primitive_data"
    );
    assert_eq!(mesh_info.max_vertices, 8);
    assert_eq!(mesh_info.max_primitives, 4);
    assert_eq!(mesh_info.topology.as_deref(), Some("air.triangle"));

    let reflection = air::interface::reflection(&decoded, "main").expect("reflection");
    assert_eq!(reflection.bindings.len(), 4);
    assert_eq!(reflection.bindings[0].kind, BindingKind::UniformBuffer);
    assert_eq!(
        reflection.bindings[0].layout.as_ref().map(LayoutType::size),
        Some(56)
    );
    assert_eq!(reflection.bindings[1].kind, BindingKind::UniformBuffer);
    assert_eq!(
        reflection.bindings[1].layout,
        Some(LayoutType::Vector {
            scalar: ScalarType {
                kind: ScalarKind::Float,
                width: 32,
            },
            count: 4,
        })
    );
    assert_eq!(
        reflection.bindings[2].kind,
        BindingKind::StorageImage { read_only: false }
    );
    assert_eq!(reflection.bindings[2].layout, None);
    assert_eq!(
        reflection.bindings[3].kind,
        BindingKind::Sampler { comparison: false }
    );
    assert_eq!(reflection.constant_buffers.len(), 2);
    let params = &reflection.constant_buffers[0];
    assert_eq!(params.name, "params");
    assert_eq!(params.layout.size(), 56);
    let members = params.layout.members();
    assert_eq!(members.len(), 3);
    let LayoutType::Struct {
        size,
        members: inner_members,
        ..
    } = &members[0].ty
    else {
        panic!("expected nested struct, got {:?}", members[0].ty);
    };
    assert_eq!(*size, 24);
    assert_eq!(inner_members.len(), 2);
    assert_eq!(
        inner_members[0].ty,
        LayoutType::Scalar(ScalarType {
            kind: ScalarKind::UnsignedInt,
            width: 32,
        })
    );
    assert_eq!(
        inner_members[1].ty,
        LayoutType::Vector {
            scalar: ScalarType {
                kind: ScalarKind::Float,
                width: 32,
            },
            count: 4,
        }
    );
    assert_eq!(
        members[1].ty,
        LayoutType::Array {
            element: Box::new(LayoutType::Scalar(ScalarType {
                kind: ScalarKind::UnsignedInt,
                width: 32,
            })),
            length: Some(3),
            stride: 4,
        }
    );
    assert_eq!(members[2].offset, 36);
    let tint = &reflection.constant_buffers[1];
    assert_eq!(tint.name, "tint");
    assert_eq!(
        tint.layout,
        LayoutType::Vector {
            scalar: ScalarType {
                kind: ScalarKind::Float,
                width: 32,
            },
            count: 4,
        }
    );

    let instrumented =
        air::instrument::instrument_counts(&bitcode, "main", TraceStage::Compute, &[])
            .expect("counts instrument");
    assert_eq!(instrumented.buffer_index, 2);
}
