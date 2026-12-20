use lampas_core::ObjectId;
use lampas_model::direct3d as d3d;
use lampas_model::direct3d11 as d3d11;
use lampas_model::metal as md;
use lampas_model::vulkan as vk;
use lampas_model::{
    BlendFactor, BlendOp, CompareOp, FaceCull, FillMode, FrontFace, StateOverride, StencilOp,
};

fn state(specs: &[&str]) -> StateOverride {
    let mut state = StateOverride::default();
    for spec in specs {
        state.insert_spec(spec).unwrap();
    }
    state
}

fn id(raw: u32) -> ObjectId {
    ObjectId::from_raw(raw)
}

#[test]
fn vulkan_pipeline_and_dynamic_state_apply_override() {
    let overrides = state(&[
        "cull=front",
        "depth-test=off",
        "depth-write=on",
        "depth-compare=greater",
        "stencil-test=on",
        "blend=on",
        "blend[1]=off",
        "write-mask=0x5",
        "write-mask[1]=rgba",
    ]);
    let attachment = |blend_enable, write_mask| vk::ColorBlendAttachment {
        blend_enable,
        source_color: 0,
        destination_color: 0,
        color_op: 0,
        source_alpha: 0,
        destination_alpha: 0,
        alpha_op: 0,
        write_mask,
    };
    let mut pipeline = vk::GraphicsPipeline {
        layout: id(1),
        stages: Vec::new(),
        shader_groups: Vec::new(),
        referenced_pipelines: Vec::new(),
        render_pass: None,
        subpass: 0,
        rendering_color_formats: Vec::new(),
        rendering_depth_format: 0,
        rendering_stencil_format: 0,
        topology: 3,
        primitive_restart: false,
        patch_control_points: 0,
        viewports: Vec::new(),
        scissors: Vec::new(),
        polygon_mode: 0,
        cull_mode: 0,
        front_face: 0,
        line_width: 1.0,
        depth_bias: [0.0; 3],
        depth_bias_enable: false,
        rasterizer_discard: false,
        depth_clamp: false,
        samples: 1,
        sample_shading: false,
        min_sample_shading: 0.0,
        sample_mask: [0, 0],
        alpha_to_coverage: false,
        alpha_to_one: false,
        depth_test: true,
        depth_write: false,
        depth_compare: 0,
        depth_bounds_test: true,
        depth_bounds: [0.0, 1.0],
        stencil_test: false,
        stencil_front: vk::StencilOpState::default(),
        stencil_back: vk::StencilOpState::default(),
        logic_op: 0,
        logic_op_enable: false,
        blend_constants: [0.0; 4],
        color_attachments: vec![attachment(false, 0), attachment(true, 0xf)],
        dynamic_states: Vec::new(),
        vertex_bindings: Vec::new(),
        vertex_attributes: Vec::new(),
        rendering_view_mask: 0,
        provoking_vertex_mode: 0,
        line_rasterization_mode: 0,
        line_stipple_enable: false,
        line_stipple_factor: 1,
        line_stipple_pattern: 0,
        flags: 0,
        flags2: 0,
        library_flags: 0,
        states: 0,
        libraries: Vec::new(),
        depth_clip_enable: None,
        conservative: None,
        fragment_shading_rate: None,
        sample_locations: None,
        discard_rectangles: None,
        viewport_w_scaling: None,
        coarse_sample_order: None,
        coverage: None,
        rasterization_stream: None,
        depth_clamp_control: None,
        viewport_swizzle: None,
        coverage_to_color: None,
        shading_rate_image: None,
        fragment_shading_rate_enum: None,
        representative_fragment_test: None,
        custom_resolve: None,
        attachment_location: None,
        input_attachment_index: None,
        binaries: Vec::new(),
    };
    pipeline.apply_state_override(&overrides);
    assert_eq!(pipeline.cull_mode, FaceCull::Front.vulkan());
    assert!(!pipeline.depth_test);
    assert!(pipeline.depth_write);
    assert_eq!(pipeline.depth_compare, CompareOp::Greater.vulkan());
    assert!(!pipeline.depth_bounds_test);
    assert!(pipeline.stencil_test);
    assert!(pipeline.color_attachments[0].blend_enable);
    assert!(!pipeline.color_attachments[1].blend_enable);
    assert_eq!(pipeline.color_attachments[0].write_mask, 5);
    assert_eq!(pipeline.color_attachments[1].write_mask, 0xf);

    let dynamic = overrides.apply_vulkan_dynamic(vk::DynamicState::CullMode(2));
    assert_eq!(dynamic, vk::DynamicState::CullMode(1));
    let dynamic = overrides.apply_vulkan_dynamic(vk::DynamicState::ColorBlendEnable {
        first: 1,
        masks: vec![1, 1],
    });
    assert_eq!(
        dynamic,
        vk::DynamicState::ColorBlendEnable {
            first: 1,
            masks: vec![0, 1],
        }
    );
    let dynamic = overrides.apply_vulkan_dynamic(vk::DynamicState::ColorWriteMask {
        first: 1,
        masks: vec![0, 0],
    });
    assert_eq!(
        dynamic,
        vk::DynamicState::ColorWriteMask {
            first: 1,
            masks: vec![0xf, 5],
        }
    );
    let dynamic = overrides.apply_vulkan_dynamic(vk::DynamicState::DepthBoundsTestEnable(true));
    assert_eq!(dynamic, vk::DynamicState::DepthBoundsTestEnable(false));
}

