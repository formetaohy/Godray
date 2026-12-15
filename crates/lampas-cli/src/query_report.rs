use std::fmt::Write as _;

use lampas_image::ImageAspect;
use lampas_query::geometry;
use lampas_query::{DrawReport, History, PipelineInfo, SubmissionInfo, TimingInfo, Usage};

use crate::format::{decimal, quote, short};

pub(crate) fn usage_text(usage: &Usage) -> String {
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
        let _ = writeln!(out, "{} {} {}", row.event, row.access.name(), row.command);
    }
    if usage.rows.is_empty() {
        out.push_str("uses 0\n");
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

pub(crate) fn history_text(history: &History, events_limit: usize) -> String {
    let mut out = String::new();
    let _ = writeln!(
        out,
        "image {} {} {}x{} pixel {},{}\n",
        history.image.raw(),
        history.format,
        history.extent[0],
        history.extent[1],
        history.x,
        history.y
    );
    let _ = writeln!(
        out,
        "mip={} layer={} aspect={} samples={} writers={}",
        history.mip_level,
        history.array_layer,
        history.aspect.name(),
        history.samples,
        history.writers.len()
    );
    let _ = writeln!(
        out,
        "initial {}",
        pixel_text(history.initial, history.aspect)
    );
    let limit = events_limit.max(1);
    for writer in history.writers.iter().take(limit) {
        let _ = writeln!(
            out,
            "event {} {} {} changed=- outcome=unprobed",
            writer.event,
            writer.kind,
            quote(&writer.command)
        );
    }
    let _ = writeln!(out, "end {}", pixel_text(history.end, history.aspect));
    out.push_str("firstChange -\n");
    if history.writers.len() > limit {
        out.push_str("truncated 1\n");
    }
    out
}

pub(crate) fn pipelines_text(pipelines: &[PipelineInfo]) -> String {
    let mut out = String::from("id kind stages detail\n");
    for pipeline in pipelines {
        out.push_str(&format!("{} {}", pipeline.id.raw(), pipeline.kind));
        for (key, value) in &pipeline.fields {
            out.push_str(&format!(" {key}={value}"));
        }
        out.push('\n');
    }
    if pipelines.is_empty() {
        out.push_str("pipelines 0\n");
    }
    out
}

pub(crate) fn submissions_text(submissions: &[SubmissionInfo]) -> String {
    let mut out = String::from("seq kind queue detail\n");
    for submission in submissions {
        let _ = writeln!(
            out,
            "{} {} {} {}",
            submission.sequence, submission.kind, submission.queue, submission.detail
        );
    }
    if submissions.is_empty() {
        out.push_str("submissions 0\n");
    }
    out
}

pub(crate) fn timing_text(timing: Option<&TimingInfo>) -> String {
    let Some(timing) = timing else {
        return "timing 0\n".to_owned();
    };
    let mut out = format!("timestamp-frequency {}\n", timing.timestamp_frequency);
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
