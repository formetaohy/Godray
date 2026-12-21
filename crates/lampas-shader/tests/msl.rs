use lampas_shader::Error;
use lampas_shader::msl::{TraceConfig, instrument};
use lampas_shader::trace::{Invocation, MAX_CAPACITY, ScalarKind, TraceStage};

fn fragment_config() -> TraceConfig {
    TraceConfig {
        function: "shade".to_owned(),
        stage: TraceStage::Fragment,
        scope: Invocation::Fragment { x: 3, y: 4 }.into(),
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
    let result = instrument(
        source,
        &fragment_config(),
        &lampas_shader::msl::CompileOptions::default(),
    )
    .unwrap();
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
            (
                "return float4(uv2, d, 1.0);".to_owned(),
                ScalarKind::Float32,
                4
            ),
        ]
    );
    assert!(
        result
            .source
            .contains("auto __lampas_trace_return11 = (float4(uv2, d, 1.0));{")
    );
    for (index, point) in result.points.iter().enumerate() {
        assert_eq!(point.result_id as usize, index);
    }
    assert_eq!(
        result.points[0].source,
        Some(lampas_shader::debug::SourceLocation::new(None, 9, 5))
    );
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
            scope: Invocation::Vertex {
                vertex: 5,
                instance: 2,
            }
            .into(),
            capacity: 8,
            reserved_buffers: vec![0, 1, 2],
        },
        &lampas_shader::msl::CompileOptions::default(),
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
    assert_eq!(result.points.len(), 2);
    assert_eq!(result.points[0].instruction, "float x = in.pos.x;");
    assert_eq!(
        result.points[1].instruction,
        "return float4(x, 0.0, 0.0, 1.0);"
    );
    assert_eq!(result.points[1].components, 4);
    assert!(
        result
            .source
            .contains("auto __lampas_trace_return1 = (float4(x, 0.0, 0.0, 1.0));")
    );
}

