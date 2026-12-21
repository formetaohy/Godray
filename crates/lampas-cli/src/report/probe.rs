use super::*;

pub fn profile(profile: &lampas_replay::Profile) -> String {
    lampas_query::adapter::query_report::gpu_profile_text(profile)
}

pub fn messages(messages: &lampas_replay::message::Messages) -> String {
    messages_text_kind(
        messages.event,
        messages.pipeline,
        messages.shader_object,
        messages.group,
        &messages.sites,
        &messages.records,
        messages.capacity,
        messages.truncated,
    )
}

pub fn messages_text(
    event: u32,
    pipeline: lampas_core::ObjectId,
    sites: &[lampas_shader::message::MessageSite],
    records: &[lampas_shader::message::Message],
    capacity: u32,
    truncated: bool,
) -> String {
    messages_text_kind(
        event, pipeline, false, None, sites, records, capacity, truncated,
    )
}

fn messages_text_kind(
    event: u32,
    pipeline: lampas_core::ObjectId,
    shader_object: bool,
    group: Option<u32>,
    sites: &[lampas_shader::message::MessageSite],
    records: &[lampas_shader::message::Message],
    capacity: u32,
    truncated: bool,
) -> String {
    let group = group
        .map(|index| format!(" group={index}"))
        .unwrap_or_default();
    let mut out = if shader_object {
        format!(
            "messages event={} shaderObject={}{group} sites={} count={} capacity={} truncated {}\n",
            event,
            pipeline,
            sites.len(),
            records.len(),
            capacity,
            flag(truncated),
        )
    } else {
        format!(
            "messages event={} pipeline={}{group} sites={} count={} capacity={} truncated {}\n",
            event,
            pipeline,
            sites.len(),
            records.len(),
            capacity,
            flag(truncated),
        )
    };
    for (index, message) in records.iter().enumerate() {
        let source = sites
            .get(message.site as usize)
            .and_then(|site| site.source.as_ref())
            .map(|location| format!(" source={}", location.text()))
            .unwrap_or_default();
        out.push_str(&format!(
            "message {} site={} stage={} {}{source} text={}\n",
            index + 1,
            message.site,
            message.stage.name(),
            message.invocation.describe(),
            quote(&message.text),
        ));
    }
    out
}

pub fn shader_trace(trace: &lampas_replay::trace::Trace) -> String {
    shader_trace_filtered(trace, &[])
}

