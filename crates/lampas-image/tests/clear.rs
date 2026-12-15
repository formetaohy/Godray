use lampas_image::ClearValue;

#[test]
fn clear_value_accessors_and_summary_cover_each_variant() {
    assert_eq!(ClearValue::default(), ClearValue::ZERO);
    assert_eq!(ClearValue::ZERO.color(), Some([0.0, 0.0, 0.0, 0.0]));
    assert_eq!(ClearValue::ZERO.depth(), None);
    assert_eq!(ClearValue::ZERO.stencil(), None);
    assert_eq!(
        ClearValue::ZERO.summary(),
        "(0.0000, 0.0000, 0.0000, 0.0000)"
    );

    let float = ClearValue::Float([0.25, -1.5, 3.75, 1.0]);
    assert_eq!(float.color(), Some([0.25, -1.5, 3.75, 1.0]));
    assert_eq!(float.depth(), None);
    assert_eq!(float.stencil(), None);
    assert_eq!(float.summary(), "(0.2500, -1.5000, 3.7500, 1.0000)");

    let uint = ClearValue::Uint([0, 7, 65_535, 1_000_000]);
    assert_eq!(uint.color(), Some([0.0, 7.0, 65_535.0, 1_000_000.0]));
    assert_eq!(uint.depth(), None);
    assert_eq!(uint.stencil(), None);
    assert_eq!(uint.summary(), "(0, 7, 65535, 1000000)");

    let sint = ClearValue::Sint([i32::MIN, -1, 0, i32::MAX]);
    assert_eq!(
        sint.color(),
        Some([f64::from(i32::MIN), -1.0, 0.0, f64::from(i32::MAX),])
    );
    assert_eq!(sint.depth(), None);
    assert_eq!(sint.stencil(), None);
    assert_eq!(sint.summary(), "(-2147483648, -1, 0, 2147483647)");

    let depth_stencil = ClearValue::DepthStencil {
        depth: 0.625,
        stencil: 171,
    };
    assert_eq!(depth_stencil.color(), None);
    assert_eq!(depth_stencil.depth(), Some(0.625));
    assert_eq!(depth_stencil.stencil(), Some(171));
    assert_eq!(depth_stencil.summary(), "depth 0.6250 stencil 171");
}
