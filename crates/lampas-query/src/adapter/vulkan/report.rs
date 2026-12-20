use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::Path;

use lampas_core::ObjectId;
use lampas_frame::{Capture, EventKind, Frame, FrameOp};
use lampas_model::vulkan::names;
use lampas_model::vulkan::{DynamicKind, DynamicState, Object, StencilOpState};

use crate::adapter::Error;
use crate::adapter::format::{access, flag, layout, list, quote, short, span};

pub fn label(capture: &Capture, id: lampas_core::ObjectId) -> String {
    if id.is_none() {
        return "-".to_owned();
    }
    match capture.objects.name_of(id) {
        Some(name) => quote(name),
        None => format!("#{}", id.raw()),
    }
}

fn state_name(state: DynamicState) -> (&'static str, String) {
    match state {
        DynamicState::CullMode(value) => ("cull", names::cull_mode(value)),
        DynamicState::FrontFace(value) => {
            ("front", names::front_face(value).unwrap_or("?").to_owned())
        }
        DynamicState::PrimitiveTopology(value) => (
            "topology",
            names::primitive_topology(value).unwrap_or("?").to_owned(),
        ),
        DynamicState::PrimitiveRestartEnable(value) => ("restart", flag(value).to_string()),
        DynamicState::PrimitiveRestartIndex(value) => ("restartIndex", value.to_string()),
        DynamicState::DepthTestEnable(value) => ("depthTest", flag(value).to_string()),
        DynamicState::DepthWriteEnable(value) => ("depthWrite", flag(value).to_string()),
        DynamicState::DepthCompareOp(value) => (
            "depthCmp",
            names::compare_op(value).unwrap_or("?").to_owned(),
        ),
        DynamicState::DepthBoundsTestEnable(value) => ("depthBoundsTest", flag(value).to_string()),
        DynamicState::DepthBias {
            constant,
            clamp,
            slope,
        } => (
            "depthBias",
            format!(
                "{},{},{}",
                short(f64::from(constant)),
                short(f64::from(clamp)),
                short(f64::from(slope))
            ),
        ),
        DynamicState::DepthBiasEnable(value) => ("depthBiasOn", flag(value).to_string()),
        DynamicState::StencilTestEnable(value) => ("stencilTest", flag(value).to_string()),
        DynamicState::StencilOp {
            faces,
            fail_op,
            pass_op,
            depth_fail_op,
            compare_op,
        } => (
            "stencilOp",
            format!(
                "{}:{}/{}/{}/{}",
                faces,
                names::stencil_op(fail_op).unwrap_or("?"),
                names::stencil_op(pass_op).unwrap_or("?"),
                names::stencil_op(depth_fail_op).unwrap_or("?"),
                names::compare_op(compare_op).unwrap_or("?")
            ),
        ),
        DynamicState::StencilCompareMask { faces, mask } => {
            ("stencilReadMask", format!("{faces}:{mask:#x}"))
        }
        DynamicState::StencilWriteMask { faces, mask } => {
            ("stencilWriteMask", format!("{faces}:{mask:#x}"))
        }
        DynamicState::StencilReference { faces, reference } => {
            ("stencilRef", format!("{faces}:{reference}"))
        }
        DynamicState::RasterizerDiscardEnable(value) => ("discard", flag(value).to_string()),
        DynamicState::BlendConstants(values) => (
            "blendConst",
            values
                .iter()
                .map(|value| short(f64::from(*value)))
                .collect::<Vec<_>>()
                .join(","),
        ),
        DynamicState::LogicOp(value) => ("logic", names::logic_op(value).unwrap_or("?").to_owned()),
        DynamicState::LineWidth(value) => ("lineWidth", short(f64::from(value))),
        DynamicState::ColorWriteEnable { enables } => (
            "colorWrite",
            enables
                .iter()
                .map(|value| if *value == 0 { '0' } else { '1' })
                .collect(),
        ),
        DynamicState::DepthBounds { min, max } => (
            "depthBounds",
            format!("{},{}", short(f64::from(min)), short(f64::from(max))),
        ),
        DynamicState::DepthBias2 {
            constant,
            clamp,
            slope,
            representation,
            exact,
        } => (
            "depthBias2",
            format!(
                "{},{},{},{},{}",
                short(f64::from(constant)),
                short(f64::from(clamp)),
                short(f64::from(slope)),
                names::depth_bias_representation(representation).unwrap_or("?"),
                flag(exact)
            ),
        ),
        DynamicState::AlphaToCoverageEnable(value) => ("a2c", flag(value).to_string()),
        DynamicState::ColorBlendEnable { first, masks } => (
            "blendEnable",
            format!(
                "{first}:{}",
                masks
                    .iter()
                    .map(|value| if *value == 0 { '0' } else { '1' })
                    .collect::<String>()
            ),
        ),
        DynamicState::ColorBlendEquation { first, equations } => {
            ("blendEq", format!("{first}:{}", equations.len()))
        }
        DynamicState::LogicOpEnable(value) => ("logicOn", flag(value).to_string()),
        DynamicState::PatchControlPoints(value) => ("patch", value.to_string()),
        DynamicState::TessellationDomainOrigin(value) => ("tessOrigin", value.to_string()),
        DynamicState::DepthClipEnable(value) => ("depthClip", flag(value).to_string()),
        DynamicState::DepthClipNegativeOneToOne(value) => ("depthClip01", flag(value).to_string()),
        DynamicState::LineStipple { factor, pattern } => {
            ("lineStipple", format!("{factor},{pattern:#06x}"))
        }
        DynamicState::SampleLocations {
            samples,
            grid,
            locations,
        } => (
            "sampleLocations",
            format!("{}/{samples}@{}x{}", locations.len(), grid[0], grid[1]),
        ),
        DynamicState::RenderingAttachmentLocations(value) => {
            ("attachmentLocations", format!("{value:?}"))
        }
        DynamicState::PolygonMode(value) => ("polygon", value.to_string()),
        DynamicState::RasterizationSamples(value) => ("rasterSamples", value.to_string()),
        DynamicState::SampleMask { samples, masks } => {
            ("sampleMask", format!("{masks:?}/{samples}"))
        }
        DynamicState::ColorWriteMask { first, masks } => {
            ("colorWriteMask", format!("{first}:{masks:?}"))
        }
        DynamicState::AlphaToOneEnable(value) => ("a2o", flag(value).to_string()),
        DynamicState::VertexInput {
            bindings,
            attributes,
        } => (
            "vertexInput",
            format!("{}/{}", bindings.len(), attributes.len()),
        ),
        DynamicState::ProvokingVertexMode(value) => ("provokingVertex", value.to_string()),
        DynamicState::LineRasterizationMode(value) => ("lineRaster", value.to_string()),
        DynamicState::LineStippleEnable(value) => ("lineStippleOn", flag(value).to_string()),
        DynamicState::RenderingInputAttachmentIndices {
            color,
            depth,
            stencil,
        } => (
            "inputAttachmentIndices",
            format!("{color:?}/{depth:?}/{stencil:?}"),
        ),
        DynamicState::DepthClampEnable(value) => ("depthClamp", flag(value).to_string()),
        DynamicState::RasterizationStream(value) => ("rasterStream", value.to_string()),
        DynamicState::ConservativeRasterizationMode(value) => {
            ("conservativeRaster", value.to_string())
        }
        DynamicState::ExtraPrimitiveOverestimationSize(value) => {
            ("overestimation", short(f64::from(value)))
        }
        DynamicState::SampleLocationsEnable(value) => {
            ("sampleLocationsOn", flag(value).to_string())
        }
        DynamicState::ColorBlendAdvanced { first, states } => {
            ("blendAdvanced", format!("{first}:{}", states.len()))
        }
        DynamicState::FragmentShadingRate {
            extent,
            combiner_ops,
        } => (
            "shadingRate",
            format!("{}x{}/{}", extent[0], extent[1], combiner_ops[0]),
        ),
        DynamicState::DiscardRectangle { first, rectangles } => (
            "discardRect",
            format!("{first}:{} {}", rectangles.len(), rect_summary(&rectangles)),
        ),
        DynamicState::DiscardRectangleEnable(value) => ("discardRectOn", flag(value).to_string()),
        DynamicState::DiscardRectangleMode(value) => ("discardRectMode", value.to_string()),
        DynamicState::ExclusiveScissor { first, rectangles } => (
            "exclusiveScissor",
            format!("{first}:{} {}", rectangles.len(), rect_summary(&rectangles)),
        ),
        DynamicState::ExclusiveScissorEnable { first, enables } => (
            "exclusiveScissorOn",
            format!(
                "{first}:{}",
                enables
                    .iter()
                    .map(|enable| flag(*enable != 0).to_string())
                    .collect::<Vec<_>>()
                    .join(",")
            ),
        ),
        DynamicState::ViewportWScaling { first, scalings } => (
            "viewportWScaling",
            format!(
                "{first}:{}",
                scalings
                    .iter()
                    .map(|scaling| format!(
                        "{},{}",
                        short(f64::from(scaling.xcoeff)),
                        short(f64::from(scaling.ycoeff))
                    ))
                    .collect::<Vec<_>>()
                    .join(";")
            ),
        ),
        DynamicState::ViewportWScalingEnable(value) => {
            ("viewportWScalingOn", flag(value).to_string())
        }
        DynamicState::CoarseSampleOrder {
            order_type,
            customs,
        } => (
            "coarseSampleOrder",
            format!(
                "{order_type}:{}",
                customs
                    .iter()
                    .map(|custom| format!(
                        "{}@{}x{}",
                        custom.shading_rate,
                        custom.sample_count,
                        custom.locations.len()
                    ))
                    .collect::<Vec<_>>()
                    .join(";")
            ),
        ),
        DynamicState::CoverageModulationTable(table) => (
            "coverageModulationTable",
            format!(
                "{}:{}",
                table.len(),
                table
                    .iter()
                    .map(|value| short(f64::from(*value)))
                    .collect::<Vec<_>>()
                    .join(",")
            ),
        ),
        DynamicState::CoverageModulationMode(value) => ("coverageModulation", value.to_string()),
        DynamicState::CoverageModulationTableEnable(value) => {
            ("coverageModulationTableOn", flag(value).to_string())
        }
        DynamicState::CoverageReductionMode(value) => ("coverageReduction", value.to_string()),
        DynamicState::DepthClampRange { mode, range } => (
            "depthClampRange",
            match range {
                Some(range) => format!(
                    "{mode}:{}..{}",
                    short(f64::from(range[0])),
                    short(f64::from(range[1]))
                ),
                None => mode.to_string(),
            },
        ),
        DynamicState::ViewportSwizzle { first, swizzles } => (
            "viewportSwizzle",
            format!(
                "{first}:{}",
                swizzles
                    .iter()
                    .map(|swizzle| format!(
                        "{}/{}/{}/{}",
                        swizzle.x, swizzle.y, swizzle.z, swizzle.w
                    ))
                    .collect::<Vec<_>>()
                    .join(",")
            ),
        ),
        DynamicState::CoverageToColorEnable(value) => ("coverageToColor", flag(value).to_string()),
        DynamicState::CoverageToColorLocation(value) => ("coverageToColorLoc", value.to_string()),
        DynamicState::ShadingRateImageEnable(value) => {
            ("shadingRateImage", flag(value).to_string())
        }
        DynamicState::ViewportShadingRatePalette { first, palettes } => (
            "shadingRatePalette",
            format!(
                "{first}:{}",
                palettes
                    .iter()
                    .map(|palette| {
                        palette
                            .entries
                            .iter()
                            .map(u32::to_string)
                            .collect::<Vec<_>>()
                            .join("/")
                    })
                    .collect::<Vec<_>>()
                    .join(",")
            ),
        ),
        DynamicState::FragmentShadingRateEnum { rate, combiner_ops } => (
            "shadingRateEnum",
            format!("{rate}:{}/{}", combiner_ops[0], combiner_ops[1]),
        ),
        DynamicState::RepresentativeFragmentTestEnable(value) => {
            ("representativeTest", flag(value).to_string())
        }
        DynamicState::AttachmentFeedbackLoopEnable(value) => {
            ("feedbackLoop", format!("{value:#x}"))
        }
        DynamicState::ComputeOccupancyPriority {
            priority,
            throttling,
        } => ("occupancyPriority", format!("{priority}/{throttling}")),
        DynamicState::DispatchParameters {
            work_group_batch_size,
            max_queued_work_group_batches,
            max_warps_per_shader_core,
        } => (
            "dispatchParameters",
            format!(
                "{work_group_batch_size}/{max_queued_work_group_batches}/{max_warps_per_shader_core}"
            ),
        ),
    }
}

