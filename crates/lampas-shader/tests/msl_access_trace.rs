use lampas_shader::msl::access_trace::{Config, instrument};
use lampas_shader::trace::TraceStage;

const SOURCE: &str = r#"
#include <metal_stdlib>
using namespace metal;
kernel void shade(
    device float* output [[buffer(0)]],
    const device float* input [[buffer(1)]],
    texture2d<float, access::read> image [[texture(0)]],
    texture2d<float, access::write> target [[texture(1)]],
    uint gid [[thread_position_in_grid]])
{
    float v = input[gid] + image.read(gid);
    if (v > 0.0) {
        output[gid] = v;
    }
    target.write(float4(v), gid);
}
"#;

#[test]
fn instruments_msl_buffer_and_texture_access_sites() {
    let result = instrument(
        SOURCE,
        &Config {
            function: "shade".to_owned(),
            stage: TraceStage::Compute,
            capacity: 64,
            reserved_buffers: Vec::new(),
        },
        &lampas_shader::msl::CompileOptions::default(),
    )
    .unwrap();
    assert_eq!(result.buffer_index, 2);
    assert_eq!(result.sites, 4);
    assert!(!result.unresolved);
    assert!(
        result
            .source
            .contains("device metal::uint* __lampas_access_buffer [[buffer(2)]]")
    );
    assert!(result.source.contains("namespace __lampas_access_trace"));
    assert!(
        result
            .source
            .contains("__lampas_access_trace::record(__lampas_access_buffer, 6u, 4u, 1u, 1u, 0u);")
    );
    assert!(
        result
            .source
            .contains("__lampas_access_trace::record(__lampas_access_buffer, 6u, 5u, 1u, 0u, 0u);")
    );
    assert!(
        result
            .source
            .contains("__lampas_access_trace::record(__lampas_access_buffer, 6u, 4u, 2u, 0u, 0u);")
    );
    assert!(
        result
            .source
            .contains("__lampas_access_trace::record(__lampas_access_buffer, 6u, 5u, 2u, 1u, 0u);")
    );
}

#[test]
fn instruments_msl_texture_array_elements() {
    let source = r#"
#include <metal_stdlib>
using namespace metal;
fragment float4 shade(
    array<texture2d<float>, 3> textures [[texture(4)]],
    constant uint& index [[buffer(0)]],
    float4 position [[position]])
{
    return textures[index].sample(sampler(), position.xy);
}
"#;
    let result = instrument(
        source,
        &Config {
            function: "shade".to_owned(),
            stage: TraceStage::Fragment,
            capacity: 256,
            reserved_buffers: vec![1],
        },
        &lampas_shader::msl::CompileOptions::default(),
    )
    .unwrap();
    assert_eq!(result.sites, 2);
    assert!(result.source.contains(
        "__lampas_access_trace::record(__lampas_access_buffer, 5u, 5u, 1u, 4u, metal::uint(index));"
    ));
    assert!(
        result
            .source
            .contains("__lampas_access_trace::record(__lampas_access_buffer, 5u, 4u, 1u, 0u, 0u);")
    );
}

#[test]
fn msl_access_trace_keeps_shaders_without_bindings_unchanged() {
    let source = "fragment float4 shade() { return float4(1.0); }";
    let result = instrument(
        source,
        &Config {
            function: "shade".to_owned(),
            stage: TraceStage::Fragment,
            capacity: 64,
            reserved_buffers: Vec::new(),
        },
        &lampas_shader::msl::CompileOptions::default(),
    )
    .unwrap();
    assert_eq!(result.source, source);
    assert_eq!(result.sites, 0);
    assert_eq!(result.buffer_index, 0);
}

#[test]
fn msl_access_trace_marks_read_modify_write_buffers() {
    let source = r#"
#include <metal_stdlib>
using namespace metal;
kernel void shade(device float* out [[buffer(0)]], uint gid [[thread_position_in_grid]])
{
    out[gid] += 1.0;
    out[gid]++;
}
"#;
    let result = instrument(
        source,
        &Config {
            function: "shade".to_owned(),
            stage: TraceStage::Compute,
            capacity: 64,
            reserved_buffers: Vec::new(),
        },
        &lampas_shader::msl::CompileOptions::default(),
    )
    .unwrap();
    assert_eq!(result.sites, 2);
    assert!(
        result
            .source
            .contains("__lampas_access_trace::record(__lampas_access_buffer, 6u, 4u, 3u, 0u, 0u);")
    );
    let access = lampas_shader::access::msl(source, "shade", &Default::default()).unwrap();
    let binding =
        lampas_shader::access::Binding::new(lampas_shader::access::BindingClass::Buffer, 0, 0);
    assert!(access.reads.contains(&binding));
    assert!(access.writes.contains(&binding));
}

#[test]
fn msl_access_trace_marks_escaped_bindings_unresolved() {
    let source = r#"
#include <metal_stdlib>
using namespace metal;
kernel void shade(device float* output [[buffer(0)]], uint gid [[thread_position_in_grid]])
{
    helper(output, gid);
}
"#;
    let result = instrument(
        source,
        &Config {
            function: "shade".to_owned(),
            stage: TraceStage::Compute,
            capacity: 64,
            reserved_buffers: Vec::new(),
        },
        &lampas_shader::msl::CompileOptions::default(),
    )
    .unwrap();
    assert!(result.unresolved);
    assert_eq!(result.sites, 0);
    assert_eq!(result.source, source);
}
