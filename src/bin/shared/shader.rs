use std::borrow::Cow;
use std::sync::atomic::{AtomicU64, Ordering};

use lampas_compile::{Artifact, CompileRequest, Language, Target, compile};
use lampas_shader::ShaderStage;

enum Kind {
    SpirV(ShaderStage),
    Dxbc {
        profile: &'static str,
        entry: &'static str,
    },
    Dxil {
        profile: &'static str,
        entry: Option<&'static str>,
    },
}

struct Definition {
    name: &'static str,
    source: &'static str,
    prefix: &'static str,
    kind: Kind,
}

const D3D11_ACCESS: &str = include_str!("shaders/d3d11_access_probe.hlsl");
const D3D_GEOMETRY: &str = include_str!("shaders/d3d_geometry_probe.hlsl");
const D3D_GEOMETRY_COMPUTE: &str = include_str!("shaders/d3d11_geometry_compute.hlsl");
const D3D_STATE: &str = include_str!("shaders/d3d_state_probe.hlsl");
const WORKGROUP_TRACE_CS50: &str = include_str!("shaders/workgroup_trace_cs50.hlsl");
const WORKGROUP_TRACE_CS60: &str = include_str!("shaders/workgroup_trace_cs60.hlsl");
const D3D_ACCESS: &str = include_str!("shaders/d3d_access_probe.hlsl");
const D3D_ACCESS_HEAP: &str = include_str!("shaders/d3d_access_heap_probe.hlsl");
const D3D_BYTE_OFFSET: &str = include_str!("shaders/d3d_byte_offset_probe.hlsl");
const CBUFFER_FIXED: &str = include_str!("shaders/cbuffer_fixed_cs68.hlsl");
const CBUFFER_UNBOUNDED: &str = include_str!("shaders/cbuffer_unbounded_cs68.hlsl");
const READONLY_UAV: &str = include_str!("shaders/d3d_readonly_uav_probe.hlsl");
const LINALG: &str = include_str!("shaders/linalg_cs610.hlsl");
const DEBUG_BREAK: &str = include_str!("shaders/d3d_debug_break_probe.hlsl");
const DEPTH_UAV: &str = include_str!("shaders/d3d_depth_uav_probe.hlsl");
const D3D_RAY_TRACING: &str = include_str!("shaders/d3d_ray_tracing_probe.hlsl");
const SM610_COMPUTE: &str = include_str!("shaders/sm610_compute.hlsl");
const SM610_LIBRARY: &str = include_str!("shaders/sm610_library.hlsl");
const MESH: &str = include_str!("shaders/d3d_mesh_probe.ms.hlsl");
const MESH_TASK: &str = include_str!("shaders/d3d_mesh_probe.as.hlsl");
const MESH_HISTORY_PIXEL: &str = include_str!("shaders/d3d_mesh_probe_history.ps.hlsl");
const ACCESS_GLSL: &str = include_str!("shaders/access_probe.comp.glsl");
const DGC_VERT: &str = include_str!("shaders/dgc.vert.glsl");
const DGC_FRAG: &str = include_str!("shaders/dgc.frag.glsl");
const PRESENTATION: &str = include_str!("shaders/presentation_probe.comp.glsl");
const RT_RGEN: &str = include_str!("shaders/ray_tracing_probe.rgen.glsl");
const RT_MISS_A: &str = include_str!("shaders/ray_tracing_probe.miss_a.glsl");
const RT_MISS_B: &str = include_str!("shaders/ray_tracing_probe.miss_b.glsl");
const RT_AHIT: &str = include_str!("shaders/ray_tracing_probe.ahit.glsl");
const RT_CHIT: &str = include_str!("shaders/ray_tracing_probe.chit.glsl");
const RT_CALL: &str = include_str!("shaders/ray_tracing_probe.call.glsl");
const RT_LINKED_RGEN: &str = include_str!("shaders/ray_tracing_probe.linked.rgen.glsl");
const RT_ISECT: &str = include_str!("shaders/ray_tracing_probe.isect.glsl");
const RT_PCHIT: &str = include_str!("shaders/ray_tracing_probe.pchit.glsl");
const RT_NV_RGEN: &str = include_str!("shaders/ray_tracing_nv_probe.rgen.glsl");
const RT_NV_MISS_A: &str = include_str!("shaders/ray_tracing_nv_probe.miss_a.glsl");
const RT_NV_MISS_B: &str = include_str!("shaders/ray_tracing_nv_probe.miss_b.glsl");
const RT_NV_AHIT: &str = include_str!("shaders/ray_tracing_nv_probe.ahit.glsl");
const RT_NV_CHIT: &str = include_str!("shaders/ray_tracing_nv_probe.chit.glsl");
const RT_NV_CALL: &str = include_str!("shaders/ray_tracing_nv_probe.call.glsl");
const SHADER_OBJECT_VERT: &str = include_str!("shaders/shader_object.vert.glsl");
const SHADER_OBJECT_FRAG: &str = include_str!("shaders/shader_object.frag.glsl");
const SHADER_OBJECT_SOLID: &str = include_str!("shaders/shader_object_solid.frag.glsl");
const SHADER_OBJECT_GEOM_VERT: &str = include_str!("shaders/shader_object_geom.vert.glsl");
const SHADER_OBJECT_GEOM: &str = include_str!("shaders/shader_object.geom.glsl");
const TESS_VERT: &str = include_str!("shaders/tess_probe.vert.glsl");
const TESS_TESC: &str = include_str!("shaders/tess_probe.tesc.glsl");
const TESS_TESE: &str = include_str!("shaders/tess_probe.tese.glsl");
const MESH_GLSL: &str = include_str!("shaders/mesh_probe.mesh.glsl");
const STATE_VERT: &str = include_str!("shaders/state_probe.vert.glsl");
const STATE_FRAG: &str = include_str!("shaders/state_probe.frag.glsl");
const STATE_MRT_FRAG: &str = include_str!("shaders/state_probe_mrt.frag.glsl");
const WORKGROUP_TRACE_GLSL: &str = include_str!("shaders/workgroup_trace.comp.glsl");
const VK_MAINTENANCE_PUSH: &str = include_str!("shaders/vk_maintenance_push.comp.glsl");
const VK_CLOCK: &str = include_str!("shaders/vk_clock.comp.glsl");
const VK_COOPERATIVE_VECTOR: &str = include_str!("shaders/vk_cooperative_vector.comp.glsl");
const VK_ROBUSTNESS2: &str = include_str!("shaders/vk_robustness2.comp.glsl");

