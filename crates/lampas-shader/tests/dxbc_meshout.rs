use lampas_shader::dxbc::meshout::instrument_vertex_output;
use lampas_shader::dxbc::meshstage::{
    domain_stage_info, geometry_stage_info, hull_stage_info, instrument_control_output,
    instrument_domain_output, instrument_geometry_output,
};
use lampas_shader::dxbc::signature::output_signature;
use lampas_shader::dxil::meshout::OutputMapping;
use lampas_shader::interface::MeshBuiltIn;
use lampas_shader::output_mirror::GeometryAddressing;

const HS: &[u8] = include_bytes!("fixtures/d3d_geometry_probe_hs.cso");
const GS: &[u8] = include_bytes!("fixtures/d3d_geometry_probe_gs.cso");
const DS: &[u8] = include_bytes!("fixtures/d3d_geometry_probe_ds.cso");

fn signature_chunk(elements: &[(u32, u32, u32, u32, u32, u8, u8)], names: &[&str]) -> Vec<u8> {
    let count = elements.len() as u32;
    let mut chunk = Vec::new();
    chunk.extend_from_slice(&count.to_le_bytes());
    chunk.extend_from_slice(&8u32.to_le_bytes());
    let strings_base = 8 + elements.len() * 24;
    let mut strings = Vec::new();
    let mut name_offsets = Vec::new();
    for name in names {
        name_offsets.push((strings_base + strings.len()) as u32);
        strings.extend_from_slice(name.as_bytes());
        strings.push(0);
        while !strings.len().is_multiple_of(4) {
            strings.push(0);
        }
    }
    for (index, (_, semantic_index, system_value, component, register, mask, written)) in
        elements.iter().enumerate()
    {
        chunk.extend_from_slice(&name_offsets[index].to_le_bytes());
        chunk.extend_from_slice(&semantic_index.to_le_bytes());
        chunk.extend_from_slice(&system_value.to_le_bytes());
        chunk.extend_from_slice(&component.to_le_bytes());
        chunk.extend_from_slice(&register.to_le_bytes());
        let packed = u32::from(*mask) | (u32::from(*written) << 8);
        chunk.extend_from_slice(&packed.to_le_bytes());
    }
    chunk.extend_from_slice(&strings);
    chunk
}

fn container(chunks: &[(&[u8; 4], Vec<u8>)]) -> Vec<u8> {
    let header_size = 32 + chunks.len() * 4;
    let mut body = Vec::new();
    let mut offsets = Vec::new();
    for (fourcc, data) in chunks {
        offsets.push(header_size + body.len());
        body.extend_from_slice(*fourcc);
        body.extend_from_slice(&(data.len() as u32).to_le_bytes());
        body.extend_from_slice(data);
        while !body.len().is_multiple_of(4) {
            body.push(0);
        }
    }
    let total = header_size + body.len();
    let mut code = Vec::with_capacity(total);
    code.extend_from_slice(b"DXBC");
    code.extend_from_slice(&[0u8; 16]);
    code.extend_from_slice(&1u32.to_le_bytes());
    code.extend_from_slice(&(total as u32).to_le_bytes());
    code.extend_from_slice(&(chunks.len() as u32).to_le_bytes());
    for offset in offsets {
        code.extend_from_slice(&(offset as u32).to_le_bytes());
    }
    code.extend_from_slice(&body);
    code
}

fn tokens(mut program: Vec<u32>) -> Vec<u32> {
    program[1] = program.len() as u32;
    program
}

fn shader_tokens() -> Vec<u32> {
    tokens(vec![
        0x0001_0040,
        0,
        (4u32 << 24) | 103,
        0x0010_20f2,
        0,
        1,
        (3u32 << 24) | 101,
        0x0010_20f2,
        1,
        (2u32 << 24) | 104,
        1,
        (5u32 << 24) | 54,
        0x0010_20f2,
        0,
        0x0010_0e46,
        0,
        (5u32 << 24) | 54,
        0x0010_20f2,
        1,
        0x0010_0e46,
        0,
        (1u32 << 24) | 62,
    ])
}