#[test]
fn traces_struct_return_fields() {
    let source = r#"
#include <metal_stdlib>
using namespace metal;
struct VertexOut {
    float4 position [[position]];
    float2 uv;
    float weights[2];
};
vertex VertexOut vs(uint vid [[vertex_id]]) {
    VertexOut out;
    out.position = float4(0.0, 0.0, 0.0, 1.0);
    out.uv = float2(0.5, 0.25);
    return out;
}
"#;
    let result = instrument(
        source,
        &TraceConfig {
            function: "vs".to_owned(),
            stage: TraceStage::Vertex,
            scope: Invocation::Vertex {
                vertex: 0,
                instance: 0,
            }
            .into(),
            capacity: 8,
            reserved_buffers: Vec::new(),
        },
        &lampas_shader::msl::CompileOptions::default(),
    )
    .unwrap();
    let points: Vec<(String, ScalarKind, u32)> = result
        .points
        .iter()
        .map(|point| (point.instruction.clone(), point.kind, point.components))
        .collect();
    assert_eq!(
        points,
        vec![
            ("return out;".to_owned(), ScalarKind::Float32, 4),
            ("return out;".to_owned(), ScalarKind::Float32, 2),
        ]
    );
    assert!(
        result
            .source
            .contains("auto __lampas_trace_return0 = (out);")
    );
    assert!(result.source.contains(
        "__lampas_trace_buffer[__lampas_trace_base + 5u] = as_type<metal::uint>(float(__lampas_trace_return0.position.w));"
    ));
    assert!(result.source.contains(
        "__lampas_trace_buffer[__lampas_trace_base + 3u] = as_type<metal::uint>(float(__lampas_trace_return0.uv.y));"
    ));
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
            scope: Invocation::Fragment { x: 0, y: 0 }.into(),
            capacity: 4,
            reserved_buffers: Vec::new(),
        },
        &lampas_shader::msl::CompileOptions::default(),
    )
    .unwrap();
    assert!(fragment.source.contains("(in.pos).x >= 0.0f"));
    assert!(fragment.source.contains("(in.pos).x < 1.0f"));
    assert_eq!(fragment.points.len(), 2);
    assert_eq!(fragment.points[0].components, 4);
    assert!(fragment.source.contains(
        "__lampas_trace_buffer[__lampas_trace_base + 5u] = as_type<metal::uint>(float(c.w));"
    ));
    assert!(
        fragment
            .source
            .contains("auto __lampas_trace_return1 = (c);")
    );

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
            scope: Invocation::Fragment { x: 2, y: 1 }.into(),
            capacity: 4,
            reserved_buffers: Vec::new(),
        },
        &lampas_shader::msl::CompileOptions::default(),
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
            scope: Invocation::Compute { x: 4, y: 5, z: 6 }.into(),
            capacity: 4,
            reserved_buffers: Vec::new(),
        },
        &lampas_shader::msl::CompileOptions::default(),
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
            scope: Invocation::Compute { x: 1, y: 0, z: 0 }.into(),
            capacity: 4,
            reserved_buffers: Vec::new(),
        },
        &lampas_shader::msl::CompileOptions::default(),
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
            scope: Invocation::Fragment { x: 0, y: 0 }.into(),
            capacity: 8,
            reserved_buffers: Vec::new(),
        },
        &lampas_shader::msl::CompileOptions::default(),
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
            (
                "return float4(a, b, x, 1.0);".to_owned(),
                ScalarKind::Float32
            ),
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
        scope: Invocation::Fragment { x: 0, y: 0 }.into(),
        capacity: 4,
        reserved_buffers: Vec::new(),
    };
    assert!(matches!(
        instrument("", &base, &lampas_shader::msl::CompileOptions::default()),
        Err(Error::MslUnsupported(message)) if message.contains("no fragment entry function main")
    ));
    assert!(matches!(
        instrument(
            "fragment float4 main() { return float4(1.0); }",
            &TraceConfig {
                capacity: 0,
                ..base.clone()
            },
            &lampas_shader::msl::CompileOptions::default()
        ),
        Err(Error::TraceCapacity { capacity: 0, .. })
    ));
    assert!(matches!(
        instrument(
            "fragment float4 main() { return float4(1.0); }",
            &TraceConfig {
                capacity: MAX_CAPACITY + 1,
                ..base.clone()
            },
            &lampas_shader::msl::CompileOptions::default()
        ),
        Err(Error::TraceCapacity { .. })
    ));
    assert!(matches!(
        instrument(
            "fragment float4 main() { return float4(1.0); }",
            &TraceConfig {
                scope: Invocation::Vertex {
                    vertex: 0,
                    instance: 0
                }.into(),
                ..base.clone()
            }
        , &lampas_shader::msl::CompileOptions::default()),
        Err(Error::MslUnsupported(message)) if message.contains("does not match")
    ));
    assert!(matches!(
        instrument(
            "vertex float4 main() { float x = 1.0; return float4(x); }",
            &base
        , &lampas_shader::msl::CompileOptions::default()),
        Err(Error::MslUnsupported(message)) if message.contains("vertex shader, not fragment")
    ));
    assert!(matches!(
        instrument("fragment float4 main() { }", &base, &lampas_shader::msl::CompileOptions::default()),
        Err(Error::MslUnsupported(message)) if message.contains("no traceable scalar values")
    ));
    let constant_return = instrument(
        "fragment float4 main() { return float4(1.0); }",
        &base,
        &lampas_shader::msl::CompileOptions::default(),
    )
    .expect("constant return is traced");
    assert_eq!(constant_return.points.len(), 1);
    assert_eq!(constant_return.points[0].components, 4);
    assert!(
        constant_return
            .source
            .contains("auto __lampas_trace_return0 = (float4(1.0));")
    );
    assert!(matches!(
        instrument(
            "fragment float4 main() { float x = 1.0; return float4(x); }",
            &TraceConfig {
                stage: TraceStage::RayGeneration,
                scope: Invocation::Fragment { x: 0, y: 0 }.into(),
                ..base.clone()
            }
        , &lampas_shader::msl::CompileOptions::default()),
        Err(Error::MslUnsupported(message)) if message.contains("ray-generation")
    ));
    assert!(matches!(
        instrument(
            "fragment float4 main() { float x = 1.0; return float4(x); }",
            &TraceConfig {
                reserved_buffers: (0..=30).collect(),
                ..base.clone()
            }
        , &lampas_shader::msl::CompileOptions::default()),
        Err(Error::MslUnsupported(message)) if message.contains("no free buffer binding index")
    ));
    assert!(matches!(
        instrument(
            "/* unterminated",
            &base,
            &lampas_shader::msl::CompileOptions::default()
        ),
        Err(Error::MslMalformed("unterminated block comment"))
    ));
    let conditional = instrument(
        "#if 0\nfragment float4 unused() { return float4(0.0); }\n#endif\nfragment float4 main() { float x = 1.0; return float4(x); }",
        &base,
    &lampas_shader::msl::CompileOptions::default())
    .expect("preprocessor conditionals select the active shader");
    assert!(!conditional.source.contains("unused"));
    assert!(conditional.source.contains("fragment"));
    assert!(!conditional.points.is_empty());
    assert!(matches!(
        instrument(
            "fragment float4 main() { float x = 1.0; return float4(x); }",
            &TraceConfig {
                function: "main".to_owned(),
                stage: TraceStage::Fragment,
                scope: Invocation::Fragment { x: 0, y: 0 }.into(),
                capacity: 4,
                reserved_buffers: vec![0, 2, 4, 6],
            }
        , &lampas_shader::msl::CompileOptions::default()),
        Ok(result) if result.buffer_index == 1
    ));
    let helper = "static inline float helper(float v [[buffer(5)]]) { return v; }\nfragment float4 main() { float x = 1.0; return float4(x); }";
    let result = instrument(
        helper,
        &base,
        &lampas_shader::msl::CompileOptions::default(),
    );
    assert!(matches!(result, Ok(result) if result.buffer_index == 0));
    assert!(matches!(
        instrument(
            "static inline float helper() { return 1.0; }\nfragment float4 main() { float x = helper(); return float4(x); }",
            &base
        , &lampas_shader::msl::CompileOptions::default()),
        Ok(result) if result.points.len() == 2
    ));
    let void_params = instrument(
        "fragment float4 main(void) { float x = 1.0; return float4(x); }",
        &base,
        &lampas_shader::msl::CompileOptions::default(),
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
        , &lampas_shader::msl::CompileOptions::default()),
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
            scope: Invocation::Fragment { x: 0, y: 0 }.into(),
            capacity: 12,
            reserved_buffers: Vec::new(),
        },
        &lampas_shader::msl::CompileOptions::default(),
    )
    .unwrap();
    let texts: Vec<&str> = result
        .points
        .iter()
        .map(|point| point.instruction.as_str())
        .collect();
    assert_eq!(
        texts,
        vec!["float x = 1.0;", "x = x + 1.0;", "return float4(x);"]
    );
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