const MESH_GENERIC: &str = "#define MESH_ENTRY MeshMain\n";
const MESH_GENERIC_TASK: &str = "#define MESH_ENTRY MeshMain\n#define WITH_PAYLOAD\n";
const MESH_HISTORY: &str = "#define MESH_ENTRY MeshMain\n#define HISTORY_PROBE\n";
const MESH_PAYLOAD: &str = "#define WITH_PAYLOAD\n";
const TASK_GENERIC: &str = "#define TASK_ENTRY TaskMain\n";
const DEPTH_STENCIL: &str = "#define STENCIL_PLANE\n";
const DEPTH_UINT2: &str = "#define DEPTH_UINT2\n";

fn definition(name: &str) -> Result<Definition, String> {
    let definition = |name, source, prefix, kind| Definition {
        name,
        source,
        prefix,
        kind,
    };
    Ok(match name {
        "d3d11_access" => definition(
            "d3d11_access",
            D3D11_ACCESS,
            "",
            Kind::Dxbc {
                profile: "cs_5_0",
                entry: "main",
            },
        ),
        "d3d11_geometry_vs" => definition(
            "d3d11_geometry_vs",
            D3D_GEOMETRY,
            "",
            Kind::Dxbc {
                profile: "vs_5_0",
                entry: "vs_main",
            },
        ),
        "d3d11_geometry_ps" => definition(
            "d3d11_geometry_ps",
            D3D_GEOMETRY,
            "",
            Kind::Dxbc {
                profile: "ps_5_0",
                entry: "ps_main",
            },
        ),
        "d3d11_geometry_gs" => definition(
            "d3d11_geometry_gs",
            D3D_GEOMETRY,
            "",
            Kind::Dxbc {
                profile: "gs_5_0",
                entry: "gs_main",
            },
        ),
        "d3d11_geometry_hs" => definition(
            "d3d11_geometry_hs",
            D3D_GEOMETRY,
            "",
            Kind::Dxbc {
                profile: "hs_5_0",
                entry: "hs_main",
            },
        ),
        "d3d11_geometry_ds" => definition(
            "d3d11_geometry_ds",
            D3D_GEOMETRY,
            "",
            Kind::Dxbc {
                profile: "ds_5_0",
                entry: "ds_main",
            },
        ),
        "d3d11_geometry_cs" => definition(
            "d3d11_geometry_cs",
            D3D_GEOMETRY_COMPUTE,
            "",
            Kind::Dxbc {
                profile: "cs_5_0",
                entry: "cs_main",
            },
        ),
        "d3d11_geometry_auto_vs" => definition(
            "d3d11_geometry_auto_vs",
            D3D_GEOMETRY,
            "",
            Kind::Dxbc {
                profile: "vs_5_0",
                entry: "auto_vs_main",
            },
        ),
        "d3d11_geometry_auto_draw_vs" => definition(
            "d3d11_geometry_auto_draw_vs",
            D3D_GEOMETRY,
            "",
            Kind::Dxbc {
                profile: "vs_5_0",
                entry: "auto_draw_vs_main",
            },
        ),
        "d3d11_geometry_auto_ps" => definition(
            "d3d11_geometry_auto_ps",
            D3D_GEOMETRY,
            "",
            Kind::Dxbc {
                profile: "ps_5_0",
                entry: "auto_ps_main",
            },
        ),
        "d3d11_geometry_auto_gs" => definition(
            "d3d11_geometry_auto_gs",
            D3D_GEOMETRY,
            "",
            Kind::Dxbc {
                profile: "gs_5_0",
                entry: "auto_gs_main",
            },
        ),
        "d3d11_state_vs" => definition(
            "d3d11_state_vs",
            D3D_STATE,
            "",
            Kind::Dxbc {
                profile: "vs_5_0",
                entry: "vs_main",
            },
        ),
        "d3d11_state_ps" => definition(
            "d3d11_state_ps",
            D3D_STATE,
            "",
            Kind::Dxbc {
                profile: "ps_5_0",
                entry: "ps_main",
            },
        ),
        "d3d11_state_mrt_ps" => definition(
            "d3d11_state_mrt_ps",
            D3D_STATE,
            "",
            Kind::Dxbc {
                profile: "ps_5_0",
                entry: "ps_mrt_main",
            },
        ),
        "d3d11_trace" => definition(
            "d3d11_trace",
            WORKGROUP_TRACE_CS50,
            "",
            Kind::Dxbc {
                profile: "cs_5_0",
                entry: "main",
            },
        ),
        "d3d12_access" => definition(
            "d3d12_access",
            D3D_ACCESS,
            "",
            Kind::Dxil {
                profile: "cs_6_6",
                entry: Some("main"),
            },
        ),
        "d3d12_access_heap" => definition(
            "d3d12_access_heap",
            D3D_ACCESS_HEAP,
            "",
            Kind::Dxil {
                profile: "cs_6_6",
                entry: Some("main"),
            },
        ),
        "d3d12_byte_offset" => definition(
            "d3d12_byte_offset",
            D3D_BYTE_OFFSET,
            "",
            Kind::Dxil {
                profile: "cs_6_6",
                entry: Some("main"),
            },
        ),
        "d3d12_cbuffer_fixed" => definition(
            "d3d12_cbuffer_fixed",
            CBUFFER_FIXED,
            "",
            Kind::Dxil {
                profile: "cs_6_8",
                entry: Some("main"),
            },
        ),
        "d3d12_cbuffer_unbounded" => definition(
            "d3d12_cbuffer_unbounded",
            CBUFFER_UNBOUNDED,
            "",
            Kind::Dxil {
                profile: "cs_6_8",
                entry: Some("main"),
            },
        ),
        "d3d12_readonly_uav" => definition(
            "d3d12_readonly_uav",
            READONLY_UAV,
            "",
            Kind::Dxil {
                profile: "cs_6_8",
                entry: Some("main"),
            },
        ),
        "d3d12_linalg" => definition(
            "d3d12_linalg",
            LINALG,
            "",
            Kind::Dxil {
                profile: "cs_6_10",
                entry: Some("main"),
            },
        ),
        "d3d12_debug_break" => definition(
            "d3d12_debug_break",
            DEBUG_BREAK,
            "",
            Kind::Dxil {
                profile: "cs_6_10",
                entry: Some("main"),
            },
        ),
        "d3d12_depth_uav_float" => definition(
            "d3d12_depth_uav_float",
            DEPTH_UAV,
            "",
            Kind::Dxil {
                profile: "cs_6_6",
                entry: Some("main"),
            },
        ),
        "d3d12_depth_uav_stencil" => definition(
            "d3d12_depth_uav_stencil",
            DEPTH_UAV,
            DEPTH_STENCIL,
            Kind::Dxil {
                profile: "cs_6_6",
                entry: Some("main"),
            },
        ),
        "d3d12_depth_uav_uint2" => definition(
            "d3d12_depth_uav_uint2",
            DEPTH_UAV,
            DEPTH_UINT2,
            Kind::Dxil {
                profile: "cs_6_6",
                entry: Some("main"),
            },
        ),
        "d3d12_geometry_vs_60" => geometry_dxil("d3d12_geometry_vs_60", "vs_6_0", "vs_main"),
        "d3d12_geometry_ps_60" => geometry_dxil("d3d12_geometry_ps_60", "ps_6_0", "ps_main"),
        "d3d12_geometry_gs_60" => geometry_dxil("d3d12_geometry_gs_60", "gs_6_0", "gs_main"),
        "d3d12_geometry_hs_60" => geometry_dxil("d3d12_geometry_hs_60", "hs_6_0", "hs_main"),
        "d3d12_geometry_ds_60" => geometry_dxil("d3d12_geometry_ds_60", "ds_6_0", "ds_main"),
        "d3d12_geometry_cs_60" => definition(
            "d3d12_geometry_cs_60",
            D3D_GEOMETRY_COMPUTE,
            "",
            Kind::Dxil {
                profile: "cs_6_0",
                entry: Some("cs_main"),
            },
        ),
        "d3d12_geometry_vs_68" => geometry_dxil("d3d12_geometry_vs_68", "vs_6_8", "vs_main"),
        "d3d12_geometry_ps_68" => geometry_dxil("d3d12_geometry_ps_68", "ps_6_8", "ps_main"),
        "d3d12_geometry_gs_68" => geometry_dxil("d3d12_geometry_gs_68", "gs_6_8", "gs_main"),
        "d3d12_geometry_hs_68" => geometry_dxil("d3d12_geometry_hs_68", "hs_6_8", "hs_main"),
        "d3d12_geometry_ds_68" => geometry_dxil("d3d12_geometry_ds_68", "ds_6_8", "ds_main"),
        "d3d12_ray_tracing_library" => definition(
            "d3d12_ray_tracing_library",
            D3D_RAY_TRACING,
            "",
            Kind::Dxil {
                profile: "lib_6_3",
                entry: None,
            },
        ),
        "d3d12_sm610_compute" => definition(
            "d3d12_sm610_compute",
            SM610_COMPUTE,
            "",
            Kind::Dxil {
                profile: "cs_6_10",
                entry: Some("main"),
            },
        ),
        "d3d12_sm610_library" => definition(
            "d3d12_sm610_library",
            SM610_LIBRARY,
            "",
            Kind::Dxil {
                profile: "lib_6_10",
                entry: None,
            },
        ),
        "d3d12_state_vs" => definition(
            "d3d12_state_vs",
            D3D_STATE,
            "",
            Kind::Dxil {
                profile: "vs_6_8",
                entry: Some("vs_main"),
            },
        ),
        "d3d12_state_ps" => definition(
            "d3d12_state_ps",
            D3D_STATE,
            "",
            Kind::Dxil {
                profile: "ps_6_8",
                entry: Some("ps_main"),
            },
        ),
        "d3d12_state_mrt_ps" => definition(
            "d3d12_state_mrt_ps",
            D3D_STATE,
            "",
            Kind::Dxil {
                profile: "ps_6_8",
                entry: Some("ps_mrt_main"),
            },
        ),
        "d3d12_trace" => definition(
            "d3d12_trace",
            WORKGROUP_TRACE_CS60,
            "",
            Kind::Dxil {
                profile: "cs_6_0",
                entry: Some("main"),
            },
        ),
        "d3d_mesh_direct" => definition(
            "d3d_mesh_direct",
            MESH,
            "",
            Kind::Dxil {
                profile: "ms_6_5",
                entry: Some("main"),
            },
        ),
        "d3d_mesh_task" => definition(
            "d3d_mesh_task",
            MESH,
            MESH_PAYLOAD,
            Kind::Dxil {
                profile: "ms_6_5",
                entry: Some("main"),
            },
        ),
        "d3d_mesh_generic" => definition(
            "d3d_mesh_generic",
            MESH,
            MESH_GENERIC,
            Kind::Dxil {
                profile: "ms_6_8",
                entry: Some("MeshMain"),
            },
        ),
        "d3d_mesh_generic_task" => definition(
            "d3d_mesh_generic_task",
            MESH,
            MESH_GENERIC_TASK,
            Kind::Dxil {
                profile: "ms_6_8",
                entry: Some("MeshMain"),
            },
        ),
        "d3d_mesh_generic_history" => definition(
            "d3d_mesh_generic_history",
            MESH,
            MESH_HISTORY,
            Kind::Dxil {
                profile: "ms_6_8",
                entry: Some("MeshMain"),
            },
        ),
        "d3d_mesh_task_shader_direct" => definition(
            "d3d_mesh_task_shader_direct",
            MESH_TASK,
            "",
            Kind::Dxil {
                profile: "as_6_5",
                entry: Some("main"),
            },
        ),
        "d3d_mesh_task_shader_generic" => definition(
            "d3d_mesh_task_shader_generic",
            MESH_TASK,
            TASK_GENERIC,
            Kind::Dxil {
                profile: "as_6_8",
                entry: Some("TaskMain"),
            },
        ),
        "d3d_mesh_history_pixel" => definition(
            "d3d_mesh_history_pixel",
            MESH_HISTORY_PIXEL,
            "",
            Kind::Dxil {
                profile: "ps_6_8",
                entry: Some("PSMain"),
            },
        ),
        "sodb_compute" => definition(
            "sodb_compute",
            READONLY_UAV,
            "",
            Kind::Dxil {
                profile: "cs_6_6",
                entry: Some("main"),
            },
        ),
        "vk_access" => glsl("vk_access", ACCESS_GLSL, ShaderStage::Compute),
        "vk_dgc_vert" => glsl("vk_dgc_vert", DGC_VERT, ShaderStage::Vertex),
        "vk_dgc_frag" => glsl("vk_dgc_frag", DGC_FRAG, ShaderStage::Fragment),
        "vk_maintenance_push" => glsl(
            "vk_maintenance_push",
            VK_MAINTENANCE_PUSH,
            ShaderStage::Compute,
        ),
        "vk_clock" => glsl("vk_clock", VK_CLOCK, ShaderStage::Compute),
        "vk_cooperative_vector" => glsl(
            "vk_cooperative_vector",
            VK_COOPERATIVE_VECTOR,
            ShaderStage::Compute,
        ),
        "vk_robustness2" => glsl("vk_robustness2", VK_ROBUSTNESS2, ShaderStage::Compute),
        "vk_presentation" => glsl("vk_presentation", PRESENTATION, ShaderStage::Compute),
        "vk_ray_tracing_raygen" => {
            glsl("vk_ray_tracing_raygen", RT_RGEN, ShaderStage::RayGeneration)
        }
        "vk_ray_tracing_miss_a" => glsl("vk_ray_tracing_miss_a", RT_MISS_A, ShaderStage::Miss),
        "vk_ray_tracing_miss_b" => glsl("vk_ray_tracing_miss_b", RT_MISS_B, ShaderStage::Miss),
        "vk_ray_tracing_any_hit" => glsl("vk_ray_tracing_any_hit", RT_AHIT, ShaderStage::AnyHit),
        "vk_ray_tracing_closest_hit" => glsl(
            "vk_ray_tracing_closest_hit",
            RT_CHIT,
            ShaderStage::ClosestHit,
        ),
        "vk_ray_tracing_callable" => {
            glsl("vk_ray_tracing_callable", RT_CALL, ShaderStage::Callable)
        }
        "vk_ray_tracing_linked_raygen" => glsl(
            "vk_ray_tracing_linked_raygen",
            RT_LINKED_RGEN,
            ShaderStage::RayGeneration,
        ),
        "vk_ray_tracing_intersection" => glsl(
            "vk_ray_tracing_intersection",
            RT_ISECT,
            ShaderStage::Intersection,
        ),
        "vk_ray_tracing_procedural_closest_hit" => glsl(
            "vk_ray_tracing_procedural_closest_hit",
            RT_PCHIT,
            ShaderStage::ClosestHit,
        ),
        "vk_ray_tracing_nv_raygen" => glsl(
            "vk_ray_tracing_nv_raygen",
            RT_NV_RGEN,
            ShaderStage::RayGeneration,
        ),
        "vk_ray_tracing_nv_miss_a" => {
            glsl("vk_ray_tracing_nv_miss_a", RT_NV_MISS_A, ShaderStage::Miss)
        }
        "vk_ray_tracing_nv_miss_b" => {
            glsl("vk_ray_tracing_nv_miss_b", RT_NV_MISS_B, ShaderStage::Miss)
        }
        "vk_ray_tracing_nv_any_hit" => {
            glsl("vk_ray_tracing_nv_any_hit", RT_NV_AHIT, ShaderStage::AnyHit)
        }
        "vk_ray_tracing_nv_closest_hit" => glsl(
            "vk_ray_tracing_nv_closest_hit",
            RT_NV_CHIT,
            ShaderStage::ClosestHit,
        ),
        "vk_ray_tracing_nv_callable" => glsl(
            "vk_ray_tracing_nv_callable",
            RT_NV_CALL,
            ShaderStage::Callable,
        ),
        "vk_shader_object_vert" => glsl(
            "vk_shader_object_vert",
            SHADER_OBJECT_VERT,
            ShaderStage::Vertex,
        ),
        "vk_shader_object_frag" => glsl(
            "vk_shader_object_frag",
            SHADER_OBJECT_FRAG,
            ShaderStage::Fragment,
        ),
        "vk_shader_object_solid" => glsl(
            "vk_shader_object_solid",
            SHADER_OBJECT_SOLID,
            ShaderStage::Fragment,
        ),
        "vk_shader_object_geom_vert" => glsl(
            "vk_shader_object_geom_vert",
            SHADER_OBJECT_GEOM_VERT,
            ShaderStage::Vertex,
        ),
        "vk_shader_object_geom" => glsl(
            "vk_shader_object_geom",
            SHADER_OBJECT_GEOM,
            ShaderStage::Geometry,
        ),
        "vk_shader_object_tess_vert" => {
            glsl("vk_shader_object_tess_vert", TESS_VERT, ShaderStage::Vertex)
        }
        "vk_shader_object_tess_tesc" => glsl(
            "vk_shader_object_tess_tesc",
            TESS_TESC,
            ShaderStage::TessellationControl,
        ),
        "vk_shader_object_tess_tese" => glsl(
            "vk_shader_object_tess_tese",
            TESS_TESE,
            ShaderStage::TessellationEvaluation,
        ),
        "vk_shader_object_mesh" => glsl("vk_shader_object_mesh", MESH_GLSL, ShaderStage::Mesh),
        "vk_state_vert" => glsl("vk_state_vert", STATE_VERT, ShaderStage::Vertex),
        "vk_state_frag" => glsl("vk_state_frag", STATE_FRAG, ShaderStage::Fragment),
        "vk_state_mrt_frag" => glsl("vk_state_mrt_frag", STATE_MRT_FRAG, ShaderStage::Fragment),
        "vk_trace_workgroup" => glsl(
            "vk_trace_workgroup",
            WORKGROUP_TRACE_GLSL,
            ShaderStage::Compute,
        ),
        _ => return Err(format!("unknown probe shader {name}")),
    })
}

