use lampas_shader::Error;
use lampas_shader::msl::{TraceConfig, instrument};
use lampas_shader::trace::{Invocation, MAX_CAPACITY, ScalarKind, TraceStage};

fn fragment_config() -> TraceConfig {
    TraceConfig {
        function: "shade".to_owned(),
        stage: TraceStage::Fragment,
        invocation: Invocation::Fragment { x: 3, y: 4 },
        capacity: 16,
        reserved_buffers: Vec::new(),
    }
}

#[test]
fn fragment_traces_scalars_assignments_and_vectors() {
    let source = r#"
#include <metal_stdlib>
using namespace metal;
struct VertexOut {
    float4 position [[position]];
    float2 uv;
};
fragment float4 shade(VertexOut in [[stage_in]], constant float4 &params [[buffer(3)]]) {
    float d = length(in.uv);
    int i = 0;
    bool flag = d > 0.5;
    float2 uv2 = in.uv * 2.0;
    uint mask = 3u;
    for (int k = 0; k < 2; ++k) {
        float t = d + float(k);
        uv2.x = t;
    }
    if (flag) {
        d = d + params.x;
    } else {
        d = 0.0;
    }
    d += 1.0;
    unsigned long big = 7ul;
    return float4(uv2, d, 1.0);
}
"#;
    let result = instrument(source, &fragment_config()).unwrap();
    assert_eq!(result.buffer_index, 0);
    assert_eq!(result.capacity, 16);
    assert!(
        result.source.starts_with("#include <metal_stdlib>\n"),
        "{}",
        result.source
    );
    assert!(result.source.contains("[[buffer(0)]]"));
    assert!(
        result
            .source
            .contains("constant float4 &params [[buffer(3)]]")
    );
    assert!(
        result.source.contains(
            "bool __lampas_trace_match = (((in.position).x >= 3.0f && (in.position).x < 4.0f) && ((in.position).y >= 4.0f && (in.position).y < 5.0f));"
        ),
        "{}",
        result.source
    );
    assert!(
        result
            .source
            .contains("metal::uint __lampas_trace_count = 0u;")
    );
    assert!(result.source.contains("float d = length(in.uv);{"));
    assert!(result.source.contains("as_type<metal::uint>(float(d))"));
    assert!(result.source.contains("as_type<metal::uint>(int(i))"));
    assert!(result.source.contains("((flag) ? 1u : 0u)"));
    assert!(result.source.contains(
        "__lampas_trace_buffer[__lampas_trace_base + 2u] = as_type<metal::uint>(float(uv2.x));"
    ));
    assert!(result.source.contains(
        "__lampas_trace_buffer[__lampas_trace_base + 3u] = as_type<metal::uint>(float(uv2.y));"
    ));
    assert!(result.source.contains("metal::ulong __lampas_trace_bits_"));
    assert!(result.source.contains(" >> 32u)"));
    let kinds: Vec<(String, ScalarKind, u32)> = result
        .points
        .iter()
        .map(|point| (point.instruction.clone(), point.kind, point.components))
        .collect();
    assert_eq!(
        kinds,
        vec![
            (
                "float d = length(in.uv);".to_owned(),
                ScalarKind::Float32,
                1
            ),
            ("int i = 0;".to_owned(), ScalarKind::Int32, 1),
            ("bool flag = d > 0.5;".to_owned(), ScalarKind::Bool, 1),
            (
                "float2 uv2 = in.uv * 2.0;".to_owned(),
                ScalarKind::Float32,
                2
            ),
            ("uint mask = 3u;".to_owned(), ScalarKind::Uint32, 1),
            ("float t = d + float(k);".to_owned(), ScalarKind::Float32, 1),
            ("uv2.x = t;".to_owned(), ScalarKind::Float32, 2),
            ("d = d + params.x;".to_owned(), ScalarKind::Float32, 1),
            ("d = 0.0;".to_owned(), ScalarKind::Float32, 1),
            ("d += 1.0;".to_owned(), ScalarKind::Float32, 1),
            ("unsigned long big = 7ul;".to_owned(), ScalarKind::Uint64, 1),
        ]
    );
    for (index, point) in result.points.iter().enumerate() {
        assert_eq!(point.result_id as usize, index);
    }
}

