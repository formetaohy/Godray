use std::collections::HashMap;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Spacing {
    Equal,
    FractionalEven,
    FractionalOdd,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TessDomain {
    Triangle,
    Quad,
    Isoline,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum VertexOrder {
    Clockwise,
    CounterClockwise,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DomainOrigin {
    UpperLeft,
    LowerLeft,
}

#[derive(Clone, Debug)]
pub struct TessLevel {
    pub outer: [f32; 4],
    pub inner: [f32; 2],
}

#[derive(Clone, Debug)]
pub struct TessParameter {
    pub domain: TessDomain,
    pub spacing: Spacing,
    pub order: VertexOrder,
    pub origin: DomainOrigin,
    pub point_mode: bool,
    pub level: TessLevel,
    pub max_level: f32,
}

impl TessParameter {
    pub fn discarded(&self) -> bool {
        let relevant = match self.domain {
            TessDomain::Quad => 4,
            TessDomain::Triangle => 3,
            TessDomain::Isoline => 2,
        };
        self.level.outer[..relevant]
            .iter()
            .any(|level| level.is_nan() || *level <= 0.0)
    }
}

#[derive(Clone, Debug)]
pub struct TessOutput {
    pub vertex: Vec<[f32; 2]>,
    pub triangle: Vec<[u32; 3]>,
    pub line: Vec<[u32; 2]>,
    pub point: Vec<u32>,
    pub barycentric: bool,
}

fn clamp_level(level: f32, low: f32, max_level: f32) -> f32 {
    if level.is_nan() {
        return low;
    }
    level.clamp(low, max_level)
}

pub fn segment_count(level: f32, spacing: Spacing, max_level: f32) -> u32 {
    match spacing {
        Spacing::Equal => clamp_level(level, 1.0, max_level).ceil().max(1.0) as u32,
        Spacing::FractionalEven => {
            let clamped = clamp_level(level, 2.0, max_level);
            let mut count = clamped.ceil().max(2.0) as u32;
            if !count.is_multiple_of(2) {
                count += 1;
            }
            count
        }
        Spacing::FractionalOdd => {
            let clamped = clamp_level(level, 1.0, (max_level - 1.0).max(1.0));
            let mut count = clamped.ceil().max(1.0) as u32;
            if count.is_multiple_of(2) {
                count += 1;
            }
            count
        }
    }
}

pub fn subdivide(level: f32, spacing: Spacing, max_level: f32) -> Vec<f32> {
    let count = segment_count(level, spacing, max_level);
    if count == 1 {
        return vec![0.0, 1.0];
    }
    if matches!(spacing, Spacing::Equal) {
        return (0..=count).map(|i| i as f32 / count as f32).collect();
    }
    let parity_low = match spacing {
        Spacing::FractionalEven => 2.0,
        _ => 1.0,
    };
    let clamped = clamp_level(level, parity_low, max_level);
    if clamped >= count as f32 {
        return (0..=count).map(|i| i as f32 / count as f32).collect();
    }
    let f = clamped.max(1.0);
    let long = 1.0 / f;
    let short = ((f - (count as f32 - 2.0)) / (2.0 * f)).max(0.0);
    let mut position = Vec::with_capacity(count as usize + 1);
    position.push(0.0);
    let mut accum = 0.0f32;
    for segment in 0..count {
        let length = if segment == 0 || segment == count - 1 {
            short
        } else {
            long
        };
        accum += length;
        position.push(accum.min(1.0));
    }
    let last = position.len() - 1;
    position[last] = 1.0;
    position
}

fn quantized_key(point: [f32; 2]) -> (i64, i64) {
    (
        (point[0] as f64 * 1e6).round() as i64,
        (point[1] as f64 * 1e6).round() as i64,
    )
}

struct VertexTable {
    vertex: Vec<[f32; 2]>,
    map: HashMap<(i64, i64), u32>,
}

impl VertexTable {
    fn new() -> Self {
        VertexTable {
            vertex: Vec::new(),
            map: HashMap::new(),
        }
    }

    fn emit(&mut self, point: [f32; 2]) -> u32 {
        let key = quantized_key(point);
        if let Some(existing) = self.map.get(&key) {
            return *existing;
        }
        let index = self.vertex.len() as u32;
        self.vertex.push(point);
        self.map.insert(key, index);
        index
    }
}

fn stitch(
    table: &mut VertexTable,
    triangle: &mut Vec<[u32; 3]>,
    outer: &[[f32; 2]],
    inner: &[[f32; 2]],
) {
    if inner.is_empty() {
        return;
    }
    let outer_index: Vec<u32> = outer.iter().map(|point| table.emit(*point)).collect();
    if inner.len() == 1 {
        let center = table.emit(inner[0]);
        for pair in outer_index.windows(2) {
            if pair[0] != pair[1] && pair[0] != center && pair[1] != center {
                triangle.push([pair[0], pair[1], center]);
            }
        }
        return;
    }
    let inner_index: Vec<u32> = inner.iter().map(|point| table.emit(*point)).collect();
    let outer_span = outer_index.len() - 1;
    let inner_span = inner_index.len() - 1;
    let mut outer_pos = 0usize;
    let mut inner_pos = 0usize;
    while outer_pos < outer_span || inner_pos < inner_span {
        let consume_outer = if outer_pos >= outer_span {
            false
        } else if inner_pos >= inner_span {
            true
        } else {
            (outer_pos + 1) * inner_span <= (inner_pos + 1) * outer_span
        };
        if consume_outer {
            let a = outer_index[outer_pos];
            let b = outer_index[outer_pos + 1];
            let c = inner_index[inner_pos];
            if a != b && b != c && a != c {
                triangle.push([a, b, c]);
            }
            outer_pos += 1;
        } else {
            let a = inner_index[inner_pos];
            let b = inner_index[inner_pos + 1];
            let c = outer_index[outer_pos];
            if a != b && b != c && a != c {
                triangle.push([b, a, c]);
            }
            inner_pos += 1;
        }
    }
}

fn inner_treated(level: f32, max_level: f32) -> f32 {
    if clamp_level(level, 1.0, max_level) <= 1.0 {
        1.5f32
    } else {
        level
    }
}

fn quad_boundary_point(edge: usize, t: f32) -> [f32; 2] {
    match edge % 4 {
        0 => [0.0, t],
        1 => [t, 0.0],
        2 => [1.0, 1.0 - t],
        _ => [1.0 - t, 1.0],
    }
}

fn quad_outer_corner(index: usize) -> [f32; 2] {
    match index % 4 {
        0 => [0.0, 0.0],
        1 => [1.0, 0.0],
        2 => [1.0, 1.0],
        _ => [0.0, 1.0],
    }
}

fn generate_quad(parameter: &TessParameter, table: &mut VertexTable, triangle: &mut Vec<[u32; 3]>) {
    let max_level = parameter.max_level;
    let outer_count: Vec<u32> = (0..4)
        .map(|edge| segment_count(parameter.level.outer[edge], parameter.spacing, max_level))
        .collect();
    let inner_m_clamped = clamp_level(parameter.level.inner[0], 1.0, max_level);
    let inner_n_clamped = clamp_level(parameter.level.inner[1], 1.0, max_level);
    if outer_count.iter().all(|count| *count == 1)
        && inner_m_clamped <= 1.0
        && inner_n_clamped <= 1.0
    {
        let corners: Vec<u32> = (0..4)
            .map(|corner| table.emit(quad_outer_corner(corner)))
            .collect();
        triangle.push([corners[0], corners[1], corners[2]]);
        triangle.push([corners[0], corners[2], corners[3]]);
        return;
    }
    let outer_positions: Vec<Vec<f32>> = (0..4)
        .map(|edge| subdivide(parameter.level.outer[edge], parameter.spacing, max_level))
        .collect();
    let y_break = subdivide(
        inner_treated(parameter.level.inner[0], max_level),
        parameter.spacing,
        max_level,
    );
    let x_break = subdivide(
        inner_treated(parameter.level.inner[1], max_level),
        parameter.spacing,
        max_level,
    );
    let m = y_break.len() as u32 - 1;
    let n = x_break.len() as u32 - 1;
    let bottom = y_break[1.min(m as usize)];
    let top = y_break[(m - 1).max(1).min(m) as usize];
    let left = x_break[1.min(n as usize)];
    let right = x_break[(n - 1).max(1).min(n) as usize];
    if m > 2 && n > 2 {
        for row in 1..(m - 1) {
            for column in 1..(n - 1) {
                let a = table.emit([x_break[column as usize], y_break[row as usize]]);
                let b = table.emit([x_break[column as usize + 1], y_break[row as usize]]);
                let c = table.emit([x_break[column as usize + 1], y_break[row as usize + 1]]);
                let d = table.emit([x_break[column as usize], y_break[row as usize + 1]]);
                triangle.push([a, b, c]);
                triangle.push([a, c, d]);
            }
        }
    }
    let degenerate = m <= 2 || n <= 2;
    let center = [x_break[n as usize / 2], y_break[m as usize / 2]];
    let inner_sequence = |edge: usize| -> Vec<[f32; 2]> {
        if degenerate {
            return vec![center];
        }
        match edge % 4 {
            0 => (1..m).map(|row| [left, y_break[row as usize]]).collect(),
            1 => (1..n)
                .map(|column| [x_break[column as usize], bottom])
                .collect(),
            2 => (1..m)
                .rev()
                .map(|row| [right, y_break[row as usize]])
                .collect(),
            _ => (1..n)
                .rev()
                .map(|column| [x_break[column as usize], top])
                .collect(),
        }
    };
    for (edge, positions) in outer_positions.iter().enumerate() {
        let side_outer: Vec<[f32; 2]> = positions
            .iter()
            .map(|t| quad_boundary_point(edge, *t))
            .collect();
        let inner_points = inner_sequence(edge);
        stitch(table, triangle, &side_outer, &inner_points);
    }
}

fn generate_triangle(
    parameter: &TessParameter,
    table: &mut VertexTable,
    triangle: &mut Vec<[u32; 3]>,
) {
    let max_level = parameter.max_level;
    let inner_clamped = clamp_level(parameter.level.inner[0], 1.0, max_level);
    let outer_count: Vec<u32> = (0..3)
        .map(|edge| segment_count(parameter.level.outer[edge], parameter.spacing, max_level))
        .collect();
    if inner_clamped <= 1.0 && outer_count.iter().all(|count| *count == 1) {
        let a = table.emit([0.0, 0.0]);
        let b = table.emit([1.0, 0.0]);
        let c = table.emit([0.0, 1.0]);
        triangle.push([c, b, a]);
        return;
    }
    let treated = inner_treated(parameter.level.inner[0], max_level);
    let n = segment_count(treated, parameter.spacing, max_level).max(1);
    let nf = n as f32;
    let edge_positions: [Vec<f32>; 3] = [
        subdivide(parameter.level.outer[0], parameter.spacing, max_level),
        subdivide(parameter.level.outer[1], parameter.spacing, max_level),
        subdivide(parameter.level.outer[2], parameter.spacing, max_level),
    ];
    let edge_snap = |edge: usize, lattice_t: f32| -> f32 {
        let positions = &edge_positions[edge];
        let segments = positions.len() - 1;
        if segments == 0 {
            return lattice_t;
        }
        let scaled = lattice_t * segments as f32;
        let index = (scaled.round() as usize).min(segments);
        positions[index]
    };
    let mut grid: Vec<Vec<u32>> = Vec::with_capacity(n as usize + 1);
    for j in 0..=n {
        let mut row = Vec::new();
        for i in 0..=(n - j) {
            let u = i as f32 / nf;
            let v = j as f32 / nf;
            let point = if i == 0 && j == 0 {
                [0.0, 0.0]
            } else if j == 0 {
                [edge_snap(1, u), 0.0]
            } else if i == 0 {
                [0.0, edge_snap(0, v)]
            } else if i + j == n {
                let t = edge_snap(2, v);
                [1.0 - t, t]
            } else {
                [u, v]
            };
            row.push(table.emit([
                point[0].clamp(0.0, 1.0),
                point[1].clamp(0.0, 1.0),
            ]));
        }
        grid.push(row);
    }
    for j in 0..n {
        for i in 0..(n - j) {
            let a = grid[j as usize][i as usize];
            let b = grid[j as usize][i as usize + 1];
            let c = grid[(j + 1) as usize][i as usize];
            if a != b && b != c && a != c {
                triangle.push([a, b, c]);
            }
            if i + 1 < n - j {
                let d = grid[(j + 1) as usize][i as usize + 1];
                if b != c && c != d && b != d {
                    triangle.push([b, d, c]);
                }
            }
        }
    }
}

fn generate_isoline(parameter: &TessParameter, table: &mut VertexTable, line: &mut Vec<[u32; 2]>) {
    let max_level = parameter.max_level;
    let line_count = segment_count(parameter.level.outer[0], Spacing::Equal, max_level).max(1);
    let u_positions = subdivide(parameter.level.outer[1], parameter.spacing, max_level);
    for line_index in 0..line_count {
        let v = line_index as f32 / line_count as f32;
        for pair in u_positions.windows(2) {
            let a = table.emit([pair[0], v]);
            let b = table.emit([pair[1], v]);
            if a != b {
                line.push([a, b]);
            }
        }
    }
}

fn orient(point: [f32; 2], origin: DomainOrigin) -> [f32; 2] {
    match origin {
        DomainOrigin::LowerLeft => point,
        DomainOrigin::UpperLeft => [point[0], 1.0 - point[1]],
    }
}

fn signed_area(a: [f32; 2], b: [f32; 2], c: [f32; 2]) -> f32 {
    (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
}

pub fn tessellate(parameter: &TessParameter) -> TessOutput {
    let mut table = VertexTable::new();
    let mut triangle = Vec::new();
    let mut line = Vec::new();
    let mut point = Vec::new();
    let barycentric = matches!(parameter.domain, TessDomain::Triangle);
    if !parameter.discarded() {
        match parameter.domain {
            TessDomain::Quad => generate_quad(parameter, &mut table, &mut triangle),
            TessDomain::Triangle => generate_triangle(parameter, &mut table, &mut triangle),
            TessDomain::Isoline => generate_isoline(parameter, &mut table, &mut line),
        }
    }
    let vertex: Vec<[f32; 2]> = table
        .vertex
        .iter()
        .map(|point| orient(*point, parameter.origin))
        .collect();
    if parameter.point_mode {
        point = (0..vertex.len() as u32).collect();
        triangle.clear();
        line.clear();
    }
    let want_positive = matches!(
        (parameter.order, parameter.origin),
        (VertexOrder::CounterClockwise, DomainOrigin::LowerLeft)
            | (VertexOrder::Clockwise, DomainOrigin::UpperLeft)
    );
    let mut oriented = Vec::new();
    for corners in triangle {
        let a = vertex[corners[0] as usize];
        let b = vertex[corners[1] as usize];
        let c = vertex[corners[2] as usize];
        let positive = signed_area(a, b, c) >= 0.0;
        if positive == want_positive {
            oriented.push(corners);
        } else {
            oriented.push([corners[0], corners[2], corners[1]]);
        }
    }
    TessOutput {
        vertex,
        triangle: oriented,
        line,
        point,
        barycentric,
    }
}

pub fn coverage_area(output: &TessOutput) -> f64 {
    let mut total = 0.0f64;
    for corners in &output.triangle {
        let a = output.vertex[corners[0] as usize];
        let b = output.vertex[corners[1] as usize];
        let c = output.vertex[corners[2] as usize];
        total += signed_area(a, b, c).abs() as f64 / 2.0;
    }
    total
}