#[test]
fn direct3d12_pipeline_and_state_object_apply_override() {
    let overrides = state(&[
        "cull=back",
        "depth-test=on",
        "depth-write=off",
        "depth-compare=never",
        "stencil-test=on",
        "blend[2]=on",
        "write-mask[1]=none",
    ]);
    let blend = d3d::BlendDesc {
        alpha_to_coverage_enable: false,
        independent_blend_enable: false,
        render_targets: [d3d::RenderTargetBlend {
            blend_enable: true,
            logic_op_enable: false,
            src_blend: 0,
            dest_blend: 0,
            blend_op: 0,
            src_blend_alpha: 0,
            dest_blend_alpha: 0,
            blend_op_alpha: 0,
            logic_op: 0,
            render_target_write_mask: 0xf,
        }; 8],
    };
    let pipeline = d3d::PipelineDesc::Stream(Box::new(d3d::StreamPipeline {
        subobjects: vec![
            d3d::PipelineSubobject::Blend(Box::new(blend.clone())),
            d3d::PipelineSubobject::Rasterizer2(d3d::RasterizerDesc2 {
                fill_mode: 3,
                cull_mode: 1,
                front_counter_clockwise: false,
                depth_bias: 0.0,
                depth_bias_clamp: 0.0,
                slope_scaled_depth_bias: 0.0,
                depth_clip_enable: true,
                line_rasterization_mode: 0,
                forced_sample_count: 0,
                conservative_raster: 0,
            }),
            d3d::PipelineSubobject::DepthStencil2(d3d::DepthStencilDesc2 {
                depth_enable: false,
                depth_write_mask: 1,
                depth_func: 8,
                stencil_enable: false,
                front_face: d3d::DepthStencilOp1 {
                    stencil_fail_op: 1,
                    stencil_depth_fail_op: 1,
                    stencil_pass_op: 1,
                    stencil_func: 8,
                    stencil_read_mask: 0xff,
                    stencil_write_mask: 0xff,
                },
                back_face: d3d::DepthStencilOp1 {
                    stencil_fail_op: 1,
                    stencil_depth_fail_op: 1,
                    stencil_pass_op: 1,
                    stencil_func: 8,
                    stencil_read_mask: 0xff,
                    stencil_write_mask: 0xff,
                },
                depth_bounds_test_enable: false,
            }),
            d3d::PipelineSubobject::CachedPso(vec![1, 2]),
        ],
    }));
    let mut pipeline = pipeline;
    pipeline.apply_state_override(&overrides);
    let d3d::PipelineDesc::Stream(stream) = pipeline else {
        unreachable!()
    };
    assert!(
        !stream
            .subobjects
            .iter()
            .any(|subobject| matches!(subobject, d3d::PipelineSubobject::CachedPso(_)))
    );
    let d3d::PipelineSubobject::Blend(blend) = &stream.subobjects[0] else {
        unreachable!()
    };
    assert!(blend.independent_blend_enable);
    assert!(blend.render_targets[0].blend_enable);
    assert!(blend.render_targets[2].blend_enable);
    assert_eq!(blend.render_targets[1].render_target_write_mask, 0);
    let d3d::PipelineSubobject::Rasterizer2(rasterizer) = &stream.subobjects[1] else {
        unreachable!()
    };
    assert_eq!(rasterizer.cull_mode, 3);
    let d3d::PipelineSubobject::DepthStencil2(depth) = &stream.subobjects[2] else {
        unreachable!()
    };
    assert!(depth.depth_enable);
    assert_eq!(depth.depth_write_mask, 0);
    assert_eq!(depth.depth_func, 1);
    assert!(depth.stencil_enable);

    let mut desc = d3d::StateObjectDesc {
        object_type: 4,
        roots: Vec::new(),
        subobjects: vec![d3d::StateSubobject::GenericProgram {
            program_name: "Main".to_owned(),
            exports: Vec::new(),
            subobjects: Vec::new(),
        }],
    };
    desc.apply_state_override(&overrides);
    assert_eq!(desc.subobjects.len(), 4);
    let d3d::StateSubobject::GenericProgram { subobjects, .. } = &desc.subobjects[0] else {
        unreachable!()
    };
    assert_eq!(subobjects, &vec![1, 2, 3]);
    let d3d::StateSubobject::Graphics(blend_default) = &desc.subobjects[3] else {
        unreachable!()
    };
    let d3d::PipelineSubobject::Blend(blend_default) = blend_default.as_ref() else {
        unreachable!()
    };
    assert!(blend_default.independent_blend_enable);
    assert_eq!(blend_default.render_targets[1].render_target_write_mask, 0);

    let mut graphics = d3d::GraphicsPipeline {
        root_signature: None,
        vs: Vec::new(),
        ps: Vec::new(),
        ds: Vec::new(),
        hs: Vec::new(),
        gs: Vec::new(),
        stream_output: d3d::StreamOutput {
            entries: Vec::new(),
            buffer_strides: Vec::new(),
            rasterized_stream: 0,
        },
        blend_state: (**blend).clone(),
        sample_mask: 0,
        rasterizer_state: d3d::RasterizerDesc {
            fill_mode: 3,
            cull_mode: 1,
            front_counter_clockwise: false,
            depth_bias: 0,
            depth_bias_clamp: 0.0,
            slope_scaled_depth_bias: 0.0,
            depth_clip_enable: true,
            multisample_enable: false,
            antialiased_line_enable: false,
            forced_sample_count: 0,
            conservative_raster: 0,
        },
        depth_stencil_state: d3d::DepthStencilDesc {
            depth_enable: false,
            depth_write_mask: 1,
            depth_func: 8,
            stencil_enable: false,
            stencil_read_mask: 0xff,
            stencil_write_mask: 0xff,
            front_face: d3d::DepthStencilOp {
                stencil_fail_op: 1,
                stencil_depth_fail_op: 1,
                stencil_pass_op: 1,
                stencil_func: 8,
            },
            back_face: d3d::DepthStencilOp {
                stencil_fail_op: 1,
                stencil_depth_fail_op: 1,
                stencil_pass_op: 1,
                stencil_func: 8,
            },
        },
        input_layout: Vec::new(),
        ib_strip_cut_value: 0,
        primitive_topology_type: 0,
        num_render_targets: 0,
        rtv_formats: [0; 8],
        dsv_format: 0,
        sample_count: 1,
        sample_quality: 0,
        node_mask: 0,
        cached_pso: vec![3],
        flags: 0,
    };
    graphics.apply_state_override(&overrides);
    assert_eq!(graphics.rasterizer_state.cull_mode, 3);
    assert!(graphics.cached_pso.is_empty());
    assert!(graphics.depth_stencil_state.depth_enable);
}