fn rect_summary(rectangles: &[lampas_model::vulkan::Rect]) -> String {
    rectangles
        .iter()
        .map(|rectangle| {
            format!(
                "{},{} {}x{}",
                rectangle.offset[0], rectangle.offset[1], rectangle.extent[0], rectangle.extent[1]
            )
        })
        .collect::<Vec<_>>()
        .join(";")
}

pub fn dynamic_label(state: DynamicState) -> String {
    let (name, value) = state_name(state);
    format!("{name}={value}")
}

pub fn pixel_name(format: lampas_image::PixelFormat) -> String {
    format.name().trim_start_matches("VK_FORMAT_").to_owned()
}

fn clear_text(clear: lampas_image::ClearValue) -> String {
    use lampas_image::ClearValue;
    match clear {
        ClearValue::Float(value) => format!(
            "{},{},{},{}",
            short(f64::from(value[0])),
            short(f64::from(value[1])),
            short(f64::from(value[2])),
            short(f64::from(value[3]))
        ),
        ClearValue::Uint(value) => {
            format!("{},{},{},{}", value[0], value[1], value[2], value[3])
        }
        ClearValue::Sint(value) => {
            format!("{},{},{},{}", value[0], value[1], value[2], value[3])
        }
        ClearValue::DepthStencil { depth, stencil } => {
            format!("d={},s={stencil}", short(f64::from(depth)))
        }
    }
}

fn stencil_line(face: &str, state: &StencilOpState) -> String {
    format!(
        "{face}=fail:{},pass:{},zfail:{},cmp:{},read:{:#x},write:{:#x},ref:{}",
        names::stencil_op(state.fail_op).unwrap_or("?"),
        names::stencil_op(state.pass_op).unwrap_or("?"),
        names::stencil_op(state.depth_fail_op).unwrap_or("?"),
        names::compare_op(state.compare_op).unwrap_or("?"),
        state.compare_mask,
        state.write_mask,
        state.reference
    )
}

fn attachment_line(capture: &Capture, attachment: &lampas_frame::EventAttachment) -> String {
    let usage = attachment.usage.name();
    let rate = attachment
        .usage
        .contains(lampas_frame::AttachmentUsage::SHADING_RATE)
        || attachment
            .usage
            .contains(lampas_frame::AttachmentUsage::DENSITY_MAP);
    let mut text = if rate {
        format!(
            "attach {} {} view={} image={} layout={}",
            attachment.index,
            if usage.is_empty() { "-" } else { &usage },
            label(capture, attachment.view),
            label(capture, attachment.image),
            names::image_layout(attachment.layout).unwrap_or("?")
        )
    } else {
        format!(
            "attach {} {} view={} image={} layout={} load={} store={} clear={}",
            attachment.index,
            if usage.is_empty() { "-" } else { &usage },
            label(capture, attachment.view),
            label(capture, attachment.image),
            names::image_layout(attachment.layout).unwrap_or("?"),
            names::attachment_load_op(attachment.load_op).unwrap_or("?"),
            names::attachment_store_op(attachment.store_op).unwrap_or("?"),
            clear_text(attachment.clear)
        )
    };
    if let Some(resolve) = attachment.resolve {
        text.push_str(&format!(
            " resolve={} mode={}",
            label(capture, resolve),
            attachment
                .resolve_mode
                .map(|mode| names::resolve_mode(mode).unwrap_or("?"))
                .unwrap_or("implicit")
        ));
    }
    if let Some(format) = attachment.format {
        text.push_str(&format!(" format={}", pixel_name(format)));
    }
    text
}

pub fn queue_text(capture: &Capture, queue: u32) -> String {
    if queue == lampas_frame::HOST_QUEUE {
        return "host".to_owned();
    }
    match capture.queues.get(&queue) {
        Some(info) if capture.devices.len() > 1 => format!("d{}.q{}", info.device, info.id),
        Some(info) => format!("q{}", info.id),
        None => format!("q{queue}"),
    }
}

fn state_source(source: lampas_frame::StateSource) -> &'static str {
    match source {
        lampas_frame::StateSource::Absent => "absent",
        lampas_frame::StateSource::Static => "static",
        lampas_frame::StateSource::Dynamic => "dynamic",
    }
}

pub fn event(capture: &Capture, frame: &Frame, event_id: u32) -> Option<String> {
    let position = frame
        .events
        .iter()
        .position(|event| event.id.raw() == event_id)?;
    let event = &frame.events[position];
    let mut out = String::new();
    let kind = event.kind.name();
    let queue = queue_text(capture, event.queue);
    let mut line = format!(
        "event {} {kind} {queue} submit={} cmdEnd={}",
        event.id.raw(),
        event.submission,
        event.command_end
    );
    if let Some(pipeline) = event.pipeline {
        line.push_str(&format!(" p={}", label(capture, pipeline)));
    }
    if event.in_secondary {
        line.push_str(" secondary=1");
    }
    line.push(' ');
    line.push_str(&quote(&event.label));
    out.push_str(&line);
    out.push('\n');
    if event.kind == EventKind::Queue
        && let Some(tree) = frame.queue_of(position)
    {
        for dependency in &tree.dependencies {
            out.push_str(&format!(
                "dep q{} sem={} value={} stage={:#x}\n",
                dependency.producer,
                label(capture, dependency.semaphore),
                dependency.value,
                dependency.wait_stage
            ));
        }
    }
    let render = event.render_area;
    if render[2] != 0 || render[3] != 0 {
        out.push_str(&format!(
            "render x={} y={} w={} h={}\n",
            render[0], render[1], render[2], render[3]
        ));
    }
    if event.view_mask != 0 || event.layer_count > 1 {
        out.push_str(&format!(
            "multiview mask={:#x} layers={}\n",
            event.view_mask,
            event.layer_count.max(1)
        ));
    }
    if event.attachments.is_empty() && !event.targets.is_empty() {
        out.push_str(&format!(
            "targets {}\n",
            event
                .targets
                .iter()
                .map(|id| label(capture, *id))
                .collect::<Vec<_>>()
                .join(",")
        ));
    }
    if event.attachments.is_empty()
        && let Some(depth) = event.depth_target
    {
        out.push_str(&format!("depth {}\n", label(capture, depth)));
    }
    for attachment in &event.attachments {
        out.push_str(&attachment_line(capture, attachment));
        out.push('\n');
    }
    let Some(state) = event.state.as_ref() else {
        return Some(out);
    };
    let pipeline = event.pipeline;
    match pipeline
        .and_then(|pipeline| capture.objects.get(pipeline))
        .map(|entry| &entry.object)
    {
        Some(Object::GraphicsPipeline(pipeline)) => {
            let stages = pipeline
                .stages
                .iter()
                .map(|stage| {
                    format!(
                        "{}:{}@{}",
                        names::shader_stage(stage.stage),
                        stage.entry_point,
                        stage.module.raw()
                    )
                })
                .collect::<Vec<_>>()
                .join(",");
            let stages = if stages.is_empty() {
                "-".to_owned()
            } else {
                stages
            };
            out.push_str(&format!(
                "pipeline {} graphics stages={stages} topology={} restart={} patch={} layout={}\n",
                label(
                    capture,
                    state.pipeline.unwrap_or(lampas_core::ObjectId::NONE)
                ),
                names::primitive_topology(pipeline.topology).unwrap_or("?"),
                flag(pipeline.primitive_restart),
                pipeline.patch_control_points,
                label(capture, pipeline.layout)
            ));
            out.push_str(&format!(
                "raster polygon={} cull={} front={} line={} bias={},{},{} biasOn={} discard={} clip={}\n",
                names::polygon_mode(pipeline.polygon_mode).unwrap_or("?"),
                names::cull_mode(pipeline.cull_mode),
                names::front_face(pipeline.front_face).unwrap_or("?"),
                short(f64::from(pipeline.line_width)),
                short(f64::from(pipeline.depth_bias[0])),
                short(f64::from(pipeline.depth_bias[1])),
                short(f64::from(pipeline.depth_bias[2])),
                flag(pipeline.depth_bias_enable),
                flag(pipeline.rasterizer_discard),
                flag(pipeline.depth_clamp)
            ));
            out.push_str(&format!(
                "msaa samples={} shading={} a2c={} a2o={}\n",
                pipeline.samples,
                flag(pipeline.sample_shading),
                flag(pipeline.alpha_to_coverage),
                flag(pipeline.alpha_to_one)
            ));
            out.push_str(&format!(
                "depth test={} write={} cmp={} bounds={}\n",
                flag(pipeline.depth_test),
                flag(pipeline.depth_write),
                names::compare_op(pipeline.depth_compare).unwrap_or("?"),
                flag(pipeline.depth_bounds_test)
            ));
            out.push_str(&format!(
                "stencil test={} {} {}\n",
                flag(pipeline.stencil_test),
                stencil_line("front", &pipeline.stencil_front),
                stencil_line("back", &pipeline.stencil_back)
            ));
            out.push_str(&format!(
                "blend attachments={} mask={:#x} logic={} logicOn={}\n",
                pipeline.color_attachments.len(),
                pipeline.blend_attachment_mask(),
                names::logic_op(pipeline.logic_op).unwrap_or("?"),
                flag(pipeline.logic_op_enable)
            ));
            for line in pipeline_static_lines(pipeline) {
                out.push_str(&line);
                out.push('\n');
            }
            out.push_str(&format!(
                "dynamic {}\n",
                if pipeline.dynamic_states.is_empty() {
                    "-".to_owned()
                } else {
                    pipeline
                        .dynamic_states
                        .iter()
                        .map(|state| {
                            names::dynamic_state(*state)
                                .unwrap_or("?")
                                .trim_end_matches("_EXT")
                                .trim_end_matches("_KHR")
                        })
                        .collect::<Vec<_>>()
                        .join(",")
                }
            ));
        }
        Some(Object::ComputePipeline(pipeline)) => {
            out.push_str(&format!(
                "pipeline {} compute stage={}:{}@{} layout={}\n",
                label(
                    capture,
                    event.pipeline.unwrap_or(lampas_core::ObjectId::NONE)
                ),
                names::shader_stage(pipeline.stage.stage),
                pipeline.stage.entry_point,
                pipeline.stage.module.raw(),
                label(capture, pipeline.layout)
            ));
        }
        Some(Object::RayTracingPipeline(pipeline)) => {
            let layout = lampas_frame::raytracing::layout(capture, pipeline).unwrap_or_else(|_| {
                lampas_frame::raytracing::RayTracingLayout {
                    stages: pipeline.stages.clone(),
                    groups: pipeline.groups.clone(),
                }
            });
            let stages = layout
                .stages
                .iter()
                .map(|stage| {
                    format!(
                        "{}:{}@{}",
                        names::shader_stage(stage.stage),
                        stage.entry_point,
                        stage.module.raw()
                    )
                })
                .collect::<Vec<_>>()
                .join(",");
            let groups = ray_tracing_groups_text(&layout);
            out.push_str(&format!(
                "pipeline {} rt stages={stages} groups={groups} layout={} recursion={} flags={:#x}{}\n",
                label(
                    capture,
                    event.pipeline.unwrap_or(lampas_core::ObjectId::NONE)
                ),
                label(capture, pipeline.layout),
                pipeline.max_recursion_depth,
                pipeline.flags,
                match pipeline.flags2 {
                    0 => String::new(),
                    flags2 => format!(
                        " flags2={flags2:#x} ({})",
                        names::pipeline_create_flags2(flags2)
                    ),
                }
            ));
        }
        Some(Object::ExecutionGraphPipeline(pipeline)) => {
            let stages = pipeline
                .stages
                .iter()
                .map(|stage| {
                    format!(
                        "{}:{}@{}",
                        names::shader_stage(stage.stage),
                        stage.entry_point,
                        stage.module.raw()
                    )
                })
                .collect::<Vec<_>>()
                .join(",");
            out.push_str(&format!(
                "pipeline {} executionGraph stages={stages} nodes={} layout={} flags={:#x}/{:#x}\n",
                label(
                    capture,
                    event.pipeline.unwrap_or(lampas_core::ObjectId::NONE)
                ),
                pipeline.nodes.len(),
                label(capture, pipeline.layout),
                pipeline.flags,
                pipeline.flags2
            ));
        }
        Some(Object::DataGraphPipeline(pipeline)) => {
            let source = match &pipeline.source {
                lampas_model::vulkan::DataGraphPipelineSource::Shader(shader) => {
                    format!("{}:{}@{}", "graph", shader.entry_point, shader.module.raw())
                }
                lampas_model::vulkan::DataGraphPipelineSource::Identifier(identifier) => {
                    format!("identifier={} bytes", identifier.len())
                }
                lampas_model::vulkan::DataGraphPipelineSource::SingleNode(node) => format!(
                    "singleNode type={} connections={} opticalFlow={}",
                    node.node_type,
                    node.connections.len(),
                    node.optical_flow.is_some()
                ),
            };
            out.push_str(&format!(
                "pipeline {} dataGraph {} layout={} resources={}\n",
                label(
                    capture,
                    event.pipeline.unwrap_or(lampas_core::ObjectId::NONE)
                ),
                source,
                label(capture, pipeline.layout),
                pipeline.resources.len()
            ));
        }
        _ => out.push_str("pipeline -\n"),
    }
    if !state.dynamic.is_empty() {
        out.push_str("override ");
        out.push_str(
            &state
                .sorted_dynamic()
                .into_iter()
                .map(dynamic_label)
                .collect::<Vec<_>>()
                .join(" "),
        );
        out.push('\n');
    }
    if let Some(binding) = state.shading_rate_image {
        out.push_str(&format!(
            "shadingRateImage view={} image={} layout={}\n",
            label(capture, binding.view),
            capture
                .image_of_view(binding.view)
                .map_or_else(|| "-".to_owned(), |image| label(capture, image)),
            names::image_layout(binding.layout).unwrap_or("?")
        ));
    }
    let pipeline_bindings = match state
        .pipeline
        .and_then(|pipeline| capture.objects.get(pipeline))
        .map(|entry| &entry.object)
    {
        Some(Object::GraphicsPipeline(pipeline)) => pipeline.vertex_bindings.as_slice(),
        _ => &[],
    };
    for binding in &state.vertex_buffers {
        let stride = binding.stride.or_else(|| {
            pipeline_bindings
                .iter()
                .find(|candidate| candidate.binding == binding.binding)
                .map(|candidate| u64::from(candidate.stride))
        });
        out.push_str(&format!(
            "vertex {} buffer={} offset={} stride={} size={}{}\n",
            binding.binding,
            label(capture, binding.buffer),
            binding.offset,
            stride
                .map(|value| value.to_string())
                .unwrap_or_else(|| "?".to_owned()),
            binding
                .size
                .map(|value| value.to_string())
                .unwrap_or_else(|| "rest".to_owned()),
            match binding.address_flags {
                0 => String::new(),
                flags => format!(" addressFlags={flags:#x}"),
            }
        ));
    }
    if let Some(index) = &state.index_buffer {
        out.push_str(&format!(
            "index buffer={} offset={} type={} size={}{}\n",
            label(capture, index.buffer),
            index.offset,
            names::index_type(index.index_type).unwrap_or("?"),
            index
                .size
                .map(|value| value.to_string())
                .unwrap_or_else(|| "rest".to_owned()),
            match index.address_flags {
                0 => String::new(),
                flags => format!(" addressFlags={flags:#x}"),
            }
        ));
    }
    if let Some(Object::GraphicsPipeline(pipeline)) = state
        .pipeline
        .and_then(|pipeline| capture.objects.get(pipeline))
        .map(|entry| &entry.object)
    {
        for attribute in &pipeline.vertex_attributes {
            let binding = pipeline
                .vertex_bindings
                .iter()
                .find(|candidate| candidate.binding == attribute.binding);
            out.push_str(&format!(
                "vertexInput {} binding={} format={} offset={} stride={} rate={} divisor={}\n",
                attribute.location,
                attribute.binding,
                names::format(attribute.format).unwrap_or("?"),
                attribute.offset,
                binding
                    .map(|binding| binding.stride.to_string())
                    .unwrap_or_else(|| "?".to_owned()),
                binding
                    .and_then(|binding| names::vertex_input_rate(binding.input_rate))
                    .unwrap_or("?"),
                binding.map(|binding| binding.divisor).unwrap_or(0)
            ));
        }
    }
    out.push_str(&format!(
        "viewState viewport={} scissor={}\n",
        state_source(state.viewport_source),
        state_source(state.scissor_source)
    ));
    for (index, viewport) in state.viewports.iter().enumerate() {
        out.push_str(&format!(
            "viewport {index} {},{},{},{} depth={},{}\n",
            short(f64::from(viewport.x)),
            short(f64::from(viewport.y)),
            short(f64::from(viewport.width)),
            short(f64::from(viewport.height)),
            short(f64::from(viewport.min_depth)),
            short(f64::from(viewport.max_depth))
        ));
    }
    for (index, scissor) in state.scissors.iter().enumerate() {
        out.push_str(&format!(
            "scissor {index} {},{},{},{}\n",
            scissor.offset[0], scissor.offset[1], scissor.extent[0], scissor.extent[1]
        ));
    }
    for range in &state.push_constants {
        out.push_str(&format!(
            "pc bank={} stages={} offset={} data={}\n",
            range.bank,
            names::shader_stage(range.stages),
            range.offset,
            range
                .data
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect::<String>()
        ));
    }
    if state.shader_objects.is_empty() {
        out.push_str("shaders -\n");
    } else {
        out.push_str(&format!(
            "shaders {}\n",
            state
                .shader_objects
                .iter()
                .map(|(stage, shader)| format!(
                    "{}:{}",
                    names::shader_stage(*stage),
                    label(capture, *shader)
                ))
                .collect::<Vec<_>>()
                .join(",")
        ));
    }
    let bindings = event.descriptors(capture);
    if bindings.is_empty() {
        out.push_str("ds -\n");
    }
    for binding in bindings {
        let target = match binding.resource {
            Some(resource) => {
                let mut text = label(capture, resource);
                if binding.offset != 0 {
                    text.push_str(&format!("+{}", binding.offset));
                }
                if let Some(size) = binding.size {
                    text.push_str(&format!(" size={size}"));
                }
                text
            }
            None => binding.label.clone(),
        };
        out.push_str(&format!(
            "ds {}:{}[{}] {target}\n",
            binding.slot, binding.binding, binding.array_index
        ));
    }
    if let Some(query) = &event.query {
        out.push_str(&format!(
            "query pool={} id={} phase={:?} label={}\n",
            label(capture, query.pool),
            query.query,
            query.phase,
            quote(&query.label())
        ));
    }
    Some(out)
}

