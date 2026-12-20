use lampas_shader::dxil::reflect;
use lampas_shader::interface::ScalarKind;
use lampas_shader::layout::LayoutType;

fn member(layout: &LayoutType, index: usize) -> (u32, &LayoutType) {
    let LayoutType::Struct { members, .. } = layout else {
        panic!("expected struct layout");
    };
    let member = &members[index];
    (member.offset, &member.ty)
}

fn f32vec(ty: &LayoutType, count: u64) -> bool {
    matches!(
        ty,
        LayoutType::Vector {
            scalar: lampas_shader::interface::ScalarType {
                kind: ScalarKind::Float,
                width: 32
            },
            count: c
        } if u64::from(*c) == count
    )
}

#[test]
fn dxc_compute_cbuffer_layout_matches_hlsl_rules() {
    let code = include_bytes!("fixtures/cbuffer_cs66.dxil");
    let reflection = reflect::reflection(code)
        .expect("reflection parses")
        .expect("reflection is present");
    assert_eq!(reflection.constant_buffers.len(), 1);
    let cbuffer = &reflection.constant_buffers[0];
    assert_eq!(cbuffer.register, 0);
    assert_eq!(cbuffer.space, 2);
    let LayoutType::Struct { members, size, .. } = &cbuffer.layout else {
        panic!("expected struct layout");
    };
    assert_eq!(members.len(), 7);
    let (world_offset, world) = member(&cbuffer.layout, 0);
    assert_eq!(world_offset, 0);
    assert_eq!(
        world,
        &LayoutType::Matrix {
            scalar: lampas_shader::interface::ScalarType {
                kind: ScalarKind::Float,
                width: 32
            },
            rows: 4,
            columns: 4,
            stride: 16,
            row_major: false,
        }
    );
    let (offset_offset, offset) = member(&cbuffer.layout, 1);
    assert_eq!(offset_offset, 64);
    assert!(f32vec(offset, 3));
    let (scale_offset, scale) = member(&cbuffer.layout, 2);
    assert_eq!(scale_offset, 76);
    assert!(matches!(
        scale,
        LayoutType::Scalar(lampas_shader::interface::ScalarType {
            kind: ScalarKind::Float,
            width: 32
        })
    ));
    let (indices_offset, indices) = member(&cbuffer.layout, 3);
    assert_eq!(indices_offset, 80);
    let LayoutType::Array {
        stride,
        length,
        element,
    } = indices
    else {
        panic!("expected array, got {indices:?}");
    };
    assert_eq!((*stride, *length), (16, Some(4)));
    assert!(matches!(
        **element,
        LayoutType::Scalar(lampas_shader::interface::ScalarType {
            kind: ScalarKind::SignedInt,
            width: 32
        })
    ));
    let (inner_offset, inner) = member(&cbuffer.layout, 4);
    assert_eq!(inner_offset, 144);
    let LayoutType::Array {
        stride,
        length,
        element,
    } = inner
    else {
        panic!("expected struct array, got {inner:?}");
    };
    assert_eq!(*stride, 16);
    assert_eq!(*length, Some(3));
    let LayoutType::Struct {
        members: inner_members,
        size: inner_size,
        name,
    } = &**element
    else {
        panic!("expected inner struct");
    };
    assert_eq!(name, "Inner");
    assert_eq!(*inner_size, 16);
    assert_eq!(inner_members[0].offset, 0);
    assert_eq!(inner_members[1].offset, 8);
    let (rotation_offset, rotation) = member(&cbuffer.layout, 5);
    assert_eq!(rotation_offset, 192);
    assert_eq!(
        rotation,
        &LayoutType::Matrix {
            scalar: lampas_shader::interface::ScalarType {
                kind: ScalarKind::Float,
                width: 32
            },
            rows: 3,
            columns: 3,
            stride: 16,
            row_major: true,
        }
    );
    let (tail_offset, tail) = member(&cbuffer.layout, 6);
    assert_eq!(tail_offset, 236);
    assert!(matches!(
        tail,
        LayoutType::Scalar(lampas_shader::interface::ScalarType {
            kind: ScalarKind::UnsignedInt,
            width: 32
        })
    ));
    assert_eq!(*size, 240);
}

#[test]
fn dxc_shader_model_6_10_reflects_debug_break_and_swizzle_instructions() {
    let code = include_bytes!("fixtures/debug_break_cs610.dxil");
    let (_, metadata) = lampas_shader::dxil::reflect::dxil_metadata(code)
        .expect("metadata parses")
        .expect("DXIL metadata is present");
    assert_eq!(metadata.shader_model, "cs");
    assert_eq!(metadata.shader_model_version, (6, 10));
    let reflection = reflect::reflection(code)
        .expect("reflection parses")
        .expect("reflection is present");
    let binding = reflection
        .bindings
        .iter()
        .find(|binding| binding.name == "output")
        .expect("output binding");
    assert_eq!(
        binding.kind,
        lampas_shader::BindingKind::StorageBuffer { read_only: false }
    );
    assert_eq!((binding.register, binding.space), (0, 0));
    assert_eq!(binding.layout.as_ref().map(LayoutType::size), Some(4));
}

