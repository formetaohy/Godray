use std::fmt::Write as _;

use crate::geometry;
use crate::{
    DrawReport, Flow, FlowEdge, History, PipelineInfo, Statistics, StatisticsData, SubmissionInfo,
    TimingInfo, Usage,
};
use godray_image::ImageAspect;
use godray_model::profile::GpuProfile;

use crate::adapter::format::{bytes, decimal, duration, flag, quote, short};

pub(crate) fn replay_profile_gpu(
    samples: Option<&[godray_model::profile::ProfileSample]>,
    diagnostics: &[String],
    compute: impl FnOnce(&[godray_model::profile::ProfileSample]) -> GpuProfile,
) -> Option<GpuProfile> {
    match samples {
        Some(samples) => Some(compute(samples).with_diagnostics(diagnostics.to_vec())),
        None if !diagnostics.is_empty() => {
            Some(GpuProfile::default().with_diagnostics(diagnostics.to_vec()))
        }
        None => None,
    }
}

pub(crate) fn replay_profile_text_from(
    frame: u32,
    phases: impl IntoIterator<Item = (&'static str, u64)>,
    total_nanos: u64,
    commands: usize,
    resources: usize,
    submissions: usize,
    validation: Option<(usize, &[String])>,
    samples: Option<&[godray_model::profile::ProfileSample]>,
    diagnostics: &[String],
    compute: impl FnOnce(&[godray_model::profile::ProfileSample]) -> GpuProfile,
) -> String {
    let gpu = replay_profile_gpu(samples, diagnostics, compute);
    replay_profile_text(
        frame,
        phases,
        total_nanos,
        commands,
        resources,
        submissions,
        validation,
        gpu.as_ref(),
    )
}

pub(crate) fn replay_profile_view(
    frame: u32,
    phases: impl IntoIterator<Item = (&'static str, u64)>,
    total_nanos: u64,
    commands: usize,
    resources: usize,
    submissions: usize,
    validation: Option<(usize, &[String])>,
    samples: Option<&[godray_model::profile::ProfileSample]>,
    diagnostics: &[String],
    capabilities: Vec<crate::view::ReplayCapabilityView>,
    compute: impl FnOnce(&[godray_model::profile::ProfileSample]) -> GpuProfile,
) -> crate::view::ProfileView {
    let gpu = match samples {
        Some(samples) => Some(
            crate::view::GpuProfileView::new(
                &compute(samples).with_diagnostics(diagnostics.to_vec()),
            )
            .with_capabilities(capabilities),
        ),
        None if !diagnostics.is_empty() || !capabilities.is_empty() => Some(
            crate::view::GpuProfileView::new(
                &GpuProfile::default().with_diagnostics(diagnostics.to_vec()),
            )
            .with_capabilities(capabilities),
        ),
        None => None,
    };
    crate::view::ProfileView::new(
        frame,
        phases,
        total_nanos,
        commands,
        resources,
        submissions,
        validation.map(|(errors, messages)| crate::view::ValidationView {
            errors,
            messages: messages.to_vec(),
        }),
        gpu,
    )
}

pub(crate) fn replay_profile_text(
    frame: u32,
    phases: impl IntoIterator<Item = (&'static str, u64)>,
    total_nanos: u64,
    commands: usize,
    resources: usize,
    submissions: usize,
    validation: Option<(usize, &[String])>,
    gpu: Option<&GpuProfile>,
) -> String {
    let mut out = format!("profile frame {frame}\n");
    for (name, nanos) in phases {
        let _ = writeln!(out, "phase {name} {}", duration(nanos));
    }
    let _ = writeln!(out, "total {}", duration(total_nanos));
    let _ = writeln!(out, "commands {commands}");
    let _ = writeln!(out, "resources {resources}");
    let _ = writeln!(out, "submissions {submissions}");
    if let Some((errors, messages)) = validation {
        let _ = writeln!(out, "validation errors {errors}");
        for message in messages {
            let _ = writeln!(out, "validation {message}");
        }
    }
    if let Some(gpu) = gpu {
        out.push_str(&gpu_profile_text(gpu));
    }
    out
}

pub fn gpu_profile_text(profile: &GpuProfile) -> String {
    let mut out = String::new();
    let _ = writeln!(
        out,
        "gpu total={} measured={} spans={}",
        duration(profile.total_nanos as u64),
        profile.measured,
        profile.spans.len()
    );
    for diagnostic in &profile.diagnostics {
        let _ = writeln!(out, "diagnostic {diagnostic}");
    }
    if profile.spans.is_empty() {
        return out;
    }
    let has_counters = profile.spans.iter().any(|span| !span.counters.is_empty());
    if has_counters {
        out.push_str("event kind gpu share pass label counters\n");
    } else {
        out.push_str("event kind gpu share pass label\n");
    }
    for span in &profile.spans {
        let share = if profile.total_nanos > 0.0 {
            span.nanos.unwrap_or_default() / profile.total_nanos * 100.0
        } else {
            0.0
        };
        let _ = write!(
            out,
            "{} {} {} {}% {} {}",
            span.event,
            span.kind.name(),
            span.nanos
                .map(|nanos| duration(nanos as u64))
                .unwrap_or_else(|| "-".to_owned()),
            decimal(share, 1),
            span.pass
                .map(|pass| pass.to_string())
                .unwrap_or_else(|| "-".to_owned()),
            quote(&span.label)
        );
        if has_counters {
            let counters = if span.counters.is_empty() {
                "-".to_owned()
            } else {
                quote(
                    &span
                        .counters
                        .iter()
                        .map(|counter| format!("{}={}", counter.name(), counter.value))
                        .collect::<Vec<_>>()
                        .join(","),
                )
            };
            let _ = write!(out, " {counters}");
        }
        out.push('\n');
    }
    out
}

fn flow_edge_text(out: &mut String, edge: &FlowEdge) {
    let name = if edge.name.is_empty() {
        "-".to_owned()
    } else {
        quote(&edge.name)
    };
    let _ = write!(
        out,
        "edge from={} to={} depth={} resource={} kind={} name={} access={}",
        edge.from,
        edge.to,
        edge.depth,
        edge.resource.raw(),
        edge.kind,
        name,
        edge.access.name()
    );
    if !edge.elements.is_empty() {
        let items: Vec<String> = edge
            .elements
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
    if !edge.ranges.is_empty() {
        let items: Vec<String> = edge
            .ranges
            .iter()
            .map(|range| format!("{}+{}:{}", range.offset, range.size, range.access.name()))
            .collect();
        let _ = write!(out, " ranges={}", items.join(","));
    }
    out.push('\n');
}

pub fn flow_text(flow: &Flow) -> String {
    let mut out = format!(
        "flow frame={} event={} kind={} command={}\n",
        flow.frame,
        flow.event,
        flow.kind,
        quote(&flow.command)
    );
    let _ = writeln!(out, "upstream {}", flow.upstream.len());
    for edge in &flow.upstream {
        flow_edge_text(&mut out, edge);
    }
    let _ = writeln!(out, "downstream {}", flow.downstream.len());
    for edge in &flow.downstream {
        flow_edge_text(&mut out, edge);
    }
    out
}

pub fn usage_text(usage: &Usage) -> String {
    let name = if usage.resource.name.is_empty() {
        "-".to_owned()
    } else {
        quote(&usage.resource.name)
    };
    let mut out = format!(
        "resource {} {} {}\n",
        usage.resource.id.raw(),
        usage.resource.kind,
        name
    );
    out.push_str("event access command\n");
    for row in &usage.rows {
        let _ = write!(out, "{} {} {}", row.event, row.access.name(), row.command);
        if !row.elements.is_empty() {
            let items: Vec<String> = row
                .elements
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
        if !row.ranges.is_empty() {
            let items: Vec<String> = row
                .ranges
                .iter()
                .map(|range| format!("{}+{}:{}", range.offset, range.size, range.access.name()))
                .collect();
            let _ = write!(out, " ranges={}", items.join(","));
        }
        out.push('\n');
    }
    if usage.rows.is_empty() {
        out.push_str("uses 0\n");
    }
    out
}

fn statistics_number(value: f64) -> String {
    if !value.is_finite() {
        return value.to_string();
    }
    if value == 0.0 {
        return "0".to_owned();
    }
    if value.fract() == 0.0 && value.abs() < 1e15 {
        return format!("{value:.0}");
    }
    let magnitude = value.abs();
    if (1e-4..1e9).contains(&magnitude) {
        let text = format!("{value:.6}");
        let trimmed = text.trim_end_matches('0').trim_end_matches('.');
        if trimmed.is_empty() || trimmed == "-" {
            "0".to_owned()
        } else {
            trimmed.to_owned()
        }
    } else {
        format!("{value:.6e}")
    }
}

fn statistics_optional(value: Option<f64>) -> String {
    value.map_or_else(|| "-".to_owned(), statistics_number)
}

pub fn statistics_text(statistics: &Statistics) -> String {
    let name = if statistics.name.is_empty() {
        "-".to_owned()
    } else {
        quote(&statistics.name)
    };
    let origin = match statistics.event {
        Some(event) => format!("event={event}"),
        None => match statistics.stage {
            godray_model::ContentStage::Start => "stage=start".to_owned(),
            godray_model::ContentStage::End => "stage=end".to_owned(),
        },
    };
    let mut out = format!(
        "resource {} {} {} {origin}",
        statistics.resource.raw(),
        statistics.kind,
        name
    );
    match &statistics.data {
        StatisticsData::Buffer(buffer) => {
            let _ = writeln!(out, " bytes={}", bytes(buffer.bytes));
            let _ = writeln!(
                out,
                "min={} max={} mean={} nonzero={} distinct={}",
                buffer
                    .min
                    .map_or_else(|| "-".to_owned(), |value| value.to_string()),
                buffer
                    .max
                    .map_or_else(|| "-".to_owned(), |value| value.to_string()),
                statistics_optional(buffer.mean),
                buffer.nonzero,
                buffer.distinct
            );
        }
        StatisticsData::Image(image) => {
            let selection = &statistics.selection;
            let _ = writeln!(
                out,
                " format={} aspect={} extent={}x{}x{} mip={} layer={} sample={}",
                image.format.bare_name(),
                image.aspect.name(),
                image.extent[0],
                image.extent[1],
                image.extent[2],
                selection.mip_level,
                selection.array_layer,
                selection.sample
            );
            let bounds = match image.bounds {
                Some((minimum, maximum)) => format!(
                    "{},{},{}..{},{},{}",
                    minimum[0], minimum[1], minimum[2], maximum[0], maximum[1], maximum[2]
                ),
                None => "-".to_owned(),
            };
            let _ = writeln!(
                out,
                "pixels={} nonzeroPixels={} bounds={bounds}",
                image.pixels, image.nonzero_pixels
            );
            let anomalies = &image.anomalies;
            let _ = writeln!(
                out,
                "anomalies nan={} posInf={} negInf={} negative={} aboveOne={}",
                anomalies.nan.pixels,
                anomalies.positive_infinity.pixels,
                anomalies.negative_infinity.pixels,
                anomalies.negative.pixels,
                anomalies.above_one.pixels
            );
            for (name, region) in [
                ("nan", anomalies.nan),
                ("posInf", anomalies.positive_infinity),
                ("negInf", anomalies.negative_infinity),
                ("negative", anomalies.negative),
                ("aboveOne", anomalies.above_one),
            ] {
                if region.pixels == 0 {
                    continue;
                }
                let bounds = match region.bounds {
                    Some((minimum, maximum)) => format!(
                        "{},{},{}..{},{},{}",
                        minimum[0], minimum[1], minimum[2], maximum[0], maximum[1], maximum[2]
                    ),
                    None => "-".to_owned(),
                };
                let first = region
                    .first
                    .map(|point| format!("{},{},{}", point[0], point[1], point[2]))
                    .unwrap_or_else(|| "-".to_owned());
                let _ = writeln!(
                    out,
                    "anomaly {name} pixels={} bounds={bounds} first={first}",
                    region.pixels
                );
            }
            for channel in &image.channels {
                let positions = |position: Option<[u32; 3]>| {
                    position.map_or_else(
                        || "-".to_owned(),
                        |point| format!("{},{},{}", point[0], point[1], point[2]),
                    )
                };
                let _ = writeln!(
                    out,
                    "channel {} min={} minAt={} max={} maxAt={} mean={} nonzero={} nan={} posInf={} negInf={} belowZero={} aboveOne={}",
                    channel.name,
                    statistics_optional(channel.min),
                    positions(channel.min_position),
                    statistics_optional(channel.max),
                    positions(channel.max_position),
                    statistics_optional(channel.mean),
                    channel.nonzero,
                    channel.nan,
                    channel.positive_infinity,
                    channel.negative_infinity,
                    channel.below_zero,
                    channel.above_one
                );
                let histogram = channel
                    .histogram
                    .iter()
                    .map(u64::to_string)
                    .collect::<Vec<_>>()
                    .join(",");
                let _ = writeln!(
                    out,
                    "histogram {} bins={} counts={histogram}",
                    channel.name,
                    channel.histogram.len()
                );
            }
        }
    }
    out
}

pub(crate) fn draw_text(report: &DrawReport) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "frame {} event {}", report.frame, report.event);
    let _ = writeln!(out, "command {}", report.command);
    let _ = writeln!(
        out,
        "pipeline {}",
        report
            .pipeline
            .map_or_else(|| "none".to_owned(), |id| id.raw().to_string())
    );
    if let Some(kind) = &report.pipeline_kind {
        let _ = writeln!(
            out,
            "{kind} {}",
            report.pipeline_detail.as_deref().unwrap_or("")
        );
    }
    let _ = writeln!(
        out,
        "state-object {}",
        report
            .state_object
            .map_or_else(|| "none".to_owned(), |id| id.raw().to_string())
    );
    for fact in &report.facts {
        out.push_str(fact);
        out.push('\n');
    }
    let targets: Vec<&str> = report
        .render_targets
        .iter()
        .map(|target| target.label.as_str())
        .collect();
    let depth = report
        .depth
        .as_ref()
        .map_or_else(|| "none".to_owned(), |depth| depth.label.clone());
    let _ = writeln!(out, "render-targets {} depth {depth}", targets.join(","));
    let _ = writeln!(
        out,
        "topology {} vertex-buffers {} index-buffer {} viewports {} scissors {} stencil-ref {}",
        report
            .topology
            .map_or_else(|| "none".to_owned(), |value| value.to_string()),
        report.vertex_buffers.len(),
        report.index_buffer.map_or_else(
            || "none".to_owned(),
            |index| format!(
                "{}@{} format {}",
                index.resource.raw(),
                index.offset,
                index.format
            )
        ),
        report.viewports,
        report.scissors,
        report.stencil_ref
    );
    if let Some(factor) = report.blend_factor {
        let _ = writeln!(
            out,
            "blend-factor {} {} {} {}",
            factor[0], factor[1], factor[2], factor[3]
        );
    }
    for binding in &report.vertex_buffers {
        let _ = match binding.size {
            Some(size) => writeln!(
                out,
                "vertex-buffer {} resource {} offset {} size {size} stride {}",
                binding.binding,
                binding.resource.raw(),
                binding.offset,
                binding.stride
            ),
            None => writeln!(
                out,
                "vertex-buffer {} resource {} offset {} stride {}",
                binding.binding,
                binding.resource.raw(),
                binding.offset,
                binding.stride
            ),
        };
    }
    if let Some(rasterizer) = &report.rasterizer {
        let _ = write!(
            out,
            "raster polygon={} cull={} front={} bias={}",
            rasterizer.fill,
            rasterizer.cull,
            if rasterizer.front_ccw {
                "COUNTER_CLOCKWISE"
            } else {
                "CLOCKWISE"
            },
            short(rasterizer.depth_bias)
        );
        if let Some(clamp) = rasterizer.depth_bias_clamp {
            let _ = write!(out, " biasClamp={}", short(clamp));
        }
        if let Some(slope) = rasterizer.slope_scaled_depth_bias {
            let _ = write!(out, " slopeBias={}", short(slope));
        }
        if let Some(depth_clip) = rasterizer.depth_clip {
            let _ = write!(out, " depthClip={}", flag(depth_clip));
        }
        if let Some(scissor) = rasterizer.scissor {
            let _ = write!(out, " scissor={}", flag(scissor));
        }
        if let Some(multisample) = rasterizer.multisample {
            let _ = write!(out, " multisample={}", flag(multisample));
        }
        if let Some(antialiased_line) = rasterizer.antialiased_line {
            let _ = write!(out, " antialiasedLine={}", flag(antialiased_line));
        }
        let _ = writeln!(
            out,
            " forcedSamples={} conservative={}",
            rasterizer.forced_samples, rasterizer.conservative
        );
    }
    if let Some(blend) = &report.blend {
        let _ = write!(
            out,
            "blend alphaToCoverage={}",
            flag(blend.alpha_to_coverage)
        );
        if let Some(independent) = blend.independent {
            let _ = write!(out, " independent={}", flag(independent));
        }
        if let Some(mask) = blend.sample_mask {
            let _ = write!(out, " sampleMask={mask:#x}");
        }
        let _ = writeln!(out, " targets={}", blend.targets.len());
        for target in blend.targets.iter().filter(|target| target.enabled) {
            let _ = writeln!(
                out,
                "blend-target {} enabled={} src={} dst={} op={} srcAlpha={} dstAlpha={} opAlpha={} writeMask={:#x} logicOp={}",
                target.index,
                flag(target.enabled),
                target.src_color,
                target.dst_color,
                target.color_op,
                target.src_alpha,
                target.dst_alpha,
                target.alpha_op,
                target.write_mask,
                if target.logic_op_enabled {
                    target.logic_op.as_str()
                } else {
                    "off"
                }
            );
        }
    }
    if let Some(depth) = &report.depth_stencil {
        let _ = write!(
            out,
            "depth test={} write={} cmp={}",
            flag(depth.depth_test),
            flag(depth.depth_write),
            depth.depth_compare
        );
        if let Some(bounds) = depth.depth_bounds_test {
            let _ = write!(out, " boundsTest={}", flag(bounds));
        }
        out.push('\n');
        let _ = writeln!(
            out,
            "stencil test={} read={:#x} write={:#x} front=fail:{},pass:{},zfail:{},cmp:{} back=fail:{},pass:{},zfail:{},cmp:{}",
            flag(depth.stencil_test),
            depth.stencil_read_mask,
            depth.stencil_write_mask,
            depth.front.fail,
            depth.front.pass,
            depth.front.zfail,
            depth.front.compare,
            depth.back.fail,
            depth.back.pass,
            depth.back.zfail,
            depth.back.compare
        );
    }
    for (index, viewport) in report.viewport_rects.iter().enumerate() {
        let _ = writeln!(
            out,
            "viewport {index} {},{},{},{} depth={},{}",
            short(viewport.x),
            short(viewport.y),
            short(viewport.width),
            short(viewport.height),
            short(viewport.min_depth),
            short(viewport.max_depth)
        );
    }
    for (index, scissor) in report.scissor_rects.iter().enumerate() {
        let _ = writeln!(
            out,
            "scissor {index} {},{},{}x{}",
            scissor.left,
            scissor.top,
            scissor.right.saturating_sub(scissor.left),
            scissor.bottom.saturating_sub(scissor.top)
        );
    }
    for parameter in &report.root_parameters {
        let _ = writeln!(
            out,
            "root-parameter {} visibility={} kind={} {}",
            parameter.index, parameter.visibility, parameter.kind, parameter.detail
        );
    }
    for binding in &report.bindings {
        let _ = write!(
            out,
            "binding stage={} kind={} set={} binding={} resource={} offset={}",
            binding.stage,
            binding.kind,
            binding.set,
            binding.binding,
            binding
                .resource
                .map_or_else(|| "-".to_owned(), |resource| resource.raw().to_string()),
            binding.offset
        );
        if let Some(size) = binding.size {
            let _ = write!(out, " size={size}");
        }
        if !binding.name.is_empty() {
            let _ = write!(out, " name={}", quote(&binding.name));
        }
        if let Some(detail) = &binding.detail {
            let _ = write!(out, " {detail}");
        }
        if let Some(access) = binding.access {
            let _ = write!(out, " access={}", access.name());
        }
        out.push('\n');
    }
    for line in &report.extra {
        out.push_str(line);
        out.push('\n');
    }
    let _ = writeln!(
        out,
        "event-resources {}",
        report
            .resources
            .iter()
            .map(|resource| resource.raw().to_string())
            .collect::<Vec<_>>()
            .join(",")
    );
    out
}

fn pixel_text(value: Option<[f32; 4]>, aspect: ImageAspect) -> String {
    let Some(value) = value else {
        return "unknown".to_owned();
    };
    let short_component = |component: f32| short(f64::from(component));
    match aspect {
        ImageAspect::Color => format!(
            "({},{},{},{})",
            short_component(value[0]),
            short_component(value[1]),
            short_component(value[2]),
            short_component(value[3])
        ),
        ImageAspect::Depth => short_component(value[0]),
        ImageAspect::Stencil => format!("{}", value[0].round() as u32),
        ImageAspect::Plane0 | ImageAspect::Plane1 | ImageAspect::Plane2 => {
            format!(
                "({},{})",
                short_component(value[0]),
                short_component(value[1])
            )
        }
    }
}

fn history_value(reading: Option<&crate::HistoryReading>, aspect: ImageAspect) -> String {
    let Some(reading) = reading else {
        return "unknown".to_owned();
    };
    let value = reading.value();
    match aspect {
        ImageAspect::Color => format!(
            "({},{},{},{})",
            short(value[0]),
            short(value[1]),
            short(value[2]),
            short(value[3])
        ),
        ImageAspect::Depth => short(value[0]),
        ImageAspect::Stencil => format!("{}", value[0].round() as u32),
        ImageAspect::Plane0 | ImageAspect::Plane1 | ImageAspect::Plane2 => {
            let channels = usize::from(reading.channels()).max(1);
            let parts: Vec<String> = value[..channels.min(4)]
                .iter()
                .map(|channel| short(*channel))
                .collect();
            format!("({})", parts.join(","))
        }
    }
}

fn snapshot_value(snapshot: &crate::HistorySnapshot, aspect: ImageAspect) -> String {
    history_value(snapshot.value.as_ref(), aspect)
}

fn history_mask(before: &[crate::HistoryReading], after: &[crate::HistoryReading]) -> Option<u64> {
    if before.is_empty() || after.is_empty() {
        return None;
    }
    let mut mask = 0u64;
    for (index, (left, right)) in before.iter().zip(after.iter()).enumerate() {
        if index >= 64 {
            break;
        }
        if left.bytes() != right.bytes() {
            mask |= 1u64 << index;
        }
    }
    Some(mask)
}

fn history_samples(snapshot: &crate::HistorySnapshot, aspect: ImageAspect) -> String {
    snapshot
        .samples
        .iter()
        .map(|sample| history_value(Some(sample), aspect))
        .collect::<Vec<_>>()
        .join(",")
}

fn history_tests(tests: &crate::HistoryTests) -> String {
    let compare = godray_model::vulkan::names::compare_op(tests.depth_compare).unwrap_or("?");
    let cull = godray_model::vulkan::names::cull_mode(tests.cull_mode);
    let topology = godray_model::vulkan::names::primitive_topology(tests.topology).unwrap_or("?");
    let mask = tests
        .color_write_mask
        .map(|mask| format!("{mask:#x}"))
        .unwrap_or_else(|| "-".to_owned());
    let write_enable = tests
        .color_write_enable
        .map(|enable| if enable { "on" } else { "off" })
        .unwrap_or("-");
    let logic = match tests.logic_op_enable {
        true => godray_model::vulkan::names::logic_op(tests.logic_op).unwrap_or("?"),
        false => "off",
    };
    let mut text = format!(
        "depthTest={} depthWrite={} depthCompare={compare} stencilTest={} cull={cull} topology={topology} writeMask={mask} writeEnable={write_enable} blend={} logicOp={logic} channels={:#x} rasterizerDiscard={} sampleMask={:#x}/{:#x} depthReadOnly={} stencilReadOnly={} discardRectangles={} exclusiveScissors={}",
        flag(tests.depth_test),
        flag(tests.depth_write),
        flag(tests.stencil_test),
        flag(tests.blend),
        tests.channels,
        flag(tests.rasterizer_discard),
        tests.sample_mask[0],
        tests.sample_mask[1],
        flag(tests.depth_read_only),
        flag(tests.stencil_read_only),
        match tests.discard_rectangles {
            Some((mode, count)) => format!(
                "{}:{count}",
                match mode {
                    0 => "inclusive",
                    _ => "exclusive",
                }
            ),
            None => "-".to_owned(),
        },
        tests.exclusive_scissors,
    );
    if !tests.viewport_known || !tests.scissor_known {
        text.push_str(&format!(
            " viewportKnown={} scissorKnown={}",
            flag(tests.viewport_known),
            flag(tests.scissor_known)
        ));
    }
    text
}

fn history_window_text(out: &mut String, window: &godray_image::TexelWindow) {
    if window.is_plane() {
        out.push_str(&format!(
            " element={},{} elementBytes={}",
            window.element[0], window.element[1], window.element_bytes
        ));
    } else if window.is_block() {
        out.push_str(&format!(
            " block={},{} texel={},{} blockBytes={}",
            window.offset[0],
            window.offset[1],
            window.local[0],
            window.local[1],
            window.element_bytes
        ));
    }
}

pub(crate) fn history_text(history: &History) -> String {
    let aspect = history.aspect;
    let mut out = format!(
        "image {} {} {}x{} pixel {},{}\n",
        history.image.raw(),
        history.format,
        history.extent[0],
        history.extent[1],
        history.x,
        history.y
    );
    out.push_str(&format!(
        "mip={} layer={} aspect={} samples={} writers={}",
        history.mip_level,
        history.array_layer,
        aspect.name(),
        history.samples,
        history.writers.len()
    ));
    if let Some(window) = history.window.as_ref() {
        history_window_text(&mut out, window);
    }
    out.push('\n');
    if let Some(initial) = &history.initial_snapshot {
        out.push_str(&format!("initial {}\n", snapshot_value(initial, aspect)));
    } else if let Some(value) = history.initial {
        out.push_str(&format!("initial {}\n", pixel_text(Some(value), aspect)));
    } else {
        out.push_str(&format!("initial {}\n", pixel_text(None, aspect)));
    }
    for entry in &history.entries {
        let _ = write!(
            out,
            "event {} {} {}",
            entry.writer.event,
            entry.writer.kind,
            quote(&entry.writer.command)
        );
        if !entry.writer.elements.is_empty() {
            let items: Vec<String> = entry
                .writer
                .elements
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
        if !entry.writer.ranges.is_empty() {
            let items: Vec<String> = entry
                .writer
                .ranges
                .iter()
                .map(|range| format!("{}+{}:{}", range.offset, range.size, range.access.name()))
                .collect();
            let _ = write!(out, " ranges={}", items.join(","));
        }
        if entry.carries_value {
            if !entry.probed {
                out.push_str(&format!(
                    " {} changed=-",
                    snapshot_value(&entry.after, aspect)
                ));
            } else if entry.changed {
                out.push_str(&format!(
                    " {}>{} changed=1",
                    snapshot_value(&entry.before, aspect),
                    snapshot_value(&entry.after, aspect)
                ));
            } else {
                out.push_str(&format!(
                    " {} changed=0",
                    snapshot_value(&entry.after, aspect)
                ));
            }
        } else {
            out.push_str(&format!(" changed=- resolution={:?}", entry.resolution));
        }
        if history.samples > 1
            && let Some(mask) = entry.change.written_mask()
        {
            out.push_str(&format!(
                " sampleChangedMask={mask:#x} sampleChangeComplete={}",
                flag(entry.change.complete)
            ));
        }
        if history.samples > 1 && !entry.after.samples.is_empty() {
            out.push_str(&format!(
                " samples={}",
                history_samples(&entry.after, aspect)
            ));
        }
        if let Some(mask) = history_mask(&entry.before.depth, &entry.after.depth) {
            out.push_str(&format!(" depthChangedMask={mask:#x}"));
        }
        if let Some(mask) = history_mask(&entry.before.stencil, &entry.after.stencil) {
            out.push_str(&format!(" stencilChangedMask={mask:#x}"));
        }
        if entry.carries_value {
            out.push_str(&format!(" outcome={}", entry.outcome.name()));
        }
        if !entry.blockers.is_empty() {
            out.push_str(&format!(" blockedBy={}", entry.blockers.join("+")));
        }
        if let Some(clear) = entry.clear
            && entry.changed
        {
            out.push_str(&format!(" clear={}", clear.summary()));
        }
        if let Some(tests) = &entry.tests
            && !entry.changed
            && entry.probed
        {
            out.push_str(&format!(" tests=({})", history_tests(tests)));
            if !entry.variants.is_empty() {
                let tried: Vec<String> = entry
                    .variants
                    .iter()
                    .map(|variant| {
                        format!(
                            "{}={}",
                            variant.name,
                            match variant.wrote {
                                true => "wrote",
                                false => "blocked",
                            }
                        )
                    })
                    .collect();
                out.push_str(&format!(" variants=({})", tried.join(",")));
                out.push_str(&format!(
                    " blockedBy={}",
                    match entry.blocked_by.is_empty() {
                        true => "none".to_owned(),
                        false => entry.blocked_by.join("+"),
                    }
                ));
            }
        }
        out.push('\n');
    }
    if let Some(end) = history.end {
        out.push_str(&format!("end {}\n", pixel_text(Some(end), aspect)));
    }
    match history.first_change {
        Some(index) => out.push_str(&format!("firstChange {index}\n")),
        None => out.push_str("firstChange -\n"),
    }
    if history.truncated {
        out.push_str("truncated 1\n");
    }
    for note in &history.notes {
        out.push_str(&format!("note {}\n", quote(note)));
    }
    out
}

pub(crate) fn pipelines_text(pipelines: &[PipelineInfo], limit: Option<usize>) -> String {
    let mut listing = crate::listing::Listing::new("pipelines", "id kind detail").limit(limit);
    for pipeline in pipelines {
        listing.row(|| {
            let mut row = format!("{} {}", pipeline.id.raw(), pipeline.kind);
            for (key, value) in &pipeline.fields {
                row.push_str(&format!(" {key}={value}"));
            }
            row
        });
    }
    listing.text()
}

pub(crate) fn submissions_text(submissions: &[SubmissionInfo], limit: Option<usize>) -> String {
    let mut listing =
        crate::listing::Listing::new("submissions", "seq kind queue family detail").limit(limit);
    for submission in submissions {
        let family = submission.family.as_deref().unwrap_or("-");
        listing.push(format!(
            "{} {} {} {family} {}",
            submission.sequence, submission.kind, submission.queue, submission.detail
        ));
    }
    listing.text()
}

pub fn shader_counters_text(
    out: &mut String,
    layout: &godray_shader::counts::Plan,
    counters: &godray_shader::counts::Counters,
) {
    for block in &layout.blocks {
        let _ = writeln!(
            out,
            "block index={} count={} firstInstruction={} instructions={}",
            block.index,
            counters.blocks[block.index as usize],
            block.first_instruction,
            block.instruction_count
        );
    }
    for instruction in &layout.instructions {
        let _ = write!(
            out,
            "instruction index={} block={} count={} text={}",
            instruction.index,
            instruction.block,
            counters.instructions[instruction.index as usize],
            quote(&instruction.text)
        );
        if let Some(source) = &instruction.source {
            let _ = write!(out, " source={}", source.text());
        }
        out.push('\n');
    }
    for source in godray_shader::counts::source_executions(layout, counters) {
        let file = source
            .file
            .as_deref()
            .map(quote)
            .unwrap_or_else(|| "-".to_owned());
        let _ = writeln!(
            out,
            "source file={} line={} executions={} instructions={}",
            file, source.line, source.executions, source.instructions
        );
    }
}

pub(crate) fn elapsed_text(timing: &TimingInfo) -> String {
    if timing.elapsed.is_empty() {
        return String::new();
    }
    let mut out = String::from("elapsed event end pool query depth ns label\n");
    for entry in &timing.elapsed {
        let _ = writeln!(
            out,
            "{} {} {} {} {} {} {}",
            entry.event,
            entry.end_event,
            entry.pool.raw(),
            entry.query,
            entry.depth,
            decimal(entry.nanoseconds, 3),
            quote(&entry.label)
        );
    }
    out
}

pub(crate) fn timing_text(timing: Option<&TimingInfo>) -> String {
    let Some(timing) = timing else {
        return "timing 0\n".to_owned();
    };
    let mut out = format!("timestamp-frequency {}\n", timing.timestamp_frequency);
    if !timing.spans.is_empty() {
        let total = timing.total_nanoseconds();
        out.push_str("event pool begin..end start ns share label\n");
        for span in &timing.spans {
            let share = if total > 0.0 {
                span.nanoseconds / total * 100.0
            } else {
                0.0
            };
            let _ = writeln!(
                out,
                "{} {} {}..{} {} {} {}% {}",
                span.event,
                span.pool.raw(),
                span.begin,
                span.end,
                decimal(span.start_nanoseconds, 3),
                decimal(span.nanoseconds, 3),
                decimal(share, 1),
                quote(&span.label)
            );
        }
        let _ = writeln!(out, "total {}ns", decimal(total, 3));
    }
    out.push_str(&elapsed_text(timing));
    if !timing.samples.is_empty() {
        out.push_str("event heap query ticks ns\n");
        for sample in &timing.samples {
            let _ = writeln!(
                out,
                "{} {} {} {} {}",
                sample.event,
                sample.heap.raw(),
                sample.query,
                sample.ticks,
                decimal(sample.nanoseconds, 3)
            );
        }
    }
    let _ = writeln!(out, "timestamps {}", timing.samples.len());
    let _ = writeln!(out, "queries {}", timing.queries.len());
    for query in &timing.queries {
        let _ = writeln!(
            out,
            "query {} type {} counters {} values {}",
            query.heap.raw(),
            query.query_type,
            query.counters,
            query
                .values
                .iter()
                .map(u64::to_string)
                .collect::<Vec<_>>()
                .join(",")
        );
    }
    if !timing.counters.is_empty() {
        out.push_str("event pool query depth label statistics\n");
        for counter in &timing.counters {
            let statistics = counter
                .statistics
                .iter()
                .map(|(name, value)| format!("{name}={value}"))
                .collect::<Vec<_>>()
                .join(",");
            let _ = writeln!(
                out,
                "{} {} {} {} {} {}",
                counter.event,
                counter.pool.raw(),
                counter.query,
                counter.depth,
                quote(&counter.label),
                statistics
            );
        }
    }
    out
}

pub(crate) fn geometry_stages_text(stages: &[crate::view::GeometryStageView]) -> String {
    let mut out = String::new();
    for stage in stages {
        let _ = write!(
            out,
            "stage {} inputs={} outputs={}",
            stage.stage,
            stage.inputs.len(),
            stage.outputs.len()
        );
        if let Some(entry) = &stage.entry {
            let _ = write!(out, " entry={}", quote(entry));
        }
        out.push('\n');
        for (direction, columns) in [("input", &stage.inputs), ("output", &stage.outputs)] {
            for column in columns {
                let _ = write!(
                    out,
                    "stageColumn {} {direction} name={}",
                    stage.stage,
                    quote(&column.name)
                );
                if let Some(semantic) = &column.semantic {
                    let _ = write!(out, " semantic={}", quote(semantic));
                }
                if let Some(location) = column.location {
                    let _ = write!(out, " location={location}");
                }
                if let Some(component) = column.component {
                    let _ = write!(out, " component={component}");
                }
                if let Some(format) = &column.format {
                    let _ = write!(out, " format={format}");
                }
                if let Some(builtin) = &column.builtin {
                    let _ = write!(out, " builtin={builtin}");
                }
                let _ = write!(out, " components={}", column.components);
                if let Some(array) = column.array {
                    let _ = write!(out, " array={array}");
                }
                if column.patch {
                    out.push_str(" patch");
                }
                if column.per_primitive {
                    out.push_str(" perPrimitive");
                }
                if column.flat {
                    out.push_str(" flat");
                }
                out.push('\n');
            }
        }
    }
    out
}

pub(crate) fn geometry_analysis_text(analysis: &geometry::GeometryAnalysis) -> String {
    use std::fmt::Write as _;

    let range = |value: Option<[u32; 2]>| {
        value.map_or_else(
            || "-".to_owned(),
            |[minimum, maximum]| format!("{minimum}..{maximum}"),
        )
    };
    let primitives = analysis
        .primitives
        .map_or_else(|| "-".to_owned(), |value| value.to_string());
    let mut out = format!(
        "mesh topology={} vertices={} restarts={} primitives={primitives} degenerate={} leftover={} nonFinite={} index={} vertex={}\n",
        analysis.topology.unwrap_or("-"),
        analysis.vertices,
        analysis.restarts,
        analysis.degenerate,
        analysis.leftover,
        analysis.non_finite_rows,
        range(analysis.index_range),
        range(analysis.vertex_range)
    );
    let component_list = |values: &[Option<f64>; 4], components: u8| {
        values[..usize::from(components).min(4)]
            .iter()
            .map(|value| statistics_optional(*value))
            .collect::<Vec<_>>()
            .join(",")
    };
    for attribute in &analysis.attributes {
        let _ = writeln!(
            out,
            "attribute location={} binding={} components={} finite={} nonFinite={} min={} max={} mean={}",
            attribute.location,
            attribute.binding,
            attribute.components,
            attribute.finite,
            attribute.non_finite,
            component_list(&attribute.min, attribute.components),
            component_list(&attribute.max, attribute.components),
            component_list(&attribute.mean, attribute.components)
        );
    }
    out
}

pub(crate) fn mesh_analysis_text(
    analysis: &godray_vulkan::frame::meshgeom::MeshAnalysis,
) -> String {
    let component_list = |values: &[Option<f64>; 4], components: u8| {
        values[..usize::from(components).min(4)]
            .iter()
            .map(|value| statistics_optional(*value))
            .collect::<Vec<_>>()
            .join(",")
    };
    let mut out = format!(
        "mesh topology={} meshlets={} vertices={} primitives={} degenerate={} culled={} nonFinite={}\n",
        analysis.topology.unwrap_or("-"),
        analysis.meshlets,
        analysis.vertices,
        analysis.primitives,
        analysis.degenerate,
        analysis.culled,
        analysis.non_finite_vertices
    );
    for column in &analysis.columns {
        let _ = writeln!(
            out,
            "meshColumn name={} builtin={} components={} finite={} nonFinite={} min={} max={} mean={}",
            quote(&column.name),
            column.built_in.as_deref().unwrap_or("-"),
            column.components,
            column.finite,
            column.non_finite,
            component_list(&column.min, column.components),
            component_list(&column.max, column.components),
            component_list(&column.mean, column.components)
        );
    }
    out
}

pub(crate) fn mesh_geometry_text(
    geometry: &godray_vulkan::frame::meshgeom::MeshGeometry,
) -> String {
    let mut out = format!(
        "event {} meshlets={}\n",
        geometry.event,
        geometry.meshlets.len()
    );
    out.push_str(&mesh_analysis_text(&geometry.analysis()));
    for column in &geometry.vertex_columns {
        let _ = writeln!(
            out,
            "vertexColumn name={} location={} builtin={} components={}",
            quote(&column.name),
            column
                .location
                .map_or_else(|| "-".to_owned(), |location| location.to_string()),
            column.built_in.as_deref().unwrap_or("-"),
            column.components
        );
    }
    for column in &geometry.primitive_columns {
        let _ = writeln!(
            out,
            "primitiveColumn name={} location={} builtin={} components={}",
            quote(&column.name),
            column
                .location
                .map_or_else(|| "-".to_owned(), |location| location.to_string()),
            column.built_in.as_deref().unwrap_or("-"),
            column.components
        );
    }
    for meshlet in &geometry.meshlets {
        let _ = writeln!(
            out,
            "meshlet {} vertices={} primitives={}",
            meshlet.meshlet, meshlet.vertex_count, meshlet.primitive_count
        );
        out.push_str("vertex");
        for column in &geometry.vertex_columns {
            let _ = write!(out, " {}", column.name);
        }
        out.push('\n');
        for vertex in &meshlet.vertices {
            let _ = write!(out, "{}", vertex.vertex);
            for (column, values) in geometry.vertex_columns.iter().zip(vertex.values.iter()) {
                out.push(' ');
                let shown = usize::from(column.components).max(1);
                let parts: Vec<String> = values[..shown.min(values.len())]
                    .iter()
                    .map(|value| short(*value))
                    .collect();
                out.push_str(&parts.join(","));
            }
            out.push('\n');
        }
        out.push_str("primitive indices");
        for column in &geometry.primitive_columns {
            let _ = write!(out, " {}", column.name);
        }
        out.push('\n');
        for primitive in &meshlet.primitives {
            let _ = write!(out, "{} ", primitive.primitive);
            out.push_str(
                &primitive
                    .indices
                    .iter()
                    .map(u32::to_string)
                    .collect::<Vec<_>>()
                    .join(","),
            );
            for (column, values) in geometry
                .primitive_columns
                .iter()
                .zip(primitive.values.iter())
            {
                out.push(' ');
                let shown = usize::from(column.components).max(1);
                let parts: Vec<String> = values[..shown.min(values.len())]
                    .iter()
                    .map(|value| short(*value))
                    .collect();
                out.push_str(&parts.join(","));
            }
            if primitive.culled {
                out.push_str(" culled");
            }
            out.push('\n');
        }
    }
    out
}

pub(crate) fn geometry_text(geometry: &geometry::Geometry) -> String {
    let draw = geometry.draw;
    let mut out = format!(
        "event {} draw {}\nsub={} of {} {} elements={} instances={} firstInstance={} firstElement={} vertexOffset={} instance={} shown={} skipped={}\n",
        geometry.event,
        quote(&geometry.label),
        draw.sub,
        geometry.draws,
        match geometry.indexed {
            true => "indices",
            false => "vertices",
        },
        draw.elements(),
        draw.instance_count,
        draw.first_instance,
        match geometry.indexed {
            true => draw.first_index,
            false => draw.first_vertex,
        },
        draw.vertex_offset,
        geometry.instance,
        geometry.rows.len(),
        geometry.skipped
    );
    for column in &geometry.columns {
        out.push_str(&format!(
            "column location={} binding={} format={} components={}\n",
            column.location, column.binding, column.format, column.components
        ));
    }
    out.push_str(&geometry_analysis_text(&geometry.analysis));
    out.push_str("index vertex");
    for column in &geometry.columns {
        out.push_str(&format!(" a{}", column.location));
    }
    out.push('\n');
    for row in &geometry.rows {
        out.push_str(&match row.index {
            Some(index) => index.to_string(),
            None => "-".to_owned(),
        });
        out.push(' ');
        if row.restart {
            out.push_str("restart");
        } else {
            out.push_str(
                &row.vertex
                    .map(|vertex| vertex.to_string())
                    .unwrap_or_else(|| "-".to_owned()),
            );
        }
        for (column, values) in geometry.columns.iter().zip(row.values.iter()) {
            out.push(' ');
            let shown = usize::from(column.components).max(1);
            let parts: Vec<String> = values[..shown.min(values.len())]
                .iter()
                .map(|value| short(*value))
                .collect();
            out.push_str(&parts.join(","));
        }
        out.push('\n');
    }
    out
}

pub(crate) fn geometry_draws_text(list: &geometry::DrawList) -> String {
    let mut out = format!(
        "event {} draw {} ({})\n",
        list.event,
        quote(&list.label),
        match list.indirect {
            true => "indirect",
            false => "direct",
        }
    );
    let _ = writeln!(
        out,
        "draws={} indexed={} columns: sub vertexCount indexCount instanceCount firstVertex firstIndex vertexOffset firstInstance instances",
        list.draws.len(),
        list.indexed
    );
    for draw in &list.draws {
        let _ = writeln!(
            out,
            "{} {} {} {} {} {} {} {} {}",
            draw.sub,
            draw.vertex_count,
            draw.index_count,
            draw.instance_count,
            draw.first_vertex,
            draw.first_index,
            draw.vertex_offset,
            draw.first_instance,
            match draw.instance_count {
                0 => "none".to_owned(),
                count => format!(
                    "{}..{}",
                    draw.first_instance,
                    draw.first_instance.saturating_add(count)
                ),
            }
        );
    }
    out
}