fn access_letter(access: crate::Access) -> &'static str {
    match access {
        crate::Access::Read => "R",
        crate::Access::Write => "W",
        crate::Access::ReadWrite => "RW",
        crate::Access::State => "S",
    }
}

fn dynamic_span(ranges: &[crate::AccessRange]) -> String {
    match ranges {
        [] => "*".to_owned(),
        [range] => format!("{}+{}", range.offset, range.size),
        ranges => ranges
            .iter()
            .map(|range| format!("{}+{}", range.offset, range.size))
            .collect::<Vec<_>>()
            .join(";"),
    }
}

fn write_dynamic_suffix(
    out: &mut String,
    elements: &[crate::ElementAccess],
    ranges: &[crate::AccessRange],
) {
    if !elements.is_empty() {
        let items: Vec<String> = elements
            .iter()
            .map(|element| {
                format!(
                    "{}:{}:{}:{}={}",
                    element.stage,
                    element.set,
                    element.binding,
                    element.element,
                    element.access.name()
                )
            })
            .collect();
        let _ = write!(out, " elements={}", items.join(","));
    }
    if !ranges.is_empty() {
        let items: Vec<String> = ranges
            .iter()
            .map(|range| format!("{}+{}:{}", range.offset, range.size, range.access.name()))
            .collect();
        let _ = write!(out, " ranges={}", items.join(","));
    }
}

pub fn usage_text_dynamic(
    capture: &Capture,
    path: &Path,
    frame: &Frame,
    resource: ObjectId,
    traces: &BTreeMap<u32, lampas_shader::access_trace::DynamicAccess>,
) -> Result<String, Error> {
    if capture.objects.get(resource).is_none() {
        return Err(Error::MissingResource {
            path: path.to_path_buf(),
            resource: resource.raw(),
        });
    }
    Ok(usage_dynamic(capture, frame, resource, traces))
}

pub fn usage_dynamic(
    capture: &Capture,
    frame: &Frame,
    resource: lampas_core::ObjectId,
    traces: &BTreeMap<u32, lampas_shader::access_trace::DynamicAccess>,
) -> String {
    let mut out = format!(
        "resource {} {} {}\n",
        resource.raw(),
        match capture.objects.get(resource) {
            Some(entry) => entry.object.kind().name().replace(' ', "_"),
            None => "-".to_owned(),
        },
        capture
            .objects
            .name_of(resource)
            .map(quote)
            .unwrap_or_else(|| "-".to_owned())
    );
    out.push_str("event kind access span layout label\n");
    let mut rows = 0usize;
    for event in &frame.events {
        let mapped = traces
            .get(&event.id.raw())
            .map(|dynamic| super::access::map_event_access(capture, event, dynamic));
        for edge in &event.edges {
            if edge.resource != resource {
                continue;
            }
            let shader_bits = edge.detail.stage & super::access::SHADER_STAGE_MASK;
            let fixed_bits = edge.detail.stage & !super::access::SHADER_STAGE_MASK;
            let replaced = mapped.as_ref().is_some_and(|mapped| {
                mapped.stage_bits != 0
                    && fixed_bits == 0
                    && shader_bits != 0
                    && shader_bits & !mapped.stage_bits == 0
            });
            if replaced {
                continue;
            }
            out.push_str(&format!(
                "{} {} {} {} {} {}\n",
                event.id.raw(),
                event.kind.name(),
                access(edge.access),
                span(edge.span),
                layout(None, None),
                quote(&event.label)
            ));
            rows += 1;
        }
        if let Some(detail) = mapped
            .as_ref()
            .and_then(|mapped| mapped.resources.get(&resource))
        {
            let _ = write!(
                out,
                "{} {} {} {} {} {}",
                event.id.raw(),
                event.kind.name(),
                access_letter(detail.access),
                dynamic_span(&detail.ranges),
                layout(None, None),
                quote(&event.label)
            );
            write_dynamic_suffix(&mut out, &detail.elements, &detail.ranges);
            out.push('\n');
            rows += 1;
        }
        for point in &event.syncs {
            if point.resource != resource {
                continue;
            }
            let (previous, next) = match point.transition {
                Some(transition) => (Some(transition.previous), Some(transition.next)),
                None => (None, None),
            };
            out.push_str(&format!(
                "{} {} S {} {} {}\n",
                event.id.raw(),
                event.kind.name(),
                span(point.span),
                layout(previous, next),
                quote(&event.label)
            ));
            rows += 1;
        }
    }
    if rows == 0 {
        out.push_str("uses 0\n");
    }
    out
}

pub fn usage(capture: &Capture, frame: &Frame, resource: lampas_core::ObjectId) -> String {
    let mut out = format!(
        "resource {} {} {}\n",
        resource.raw(),
        match capture.objects.get(resource) {
            Some(entry) => entry.object.kind().name().replace(' ', "_"),
            None => "-".to_owned(),
        },
        capture
            .objects
            .name_of(resource)
            .map(quote)
            .unwrap_or_else(|| "-".to_owned())
    );
    out.push_str("event kind access span layout label\n");
    let mut rows = 0usize;
    for event in &frame.events {
        for edge in &event.edges {
            if edge.resource != resource {
                continue;
            }
            out.push_str(&format!(
                "{} {} {} {} {} {}\n",
                event.id.raw(),
                event.kind.name(),
                access(edge.access),
                span(edge.span),
                layout(None, None),
                quote(&event.label)
            ));
            rows += 1;
        }
        for point in &event.syncs {
            if point.resource != resource {
                continue;
            }
            let (previous, next) = match point.transition {
                Some(transition) => (Some(transition.previous), Some(transition.next)),
                None => (None, None),
            };
            out.push_str(&format!(
                "{} {} S {} {} {}\n",
                event.id.raw(),
                event.kind.name(),
                span(point.span),
                layout(previous, next),
                quote(&event.label)
            ));
            rows += 1;
        }
    }
    if rows == 0 {
        out.push_str("uses 0\n");
    }
    out
}

