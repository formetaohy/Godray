use lampas_shader::dxbc::signature::output_signature;
use lampas_shader::dxbc::trace::instrument_hull_output;
use lampas_shader::dxbc::{hull_declarations, reads_instance_id};

const HS: &[u8] = include_bytes!("fixtures/d3d_geometry_probe_hs.cso");
const VS: &[u8] = include_bytes!("fixtures/d3d_geometry_probe_vs.cso");

#[test]
fn instruments_dxbc_hull_control_point_outputs() {
    let declarations = hull_declarations(HS).expect("hull declarations");
    assert_eq!(declarations.output_control_points, Some(4));
    assert_eq!(declarations.input_control_points, Some(4));
    let signature = output_signature(HS).expect("hull output signature");
    let mirror = instrument_hull_output(HS, 0).expect("hull mirror");
    assert_eq!(mirror.signature.parameter.len(), signature.parameter.len());
    assert_eq!(mirror.output_control_points, 4);
    assert_eq!(mirror.layout.stride, 32);
    assert_eq!(mirror.uav_slot, 7);
    assert_ne!(mirror.bytecode, HS);
    let mirrored = output_signature(&mirror.bytecode).expect("mirrored signature");
    assert_eq!(mirrored.parameter.len(), signature.parameter.len());
    assert_eq!(mirror.layout.entry.len(), 2);
    assert_eq!(mirror.layout.entry[0].semantic, "SV_Position");
    assert_eq!(mirror.layout.entry[1].semantic, "COLOR");
}

#[test]
fn detects_dxbc_instance_id_declaration() {
    assert!(reads_instance_id(VS));
    assert!(!reads_instance_id(HS));
}
