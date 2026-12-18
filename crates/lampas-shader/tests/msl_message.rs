use lampas_shader::Error;
use lampas_shader::message::{HEADER_BYTES, MessageArgument, RECORD_BYTES, decode_records};
use lampas_shader::msl::message::{Config, instrument};
use lampas_shader::trace::{ScalarKind, TraceStage};

const SOURCE: &str = r#"
#include <metal_logging>
#include <metal_stdlib>
using namespace metal;

kernel void log_kernel(
    device float* out [[buffer(0)]],
    metal::uint3 gid [[thread_position_in_grid]]
) {
    os_log_default.log("value=%d f=%.2f", int(gid.x), 1.5f);
    if (gid.x == 0) os_log_default.log_info("vec=%v4hlf", float4(1.0f, 2.0f, 3.0f, 4.0f));
    metal::os_log_default.log("wide=%lld hex=%08x", 1234567890123L, metal::uint(gid.y));
    out[gid.x] = 1.0f;
}
"#;

fn config() -> Config {
    Config {
        function: "log_kernel".to_owned(),
        stage: TraceStage::Compute,
        site_base: 0,
        capacity: 4,
        reserved_buffers: Vec::new(),
    }
}

#[test]
fn instruments_os_log_calls_and_claims_free_buffer() {
    let instrumented = instrument(
        SOURCE,
        &config(),
        &lampas_shader::msl::CompileOptions::default(),
    )
    .expect("instrumented");
    assert_eq!(instrumented.buffer_index, 1);
    assert_eq!(instrumented.sites.len(), 3);
    let sites = &instrumented.sites;
    assert_eq!(sites[0].site, 0);
    assert_eq!(sites[0].stage, lampas_shader::reflect::ShaderStage::Compute);
    assert_eq!(sites[0].format, "value=%d f=%.2f");
    assert_eq!(
        sites[0].arguments,
        vec![
            MessageArgument {
                kind: ScalarKind::Int32,
                components: 1
            },
            MessageArgument {
                kind: ScalarKind::Float32,
                components: 1
            }
        ]
    );
    assert_eq!(sites[1].format, "vec=%v4hlf");
    assert_eq!(
        sites[1].arguments,
        vec![MessageArgument {
            kind: ScalarKind::Float32,
            components: 4
        }]
    );
    assert_eq!(sites[2].format, "wide=%lld hex=%08x");
    assert_eq!(
        sites[2].arguments,
        vec![
            MessageArgument {
                kind: ScalarKind::Int64,
                components: 1
            },
            MessageArgument {
                kind: ScalarKind::Uint32,
                components: 1
            }
        ]
    );
    let source = &instrumented.source;
    assert!(
        source.contains("device metal::uint* __lampas_message_buffer [[buffer(1)]]"),
        "{source}"
    );
    assert!(
        source.contains("metal::atomic_fetch_add_explicit(__lampas_message_atomic, 1u"),
        "{source}"
    );
    assert!(
        source.contains("__lampas_message_buffer + 4u + __lampas_message_0_slot * 64u"),
        "{source}"
    );
    assert!(
        source.contains("if (gid.x == 0) {\n"),
        "single-statement conditional must be wrapped:\n{source}"
    );
    assert!(
        source.contains("os_log_default.log(\"value=%d f=%.2f\", int(gid.x), 1.5f);"),
        "{source}"
    );
    assert!(
        source.contains("metal::os_log_default.log(\"wide=%lld hex=%08x\""),
        "{source}"
    );
}