#[test]
fn object_mesh_and_tile_functions_trace_their_stages() {
    let object_source = r#"
#include <metal_stdlib>
using namespace metal;
struct Payload { float values[4]; };
[[object, max_total_threadgroups_per_mesh_grid(4)]]
void object_main(device float* values [[buffer(1)]], uint3 gid [[thread_position_in_grid]], object_data Payload& payload [[payload]], mesh_grid_properties grid) {
    float v = values[gid.x];
    payload.values[gid.x] = v;
    grid.set_threadgroups_per_grid(uint3(1));
}
"#;
    let object = instrument(
        object_source,
        &TraceConfig {
            function: "object_main".to_owned(),
            stage: TraceStage::Object,
            scope: Invocation::Object { x: 1, y: 2, z: 0 }.into(),
            capacity: 8,
            reserved_buffers: vec![0],
        },
        &lampas_shader::msl::CompileOptions::default(),
    )
    .unwrap();
    assert_eq!(object.buffer_index, 2);
    assert!(object.source.contains(
        "bool __lampas_trace_match = (metal::uint((gid).x) == 1u && metal::uint((gid).y) == 2u && metal::uint((gid).z) == 0u);"
    ));
    assert_eq!(object.points.len(), 1);
    assert_eq!(object.points[0].instruction, "float v = values[gid.x];");

    let mesh_source = r#"
#include <metal_stdlib>
using namespace metal;
struct Vertex { float4 position [[position]]; };
using Mesh = metal::mesh<Vertex, void, 3, 1, metal::topology::triangle>;
[[mesh, max_total_threads_per_threadgroup(8)]]
void mesh_main(device float* values [[buffer(0)]], Mesh output, uint3 gid [[thread_position_in_grid]]) {
    float v = values[gid.x];
    Vertex vertex;
    vertex.position = float4(v);
    output.set_vertex(0, vertex);
}
"#;
    let mesh = instrument(
        mesh_source,
        &TraceConfig {
            function: "mesh_main".to_owned(),
            stage: TraceStage::Mesh,
            scope: Invocation::Mesh { x: 3, y: 4, z: 0 }.into(),
            capacity: 8,
            reserved_buffers: Vec::new(),
        },
        &lampas_shader::msl::CompileOptions::default(),
    )
    .unwrap();
    assert_eq!(mesh.buffer_index, 1);
    assert!(
        mesh.source
            .contains("metal::uint((gid).x) == 3u && metal::uint((gid).y) == 4u")
    );
    assert_eq!(mesh.points.len(), 1);
    assert_eq!(mesh.points[0].instruction, "float v = values[gid.x];");

    let tile_kernel = r#"
#include <metal_stdlib>
using namespace metal;
kernel void tile_main(device float* values [[buffer(0)]], uint2 gid [[thread_position_in_grid]]) {
    float v = values[gid.x];
    values[gid.x] = v;
}
"#;
    let tile = instrument(
        tile_kernel,
        &TraceConfig {
            function: "tile_main".to_owned(),
            stage: TraceStage::Tile,
            scope: Invocation::Tile { x: 2, y: 1, z: 0 }.into(),
            capacity: 8,
            reserved_buffers: Vec::new(),
        },
        &lampas_shader::msl::CompileOptions::default(),
    )
    .unwrap();
    assert_eq!(tile.buffer_index, 1);
    assert!(
        tile.source
            .contains("metal::uint((gid).x) == 2u && metal::uint((gid).y) == 1u")
    );
    assert_eq!(tile.points.len(), 1);

    let tile_fragment = r#"
#include <metal_stdlib>
using namespace metal;
fragment float4 tile_frag(device float* values [[buffer(0)]], uint2 position [[pixel_position_in_tile]]) {
    float v = values[position.x];
    return float4(v);
}
"#;
    let tile_fragment = instrument(
        tile_fragment,
        &TraceConfig {
            function: "tile_frag".to_owned(),
            stage: TraceStage::Tile,
            scope: Invocation::Tile { x: 3, y: 5, z: 0 }.into(),
            capacity: 8,
            reserved_buffers: Vec::new(),
        },
        &lampas_shader::msl::CompileOptions::default(),
    )
    .unwrap();
    assert!(
        tile_fragment
            .source
            .contains("metal::uint((position).x) == 3u && metal::uint((position).y) == 5u"),
        "{}",
        tile_fragment.source
    );

    let mismatch = instrument(
        mesh_source,
        &TraceConfig {
            function: "mesh_main".to_owned(),
            stage: TraceStage::Object,
            scope: Invocation::Object { x: 0, y: 0, z: 0 }.into(),
            capacity: 4,
            reserved_buffers: Vec::new(),
        },
        &lampas_shader::msl::CompileOptions::default(),
    );
    assert!(matches!(
        mismatch,
        Err(Error::MslUnsupported(message)) if message.contains("mesh shader, not object")
    ));
}