fn glsl(name: &'static str, source: &'static str, stage: ShaderStage) -> Definition {
    Definition {
        name,
        source,
        prefix: "",
        kind: Kind::SpirV(stage),
    }
}

fn geometry_dxil(name: &'static str, profile: &'static str, entry: &'static str) -> Definition {
    Definition {
        name,
        source: D3D_GEOMETRY,
        prefix: "",
        kind: Kind::Dxil {
            profile,
            entry: Some(entry),
        },
    }
}

pub fn bytecode(name: &str) -> Result<Vec<u8>, String> {
    let definition = definition(name)?;
    let key = cache_key(&definition);
    let directory = cache_directory();
    let path = directory.join(&key);
    if let Ok(bytes) = std::fs::read(&path)
        && !bytes.is_empty()
    {
        return Ok(bytes);
    }
    let bytes = compile_definition(&definition)?;
    if let Err(error) = write_cache(&directory, &path, &key, &bytes) {
        eprintln!("probe shader cache unavailable: {error}");
    }
    Ok(bytes)
}

fn compile_definition(definition: &Definition) -> Result<Vec<u8>, String> {
    let source: Cow<'_, str> = if definition.prefix.is_empty() {
        Cow::Borrowed(definition.source)
    } else {
        Cow::Owned(format!("{}\n{}", definition.prefix, definition.source))
    };
    let (language, target) = match &definition.kind {
        Kind::SpirV(stage) => (
            Language::Glsl,
            Target::SpirV {
                stage: *stage,
                entry_point: "main",
            },
        ),
        Kind::Dxbc { profile, entry } => (
            Language::Hlsl,
            Target::Dxbc {
                profile,
                entry_point: entry,
            },
        ),
        Kind::Dxil { profile, entry } => (
            Language::Hlsl,
            Target::Dxil {
                profile,
                entry_point: *entry,
            },
        ),
    };
    let artifact = compile(&CompileRequest {
        language,
        source: &source,
        source_path: None,
        target,
    })
    .map_err(|error| format!("shader {}: {error}", definition.name))?;
    let bytes = match artifact {
        Artifact::SpirV(words) => words
            .into_iter()
            .flat_map(u32::to_le_bytes)
            .collect::<Vec<u8>>(),
        Artifact::Bytecode(bytes) => bytes,
    };
    if bytes.is_empty() {
        return Err(format!("shader {} compiled to no bytes", definition.name));
    }
    Ok(bytes)
}