#[test]
fn records_decode_with_shared_message_formatting() {
    let instrumented = instrument(
        SOURCE,
        &config(),
        &lampas_shader::msl::CompileOptions::default(),
    )
    .expect("instrumented");
    assert_eq!(instrumented.sites.len(), 3);
    let capacity = 4u32;
    let mut bytes = vec![0u8; HEADER_BYTES as usize + capacity as usize * RECORD_BYTES as usize];
    bytes[0..4].copy_from_slice(&3u32.to_le_bytes());
    let write_u32 = |bytes: &mut [u8], offset: usize, value: u32| {
        bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
    };
    let record = HEADER_BYTES as usize;
    write_u32(&mut bytes, record, 0);
    write_u32(&mut bytes, record + 4, 5);
    write_u32(&mut bytes, record + 8, 6);
    write_u32(&mut bytes, record + 12, 0);
    write_u32(&mut bytes, record + 16, 0);
    write_u32(&mut bytes, record + 20, (-7i32) as u32);
    write_u32(&mut bytes, record + 24, 1.25f32.to_bits());

    let second = record + RECORD_BYTES as usize;
    write_u32(&mut bytes, second, 1);
    write_u32(&mut bytes, second + 4, 0);
    write_u32(&mut bytes, second + 8, 0);
    write_u32(&mut bytes, second + 12, 0);
    write_u32(&mut bytes, second + 16, 0);
    for (component, value) in [1.0f32, 2.0, 3.0, 4.0].into_iter().enumerate() {
        write_u32(&mut bytes, second + 20 + component * 4, value.to_bits());
    }

    let third = record + RECORD_BYTES as usize * 2;
    write_u32(&mut bytes, third, 2);
    write_u32(&mut bytes, third + 4, 0);
    write_u32(&mut bytes, third + 8, 7);
    write_u32(&mut bytes, third + 12, 0);
    write_u32(&mut bytes, third + 16, 0);
    let wide = 1234567890123u64;
    write_u32(&mut bytes, third + 20, wide as u32);
    write_u32(&mut bytes, third + 24, (wide >> 32) as u32);
    write_u32(&mut bytes, third + 28, 0x2a);

    let (messages, truncated) =
        decode_records(&instrumented.sites, &bytes, capacity).expect("decoded");
    assert!(!truncated);
    assert_eq!(messages.len(), 3);
    assert_eq!(messages[0].text, "value=-7 f=1.25");
    assert_eq!(
        messages[1].text,
        "vec=1.000000, 2.000000, 3.000000, 4.000000"
    );
    assert_eq!(messages[2].text, "wide=1234567890123 hex=0000002a");
}

#[test]
fn rejects_mismatched_side_effect_and_pointer_arguments() {
    let mismatched = SOURCE.replace(
        "\"value=%d f=%.2f\", int(gid.x), 1.5f",
        "\"value=%d %d\", 1",
    );
    assert!(matches!(
        instrument(
            &mismatched,
            &config(),
            &lampas_shader::msl::CompileOptions::default()
        ),
        Err(Error::MessageFormat(_))
    ));
    let side_effect = SOURCE.replace("int(gid.x), 1.5f", "gid.x++, 1.5f");
    assert!(matches!(
        instrument(
            &side_effect,
            &config(),
            &lampas_shader::msl::CompileOptions::default()
        ),
        Err(Error::MslUnsupported(_))
    ));
    let pointer = SOURCE.replace("\"value=%d f=%.2f\", int(gid.x), 1.5f", "\"%p\", out");
    assert!(matches!(
        instrument(
            &pointer,
            &config(),
            &lampas_shader::msl::CompileOptions::default()
        ),
        Err(Error::MessageUnsupported(_))
    ));
}

#[test]
fn header_stage_uses_vertex_and_fragment_invocation_coordinates() {
    let vertex_source = r#"
#include <metal_stdlib>
using namespace metal;
vertex float4 vs(uint vid [[vertex_id]], uint iid [[instance_id]]) {
    os_log_default.log("v=%u i=%u", vid, iid);
    return float4(0.0f);
}
"#;
    let vertex = instrument(
        vertex_source,
        &Config {
            function: "vs".to_owned(),
            stage: TraceStage::Vertex,
            site_base: 4,
            capacity: 2,
            reserved_buffers: Vec::new(),
        },
        &lampas_shader::msl::CompileOptions::default(),
    )
    .expect("vertex instrumented");
    assert_eq!(vertex.sites[0].site, 4);
    assert!(
        vertex.source.contains("metal::uint(vid)"),
        "{}",
        vertex.source
    );
    assert!(
        vertex.source.contains("metal::uint(iid)"),
        "{}",
        vertex.source
    );

    let fragment_source = r#"
#include <metal_stdlib>
using namespace metal;
fragment float4 fs(float4 position [[position]]) {
    os_log_default.log("p=%.1f", position.x);
    return float4(0.0f);
}
"#;
    let fragment = instrument(
        fragment_source,
        &Config {
            function: "fs".to_owned(),
            stage: TraceStage::Fragment,
            site_base: 0,
            capacity: 2,
            reserved_buffers: Vec::new(),
        },
        &lampas_shader::msl::CompileOptions::default(),
    )
    .expect("fragment instrumented");
    assert!(
        fragment.source.contains("(float)(position).x"),
        "{}",
        fragment.source
    );
}