#[test]
fn msl_reflection_decodes_buffer_layouts_and_resources() {
    use lampas_shader::binding::BindingKind;
    use lampas_shader::reflect::ShaderStage;
    let source = r#"
#include <metal_stdlib>
using namespace metal;
struct Params {
    float factor;
    float3 color;
    float values[3];
    bool enabled;
};
struct Outer {
    Params params;
    float2 offsets[2];
};
vertex float4 vs(uint vid [[vertex_id]],
                 constant Outer &outer [[buffer(2)]],
                 device float4 *output [[buffer(3)]],
                 texture2d<float> image [[texture(1)]],
                 sampler filter [[sampler(4)]]) {
    float x = outer.params.factor;
    output[vid] = float4(x);
    return image.sample(filter, float2(0.0));
}
"#;
    let reflection = lampas_shader::msl::reflection(
        source,
        "vs",
        &lampas_shader::msl::CompileOptions::default(),
    )
    .unwrap()
    .unwrap();
    assert_eq!(reflection.stage, ShaderStage::Vertex);
    assert_eq!(reflection.constant_buffers.len(), 1);
    let buffer = &reflection.constant_buffers[0];
    assert_eq!(buffer.name, "outer");
    assert_eq!(buffer.register, 2);
    assert_eq!(buffer.layout.type_name(), "Outer");
    assert_eq!(buffer.layout.size(), 64);
    let members = buffer.layout.members();
    assert_eq!(members.len(), 2);
    assert_eq!(members[0].name, "params");
    assert_eq!(members[0].offset, 0);
    assert_eq!(members[0].ty.size(), 48);
    let params = buffer.layout.members()[0].ty.members();
    assert_eq!(params.len(), 4);
    assert_eq!((params[0].name.as_str(), params[0].offset), ("factor", 0));
    assert_eq!((params[1].name.as_str(), params[1].offset), ("color", 16));
    assert_eq!((params[2].name.as_str(), params[2].offset), ("values", 32));
    assert_eq!((params[3].name.as_str(), params[3].offset), ("enabled", 44));
    assert_eq!(params[1].ty.size(), 16);
    assert_eq!(
        params[2].ty,
        lampas_shader::LayoutType::Array {
            element: Box::new(lampas_shader::LayoutType::Scalar(
                lampas_shader::ScalarType {
                    kind: lampas_shader::ScalarKind::Float,
                    width: 32,
                }
            )),
            length: Some(3),
            stride: 4,
        }
    );
    assert_eq!(members[1].name, "offsets");
    assert_eq!(members[1].offset, 48);
    assert_eq!(members[1].ty.size(), 16);
    assert_eq!(reflection.bindings.len(), 4);
    assert_eq!(reflection.bindings[0].name, "outer");
    assert_eq!(reflection.bindings[0].kind, BindingKind::UniformBuffer);
    assert_eq!(reflection.bindings[0].register, 2);
    assert_eq!(reflection.bindings[1].name, "output");
    assert_eq!(
        reflection.bindings[1].kind,
        BindingKind::StorageBuffer { read_only: false }
    );
    assert_eq!(reflection.bindings[1].register, 3);
    assert_eq!(
        reflection.bindings[1].layout,
        Some(lampas_shader::LayoutType::Vector {
            scalar: lampas_shader::ScalarType {
                kind: lampas_shader::ScalarKind::Float,
                width: 32,
            },
            count: 4,
        })
    );
    assert_eq!(
        reflection.bindings[2].kind,
        BindingKind::SampledImage {
            depth: false,
            arrayed: false,
            multisampled: false,
            combined: false,
        }
    );
    assert_eq!(reflection.bindings[2].register, 1);
    assert_eq!(
        reflection.bindings[3].kind,
        BindingKind::Sampler { comparison: false }
    );
    assert_eq!(reflection.bindings[3].register, 4);
    assert!(
        lampas_shader::msl::reflection(
            source,
            "missing",
            &lampas_shader::msl::CompileOptions::default()
        )
        .unwrap()
        .is_none()
    );
}