#[test]
fn direct3d11_states_apply_override() {
    let overrides = state(&[
        "cull=front",
        "depth-test=off",
        "depth-write=on",
        "depth-compare=less-equal",
        "stencil-test=on",
        "blend[0]=on",
        "blend[1]=off",
        "write-mask=ra",
    ]);
    let mut rasterizer = d3d11::StateObject::Rasterizer(d3d11::RasterizerDesc {
        fill_mode: 3,
        cull_mode: 3,
        front_counter_clockwise: false,
        depth_bias: 0,
        depth_bias_clamp: 0.0,
        slope_scaled_depth_bias: 0.0,
        depth_clip_enable: true,
        scissor_enable: false,
        multisample_enable: false,
        antialiased_line_enable: false,
        forced_sample_count: 0,
        conservative_raster: 0,
    });
    rasterizer.apply_state_override(&overrides);
    let d3d11::StateObject::Rasterizer(rasterizer) = rasterizer else {
        unreachable!()
    };
    assert_eq!(rasterizer.cull_mode, 2);

    let mut depth = d3d11::StateObject::DepthStencil(d3d11::DepthStencilDesc {
        depth_enable: true,
        depth_write_mask: 0,
        depth_func: 8,
        stencil_enable: false,
        stencil_read_mask: 0xff,
        stencil_write_mask: 0xff,
        front_face: d3d11::StencilOpDesc {
            stencil_fail_op: 1,
            stencil_depth_fail_op: 1,
            stencil_pass_op: 1,
            stencil_func: 8,
        },
        back_face: d3d11::StencilOpDesc {
            stencil_fail_op: 1,
            stencil_depth_fail_op: 1,
            stencil_pass_op: 1,
            stencil_func: 8,
        },
    });
    depth.apply_state_override(&overrides);
    let d3d11::StateObject::DepthStencil(depth) = depth else {
        unreachable!()
    };
    assert!(!depth.depth_enable);
    assert_eq!(depth.depth_write_mask, 1);
    assert_eq!(depth.depth_func, 4);
    assert!(depth.stencil_enable);

    let target = d3d11::RenderTargetBlendDesc {
        blend_enable: true,
        src_blend: 1,
        dest_blend: 1,
        blend_op: 1,
        src_blend_alpha: 1,
        dest_blend_alpha: 1,
        blend_op_alpha: 1,
        render_target_write_mask: 0xf,
        logic_op_enable: false,
        logic_op: 0,
    };
    let mut blend = d3d11::StateObject::Blend(Box::new(d3d11::BlendDesc {
        alpha_to_coverage_enable: false,
        independent_blend_enable: false,
        render_targets: [target; 8],
    }));
    blend.apply_state_override(&overrides);
    let d3d11::StateObject::Blend(blend) = blend else {
        unreachable!()
    };
    assert!(blend.independent_blend_enable);
    assert!(blend.render_targets[0].blend_enable);
    assert!(!blend.render_targets[1].blend_enable);
    assert_eq!(blend.render_targets[0].render_target_write_mask, 0x9);
}