fn pipeline_static_lines(pipeline: &lampas_model::vulkan::GraphicsPipeline) -> Vec<String> {
    let mut lines = Vec::new();
    if let Some(discard) = &pipeline.discard_rectangles {
        lines.push(format!(
            "discardRect mode={} {} {}",
            discard.mode,
            discard.rectangles.len(),
            rect_summary(&discard.rectangles)
        ));
    }
    if let Some(scaling) = &pipeline.viewport_w_scaling {
        lines.push(format!(
            "wScaling on={} {}",
            flag(scaling.enable),
            scaling
                .scalings
                .iter()
                .map(|entry| format!(
                    "{},{}",
                    short(f64::from(entry.xcoeff)),
                    short(f64::from(entry.ycoeff))
                ))
                .collect::<Vec<_>>()
                .join(";")
        ));
    }
    if let Some(order) = &pipeline.coarse_sample_order {
        lines.push(format!(
            "coarseSampleOrder type={} {}",
            order.order_type,
            order
                .customs
                .iter()
                .map(|custom| format!(
                    "{}@{}x{}",
                    custom.shading_rate,
                    custom.sample_count,
                    custom.locations.len()
                ))
                .collect::<Vec<_>>()
                .join(";")
        ));
    }
    if let Some(coverage) = &pipeline.coverage {
        lines.push(format!(
            "coverage modulation={} tableOn={} table={} reduction={}",
            coverage.modulation_mode,
            flag(coverage.modulation_table_enable),
            coverage.modulation_table.len(),
            coverage.reduction_mode
        ));
    }
    if let Some(rate) = &pipeline.fragment_shading_rate {
        lines.push(format!(
            "shadingRate extent={}x{} combine={}/{}",
            rate.extent[0], rate.extent[1], rate.combiner_ops[0], rate.combiner_ops[1]
        ));
    }
    if let Some(rate) = &pipeline.fragment_shading_rate_enum {
        lines.push(format!(
            "shadingRateEnum type={} rate={} combine={}/{}",
            rate.rate_type, rate.rate, rate.combiner_ops[0], rate.combiner_ops[1]
        ));
    }
    if let Some(image) = &pipeline.shading_rate_image {
        lines.push(format!(
            "shadingRateImage on={} palettes={}",
            flag(image.enable),
            image
                .palettes
                .iter()
                .map(|palette| palette
                    .entries
                    .iter()
                    .map(u32::to_string)
                    .collect::<Vec<_>>()
                    .join("/"))
                .collect::<Vec<_>>()
                .join(";")
        ));
    }
    if let Some(control) = &pipeline.depth_clamp_control {
        lines.push(format!(
            "depthClampRange mode={} range={}",
            control.mode,
            control.range.map_or_else(
                || "-".to_owned(),
                |range| format!(
                    "{}..{}",
                    short(f64::from(range[0])),
                    short(f64::from(range[1]))
                )
            )
        ));
    }
    if let Some(swizzle) = &pipeline.viewport_swizzle {
        lines.push(format!(
            "viewportSwizzle {}",
            swizzle
                .swizzles
                .iter()
                .map(|entry| format!("{}/{}/{}/{}", entry.x, entry.y, entry.z, entry.w))
                .collect::<Vec<_>>()
                .join(";")
        ));
    }
    if let Some(coverage) = &pipeline.coverage_to_color {
        lines.push(format!(
            "coverageToColor on={} location={}",
            flag(coverage.enable),
            coverage.location
        ));
    }
    if let Some(enable) = pipeline.representative_fragment_test {
        lines.push(format!("representativeTest on={}", flag(enable)));
    }
    if let Some(resolve) = &pipeline.custom_resolve {
        lines.push(format!(
            "customResolve on={} color={} depth={} stencil={}",
            flag(resolve.enabled),
            if resolve.color_formats.is_empty() {
                "-".to_owned()
            } else {
                resolve
                    .color_formats
                    .iter()
                    .map(|format| format!("{format:#x}"))
                    .collect::<Vec<_>>()
                    .join(",")
            },
            resolve.depth_format,
            resolve.stencil_format
        ));
    }
    if let Some(location) = &pipeline.attachment_location {
        lines.push(format!(
            "attachmentLocations count={} locations={}",
            location.color_attachment_count,
            if location.color_attachment_locations.is_empty() {
                "-".to_owned()
            } else {
                location
                    .color_attachment_locations
                    .iter()
                    .map(u32::to_string)
                    .collect::<Vec<_>>()
                    .join(",")
            }
        ));
    }
    if let Some(index) = &pipeline.input_attachment_index {
        lines.push(format!(
            "inputAttachmentIndices count={} color={} depth={} stencil={}",
            index.color_attachment_count,
            if index.color_attachment_input_indices.is_empty() {
                "-".to_owned()
            } else {
                index
                    .color_attachment_input_indices
                    .iter()
                    .map(u32::to_string)
                    .collect::<Vec<_>>()
                    .join(",")
            },
            index
                .depth_input_attachment_index
                .map_or_else(|| "-".to_owned(), |value| value.to_string()),
            index
                .stencil_input_attachment_index
                .map_or_else(|| "-".to_owned(), |value| value.to_string())
        ));
    }
    lines
}

fn ray_tracing_groups_text(layout: &lampas_frame::raytracing::RayTracingLayout) -> String {
    if layout.groups.is_empty() {
        return "0".to_owned();
    }
    let reference = |index: u32| {
        if index == u32::MAX {
            "-".to_owned()
        } else {
            index.to_string()
        }
    };
    let groups = layout
        .groups
        .iter()
        .enumerate()
        .map(|(index, group)| match group.kind {
            0 => format!("{index}:general:{}", reference(group.general)),
            1 | 2 => format!(
                "{index}:{}:ch={},ah={},is={}",
                if group.kind == 1 {
                    "triangles"
                } else {
                    "procedural"
                },
                reference(group.closest_hit),
                reference(group.any_hit),
                reference(group.intersection)
            ),
            kind => format!(
                "{index}:{kind}:{},{},{},{}",
                reference(group.general),
                reference(group.closest_hit),
                reference(group.any_hit),
                reference(group.intersection)
            ),
        })
        .collect::<Vec<_>>()
        .join(";");
    format!("{}[{groups}]", layout.groups.len())
}