#[test]
fn msl_preprocess_conditionals_drive_reflection_and_trace() {
    use lampas_shader::binding::BindingKind;
    let source = r#"
#define MODE 1
#if MODE == 1
fragment float4 shade(float4 pos [[position]], constant float4 &active [[buffer(5)]])
#else
fragment float4 shade(float4 pos [[position]], constant float4 &inactive [[buffer(9)]])
#endif
{
#if MODE == 1 && !defined(OTHER)
    float value = active.x;
#elif MODE == 2
    float value = 2.0;
#else
    float value = 0.0;
#endif
    return float4(value);
}
"#;
    let reflection = lampas_shader::msl::reflection(
        source,
        "shade",
        &lampas_shader::msl::CompileOptions::default(),
    )
    .unwrap()
    .unwrap();
    assert_eq!(reflection.bindings.len(), 1);
    assert_eq!(reflection.bindings[0].name, "active");
    assert_eq!(reflection.bindings[0].kind, BindingKind::UniformBuffer);
    assert_eq!(reflection.bindings[0].register, 5);
    let instrumented = instrument(
        source,
        &TraceConfig {
            function: "shade".to_owned(),
            stage: TraceStage::Fragment,
            scope: Invocation::Fragment { x: 1, y: 1 }.into(),
            capacity: 16,
            reserved_buffers: Vec::new(),
        },
        &lampas_shader::msl::CompileOptions::default(),
    )
    .unwrap();
    assert!(!instrumented.points.is_empty());
    assert!(instrumented.source.contains("active.x"));
    assert!(!instrumented.source.contains("inactive"));
    assert!(!instrumented.source.contains("MODE == 2"));
}