fn cache_directory() -> std::path::PathBuf {
    std::env::temp_dir().join("lampas-probe-shader-cache-v1")
}

static CACHE_SEQUENCE: AtomicU64 = AtomicU64::new(0);

fn cache_key(definition: &Definition) -> String {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    let mut feed = |bytes: &[u8]| {
        for byte in bytes {
            hash ^= u64::from(*byte);
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
    };
    feed(definition.name.as_bytes());
    feed(definition.source.as_bytes());
    feed(definition.prefix.as_bytes());
    match &definition.kind {
        Kind::SpirV(stage) => {
            feed(b"spirv");
            feed(stage.name().as_bytes());
        }
        Kind::Dxbc { profile, entry } => {
            feed(b"dxbc");
            feed(profile.as_bytes());
            feed(entry.as_bytes());
        }
        Kind::Dxil { profile, entry } => {
            feed(b"dxil");
            feed(profile.as_bytes());
            feed(entry.unwrap_or("").as_bytes());
        }
    }
    let name: String = definition
        .name
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || character == '_' {
                character
            } else {
                '_'
            }
        })
        .collect();
    format!("{name}-{hash:016x}.bin")
}

fn write_cache(
    directory: &std::path::Path,
    path: &std::path::Path,
    key: &str,
    bytes: &[u8],
) -> Result<(), String> {
    std::fs::create_dir_all(directory).map_err(|error| error.to_string())?;
    let sequence = CACHE_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let temporary = directory.join(format!(".{}.{}.{}.part", key, std::process::id(), sequence));
    std::fs::write(&temporary, bytes).map_err(|error| error.to_string())?;
    match std::fs::rename(&temporary, path) {
        Ok(()) => Ok(()),
        Err(_) if path.is_file() => {
            let _ = std::fs::remove_file(&temporary);
            Ok(())
        }
        Err(error) => {
            let _ = std::fs::remove_file(&temporary);
            Err(error.to_string())
        }
    }
}