pub fn shader_trace_filtered(
    trace: &lampas_replay::trace::Trace,
    filters: &[lampas_shader::debug::SourceFilter],
) -> String {
    use lampas_shader::trace::TraceEvent;
    let group = trace
        .group
        .map(|index| format!(" group {index}"))
        .unwrap_or_default();
    let records: Vec<&lampas_shader::trace::TraceRecord> = trace
        .records
        .iter()
        .filter(|record| {
            if filters.is_empty() {
                return true;
            }
            match &record.event {
                TraceEvent::Point { point, .. } => trace
                    .points
                    .get(*point as usize)
                    .and_then(|point| point.source.as_ref())
                    .is_some_and(|source| filters.iter().any(|filter| filter.matches(source))),
                TraceEvent::Barrier { .. } => true,
            }
        })
        .collect();
    let workgroup = trace.scope.workgroup();
    let simulation = trace.simulate();
    let mut out = if let Some(workgroup) = workgroup {
        let phases = simulation
            .as_ref()
            .map_or(0, |simulation| simulation.phases.len());
        let consistent = simulation
            .as_ref()
            .is_some_and(|simulation| simulation.consistent);
        let invocations = simulation
            .as_ref()
            .map_or(0, |simulation| simulation.invocations.len());
        let header = format!(
            "stage {}{group} scope workgroup={},{},{} invocations {invocations} phases {phases} consistent {} records {} capacity {} truncated {}",
            trace.stage.name(),
            workgroup[0],
            workgroup[1],
            workgroup[2],
            flag(consistent),
            records.len(),
            trace.capacity,
            flag(trace.truncated),
        );
        if trace.shader_object {
            format!("trace shaderObject {} {header}\n", trace.pipeline)
        } else {
            format!(
                "trace pipeline {} shader {} {header}\n",
                trace.pipeline, trace.shader
            )
        }
    } else if trace.shader_object {
        format!(
            "trace shaderObject {} stage {}{group} invocation {} records {} capacity {} truncated {}\n",
            trace.pipeline,
            trace.stage.name(),
            trace
                .scope
                .invocation()
                .map(|invocation| invocation.describe())
                .unwrap_or_default(),
            records.len(),
            trace.capacity,
            flag(trace.truncated),
        )
    } else {
        format!(
            "trace pipeline {} shader {} stage {}{group} invocation {} records {} capacity {} truncated {}\n",
            trace.pipeline,
            trace.shader,
            trace.stage.name(),
            trace
                .scope
                .invocation()
                .map(|invocation| invocation.describe())
                .unwrap_or_default(),
            records.len(),
            trace.capacity,
            flag(trace.truncated),
        )
    };
    if let Some(simulation) = &simulation {
        for subgroup in &simulation.subgroups {
            let lanes = subgroup
                .lanes
                .iter()
                .map(|(invocation, lane)| format!("{invocation}:{lane}"))
                .collect::<Vec<_>>()
                .join(",");
            out.push_str(&format!(
                "simulation subgroup {} lanes {} operations {} verified {} consistent {}\n",
                subgroup.id,
                lanes,
                subgroup.operations,
                subgroup.verified,
                flag(subgroup.consistent)
            ));
        }
        for diagnostic in &simulation.diagnostics {
            out.push_str(&format!("simulation diagnostic {diagnostic}\n"));
        }
    }
    let multi = workgroup.is_some();
    for (ordinal, record) in records.iter().enumerate() {
        let prefix = if multi {
            format!("{} inv{}", ordinal + 1, record.invocation.unwrap_or(0))
        } else {
            (ordinal + 1).to_string()
        };
        match &record.event {
            TraceEvent::Point { point, values } => {
                let point = &trace.points[*point as usize];
                let values = values.iter().map(trace_value).collect::<Vec<_>>().join(",");
                let location = point
                    .source
                    .as_ref()
                    .map(|location| format!("{} ", location.text()))
                    .unwrap_or_default();
                let mut attributes = String::new();
                if point.memory != lampas_shader::trace::TraceMemory::Register {
                    attributes.push_str(&format!(" memory={}", point.memory.name()));
                }
                if point.access != lampas_shader::trace::TraceAccess::Value {
                    attributes.push_str(&format!(" access={}", point.access.name()));
                }
                out.push_str(&format!(
                    "{prefix} {location}{} => {values}{attributes}\n",
                    point.instruction
                ));
            }
            TraceEvent::Barrier { kind, signature } => {
                let details = if *signature == lampas_shader::trace::BarrierSignature::default() {
                    String::new()
                } else {
                    format!(
                        " execution={:?} memory={:?} semantics={:#x}",
                        signature.execution_scope, signature.memory_scope, signature.semantics
                    )
                };
                out.push_str(&format!("{prefix} barrier {}{details}\n", kind.name()));
            }
        }
    }
    out
}

fn trace_value(value: &lampas_shader::trace::ScalarValue) -> String {
    use lampas_shader::trace::ScalarValue;
    match value {
        ScalarValue::Bool(value) => value.to_string(),
        ScalarValue::Int16(value) => value.to_string(),
        ScalarValue::Uint16(value) => value.to_string(),
        ScalarValue::Int32(value) => value.to_string(),
        ScalarValue::Uint32(value) => value.to_string(),
        ScalarValue::Float16(value) => value.to_string(),
        ScalarValue::Float32(value) => value.to_string(),
        ScalarValue::Int64(value) => value.to_string(),
        ScalarValue::Uint64(value) => value.to_string(),
        ScalarValue::Float64(value) => value.to_string(),
    }
}
