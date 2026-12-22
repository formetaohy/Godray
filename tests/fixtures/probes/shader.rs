pub fn bytecode(name: &str) -> Result<Vec<u8>, String> {
    let bytes: &'static [u8] = match name {
        "d3d11_access" => include_bytes!("../shaders/compiled/d3d11_access.bin"),
        "d3d11_geometry_vs" => include_bytes!("../shaders/compiled/d3d11_geometry_vs.bin"),
        "d3d11_geometry_ps" => include_bytes!("../shaders/compiled/d3d11_geometry_ps.bin"),
        "d3d11_geometry_gs" => include_bytes!("../shaders/compiled/d3d11_geometry_gs.bin"),
        "d3d11_geometry_hs" => include_bytes!("../shaders/compiled/d3d11_geometry_hs.bin"),
        "d3d11_geometry_ds" => include_bytes!("../shaders/compiled/d3d11_geometry_ds.bin"),
        "d3d11_geometry_cs" => include_bytes!("../shaders/compiled/d3d11_geometry_cs.bin"),
        "d3d11_geometry_auto_vs" => {
            include_bytes!("../shaders/compiled/d3d11_geometry_auto_vs.bin")
        }
        "d3d11_geometry_auto_draw_vs" => {
            include_bytes!("../shaders/compiled/d3d11_geometry_auto_draw_vs.bin")
        }
        "d3d11_geometry_auto_ps" => {
            include_bytes!("../shaders/compiled/d3d11_geometry_auto_ps.bin")
        }
        "d3d11_geometry_auto_gs" => {
            include_bytes!("../shaders/compiled/d3d11_geometry_auto_gs.bin")
        }
        "d3d11_message_vs" => include_bytes!("../shaders/compiled/d3d11_message_vs.bin"),
        "d3d11_message_ps" => include_bytes!("../shaders/compiled/d3d11_message_ps.bin"),
        "d3d11_message_cs" => include_bytes!("../shaders/compiled/d3d11_message_cs.bin"),
        "d3d11_state_vs" => include_bytes!("../shaders/compiled/d3d11_state_vs.bin"),
        "d3d11_state_ps" => include_bytes!("../shaders/compiled/d3d11_state_ps.bin"),
        "d3d11_state_mrt_ps" => include_bytes!("../shaders/compiled/d3d11_state_mrt_ps.bin"),
        "d3d11_trace" => include_bytes!("../shaders/compiled/d3d11_trace.bin"),
        "d3d12_access" => include_bytes!("../shaders/compiled/d3d12_access.bin"),
        "d3d12_access_heap" => include_bytes!("../shaders/compiled/d3d12_access_heap.bin"),
        "d3d12_audit_ps" => include_bytes!("../shaders/compiled/d3d12_audit_ps.bin"),
        "d3d12_audit_vs" => include_bytes!("../shaders/compiled/d3d12_audit_vs.bin"),
        "d3d12_byte_offset" => include_bytes!("../shaders/compiled/d3d12_byte_offset.bin"),
        "d3d12_cbuffer_fixed" => include_bytes!("../shaders/compiled/d3d12_cbuffer_fixed.bin"),
        "d3d12_cbuffer_unbounded" => {
            include_bytes!("../shaders/compiled/d3d12_cbuffer_unbounded.bin")
        }
        "d3d12_readonly_uav" => include_bytes!("../shaders/compiled/d3d12_readonly_uav.bin"),
        "d3d12_linalg" => include_bytes!("../shaders/compiled/d3d12_linalg.bin"),
        "d3d12_debug_break" => include_bytes!("../shaders/compiled/d3d12_debug_break.bin"),
        "d3d12_depth_uav_float" => include_bytes!("../shaders/compiled/d3d12_depth_uav_float.bin"),
        "d3d12_depth_uav_stencil" => {
            include_bytes!("../shaders/compiled/d3d12_depth_uav_stencil.bin")
        }
        "d3d12_depth_uav_uint2" => include_bytes!("../shaders/compiled/d3d12_depth_uav_uint2.bin"),
        "d3d12_geometry_vs_60" => include_bytes!("../shaders/compiled/d3d12_geometry_vs_60.bin"),
        "d3d12_geometry_ps_60" => include_bytes!("../shaders/compiled/d3d12_geometry_ps_60.bin"),
        "d3d12_geometry_gs_60" => include_bytes!("../shaders/compiled/d3d12_geometry_gs_60.bin"),
        "d3d12_geometry_hs_60" => include_bytes!("../shaders/compiled/d3d12_geometry_hs_60.bin"),
        "d3d12_geometry_ds_60" => include_bytes!("../shaders/compiled/d3d12_geometry_ds_60.bin"),
        "d3d12_geometry_cs_60" => include_bytes!("../shaders/compiled/d3d12_geometry_cs_60.bin"),
        "d3d12_geometry_vs_68" => include_bytes!("../shaders/compiled/d3d12_geometry_vs_68.bin"),
        "d3d12_geometry_ps_68" => include_bytes!("../shaders/compiled/d3d12_geometry_ps_68.bin"),
        "d3d12_geometry_gs_68" => include_bytes!("../shaders/compiled/d3d12_geometry_gs_68.bin"),
        "d3d12_geometry_hs_68" => include_bytes!("../shaders/compiled/d3d12_geometry_hs_68.bin"),
        "d3d12_geometry_ds_68" => include_bytes!("../shaders/compiled/d3d12_geometry_ds_68.bin"),
        "d3d12_ray_tracing_library" => {
            include_bytes!("../shaders/compiled/d3d12_ray_tracing_library.bin")
        }
        "d3d12_sm610_compute" => include_bytes!("../shaders/compiled/d3d12_sm610_compute.bin"),
        "d3d12_sm610_library" => include_bytes!("../shaders/compiled/d3d12_sm610_library.bin"),
        "d3d12_state_vs" => include_bytes!("../shaders/compiled/d3d12_state_vs.bin"),
        "d3d12_state_ps" => include_bytes!("../shaders/compiled/d3d12_state_ps.bin"),
        "d3d12_state_mrt_ps" => include_bytes!("../shaders/compiled/d3d12_state_mrt_ps.bin"),
        "d3d12_trace" => include_bytes!("../shaders/compiled/d3d12_trace.bin"),
        "d3d12_work_graph" => include_bytes!("../shaders/compiled/d3d12_work_graph.bin"),
        "d3d_mesh_direct" => include_bytes!("../shaders/compiled/d3d_mesh_direct.bin"),
        "d3d_mesh_task" => include_bytes!("../shaders/compiled/d3d_mesh_task.bin"),
        "d3d_mesh_generic" => include_bytes!("../shaders/compiled/d3d_mesh_generic.bin"),
        "d3d_mesh_generic_task" => include_bytes!("../shaders/compiled/d3d_mesh_generic_task.bin"),
        "d3d_mesh_generic_history" => {
            include_bytes!("../shaders/compiled/d3d_mesh_generic_history.bin")
        }
        "d3d_mesh_task_shader_direct" => {
            include_bytes!("../shaders/compiled/d3d_mesh_task_shader_direct.bin")
        }
        "d3d_mesh_task_shader_generic" => {
            include_bytes!("../shaders/compiled/d3d_mesh_task_shader_generic.bin")
        }
        "d3d_mesh_history_pixel" => {
            include_bytes!("../shaders/compiled/d3d_mesh_history_pixel.bin")
        }
        "sodb_compute" => include_bytes!("../shaders/compiled/sodb_compute.bin"),
        "vk_access" => include_bytes!("../shaders/compiled/vk_access.bin"),
        "vk_audit_vert" => include_bytes!("../shaders/compiled/vk_audit_vert.bin"),
        "vk_audit_frag" => include_bytes!("../shaders/compiled/vk_audit_frag.bin"),
        "vk_dgc_vert" => include_bytes!("../shaders/compiled/vk_dgc_vert.bin"),
        "vk_dgc_frag" => include_bytes!("../shaders/compiled/vk_dgc_frag.bin"),
        "vk_data_graph" => include_bytes!("../shaders/compiled/vk_data_graph.bin"),
        "vk_execution_graph" => include_bytes!("../shaders/compiled/vk_execution_graph.bin"),
        "vk_maintenance_push" => include_bytes!("../shaders/compiled/vk_maintenance_push.bin"),
        "vk_clock" => include_bytes!("../shaders/compiled/vk_clock.bin"),
        "vk_cooperative_vector" => include_bytes!("../shaders/compiled/vk_cooperative_vector.bin"),
        "vk_robustness2" => include_bytes!("../shaders/compiled/vk_robustness2.bin"),
        "vk_presentation" => include_bytes!("../shaders/compiled/vk_presentation.bin"),
        "vk_ray_tracing_raygen" => include_bytes!("../shaders/compiled/vk_ray_tracing_raygen.bin"),
        "vk_ray_tracing_miss_a" => include_bytes!("../shaders/compiled/vk_ray_tracing_miss_a.bin"),
        "vk_ray_tracing_miss_b" => include_bytes!("../shaders/compiled/vk_ray_tracing_miss_b.bin"),
        "vk_ray_tracing_any_hit" => {
            include_bytes!("../shaders/compiled/vk_ray_tracing_any_hit.bin")
        }
        "vk_ray_tracing_closest_hit" => {
            include_bytes!("../shaders/compiled/vk_ray_tracing_closest_hit.bin")
        }
        "vk_ray_tracing_callable" => {
            include_bytes!("../shaders/compiled/vk_ray_tracing_callable.bin")
        }
        "vk_ray_tracing_linked_raygen" => {
            include_bytes!("../shaders/compiled/vk_ray_tracing_linked_raygen.bin")
        }
        "vk_ray_tracing_intersection" => {
            include_bytes!("../shaders/compiled/vk_ray_tracing_intersection.bin")
        }
        "vk_ray_tracing_procedural_closest_hit" => {
            include_bytes!("../shaders/compiled/vk_ray_tracing_procedural_closest_hit.bin")
        }
        "vk_ray_tracing_nv_raygen" => {
            include_bytes!("../shaders/compiled/vk_ray_tracing_nv_raygen.bin")
        }
        "vk_ray_tracing_nv_miss_a" => {
            include_bytes!("../shaders/compiled/vk_ray_tracing_nv_miss_a.bin")
        }
        "vk_ray_tracing_nv_miss_b" => {
            include_bytes!("../shaders/compiled/vk_ray_tracing_nv_miss_b.bin")
        }
        "vk_ray_tracing_nv_any_hit" => {
            include_bytes!("../shaders/compiled/vk_ray_tracing_nv_any_hit.bin")
        }
        "vk_ray_tracing_nv_closest_hit" => {
            include_bytes!("../shaders/compiled/vk_ray_tracing_nv_closest_hit.bin")
        }
        "vk_ray_tracing_nv_callable" => {
            include_bytes!("../shaders/compiled/vk_ray_tracing_nv_callable.bin")
        }
        "vk_shader_object_vert" => include_bytes!("../shaders/compiled/vk_shader_object_vert.bin"),
        "vk_shader_object_frag" => include_bytes!("../shaders/compiled/vk_shader_object_frag.bin"),
        "vk_shader_object_solid" => {
            include_bytes!("../shaders/compiled/vk_shader_object_solid.bin")
        }
        "vk_shader_object_geom_vert" => {
            include_bytes!("../shaders/compiled/vk_shader_object_geom_vert.bin")
        }
        "vk_shader_object_geom" => include_bytes!("../shaders/compiled/vk_shader_object_geom.bin"),
        "vk_shader_object_tess_vert" => {
            include_bytes!("../shaders/compiled/vk_shader_object_tess_vert.bin")
        }
        "vk_shader_object_tess_tesc" => {
            include_bytes!("../shaders/compiled/vk_shader_object_tess_tesc.bin")
        }
        "vk_shader_object_tess_tese" => {
            include_bytes!("../shaders/compiled/vk_shader_object_tess_tese.bin")
        }
        "vk_shader_object_mesh" => include_bytes!("../shaders/compiled/vk_shader_object_mesh.bin"),
        "vk_state_vert" => include_bytes!("../shaders/compiled/vk_state_vert.bin"),
        "vk_state_frag" => include_bytes!("../shaders/compiled/vk_state_frag.bin"),
        "vk_state_mrt_frag" => include_bytes!("../shaders/compiled/vk_state_mrt_frag.bin"),
        "vk_trace_workgroup" => include_bytes!("../shaders/compiled/vk_trace_workgroup.bin"),
        "vk_trace_16bit" => include_bytes!("../shaders/compiled/vk_trace_16bit.bin"),
        "vk_unsized_ubo" => include_bytes!("../shaders/compiled/vk_unsized_ubo.bin"),
        _ => return Err(format!("unknown probe shader {name}")),
    };
    if bytes.is_empty() {
        return Err(format!("shader {name} compiled to no bytes"));
    }
    Ok(bytes.to_vec())
}