pub fn stage_summary(pipeline: &lampas_model::vulkan::GraphicsPipeline) -> String {
    let stages = pipeline
        .stages
        .iter()
        .map(|stage| {
            format!(
                "{}:{}@{}",
                names::shader_stage(stage.stage),
                stage.entry_point,
                stage.module.raw()
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    match (stages.is_empty(), pipeline.links_libraries()) {
        (false, false) => stages,
        (true, false) => "-".to_owned(),
        (false, true) => format!("{stages}+libs"),
        (true, true) => "libs".to_owned(),
    }
}

struct PipelineRow {
    id: ObjectId,
    kind: String,
    stages: String,
    detail: String,
}

fn pipeline_rows(capture: &Capture) -> Vec<PipelineRow> {
    let mut rows: Vec<PipelineRow> = Vec::new();
    for entry in capture.objects.iter() {
        match &entry.object {
            Object::GraphicsPipeline(pipeline) => {
                let mut details = format!(
                    "topology={} cull={} depth={}/{}/{} blend={} samples={} layout={} vertex={}/{} viewport={}/{} dynamic={}",
                    names::primitive_topology(pipeline.topology).unwrap_or("?"),
                    names::cull_mode(pipeline.cull_mode),
                    flag(pipeline.depth_test),
                    flag(pipeline.depth_write),
                    names::compare_op(pipeline.depth_compare).unwrap_or("?"),
                    pipeline.blend_attachment_mask().count_ones(),
                    pipeline.samples,
                    label(capture, pipeline.layout),
                    pipeline.vertex_attributes.len(),
                    pipeline.vertex_bindings.len(),
                    pipeline.viewports.len(),
                    pipeline.scissors.len(),
                    pipeline.dynamic_states.len()
                );
                if !pipeline.libraries.is_empty() {
                    details.push_str(&format!(
                        " libraries={}",
                        pipeline
                            .libraries
                            .iter()
                            .map(|library| label(capture, *library))
                            .collect::<Vec<_>>()
                            .join(",")
                    ));
                }
                if pipeline.library_flags != 0 {
                    details.push_str(&format!(" interfaces={:#x}", pipeline.library_flags));
                }
                if !pipeline.binaries.is_empty() {
                    details.push_str(&format!(
                        " binaries={}",
                        pipeline
                            .binaries
                            .iter()
                            .map(|binary| label(capture, *binary))
                            .collect::<Vec<_>>()
                            .join(",")
                    ));
                }
                if let Some(location) = &pipeline.attachment_location {
                    details.push_str(&format!(
                        " attachmentLocations={}",
                        if location.color_attachment_locations.is_empty() {
                            "-".to_owned()
                        } else {
                            location
                                .color_attachment_locations
                                .iter()
                                .map(u32::to_string)
                                .collect::<Vec<_>>()
                                .join(",")
                        }
                    ));
                }
                if let Some(index) = &pipeline.input_attachment_index {
                    details.push_str(&format!(
                        " inputAttachmentIndices={}/{:?}/{:?}",
                        if index.color_attachment_input_indices.is_empty() {
                            "-".to_owned()
                        } else {
                            index
                                .color_attachment_input_indices
                                .iter()
                                .map(u32::to_string)
                                .collect::<Vec<_>>()
                                .join(",")
                        },
                        index.depth_input_attachment_index,
                        index.stencil_input_attachment_index
                    ));
                }
                rows.push(PipelineRow {
                    id: entry.id,
                    kind: "graphics".to_owned(),
                    stages: stage_summary(pipeline),
                    detail: details,
                });
            }
            Object::ExecutionGraphPipeline(pipeline) => {
                let stages = pipeline
                    .stages
                    .iter()
                    .map(|stage| {
                        format!(
                            "{}:{}@{}",
                            names::shader_stage(stage.stage),
                            stage.entry_point,
                            stage.module.raw()
                        )
                    })
                    .collect::<Vec<_>>()
                    .join(",");
                let mut details = format!(
                    "layout={} nodes={} flags={:#x}/{:#x}",
                    label(capture, pipeline.layout),
                    pipeline.nodes.len(),
                    pipeline.flags,
                    pipeline.flags2
                );
                if !pipeline.libraries.is_empty() {
                    details.push_str(&format!(
                        " libraries={}",
                        pipeline
                            .libraries
                            .iter()
                            .map(|library| label(capture, *library))
                            .collect::<Vec<_>>()
                            .join(",")
                    ));
                }
                rows.push(PipelineRow {
                    id: entry.id,
                    kind: "executionGraph".to_owned(),
                    stages: if stages.is_empty() {
                        "-".to_owned()
                    } else {
                        stages
                    },
                    detail: details,
                });
            }
            Object::DataGraphPipeline(pipeline) => {
                let source = match &pipeline.source {
                    lampas_model::vulkan::DataGraphPipelineSource::Shader(shader) => {
                        format!("{}:{}@{}", shader.entry_point, "graph", shader.module.raw())
                    }
                    lampas_model::vulkan::DataGraphPipelineSource::Identifier(identifier) => {
                        format!("{}:identifier@{}", "graph", identifier.len())
                    }
                    lampas_model::vulkan::DataGraphPipelineSource::SingleNode(node) => format!(
                        "singleNode:{}:type={}",
                        node.node_type,
                        node.connections.len()
                    ),
                };
                rows.push(PipelineRow {
                    id: entry.id,
                    kind: "dataGraph".to_owned(),
                    stages: source,
                    detail: format!(
                        "layout={} resources={}",
                        label(capture, pipeline.layout),
                        pipeline.resources.len()
                    ),
                });
            }
            Object::ComputePipeline(pipeline) => {
                let mut details = format!("layout={}", label(capture, pipeline.layout));
                if !pipeline.binaries.is_empty() {
                    details.push_str(&format!(
                        " binaries={}",
                        pipeline
                            .binaries
                            .iter()
                            .map(|binary| label(capture, *binary))
                            .collect::<Vec<_>>()
                            .join(",")
                    ));
                }
                rows.push(PipelineRow {
                    id: entry.id,
                    kind: "compute".to_owned(),
                    stages: format!(
                        "{}:{}@{}",
                        names::shader_stage(pipeline.stage.stage),
                        pipeline.stage.entry_point,
                        pipeline.stage.module.raw()
                    ),
                    detail: details,
                });
            }
            Object::RayTracingPipeline(pipeline) => {
                let layout =
                    lampas_frame::raytracing::layout(capture, pipeline).unwrap_or_else(|_| {
                        lampas_frame::raytracing::RayTracingLayout {
                            stages: pipeline.stages.clone(),
                            groups: pipeline.groups.clone(),
                        }
                    });
                let stages = layout
                    .stages
                    .iter()
                    .map(|stage| {
                        format!(
                            "{}:{}@{}",
                            names::shader_stage(stage.stage),
                            stage.entry_point,
                            stage.module.raw()
                        )
                    })
                    .collect::<Vec<_>>()
                    .join(",");
                let groups = ray_tracing_groups_text(&layout);
                let mut details = format!(
                    "layout={} recursion={} flags={:#x}",
                    label(capture, pipeline.layout),
                    pipeline.max_recursion_depth,
                    pipeline.flags
                );
                if pipeline.flags2 != 0 {
                    details.push_str(&format!(
                        " flags2={:#x} ({})",
                        pipeline.flags2,
                        names::pipeline_create_flags2(pipeline.flags2)
                    ));
                }
                details.push_str(&format!(" groups={groups}"));
                if !pipeline.libraries.is_empty() {
                    details.push_str(&format!(
                        " libraries={}",
                        pipeline
                            .libraries
                            .iter()
                            .map(|library| label(capture, *library))
                            .collect::<Vec<_>>()
                            .join(",")
                    ));
                }
                if let Some(interface) = pipeline.library_interface {
                    details.push_str(&format!(
                        " interface={}/{}",
                        interface.max_payload_size, interface.max_hit_attribute_size
                    ));
                }
                if !pipeline.binaries.is_empty() {
                    details.push_str(&format!(
                        " binaries={}",
                        pipeline
                            .binaries
                            .iter()
                            .map(|binary| label(capture, *binary))
                            .collect::<Vec<_>>()
                            .join(",")
                    ));
                }
                rows.push(PipelineRow {
                    id: entry.id,
                    kind: "rt".to_owned(),
                    stages: if stages.is_empty() {
                        "-".to_owned()
                    } else {
                        stages
                    },
                    detail: details,
                });
            }
            Object::ShaderObject(shader) => {
                let code_type = match shader.code_type {
                    lampas_model::vulkan::SHADER_CODE_TYPE_SPIRV => "spirv".to_owned(),
                    lampas_model::vulkan::SHADER_CODE_TYPE_BINARY => "binary".to_owned(),
                    other => other.to_string(),
                };
                rows.push(PipelineRow {
                    id: entry.id,
                    kind: "shaderObject".to_owned(),
                    stages: format!(
                        "{} {}",
                        names::shader_stage(shader.stage),
                        quote(&shader.entry_point)
                    ),
                    detail: format!(
                        "codeType={} bytes={} flags={:#x} linked={} descriptorHeap={} sets={} pushConstants={} nextStage={}",
                        code_type,
                        shader.code.len(),
                        shader.flags,
                        flag(shader.linked()),
                        flag(shader.descriptor_heap()),
                        shader.set_layouts.len(),
                        shader.push_constants.len(),
                        if shader.next_stage == 0 {
                            "-".to_owned()
                        } else {
                            names::shader_stage(shader.next_stage)
                        }
                    ),
                });
            }
            Object::PipelineBinary(binary) => {
                rows.push(PipelineRow {
                    id: entry.id,
                    kind: "pipelineBinary".to_owned(),
                    stages: String::new(),
                    detail: format!("key={} data={}", binary.key.len(), binary.data.len()),
                });
            }
            _ => {}
        }
    }
    rows
}

pub fn pipelines(capture: &Capture) -> String {
    let rows = pipeline_rows(capture);
    if rows.is_empty() {
        return "pipelines 0\n".to_owned();
    }
    let mut out = String::from("id kind stages detail\n");
    for row in &rows {
        if row.stages.is_empty() {
            out.push_str(&format!("{} {} {}\n", row.id.raw(), row.kind, row.detail));
        } else {
            out.push_str(&format!(
                "{} {} {} {}\n",
                row.id.raw(),
                row.kind,
                row.stages,
                row.detail
            ));
        }
    }
    out
}

pub fn pipelines_info(capture: &Capture) -> Vec<crate::PipelineInfo> {
    pipeline_rows(capture)
        .into_iter()
        .map(|row| crate::PipelineInfo {
            id: row.id,
            kind: row.kind,
            fields: vec![
                ("stages".to_owned(), row.stages),
                ("detail".to_owned(), row.detail),
            ],
        })
        .collect()
}

struct SubmissionRow {
    sequence: u64,
    kind: &'static str,
    queue: String,
    family: Option<String>,
    detail: String,
}

fn submission_rows(capture: &Capture, frame: u32) -> Vec<SubmissionRow> {
    let mut rows: Vec<SubmissionRow> = Vec::new();
    for operation in capture.frame_ops_for(frame) {
        match operation {
            FrameOp::Submit(submission) => {
                let mut detail = format!(
                    "records={}",
                    list(
                        &submission
                            .command_buffers
                            .iter()
                            .map(|recording| {
                                capture
                                    .recording_buffer(recording.recording)
                                    .map(|buffer| format!("#{}", buffer.raw()))
                                    .unwrap_or_else(|| "-".to_owned())
                            })
                            .collect::<Vec<_>>()
                    )
                );
                if !submission.waits.is_empty() {
                    detail.push_str(&format!(" wait={}", signals_summary(&submission.waits)));
                }
                if !submission.signals.is_empty() {
                    detail.push_str(&format!(" signal={}", signals_summary(&submission.signals)));
                }
                if submission
                    .command_buffers
                    .iter()
                    .enumerate()
                    .any(|(index, _)| submission.command_buffer_device_mask(index) != 1)
                {
                    detail.push_str(&format!(
                        " deviceMasks={}",
                        submission
                            .command_buffers
                            .iter()
                            .enumerate()
                            .map(|(index, _)| submission
                                .command_buffer_device_mask(index)
                                .to_string())
                            .collect::<Vec<_>>()
                            .join(",")
                    ));
                }
                rows.push(SubmissionRow {
                    sequence: submission.sequence,
                    kind: "submit",
                    queue: queue_text(capture, submission.queue),
                    family: Some(queue_family(capture, submission.queue)),
                    detail,
                });
            }
            FrameOp::Present(present) => {
                let mut detail = format!("frame={}", present.frame_index);
                detail.push_str(&format!(
                    " swapchain={}",
                    present
                        .swapchains
                        .iter()
                        .map(|entry| format!(
                            "{}:{}",
                            label(capture, entry.swapchain),
                            entry.image_index
                        ))
                        .collect::<Vec<_>>()
                        .join(",")
                ));
                if !present.waits.is_empty() {
                    detail.push_str(&format!(" wait={}", signals_summary(&present.waits)));
                }
                if present.device_group_mode != 0
                    || present
                        .swapchains
                        .iter()
                        .any(|entry| entry.device_mask != 1)
                {
                    detail.push_str(&format!(
                        " deviceMask={} presentMode={:#x}",
                        present
                            .swapchains
                            .iter()
                            .map(|entry| entry.device_mask.to_string())
                            .collect::<Vec<_>>()
                            .join(","),
                        present.device_group_mode
                    ));
                }
                rows.push(SubmissionRow {
                    sequence: present.sequence,
                    kind: "present",
                    queue: queue_text(capture, present.queue),
                    family: Some(queue_family(capture, present.queue)),
                    detail,
                });
            }
            FrameOp::HostEvent(event) => {
                let detail = match &event.kind {
                    lampas_model::vulkan::HostEventKind::Event { event: target, set } => format!(
                        "{} {}",
                        if *set { "set" } else { "reset" },
                        label(capture, *target)
                    ),
                    lampas_model::vulkan::HostEventKind::FenceWait { fences, all } => format!(
                        "wait {} fence(s) {}",
                        if *all { "all" } else { "any" },
                        fences
                            .iter()
                            .map(|fence| fence.raw().to_string())
                            .collect::<Vec<_>>()
                            .join(" ")
                    ),
                    lampas_model::vulkan::HostEventKind::SemaphoreWait { semaphores } => format!(
                        "wait semaphore(s) {}",
                        semaphores
                            .iter()
                            .map(|(semaphore, value)| format!("{}@{}", semaphore.raw(), value))
                            .collect::<Vec<_>>()
                            .join(" ")
                    ),
                    lampas_model::vulkan::HostEventKind::QueueIdle { queue } => {
                        format!("wait queue {queue} idle")
                    }
                    lampas_model::vulkan::HostEventKind::SemaphoreSignal { semaphore, value } => {
                        format!("signal semaphore {} to {value}", semaphore.raw())
                    }
                    lampas_model::vulkan::HostEventKind::FenceReset { fences } => format!(
                        "reset fence(s) {}",
                        fences
                            .iter()
                            .map(|fence| fence.raw().to_string())
                            .collect::<Vec<_>>()
                            .join(" ")
                    ),
                    lampas_model::vulkan::HostEventKind::EventWait { event: target } => {
                        format!("wait event {}", label(capture, *target))
                    }
                    lampas_model::vulkan::HostEventKind::OpticalFlowBind {
                        session,
                        binding,
                        view,
                        layout,
                    } => format!(
                        "bind {} to {} point {binding} layout {layout}",
                        label(capture, *view),
                        label(capture, *session)
                    ),
                    lampas_model::vulkan::HostEventKind::VideoSessionParametersUpdate {
                        parameters,
                        update,
                    } => format!(
                        "update {} video session parameters to sequence {}",
                        label(capture, *parameters),
                        update.update_sequence_count
                    ),
                    lampas_model::vulkan::HostEventKind::GpaClockMode { device, info } => format!(
                        "set device {device} GPA clock mode {} memory {} engine {}",
                        lampas_model::vulkan::gpa::clock_mode_name(info.clock_mode),
                        info.memory_clock_ratio_to_peak,
                        info.engine_clock_ratio_to_peak
                    ),
                    lampas_model::vulkan::HostEventKind::GpaDeviceClockInfo { device, info } => {
                        format!(
                            "query device {device} GPA clocks memory {} MHz ({}) engine {} MHz ({})",
                            info.memory_clock_frequency,
                            info.memory_clock_ratio_to_peak,
                            info.engine_clock_frequency,
                            info.engine_clock_ratio_to_peak
                        )
                    }
                    lampas_model::vulkan::HostEventKind::GpaSessionReset { session } => {
                        format!("reset {}", label(capture, *session))
                    }
                    lampas_model::vulkan::HostEventKind::GpaSessionStatus { session, status } => {
                        let status_text = match *status {
                            0 => "ready",
                            1 => "not ready",
                            _ => "failed",
                        };
                        format!("query {} status {status_text}", label(capture, *session))
                    }
                    lampas_model::vulkan::HostEventKind::GpaSessionResults {
                        session,
                        sample_id,
                        size,
                        data,
                    } => format!(
                        "read {} sample {sample_id} results {size} bytes ({} captured)",
                        label(capture, *session),
                        data.len()
                    ),
                    lampas_model::vulkan::HostEventKind::BuildAccelerationStructures {
                        builds,
                    } => format!("build-acceleration-structures {} structures", builds.len()),
                    lampas_model::vulkan::HostEventKind::CopyAccelerationStructure {
                        source,
                        destination,
                        mode,
                    } => format!(
                        "copy-acceleration-structure mode {mode} {} -> {}",
                        label(capture, *source),
                        label(capture, *destination)
                    ),
                    lampas_model::vulkan::HostEventKind::CopyAccelerationStructureToMemory {
                        source,
                        mode,
                        size,
                    } => format!(
                        "copy-acceleration-structure-to-memory mode {mode} {} {size} bytes",
                        label(capture, *source)
                    ),
                    lampas_model::vulkan::HostEventKind::CopyMemoryToAccelerationStructure {
                        destination,
                        mode,
                        data,
                    } => format!(
                        "copy-memory-to-acceleration-structure mode {mode} {} bytes -> {}",
                        data.len(),
                        label(capture, *destination)
                    ),
                    lampas_model::vulkan::HostEventKind::BuildMicromaps { micromaps } => {
                        format!("build-micromaps {} micromaps", micromaps.len())
                    }
                    lampas_model::vulkan::HostEventKind::CopyMicromap {
                        source,
                        destination,
                        mode,
                    } => format!(
                        "copy-micromap mode {mode} {} -> {}",
                        label(capture, *source),
                        label(capture, *destination)
                    ),
                    lampas_model::vulkan::HostEventKind::CopyMicromapToMemory {
                        source,
                        mode,
                        size,
                    } => format!(
                        "copy-micromap-to-memory mode {mode} {} {size} bytes",
                        label(capture, *source)
                    ),
                    lampas_model::vulkan::HostEventKind::CopyMemoryToMicromap {
                        destination,
                        mode,
                        data,
                    } => format!(
                        "copy-memory-to-micromap mode {mode} {} bytes -> {}",
                        data.len(),
                        label(capture, *destination)
                    ),
                    lampas_model::vulkan::HostEventKind::WriteAccelerationStructuresProperties {
                        structures,
                        query_type,
                        values,
                    } => format!(
                        "write-acceleration-structures-properties {} structures type {query_type} values {}",
                        structures.len(),
                        list(&values
                            .iter()
                            .map(u64::to_string)
                            .collect::<Vec<_>>())
                    ),
                    lampas_model::vulkan::HostEventKind::WriteMicromapsProperties {
                        micromaps,
                        query_type,
                        values,
                    } => format!(
                        "write-micromaps-properties {} micromaps type {query_type} values {}",
                        micromaps.len(),
                        list(&values
                            .iter()
                            .map(u64::to_string)
                            .collect::<Vec<_>>())
                    ),
                    lampas_model::vulkan::HostEventKind::ExternalComputeQueueData {
                        queue,
                        device_index,
                        data,
                    } => format!(
                        "get-external-compute-queue-data {} device={device_index} bytes={}",
                        label(capture, *queue),
                        data.len()
                    ),
                    lampas_model::vulkan::HostEventKind::DeferredOperationCreate { operation } => {
                        format!("deferred-operation-create {}", label(capture, *operation))
                    }
                    lampas_model::vulkan::HostEventKind::DeferredOperationDestroy {
                        operation,
                    } => format!("deferred-operation-destroy {}", label(capture, *operation)),
                    lampas_model::vulkan::HostEventKind::DeferredOperationSubmit {
                        operation,
                        kind,
                        count,
                    } => format!(
                        "deferred-operation-submit {} {} count={count}",
                        label(capture, *operation),
                        kind.name()
                    ),
                    lampas_model::vulkan::HostEventKind::DeferredOperationMaxConcurrency {
                        operation,
                        concurrency,
                    } => format!(
                        "deferred-operation-max-concurrency {} {concurrency}",
                        label(capture, *operation)
                    ),
                    lampas_model::vulkan::HostEventKind::DeferredOperationJoin {
                        operation,
                        result,
                    } => format!(
                        "deferred-operation-join {} result={result}",
                        label(capture, *operation)
                    ),
                    lampas_model::vulkan::HostEventKind::DeferredOperationResult {
                        operation,
                        result,
                    } => format!(
                        "deferred-operation-result {} result={result}",
                        label(capture, *operation)
                    ),
                };
                rows.push(SubmissionRow {
                    sequence: event.sequence,
                    kind: "host",
                    queue: "host".to_owned(),
                    family: None,
                    detail,
                });
            }
            FrameOp::EventStates(states) => {
                let signaled = states
                    .states
                    .iter()
                    .filter(|(_, set)| *set)
                    .map(|(event, _)| format!("#{}", event.raw()))
                    .collect::<Vec<_>>();
                rows.push(SubmissionRow {
                    sequence: states.sequence,
                    kind: "host",
                    queue: "host".to_owned(),
                    family: None,
                    detail: format!("event-states signaled={}", list(&signaled)),
                });
            }
            FrameOp::HostImage(event) => {
                let detail = match &event.op {
                    lampas_model::vulkan::HostImageOp::Transition(transitions) => {
                        format!("transitions={}", transitions.len())
                    }
                    lampas_model::vulkan::HostImageOp::Upload(writes) => {
                        format!("regions={}", writes.len())
                    }
                    lampas_model::vulkan::HostImageOp::Download(ranges) => {
                        format!("regions={}", ranges.len())
                    }
                    lampas_model::vulkan::HostImageOp::Copy(regions) => {
                        format!("regions={}", regions.len())
                    }
                };
                rows.push(SubmissionRow {
                    sequence: event.sequence,
                    kind: "host",
                    queue: "host".to_owned(),
                    family: None,
                    detail: format!(
                        "image {} images={} {detail}",
                        match &event.op {
                            lampas_model::vulkan::HostImageOp::Transition(_) => "transition",
                            lampas_model::vulkan::HostImageOp::Upload(_) => "upload",
                            lampas_model::vulkan::HostImageOp::Download(_) => "download",
                            lampas_model::vulkan::HostImageOp::Copy(_) => "copy",
                        },
                        list(
                            &event
                                .images()
                                .iter()
                                .map(|image| label(capture, *image))
                                .collect::<Vec<_>>()
                        )
                    ),
                });
            }
            FrameOp::HostWrite(write) => {
                rows.push(SubmissionRow {
                    sequence: write.sequence,
                    kind: "host",
                    queue: "host".to_owned(),
                    family: None,
                    detail: format!(
                        "write {} offset={} bytes={}",
                        label(capture, write.resource),
                        write.offset,
                        write.data.len()
                    ),
                });
            }
            FrameOp::QueryPoolReset(reset) => {
                rows.push(SubmissionRow {
                    sequence: reset.sequence,
                    kind: "host",
                    queue: "host".to_owned(),
                    family: None,
                    detail: format!(
                        "reset-queries {} first={} count={}",
                        label(capture, reset.pool),
                        reset.first,
                        reset.count
                    ),
                });
            }
            FrameOp::Acquire(acquire) => {
                let mask = if acquire.device_mask != 1 {
                    format!(" deviceMask={}", acquire.device_mask)
                } else {
                    String::new()
                };
                let semaphore = match acquire.semaphore {
                    Some(semaphore) => label(capture, semaphore),
                    None => "-".to_owned(),
                };
                rows.push(SubmissionRow {
                    sequence: acquire.sequence,
                    kind: "acquire",
                    queue: queue_text(capture, acquire.queue),
                    family: Some(queue_family(capture, acquire.queue)),
                    detail: format!(
                        "{} image={} sem={}{mask}",
                        label(capture, acquire.swapchain),
                        acquire.image_index,
                        semaphore
                    ),
                });
            }
            FrameOp::SparseBind(bind) => {
                let mut detail = format!(
                    "buffers={} opaque={} images={}",
                    bind.buffers.len(),
                    bind.opaque_images.len(),
                    bind.images.len()
                );
                if !bind.waits.is_empty() {
                    detail.push_str(&format!(" wait={}", signals_summary(&bind.waits)));
                }
                if !bind.signals.is_empty() {
                    detail.push_str(&format!(" signal={}", signals_summary(&bind.signals)));
                }
                if bind.resource_device_index != 0 || bind.memory_device_index != 0 {
                    detail.push_str(&format!(
                        " resourceDevice={} memoryDevice={}",
                        bind.resource_device_index, bind.memory_device_index
                    ));
                }
                rows.push(SubmissionRow {
                    sequence: bind.sequence,
                    kind: "sparse",
                    queue: queue_text(capture, bind.queue),
                    family: Some(queue_family(capture, bind.queue)),
                    detail,
                });
            }
        }
    }
    rows
}

pub fn submissions(capture: &Capture, frame: u32) -> String {
    let rows = submission_rows(capture, frame);
    if rows.is_empty() {
        return "submissions 0\n".to_owned();
    }
    let mut out = String::from("seq kind queue family detail\n");
    for row in &rows {
        match &row.family {
            Some(family) => out.push_str(&format!(
                "{} {} {} {} {}\n",
                row.sequence, row.kind, row.queue, family, row.detail
            )),
            None => out.push_str(&format!("{} {} {}\n", row.sequence, row.kind, row.detail)),
        }
    }
    out
}

pub fn submissions_info(capture: &Capture, frame: u32) -> Vec<crate::SubmissionInfo> {
    submission_rows(capture, frame)
        .into_iter()
        .map(|row| crate::SubmissionInfo {
            sequence: row.sequence,
            kind: row.kind.to_owned(),
            queue: row.queue,
            family: row.family,
            detail: row.detail,
        })
        .collect()
}

fn queue_family(capture: &Capture, queue: u32) -> String {
    capture
        .queues
        .get(&queue)
        .map(|info| info.family.to_string())
        .unwrap_or_else(|| "-".to_owned())
}

fn signals_summary(signals: &[lampas_model::vulkan::SemaphoreSignal]) -> String {
    signals
        .iter()
        .map(|signal| {
            let mut text = if signal.value == 0 {
                signal.semaphore.raw().to_string()
            } else {
                format!("{}:{}", signal.semaphore.raw(), signal.value)
            };
            if signal.device_index != 0 {
                text.push_str(&format!("@d{}", signal.device_index));
            }
            text
        })
        .collect::<Vec<_>>()
        .join(",")
}

pub fn draw_text(capture: &Capture, frame: &Frame, event: u32) -> Option<String> {
    self::event(capture, frame, event)
}

fn descriptor_kind_name(kind: lampas_model::vulkan::DescriptorKind) -> &'static str {
    use lampas_model::vulkan::DescriptorKind;
    match kind {
        DescriptorKind::Sampler => "sampler",
        DescriptorKind::CombinedImageSampler => "combined-image-sampler",
        DescriptorKind::SampledImage => "sampled-image",
        DescriptorKind::StorageImage => "storage-image",
        DescriptorKind::UniformTexelBuffer => "uniform-texel-buffer",
        DescriptorKind::StorageTexelBuffer => "storage-texel-buffer",
        DescriptorKind::UniformBuffer => "uniform-buffer",
        DescriptorKind::StorageBuffer => "storage-buffer",
        DescriptorKind::UniformBufferDynamic => "uniform-buffer-dynamic",
        DescriptorKind::StorageBufferDynamic => "storage-buffer-dynamic",
        DescriptorKind::InputAttachment => "input-attachment",
        DescriptorKind::InlineUniformBlock => "inline-uniform-block",
        DescriptorKind::AccelerationStructure => "acceleration-structure",
        DescriptorKind::PartitionedAccelerationStructure => "partitioned-acceleration-structure",
        DescriptorKind::Mutable => "mutable",
        DescriptorKind::Tensor => "tensor",
        DescriptorKind::AccelerationStructureNv => "acceleration-structure-nv",
    }
}

fn apply_dynamic_graphics_state(
    pipeline: &mut lampas_model::vulkan::GraphicsPipeline,
    state: &lampas_frame::DrawState,
) {
    use lampas_model::vulkan::GraphicsPipeline;
    let dynamic =
        |pipeline: &GraphicsPipeline, kind: DynamicKind| state.dynamic_gated(pipeline, kind);
    if let Some(DynamicState::CullMode(value)) = dynamic(pipeline, DynamicKind::CullMode) {
        pipeline.cull_mode = *value;
    }
    if let Some(DynamicState::FrontFace(value)) = dynamic(pipeline, DynamicKind::FrontFace) {
        pipeline.front_face = *value;
    }
    if let Some(DynamicState::PolygonMode(value)) = dynamic(pipeline, DynamicKind::PolygonMode) {
        pipeline.polygon_mode = *value;
    }
    if let Some(DynamicState::PrimitiveTopology(value)) =
        dynamic(pipeline, DynamicKind::PrimitiveTopology)
    {
        pipeline.topology = *value;
    }
    if let Some(DynamicState::DepthTestEnable(value)) =
        dynamic(pipeline, DynamicKind::DepthTestEnable)
    {
        pipeline.depth_test = *value;
    }
    if let Some(DynamicState::DepthWriteEnable(value)) =
        dynamic(pipeline, DynamicKind::DepthWriteEnable)
    {
        pipeline.depth_write = *value;
    }
    if let Some(DynamicState::DepthCompareOp(value)) =
        dynamic(pipeline, DynamicKind::DepthCompareOp)
    {
        pipeline.depth_compare = *value;
    }
    if let Some(DynamicState::DepthBoundsTestEnable(value)) =
        dynamic(pipeline, DynamicKind::DepthBoundsTestEnable)
    {
        pipeline.depth_bounds_test = *value;
    }
    if let Some(DynamicState::DepthBias {
        constant,
        clamp,
        slope,
    }) = dynamic(pipeline, DynamicKind::DepthBias)
    {
        pipeline.depth_bias = [*constant, *clamp, *slope];
    }
    if let Some(DynamicState::DepthBias2 {
        constant,
        clamp,
        slope,
        ..
    }) = dynamic(pipeline, DynamicKind::DepthBias2)
    {
        pipeline.depth_bias = [*constant, *clamp, *slope];
        pipeline.depth_bias_enable = true;
    }
    if let Some(DynamicState::DepthBiasEnable(value)) =
        dynamic(pipeline, DynamicKind::DepthBiasEnable)
    {
        pipeline.depth_bias_enable = *value;
    }
    if let Some(DynamicState::StencilTestEnable(value)) =
        dynamic(pipeline, DynamicKind::StencilTestEnable)
    {
        pipeline.stencil_test = *value;
    }
    if let Some(DynamicState::StencilOp {
        faces,
        fail_op,
        pass_op,
        depth_fail_op,
        compare_op,
    }) = dynamic(pipeline, DynamicKind::StencilOp)
    {
        if faces & 1 != 0 {
            pipeline.stencil_front.fail_op = *fail_op;
            pipeline.stencil_front.pass_op = *pass_op;
            pipeline.stencil_front.depth_fail_op = *depth_fail_op;
            pipeline.stencil_front.compare_op = *compare_op;
        }
        if faces & 2 != 0 {
            pipeline.stencil_back.fail_op = *fail_op;
            pipeline.stencil_back.pass_op = *pass_op;
            pipeline.stencil_back.depth_fail_op = *depth_fail_op;
            pipeline.stencil_back.compare_op = *compare_op;
        }
    }
    if let Some(DynamicState::StencilCompareMask { faces, mask }) =
        dynamic(pipeline, DynamicKind::StencilCompareMask)
    {
        if faces & 1 != 0 {
            pipeline.stencil_front.compare_mask = *mask;
        }
        if faces & 2 != 0 {
            pipeline.stencil_back.compare_mask = *mask;
        }
    }
    if let Some(DynamicState::StencilWriteMask { faces, mask }) =
        dynamic(pipeline, DynamicKind::StencilWriteMask)
    {
        if faces & 1 != 0 {
            pipeline.stencil_front.write_mask = *mask;
        }
        if faces & 2 != 0 {
            pipeline.stencil_back.write_mask = *mask;
        }
    }
    if let Some(DynamicState::StencilReference { faces, reference }) =
        dynamic(pipeline, DynamicKind::StencilReference)
    {
        if faces & 1 != 0 {
            pipeline.stencil_front.reference = *reference;
        }
        if faces & 2 != 0 {
            pipeline.stencil_back.reference = *reference;
        }
    }
    if let Some(DynamicState::BlendConstants(values)) =
        dynamic(pipeline, DynamicKind::BlendConstants)
    {
        pipeline.blend_constants = *values;
    }
    if let Some(DynamicState::AlphaToCoverageEnable(value)) =
        dynamic(pipeline, DynamicKind::AlphaToCoverageEnable)
    {
        pipeline.alpha_to_coverage = *value;
    }
    if let Some(DynamicState::LogicOpEnable(value)) = dynamic(pipeline, DynamicKind::LogicOpEnable)
    {
        pipeline.logic_op_enable = *value;
    }
    if let Some(DynamicState::LogicOp(value)) = dynamic(pipeline, DynamicKind::LogicOp) {
        pipeline.logic_op = *value;
    }
    if let Some(DynamicState::ColorBlendEnable { first, masks }) =
        dynamic(pipeline, DynamicKind::ColorBlendEnable)
    {
        for (index, mask) in masks.iter().enumerate() {
            if let Some(attachment) = pipeline
                .color_attachments
                .get_mut(first.saturating_add(index as u32) as usize)
            {
                attachment.blend_enable = *mask != 0;
            }
        }
    }
    if let Some(DynamicState::ColorBlendEquation { first, equations }) =
        dynamic(pipeline, DynamicKind::ColorBlendEquation)
    {
        for (index, equation) in equations.iter().enumerate() {
            if let Some(attachment) = pipeline
                .color_attachments
                .get_mut(first.saturating_add(index as u32) as usize)
            {
                attachment.source_color = equation.source_color;
                attachment.destination_color = equation.destination_color;
                attachment.color_op = equation.color_op;
                attachment.source_alpha = equation.source_alpha;
                attachment.destination_alpha = equation.destination_alpha;
                attachment.alpha_op = equation.alpha_op;
            }
        }
    }
    if let Some(DynamicState::ColorWriteMask { first, masks }) =
        dynamic(pipeline, DynamicKind::ColorWriteMask)
    {
        for (index, mask) in masks.iter().enumerate() {
            if let Some(attachment) = pipeline
                .color_attachments
                .get_mut(first.saturating_add(index as u32) as usize)
            {
                attachment.write_mask = *mask;
            }
        }
    }
    if let Some(DynamicState::SampleMask { masks, .. }) = dynamic(pipeline, DynamicKind::SampleMask)
    {
        pipeline.sample_mask = [
            masks.first().copied().unwrap_or(0),
            masks.get(1).copied().unwrap_or(0),
        ];
    }
}

pub fn draw_report(capture: &Capture, frame: &Frame, event_id: u32) -> Option<crate::DrawReport> {
    use crate::{
        AttachmentReport, BindingReport, BlendStateReport, BlendTargetReport,
        DepthStencilStateReport, IndexStream, RasterizerStateReport, ScissorStateReport,
        StencilFaceReport, VertexStream, ViewportStateReport,
    };
    let event = frame
        .events
        .iter()
        .find(|candidate| candidate.id.raw() == event_id)?;
    let mut report = crate::DrawReport::new(frame.frame, event_id, event.label.clone());
    report.pipeline = event.pipeline;
    if let Some(pipeline_id) = event.pipeline
        && let Some(entry) = capture.objects.get(pipeline_id)
    {
        report.pipeline_kind = Some(
            match &entry.object {
                Object::GraphicsPipeline(_) => "pipeline-graphics",
                Object::ComputePipeline(_) => "pipeline-compute",
                Object::RayTracingPipeline(_) => "pipeline-ray-tracing",
                Object::ExecutionGraphPipeline(_) => "pipeline-execution-graph",
                Object::DataGraphPipeline(_) => "pipeline-data-graph",
                _ => "pipeline-other",
            }
            .to_owned(),
        );
        report.pipeline_detail = Some(label(capture, pipeline_id));
    }
    report.render_targets = event
        .attachments
        .iter()
        .filter(|attachment| {
            attachment
                .usage
                .contains(lampas_frame::AttachmentUsage::COLOR)
        })
        .map(|attachment| AttachmentReport {
            label: label(capture, attachment.image),
            resource: Some(attachment.image),
        })
        .collect();
    if report.render_targets.is_empty() {
        report.render_targets = event
            .targets
            .iter()
            .map(|image| AttachmentReport {
                label: label(capture, *image),
                resource: Some(*image),
            })
            .collect();
    }
    report.depth = event
        .attachments
        .iter()
        .find(|attachment| {
            attachment
                .usage
                .contains(lampas_frame::AttachmentUsage::DEPTH_STENCIL)
        })
        .map(|attachment| AttachmentReport {
            label: label(capture, attachment.image),
            resource: Some(attachment.image),
        })
        .or_else(|| {
            event.depth_target.map(|image| AttachmentReport {
                label: label(capture, image),
                resource: Some(image),
            })
        });
    if let Some(state) = event.state.as_ref() {
        report.viewports = state.viewports.len();
        report.scissors = state.scissors.len();
        report.viewport_rects = state
            .viewports
            .iter()
            .map(|viewport| ViewportStateReport {
                x: f64::from(viewport.x),
                y: f64::from(viewport.y),
                width: f64::from(viewport.width),
                height: f64::from(viewport.height),
                min_depth: f64::from(viewport.min_depth),
                max_depth: f64::from(viewport.max_depth),
            })
            .collect();
        report.scissor_rects = state
            .scissors
            .iter()
            .map(|scissor| ScissorStateReport {
                left: scissor.offset[0],
                top: scissor.offset[1],
                right: scissor.offset[0].saturating_add(scissor.extent[0] as i32),
                bottom: scissor.offset[1].saturating_add(scissor.extent[1] as i32),
            })
            .collect();
        let pipeline_bindings = event
            .pipeline
            .and_then(|pipeline| capture.objects.get(pipeline))
            .and_then(|entry| match &entry.object {
                Object::GraphicsPipeline(pipeline) => Some(pipeline.vertex_bindings.as_slice()),
                _ => None,
            })
            .unwrap_or(&[]);
        report.vertex_buffers = state
            .vertex_buffers
            .iter()
            .map(|binding| VertexStream {
                binding: binding.binding,
                resource: binding.buffer,
                offset: binding.offset,
                size: binding.size,
                stride: binding
                    .stride
                    .or_else(|| {
                        pipeline_bindings
                            .iter()
                            .find(|candidate| candidate.binding == binding.binding)
                            .map(|candidate| u64::from(candidate.stride))
                    })
                    .unwrap_or(0),
            })
            .collect();
        report.index_buffer = state.index_buffer.as_ref().map(|index| IndexStream {
            resource: index.buffer,
            offset: index.offset,
            format: index.index_type,
        });
    }
    let mut graphics_pipeline = event
        .pipeline
        .and_then(|pipeline| capture.objects.get(pipeline))
        .and_then(|entry| match &entry.object {
            Object::GraphicsPipeline(pipeline) => Some((**pipeline).clone()),
            _ => None,
        });
    if let (Some(pipeline), Some(state)) = (graphics_pipeline.as_mut(), event.state.as_ref()) {
        apply_dynamic_graphics_state(pipeline, state);
    }
    if let Some(pipeline) = graphics_pipeline.as_ref() {
        let had_dynamic_blend_constants = event.state.as_ref().is_some_and(|state| {
            state
                .dynamic_gated(pipeline, DynamicKind::BlendConstants)
                .is_some()
        });
        if had_dynamic_blend_constants || pipeline.blend_constants != [0.0; 4] {
            report.blend_factor = Some(pipeline.blend_constants);
        }
        report.stencil_ref = pipeline.stencil_front.reference;
        report.topology = Some(pipeline.topology);
        report.rasterizer = Some(RasterizerStateReport {
            fill: names::polygon_mode(pipeline.polygon_mode)
                .unwrap_or("?")
                .to_owned(),
            cull: names::cull_mode(pipeline.cull_mode),
            front_ccw: pipeline.front_face == 1,
            depth_bias: if pipeline.depth_bias_enable {
                f64::from(pipeline.depth_bias[0])
            } else {
                0.0
            },
            depth_bias_clamp: Some(f64::from(pipeline.depth_bias[1])),
            slope_scaled_depth_bias: Some(f64::from(pipeline.depth_bias[2])),
            depth_clip: Some(pipeline.depth_clip_enable.unwrap_or(!pipeline.depth_clamp)),
            scissor: None,
            multisample: None,
            antialiased_line: None,
            forced_samples: 0,
            conservative: 0,
        });
        report.blend = Some(BlendStateReport {
            alpha_to_coverage: pipeline.alpha_to_coverage,
            independent: None,
            sample_mask: Some(pipeline.sample_mask[0]),
            targets: pipeline
                .color_attachments
                .iter()
                .enumerate()
                .map(|(index, target)| BlendTargetReport {
                    index: index as u32,
                    enabled: target.blend_enable,
                    logic_op_enabled: pipeline.logic_op_enable,
                    src_color: names::blend_factor(target.source_color)
                        .unwrap_or("?")
                        .to_owned(),
                    dst_color: names::blend_factor(target.destination_color)
                        .unwrap_or("?")
                        .to_owned(),
                    color_op: names::blend_op(target.color_op).unwrap_or("?").to_owned(),
                    src_alpha: names::blend_factor(target.source_alpha)
                        .unwrap_or("?")
                        .to_owned(),
                    dst_alpha: names::blend_factor(target.destination_alpha)
                        .unwrap_or("?")
                        .to_owned(),
                    alpha_op: names::blend_op(target.alpha_op).unwrap_or("?").to_owned(),
                    write_mask: u64::from(target.write_mask),
                    logic_op: names::logic_op(pipeline.logic_op).unwrap_or("?").to_owned(),
                })
                .collect(),
        });
        let face = |state: &StencilOpState| StencilFaceReport {
            fail: names::stencil_op(state.fail_op).unwrap_or("?").to_owned(),
            pass: names::stencil_op(state.pass_op).unwrap_or("?").to_owned(),
            zfail: names::stencil_op(state.depth_fail_op)
                .unwrap_or("?")
                .to_owned(),
            compare: names::compare_op(state.compare_op)
                .unwrap_or("?")
                .to_owned(),
        };
        report.depth_stencil = Some(DepthStencilStateReport {
            depth_test: pipeline.depth_test,
            depth_write: pipeline.depth_write,
            depth_compare: names::compare_op(pipeline.depth_compare)
                .unwrap_or("?")
                .to_owned(),
            depth_bounds_test: Some(pipeline.depth_bounds_test),
            stencil_test: pipeline.stencil_test,
            stencil_read_mask: pipeline.stencil_front.compare_mask as u8,
            stencil_write_mask: pipeline.stencil_front.write_mask as u8,
            front: face(&pipeline.stencil_front),
            back: face(&pipeline.stencil_back),
        });
    }
    let event_accesses = super::constants::event_accesses(capture, event);
    report.bindings = event
        .descriptors(capture)
        .into_iter()
        .map(|binding| BindingReport {
            stage: "",
            kind: descriptor_kind_name(binding.kind),
            set: binding.slot,
            binding: binding.binding,
            name: binding.label,
            resource: binding.resource,
            offset: binding.offset,
            size: binding.size,
            detail: Some(format!(
                "arrayIndex={} view={} secondary={}",
                binding.array_index,
                binding
                    .view
                    .map(|view| label(capture, view))
                    .unwrap_or_else(|| "-".to_owned()),
                binding
                    .secondary
                    .map(|secondary| label(capture, secondary))
                    .unwrap_or_else(|| "-".to_owned())
            )),
            access: event_accesses.as_ref().map(|accesses| {
                accesses
                    .iter()
                    .filter_map(|access| access.any_access(binding.slot, binding.binding))
                    .map(crate::BindingAccess::from_shader)
                    .reduce(|left, right| left.combine(right))
                    .unwrap_or(crate::BindingAccess::Unused)
            }),
        })
        .collect();
    let mut resources = std::collections::BTreeSet::new();
    for edge in &event.edges {
        resources.insert(edge.resource);
    }
    for point in &event.syncs {
        resources.insert(point.resource);
    }
    for target in &event.targets {
        resources.insert(*target);
    }
    for attachment in &event.attachments {
        resources.insert(attachment.image);
    }
    if let Some(depth) = event.depth_target {
        resources.insert(depth);
    }
    for binding in &report.bindings {
        if let Some(resource) = binding.resource {
            resources.insert(resource);
        }
    }
    resources.remove(&lampas_core::ObjectId::NONE);
    report.resources = resources.into_iter().collect();
    report.facts.push(format!("query={:?}", event.kind.name()));
    Some(report)
}

pub fn usage_text(
    capture: &Capture,
    path: &Path,
    frame: &Frame,
    resource: ObjectId,
) -> Result<String, Error> {
    if capture.objects.get(resource).is_none() {
        return Err(Error::MissingResource {
            path: path.to_path_buf(),
            resource: resource.raw(),
        });
    }
    Ok(usage(capture, frame, resource))
}

pub fn pipelines_text(capture: &Capture) -> String {
    pipelines(capture)
}

pub fn instrumentation(capture: &Capture) -> String {
    let mut out = String::new();
    let mut rows = 0usize;
    for entry in capture.objects.iter() {
        if let Object::ShaderInstrumentation(instrumentation) = &entry.object {
            out.push_str(&format!(
                "instrumentation {} metrics={}\n",
                entry.id.raw(),
                instrumentation.metric_count
            ));
            for (index, metric) in instrumentation.metrics.iter().enumerate() {
                out.push_str(&format!(
                    "metric {} index={index} name={} description={}\n",
                    entry.id.raw(),
                    quote(&metric.name),
                    quote(&metric.description)
                ));
            }
            rows += 1;
        }
    }
    if rows == 0 {
        out.push_str("instrumentation 0\n");
    }
    out.push_str(&format!(
        "values {}\n",
        capture.shader_instrumentation_values.len()
    ));
    for (index, values) in capture.shader_instrumentation_values.iter().enumerate() {
        out.push_str(&format!(
            "value index={index} instrumentation={} result={} flags={:#x} metrics={} blocks={}\n",
            values.instrumentation.raw(),
            crate::adapter::vulkan::fault::result_name(values.result),
            values.flags,
            values.metric_count,
            values.blocks.len()
        ));
        for (block_index, block) in values.blocks.iter().enumerate() {
            out.push_str(&format!(
                "value-block value={index} index={block_index} result={}/{} stages={} basicBlock={} counters={}\n",
                block.result_index,
                block.result_sub_index,
                names::shader_stage(block.stages),
                block.basic_block_index,
                block
                    .counters
                    .iter()
                    .map(u64::to_string)
                    .collect::<Vec<_>>()
                    .join(",")
            ));
        }
    }
    out
}

pub fn instrumentation_text(capture: &Capture) -> String {
    instrumentation(capture)
}

pub fn instrumentation_view(capture: &Capture, frame: u32) -> crate::view::InstrumentationView {
    use crate::view::{
        InstrumentationMetricView, InstrumentationObjectView, InstrumentationValueBlockView,
        InstrumentationValueView, InstrumentationView,
    };
    let mut objects = Vec::new();
    for entry in capture.objects.iter() {
        if let Object::ShaderInstrumentation(instrumentation) = &entry.object {
            objects.push(InstrumentationObjectView {
                id: entry.id.raw(),
                metric_count: instrumentation.metric_count,
                metrics: instrumentation
                    .metrics
                    .iter()
                    .enumerate()
                    .map(|(index, metric)| InstrumentationMetricView {
                        index,
                        name: metric.name.clone(),
                        description: metric.description.clone(),
                    })
                    .collect(),
            });
        }
    }
    let values = capture
        .shader_instrumentation_values
        .iter()
        .enumerate()
        .map(|(index, values)| InstrumentationValueView {
            index,
            instrumentation: values.instrumentation.raw(),
            result: crate::adapter::vulkan::fault::result_name(values.result).to_owned(),
            flags: values.flags,
            metric_count: values.metric_count,
            blocks: values
                .blocks
                .iter()
                .map(|block| InstrumentationValueBlockView {
                    result_index: block.result_index,
                    result_sub_index: block.result_sub_index,
                    stages: names::shader_stage(block.stages),
                    basic_block_index: block.basic_block_index,
                    counters: block.counters.clone(),
                })
                .collect(),
        })
        .collect();
    InstrumentationView {
        frame,
        metrics: Vec::new(),
        events: Vec::new(),
        objects,
        values,
        validation: None,
    }
}

pub fn shader_instrumentation_text(
    frame: u32,
    event: u32,
    pipeline: ObjectId,
    shader_object: bool,
    stage: &str,
    group: Option<u32>,
    layout: &lampas_shader::counts::Plan,
    counters: &lampas_shader::counts::Counters,
) -> String {
    let group = group
        .map(|index| format!(" group {index}"))
        .unwrap_or_default();
    let mut out = if shader_object {
        format!(
            "instrumentation frame {frame} event {event} stage {stage}{group} shaderObject {} blocks {} instructions {}\n",
            pipeline.raw(),
            layout.blocks.len(),
            layout.instructions.len()
        )
    } else {
        format!(
            "instrumentation frame {frame} event {event} stage {stage}{group} pipeline {} blocks {} instructions {}\n",
            pipeline.raw(),
            layout.blocks.len(),
            layout.instructions.len()
        )
    };
    crate::adapter::query_report::shader_counters_text(&mut out, layout, counters);
    out
}

pub fn submissions_text(capture: &Capture, frame: u32) -> String {
    submissions(capture, frame)
}

#[cfg(test)]
mod tests {
    use super::instrumentation;
    use lampas_core::{GraphicsApi, ObjectId};
    use lampas_frame::Capture;
    use lampas_model::vulkan::{
        Object, ShaderInstrumentation, ShaderInstrumentationMetric,
        ShaderInstrumentationMetricBlock, ShaderInstrumentationValues,
    };

    #[test]
    fn instrumentation_report_lists_metric_descriptors_and_captured_values() {
        let mut capture = Capture::blank(GraphicsApi::Vulkan);
        let id = ObjectId::from_raw(7);
        capture.objects.insert(
            id,
            Some(0),
            "instrumentation".to_owned(),
            Object::ShaderInstrumentation(ShaderInstrumentation {
                metric_count: 1,
                metrics: vec![ShaderInstrumentationMetric {
                    name: "cycles".to_owned(),
                    description: "shader cycles".to_owned(),
                }],
            }),
        );
        capture
            .shader_instrumentation_values
            .push(ShaderInstrumentationValues {
                instrumentation: id,
                result: 5,
                flags: 1,
                metric_count: 1,
                blocks: vec![ShaderInstrumentationMetricBlock {
                    result_index: 2,
                    result_sub_index: 3,
                    stages: 0x10,
                    basic_block_index: 4,
                    counters: vec![99],
                }],
            });
        let text = instrumentation(&capture);
        assert!(text.contains("instrumentation 7 metrics=1"));
        assert!(text.contains("metric 7 index=0 name=cycles description=\"shader cycles\""));
        assert!(text.contains(
            "value index=0 instrumentation=7 result=incomplete flags=0x1 metrics=1 blocks=1"
        ));
        assert!(text.contains(
            "value-block value=0 index=0 result=2/3 stages=FRAGMENT basicBlock=4 counters=99"
        ));
        let empty = instrumentation(&Capture::blank(GraphicsApi::Vulkan));
        assert_eq!(empty, "instrumentation 0\nvalues 0\n");
    }

    #[test]
    fn draw_report_summarizes_neutral_vulkan_event_and_attachments() {
        use lampas_core::EventId;
        use lampas_frame::{AttachmentUsage, EventAttachment, EventKind};
        use lampas_image::ClearValue;

        let capture = Capture::blank(GraphicsApi::Vulkan);
        let image = ObjectId::from_raw(4);
        let event = lampas_frame::Event {
            id: EventId::from_raw(2),
            parent: None,
            depth: 0,
            kind: EventKind::Draw,
            label: "draw indexed".to_owned(),
            queue: 0,
            submission: 1,
            command: None,
            pipeline: None,
            bind_point: 0,
            targets: vec![image],
            depth_target: None,
            attachments: vec![EventAttachment {
                index: 0,
                color_index: Some(0),
                view: ObjectId::from_raw(5),
                image,
                subresource: None,
                resolve: None,
                resolve_subresource: None,
                resolve_mode: None,
                format: None,
                usage: AttachmentUsage::COLOR,
                layout: 0,
                initial_layout: 0,
                final_layout: 0,
                load_op: 0,
                store_op: 0,
                stencil_load_op: 0,
                stencil_store_op: 0,
                clear: ClearValue::ZERO,
                first_use: 0,
                last_use: 0,
                resolve_use: None,
            }],
            render_area: [0; 4],
            view_mask: 0,
            layer_count: 1,
            edges: Vec::new(),
            syncs: Vec::new(),
            flows: Vec::new(),
            state: None,
            query: None,
            draw: None,
            pass: None,
            render_pass: None,
            device_event: None,
            optical_flow_regions: None,
            command_end: 0,
            close_command_end: 0,
            in_secondary: false,
        };
        let frame = lampas_frame::Frame {
            frame: 3,
            events: vec![event],
            roots: Vec::new(),
            draws: vec![0],
            queues: Vec::new(),
            warnings: Vec::new(),
            unordered: Vec::new(),
            address_patches: Vec::new(),
        };
        let report = super::draw_report(&capture, &frame, 2).expect("draw report");
        let value = serde_json::to_value(&report).unwrap();
        assert_eq!(value["frame"], 3);
        assert_eq!(value["event"], 2);
        assert_eq!(value["command"], "draw indexed");
        assert_eq!(value["render_targets"][0]["resource"], 4);
        assert_eq!(value["resources"], serde_json::json!([4]));
        assert!(value["pipeline"].is_null());
    }

    #[test]
    fn state_diff_compares_vulkan_draw_reports() {
        use lampas_core::EventId;
        use lampas_frame::EventKind;

        let capture = Capture::blank(GraphicsApi::Vulkan);
        let make_event = |id: u32, label: &str, image: u32| lampas_frame::Event {
            id: EventId::from_raw(id),
            parent: None,
            depth: 0,
            kind: EventKind::Draw,
            label: label.to_owned(),
            queue: 0,
            submission: 1,
            command: None,
            pipeline: None,
            bind_point: 0,
            targets: vec![ObjectId::from_raw(image)],
            depth_target: None,
            attachments: Vec::new(),
            render_area: [0; 4],
            view_mask: 0,
            layer_count: 1,
            edges: Vec::new(),
            syncs: Vec::new(),
            flows: Vec::new(),
            state: None,
            query: None,
            draw: None,
            pass: None,
            render_pass: None,
            device_event: None,
            optical_flow_regions: None,
            command_end: 0,
            close_command_end: 0,
            in_secondary: false,
        };
        let frame = lampas_frame::Frame {
            frame: 3,
            events: vec![
                make_event(1, "draw first", 4),
                make_event(2, "draw second", 5),
            ],
            roots: Vec::new(),
            draws: vec![0, 1],
            queues: Vec::new(),
            warnings: Vec::new(),
            unordered: Vec::new(),
            address_patches: Vec::new(),
        };
        let left = super::draw_report(&capture, &frame, 1).expect("left draw report");
        let right = super::draw_report(&capture, &frame, 2).expect("right draw report");
        let report = crate::state_diff(&left, &right);
        assert!(!report.identical);
        assert!(report.differences.iter().any(|difference| {
            difference.category == crate::StateDiffCategory::State
                && difference.field == "command"
                && difference.left == "draw first"
                && difference.right == "draw second"
        }));
        assert!(report.differences.iter().any(|difference| {
            difference.category == crate::StateDiffCategory::Attachment
                && difference.field == "render_targets[0].resource"
                && difference.left == "4"
                && difference.right == "5"
        }));
        assert!(report.differences.iter().any(|difference| {
            difference.category == crate::StateDiffCategory::Binding
                && difference.field == "resources[0]"
                && difference.left == "4"
                && difference.right == "5"
        }));
        let text = crate::state_diff_text(&report);
        assert!(
            text.starts_with(
                "state-diff identical=0 left-frame=3 left-event=1 right-frame=3 right-event=2"
            ),
            "{text}"
        );
        let identical = crate::state_diff(&left, &left);
        assert!(identical.identical);
    }
}