#[test]
fn vertex_inserts_missing_builtins_and_reserves_descriptor_buffers() {
    let source = r#"
#include <metal_stdlib>
using namespace metal;
struct VIn {
    float3 pos [[attribute(0)]];
};
vertex float4 vs(VIn in [[stage_in]], constant Params &p [[buffer(1)]]) {
    float x = in.pos.x;
    return float4(x, 0.0, 0.0, 1.0);
}
"#;
    let result = instrument(
        source,
        &TraceConfig {
            function: "vs".to_owned(),
            stage: TraceStage::Vertex,
            invocation: Invocation::Vertex {
                vertex: 5,
                instance: 2,
            },
            capacity: 8,
            reserved_buffers: vec![0, 1, 2],
        },
    )
    .unwrap();
    assert_eq!(result.buffer_index, 3);
    assert!(
        result
            .source
            .contains("device metal::uint* __lampas_trace_buffer [[buffer(3)]]")
    );
    assert!(
        result
            .source
            .contains("metal::uint __lampas_trace_vertex_id [[vertex_id]]")
    );
    assert!(
        result
            .source
            .contains("metal::uint __lampas_trace_instance_id [[instance_id]]")
    );
    assert!(result.source.contains(
        "bool __lampas_trace_match = (metal::uint(__lampas_trace_vertex_id) == 5u && metal::uint(__lampas_trace_instance_id) == 2u);"
    ));
    assert_eq!(result.points.len(), 1);
    assert_eq!(result.points[0].instruction, "float x = in.pos.x;");
}

#[test]
fn stage_in_struct_position_parameter_and_compute_guards() {
    let fragment_source = r#"
#include <metal_stdlib>
using namespace metal;
struct Out {
    float4 pos [[position]];
    float4 color;
};
fragment float4 fs(Out in [[stage_in]]) {
    float4 c = in.color;
    return c;
}
"#;
    let fragment = instrument(
        fragment_source,
        &TraceConfig {
            function: "fs".to_owned(),
            stage: TraceStage::Fragment,
            invocation: Invocation::Fragment { x: 0, y: 0 },
            capacity: 4,
            reserved_buffers: Vec::new(),
        },
    )
    .unwrap();
    assert!(fragment.source.contains("(in.pos).x >= 0.0f"));
    assert!(fragment.source.contains("(in.pos).x < 1.0f"));
    assert_eq!(fragment.points.len(), 1);
    assert_eq!(fragment.points[0].components, 4);
    assert!(fragment.source.contains(
        "__lampas_trace_buffer[__lampas_trace_base + 5u] = as_type<metal::uint>(float(c.w));"
    ));

    let direct_fragment = instrument(
        r#"
fragment float4 fs(float4 p [[position]]) {
    float x = p.x;
    return float4(x);
}
"#,
        &TraceConfig {
            function: "fs".to_owned(),
            stage: TraceStage::Fragment,
            invocation: Invocation::Fragment { x: 2, y: 1 },
            capacity: 4,
            reserved_buffers: Vec::new(),
        },
    )
    .unwrap();
    assert!(direct_fragment.source.contains("(p).x >= 2.0f"));
    assert!(!direct_fragment.source.contains("__lampas_trace_position"));

    let compute_source = r#"
#include <metal_stdlib>
using namespace metal;
[[kernel]] void cs(uint3 gid [[thread_position_in_grid]], device float* out [[buffer(0)]]) {
    float v = out[gid.x];
    out[gid.x] = v * 2.0;
}
"#;
    let compute = instrument(
        compute_source,
        &TraceConfig {
            function: "cs".to_owned(),
            stage: TraceStage::Compute,
            invocation: Invocation::Compute { x: 4, y: 5, z: 6 },
            capacity: 4,
            reserved_buffers: Vec::new(),
        },
    )
    .unwrap();
    assert_eq!(compute.buffer_index, 1);
    assert!(compute.source.contains(
        "bool __lampas_trace_match = (metal::uint((gid).x) == 4u && metal::uint((gid).y) == 5u && metal::uint((gid).z) == 6u);"
    ));
    assert_eq!(compute.points.len(), 1);
    assert_eq!(compute.points[0].instruction, "float v = out[gid.x];");

    let implicit_compute = instrument(
        r#"
kernel void cs(device float* out [[buffer(0)]]) {
    float v = out[0];
}
"#,
        &TraceConfig {
            function: "cs".to_owned(),
            stage: TraceStage::Compute,
            invocation: Invocation::Compute { x: 1, y: 0, z: 0 },
            capacity: 4,
            reserved_buffers: Vec::new(),
        },
    )
    .unwrap();
    assert!(
        implicit_compute
            .source
            .contains("metal::uint3 __lampas_trace_gid [[thread_position_in_grid]]")
    );
    assert!(
        implicit_compute
            .source
            .contains("metal::uint((__lampas_trace_gid).x) == 1u")
    );
    assert!(
        implicit_compute
            .source
            .contains("metal::uint((__lampas_trace_gid).y) == 0u")
    );
    assert!(
        implicit_compute
            .source
            .contains("metal::uint((__lampas_trace_gid).z) == 0u")
    );
}

