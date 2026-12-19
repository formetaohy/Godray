use lampas_shader::dxil::meshout::{
    GeometryAddressing, domain_stage_info, geometry_stage_info, hull_stage_info,
    instrument_control_output, instrument_domain_output, instrument_geometry_output,
    instrument_library_control_output, instrument_library_domain_output,
    instrument_library_geometry_output, instrument_library_output, instrument_output,
    library_domain_stage_info, library_geometry_stage_info, library_hull_stage_info,
    specialize_instance_id_ir, specialize_instance_id_library,
};

const VS_IR: &str = include_str!("fixtures/d3d_geometry_probe_vs.ll");
const GS_IR: &str = include_str!("fixtures/d3d_geometry_probe_gs.ll");
const HS_IR: &str = include_str!("fixtures/d3d_geometry_probe_hs.ll");
const DS_IR: &str = include_str!("fixtures/d3d_geometry_probe_ds.ll");
const LIBRARY_IR: &str = include_str!("fixtures/d3d_geometry_library_probe.ll");

#[test]
fn parses_probe_stage_metadata() {
    let geometry = geometry_stage_info(GS_IR).expect("geometry metadata");
    assert_eq!(geometry.input_primitive, 3);
    assert_eq!(geometry.max_vertex_count, 3);
    assert_eq!(geometry.output_stream_mask, 1);
    assert_eq!(geometry.output_topology, 5);
    let hull = hull_stage_info(HS_IR).expect("hull metadata");
    assert_eq!(hull.input_control_points, 4);
    assert_eq!(hull.output_control_points, 4);
    assert_eq!(hull.domain, 3);
    assert_eq!(hull.partitioning, 4);
    assert_eq!(hull.output_primitive, 3);
    assert_eq!(hull.max_tess_factor, 64.0);
    let domain = domain_stage_info(DS_IR).expect("domain metadata");
    assert_eq!(domain.domain, 3);
    assert_eq!(domain.input_control_points, 4);
    assert_eq!(domain.outer.len(), 4);
    assert_eq!(domain.inner.len(), 2);
    assert!(domain.outer.iter().all(|factor| factor.sig_id == 0));
    assert!(domain.inner.iter().all(|factor| factor.sig_id == 1));
}

#[test]
fn instruments_geometry_with_primitive_and_ticket_addressing() {
    let primitive = instrument_geometry_output(
        GS_IR,
        GeometryAddressing::Primitive {
            input_primitives: 2,
        },
        0,
    )
    .expect("primitive addressing");
    assert_eq!(primitive.output.stride, 32);
    assert!(!primitive.ticketed);
    assert_eq!(primitive.max_vertices, 3);
    assert_eq!(primitive.slot_count, 6);
    assert_eq!(primitive.data_offset, 0);
    assert_eq!(primitive.metadata_offset, 6 * 32);
    assert_eq!(primitive.metadata_bytes, 6 * 4 + 4);
    assert!(primitive.ir.contains("@dx.op.primitiveID.i32"));
    assert!(!primitive.ir.contains("@dx.op.atomicBinOp.i32"));
    assert!(primitive.ir.contains("alloca i32"));
    assert!(primitive.ir.contains("dx.op.bufferStore.i32"));
    let ticket = instrument_geometry_output(GS_IR, GeometryAddressing::Ticket { capacity: 12 }, 0)
        .expect("ticket addressing");
    assert!(ticket.ticketed);
    assert_eq!(ticket.data_offset, 256);
    assert_eq!(ticket.slot_count, 13 * 3);
    assert_eq!(ticket.metadata_offset, 256 + 13 * 3 * 32);
    assert!(ticket.ir.contains("@dx.op.atomicBinOp.i32"));
    assert!(!ticket.ir.contains("@dx.op.primitiveID.i32"));
}

#[test]
fn instruments_hull_control_output_and_domain_ticket_mirror() {
    let hull = instrument_control_output(HS_IR, 4, 0).expect("hull mirror");
    assert_eq!(hull.output.stride, 32);
    assert_eq!(hull.output.slot.len(), 2);
    assert!(hull.ir.contains("@dx.op.outputControlPointID.i32"));
    assert!(hull.ir.contains("@dx.op.primitiveID.i32"));
    assert!(hull.ir.contains("%mo.pbase = mul i32 %mo.pid, 4"));
    let domain = instrument_domain_output(DS_IR, 100, 0).expect("domain mirror");
    assert_eq!(domain.capacity, 100);
    assert_eq!(domain.data_offset, 256);
    assert_eq!(domain.meta_offset, 256 + 100 * 32);
    assert_eq!(domain.meta_stride, 40);
    assert_eq!(domain.buffer_bytes, 256u64 + 100 * 32 + 100 * 40);
    assert!(domain.ir.contains("@dx.op.atomicBinOp.i32"));
    assert!(domain.ir.contains("@dx.op.domainLocation.f32"));
    assert!(domain.ir.contains("@dx.op.loadPatchConstant.f32"));
    for row in 0..4 {
        assert!(domain.ir.contains(&format!(
            "@dx.op.loadPatchConstant.f32(i32 104, i32 0, i32 {row}, i8 0)"
        )));
    }
    for row in 0..2 {
        assert!(domain.ir.contains(&format!(
            "@dx.op.loadPatchConstant.f32(i32 104, i32 1, i32 {row}, i8 0)"
        )));
    }
}

