use std::process::ExitCode;
mod d3d11_access;
mod d3d11_geometry;
mod d3d11_mapped;
mod d3d11_reuse;
mod d3d11_sparse;
mod d3d11_state;
mod d3d11_trace;
mod d3d12_access;
mod d3d12_async;
mod d3d12_byte_offset;
mod d3d12_cbuffer;
mod d3d12_compat;
mod d3d12_debug_break;
mod d3d12_depth_uav;
mod d3d12_geometry;
mod d3d12_mapped;
mod d3d12_multi_adapter;
mod d3d12_omm;
mod d3d12_query;
mod d3d12_ray_tracing;
mod d3d12_sm610;
mod d3d12_sparse;
mod d3d12_state;
mod d3d12_swizzle;
mod d3d12_trace;
mod d3d12_video_decode;
mod d3d12_video_encode;
mod d3d12_work_graph;
mod d3d12_write;
mod d3d_mesh;
mod mesh;
mod opengl;
mod vk_access;
mod vk_arm_performance_counters;
mod vk_audit;
mod vk_cluster_acceleration_structure;
mod vk_data_graph;
mod vk_dense_geometry;
mod vk_descriptor_heap;
mod vk_device_address_commands;
mod vk_device_group;
mod vk_dgc;
mod vk_execution_graph;
mod vk_extended_flags;
mod vk_external_compute_queue;
mod vk_host_write;
mod vk_image_tiling_control;
mod vk_img_filter_linear_2d;
mod vk_internally_synchronized_queues;
mod vk_maintenance;
mod vk_maintenance5;
mod vk_opacity_micromap;
mod vk_opacity_micromap_khr;
mod vk_presentation;
mod vk_ray_tracing;
mod vk_ray_tracing_lss;
mod vk_ray_tracing_nv;
mod vk_shader_abort;
mod vk_shader_object;
mod vk_shader_object_graphics;
mod vk_state;
mod vk_tensor_controls;
mod vk_timeline;
mod vk_trace;
mod vk_unsized_ubo;
mod vk_video_encode_feedback2;
mod vk_video_encode_rate_limited_quantization_map;

type Probe = (&'static str, fn() -> ExitCode);

const PROBES: &[Probe] = &[
    ("d3d11_access", d3d11_access::main),
    ("d3d11_geometry", d3d11_geometry::main),
    ("d3d11_mapped", d3d11_mapped::main),
    ("d3d11_reuse", d3d11_reuse::main),
    ("d3d11_sparse", d3d11_sparse::main),
    ("d3d11_state", d3d11_state::main),
    ("d3d11_trace", d3d11_trace::main),
    ("d3d12_access", d3d12_access::main),
    ("d3d12_async", d3d12_async::main),
    ("d3d12_byte_offset", d3d12_byte_offset::main),
    ("d3d12_cbuffer", d3d12_cbuffer::main),
    ("d3d12_compat", d3d12_compat::main),
    ("d3d12_debug_break", d3d12_debug_break::main),
    ("d3d12_depth_uav", d3d12_depth_uav::main),
    ("d3d12_geometry", d3d12_geometry::main),
    ("d3d12_mapped", d3d12_mapped::main),
    ("d3d12_multi_adapter", d3d12_multi_adapter::main),
    ("d3d12_omm", d3d12_omm::main),
    ("d3d12_query", d3d12_query::main),
    ("d3d12_ray_tracing", d3d12_ray_tracing::main),
    ("d3d12_sm610", d3d12_sm610::main),
    ("d3d12_state", d3d12_state::main),
    ("d3d12_sparse", d3d12_sparse::main),
    ("d3d12_swizzle", d3d12_swizzle::main),
    ("d3d12_trace", d3d12_trace::main),
    ("d3d12_video_decode", d3d12_video_decode::main),
    ("d3d12_video_encode", d3d12_video_encode::main),
    ("d3d12_write", d3d12_write::main),
    ("d3d12_work_graph", d3d12_work_graph::main),
    ("d3d_mesh", d3d_mesh::main),
    ("mesh", mesh::main),
    ("opengl", opengl::main),
    ("vk_access", vk_access::main),
    (
        "vk_arm_performance_counters",
        vk_arm_performance_counters::main,
    ),
    ("vk_audit", vk_audit::main),
    (
        "vk_cluster_acceleration_structure",
        vk_cluster_acceleration_structure::main,
    ),
    ("vk_data_graph", vk_data_graph::main),
    ("vk_dense_geometry", vk_dense_geometry::main),
    (
        "vk_device_address_commands",
        vk_device_address_commands::main,
    ),
    ("vk_descriptor_heap", vk_descriptor_heap::main),
    ("vk_device_group", vk_device_group::main),
    ("vk_dgc", vk_dgc::main),
    ("vk_execution_graph", vk_execution_graph::main),
    ("vk_external_compute_queue", vk_external_compute_queue::main),
    ("vk_host_write", vk_host_write::main),
    ("vk_img_filter_linear_2d", vk_img_filter_linear_2d::main),
    ("vk_image_tiling_control", vk_image_tiling_control::main),
    ("vk_extended_flags", vk_extended_flags::main),
    (
        "vk_internally_synchronized_queues",
        vk_internally_synchronized_queues::main,
    ),
    ("vk_maintenance5", vk_maintenance5::main),
    ("vk_maintenance", vk_maintenance::main),
    ("vk_opacity_micromap_khr", vk_opacity_micromap_khr::main),
    ("vk_opacity_micromap", vk_opacity_micromap::main),
    ("vk_presentation", vk_presentation::main),
    ("vk_ray_tracing_lss", vk_ray_tracing_lss::main),
    ("vk_ray_tracing_nv", vk_ray_tracing_nv::main),
    ("vk_ray_tracing", vk_ray_tracing::main),
    ("vk_shader_abort", vk_shader_abort::main),
    ("vk_shader_object_graphics", vk_shader_object_graphics::main),
    ("vk_shader_object", vk_shader_object::main),
    ("vk_state", vk_state::main),
    ("vk_tensor_controls", vk_tensor_controls::main),
    ("vk_timeline", vk_timeline::main),
    ("vk_trace", vk_trace::main),
    ("vk_unsized_ubo", vk_unsized_ubo::main),
    ("vk_video_encode_feedback2", vk_video_encode_feedback2::main),
    (
        "vk_video_encode_rate_limited_quantization_map",
        vk_video_encode_rate_limited_quantization_map::main,
    ),
];

pub(super) fn run() -> ExitCode {
    let mut arguments = std::env::args().skip(1);
    let Some(name) = arguments.next() else {
        list();
        return ExitCode::FAILURE;
    };
    if arguments.next().is_some() {
        eprintln!("probe error: unexpected arguments");
        return ExitCode::FAILURE;
    }
    match PROBES.iter().find(|(probe, _)| *probe == name) {
        Some((_, run)) => run(),
        None => {
            eprintln!("probe error: unknown probe {name}");
            list();
            ExitCode::FAILURE
        }
    }
}

fn list() {
    eprintln!("available probes:");
    for (name, _) in PROBES {
        eprintln!("  {name}");
    }
}