#[test]
fn empty_parameters_multiple_declarators_and_shadowing() {
    let source = r#"
fragment float4 fs() {
    float a = 1.0, b = 2.0;
    float arr[2] = {1.0, 2.0};
    float* pointer = &a;
    pointer = &b;
    Custom unknown = {1.0};
    float x = 1.0;
    {
        int x = 2;
        x += 1;
    }
    x = 3.0;
    return float4(a, b, x, 1.0);
}
"#;
    let result = instrument(
        source,
        &TraceConfig {
            function: "fs".to_owned(),
            stage: TraceStage::Fragment,
            invocation: Invocation::Fragment { x: 0, y: 0 },
            capacity: 8,
            reserved_buffers: Vec::new(),
        },
    )
    .unwrap();
    assert!(result.source.contains(
        "fragment float4 fs(device metal::uint* __lampas_trace_buffer [[buffer(0)]], metal::float4 __lampas_trace_position [[position]])"
    ));
    let points: Vec<(String, ScalarKind)> = result
        .points
        .iter()
        .map(|point| (point.instruction.clone(), point.kind))
        .collect();
    assert_eq!(
        points,
        vec![
            ("float a = 1.0, b = 2.0;".to_owned(), ScalarKind::Float32),
            ("float a = 1.0, b = 2.0;".to_owned(), ScalarKind::Float32),
            ("float x = 1.0;".to_owned(), ScalarKind::Float32),
            ("int x = 2;".to_owned(), ScalarKind::Int32),
            ("x += 1;".to_owned(), ScalarKind::Int32),
            ("x = 3.0;".to_owned(), ScalarKind::Float32),
        ]
    );
    assert!(result.source.contains(
        "__lampas_trace_buffer[__lampas_trace_base + 2u] = as_type<metal::uint>(int(x));"
    ));
    assert!(result.source.contains(
        "__lampas_trace_buffer[__lampas_trace_base + 2u] = as_type<metal::uint>(float(x));"
    ));
}

