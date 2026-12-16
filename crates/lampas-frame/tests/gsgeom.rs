use lampas_frame::gsgeom::{decode_export_geometry, decode_geometry, expand_run};
use lampas_frame::vsgeom::PrimitiveKind;
use lampas_shader::gsout::{
    CURSOR_OFFSET, CUT_BIT, GeometryModes, GeometryTopology, InputPrimitive, InstrumentedGeometry,
    RECORD_BASE_OFFSET, RECORD_DATA_OFFSET, RECORD_INSTANCE_OFFSET, RECORD_INVOCATION_OFFSET,
    RECORD_ORDINAL_OFFSET, RECORD_PRIMITIVE_OFFSET,
};
use lampas_shader::interface::{MeshBuiltIn, ScalarKind, ScalarType};
use lampas_shader::meshout::{LeafKind, OutputLeaf};
use lampas_shader::vsout::VertexSlot;

fn float_scalar() -> ScalarType {
    ScalarType {
        kind: ScalarKind::Float,
        width: 32,
    }
}

fn output(topology: GeometryTopology) -> InstrumentedGeometry {
    let leaf = OutputLeaf {
        path: vec![0],
        offset: 0,
        kind: LeafKind::Vector {
            scalar: float_scalar(),
            count: 4,
        },
        member_built_in: None,
    };
    InstrumentedGeometry {
        spirv: Vec::new(),
        stride: 16,
        record_bytes: RECORD_DATA_OFFSET + 16,
        slot: vec![VertexSlot {
            variable: 1,
            name: "position".to_owned(),
            location: None,
            component: None,
            built_in: Some(MeshBuiltIn::Position),
            flat: false,
            offset: 0,
            leaf: vec![leaf],
        }],
        spec_id: 0,
        mode: GeometryModes {
            input: InputPrimitive::Triangle,
            output: topology,
            invocations: 1,
            max_vertices: 4,
        },
    }
}

struct Builder {
    bytes: Vec<u8>,
    record_bytes: usize,
    cursor: u32,
}

impl Builder {
    fn new(record_bytes: u32, records: u32) -> Self {
        let total = RECORD_BASE_OFFSET as usize + record_bytes as usize * records as usize;
        Builder {
            bytes: vec![0u8; total],
            record_bytes: record_bytes as usize,
            cursor: 0,
        }
    }

    fn record(
        &mut self,
        instance: u32,
        primitive: u32,
        invocation: u32,
        ordinal: u32,
        position: [f32; 4],
    ) {
        let base = RECORD_BASE_OFFSET as usize + self.cursor as usize * self.record_bytes;
        let put = |bytes: &mut [u8], offset: usize, value: u32| {
            bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
        };
        put(
            &mut self.bytes,
            base + RECORD_INSTANCE_OFFSET as usize,
            instance,
        );
        put(
            &mut self.bytes,
            base + RECORD_PRIMITIVE_OFFSET as usize,
            primitive,
        );
        put(
            &mut self.bytes,
            base + RECORD_INVOCATION_OFFSET as usize,
            invocation,
        );
        put(
            &mut self.bytes,
            base + RECORD_ORDINAL_OFFSET as usize,
            ordinal,
        );
        for (component, value) in position.iter().enumerate() {
            let offset = base + RECORD_DATA_OFFSET as usize + component * 4;
            self.bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
        }
        self.cursor += 1;
        self.bytes[CURSOR_OFFSET as usize..CURSOR_OFFSET as usize + 4]
            .copy_from_slice(&self.cursor.to_le_bytes());
    }

    fn cut(&mut self, instance: u32, primitive: u32, invocation: u32, ordinal: u32) {
        self.record(instance, primitive, invocation, ordinal | CUT_BIT, [0.0; 4]);
    }
}

#[test]
fn triangle_strip_expands_with_winding_flip() {
    let output = output(GeometryTopology::TriangleStrip);
    let mut builder = Builder::new(output.record_bytes, 8);
    let strip = [
        [0.0, 0.0, 0.0, 1.0],
        [1.0, 0.0, 0.0, 1.0],
        [0.0, 1.0, 0.0, 1.0],
        [1.0, 1.0, 0.0, 1.0],
    ];
    for (ordinal, position) in strip.iter().enumerate() {
        builder.record(0, 0, 0, ordinal as u32, *position);
    }
    let stream = decode_geometry(&output, &builder.bytes).expect("decoded");
    assert_eq!(stream.vertex.len(), 4);
    let (export, _) = decode_export_geometry(&output, &builder.bytes, 0).expect("export");
    assert_eq!(export.primitive.len(), 2);
    assert_eq!(export.primitive[0].kind, PrimitiveKind::Triangle);
    assert_eq!(export.primitive[0].vertex, vec![0, 1, 2]);
    assert_eq!(
        export.primitive[1].vertex,
        vec![1, 3, 2],
        "odd strip triangles flip winding"
    );
}