#[test]
fn msl_reflection_marks_writable_texture_access() {
    use lampas_shader::binding::BindingKind;
    let source = r#"
#include <metal_stdlib>
using namespace metal;
kernel void write_textures(
    texture2d<float, access::read_write> target [[texture(0)]],
    texture2d<float, access::write> mask [[texture(1)]],
    texture2d<float, access::sample> source [[texture(2)]],
    uint2 gid [[thread_position_in_grid]])
{
    float value = source.sample(sampler(filter::linear), float2(gid)).r;
    target.write(float4(value), gid);
    mask.write(float4(value), gid);
}
"#;
    let reflection = lampas_shader::msl::reflection(
        source,
        "write_textures",
        &lampas_shader::msl::CompileOptions::default(),
    )
    .unwrap()
    .unwrap();
    assert_eq!(reflection.bindings.len(), 3);
    assert_eq!(
        reflection.bindings[0].kind,
        BindingKind::StorageImage { read_only: false }
    );
    assert_eq!(
        reflection.bindings[1].kind,
        BindingKind::StorageImage { read_only: false }
    );
    assert!(matches!(
        reflection.bindings[2].kind,
        BindingKind::SampledImage { .. }
    ));
}

#[test]
fn workgroup_trace_instruments_threadgroup_memory_barriers_and_subgroups() {
    let source = r#"
#include <metal_stdlib>
using namespace metal;
kernel void cs(uint idx [[thread_index_in_threadgroup]],
               uint3 group [[threadgroup_position_in_grid]],
               device uint* out [[buffer(0)]])
{
    threadgroup uint shared_data[32];
    shared_data[idx] = idx + 1u;
    threadgroup_barrier(mem_flags::mem_threadgroup);
    uint value = shared_data[(idx + 1u) & 31u];
    uint total = simd_sum(value);
    threadgroup_barrier(mem_flags::mem_threadgroup);
    out[idx] = total;
}
"#;
    let result = instrument(
        source,
        &TraceConfig {
            function: "cs".to_owned(),
            stage: TraceStage::Compute,
            scope: lampas_shader::trace::TraceScope::Workgroup {
                workgroup: [2, 0, 1],
            },
            capacity: 8,
            reserved_buffers: Vec::new(),
        },
        &lampas_shader::msl::CompileOptions::default(),
    )
    .expect("instrumented workgroup kernel");
    use lampas_shader::trace::{SubgroupOp, TraceAccess, TraceMemory, TraceRole};
    assert_eq!(result.buffer_index, 1);
    assert_eq!(result.buffer_bytes, 10 * 64);
    assert_eq!(result.counter_offset, Some(9 * 64));
    assert_eq!(result.points.len(), 4, "{:?}", result.points);
    assert_eq!(result.points[0].memory, TraceMemory::Workgroup);
    assert_eq!(result.points[0].access, TraceAccess::Write);
    assert_eq!(result.points[1].memory, TraceMemory::Workgroup);
    assert_eq!(result.points[1].access, TraceAccess::Read);
    assert_eq!(
        result.points[2].subgroup.map(|op| op.op),
        Some(SubgroupOp::Add)
    );
    assert_eq!(result.points[2].subgroup.map(|op| op.source), Some(Some(1)));
    assert_eq!(result.points[3].role, TraceRole::SubgroupLane);
    assert!(result.source.contains("[[threadgroup_position_in_grid]]"));
    assert!(result.source.contains("metal::uint((group).x) == 2u"));
    assert!(result.source.contains("metal::uint((group).z) == 1u"));
    assert!(result.source.contains("[[thread_index_in_threadgroup]]"));
    assert!(result.source.contains("[[thread_index_in_simdgroup]]"));
    assert!(result.source.contains("#include <metal_atomic>"));
    assert!(result.source.contains(
        "metal::atomic_fetch_add_explicit(__lampas_trace_counter, 1u, metal::memory_order_relaxed)"
    ));
    assert!(result.source.contains("__lampas_trace_buffer + 144u"));
    assert!(result.source.contains("4294967294u"));
    assert!(
        result
            .source
            .contains("__lampas_trace_buffer[__lampas_trace_base + 1u] = (metal::uint(idx) + 1u);")
    );
    assert_eq!(result.source.matches("4294967294u").count(), 2);
}

