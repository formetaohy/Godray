use std::fmt::Write as _;

use godray_image::import::decode_png;
use godray_image::{RgbaImage, encode_png};
use godray_model::{OverdrawCoverage, OverdrawSamples};
use serde::Serialize;

use crate::adapter::format::quote;

#[derive(Clone, Debug, PartialEq)]
pub struct OverdrawEventReport {
    pub event: u32,
    pub label: String,
    pub pass: Option<usize>,
    pub pass_label: Option<String>,
    pub width: u32,
    pub height: u32,
    pub total_fragments: u64,
    pub covered_pixels: u32,
    pub max_overdraw: u32,
    pub average_overdraw: f64,
}

#[derive(Clone, Debug)]
pub struct OverdrawEventInput {
    pub event: u32,
    pub label: String,
    pub pass: Option<usize>,
    pub pass_label: Option<String>,
    pub coverage: OverdrawCoverage,
}

#[derive(Clone, Debug, PartialEq)]
pub struct OverdrawPassReport {
    pub pass: usize,
    pub label: String,
    pub events: Vec<u32>,
    pub total_fragments: u64,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub covered_pixels: Option<u32>,
    pub max_overdraw: Option<u32>,
    pub average_overdraw: Option<f64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct OverdrawDiagnostic {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub event: Option<u32>,
    pub code: String,
    pub message: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct OverdrawReport {
    pub frame: u32,
    pub events: Vec<OverdrawEventReport>,
    pub passes: Vec<OverdrawPassReport>,
    pub diagnostics: Vec<OverdrawDiagnostic>,
}

struct PassBuild {
    pass: usize,
    label: String,
    events: Vec<u32>,
    coverage: Option<OverdrawCoverage>,
    total_fragments: u64,
}

impl OverdrawReport {
    pub fn new(
        frame: u32,
        events: Vec<OverdrawEventInput>,
        diagnostics: Vec<OverdrawDiagnostic>,
    ) -> Self {
        let mut reports = Vec::with_capacity(events.len());
        let mut passes: Vec<PassBuild> = Vec::new();
        for event in events {
            let coverage = event.coverage;
            let width = coverage.width;
            let height = coverage.height;
            let total_fragments = coverage.total_fragments();
            let covered_pixels = coverage.covered_pixels();
            let max_overdraw = coverage.max_overdraw();
            let average_overdraw = coverage.average_overdraw();
            if let Some(pass) = event.pass {
                let label = event.pass_label.clone().unwrap_or_default();
                match passes.iter_mut().find(|entry| entry.pass == pass) {
                    Some(entry) => {
                        entry.events.push(event.event);
                        entry.total_fragments += total_fragments;
                        if let Some(merged) = entry.coverage.as_mut() {
                            if merged.width == width && merged.height == height {
                                for (total, count) in
                                    merged.counts.iter_mut().zip(coverage.counts.iter())
                                {
                                    *total = total.saturating_add(*count);
                                }
                            } else {
                                entry.coverage = None;
                            }
                        }
                    }
                    None => passes.push(PassBuild {
                        pass,
                        label,
                        events: vec![event.event],
                        coverage: Some(coverage),
                        total_fragments,
                    }),
                }
            }
            reports.push(OverdrawEventReport {
                event: event.event,
                label: event.label,
                pass: event.pass,
                pass_label: event.pass_label,
                width,
                height,
                total_fragments,
                covered_pixels,
                max_overdraw,
                average_overdraw,
            });
        }
        let passes: Vec<OverdrawPassReport> = passes
            .into_iter()
            .map(|entry| match entry.coverage {
                Some(coverage) => OverdrawPassReport {
                    pass: entry.pass,
                    label: entry.label,
                    events: entry.events,
                    total_fragments: entry.total_fragments,
                    width: Some(coverage.width),
                    height: Some(coverage.height),
                    covered_pixels: Some(coverage.covered_pixels()),
                    max_overdraw: Some(coverage.max_overdraw()),
                    average_overdraw: Some(coverage.average_overdraw()),
                },
                None => OverdrawPassReport {
                    pass: entry.pass,
                    label: entry.label,
                    events: entry.events,
                    total_fragments: entry.total_fragments,
                    width: None,
                    height: None,
                    covered_pixels: None,
                    max_overdraw: None,
                    average_overdraw: None,
                },
            })
            .collect();
        Self::from_reports(frame, reports, passes, diagnostics)
    }

    pub fn from_reports(
        frame: u32,
        events: Vec<OverdrawEventReport>,
        mut passes: Vec<OverdrawPassReport>,
        diagnostics: Vec<OverdrawDiagnostic>,
    ) -> Self {
        passes.sort_by_key(|entry| entry.pass);
        Self {
            frame,
            events,
            passes,
            diagnostics,
        }
    }

    pub fn view(&self) -> OverdrawView {
        OverdrawView {
            frame: self.frame,
            events: self.events.iter().map(OverdrawEventView::from).collect(),
            passes: self.passes.iter().map(OverdrawPassView::from).collect(),
            diagnostics: self.diagnostics.clone(),
        }
    }

    pub fn text(&self) -> String {
        let mut out = format!(
            "overdraw frame={} events={} passes={} diagnostics={}\n",
            self.frame,
            self.events.len(),
            self.passes.len(),
            self.diagnostics.len()
        );
        for pass in &self.passes {
            let _ = write!(
                out,
                "overdrawPass pass={} label={} events={}",
                pass.pass,
                quote(&pass.label),
                compress_events(&pass.events)
            );
            match (
                pass.width,
                pass.height,
                pass.covered_pixels,
                pass.max_overdraw,
                pass.average_overdraw,
            ) {
                (Some(width), Some(height), Some(covered), Some(max), Some(average)) => {
                    let _ = writeln!(
                        out,
                        " width={width} height={height} fragments={} covered={covered} max={max} average={}",
                        pass.total_fragments,
                        crate::adapter::format::decimal(average, 3)
                    );
                }
                _ => {
                    let _ = writeln!(
                        out,
                        " width=- height=- fragments={} covered=- max=- average=-",
                        pass.total_fragments
                    );
                }
            }
        }
        for event in &self.events {
            let pass = event
                .pass
                .map_or_else(|| "-".to_owned(), |pass| pass.to_string());
            let _ = writeln!(
                out,
                "overdrawEvent event={} pass={} label={} width={} height={} fragments={} covered={} max={} average={}",
                event.event,
                pass,
                quote(&event.label),
                event.width,
                event.height,
                event.total_fragments,
                event.covered_pixels,
                event.max_overdraw,
                crate::adapter::format::decimal(event.average_overdraw, 3)
            );
        }
        struct DiagnosticGroup<'a> {
            code: &'a str,
            message: &'a str,
            events: Vec<u32>,
            global: bool,
        }
        let mut groups: Vec<DiagnosticGroup> = Vec::new();
        for diagnostic in &self.diagnostics {
            let position = groups
                .iter()
                .position(|group| {
                    group.code == diagnostic.code && group.message == diagnostic.message
                })
                .unwrap_or_else(|| {
                    groups.push(DiagnosticGroup {
                        code: &diagnostic.code,
                        message: &diagnostic.message,
                        events: Vec::new(),
                        global: false,
                    });
                    groups.len() - 1
                });
            match diagnostic.event {
                Some(event) => groups[position].events.push(event),
                None => groups[position].global = true,
            }
        }
        for group in groups {
            let events = if group.events.is_empty() {
                "event=-".to_owned()
            } else if group.events.len() == 1 && !group.global {
                format!("event={}", group.events[0])
            } else {
                format!("events={}", compress_events(&group.events))
            };
            let _ = writeln!(
                out,
                "overdrawDiagnostic {} code={} message={}",
                events,
                quote(group.code),
                quote(group.message)
            );
        }
        out
    }
}

fn compress_events(events: &[u32]) -> String {
    let mut parts = Vec::new();
    let mut index = 0;
    while index < events.len() {
        let start = events[index];
        let mut end = start;
        let mut next = index + 1;
        while next < events.len() && events[next] == end.saturating_add(1) {
            end = events[next];
            next += 1;
        }
        if end == start {
            parts.push(start.to_string());
        } else if end == start + 1 {
            parts.push(format!("{start},{end}"));
        } else {
            parts.push(format!("{start}-{end}"));
        }
        index = next;
    }
    parts.join(",")
}

#[derive(Clone, Debug, Serialize)]
pub struct OverdrawEventView {
    pub event: u32,
    pub label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pass: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pass_label: Option<String>,
    pub width: u32,
    pub height: u32,
    pub fragments: u64,
    pub covered_pixels: u32,
    pub max_overdraw: u32,
    pub average_overdraw: f64,
}

impl From<&OverdrawEventReport> for OverdrawEventView {
    fn from(event: &OverdrawEventReport) -> Self {
        Self {
            event: event.event,
            label: event.label.clone(),
            pass: event.pass,
            pass_label: event.pass_label.clone(),
            width: event.width,
            height: event.height,
            fragments: event.total_fragments,
            covered_pixels: event.covered_pixels,
            max_overdraw: event.max_overdraw,
            average_overdraw: event.average_overdraw,
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct OverdrawPassView {
    pub pass: usize,
    pub label: String,
    pub events: Vec<u32>,
    pub fragments: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub covered_pixels: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_overdraw: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub average_overdraw: Option<f64>,
}

impl From<&OverdrawPassReport> for OverdrawPassView {
    fn from(pass: &OverdrawPassReport) -> Self {
        Self {
            pass: pass.pass,
            label: pass.label.clone(),
            events: pass.events.clone(),
            fragments: pass.total_fragments,
            width: pass.width,
            height: pass.height,
            covered_pixels: pass.covered_pixels,
            max_overdraw: pass.max_overdraw,
            average_overdraw: pass.average_overdraw,
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct OverdrawView {
    pub frame: u32,
    pub events: Vec<OverdrawEventView>,
    pub passes: Vec<OverdrawPassView>,
    pub diagnostics: Vec<OverdrawDiagnostic>,
}

pub fn heatmap_color(count: u32, max: u32) -> [u8; 4] {
    if count == 0 {
        return [0, 0, 0, 255];
    }
    let t = (f64::from(count) / f64::from(max.max(1))).clamp(0.0, 1.0);
    let hue = (1.0 - t) * 240.0;
    let position = hue / 60.0;
    let sector = position.floor() as u8;
    let fraction = position - f64::from(sector);
    let q = 1.0 - fraction;
    let shade = fraction;
    let (r, g, b) = match sector {
        0 => (1.0, shade, 0.0),
        1 => (q, 1.0, 0.0),
        2 => (0.0, 1.0, shade),
        3 => (0.0, q, 1.0),
        4 => (shade, 0.0, 1.0),
        _ => (1.0, 0.0, q),
    };
    [
        (r.clamp(0.0, 1.0) * 255.0).round() as u8,
        (g.clamp(0.0, 1.0) * 255.0).round() as u8,
        (b.clamp(0.0, 1.0) * 255.0).round() as u8,
        255,
    ]
}

fn heatmap_palette(max: u32) -> Vec<u8> {
    let mut palette = Vec::with_capacity((max as usize + 1) * 4);
    for count in 0..=max {
        palette.extend_from_slice(&heatmap_color(count, max));
    }
    palette
}

pub fn heatmap_rgba8(coverage: &OverdrawCoverage) -> Vec<u8> {
    let max = coverage.max_overdraw().max(1);
    let mut bytes = Vec::with_capacity(coverage.counts.len() * 4);
    if max <= 4096 {
        let palette = heatmap_palette(max);
        for count in &coverage.counts {
            let offset = (*count).min(max) as usize * 4;
            bytes.extend_from_slice(&palette[offset..offset + 4]);
        }
    } else {
        for count in &coverage.counts {
            bytes.extend_from_slice(&heatmap_color(*count, max));
        }
    }
    bytes
}

pub fn heatmap_png(coverage: &OverdrawCoverage) -> Result<Vec<u8>, godray_image::Error> {
    let max = coverage.max_overdraw();
    if max <= 255 {
        let palette = heatmap_palette(max);
        let indices: Vec<u8> = coverage.counts.iter().map(|count| *count as u8).collect();
        godray_image::encode_png_indexed(coverage.width, coverage.height, &palette, &indices)
    } else {
        godray_image::encode_png(coverage.width, coverage.height, &heatmap_rgba8(coverage))
    }
}

pub fn heatmap_samples_png(samples: &OverdrawSamples) -> Result<Vec<u8>, godray_image::Error> {
    match samples {
        OverdrawSamples::Dense(coverage) => heatmap_png(coverage),
        OverdrawSamples::Sparse(sparse) => {
            let max = sparse
                .counts
                .iter()
                .map(|(_, count)| *count)
                .max()
                .unwrap_or(0);
            if max > 255 {
                return heatmap_png(&sparse.to_coverage());
            }
            let pixels = u64::from(sparse.width).saturating_mul(u64::from(sparse.height));
            let length =
                usize::try_from(pixels).map_err(|_| godray_image::Error::ExtentTooLarge {
                    width: sparse.width,
                    height: sparse.height,
                    depth: 1,
                })?;
            let mut indices = vec![0u8; length];
            for (pixel, count) in &sparse.counts {
                if let Some(slot) = indices.get_mut(*pixel as usize) {
                    *slot = *count as u8;
                }
            }
            let palette = heatmap_palette(max);
            godray_image::encode_png_indexed(sparse.width, sparse.height, &palette, &indices)
        }
    }
}

pub fn decode_screenshot(bytes: &[u8]) -> Result<RgbaImage, godray_image::Error> {
    decode_png(bytes)
}

pub fn comparison_png(
    coverage: &OverdrawCoverage,
    screenshot: &RgbaImage,
) -> Result<Vec<u8>, godray_image::Error> {
    let width = coverage.width;
    let height = coverage.height;
    let heatmap = heatmap_rgba8(coverage);
    let mut composite = Vec::with_capacity((width as usize) * 2 * (height as usize) * 4);
    for y in 0..height {
        for x in 0..width {
            let source_x = (u64::from(x) * u64::from(screenshot.width) / u64::from(width))
                .min(u64::from(screenshot.width.saturating_sub(1)))
                as usize;
            let source_y = (u64::from(y) * u64::from(screenshot.height) / u64::from(height))
                .min(u64::from(screenshot.height.saturating_sub(1)))
                as usize;
            let index = (source_y * screenshot.width as usize + source_x) * 4;
            composite.extend_from_slice(&screenshot.pixels[index..index + 4]);
        }
        for x in 0..width {
            let index = (y as usize * width as usize + x as usize) * 4;
            composite.extend_from_slice(&heatmap[index..index + 4]);
        }
    }
    encode_png(width.saturating_mul(2), height, &composite)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn report_merges_events_per_pass_and_exports_comparison() {
        let first = OverdrawEventInput {
            event: 10,
            label: "first".to_owned(),
            pass: Some(0),
            pass_label: Some("scene".to_owned()),
            coverage: OverdrawCoverage::new(2, 2, vec![1, 2, 0, 0]),
        };
        let second = OverdrawEventInput {
            event: 11,
            label: "second".to_owned(),
            pass: Some(0),
            pass_label: Some("scene".to_owned()),
            coverage: OverdrawCoverage::new(2, 2, vec![0, 0, 3, 1]),
        };
        let report = OverdrawReport::new(
            4,
            vec![first, second],
            vec![OverdrawDiagnostic {
                event: Some(12),
                code: "no-color-target".to_owned(),
                message: "missing extent".to_owned(),
            }],
        );
        assert_eq!(report.events.len(), 2);
        assert_eq!(report.events[0].total_fragments, 3);
        assert_eq!(report.events[0].covered_pixels, 2);
        assert_eq!(report.events[0].max_overdraw, 2);
        assert_eq!(report.events[1].total_fragments, 4);
        assert_eq!(report.events[1].average_overdraw, 2.0);
        assert_eq!(report.passes.len(), 1);
        assert_eq!(report.passes[0].events, vec![10, 11]);
        assert_eq!(report.passes[0].total_fragments, 7);
        assert_eq!(report.passes[0].width, Some(2));
        assert_eq!(report.passes[0].covered_pixels, Some(4));
        assert_eq!(report.passes[0].max_overdraw, Some(3));
        assert_eq!(report.passes[0].average_overdraw, Some(1.75));
        let text = report.text();
        assert!(text.contains("overdrawPass pass=0 label=scene events=10,11"));
        assert!(text.contains("fragments=7 covered=4 max=3 average=1.75"));
        assert!(text.contains("overdrawDiagnostic event=12 code=no-color-target"));
        assert_eq!(compress_events(&[10, 11]), "10,11");
        assert_eq!(compress_events(&[4, 5, 6, 9, 10]), "4-6,9,10");

        let coverage = OverdrawCoverage::new(2, 2, vec![1, 2, 3, 1]);
        let screenshot = RgbaImage {
            width: 1,
            height: 1,
            pixels: vec![255, 0, 0, 255],
        };
        let png = comparison_png(&coverage, &screenshot).expect("comparison png");
        let decoded = decode_screenshot(&png).expect("decode comparison");
        assert_eq!((decoded.width, decoded.height), (4, 2));
        assert_eq!(&decoded.pixels[0..4], &[255, 0, 0, 255]);
        assert_eq!(&decoded.pixels[4..8], &[255, 0, 0, 255]);
        let heatmap = heatmap_rgba8(&coverage);
        assert_eq!(&decoded.pixels[8..12], &heatmap[0..4]);
        assert_eq!(&decoded.pixels[12..16], &heatmap[4..8]);
    }
}
