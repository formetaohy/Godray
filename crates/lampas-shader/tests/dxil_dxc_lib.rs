use lampas_shader::dxil::reflect;
use lampas_shader::interface::ScalarKind;
use lampas_shader::layout::LayoutType;
use lampas_shader::reflect::ShaderStage;

fn member(layout: &LayoutType, index: usize) -> (u32, &LayoutType) {
    let LayoutType::Struct { members, .. } = layout else {
        panic!("expected struct layout, got {layout:?}");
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
fn dxc_library_hit_cbuffer_layouts_match_hlsl_rules() {
    let code = include_bytes!("fixtures/hit_lib63.dxil");
    let library = reflect::library_reflection(code, ShaderStage::ClosestHit)
        .expect("reflection parses")
        .expect("reflection is present");
    assert_eq!(library.functions.len(), 1);
    assert_eq!(library.functions[0].unmangled_name, "main");
    assert_eq!(library.reflection.constant_buffers.len(), 2);
    let globals = &library.reflection.constant_buffers[0];
    assert_eq!((globals.register, globals.space), (0, 0));
    let LayoutType::Struct {
        size: globals_size, ..
    } = &globals.layout
    else {
        panic!("expected struct");
    };
    assert_eq!(*globals_size, 32, "globals size");
    let (origin_offset, origin) = member(&globals.layout, 0);
    assert_eq!(origin_offset, 0);
    assert!(f32vec(origin, 3));
    let (radius_offset, radius) = member(&globals.layout, 1);
    assert_eq!(radius_offset, 12);
    assert!(matches!(radius, LayoutType::Scalar(_)));
    let (count_offset, count) = member(&globals.layout, 2);
    assert_eq!(count_offset, 16);
    assert!(matches!(
        count,
        LayoutType::Scalar(lampas_shader::interface::ScalarType {
            kind: ScalarKind::UnsignedInt,
            width: 32
        })
    ));
    let per_ray = &library.reflection.constant_buffers[1];
    assert_eq!((per_ray.register, per_ray.space), (1, 3));
    let LayoutType::Struct {
        size: per_ray_size, ..
    } = &per_ray.layout
    else {
        panic!("expected struct");
    };
    assert_eq!(*per_ray_size, 128, "per ray size");
    let (inner_offset, inner) = member(&per_ray.layout, 0);
    assert_eq!(inner_offset, 0);
    let LayoutType::Struct {
        members: inner_members,
        size: inner_size,
        ..
    } = inner
    else {
        panic!("expected inner struct, got {inner:?}");
    };
    assert_eq!(*inner_size, 112, "inner struct size");
    assert_eq!(inner_members.len(), 3);
    assert_eq!(inner_members[0].offset, 0);
    assert_eq!(inner_members[1].offset, 16);
    let LayoutType::Array {
        stride,
        length,
        element,
    } = &inner_members[1].ty
    else {
        panic!(
            "expected matrix columns array, got {:?}",
            inner_members[1].ty
        );
    };
    assert_eq!((*stride, *length), (16, Some(4)));
    assert!(f32vec(element, 4));
    assert_eq!(inner_members[2].offset, 80);
    let LayoutType::Array { stride, length, .. } = &inner_members[2].ty else {
        panic!("expected int array, got {:?}", inner_members[2].ty);
    };
    assert_eq!((*stride, *length), (16, Some(2)));
    let (uv_offset, uv) = member(&per_ray.layout, 1);
    assert_eq!(uv_offset, 112);
    assert!(f32vec(uv, 2));
}