#[test]
fn workgroup_trace_links_simdgroup_source_values_and_lanes() {
    let source = r#"
#include <metal_stdlib>
using namespace metal;
kernel void cs(uint idx [[thread_index_in_threadgroup]],
               uint3 group [[threadgroup_position_in_grid]],
               device uint* out [[buffer(0)]])
{
    uint value = idx * 3u;
    uint picked = simd_shuffle(value, 5u);
    uint broadcast = simd_broadcast(value, 0x2u);
    out[idx] = picked + broadcast;
}
"#;
    let result = instrument(
        source,
        &TraceConfig {
            function: "cs".to_owned(),
            stage: TraceStage::Compute,
            scope: lampas_shader::trace::TraceScope::Workgroup {
                workgroup: [0, 0, 0],
            },
            capacity: 8,
            reserved_buffers: Vec::new(),
        },
        &lampas_shader::msl::CompileOptions::default(),
    )
    .expect("instrumented simdgroup kernel");
    use lampas_shader::trace::{SubgroupOp, SubgroupOperation};
    assert_eq!(result.points.len(), 4, "{:?}", result.points);
    assert_eq!(result.points[0].subgroup, None);
    assert_eq!(
        result.points[1].subgroup,
        Some(SubgroupOperation {
            op: SubgroupOp::Shuffle,
            source: Some(0),
            lane: Some(5),
        })
    );
    assert_eq!(
        result.points[2].subgroup,
        Some(SubgroupOperation {
            op: SubgroupOp::Broadcast,
            source: Some(0),
            lane: Some(2),
        })
    );
}

#[test]
fn workgroup_trace_instruments_compound_and_composite_shared_writes() {
    let source = r#"
#include <metal_stdlib>
using namespace metal;
kernel void cs(uint idx [[thread_index_in_threadgroup]],
               uint3 group [[threadgroup_position_in_grid]],
               device float* out [[buffer(0)]])
{
    threadgroup uint shared_data[32];
    threadgroup float4 shared_vec[4];
    shared_data[idx] = idx + 1u;
    shared_data[idx] += 2u;
    shared_vec[0].x = 1.5f;
    shared_vec[0].y += 0.5f;
    out[idx] = float(shared_data[idx]) + shared_vec[0].x;
}
"#;
    let result = instrument(
        source,
        &TraceConfig {
            function: "cs".to_owned(),
            stage: TraceStage::Compute,
            scope: lampas_shader::trace::TraceScope::Workgroup {
                workgroup: [0, 0, 0],
            },
            capacity: 8,
            reserved_buffers: Vec::new(),
        },
        &lampas_shader::msl::CompileOptions::default(),
    )
    .expect("instrumented composite shared writes");
    use lampas_shader::trace::{ScalarKind, TraceAccess, TraceMemory};
    assert_eq!(result.points.len(), 4, "{:?}", result.points);
    for point in &result.points {
        assert_eq!(point.memory, TraceMemory::Workgroup);
        assert_eq!(point.access, TraceAccess::Write);
    }
    assert_eq!(result.points[0].kind, ScalarKind::Uint32);
    assert_eq!(result.points[1].kind, ScalarKind::Uint32);
    assert_eq!(result.points[2].kind, ScalarKind::Float32);
    assert_eq!(result.points[2].components, 1);
    assert_eq!(result.points[3].kind, ScalarKind::Float32);
    assert_eq!(result.points[3].components, 1);
    assert!(
        result
            .source
            .contains("auto __lampas_trace_shared1 = (shared_data[idx]);")
    );
    assert!(
        result
            .source
            .contains("auto __lampas_trace_shared2 = (1.5f);")
    );
    assert!(
        result
            .source
            .contains("auto __lampas_trace_shared3 = (shared_vec[0].y);")
    );
}