#[test]
fn cut_record_flushes_the_strip_run() {
    let output = output(GeometryTopology::TriangleStrip);
    let mut builder = Builder::new(output.record_bytes, 8);
    builder.record(0, 0, 0, 0, [0.0, 0.0, 0.0, 1.0]);
    builder.record(0, 0, 0, 1, [1.0, 0.0, 0.0, 1.0]);
    builder.cut(0, 0, 0, 2);
    builder.record(0, 0, 0, 3, [2.0, 0.0, 0.0, 1.0]);
    builder.record(0, 0, 0, 4, [3.0, 0.0, 0.0, 1.0]);
    builder.record(0, 0, 0, 5, [4.0, 0.0, 0.0, 1.0]);
    builder.cut(0, 0, 0, 6);
    let (export, stream) = decode_export_geometry(&output, &builder.bytes, 0).expect("export");
    assert!(stream.vertex.iter().filter(|vertex| vertex.cut).count() == 2);
    assert_eq!(export.primitive.len(), 1, "the first run is too short");
    assert_eq!(export.primitive[0].vertex, vec![2, 3, 4]);
    assert_eq!(export.position.len(), 5, "cut records carry no vertex data");
}

#[test]
fn instance_filter_selects_one_instance() {
    let output = output(GeometryTopology::LineStrip);
    let mut builder = Builder::new(output.record_bytes, 8);
    builder.record(0, 0, 0, 0, [0.0, 0.0, 0.0, 1.0]);
    builder.record(0, 0, 0, 1, [1.0, 0.0, 0.0, 1.0]);
    builder.record(1, 0, 0, 0, [10.0, 0.0, 0.0, 1.0]);
    builder.record(1, 0, 0, 1, [11.0, 0.0, 0.0, 1.0]);
    let (export, _) = decode_export_geometry(&output, &builder.bytes, 1).expect("export");
    assert_eq!(export.primitive.len(), 1);
    let xs = export.primitive[0]
        .vertex
        .iter()
        .map(|index| export.position[*index as usize][0])
        .collect::<Vec<_>>();
    assert_eq!(xs, vec![10.0, 11.0], "instance one lines only");
    let (first, _) = decode_export_geometry(&output, &builder.bytes, 0).expect("export");
    let xs = first.primitive[0]
        .vertex
        .iter()
        .map(|index| first.position[*index as usize][0])
        .collect::<Vec<_>>();
    assert_eq!(xs, vec![0.0, 1.0]);
}

#[test]
fn primitives_concatenate_in_key_order_regardless_of_record_order() {
    let output = output(GeometryTopology::LineStrip);
    let mut builder = Builder::new(output.record_bytes, 8);
    builder.record(0, 1, 0, 0, [10.0, 0.0, 0.0, 1.0]);
    builder.record(0, 0, 0, 0, [0.0, 0.0, 0.0, 1.0]);
    builder.record(0, 1, 0, 1, [11.0, 0.0, 0.0, 1.0]);
    builder.record(0, 0, 0, 1, [1.0, 0.0, 0.0, 1.0]);
    let (export, _) = decode_export_geometry(&output, &builder.bytes, 0).expect("export");
    assert_eq!(export.primitive.len(), 2);
    let first = export.primitive[0]
        .vertex
        .iter()
        .map(|index| export.position[*index as usize][0])
        .collect::<Vec<_>>();
    assert_eq!(
        first,
        vec![0.0, 1.0],
        "primitive zero exports before primitive one"
    );
    let second = export.primitive[1]
        .vertex
        .iter()
        .map(|index| export.position[*index as usize][0])
        .collect::<Vec<_>>();
    assert_eq!(second, vec![10.0, 11.0]);
}

#[test]
fn points_emit_one_primitive_per_vertex() {
    let output = output(GeometryTopology::Point);
    let mut builder = Builder::new(output.record_bytes, 8);
    builder.record(0, 0, 0, 0, [0.0, 0.0, 0.0, 1.0]);
    builder.record(0, 0, 0, 1, [1.0, 0.0, 0.0, 1.0]);
    let (export, _) = decode_export_geometry(&output, &builder.bytes, 0).expect("export");
    assert_eq!(export.primitive.len(), 2);
    assert!(
        export
            .primitive
            .iter()
            .all(|primitive| primitive.kind == PrimitiveKind::Point)
    );
}

#[test]
fn expand_run_line_strip_pairs_consecutive_vertices() {
    let expanded = expand_run(GeometryTopology::LineStrip, &[0, 1, 2, 3]);
    assert_eq!(expanded, vec![vec![0, 1], vec![1, 2], vec![2, 3]]);
}

#[test]
fn export_mesh_reads_positions_from_record_data() {
    let output = output(GeometryTopology::Point);
    let mut builder = Builder::new(output.record_bytes, 4);
    builder.record(0, 0, 0, 0, [5.0, 6.0, 7.0, 1.0]);
    let (export, stream) = decode_export_geometry(&output, &builder.bytes, 0).expect("export");
    assert_eq!(export.position.len(), 1);
    assert_eq!(export.position[0], [5.0, 6.0, 7.0]);
    assert_eq!(stream.records, 1);
    assert!(!stream.truncated());
}