#[test]
fn metal_pipeline_and_depth_stencil_apply_override() {
    let overrides = state(&[
        "blend=off",
        "blend[1]=on",
        "write-mask=none",
        "write-mask[1]=r",
        "depth-test=off",
        "stencil-test=off",
    ]);
    let attachment = |blending_state, write_mask| {
        Some(md::ColorAttachmentDesc {
            pixel_format: 80,
            blending_state,
            source_rgb_blend_factor: 1,
            destination_rgb_blend_factor: 1,
            rgb_blend_operation: 0,
            source_alpha_blend_factor: 1,
            destination_alpha_blend_factor: 1,
            alpha_blend_operation: 0,
            write_mask,
        })
    };
    let mut pipeline = md::RenderPipelineDesc::Vertex(md::VertexPipelineDesc {
        vertex_function: id(1),
        fragment_function: None,
        vertex_descriptor: None,
        color_attachments: vec![
            attachment(md::BLEND_STATE_ENABLED, 0xf),
            attachment(md::BLEND_STATE_DISABLED, 0xf),
        ],
        depth_attachment_format: Some(252),
        stencil_attachment_format: None,
        sample_count: 1,
        alpha_to_coverage_enabled: false,
        rasterization_enabled: true,
        input_primitive_topology: 0,
        support_indirect_command_buffers: false,
        color_attachment_mapping_state: 0,
        tessellation: None,
    });
    pipeline.apply_state_override(&overrides);
    let md::RenderPipelineDesc::Vertex(vertex) = pipeline else {
        unreachable!()
    };
    let first = vertex.color_attachments[0].unwrap();
    let second = vertex.color_attachments[1].unwrap();
    assert_eq!(first.blending_state, md::BLEND_STATE_DISABLED);
    assert_eq!(second.blending_state, md::BLEND_STATE_ENABLED);
    assert_eq!(second.write_mask, 0x8);
    assert_eq!(first.write_mask, 0);

    let overrides = state(&[
        "depth-test=off",
        "stencil-test=off",
        "blend=off",
        "write-mask[0]=a",
    ]);
    let attachment = attachment(md::BLEND_STATE_ENABLED, 0xf).unwrap();
    let mut pipeline = md::RenderPipelineDesc::Vertex(md::VertexPipelineDesc {
        vertex_function: id(1),
        fragment_function: None,
        vertex_descriptor: None,
        color_attachments: vec![Some(attachment)],
        depth_attachment_format: Some(252),
        stencil_attachment_format: None,
        sample_count: 1,
        alpha_to_coverage_enabled: false,
        rasterization_enabled: true,
        input_primitive_topology: 0,
        support_indirect_command_buffers: false,
        color_attachment_mapping_state: 0,
        tessellation: None,
    });
    pipeline.apply_state_override(&overrides);
    let md::RenderPipelineDesc::Vertex(vertex) = pipeline else {
        unreachable!()
    };
    let first = vertex.color_attachments[0].unwrap();
    assert_eq!(first.blending_state, md::BLEND_STATE_DISABLED);
    assert_eq!(first.write_mask, 0x1);

    let mut depth = md::DepthStencilDesc {
        depth_compare_function: 1,
        depth_write_enabled: true,
        front: md::StencilDesc {
            stencil_compare_function: 1,
            stencil_failure_operation: 1,
            depth_failure_operation: 1,
            depth_stencil_pass_operation: 1,
            read_mask: 0xff,
            write_mask: 0xff,
        },
        back: md::StencilDesc {
            stencil_compare_function: 1,
            stencil_failure_operation: 1,
            depth_failure_operation: 1,
            depth_stencil_pass_operation: 1,
            read_mask: 0xff,
            write_mask: 0xff,
        },
    };
    depth.apply_state_override(&overrides);
    assert_eq!(depth.depth_compare_function, 7);
    assert!(!depth.depth_write_enabled);
    assert_eq!(depth.front.stencil_compare_function, 7);
    assert_eq!(depth.front.write_mask, 0);
    assert_eq!(depth.back.read_mask, 0);

    let mut default = md::DepthStencilDesc::default();
    let enable = state(&["depth-test=on", "depth-write=on", "depth-compare=less"]);
    default.apply_state_override(&enable);
    assert_eq!(default.depth_compare_function, 1);
    assert!(default.depth_write_enabled);
    let compare_enable = state(&["depth-test=on"]);
    let mut default = md::DepthStencilDesc::default();
    default.apply_state_override(&compare_enable);
    assert_eq!(default.depth_compare_function, 1);
    assert!(!default.depth_write_enabled);
}