#[test]
fn msl_reflection_decodes_bfloat_and_packed_numeric_formats() {
    use lampas_shader::{LayoutType, ScalarKind, ScalarType};
    let source = r#"
#include <metal_stdlib>
using namespace metal;
struct Encoded {
    bfloat scale;
    bfloat3 direction;
    packed_numeric_type<metal_fp4_e2m1_format, 8> weights;
    packed_numeric_type<metal_fp8_e5m2_format, 4> codes;
    vec<bfloat, 2> pair;
};
kernel void cs(constant Encoded &params [[buffer(0)]], device float* out [[buffer(1)]]) {
    out[0] = float(params.scale);
}
"#;
    let reflection = lampas_shader::msl::reflection(
        source,
        "cs",
        &lampas_shader::msl::CompileOptions::default(),
    )
    .unwrap()
    .unwrap();
    let buffer = &reflection.constant_buffers[0];
    assert_eq!(buffer.layout.type_name(), "Encoded");
    let members = buffer.layout.members();
    assert_eq!(members.len(), 5);
    assert_eq!(
        members[0].ty,
        LayoutType::Scalar(ScalarType {
            kind: ScalarKind::BFloat16,
            width: 16,
        })
    );
    assert_eq!((members[0].offset, members[0].ty.size()), (0, 2));
    assert_eq!(
        members[1].ty,
        LayoutType::Padded {
            inner: Box::new(LayoutType::Vector {
                scalar: ScalarType {
                    kind: ScalarKind::BFloat16,
                    width: 16,
                },
                count: 3,
            }),
            size: 8,
            align: 8,
        }
    );
    assert_eq!(members[1].offset, 8);
    assert_eq!(
        members[2].ty,
        LayoutType::Vector {
            scalar: ScalarType {
                kind: ScalarKind::Float4E2M1,
                width: 4,
            },
            count: 8,
        }
    );
    assert_eq!((members[2].offset, members[2].ty.size()), (16, 4));
    assert_eq!(
        members[3].ty,
        LayoutType::Vector {
            scalar: ScalarType {
                kind: ScalarKind::Float8E5M2,
                width: 8,
            },
            count: 4,
        }
    );
    assert_eq!((members[3].offset, members[3].ty.size()), (20, 4));
    assert_eq!(
        members[4].ty,
        LayoutType::Vector {
            scalar: ScalarType {
                kind: ScalarKind::BFloat16,
                width: 16,
            },
            count: 2,
        }
    );
    assert_eq!(members[4].offset, 24);
    assert_eq!(buffer.layout.size(), 32);
}

#[test]
fn msl_trace_instruments_bfloat_values() {
    let source = r#"
#include <metal_stdlib>
using namespace metal;
fragment float4 shade(float4 pos [[position]]) {
    bfloat scale = bfloat(pos.x);
    float value = float(scale);
    return float4(value);
}
"#;
    let result = instrument(
        source,
        &fragment_config(),
        &lampas_shader::msl::CompileOptions::default(),
    )
    .expect("bfloat shader instruments");
    assert!(
        result
            .points
            .iter()
            .any(|point| point.kind == ScalarKind::BFloat16),
        "{:?}",
        result.points
    );
    assert!(result.source.contains("as_type<metal::uint>(float(scale))"));
}
