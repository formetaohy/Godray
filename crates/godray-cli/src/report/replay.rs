use super::*;

pub fn replay(report: &godray_vulkan::Report, capture: &Capture, output: Option<&Path>) -> String {
    let mut out = String::new();
    out.push_str(&format!("device {}\n", quote(&report.device)));
    if let Some(image) = &report.image {
        out.push_str(&crate::content::image_line(
            image.image,
            image.width,
            image.height,
            image.format,
            image.aspect,
        ));
    }
    out.push_str(&format!(
        "replayed submits={} cbs={}\n",
        report.submissions, report.command_buffers
    ));
    if report.secondary.total() > 0 {
        out.push_str(&format!(
            "secondary executions={} recordings={} repeated={} reused={}\n",
            report.secondary.total(),
            report.secondary.recordings(),
            report.secondary.repeated(),
            report.secondary.reused()
        ));
    }
    if report.multisample.images > 0 {
        out.push_str(&format!(
            "multisample images={} sampleLayers={}\n",
            report.multisample.images, report.multisample.sample_layers
        ));
    }
    if report.content.realms() > 0 {
        let per_realm = report
            .content
            .bytes
            .iter()
            .map(|(realm, bytes)| format!("realm{realm}={bytes}"))
            .collect::<Vec<_>>()
            .join(" ");
        out.push_str(&format!(
            "transfers realms={} bytes={} {per_realm}\n",
            report.content.realms(),
            report.content.total()
        ));
    }
    for line in &report.overrides {
        out.push_str(&format!("override {line}\n"));
    }
    match &report.comparison {
        Some(comparison) => {
            let unresolved = comparison.unresolved_differing();
            if unresolved > 0 {
                let max_difference = comparison
                    .differences
                    .iter()
                    .map(|difference| difference.max_difference)
                    .max()
                    .unwrap_or(comparison.max_difference);
                out.push_str(&format!(
                    "compare differ={}/{} max={}\n",
                    unresolved, comparison.total_bytes, max_difference
                ));
                if comparison.tolerated_bytes > 0 {
                    out.push_str(&format!(
                        "compare tolerated={}/{}\n",
                        comparison.tolerated_bytes, comparison.total_bytes
                    ));
                }
            } else if comparison.proven {
                if comparison.differing_bytes == 0 {
                    out.push_str("compare identical\n");
                } else {
                    out.push_str(&format!(
                        "compare equivalent tolerated={}/{} max={}\n",
                        comparison.tolerated_bytes,
                        comparison.total_bytes,
                        comparison.max_difference
                    ));
                }
            } else {
                out.push_str("compare unproven\n");
            }
            out.push_str(&format!(
                "compare resources={} uncovered={}\n",
                comparison.compared_resources, comparison.uncovered_resources
            ));
            if comparison.total_bytes == 0 {
                out.push_str("compare comparedBytes=0\n");
                out.push_str(
                    "w replay compared zero bytes, so nothing is proven; the warnings below name the reason\n",
                );
            }
            if comparison.end_only_resources > 0 {
                out.push_str(&format!(
                    "compare endOnly={} endOnlyBytes={}\n",
                    comparison.end_only_resources, comparison.end_only_bytes
                ));
                out.push_str(&format!(
                    "w {} resource(s) hold the frame end content only, because the capture recorded them without frame start content and the frame never uses them, so replay left them out of the comparison\n",
                    comparison.end_only_resources
                ));
            }
            if comparison.unreadable_bytes > 0 {
                out.push_str(&format!(
                    "compare unreadable={}\n",
                    comparison.unreadable_bytes
                ));
            }
            if comparison.uncovered_resources > 0 {
                out.push_str(&format!(
                    "compare uncoveredBytes={}\n",
                    comparison.uncovered_bytes
                ));
                out.push_str(&format!(
                    "w {} resource(s) hold no complete frame end content, so replay could not compare them\n",
                    comparison.uncovered_resources
                ));
            }
            if comparison.uncaptured_resources > 0 {
                out.push_str(&format!(
                    "compare uncaptured={} uncapturedBytes={}\n",
                    comparison.uncaptured_resources, comparison.uncaptured_bytes
                ));
                out.push_str(&format!(
                    "w {} resource(s) are used by the frame but the capture holds no content for them, so replay could not compare them\n",
                    comparison.uncaptured_resources
                ));
            }
            if comparison.unverified_bytes > 0 {
                out.push_str(&format!(
                    "compare unverified={}\n",
                    comparison.unverified_bytes
                ));
                out.push_str(&format!(
                    "w {} byte(s) belong to multisampled content whose capture stored fewer samples than the image holds, so those samples were not compared\n",
                    comparison.unverified_bytes
                ));
            }
            if comparison.unproven_bytes > 0 {
                out.push_str(&format!("compare unproven={}\n", comparison.unproven_bytes));
                out.push_str(&format!(
                    "w {} byte(s) have no frame start content and no write the frame replays proves their value, so they were not compared\n",
                    comparison.unproven_bytes
                ));
            }
            if comparison.discarded_bytes > 0 {
                out.push_str(&format!(
                    "compare discarded={}\n",
                    comparison.discarded_bytes
                ));
                out.push_str(&format!(
                    "w {} byte(s) belong to attachments stored with VK_ATTACHMENT_STORE_OP_DONT_CARE or transient attachment images, whose content Vulkan leaves undefined, so replay reported them without comparing them\n",
                    comparison.discarded_bytes
                ));
            }
            if comparison.nondeterministic_bytes > 0 {
                out.push_str(&format!(
                    "compare nondeterministic={}\n",
                    comparison.nondeterministic_bytes
                ));
                out.push_str(&format!(
                    "w {} byte(s) hold query results, descriptor heap descriptors or implementation-defined acceleration structure serialization data, which are device specific or differ by construction between the captured run and replay, so those bytes were excluded from the comparison\n",
                    comparison.nondeterministic_bytes
                ));
            }
            if comparison.relocated_bytes > 0 {
                out.push_str(&format!(
                    "compare relocated={}\n",
                    comparison.relocated_bytes
                ));
                out.push_str(&format!(
                    "w {} byte(s) hold device addresses, acceleration structure addresses or shader group handles, which replay relocates to its own objects, so those bytes are device specific and were not compared\n",
                    comparison.relocated_bytes
                ));
            }
            if comparison.unordered_bytes > 0 {
                out.push_str(&format!(
                    "compare unorderedBytes={}\n",
                    comparison.unordered_bytes
                ));
                out.push_str(&format!(
                    "w {} byte(s) belong to spans the frame accesses without any ordering that the capture proves, so replay reported them without comparing them\n",
                    comparison.unordered_bytes
                ));
            }
            for difference in &comparison.differences {
                let id = difference.resource.raw();
                let resource = match capture.objects.name_of(difference.resource) {
                    Some(name) => format!("#{id}({})", quote(name)),
                    None => format!("#{id}"),
                };
                out.push_str(&format!(
                    "compare resource {resource} differing={} compared={} max={} firstDifference={}\n",
                    difference.differing,
                    difference.compared,
                    difference.max_difference,
                    difference.first_difference
                ));
            }
            if let Some((resource, offset)) = comparison.first_difference {
                out.push_str(&format!(
                    "compare firstDifference=#{}@{offset}\n",
                    resource.raw()
                ));
            }
            for record in &comparison.images {
                image_lines(
                    &mut out,
                    &format!(
                        "#{} {}",
                        record.resource,
                        quote(&crate::replay_image::slot(record))
                    ),
                    &record.difference,
                );
            }
            if !comparison.unordered.is_empty() {
                out.push_str(&format!(
                    "compare unordered={}\n",
                    comparison
                        .unordered
                        .iter()
                        .map(|span| span.describe())
                        .collect::<Vec<_>>()
                        .join(",")
                ));
            }
        }
        None => match report.boundary {
            Some(_) => out.push_str("compare notApplicable boundary\n"),
            None => out.push_str("compare unavailable\n"),
        },
    }
    match &report.validation {
        Some(validation) => {
            out.push_str(&format!(
                "validate active messages={}\n",
                validation.messages.len()
            ));
            for message in &validation.messages {
                out.push_str(&format!("v {}\n", quote(message)));
            }
        }
        None => out.push_str("validate inactive\n"),
    }
    if let Some(boundary) = report.boundary {
        out.push_str(&format!("boundary {boundary}\n"));
    }
    let queries = report.queries;
    if queries.verified + queries.mismatched + queries.unavailable + queries.skipped_commands > 0 {
        out.push_str(&format!(
            "queries verified={} unavailable={} mismatched={} superseded={} notReproducible={} skippedCommands={}\n",
            queries.verified,
            queries.unavailable,
            queries.mismatched,
            queries.superseded,
            queries.not_reproducible,
            queries.skipped_commands
        ));
    }
    if let Some(path) = output {
        out.push_str(&format!("output {}\n", path.display()));
    }
    if !report.capabilities.is_empty() {
        out.push_str(&format!("capabilities {}\n", report.capabilities.len()));
        for capability in &report.capabilities {
            out.push_str(&format!(
                "capability api={} severity={} code={} capability={} subject={} requirement={} action={} message={}\n",
                capability.api.name(),
                capability.severity.name(),
                quote(capability.code),
                quote(capability.capability),
                quote(&capability.subject),
                capability.requirement.name(),
                capability.action.name(),
                quote(&capability.message)
            ));
        }
    }
    out.push_str(&format!("warnings {}\n", report.warnings.len()));
    for warning in &report.warnings {
        out.push_str(&format!("w {}\n", quote(warning)));
    }
    out
}

pub fn validation(out: &mut String, validation: Option<&godray_vulkan::ValidationReport>) -> usize {
    let Some(validation) = validation else {
        return 0;
    };
    out.push_str(&format!(
        "validate active messages={}\n",
        validation.messages.len()
    ));
    for message in &validation.messages {
        out.push_str(&format!("v {}\n", quote(message)));
    }
    validation.errors()
}