#[test]
fn extended_state_override_applies_to_vulkan_and_d3d_states() {
    let overrides = state(&[
        "front-face=ccw",
        "fill-mode=wireframe",
        "depth-bias=1,2,3",
        "viewport=1,2,32,16,0.25,0.75",
        "scissor=1,2,31,18",
        "stencil-read-mask=0x0f",
        "stencil-write-mask=0xf0",
        "stencil-reference=5",
        "stencil-front=keep,replace,zero,less",
        "stencil-back=invert,keep,keep,equal",
        "alpha-to-coverage=on",
        "sample-mask=0xff",
        "blend-constants=0.5,0.25,0.125,1",
        "blend-src-color=src-alpha",
        "blend-dst-color=one-minus-src-alpha",
        "blend-color-op=add",
        "blend-src-alpha=one",
        "blend-dst-alpha=zero",
        "blend-alpha-op=reverse-subtract",
    ]);
    let mut pipeline = vk::GraphicsPipeline {
        layout: id(1),
        stages: Vec::new(),
        shader_groups: Vec::new(),
        referenced_pipelines: Vec::new(),
        render_pass: None,
        subpass: 0,
        rendering_color_formats: Vec::new(),
        rendering_depth_format: 0,
        rendering_stencil_format: 0,
        topology: 3,
        primitive_restart: false,
        patch_control_points: 0,
        viewports: Vec::new(),
        scissors: Vec::new(),
        polygon_mode: 0,
        cull_mode: 0,
        front_face: 0,
        line_width: 1.0,
        depth_bias: [0.0; 3],
        depth_bias_enable: false,
        rasterizer_discard: false,
        depth_clamp: false,
        samples: 1,
        sample_shading: false,
        min_sample_shading: 0.0,
        sample_mask: [0, 0],
        alpha_to_coverage: false,
        alpha_to_one: false,
        depth_test: true,
        depth_write: false,
        depth_compare: 0,
        depth_bounds_test: false,
        depth_bounds: [0.0, 1.0],
        stencil_test: false,
        stencil_front: vk::StencilOpState::default(),
        stencil_back: vk::StencilOpState::default(),
        logic_op: 0,
        logic_op_enable: false,
        blend_constants: [0.0; 4],
        color_attachments: vec![vk::ColorBlendAttachment::default()],
        dynamic_states: Vec::new(),
        vertex_bindings: Vec::new(),
        vertex_attributes: Vec::new(),
        rendering_view_mask: 0,
        provoking_vertex_mode: 0,
        line_rasterization_mode: 0,
        line_stipple_enable: false,
        line_stipple_factor: 1,
        line_stipple_pattern: 0,
        flags: 0,
        flags2: 0,
        library_flags: 0,
        states: 0,
        libraries: Vec::new(),
        depth_clip_enable: None,
        conservative: None,
        fragment_shading_rate: None,
        sample_locations: None,
        discard_rectangles: None,
        viewport_w_scaling: None,
        coarse_sample_order: None,
        coverage: None,
        rasterization_stream: None,
        depth_clamp_control: None,
        viewport_swizzle: None,
        coverage_to_color: None,
        shading_rate_image: None,
        fragment_shading_rate_enum: None,
        representative_fragment_test: None,
        custom_resolve: None,
        attachment_location: None,
        input_attachment_index: None,
        binaries: Vec::new(),
    };
    pipeline.apply_state_override(&overrides);
    assert_eq!(pipeline.front_face, FrontFace::CounterClockwise.vulkan());
    assert_eq!(pipeline.polygon_mode, FillMode::Wireframe.vulkan());
    assert!(pipeline.depth_bias_enable);
    assert_eq!(pipeline.depth_bias, [1.0, 3.0, 2.0]);
    assert_eq!(pipeline.viewports.len(), 1);
    assert_eq!(pipeline.viewports[0].width, 32.0);
    assert_eq!(pipeline.viewports[0].max_depth, 0.75);
    assert_eq!(pipeline.scissors[0].offset, [1, 2]);
    assert_eq!(pipeline.scissors[0].extent, [30, 16]);
    assert_eq!(pipeline.stencil_front.compare_mask, 0x0f);
    assert_eq!(pipeline.stencil_front.write_mask, 0xf0);
    assert_eq!(pipeline.stencil_front.reference, 5);
    assert_eq!(pipeline.stencil_front.fail_op, StencilOp::Keep.vulkan());
    assert_eq!(pipeline.stencil_front.pass_op, StencilOp::Replace.vulkan());
    assert_eq!(
        pipeline.stencil_front.depth_fail_op,
        StencilOp::Zero.vulkan()
    );
    assert_eq!(pipeline.stencil_front.compare_op, CompareOp::Less.vulkan());
    assert_eq!(pipeline.stencil_back.fail_op, StencilOp::Invert.vulkan());
    assert_eq!(pipeline.stencil_back.pass_op, StencilOp::Keep.vulkan());
    assert_eq!(pipeline.stencil_back.compare_op, CompareOp::Equal.vulkan());
    assert!(pipeline.alpha_to_coverage);
    assert_eq!(pipeline.sample_mask, [0xff, 0]);
    assert_eq!(pipeline.blend_constants, [0.5, 0.25, 0.125, 1.0]);
    let attachment = pipeline.color_attachments[0];
    assert_eq!(attachment.source_color, BlendFactor::SrcAlpha.vulkan());
    assert_eq!(
        attachment.destination_color,
        BlendFactor::OneMinusSrcAlpha.vulkan()
    );
    assert_eq!(attachment.color_op, BlendOp::Add.vulkan());
    assert_eq!(attachment.source_alpha, BlendFactor::One.vulkan());
    assert_eq!(attachment.destination_alpha, BlendFactor::Zero.vulkan());
    assert_eq!(attachment.alpha_op, BlendOp::ReverseSubtract.vulkan());

    assert_eq!(
        overrides.apply_vulkan_dynamic(vk::DynamicState::FrontFace(1)),
        vk::DynamicState::FrontFace(0)
    );
    assert_eq!(
        overrides.apply_vulkan_dynamic(vk::DynamicState::PolygonMode(0)),
        vk::DynamicState::PolygonMode(1)
    );
    assert_eq!(
        overrides.apply_vulkan_dynamic(vk::DynamicState::DepthBias {
            constant: 9.0,
            clamp: 9.0,
            slope: 9.0,
        }),
        vk::DynamicState::DepthBias {
            constant: 1.0,
            clamp: 3.0,
            slope: 2.0,
        }
    );
    assert_eq!(
        overrides.apply_vulkan_dynamic(vk::DynamicState::StencilReference {
            faces: 3,
            reference: 0,
        }),
        vk::DynamicState::StencilReference {
            faces: 3,
            reference: 5,
        }
    );
    assert_eq!(
        overrides.apply_vulkan_dynamic(vk::DynamicState::StencilCompareMask { faces: 3, mask: 0 }),
        vk::DynamicState::StencilCompareMask {
            faces: 3,
            mask: 0x0f,
        }
    );
    assert_eq!(
        overrides.apply_vulkan_dynamic(vk::DynamicState::BlendConstants([0.0; 4])),
        vk::DynamicState::BlendConstants([0.5, 0.25, 0.125, 1.0])
    );
    assert_eq!(
        overrides.apply_vulkan_dynamic(vk::DynamicState::AlphaToCoverageEnable(false)),
        vk::DynamicState::AlphaToCoverageEnable(true)
    );
    assert_eq!(
        overrides.apply_vulkan_dynamic(vk::DynamicState::SampleMask {
            samples: 1,
            masks: vec![0],
        }),
        vk::DynamicState::SampleMask {
            samples: 1,
            masks: vec![0xff],
        }
    );
    let split = overrides.apply_vulkan_dynamic_states(vk::DynamicState::StencilOp {
        faces: 3,
        fail_op: 0,
        pass_op: 0,
        depth_fail_op: 0,
        compare_op: 0,
    });
    assert_eq!(split.len(), 2);
    assert!(matches!(
        split[0],
        vk::DynamicState::StencilOp { faces: 1, .. }
    ));
    assert!(matches!(
        split[1],
        vk::DynamicState::StencilOp { faces: 2, .. }
    ));

    let d3d_overrides = state(&[
        "cull=back",
        "front-face=ccw",
        "fill-mode=wireframe",
        "depth-bias=1.5,-0.5,0.25",
        "depth-test=on",
        "depth-write=off",
        "depth-compare=less",
        "stencil-test=on",
        "stencil-read-mask=0x0f",
        "stencil-write-mask=0xf0",
        "stencil-front=keep,replace,zero,less",
        "alpha-to-coverage=on",
        "sample-mask=0xff",
        "blend=on",
        "blend-src-color=src-alpha",
        "blend-dst-color=one-minus-src-alpha",
        "blend-color-op=reverse-subtract",
    ]);
    let mut d3d12 = d3d::StateObjectDesc {
        object_type: 4,
        roots: Vec::new(),
        subobjects: vec![d3d::StateSubobject::GenericProgram {
            program_name: "Main".to_owned(),
            exports: Vec::new(),
            subobjects: Vec::new(),
        }],
    };
    d3d12.apply_state_override(&d3d_overrides);
    assert_eq!(d3d12.subobjects.len(), 5);
    let d3d::StateSubobject::GenericProgram { subobjects, .. } = &d3d12.subobjects[0] else {
        unreachable!()
    };
    assert_eq!(subobjects, &vec![1, 2, 3, 4]);
    let d3d::StateSubobject::Graphics(rasterizer) = &d3d12.subobjects[1] else {
        unreachable!()
    };
    let d3d::PipelineSubobject::Rasterizer(desc) = rasterizer.as_ref() else {
        unreachable!()
    };
    assert_eq!(desc.fill_mode, FillMode::Wireframe.direct3d());
    assert!(desc.front_counter_clockwise);
    assert_eq!(desc.depth_bias, 2);
    assert_eq!(desc.depth_bias_clamp, 0.25);
    assert_eq!(desc.slope_scaled_depth_bias, -0.5);
    let d3d::StateSubobject::Graphics(depth) = &d3d12.subobjects[2] else {
        unreachable!()
    };
    let d3d::PipelineSubobject::DepthStencil(desc) = depth.as_ref() else {
        unreachable!()
    };
    assert_eq!(desc.stencil_read_mask, 0x0f);
    assert_eq!(desc.stencil_write_mask, 0xf0);
    assert_eq!(
        desc.front_face.stencil_pass_op,
        StencilOp::Replace.direct3d()
    );
    assert_eq!(desc.front_face.stencil_func, CompareOp::Less.direct3d());
    let d3d::StateSubobject::Graphics(blend) = &d3d12.subobjects[3] else {
        unreachable!()
    };
    let d3d::PipelineSubobject::Blend(desc) = blend.as_ref() else {
        unreachable!()
    };
    assert!(desc.alpha_to_coverage_enable);
    assert_eq!(
        desc.render_targets[0].src_blend,
        BlendFactor::SrcAlpha.direct3d()
    );
    assert_eq!(
        desc.render_targets[0].blend_op,
        BlendOp::ReverseSubtract.direct3d()
    );
    let d3d::StateSubobject::Graphics(mask) = &d3d12.subobjects[4] else {
        unreachable!()
    };
    assert!(matches!(
        mask.as_ref(),
        d3d::PipelineSubobject::SampleMask(0xff)
    ));

    let mut d3d11 = d3d11::StateObject::Blend(Box::new(d3d11::BlendDesc {
        alpha_to_coverage_enable: false,
        independent_blend_enable: false,
        render_targets: [d3d11::RenderTargetBlendDesc {
            blend_enable: false,
            src_blend: 1,
            dest_blend: 1,
            blend_op: 1,
            src_blend_alpha: 1,
            dest_blend_alpha: 1,
            blend_op_alpha: 1,
            render_target_write_mask: 0xf,
            logic_op_enable: false,
            logic_op: 0,
        }; 8],
    }));
    d3d11.apply_state_override(&d3d_overrides);
    let d3d11::StateObject::Blend(desc) = d3d11 else {
        unreachable!()
    };
    assert!(desc.alpha_to_coverage_enable);
    assert!(desc.render_targets[0].blend_enable);
    assert_eq!(
        desc.render_targets[0].src_blend,
        BlendFactor::SrcAlpha.direct3d()
    );
    assert_eq!(
        desc.render_targets[0].blend_op,
        BlendOp::ReverseSubtract.direct3d()
    );

    let mut metal_pipeline = md::RenderPipelineDesc::Vertex(md::VertexPipelineDesc {
        vertex_function: id(1),
        fragment_function: None,
        vertex_descriptor: None,
        color_attachments: vec![Some(md::ColorAttachmentDesc {
            pixel_format: 80,
            blending_state: md::BLEND_STATE_DISABLED,
            source_rgb_blend_factor: 1,
            destination_rgb_blend_factor: 0,
            rgb_blend_operation: 0,
            source_alpha_blend_factor: 1,
            destination_alpha_blend_factor: 0,
            alpha_blend_operation: 0,
            write_mask: 0xf,
        })],
        depth_attachment_format: Some(252),
        stencil_attachment_format: None,
        sample_count: 1,
        alpha_to_coverage_enabled: false,
        rasterization_enabled: true,
        input_primitive_topology: 0,
        support_indirect_command_buffers: false,
        color_attachment_mapping_state: 0,
        tessellation: None,
    });
    metal_pipeline.apply_state_override(&d3d_overrides);
    let md::RenderPipelineDesc::Vertex(vertex) = metal_pipeline else {
        unreachable!()
    };
    assert!(vertex.alpha_to_coverage_enabled);
    let attachment = vertex.color_attachments[0].unwrap();
    assert_eq!(attachment.blending_state, md::BLEND_STATE_ENABLED);
    assert_eq!(
        attachment.source_rgb_blend_factor,
        BlendFactor::SrcAlpha.metal()
    );
    assert_eq!(
        attachment.rgb_blend_operation,
        BlendOp::ReverseSubtract.metal()
    );

    let mut metal_depth = md::DepthStencilDesc {
        depth_compare_function: 1,
        depth_write_enabled: true,
        front: md::StencilDesc {
            stencil_compare_function: 1,
            stencil_failure_operation: 0,
            depth_failure_operation: 0,
            depth_stencil_pass_operation: 0,
            read_mask: 0xff,
            write_mask: 0xff,
        },
        back: md::StencilDesc {
            stencil_compare_function: 1,
            stencil_failure_operation: 0,
            depth_failure_operation: 0,
            depth_stencil_pass_operation: 0,
            read_mask: 0xff,
            write_mask: 0xff,
        },
    };
    metal_depth.apply_state_override(&d3d_overrides);
    assert_eq!(metal_depth.front.read_mask, 0x0f);
    assert_eq!(metal_depth.front.write_mask, 0xf0);
    assert_eq!(
        metal_depth.front.stencil_compare_function,
        CompareOp::Less.metal()
    );
    assert_eq!(
        metal_depth.front.depth_stencil_pass_operation,
        StencilOp::Replace.metal()
    );
}