#[test]
fn rejects_invalid_inputs() {
    let base = TraceConfig {
        function: "main".to_owned(),
        stage: TraceStage::Fragment,
        invocation: Invocation::Fragment { x: 0, y: 0 },
        capacity: 4,
        reserved_buffers: Vec::new(),
    };
    assert!(matches!(
        instrument("", &base),
        Err(Error::MslUnsupported(message)) if message.contains("no fragment entry function main")
    ));
    assert!(matches!(
        instrument(
            "fragment float4 main() { return float4(1.0); }",
            &TraceConfig {
                capacity: 0,
                ..base.clone()
            }
        ),
        Err(Error::TraceCapacity { capacity: 0, .. })
    ));
    assert!(matches!(
        instrument(
            "fragment float4 main() { return float4(1.0); }",
            &TraceConfig {
                capacity: MAX_CAPACITY + 1,
                ..base.clone()
            }
        ),
        Err(Error::TraceCapacity { .. })
    ));
    assert!(matches!(
        instrument(
            "fragment float4 main() { return float4(1.0); }",
            &TraceConfig {
                invocation: Invocation::Vertex {
                    vertex: 0,
                    instance: 0
                },
                ..base.clone()
            }
        ),
        Err(Error::MslUnsupported(message)) if message.contains("does not match")
    ));
    assert!(matches!(
        instrument(
            "vertex float4 main() { float x = 1.0; return float4(x); }",
            &base
        ),
        Err(Error::MslUnsupported(message)) if message.contains("vertex shader, not fragment")
    ));
    assert!(matches!(
        instrument(
            "fragment float4 main() { return float4(1.0); }",
            &base
        ),
        Err(Error::MslUnsupported(message)) if message.contains("no traceable scalar values")
    ));
    assert!(matches!(
        instrument(
            "fragment float4 main() { float x = 1.0; return float4(x); }",
            &TraceConfig {
                stage: TraceStage::RayGeneration,
                invocation: Invocation::Fragment { x: 0, y: 0 },
                ..base.clone()
            }
        ),
        Err(Error::MslUnsupported(message)) if message.contains("ray-generation")
    ));
    assert!(matches!(
        instrument(
            "fragment float4 main() { float x = 1.0; return float4(x); }",
            &TraceConfig {
                reserved_buffers: (0..=30).collect(),
                ..base.clone()
            }
        ),
        Err(Error::MslUnsupported(message)) if message.contains("no free buffer binding index")
    ));
    assert!(matches!(
        instrument("/* unterminated", &base),
        Err(Error::MslMalformed("unterminated block comment"))
    ));
    assert!(matches!(
        instrument(
            "#if 0\n#endif\nfragment float4 main() { float x = 1.0; return float4(x); }",
            &base
        ),
        Err(Error::MslUnsupported(message)) if message.contains("preprocessor conditionals")
    ));
    assert!(matches!(
        instrument(
            "fragment float4 main() { float x = 1.0; return float4(x); }",
            &TraceConfig {
                function: "main".to_owned(),
                stage: TraceStage::Fragment,
                invocation: Invocation::Fragment { x: 0, y: 0 },
                capacity: 4,
                reserved_buffers: vec![0, 2, 4, 6],
            }
        ),
        Ok(result) if result.buffer_index == 1
    ));
    let helper = "static inline float helper(float v [[buffer(5)]]) { return v; }\nfragment float4 main() { float x = 1.0; return float4(x); }";
    let result = instrument(helper, &base);
    assert!(matches!(result, Ok(result) if result.buffer_index == 0));
    assert!(matches!(
        instrument(
            "static inline float helper() { return 1.0; }\nfragment float4 main() { float x = helper(); return float4(x); }",
            &base
        ),
        Ok(result) if result.points.len() == 1
    ));
    let void_params = instrument(
        "fragment float4 main(void) { float x = 1.0; return float4(x); }",
        &base,
    );
    assert!(matches!(
        void_params,
        Err(Error::MslUnsupported(message)) if message.contains("void parameter list")
    ));
    assert!(matches!(
        instrument(
            "fragment float4 main() { float x = 1.0; return float4(x); }",
            &TraceConfig {
                function: "other".to_owned(),
                ..base
            }
        ),
        Err(Error::MslUnsupported(message)) if message.contains("no fragment entry function other")
    ));
}

#[test]
fn ignores_comments_strings_and_preprocessor_and_handles_keywords() {
    let source = r#"
#define helper(x) \
    ((x) + 1.0)
#include <metal_stdlib>
using namespace metal;
// fragment float4 other() { float fake = 1.0; }
/* kernel void fake() { float hidden = 2.0; } */
fragment float4 main() {
    float x = 1.0;
    // float skipped = 2.0;
    x = x + 1.0;
    return float4(x);
}
"#;
    let result = instrument(
        source,
        &TraceConfig {
            function: "main".to_owned(),
            stage: TraceStage::Fragment,
            invocation: Invocation::Fragment { x: 0, y: 0 },
            capacity: 12,
            reserved_buffers: Vec::new(),
        },
    )
    .unwrap();
    let texts: Vec<&str> = result
        .points
        .iter()
        .map(|point| point.instruction.as_str())
        .collect();
    assert_eq!(texts, vec!["float x = 1.0;", "x = x + 1.0;"]);
    assert!(!result.source.contains("float(saved)") && !result.source.contains("(float(skipped))"));
    assert!(
        result
            .source
            .contains("__lampas_trace_buffer[__lampas_trace_base + 0u] = 0u;")
    );
    assert!(
        result
            .source
            .contains("__lampas_trace_buffer[__lampas_trace_base + 0u] = 1u;")
    );
    assert!(result.source.contains("__lampas_trace_slot * 16u"));
}
