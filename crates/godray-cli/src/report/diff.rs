use super::*;

fn metric(value: f64) -> String {
    crate::format::decimal(value, 4)
}

pub(crate) fn image_lines(out: &mut String, prefix: &str, image: &godray_image::ImageDifference) {
    out.push_str(&format!(
        "image {prefix} leftFormat={} rightFormat={} aspect={} extent={}x{}x{} pixels={} differingPixels={} differingRatio={} maxAbs={} maxRel={} meanAbs={} rmse={} psnr={} withinTolerance={}",
        image.left_format.bare_name(),
        image.right_format.bare_name(),
        image.aspect.name(),
        image.extent[0],
        image.extent[1],
        image.extent[2],
        image.pixels,
        image.differing_pixels,
        metric(image.differing_ratio),
        metric(image.max_absolute_error),
        image
            .max_relative_error
            .map_or_else(|| "-".to_owned(), metric),
        metric(image.mean_absolute_error),
        metric(image.rmse),
        image.psnr.map_or_else(|| "-".to_owned(), metric),
        crate::format::flag(image.within_tolerance)
    ));
    if let Some(first) = image.first_mismatch {
        out.push_str(&format!(
            " firstMismatch={},{},{}",
            first[0], first[1], first[2]
        ));
    }
    if let Some((minimum, maximum)) = image.bounds {
        out.push_str(&format!(
            " bounds={},{},{}..{},{},{}",
            minimum[0], minimum[1], minimum[2], maximum[0], maximum[1], maximum[2]
        ));
    }
    out.push('\n');
    for channel in &image.channel_differences {
        out.push_str(&format!(
            "imageChannel {prefix} name={} differing={} nonfinite={} maxAbs={} maxRel={} meanAbs={} rmse={} psnr={}\n",
            channel.name,
            channel.differing,
            channel.nonfinite_mismatches,
            metric(channel.max_absolute_error),
            channel
                .max_relative_error
                .map_or_else(|| "-".to_owned(), metric),
            metric(channel.mean_absolute_error),
            metric(channel.rmse),
            channel.psnr.map_or_else(|| "-".to_owned(), metric)
        ));
    }
}

pub fn diff(
    left_path: &Path,
    right_path: &Path,
    left_frame: u32,
    right_frame: u32,
    difference: &godray_vulkan::frame::diff::Difference,
) -> String {
    let mut out = format!(
        "left {}\nleftFrame {left_frame}\nright {}\nrightFrame {right_frame}\n",
        left_path.display(),
        right_path.display()
    );
    out.push_str(&format!("identical {}\n", flag(difference.identical)));
    let pair = |values: (usize, usize)| {
        (
            values.0.to_string(),
            values.1.to_string(),
            flag(values.0 == values.1),
        )
    };
    let mut row = |field: &str, values: (usize, usize)| {
        let (left, right, same) = pair(values);
        out.push_str(&format!("{field} {left} {right} {same}\n"));
    };
    row("events", difference.events);
    row("resources", difference.resources);
    row("operations", difference.operations);
    out.push_str(&format!(
        "eventDivergences {}\nmovedEvents {}\nonlyLeftEvents {}\nonlyRightEvents {}\nresourceDivergences {}\ncontentDivergences {}\nonlyLeftResources {}\nonlyRightResources {}\n",
        difference.event_count,
        difference.moved_count,
        difference.only_left_event_count,
        difference.only_right_event_count,
        difference.resource_count,
        difference.content_count,
        difference.only_left_count,
        difference.only_right_count
    ));
    for message in &difference.structure {
        out.push_str(&format!("structure {}\n", quote(message)));
    }
    if let Some(event) = &difference.first_event {
        out.push_str(&format!(
            "firstEvent {} {}\n",
            event.index,
            quote(&event.left)
        ));
        if event.right_index != event.index {
            out.push_str(&format!("rightEvent {}\n", event.right_index));
        }
        if event.left != event.right {
            out.push_str(&format!("rightLabel {}\n", quote(&event.right)));
        }
        for field in &event.fields {
            out.push_str(&format!(
                "field {} left={} right={}\n",
                field.field,
                quote(&field.left),
                quote(&field.right)
            ));
        }
    }
    for event in &difference.moved_events {
        out.push_str(&format!(
            "movedEvent {} {} left={} right={}\n",
            event.left_index,
            event.right_index,
            quote(&event.left),
            quote(&event.right)
        ));
        for field in &event.fields {
            out.push_str(&format!(
                "movedField {} left={} right={}\n",
                field.field,
                quote(&field.left),
                quote(&field.right)
            ));
        }
    }
    for event in &difference.only_left_events {
        out.push_str(&format!(
            "onlyLeftEvent {} {}\n",
            event.index,
            quote(&event.label)
        ));
    }
    for event in &difference.only_right_events {
        out.push_str(&format!(
            "onlyRightEvent {} {}\n",
            event.index,
            quote(&event.label)
        ));
    }
    for key in &difference.only_left {
        out.push_str(&format!("onlyLeft {}\n", quote(key)));
    }
    for key in &difference.only_right {
        out.push_str(&format!("onlyRight {}\n", quote(key)));
    }
    for resource in &difference.resource_divergences {
        out.push_str(&format!("resource {}\n", quote(&resource.key)));
        for field in &resource.fields {
            out.push_str(&format!(
                "field {} left={} right={}\n",
                field.field,
                quote(&field.left),
                quote(&field.right)
            ));
        }
    }
    for content in &difference.content_divergences {
        let Some(slot) = &content.slot else {
            out.push_str(&format!(
                "content {} {} absent left={} right={}\n",
                quote(&content.key),
                content.stage,
                content.left,
                content.right
            ));
            continue;
        };
        let (first, left, right) = match content.first_difference {
            Some((offset, left, right)) => (
                offset.to_string(),
                format!("0x{left:02x}"),
                format!("0x{right:02x}"),
            ),
            None => ("-".to_owned(), content.left.clone(), content.right.clone()),
        };
        out.push_str(&format!(
            "content {} {} {} firstByte={first} left={left} right={right}",
            quote(&content.key),
            content.stage,
            quote(slot),
        ));
        if let Some(differing) = content.differing_bytes {
            out.push_str(&format!(" diffBytes={differing}"));
        }
        out.push('\n');
        if let Some(image) = &content.image {
            image_lines(
                &mut out,
                &format!("{} {} {}", quote(&content.key), content.stage, quote(slot)),
                image,
            );
        }
        if let Some(error) = &content.image_error {
            out.push_str(&format!(
                "imageError {} {} {} {}\n",
                quote(&content.key),
                content.stage,
                quote(slot),
                quote(error)
            ));
        }
    }
    out
}
