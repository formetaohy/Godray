use lampas_frame::tessgen::{
    DomainOrigin, Spacing, TessDomain, TessLevel, TessOutput, TessParameter, VertexOrder,
    coverage_area, segment_count, subdivide, tessellate,
};

fn parameter(
    domain: TessDomain,
    spacing: Spacing,
    outer: [f32; 4],
    inner: [f32; 2],
) -> TessParameter {
    TessParameter {
        domain,
        spacing,
        order: VertexOrder::CounterClockwise,
        origin: DomainOrigin::LowerLeft,
        point_mode: false,
        level: TessLevel { outer, inner },
        max_level: 64.0,
    }
}

fn assert_winding(output: &TessOutput) {
    for corners in &output.triangle {
        let a = output.vertex[corners[0] as usize];
        let b = output.vertex[corners[1] as usize];
        let c = output.vertex[corners[2] as usize];
        let area = (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
        assert!(area >= 0.0, "triangle {corners:?} is not counter-clockwise");
    }
}

fn assert_in_domain(output: &TessOutput) {
    for point in &output.vertex {
        assert!(
            point[0] >= -1e-4 && point[0] <= 1.0 + 1e-4,
            "u out of range: {point:?}"
        );
        assert!(
            point[1] >= -1e-4 && point[1] <= 1.0 + 1e-4,
            "v out of range: {point:?}"
        );
        if output.barycentric {
            assert!(
                point[0] + point[1] <= 1.0 + 1e-4,
                "outside triangle domain: {point:?}"
            );
        }
    }
}

#[test]
fn segment_count_spacing_rules() {
    assert_eq!(segment_count(3.5, Spacing::Equal, 64.0), 4);
    assert_eq!(segment_count(1.0, Spacing::Equal, 64.0), 1);
    assert_eq!(segment_count(0.4, Spacing::Equal, 64.0), 1);
    assert_eq!(segment_count(3.5, Spacing::FractionalEven, 64.0), 4);
    assert_eq!(segment_count(4.0, Spacing::FractionalEven, 64.0), 4);
    assert_eq!(segment_count(4.1, Spacing::FractionalEven, 64.0), 6);
    assert_eq!(segment_count(1.0, Spacing::FractionalEven, 64.0), 2);
    assert_eq!(segment_count(2.1, Spacing::FractionalOdd, 64.0), 3);
    assert_eq!(segment_count(3.0, Spacing::FractionalOdd, 64.0), 3);
    assert_eq!(segment_count(3.1, Spacing::FractionalOdd, 64.0), 5);
    assert_eq!(segment_count(1.0, Spacing::FractionalOdd, 64.0), 1);
    assert_eq!(segment_count(1.4, Spacing::FractionalOdd, 64.0), 3);
}

#[test]
fn equal_spacing_positions() {
    let positions = subdivide(4.0, Spacing::Equal, 64.0);
    assert_eq!(positions.len(), 5);
    assert!((positions[2] - 0.5).abs() < 1e-6);
    let start = positions.first().copied().unwrap_or(1.0);
    let end = positions.last().copied().unwrap_or(0.0);
    assert_eq!(start, 0.0);
    assert_eq!(end, 1.0);
}

#[test]
fn fractional_spacing_is_symmetric_and_monotonic() {
    for spacing in [Spacing::FractionalEven, Spacing::FractionalOdd] {
        let positions = subdivide(5.4, spacing, 64.0);
        let count = positions.len();
        assert!(count >= 3);
        let segment: Vec<f32> = positions.windows(2).map(|pair| pair[1] - pair[0]).collect();
        let half = segment.len() / 2;
        for pair in segment[..half].windows(2) {
            assert!(
                pair[1] >= pair[0] - 1e-5,
                "first half of segments must widen toward the middle: {segment:?}"
            );
        }
        for pair in segment[half..].windows(2) {
            assert!(
                pair[1] <= pair[0] + 1e-5,
                "second half of segments must narrow toward the end: {segment:?}"
            );
        }
        let mut mirrored = segment.clone();
        mirrored.reverse();
        for index in 0..segment.len() {
            assert!(
                (segment[index] - mirrored[index]).abs() < 1e-5,
                "segments must be symmetric: {segment:?}"
            );
        }
    }
}

#[test]
fn fractional_even_exact_integer_is_uniform() {
    let positions = subdivide(4.0, Spacing::FractionalEven, 64.0);
    assert_eq!(positions.len(), 5);
    let spacing = positions[1] - positions[0];
    for pair in positions.windows(2) {
        assert!((pair[1] - pair[0] - spacing).abs() < 1e-5);
    }
}

#[test]
fn quad_level_one_is_two_triangles() {
    let output = tessellate(&parameter(
        TessDomain::Quad,
        Spacing::Equal,
        [1.0, 1.0, 1.0, 1.0],
        [1.0, 1.0],
    ));
    assert_eq!(output.triangle.len(), 2);
    assert!((coverage_area(&output) - 1.0).abs() < 1e-4);
}

#[test]
fn quad_uniform_levels_cover_domain() {
    for level in [2.0f32, 3.0, 4.0, 5.0, 8.0] {
        let output = tessellate(&parameter(
            TessDomain::Quad,
            Spacing::Equal,
            [level, level, level, level],
            [level, level],
        ));
        assert_in_domain(&output);
        assert_winding(&output);
        let area = coverage_area(&output);
        assert!(
            (area - 1.0).abs() < 1e-2,
            "quad level {level} coverage {area} should be 1.0"
        );
    }
}

#[test]
fn quad_inner_one_outer_high() {
    let output = tessellate(&parameter(
        TessDomain::Quad,
        Spacing::Equal,
        [4.0, 4.0, 4.0, 4.0],
        [1.0, 1.0],
    ));
    assert_in_domain(&output);
    assert_winding(&output);
    let area = coverage_area(&output);
    assert!((area - 1.0).abs() < 1e-2, "coverage {area}");
}

#[test]
fn quad_degenerate_inner_u() {
    let output = tessellate(&parameter(
        TessDomain::Quad,
        Spacing::Equal,
        [5.0, 5.0, 5.0, 5.0],
        [2.0, 5.0],
    ));
    assert_in_domain(&output);
    assert_winding(&output);
    let area = coverage_area(&output);
    assert!((area - 1.0).abs() < 1e-2, "coverage {area}");
}

#[test]
fn quad_fractional_outer() {
    let output = tessellate(&parameter(
        TessDomain::Quad,
        Spacing::FractionalEven,
        [3.3, 2.5, 4.7, 5.1],
        [4.0, 4.0],
    ));
    assert_in_domain(&output);
    assert_winding(&output);
    let area = coverage_area(&output);
    assert!((area - 1.0).abs() < 2e-2, "coverage {area}");
}

#[test]
fn triangle_uniform_levels_cover_domain() {
    for level in [2.0f32, 3.0, 4.0, 5.0, 7.0] {
        let output = tessellate(&parameter(
            TessDomain::Triangle,
            Spacing::Equal,
            [level, level, level, 0.0],
            [level, 0.0],
        ));
        assert_in_domain(&output);
        assert_winding(&output);
        let area = coverage_area(&output);
        if (area - 0.5).abs() >= 1e-2 {
            let mut detail = String::new();
            for corners in &output.triangle {
                let mut row = String::new();
                for vertex in corners {
                    let point = output.vertex[*vertex as usize];
                    row.push_str(&format!("({:.3},{:.3}) ", point[0], point[1]));
                }
                detail.push_str(&row);
                detail.push('\n');
            }
            panic!("triangle level {level} coverage {area} should be 0.5\n{detail}");
        }
    }
}

#[test]
fn triangle_level_one_is_single_triangle() {
    let output = tessellate(&parameter(
        TessDomain::Triangle,
        Spacing::Equal,
        [1.0, 1.0, 1.0, 0.0],
        [1.0, 0.0],
    ));
    assert_eq!(output.triangle.len(), 1);
    assert!((coverage_area(&output) - 0.5).abs() < 1e-4);
}

#[test]
fn triangle_inner_one_outer_high() {
    let output = tessellate(&parameter(
        TessDomain::Triangle,
        Spacing::Equal,
        [4.0, 4.0, 4.0, 0.0],
        [1.0, 0.0],
    ));
    assert_in_domain(&output);
    assert_winding(&output);
    let area = coverage_area(&output);
    assert!((area - 0.5).abs() < 1e-2, "coverage {area}");
}

#[test]
fn triangle_fractional_odd() {
    let output = tessellate(&parameter(
        TessDomain::Triangle,
        Spacing::FractionalOdd,
        [3.4, 2.8, 4.2, 0.0],
        [3.0, 0.0],
    ));
    assert_in_domain(&output);
    assert_winding(&output);
}

#[test]
fn isoline_count_and_segments() {
    let output = tessellate(&parameter(
        TessDomain::Isoline,
        Spacing::Equal,
        [3.0, 4.0, 0.0, 0.0],
        [0.0, 0.0],
    ));
    assert_eq!(output.line.len(), 3 * 4);
    assert_in_domain(&output);
    for segment in &output.line {
        let a = output.vertex[segment[0] as usize];
        let b = output.vertex[segment[1] as usize];
        assert!((a[1] - b[1]).abs() < 1e-6, "isoline segments share v");
    }
    let mut distinct_v: Vec<u32> = output
        .vertex
        .iter()
        .map(|point| (point[1] * 1000.0).round() as u32)
        .collect();
    distinct_v.sort_unstable();
    distinct_v.dedup();
    assert_eq!(distinct_v.len(), 3, "no isoline at v = 1");
}

#[test]
fn discard_when_outer_level_nonpositive() {
    let mut input = parameter(
        TessDomain::Quad,
        Spacing::Equal,
        [1.0, 1.0, 1.0, 1.0],
        [4.0, 4.0],
    );
    input.level.outer[2] = 0.0;
    let output = tessellate(&input);
    assert!(output.triangle.is_empty());
    input.level.outer[2] = f32::NAN;
    let output = tessellate(&input);
    assert!(output.triangle.is_empty());
}

#[test]
fn point_mode_emits_points_only() {
    let mut input = parameter(
        TessDomain::Quad,
        Spacing::Equal,
        [3.0, 3.0, 3.0, 3.0],
        [3.0, 3.0],
    );
    input.point_mode = true;
    let output = tessellate(&input);
    assert!(output.triangle.is_empty());
    assert_eq!(output.point.len(), output.vertex.len());
}

#[test]
fn clockwise_order_flips_winding() {
    let mut input = parameter(
        TessDomain::Quad,
        Spacing::Equal,
        [3.0, 3.0, 3.0, 3.0],
        [3.0, 3.0],
    );
    input.order = VertexOrder::Clockwise;
    let output = tessellate(&input);
    for corners in &output.triangle {
        let a = output.vertex[corners[0] as usize];
        let b = output.vertex[corners[1] as usize];
        let c = output.vertex[corners[2] as usize];
        let area = (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
        assert!(area <= 0.0, "triangle should be clockwise");
    }
}

#[test]
fn upper_left_origin_mirrors_v() {
    let mut input = parameter(
        TessDomain::Isoline,
        Spacing::Equal,
        [2.0, 2.0, 0.0, 0.0],
        [0.0, 0.0],
    );
    input.origin = DomainOrigin::UpperLeft;
    let output = tessellate(&input);
    assert_in_domain(&output);
    assert!(
        output.vertex.iter().all(|point| point[1] >= 0.0),
        "upper-left origin keeps coordinates in range"
    );
}
