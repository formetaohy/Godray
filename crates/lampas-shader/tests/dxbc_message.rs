use lampas_shader::dxbc::message::instrument;
use lampas_shader::dxbc::message::instrument_with_lines;
use lampas_shader::dxbc::spdb::LineTable;
use lampas_shader::message::decode_records;
use lampas_shader::reflect::ShaderStage;
use lampas_shader::trace::ScalarKind;

const PS: &[u8] = include_bytes!("fixtures/dxbc_message_probe.cso");
const PLAIN_PS: &[u8] = include_bytes!("fixtures/dxbc_debug_embedded.cso");
const DOMAIN: &[u8] = include_bytes!("fixtures/dxbc_domain_message_probe.cso");
const FLOW_PDB: &[u8] = include_bytes!("fixtures/dxbc_flow_probe.pdb");

#[test]
fn instruments_dxbc_printf_sites_and_preserves_reflection() {
    let instrumented = instrument(PS, ShaderStage::Fragment, 16)
        .expect("instrumentation")
        .expect("shader has printf");
    assert_eq!(instrumented.sites.len(), 1);
    let site = &instrumented.sites[0];
    assert_eq!(site.site, 0);
    assert_eq!(site.stage, ShaderStage::Fragment);
    assert_eq!(site.format, "pixel %.1f,%.1f red=%.2f count=%d");
    assert_eq!(
        site.arguments
            .iter()
            .map(|argument| (argument.kind, argument.components))
            .collect::<Vec<_>>(),
        vec![
            (ScalarKind::Float32, 1),
            (ScalarKind::Float32, 1),
            (ScalarKind::Float32, 1),
            (ScalarKind::Int32, 1),
        ]
    );
    assert_eq!(instrumented.uav_slot, 7);
    assert!(
        lampas_shader::dxbc::reflect::reflection(&instrumented.bytecode)
            .unwrap()
            .is_some()
    );
    let shifted = instrument(PS, ShaderStage::Fragment, 16)
        .expect("instrumentation")
        .expect("shader has printf");
    assert_eq!(shifted.sites[0].site, 0);
    let mut buffer = vec![0u8; 16 + 16 * 256];
    buffer[0..4].copy_from_slice(&1u32.to_le_bytes());
    buffer[16..20].copy_from_slice(&0u32.to_le_bytes());
    buffer[20..24].copy_from_slice(&(32.5f32.to_bits()).to_le_bytes());
    buffer[24..28].copy_from_slice(&(47.5f32.to_bits()).to_le_bytes());
    buffer[36..40].copy_from_slice(&(32.5f32.to_bits()).to_le_bytes());
    buffer[40..44].copy_from_slice(&(47.5f32.to_bits()).to_le_bytes());
    buffer[44..48].copy_from_slice(&(0.25f32.to_bits()).to_le_bytes());
    buffer[48..52].copy_from_slice(&7u32.to_le_bytes());
    let (records, truncated) = decode_records(&shifted.sites, &buffer, 16).unwrap();
    assert!(!truncated);
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].text, "pixel 32.5,47.5 red=0.25 count=7");
}

#[test]
fn instruments_domain_printf_with_system_value_arguments() {
    let instrumented = instrument(DOMAIN, ShaderStage::TessellationEvaluation, 16)
        .expect("instrumentation")
        .expect("domain shader has printf");
    assert_eq!(instrumented.sites.len(), 1);
    let site = &instrumented.sites[0];
    assert_eq!(site.site, 0);
    assert_eq!(site.stage, ShaderStage::TessellationEvaluation);
    assert_eq!(site.format, "domain patch=%d uv=%.2f,%.2f");
    assert_eq!(
        site.arguments
            .iter()
            .map(|argument| (argument.kind, argument.components))
            .collect::<Vec<_>>(),
        vec![
            (ScalarKind::Int32, 1),
            (ScalarKind::Float32, 1),
            (ScalarKind::Float32, 1),
        ]
    );
    let mut buffer = vec![0u8; 16 + 16 * 256];
    buffer[0..4].copy_from_slice(&1u32.to_le_bytes());
    buffer[16..20].copy_from_slice(&0u32.to_le_bytes());
    buffer[20..24].copy_from_slice(&3u32.to_le_bytes());
    buffer[24..28].copy_from_slice(&(0.25f32.to_bits()).to_le_bytes());
    buffer[28..32].copy_from_slice(&(0.75f32.to_bits()).to_le_bytes());
    buffer[36..40].copy_from_slice(&3u32.to_le_bytes());
    buffer[40..44].copy_from_slice(&(0.25f32.to_bits()).to_le_bytes());
    buffer[44..48].copy_from_slice(&(0.75f32.to_bits()).to_le_bytes());
    let (records, truncated) = decode_records(&instrumented.sites, &buffer, 16).unwrap();
    assert!(!truncated);
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].text, "domain patch=3 uv=0.25,0.75");
}

#[test]
fn dxbc_message_sites_use_external_pdb_source_lines() {
    let table = LineTable::from_lines(
        vec![
            lampas_shader::debug::ShaderLine {
                offset: 0x34,
                file: Some("shaders/message.hlsl".to_owned()),
                line: 42,
                column: 7,
            },
            lampas_shader::debug::ShaderLine {
                offset: 0x94,
                file: Some("shaders/message.hlsl".to_owned()),
                line: 43,
                column: 5,
            },
        ],
        Some("hlsl".to_owned()),
        Some("float4 main() : SV_Target { return 0; }".to_owned()),
    );
    let instrumented = instrument_with_lines(PS, ShaderStage::Fragment, 16, Some(&table))
        .expect("instrumentation")
        .expect("shader has printf");
    let site = &instrumented.sites[0];
    let source = site.source.as_ref().expect("message source location");
    assert_eq!(source.file.as_deref(), Some("shaders/message.hlsl"));
    assert_eq!((source.line, source.column), (42, 7));
    let table = LineTable::parse(FLOW_PDB).expect("line table");
    let instrumented = instrument_with_lines(PS, ShaderStage::Fragment, 16, Some(&table))
        .expect("instrumentation")
        .expect("shader has printf");
    assert!(instrumented.sites[0].source.is_none());
}

#[test]
fn ignores_dxbc_shaders_without_shader_messages() {
    assert!(
        instrument(PLAIN_PS, ShaderStage::Fragment, 16)
            .expect("instrumentation")
            .is_none()
    );
}