fn vertex_shader() -> Vec<u8> {
    let output = signature_chunk(
        &[(0, 0, 1, 3, 0, 0xf, 0xf), (0, 0, 0, 3, 1, 0xf, 0xf)],
        &["SV_Position", "COLOR"],
    );
    let input = signature_chunk(&[(0, 0, 0, 3, 0, 0xf, 0xf)], &["POSITION"]);
    let program: Vec<u8> = shader_tokens()
        .into_iter()
        .flat_map(u32::to_le_bytes)
        .collect();
    container(&[(b"ISGN", input), (b"OSGN", output), (b"SHDR", program)])
}

fn shader_tokens_of(bytecode: &[u8]) -> Vec<u32> {
    let offset = bytecode
        .windows(4)
        .position(|window| window == b"SHEX" || window == b"SHDR")
        .expect("shader chunk");
    let size = u32::from_le_bytes(
        bytecode[offset + 4..offset + 8]
            .try_into()
            .expect("chunk size"),
    ) as usize;
    bytecode[offset + 8..offset + 8 + size]
        .as_chunks::<4>()
        .0
        .iter()
        .map(|word| u32::from_le_bytes(*word))
        .collect()
}

#[test]
fn stripped_dxbc_vertex_output_mirror_instruments_declared_outputs() {
    let code = vertex_shader();
    let instrumented = instrument_vertex_output(
        &code,
        OutputMapping {
            span: 12,
            vertex_base: 4,
            instance_base: 0,
        },
        0,
    )
    .expect("DXBC vertex shader instruments");
    assert_eq!(instrumented.output.stride, 32);
    assert_eq!(instrumented.output.slot.len(), 2);
    assert_eq!(instrumented.output.slot[0].name, "SV_Position");
    assert_eq!(instrumented.output.slot[0].offset, 0);
    assert_eq!(
        instrumented.output.slot[0].built_in(),
        Some(MeshBuiltIn::Position)
    );
    assert_eq!(instrumented.output.slot[1].name, "COLOR");
    assert_eq!(instrumented.output.slot[1].offset, 16);
    assert_eq!(instrumented.output.uav_slot, 7);
    let tokens = shader_tokens_of(&instrumented.bytecode);
    assert_eq!(tokens[0], 0x0001_0050, "shader model is upgraded to 5.0");
    assert_eq!(
        tokens.iter().filter(|token| **token & 0x7ff == 157).count(),
        1,
        "one raw UAV declaration is injected"
    );
    assert_eq!(
        tokens.iter().filter(|token| **token & 0x7ff == 166).count(),
        8,
        "each output component is mirrored with store_raw"
    );
    assert!(instrumented.bytecode.len() > code.len());
}

#[test]
fn stripped_dxbc_hull_control_output_instruments_control_points() {
    let info = hull_stage_info(HS).expect("hull metadata");
    assert_eq!(info.input_control_points, 4);
    assert_eq!(info.output_control_points, 4);
    assert_eq!(info.domain, 3);
    assert_eq!(info.partitioning, 4);
    assert_eq!(info.output_primitive, 3);
    assert_eq!(info.max_tess_factor, 64.0);
    let instrumented = instrument_control_output(HS, 4, 0).expect("hull mirror");
    assert_eq!(instrumented.output.stride, 32);
    assert_eq!(instrumented.output.slot.len(), 2);
    assert_eq!(instrumented.output.slot[0].name, "SV_Position");
    assert_eq!(instrumented.output.uav_slot, 7);
    assert_ne!(instrumented.bytecode, HS);
    assert_eq!(
        output_signature(&instrumented.bytecode)
            .expect("mirrored signature")
            .parameter
            .len(),
        2
    );
}