#[test]
fn specializes_vertex_instance_id_loads() {
    let specialized = specialize_instance_id_ir(VS_IR, 5)
        .expect("specialization")
        .expect("vertex shader reads instance id");
    assert!(specialized.contains("add i32 0, 5"));
    assert!(!specialized.contains("dx.op.loadInput.i32(i32 4, i32 1,"));
    assert!(specialized.contains("dx.op.loadInput.i32(i32 4, i32 0,"));
    let vertex = instrument_output(
        VS_IR,
        lampas_shader::dxil::meshout::OutputMapping {
            span: 4,
            vertex_base: 1,
            instance_base: 0,
        },
        0,
    )
    .expect("vertex mirror");
    assert_eq!(vertex.output.stride, 32);
    assert!(vertex.ir.contains("sub i32 %mo.vid, 1"));
    assert!(vertex.ir.contains("mul i32 %mo.irel, 4"));
}

#[test]
fn library_exports_resolve_and_instrument_selected_entry_points() {
    let geometry = library_geometry_stage_info(LIBRARY_IR, "gs_main").expect("geometry export");
    assert_eq!(geometry.input_primitive, 3);
    assert_eq!(geometry.max_vertex_count, 3);
    assert_eq!(geometry.output_stream_mask, 1);
    assert_eq!(geometry.output_topology, 5);
    let hull = library_hull_stage_info(LIBRARY_IR, "hs_main").expect("hull export");
    assert_eq!(hull.input_control_points, 4);
    assert_eq!(hull.output_control_points, 4);
    assert_eq!(hull.domain, 3);
    assert_eq!(hull.partitioning, 4);
    assert_eq!(hull.output_primitive, 3);
    assert_eq!(hull.max_tess_factor, 64.0);
    let domain = library_domain_stage_info(LIBRARY_IR, "ds_main").expect("domain export");
    assert_eq!(domain.domain, 3);
    assert_eq!(domain.input_control_points, 4);
    assert_eq!(domain.outer.len(), 4);
    assert_eq!(domain.inner.len(), 2);
    assert!(library_geometry_stage_info(LIBRARY_IR, "vs_main").is_err());
    assert!(library_hull_stage_info(LIBRARY_IR, "gs_main").is_err());
    assert!(library_domain_stage_info(LIBRARY_IR, "hs_main").is_err());

    let vertex = instrument_library_output(
        LIBRARY_IR,
        "vs_main",
        lampas_shader::dxil::meshout::OutputMapping {
            span: 4,
            vertex_base: 1,
            instance_base: 0,
        },
        0,
    )
    .expect("vertex library instrumentation");
    assert_eq!(vertex.output.stride, 32);
    assert!(vertex.ir.contains("sub i32 %mo.vid, 1"));
    assert!(vertex.ir.contains("mul i32 %mo.irel, 4"));
    assert!(vertex.ir.contains("define void @vs_main()"));

    let geometry_mirror = instrument_library_geometry_output(
        LIBRARY_IR,
        "gs_main",
        GeometryAddressing::Ticket { capacity: 12 },
        0,
    )
    .expect("geometry library instrumentation");
    assert!(geometry_mirror.ticketed);
    assert_eq!(geometry_mirror.data_offset, 256);
    assert_eq!(geometry_mirror.slot_count, 13 * 3);
    assert!(geometry_mirror.ir.contains("@dx.op.atomicBinOp.i32"));
    assert_eq!(
        geometry_mirror
            .ir
            .matches("@dx.op.atomicBinOp.i32(i32 78")
            .count(),
        2
    );

    let hull_mirror = instrument_library_control_output(LIBRARY_IR, "hs_main", 4, 0)
        .expect("hull library mirror");
    assert_eq!(hull_mirror.output.stride, 32);
    assert!(hull_mirror.ir.contains("%mo.pbase = mul i32 %mo.pid, 4"));
    assert!(hull_mirror.ir.contains("@dx.op.outputControlPointID.i32"));

    let domain_mirror = instrument_library_domain_output(LIBRARY_IR, "ds_main", 100, 0)
        .expect("domain library mirror");
    assert_eq!(domain_mirror.capacity, 100);
    assert_eq!(domain_mirror.buffer_bytes, 256u64 + 100 * 32 + 100 * 40);
    assert!(domain_mirror.ir.contains("@dx.op.domainLocation.f32"));
    assert!(domain_mirror.ir.contains("@dx.op.loadPatchConstant.f32"));

    let specialized = specialize_instance_id_library(LIBRARY_IR, "vs_main", 7)
        .expect("library specialization")
        .expect("vertex export reads instance id");
    assert_eq!(specialized.matches("add i32 0, 7").count(), 1);
    assert!(!specialized.contains("dx.op.loadInput.i32(i32 4, i32 1,"));
    assert!(specialized.contains("dx.op.loadInput.i32(i32 4, i32 0,"));
    assert!(specialize_instance_id_library(LIBRARY_IR, "gs_main", 0).is_err());
}