#[test]
fn dxc_bindings_include_cbuffer_register() {
    let code = include_bytes!("fixtures/cbuffer_cs66.dxil");
    let reflection = reflect::reflection(code)
        .expect("reflection parses")
        .expect("reflection is present");
    assert!(
        reflection
            .bindings
            .iter()
            .any(|binding| binding.register == 0 && binding.space == 2)
    );
}

#[test]
fn dxc_structured_buffer_bindings_carry_element_layouts() {
    let code = include_bytes!("fixtures/structured_cs66.dxil");
    let reflection = reflect::reflection(code)
        .expect("reflection parses")
        .expect("reflection is present");
    let binding = reflection
        .bindings
        .iter()
        .find(|binding| binding.name == "particles")
        .expect("particles binding");
    assert_eq!(
        binding.kind,
        lampas_shader::BindingKind::StorageBuffer { read_only: true }
    );
    assert_eq!((binding.register, binding.space), (0, 1));
    let layout = binding.layout.as_ref().expect("particles element layout");
    let LayoutType::Struct {
        name,
        members,
        size,
    } = layout
    else {
        panic!("expected particle struct layout, got {layout:?}");
    };
    assert_eq!(name, "Particle");
    assert_eq!(*size, 28);
    assert_eq!(members.len(), 4);
    assert_eq!(members[0].offset, 0);
    assert_eq!(members[0].ty.size(), 12);
    assert_eq!(members[1].offset, 12);
    assert_eq!(members[2].offset, 16);
    assert!(matches!(
        members[2].ty,
        LayoutType::Scalar(lampas_shader::interface::ScalarType {
            kind: ScalarKind::UnsignedInt,
            width: 32
        })
    ));
    assert_eq!(members[3].offset, 20);
    assert_eq!(
        members[3].ty,
        LayoutType::Array {
            element: Box::new(LayoutType::Scalar(lampas_shader::interface::ScalarType {
                kind: ScalarKind::UnsignedInt,
                width: 32
            })),
            length: Some(2),
            stride: 4,
        }
    );
    let results = reflection
        .bindings
        .iter()
        .find(|binding| binding.name == "results")
        .expect("results binding");
    assert_eq!(
        results.kind,
        lampas_shader::BindingKind::StorageBuffer { read_only: false }
    );
    assert_eq!(results.layout.as_ref().map(LayoutType::size), Some(28));
    let weights = reflection
        .bindings
        .iter()
        .find(|binding| binding.name == "weights")
        .expect("weights binding");
    assert_eq!(weights.layout.as_ref().map(LayoutType::size), Some(16));
    let counts = reflection
        .bindings
        .iter()
        .find(|binding| binding.name == "counts")
        .expect("counts binding");
    assert_eq!(counts.layout.as_ref().map(LayoutType::size), Some(4));
}

#[test]
fn dxc_constant_buffer_arrays_reflect_element_layout_and_count() {
    for (code, expected_count) in [
        (
            include_bytes!("fixtures/cbuffer_unbounded_cs68.dxil").as_slice(),
            u32::MAX,
        ),
        (
            include_bytes!("fixtures/cbuffer_fixed_cs68.dxil").as_slice(),
            2,
        ),
    ] {
        let reflection = reflect::reflection(code)
            .expect("reflection parses")
            .expect("reflection is present");
        let binding = reflection
            .bindings
            .iter()
            .find(|binding| {
                binding.register == 0
                    && binding.space == 0
                    && binding.kind == lampas_shader::BindingKind::UniformBuffer
            })
            .expect("cbuffer binding");
        assert_eq!(binding.count, expected_count);
        let cbuffer = &reflection.constant_buffers[0];
        assert_eq!(cbuffer.name, "params");
        assert_eq!(cbuffer.count, expected_count);
        let LayoutType::Struct {
            name,
            members,
            size,
        } = &cbuffer.layout
        else {
            panic!("expected struct layout, got {:?}", cbuffer.layout);
        };
        assert_eq!(name, "params");
        assert_eq!(*size, 32);
        assert_eq!(members.len(), 1);
        assert_eq!(members[0].name, "params");
        assert_eq!(members[0].offset, 0);
        let LayoutType::Struct {
            name,
            members,
            size,
        } = &members[0].ty
        else {
            panic!("expected element struct layout, got {:?}", members[0].ty);
        };
        assert_eq!(name, "Params");
        assert_eq!(*size, 32);
        assert_eq!(members.len(), 2);
        assert_eq!(members[0].name, "v");
        assert_eq!(members[0].offset, 0);
        assert!(f32vec(&members[0].ty, 4));
        assert_eq!(members[1].name, "n");
        assert_eq!(members[1].offset, 16);
        assert!(matches!(
            members[1].ty,
            LayoutType::Scalar(lampas_shader::interface::ScalarType {
                kind: ScalarKind::UnsignedInt,
                width: 32
            })
        ));
    }
}