#[test]
fn stripped_dxbc_geometry_and_domain_output_mirrors_use_shared_layouts() {
    let geometry = geometry_stage_info(GS).expect("geometry metadata");
    assert_eq!(geometry.input_primitive, 3);
    assert_eq!(geometry.max_vertex_count, 3);
    assert_eq!(geometry.output_stream_mask, 1);
    assert_eq!(geometry.output_topology, 5);
    let primitive = instrument_geometry_output(
        GS,
        GeometryAddressing::Primitive {
            input_primitives: 2,
        },
        0,
    )
    .expect("geometry mirror");
    assert_eq!(primitive.output.stride, 32);
    assert_eq!(primitive.output.slot.len(), 2);
    assert_eq!(primitive.max_vertices, 3);
    assert!(!primitive.ticketed);
    assert_eq!(primitive.capacity, 2);
    assert_eq!(primitive.slot_count, 6);
    assert_eq!(primitive.data_offset, 0);
    assert_eq!(primitive.metadata_offset, 6 * 32);
    assert_eq!(primitive.metadata_bytes, 6 * 4 + 4);
    assert_eq!(primitive.output.uav_slot, 7);
    assert_eq!(primitive.output_topology, 5);
    let ticket = instrument_geometry_output(GS, GeometryAddressing::Ticket { capacity: 12 }, 0)
        .expect("ticketed geometry mirror");
    assert!(ticket.ticketed);
    assert_eq!(ticket.data_offset, 256);
    assert_eq!(ticket.slot_count, 13 * 3);
    assert_eq!(ticket.metadata_offset, 256 + 13 * 3 * 32);
    assert_ne!(ticket.bytecode, GS);

    let domain = domain_stage_info(DS).expect("domain metadata");
    assert_eq!(domain.domain, 3);
    assert_eq!(domain.input_control_points, 4);
    assert_eq!(domain.outer.len(), 4);
    assert_eq!(domain.inner.len(), 2);
    assert_eq!(
        domain
            .outer
            .iter()
            .map(|factor| (factor.index, factor.register, factor.system_value))
            .collect::<Vec<_>>(),
        vec![(0, 0, 11), (1, 1, 12), (2, 2, 13), (3, 3, 14)]
    );
    assert_eq!(
        domain
            .inner
            .iter()
            .map(|factor| (factor.index, factor.register, factor.system_value))
            .collect::<Vec<_>>(),
        vec![(0, 4, 15), (1, 5, 16)]
    );
    let domain_mirror = instrument_domain_output(DS, 100, 0).expect("domain mirror");
    assert_eq!(domain_mirror.output.stride, 32);
    assert_eq!(domain_mirror.output.slot.len(), 2);
    assert_eq!(domain_mirror.capacity, 100);
    assert_eq!(domain_mirror.data_offset, 256);
    assert_eq!(domain_mirror.meta_offset, 256 + 100 * 32);
    assert_eq!(domain_mirror.meta_stride, 40);
    assert_eq!(domain_mirror.buffer_bytes, 256u64 + 100 * 32 + 100 * 40);
    assert_eq!(domain_mirror.output.uav_slot, 7);
    assert_ne!(domain_mirror.bytecode, DS);
    let tokens = shader_tokens_of(&domain_mirror.bytecode);
    assert_eq!(
        tokens.iter().filter(|token| **token & 0x7ff == 97).count(),
        6,
        "domain shader declares all six tessellation factors"
    );
}

#[test]
fn stripped_dxbc_vertex_output_respects_reserved_uav_slots() {
    let code = vertex_shader();
    let instrumented = instrument_vertex_output(
        &code,
        OutputMapping {
            span: 1,
            vertex_base: 0,
            instance_base: 0,
        },
        (1 << 7) | (1 << 6),
    )
    .expect("DXBC vertex shader instruments");
    assert_eq!(instrumented.output.uav_slot, 5);
}
