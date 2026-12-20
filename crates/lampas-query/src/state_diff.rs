use std::collections::{BTreeMap, BTreeSet};
use std::fmt::{Display, Formatter, Write as _};

use lampas_core::ObjectId;
use lampas_frame::diff::Catalog;
use serde::Serialize;

use crate::DrawReport;
use crate::adapter::format::{quote, short};
use crate::frame::{
    AttachmentReport, BindingReport, BlendTargetReport, IndexStream, RootParameterReport,
    ScissorStateReport, VertexStream, ViewportStateReport,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum StateDiffCategory {
    State,
    Binding,
    Attachment,
    RootParameter,
}

impl StateDiffCategory {
    pub const ALL: [Self; 4] = [
        Self::State,
        Self::Binding,
        Self::Attachment,
        Self::RootParameter,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            Self::State => "state",
            Self::Binding => "binding",
            Self::Attachment => "attachment",
            Self::RootParameter => "root-parameter",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|category| category.name() == name)
    }
}

impl Display for StateDiffCategory {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.name())
    }
}

#[derive(Clone, Debug, Default)]
pub struct StateDiffOptions {
    pub left_catalog: Option<Catalog>,
    pub right_catalog: Option<Catalog>,
    pub categories: Option<BTreeSet<StateDiffCategory>>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct StateDifference {
    pub category: StateDiffCategory,
    pub field: String,
    pub left: String,
    pub right: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct StateDiffCounts {
    pub state: usize,
    pub binding: usize,
    pub attachment: usize,
    pub root_parameter: usize,
}

impl StateDiffCounts {
    fn add(&mut self, category: StateDiffCategory) {
        match category {
            StateDiffCategory::State => self.state += 1,
            StateDiffCategory::Binding => self.binding += 1,
            StateDiffCategory::Attachment => self.attachment += 1,
            StateDiffCategory::RootParameter => self.root_parameter += 1,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct StateDiffReport {
    pub identical: bool,
    pub left_frame: u32,
    pub left_event: u32,
    pub right_frame: u32,
    pub right_event: u32,
    pub total: usize,
    pub counts: StateDiffCounts,
    pub differences: Vec<StateDifference>,
}

struct Differ<'a> {
    differences: Vec<StateDifference>,
    left_catalog: Option<&'a Catalog>,
    right_catalog: Option<&'a Catalog>,
}

impl<'a> Differ<'a> {
    fn new(left_catalog: Option<&'a Catalog>, right_catalog: Option<&'a Catalog>) -> Self {
        Self {
            differences: Vec::new(),
            left_catalog,
            right_catalog,
        }
    }

    fn left_optional_object(&self, id: Option<ObjectId>) -> String {
        optional_object_label(self.left_catalog, id)
    }

    fn right_optional_object(&self, id: Option<ObjectId>) -> String {
        optional_object_label(self.right_catalog, id)
    }

    fn left_optional_resource(&self, id: Option<ObjectId>) -> String {
        optional_object_label(self.left_catalog, id)
    }

    fn right_optional_resource(&self, id: Option<ObjectId>) -> String {
        optional_object_label(self.right_catalog, id)
    }

    fn left_canonical(&self, text: &str) -> String {
        self.left_catalog
            .map_or_else(|| text.to_owned(), |catalog| catalog.canonical(text))
    }

    fn right_canonical(&self, text: &str) -> String {
        self.right_catalog
            .map_or_else(|| text.to_owned(), |catalog| catalog.canonical(text))
    }

    fn left_attachment_label(&self, label: &str) -> String {
        self.left_canonical(label)
    }

    fn right_attachment_label(&self, label: &str) -> String {
        self.right_canonical(label)
    }

    fn left_attachment_summary(&self, value: Option<&AttachmentReport>) -> String {
        value.map_or_else(
            || "<absent>".to_owned(),
            |value| attachment_summary(value, self.left_catalog),
        )
    }

    fn right_attachment_summary(&self, value: Option<&AttachmentReport>) -> String {
        value.map_or_else(
            || "<absent>".to_owned(),
            |value| attachment_summary(value, self.right_catalog),
        )
    }

    fn compare_canonical_list(
        &mut self,
        category: StateDiffCategory,
        prefix: &str,
        left: &[String],
        right: &[String],
    ) {
        let left: Vec<String> = left.iter().map(|text| self.left_canonical(text)).collect();
        let right: Vec<String> = right
            .iter()
            .map(|text| self.right_canonical(text))
            .collect();
        compare_text_list(self, category, prefix, &left, &right);
    }

    fn compare(
        &mut self,
        category: StateDiffCategory,
        field: impl Into<String>,
        left: impl Into<String>,
        right: impl Into<String>,
    ) {
        let left = left.into();
        let right = right.into();
        if left == right {
            return;
        }
        self.differences.push(StateDifference {
            category,
            field: field.into(),
            left,
            right,
        });
    }

    fn text(
        &mut self,
        category: StateDiffCategory,
        field: impl Into<String>,
        left: &str,
        right: &str,
    ) {
        self.compare(category, field, left, right);
    }
}

fn resource_label(catalog: Option<&Catalog>, id: ObjectId) -> String {
    match catalog {
        Some(catalog) if catalog.key(id).is_some() => catalog.label(id),
        Some(_) => format!("unknown#{}", id.raw()),
        None => id.raw().to_string(),
    }
}

fn optional_object_label(catalog: Option<&Catalog>, id: Option<ObjectId>) -> String {
    id.map_or_else(|| "none".to_owned(), |id| resource_label(catalog, id))
}

fn toggle(value: bool) -> &'static str {
    if value { "on" } else { "off" }
}

fn optional_toggle(value: Option<bool>) -> String {
    value.map_or_else(|| "none".to_owned(), |flag| toggle(flag).to_owned())
}

fn optional_u32(value: Option<u32>) -> String {
    value.map_or_else(|| "none".to_owned(), |value| value.to_string())
}

fn optional_u64(value: Option<u64>) -> String {
    value.map_or_else(|| "none".to_owned(), |value| value.to_string())
}

fn optional_f64(value: Option<f64>) -> String {
    value.map_or_else(|| "none".to_owned(), short)
}

fn hex(value: u64) -> String {
    format!("{value:#x}")
}

fn blend_factor_text(value: Option<[f32; 4]>) -> String {
    value.map_or_else(
        || "none".to_owned(),
        |value| {
            format!(
                "({},{},{},{})",
                short(f64::from(value[0])),
                short(f64::from(value[1])),
                short(f64::from(value[2])),
                short(f64::from(value[3]))
            )
        },
    )
}

fn compare_text_list(
    differ: &mut Differ,
    category: StateDiffCategory,
    prefix: &str,
    left: &[String],
    right: &[String],
) {
    for index in 0..left.len().max(right.len()) {
        let field = format!("{prefix}[{index}]");
        match (left.get(index), right.get(index)) {
            (Some(left), Some(right)) => differ.text(category, field, left, right),
            (left, right) => differ.text(
                category,
                field,
                left.map_or("<absent>", String::as_str),
                right.map_or("<absent>", String::as_str),
            ),
        }
    }
}
fn rasterizer_summary(value: Option<&crate::frame::RasterizerStateReport>) -> String {
    let Some(value) = value else {
        return "none".to_owned();
    };
    format!(
        "fill={} cull={} front_ccw={} depth_bias={} depth_bias_clamp={} slope_scaled_depth_bias={} depth_clip={} scissor={} multisample={} antialiased_line={} forced_samples={} conservative={}",
        value.fill,
        value.cull,
        toggle(value.front_ccw),
        short(value.depth_bias),
        optional_f64(value.depth_bias_clamp),
        optional_f64(value.slope_scaled_depth_bias),
        optional_toggle(value.depth_clip),
        optional_toggle(value.scissor),
        optional_toggle(value.multisample),
        optional_toggle(value.antialiased_line),
        value.forced_samples,
        value.conservative
    )
}

fn compare_rasterizer(
    differ: &mut Differ,
    left: Option<&crate::frame::RasterizerStateReport>,
    right: Option<&crate::frame::RasterizerStateReport>,
) {
    let (Some(left), Some(right)) = (left, right) else {
        differ.text(
            StateDiffCategory::State,
            "rasterizer",
            &rasterizer_summary(left),
            &rasterizer_summary(right),
        );
        return;
    };
    differ.text(
        StateDiffCategory::State,
        "rasterizer.fill",
        &left.fill,
        &right.fill,
    );
    differ.text(
        StateDiffCategory::State,
        "rasterizer.cull",
        &left.cull,
        &right.cull,
    );
    differ.compare(
        StateDiffCategory::State,
        "rasterizer.front_ccw",
        toggle(left.front_ccw),
        toggle(right.front_ccw),
    );
    differ.compare(
        StateDiffCategory::State,
        "rasterizer.depth_bias",
        short(left.depth_bias),
        short(right.depth_bias),
    );
    differ.compare(
        StateDiffCategory::State,
        "rasterizer.depth_bias_clamp",
        optional_f64(left.depth_bias_clamp),
        optional_f64(right.depth_bias_clamp),
    );
    differ.compare(
        StateDiffCategory::State,
        "rasterizer.slope_scaled_depth_bias",
        optional_f64(left.slope_scaled_depth_bias),
        optional_f64(right.slope_scaled_depth_bias),
    );
    differ.compare(
        StateDiffCategory::State,
        "rasterizer.depth_clip",
        optional_toggle(left.depth_clip),
        optional_toggle(right.depth_clip),
    );
    differ.compare(
        StateDiffCategory::State,
        "rasterizer.scissor",
        optional_toggle(left.scissor),
        optional_toggle(right.scissor),
    );
    differ.compare(
        StateDiffCategory::State,
        "rasterizer.multisample",
        optional_toggle(left.multisample),
        optional_toggle(right.multisample),
    );
    differ.compare(
        StateDiffCategory::State,
        "rasterizer.antialiased_line",
        optional_toggle(left.antialiased_line),
        optional_toggle(right.antialiased_line),
    );
    differ.compare(
        StateDiffCategory::State,
        "rasterizer.forced_samples",
        left.forced_samples.to_string(),
        right.forced_samples.to_string(),
    );
    differ.compare(
        StateDiffCategory::State,
        "rasterizer.conservative",
        left.conservative.to_string(),
        right.conservative.to_string(),
    );
}

fn blend_target_summary(target: &BlendTargetReport) -> String {
    format!(
        "enabled={} logic_op_enabled={} logic_op={} src_color={} dst_color={} color_op={} src_alpha={} dst_alpha={} alpha_op={} write_mask={}",
        toggle(target.enabled),
        toggle(target.logic_op_enabled),
        target.logic_op,
        target.src_color,
        target.dst_color,
        target.color_op,
        target.src_alpha,
        target.dst_alpha,
        target.alpha_op,
        hex(target.write_mask)
    )
}

fn blend_summary(value: Option<&crate::frame::BlendStateReport>) -> String {
    let Some(value) = value else {
        return "none".to_owned();
    };
    format!(
        "alpha_to_coverage={} independent={} sample_mask={} targets={}",
        toggle(value.alpha_to_coverage),
        value
            .independent
            .map_or_else(|| "none".to_owned(), |flag| toggle(flag).to_owned()),
        value
            .sample_mask
            .map_or_else(|| "none".to_owned(), |mask| hex(u64::from(mask))),
        value.targets.len()
    )
}

fn compare_blend_target(
    differ: &mut Differ,
    index: usize,
    left: &BlendTargetReport,
    right: &BlendTargetReport,
) {
    let prefix = format!("blend.targets[{index}]");
    differ.compare(
        StateDiffCategory::State,
        format!("{prefix}.index"),
        left.index.to_string(),
        right.index.to_string(),
    );
    differ.compare(
        StateDiffCategory::State,
        format!("{prefix}.enabled"),
        toggle(left.enabled),
        toggle(right.enabled),
    );
    differ.compare(
        StateDiffCategory::State,
        format!("{prefix}.logic_op_enabled"),
        toggle(left.logic_op_enabled),
        toggle(right.logic_op_enabled),
    );
    differ.text(
        StateDiffCategory::State,
        format!("{prefix}.logic_op"),
        &left.logic_op,
        &right.logic_op,
    );
    differ.text(
        StateDiffCategory::State,
        format!("{prefix}.src_color"),
        &left.src_color,
        &right.src_color,
    );
    differ.text(
        StateDiffCategory::State,
        format!("{prefix}.dst_color"),
        &left.dst_color,
        &right.dst_color,
    );
    differ.text(
        StateDiffCategory::State,
        format!("{prefix}.color_op"),
        &left.color_op,
        &right.color_op,
    );
    differ.text(
        StateDiffCategory::State,
        format!("{prefix}.src_alpha"),
        &left.src_alpha,
        &right.src_alpha,
    );
    differ.text(
        StateDiffCategory::State,
        format!("{prefix}.dst_alpha"),
        &left.dst_alpha,
        &right.dst_alpha,
    );
    differ.text(
        StateDiffCategory::State,
        format!("{prefix}.alpha_op"),
        &left.alpha_op,
        &right.alpha_op,
    );
    differ.compare(
        StateDiffCategory::State,
        format!("{prefix}.write_mask"),
        hex(left.write_mask),
        hex(right.write_mask),
    );
}

fn compare_blend(
    differ: &mut Differ,
    left: Option<&crate::frame::BlendStateReport>,
    right: Option<&crate::frame::BlendStateReport>,
) {
    let (Some(left), Some(right)) = (left, right) else {
        differ.text(
            StateDiffCategory::State,
            "blend",
            &blend_summary(left),
            &blend_summary(right),
        );
        return;
    };
    differ.compare(
        StateDiffCategory::State,
        "blend.alpha_to_coverage",
        toggle(left.alpha_to_coverage),
        toggle(right.alpha_to_coverage),
    );
    differ.compare(
        StateDiffCategory::State,
        "blend.independent",
        left.independent
            .map_or_else(|| "none".to_owned(), |flag| toggle(flag).to_owned()),
        right
            .independent
            .map_or_else(|| "none".to_owned(), |flag| toggle(flag).to_owned()),
    );
    differ.compare(
        StateDiffCategory::State,
        "blend.sample_mask",
        left.sample_mask
            .map_or_else(|| "none".to_owned(), |mask| hex(u64::from(mask))),
        right
            .sample_mask
            .map_or_else(|| "none".to_owned(), |mask| hex(u64::from(mask))),
    );
    for index in 0..left.targets.len().max(right.targets.len()) {
        let field = format!("blend.targets[{index}]");
        match (left.targets.get(index), right.targets.get(index)) {
            (Some(left), Some(right)) => compare_blend_target(differ, index, left, right),
            (left, right) => differ.text(
                StateDiffCategory::State,
                field,
                &left.map_or_else(|| "<absent>".to_owned(), blend_target_summary),
                &right.map_or_else(|| "<absent>".to_owned(), blend_target_summary),
            ),
        }
    }
}
fn depth_stencil_summary(value: Option<&crate::frame::DepthStencilStateReport>) -> String {
    let Some(value) = value else {
        return "none".to_owned();
    };
    format!(
        "depth_test={} depth_write={} depth_compare={} depth_bounds_test={} stencil_test={} stencil_read_mask={} stencil_write_mask={} front={} back={}",
        toggle(value.depth_test),
        toggle(value.depth_write),
        value.depth_compare,
        optional_toggle(value.depth_bounds_test),
        toggle(value.stencil_test),
        hex(u64::from(value.stencil_read_mask)),
        hex(u64::from(value.stencil_write_mask)),
        stencil_face_summary(&value.front),
        stencil_face_summary(&value.back)
    )
}

fn stencil_face_summary(value: &crate::frame::StencilFaceReport) -> String {
    format!(
        "fail:{} pass:{} zfail:{} compare:{}",
        value.fail, value.pass, value.zfail, value.compare
    )
}

fn compare_stencil_face(
    differ: &mut Differ,
    prefix: &str,
    left: &crate::frame::StencilFaceReport,
    right: &crate::frame::StencilFaceReport,
) {
    differ.text(
        StateDiffCategory::State,
        format!("{prefix}.fail"),
        &left.fail,
        &right.fail,
    );
    differ.text(
        StateDiffCategory::State,
        format!("{prefix}.pass"),
        &left.pass,
        &right.pass,
    );
    differ.text(
        StateDiffCategory::State,
        format!("{prefix}.zfail"),
        &left.zfail,
        &right.zfail,
    );
    differ.text(
        StateDiffCategory::State,
        format!("{prefix}.compare"),
        &left.compare,
        &right.compare,
    );
}

fn compare_depth_stencil(
    differ: &mut Differ,
    left: Option<&crate::frame::DepthStencilStateReport>,
    right: Option<&crate::frame::DepthStencilStateReport>,
) {
    let (Some(left), Some(right)) = (left, right) else {
        differ.text(
            StateDiffCategory::State,
            "depth_stencil",
            &depth_stencil_summary(left),
            &depth_stencil_summary(right),
        );
        return;
    };
    differ.compare(
        StateDiffCategory::State,
        "depth_stencil.depth_test",
        toggle(left.depth_test),
        toggle(right.depth_test),
    );
    differ.compare(
        StateDiffCategory::State,
        "depth_stencil.depth_write",
        toggle(left.depth_write),
        toggle(right.depth_write),
    );
    differ.text(
        StateDiffCategory::State,
        "depth_stencil.depth_compare",
        &left.depth_compare,
        &right.depth_compare,
    );
    differ.compare(
        StateDiffCategory::State,
        "depth_stencil.depth_bounds_test",
        optional_toggle(left.depth_bounds_test),
        optional_toggle(right.depth_bounds_test),
    );
    differ.compare(
        StateDiffCategory::State,
        "depth_stencil.stencil_test",
        toggle(left.stencil_test),
        toggle(right.stencil_test),
    );
    differ.compare(
        StateDiffCategory::State,
        "depth_stencil.stencil_read_mask",
        hex(u64::from(left.stencil_read_mask)),
        hex(u64::from(right.stencil_read_mask)),
    );
    differ.compare(
        StateDiffCategory::State,
        "depth_stencil.stencil_write_mask",
        hex(u64::from(left.stencil_write_mask)),
        hex(u64::from(right.stencil_write_mask)),
    );
    compare_stencil_face(differ, "depth_stencil.front", &left.front, &right.front);
    compare_stencil_face(differ, "depth_stencil.back", &left.back, &right.back);
}

fn viewport_summary(value: Option<&ViewportStateReport>) -> String {
    let Some(value) = value else {
        return "<absent>".to_owned();
    };
    format!(
        "x={} y={} width={} height={} min_depth={} max_depth={}",
        short(value.x),
        short(value.y),
        short(value.width),
        short(value.height),
        short(value.min_depth),
        short(value.max_depth)
    )
}

fn compare_viewports(
    differ: &mut Differ,
    left: &[ViewportStateReport],
    right: &[ViewportStateReport],
) {
    for index in 0..left.len().max(right.len()) {
        let field = format!("viewport_rects[{index}]");
        match (left.get(index), right.get(index)) {
            (Some(left), Some(right)) => {
                differ.compare(
                    StateDiffCategory::State,
                    format!("{field}.x"),
                    short(left.x),
                    short(right.x),
                );
                differ.compare(
                    StateDiffCategory::State,
                    format!("{field}.y"),
                    short(left.y),
                    short(right.y),
                );
                differ.compare(
                    StateDiffCategory::State,
                    format!("{field}.width"),
                    short(left.width),
                    short(right.width),
                );
                differ.compare(
                    StateDiffCategory::State,
                    format!("{field}.height"),
                    short(left.height),
                    short(right.height),
                );
                differ.compare(
                    StateDiffCategory::State,
                    format!("{field}.min_depth"),
                    short(left.min_depth),
                    short(right.min_depth),
                );
                differ.compare(
                    StateDiffCategory::State,
                    format!("{field}.max_depth"),
                    short(left.max_depth),
                    short(right.max_depth),
                );
            }
            (left, right) => differ.text(
                StateDiffCategory::State,
                field,
                &viewport_summary(left),
                &viewport_summary(right),
            ),
        }
    }
}

fn scissor_summary(value: Option<&ScissorStateReport>) -> String {
    let Some(value) = value else {
        return "<absent>".to_owned();
    };
    format!(
        "left={} top={} right={} bottom={}",
        value.left, value.top, value.right, value.bottom
    )
}

fn compare_scissors(
    differ: &mut Differ,
    left: &[ScissorStateReport],
    right: &[ScissorStateReport],
) {
    for index in 0..left.len().max(right.len()) {
        let field = format!("scissor_rects[{index}]");
        match (left.get(index), right.get(index)) {
            (Some(left), Some(right)) => {
                differ.compare(
                    StateDiffCategory::State,
                    format!("{field}.left"),
                    left.left.to_string(),
                    right.left.to_string(),
                );
                differ.compare(
                    StateDiffCategory::State,
                    format!("{field}.top"),
                    left.top.to_string(),
                    right.top.to_string(),
                );
                differ.compare(
                    StateDiffCategory::State,
                    format!("{field}.right"),
                    left.right.to_string(),
                    right.right.to_string(),
                );
                differ.compare(
                    StateDiffCategory::State,
                    format!("{field}.bottom"),
                    left.bottom.to_string(),
                    right.bottom.to_string(),
                );
            }
            (left, right) => differ.text(
                StateDiffCategory::State,
                field,
                &scissor_summary(left),
                &scissor_summary(right),
            ),
        }
    }
}

fn vertex_stream_summary(value: Option<&VertexStream>, catalog: Option<&Catalog>) -> String {
    let Some(value) = value else {
        return "<absent>".to_owned();
    };
    format!(
        "binding={} resource={} offset={} size={} stride={}",
        value.binding,
        resource_label(catalog, value.resource),
        value.offset,
        optional_u64(value.size),
        value.stride
    )
}

fn compare_vertex_buffers<'a>(
    differ: &mut Differ<'a>,
    left: &[VertexStream],
    right: &[VertexStream],
) {
    let mut left_entries: Vec<&VertexStream> = left.iter().collect();
    let mut right_entries: Vec<&VertexStream> = right.iter().collect();
    left_entries.sort_by_key(|stream| stream.binding);
    right_entries.sort_by_key(|stream| stream.binding);
    let mut left_index = 0usize;
    let mut right_index = 0usize;
    while left_index < left_entries.len() || right_index < right_entries.len() {
        match (left_entries.get(left_index), right_entries.get(right_index)) {
            (Some(left), Some(right)) if left.binding == right.binding => {
                let field = format!("vertex_buffers[binding={}]", left.binding);
                let left_resource = resource_label(differ.left_catalog, left.resource);
                let right_resource = resource_label(differ.right_catalog, right.resource);
                differ.compare(
                    StateDiffCategory::Binding,
                    format!("{field}.resource"),
                    left_resource,
                    right_resource,
                );
                differ.compare(
                    StateDiffCategory::Binding,
                    format!("{field}.offset"),
                    left.offset.to_string(),
                    right.offset.to_string(),
                );
                differ.compare(
                    StateDiffCategory::Binding,
                    format!("{field}.size"),
                    optional_u64(left.size),
                    optional_u64(right.size),
                );
                differ.compare(
                    StateDiffCategory::Binding,
                    format!("{field}.stride"),
                    left.stride.to_string(),
                    right.stride.to_string(),
                );
                left_index += 1;
                right_index += 1;
            }
            (Some(left), Some(right)) if left.binding < right.binding => {
                let field = format!("vertex_buffers[binding={}]", left.binding);
                let summary = vertex_stream_summary(Some(left), differ.left_catalog);
                differ.text(StateDiffCategory::Binding, field, &summary, "<absent>");
                left_index += 1;
            }
            (Some(_), Some(right)) => {
                let field = format!("vertex_buffers[binding={}]", right.binding);
                let summary = vertex_stream_summary(Some(right), differ.right_catalog);
                differ.text(StateDiffCategory::Binding, field, "<absent>", &summary);
                right_index += 1;
            }
            (Some(left), None) => {
                let field = format!("vertex_buffers[binding={}]", left.binding);
                let summary = vertex_stream_summary(Some(left), differ.left_catalog);
                differ.text(StateDiffCategory::Binding, field, &summary, "<absent>");
                left_index += 1;
            }
            (None, Some(right)) => {
                let field = format!("vertex_buffers[binding={}]", right.binding);
                let summary = vertex_stream_summary(Some(right), differ.right_catalog);
                differ.text(StateDiffCategory::Binding, field, "<absent>", &summary);
                right_index += 1;
            }
            (None, None) => break,
        }
    }
}

fn index_stream_summary(value: Option<&IndexStream>, catalog: Option<&Catalog>) -> String {
    let Some(value) = value else {
        return "none".to_owned();
    };
    format!(
        "resource={} offset={} format={}",
        resource_label(catalog, value.resource),
        value.offset,
        value.format
    )
}

fn compare_index_buffer<'a>(
    differ: &mut Differ<'a>,
    left: Option<&IndexStream>,
    right: Option<&IndexStream>,
) {
    let (Some(left), Some(right)) = (left, right) else {
        let left = index_stream_summary(left, differ.left_catalog);
        let right = index_stream_summary(right, differ.right_catalog);
        differ.text(StateDiffCategory::Binding, "index_buffer", &left, &right);
        return;
    };
    let left_resource = resource_label(differ.left_catalog, left.resource);
    let right_resource = resource_label(differ.right_catalog, right.resource);
    differ.compare(
        StateDiffCategory::Binding,
        "index_buffer.resource",
        left_resource,
        right_resource,
    );
    differ.compare(
        StateDiffCategory::Binding,
        "index_buffer.offset",
        left.offset.to_string(),
        right.offset.to_string(),
    );
    differ.compare(
        StateDiffCategory::Binding,
        "index_buffer.format",
        left.format.to_string(),
        right.format.to_string(),
    );
}

fn binding_summary(value: &BindingReport, catalog: Option<&Catalog>) -> String {
    let detail = value.detail.as_deref().unwrap_or("none");
    let detail = catalog.map_or_else(|| detail.to_owned(), |catalog| catalog.canonical(detail));
    format!(
        "stage={} kind={} set={} binding={} name={} resource={} offset={} size={} detail={} access={}",
        value.stage,
        value.kind,
        value.set,
        value.binding,
        value.name,
        optional_object_label(catalog, value.resource),
        value.offset,
        optional_u64(value.size),
        detail,
        value.access.map_or("none", |access| access.name())
    )
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct BindingSlot {
    stage: &'static str,
    kind: &'static str,
    set: u32,
    binding: u32,
    occurrence: usize,
}

impl BindingSlot {
    fn field(&self) -> String {
        let stage = if self.stage.is_empty() {
            String::new()
        } else {
            format!("{}:", self.stage)
        };
        let occurrence = if self.occurrence == 0 {
            String::new()
        } else {
            format!("#{}", self.occurrence)
        };
        format!(
            "bindings[{stage}{}:{}:{}{occurrence}]",
            self.kind, self.set, self.binding
        )
    }
}

fn sorted_bindings(bindings: &[BindingReport]) -> Vec<(BindingSlot, &BindingReport)> {
    let mut occurrences: BTreeMap<(&'static str, &'static str, u32, u32), usize> = BTreeMap::new();
    let mut entries = Vec::with_capacity(bindings.len());
    for binding in bindings {
        let count = occurrences
            .entry((binding.stage, binding.kind, binding.set, binding.binding))
            .or_insert(0);
        entries.push((
            BindingSlot {
                stage: binding.stage,
                kind: binding.kind,
                set: binding.set,
                binding: binding.binding,
                occurrence: *count,
            },
            binding,
        ));
        *count += 1;
    }
    entries.sort_by(|left, right| left.0.cmp(&right.0));
    entries
}

fn compare_binding_entry<'a>(
    differ: &mut Differ<'a>,
    field: &str,
    left: &BindingReport,
    right: &BindingReport,
) {
    differ.text(
        StateDiffCategory::Binding,
        format!("{field}.name"),
        &left.name,
        &right.name,
    );
    let left_resource = differ.left_optional_resource(left.resource);
    let right_resource = differ.right_optional_resource(right.resource);
    differ.compare(
        StateDiffCategory::Binding,
        format!("{field}.resource"),
        left_resource,
        right_resource,
    );
    differ.compare(
        StateDiffCategory::Binding,
        format!("{field}.offset"),
        left.offset.to_string(),
        right.offset.to_string(),
    );
    differ.compare(
        StateDiffCategory::Binding,
        format!("{field}.size"),
        optional_u64(left.size),
        optional_u64(right.size),
    );
    let detail = left.detail.as_deref().unwrap_or("none");
    let left_detail = differ.left_canonical(detail);
    let detail = right.detail.as_deref().unwrap_or("none");
    let right_detail = differ.right_canonical(detail);
    differ.text(
        StateDiffCategory::Binding,
        format!("{field}.detail"),
        &left_detail,
        &right_detail,
    );
    differ.compare(
        StateDiffCategory::Binding,
        format!("{field}.access"),
        left.access.map_or("none", |access| access.name()),
        right.access.map_or("none", |access| access.name()),
    );
}

fn compare_bindings<'a>(differ: &mut Differ<'a>, left: &[BindingReport], right: &[BindingReport]) {
    let left_entries = sorted_bindings(left);
    let right_entries = sorted_bindings(right);
    let mut left_index = 0usize;
    let mut right_index = 0usize;
    while left_index < left_entries.len() || right_index < right_entries.len() {
        match (left_entries.get(left_index), right_entries.get(right_index)) {
            (Some((left_slot, left_binding)), Some((right_slot, right_binding)))
                if left_slot == right_slot =>
            {
                let field = left_slot.field();
                compare_binding_entry(differ, &field, left_binding, right_binding);
                left_index += 1;
                right_index += 1;
            }
            (Some((left_slot, left_binding)), Some((right_slot, _))) if left_slot < right_slot => {
                let field = left_slot.field();
                let summary = binding_summary(left_binding, differ.left_catalog);
                differ.text(StateDiffCategory::Binding, field, &summary, "<absent>");
                left_index += 1;
            }
            (Some(_), Some((right_slot, right_binding))) => {
                let field = right_slot.field();
                let summary = binding_summary(right_binding, differ.right_catalog);
                differ.text(StateDiffCategory::Binding, field, "<absent>", &summary);
                right_index += 1;
            }
            (Some((left_slot, left_binding)), None) => {
                let field = left_slot.field();
                let summary = binding_summary(left_binding, differ.left_catalog);
                differ.text(StateDiffCategory::Binding, field, &summary, "<absent>");
                left_index += 1;
            }
            (None, Some((right_slot, right_binding))) => {
                let field = right_slot.field();
                let summary = binding_summary(right_binding, differ.right_catalog);
                differ.text(StateDiffCategory::Binding, field, "<absent>", &summary);
                right_index += 1;
            }
            (None, None) => break,
        }
    }
}

fn compare_resources<'a>(differ: &mut Differ<'a>, left: &[ObjectId], right: &[ObjectId]) {
    let mut left_labels: Vec<String> = left
        .iter()
        .map(|id| resource_label(differ.left_catalog, *id))
        .collect();
    let mut right_labels: Vec<String> = right
        .iter()
        .map(|id| resource_label(differ.right_catalog, *id))
        .collect();
    left_labels.sort();
    right_labels.sort();
    compare_text_list(
        differ,
        StateDiffCategory::Binding,
        "resources",
        &left_labels,
        &right_labels,
    );
}

fn attachment_summary(value: &AttachmentReport, catalog: Option<&Catalog>) -> String {
    let label = catalog.map_or_else(
        || value.label.clone(),
        |catalog| catalog.canonical(&value.label),
    );
    format!(
        "label={} resource={}",
        label,
        optional_object_label(catalog, value.resource)
    )
}

fn compare_attachment_list<'a>(
    differ: &mut Differ<'a>,
    prefix: &str,
    left: &[AttachmentReport],
    right: &[AttachmentReport],
) {
    for index in 0..left.len().max(right.len()) {
        let field = format!("{prefix}[{index}]");
        match (left.get(index), right.get(index)) {
            (Some(left), Some(right)) => {
                let left_label = differ.left_attachment_label(&left.label);
                let right_label = differ.right_attachment_label(&right.label);
                differ.text(
                    StateDiffCategory::Attachment,
                    format!("{field}.label"),
                    &left_label,
                    &right_label,
                );
                let left_resource = differ.left_optional_resource(left.resource);
                let right_resource = differ.right_optional_resource(right.resource);
                differ.compare(
                    StateDiffCategory::Attachment,
                    format!("{field}.resource"),
                    left_resource,
                    right_resource,
                );
            }
            (left, right) => {
                let left_summary = differ.left_attachment_summary(left);
                let right_summary = differ.right_attachment_summary(right);
                differ.text(
                    StateDiffCategory::Attachment,
                    field,
                    &left_summary,
                    &right_summary,
                );
            }
        }
    }
}

fn compare_depth_attachment<'a>(
    differ: &mut Differ<'a>,
    left: Option<&AttachmentReport>,
    right: Option<&AttachmentReport>,
) {
    match (left, right) {
        (Some(left), Some(right)) => {
            let left_label = differ.left_attachment_label(&left.label);
            let right_label = differ.right_attachment_label(&right.label);
            differ.text(
                StateDiffCategory::Attachment,
                "depth.label",
                &left_label,
                &right_label,
            );
            let left_resource = differ.left_optional_resource(left.resource);
            let right_resource = differ.right_optional_resource(right.resource);
            differ.compare(
                StateDiffCategory::Attachment,
                "depth.resource",
                left_resource,
                right_resource,
            );
        }
        (None, None) => {}
        (left, right) => {
            let left_summary = left.map_or_else(
                || "none".to_owned(),
                |value| attachment_summary(value, differ.left_catalog),
            );
            let right_summary = right.map_or_else(
                || "none".to_owned(),
                |value| attachment_summary(value, differ.right_catalog),
            );
            differ.text(
                StateDiffCategory::Attachment,
                "depth",
                &left_summary,
                &right_summary,
            );
        }
    }
}

fn root_parameter_summary(value: &RootParameterReport, catalog: Option<&Catalog>) -> String {
    let detail = catalog.map_or_else(
        || value.detail.clone(),
        |catalog| catalog.canonical(&value.detail),
    );
    format!(
        "index={} visibility={} kind={} detail={}",
        value.index, value.visibility, value.kind, detail
    )
}

fn compare_root_parameters(
    differ: &mut Differ,
    left: &[RootParameterReport],
    right: &[RootParameterReport],
) {
    let left: BTreeMap<u32, &RootParameterReport> = left
        .iter()
        .map(|parameter| (parameter.index, parameter))
        .collect();
    let right: BTreeMap<u32, &RootParameterReport> = right
        .iter()
        .map(|parameter| (parameter.index, parameter))
        .collect();
    let indices: BTreeSet<u32> = left.keys().chain(right.keys()).copied().collect();
    for index in indices {
        let field = format!("root_parameters[{index}]");
        match (left.get(&index), right.get(&index)) {
            (Some(left), Some(right)) => {
                differ.text(
                    StateDiffCategory::RootParameter,
                    format!("{field}.visibility"),
                    &left.visibility,
                    &right.visibility,
                );
                differ.text(
                    StateDiffCategory::RootParameter,
                    format!("{field}.kind"),
                    &left.kind,
                    &right.kind,
                );
                let left_detail = differ.left_canonical(&left.detail);
                let right_detail = differ.right_canonical(&right.detail);
                differ.text(
                    StateDiffCategory::RootParameter,
                    format!("{field}.detail"),
                    &left_detail,
                    &right_detail,
                );
            }
            (left, right) => differ.text(
                StateDiffCategory::RootParameter,
                field,
                &left.map_or_else(
                    || "<absent>".to_owned(),
                    |value| root_parameter_summary(value, differ.left_catalog),
                ),
                &right.map_or_else(
                    || "<absent>".to_owned(),
                    |value| root_parameter_summary(value, differ.right_catalog),
                ),
            ),
        }
    }
}

pub fn state_diff(left: &DrawReport, right: &DrawReport) -> StateDiffReport {
    state_diff_with(left, right, &StateDiffOptions::default())
}

pub fn state_diff_with(
    left: &DrawReport,
    right: &DrawReport,
    options: &StateDiffOptions,
) -> StateDiffReport {
    let mut differ = Differ::new(
        options.left_catalog.as_ref(),
        options.right_catalog.as_ref(),
    );
    let left_command = differ.left_canonical(&left.command);
    let right_command = differ.right_canonical(&right.command);
    differ.text(
        StateDiffCategory::State,
        "command",
        &left_command,
        &right_command,
    );
    differ.compare(
        StateDiffCategory::State,
        "pipeline",
        differ.left_optional_object(left.pipeline),
        differ.right_optional_object(right.pipeline),
    );
    differ.text(
        StateDiffCategory::State,
        "pipeline_kind",
        left.pipeline_kind.as_deref().unwrap_or("none"),
        right.pipeline_kind.as_deref().unwrap_or("none"),
    );
    let left_detail = left.pipeline_detail.as_deref().unwrap_or("none");
    let left_detail = differ.left_canonical(left_detail);
    let right_detail = right.pipeline_detail.as_deref().unwrap_or("none");
    let right_detail = differ.right_canonical(right_detail);
    differ.text(
        StateDiffCategory::State,
        "pipeline_detail",
        &left_detail,
        &right_detail,
    );
    differ.compare(
        StateDiffCategory::State,
        "state_object",
        differ.left_optional_object(left.state_object),
        differ.right_optional_object(right.state_object),
    );
    differ.compare(
        StateDiffCategory::State,
        "topology",
        optional_u32(left.topology),
        optional_u32(right.topology),
    );
    differ.compare(
        StateDiffCategory::State,
        "stencil_ref",
        left.stencil_ref.to_string(),
        right.stencil_ref.to_string(),
    );
    differ.compare(
        StateDiffCategory::State,
        "blend_factor",
        blend_factor_text(left.blend_factor),
        blend_factor_text(right.blend_factor),
    );
    compare_rasterizer(
        &mut differ,
        left.rasterizer.as_ref(),
        right.rasterizer.as_ref(),
    );
    compare_blend(&mut differ, left.blend.as_ref(), right.blend.as_ref());
    compare_depth_stencil(
        &mut differ,
        left.depth_stencil.as_ref(),
        right.depth_stencil.as_ref(),
    );
    compare_viewports(&mut differ, &left.viewport_rects, &right.viewport_rects);
    compare_scissors(&mut differ, &left.scissor_rects, &right.scissor_rects);
    differ.compare_canonical_list(StateDiffCategory::State, "facts", &left.facts, &right.facts);
    differ.compare_canonical_list(StateDiffCategory::State, "extra", &left.extra, &right.extra);
    compare_vertex_buffers(&mut differ, &left.vertex_buffers, &right.vertex_buffers);
    compare_index_buffer(
        &mut differ,
        left.index_buffer.as_ref(),
        right.index_buffer.as_ref(),
    );
    compare_bindings(&mut differ, &left.bindings, &right.bindings);
    compare_resources(&mut differ, &left.resources, &right.resources);
    compare_attachment_list(
        &mut differ,
        "render_targets",
        &left.render_targets,
        &right.render_targets,
    );
    compare_depth_attachment(&mut differ, left.depth.as_ref(), right.depth.as_ref());
    compare_root_parameters(&mut differ, &left.root_parameters, &right.root_parameters);
    let mut differences = differ.differences;
    if let Some(categories) = &options.categories {
        differences.retain(|difference| categories.contains(&difference.category));
    }
    let mut counts = StateDiffCounts::default();
    for difference in &differences {
        counts.add(difference.category);
    }
    let total = differences.len();
    StateDiffReport {
        identical: total == 0,
        left_frame: left.frame,
        left_event: left.event,
        right_frame: right.frame,
        right_event: right.event,
        total,
        counts,
        differences,
    }
}

pub fn state_diff_text(report: &StateDiffReport) -> String {
    let mut out = format!(
        "state-diff identical={} left-frame={} left-event={} right-frame={} right-event={} differences={} state={} binding={} attachment={} root-parameter={}\n",
        u8::from(report.identical),
        report.left_frame,
        report.left_event,
        report.right_frame,
        report.right_event,
        report.total,
        report.counts.state,
        report.counts.binding,
        report.counts.attachment,
        report.counts.root_parameter
    );
    for difference in &report.differences {
        let _ = writeln!(
            out,
            "difference category={} field={} left={} right={}",
            difference.category.name(),
            difference.field,
            quote(&difference.left),
            quote(&difference.right)
        );
    }
    out
}
#[cfg(test)]
mod tests {
    use lampas_core::ObjectId;

    use super::*;
    use crate::frame::{
        BlendStateReport, DepthStencilStateReport, RasterizerStateReport, StencilFaceReport,
    };
    use crate::{BindingAccess, BlendTargetReport};

    fn base() -> DrawReport {
        let mut report = DrawReport::new(1, 2, "draw".to_owned());
        report.pipeline = Some(ObjectId::from_raw(10));
        report.pipeline_kind = Some("pipeline-graphics".to_owned());
        report.pipeline_detail = Some("vs=10 ps=11".to_owned());
        report.state_object = Some(ObjectId::from_raw(20));
        report.facts = vec!["descriptor-heaps 30".to_owned()];
        report.render_targets = vec![AttachmentReport {
            label: "rtv 0".to_owned(),
            resource: Some(ObjectId::from_raw(2)),
        }];
        report.depth = Some(AttachmentReport {
            label: "dsv".to_owned(),
            resource: Some(ObjectId::from_raw(3)),
        });
        report.topology = Some(4);
        report.vertex_buffers = vec![VertexStream {
            binding: 0,
            resource: ObjectId::from_raw(4),
            offset: 0,
            size: Some(64),
            stride: 12,
        }];
        report.index_buffer = Some(IndexStream {
            resource: ObjectId::from_raw(5),
            offset: 4,
            format: 57,
        });
        report.stencil_ref = 1;
        report.blend_factor = Some([0.5, 0.25, 0.125, 1.0]);
        report.rasterizer = Some(RasterizerStateReport {
            fill: "SOLID".to_owned(),
            cull: "BACK".to_owned(),
            front_ccw: true,
            depth_bias: 0.0,
            depth_bias_clamp: Some(0.0),
            slope_scaled_depth_bias: Some(0.0),
            depth_clip: Some(true),
            scissor: Some(true),
            multisample: Some(true),
            antialiased_line: Some(false),
            forced_samples: 0,
            conservative: 0,
        });
        report.blend = Some(BlendStateReport {
            alpha_to_coverage: false,
            independent: Some(false),
            sample_mask: Some(0xffff_ffff),
            targets: vec![BlendTargetReport {
                index: 0,
                enabled: true,
                logic_op_enabled: false,
                src_color: "SRC_ALPHA".to_owned(),
                dst_color: "ONE_MINUS_SRC_ALPHA".to_owned(),
                color_op: "ADD".to_owned(),
                src_alpha: "ONE".to_owned(),
                dst_alpha: "ZERO".to_owned(),
                alpha_op: "ADD".to_owned(),
                write_mask: 0xf,
                logic_op: "NO_OP".to_owned(),
            }],
        });
        let face = StencilFaceReport {
            fail: "KEEP".to_owned(),
            pass: "KEEP".to_owned(),
            zfail: "KEEP".to_owned(),
            compare: "ALWAYS".to_owned(),
        };
        report.depth_stencil = Some(DepthStencilStateReport {
            depth_test: true,
            depth_write: true,
            depth_compare: "LESS".to_owned(),
            depth_bounds_test: Some(false),
            stencil_test: false,
            stencil_read_mask: 0xff,
            stencil_write_mask: 0xff,
            front: face.clone(),
            back: face,
        });
        report.viewport_rects = vec![ViewportStateReport {
            x: 0.0,
            y: 0.0,
            width: 64.0,
            height: 64.0,
            min_depth: 0.0,
            max_depth: 1.0,
        }];
        report.scissor_rects = vec![ScissorStateReport {
            left: 0,
            top: 0,
            right: 64,
            bottom: 64,
        }];
        report.root_parameters = vec![RootParameterReport {
            index: 0,
            visibility: "pixel".to_owned(),
            kind: "table".to_owned(),
            detail: "base=30:0".to_owned(),
        }];
        report.bindings = vec![BindingReport {
            stage: "ps",
            kind: "cbuffer",
            set: 0,
            binding: 0,
            name: "Frame".to_owned(),
            resource: Some(ObjectId::from_raw(4)),
            offset: 64,
            size: Some(128),
            detail: Some("root=0".to_owned()),
            access: Some(BindingAccess::Read),
        }];
        report.extra = vec!["vertexInput 0 binding=0".to_owned()];
        report.resources = vec![ObjectId::from_raw(2), ObjectId::from_raw(4)];
        report
    }

    #[test]
    fn identical_reports_ignore_frame_and_event_metadata() {
        let left = base();
        let mut right = left.clone();
        right.frame = 9;
        right.event = 12;
        let report = state_diff(&left, &right);
        assert!(report.identical);
        assert_eq!(report.total, 0);
        assert_eq!(
            (
                report.left_frame,
                report.left_event,
                report.right_frame,
                report.right_event
            ),
            (1, 2, 9, 12)
        );
        assert_eq!(
            state_diff_text(&report),
            "state-diff identical=1 left-frame=1 left-event=2 right-frame=9 right-event=12 differences=0 state=0 binding=0 attachment=0 root-parameter=0\n"
        );
        let json = serde_json::to_value(&report).unwrap();
        assert_eq!(json["identical"], true);
        assert_eq!(json["differences"].as_array().unwrap().len(), 0);
    }

    #[test]
    fn differences_cover_every_category_and_report_element() {
        let left = base();
        let mut right = left.clone();
        right.command = "draw indexed".to_owned();
        right.pipeline = Some(ObjectId::from_raw(11));
        right.rasterizer.as_mut().unwrap().cull = "FRONT".to_owned();
        right.rasterizer.as_mut().unwrap().depth_bias_clamp = None;
        right.blend.as_mut().unwrap().alpha_to_coverage = true;
        right.blend.as_mut().unwrap().targets[0].src_color = "ONE".to_owned();
        right.blend.as_mut().unwrap().targets[0].write_mask = 0x3;
        right.depth_stencil.as_mut().unwrap().depth_compare = "EQUAL".to_owned();
        right.depth_stencil.as_mut().unwrap().front.compare = "NEVER".to_owned();
        right.depth_stencil.as_mut().unwrap().stencil_write_mask = 0x0f;
        right.viewport_rects[0].width = 128.0;
        right.scissor_rects[0].bottom = 32;
        right.blend_factor = Some([1.0, 1.0, 1.0, 1.0]);
        right.topology = None;
        right.stencil_ref = 2;
        right.facts.push("extra fact".to_owned());
        right.extra[0] = "vertexInput 0 binding=1".to_owned();
        right.vertex_buffers[0].stride = 16;
        right.index_buffer.as_mut().unwrap().offset = 8;
        right.bindings[0].resource = Some(ObjectId::from_raw(6));
        right.bindings[0].access = Some(BindingAccess::ReadWrite);
        right.bindings.push(right.bindings[0].clone());
        right.resources = vec![ObjectId::from_raw(2), ObjectId::from_raw(6)];
        right.render_targets[0].label = "rtv 1".to_owned();
        right.depth = None;
        right.root_parameters[0].visibility = "vertex".to_owned();
        right.root_parameters.push(RootParameterReport {
            index: 1,
            visibility: "pixel".to_owned(),
            kind: "constants".to_owned(),
            detail: "root=1".to_owned(),
        });
        let report = state_diff(&left, &right);
        assert!(!report.identical);
        assert_eq!(report.total, report.differences.len());
        let has = |category: StateDiffCategory, field: &str, left: &str, right: &str| {
            report.differences.iter().any(|difference| {
                difference.category == category
                    && difference.field == field
                    && difference.left == left
                    && difference.right == right
            })
        };
        for (field, left, right) in [
            ("command", "draw", "draw indexed"),
            ("pipeline", "10", "11"),
            ("rasterizer.cull", "BACK", "FRONT"),
            ("rasterizer.depth_bias_clamp", "0", "none"),
            ("blend.alpha_to_coverage", "off", "on"),
            ("blend.targets[0].src_color", "SRC_ALPHA", "ONE"),
            ("blend.targets[0].write_mask", "0xf", "0x3"),
            ("depth_stencil.depth_compare", "LESS", "EQUAL"),
            ("depth_stencil.front.compare", "ALWAYS", "NEVER"),
            ("depth_stencil.stencil_write_mask", "0xff", "0xf"),
            ("viewport_rects[0].width", "64", "128"),
            ("scissor_rects[0].bottom", "64", "32"),
            ("blend_factor", "(0.5,0.25,0.12,1)", "(1,1,1,1)"),
            ("topology", "4", "none"),
            ("stencil_ref", "1", "2"),
            ("facts[1]", "<absent>", "extra fact"),
            (
                "extra[0]",
                "vertexInput 0 binding=0",
                "vertexInput 0 binding=1",
            ),
        ] {
            assert!(has(StateDiffCategory::State, field, left, right), "{field}");
        }
        for (field, left, right) in [
            ("vertex_buffers[binding=0].stride", "12", "16"),
            ("index_buffer.offset", "4", "8"),
            ("bindings[ps:cbuffer:0:0].resource", "4", "6"),
            ("bindings[ps:cbuffer:0:0].access", "read", "read-write"),
            ("resources[1]", "4", "6"),
        ] {
            assert!(
                has(StateDiffCategory::Binding, field, left, right),
                "{field}"
            );
        }
        assert!(has(
            StateDiffCategory::Binding,
            "bindings[ps:cbuffer:0:0#1]",
            "<absent>",
            &binding_summary(&right.bindings[0], None)
        ));
        assert!(has(
            StateDiffCategory::Attachment,
            "render_targets[0].label",
            "rtv 0",
            "rtv 1"
        ));
        assert!(has(
            StateDiffCategory::Attachment,
            "depth",
            "label=dsv resource=3",
            "none"
        ));
        assert!(has(
            StateDiffCategory::RootParameter,
            "root_parameters[0].visibility",
            "pixel",
            "vertex"
        ));
        assert!(report.differences.iter().any(|difference| {
            difference.category == StateDiffCategory::RootParameter
                && difference.field == "root_parameters[1]"
                && difference.left == "<absent>"
                && difference.right.contains("index=1")
        }));
        assert_eq!(
            report.counts.state
                + report.counts.binding
                + report.counts.attachment
                + report.counts.root_parameter,
            report.total
        );
        let text = state_diff_text(&report);
        assert!(text.starts_with(
            "state-diff identical=0 left-frame=1 left-event=2 right-frame=1 right-event=2"
        ));
        assert!(
            text.contains("difference category=state field=rasterizer.cull left=BACK right=FRONT")
        );
        assert!(text.contains(
            "difference category=binding field=bindings[ps:cbuffer:0:0].access left=read right=read-write"
        ));
        assert!(text.contains(
            "difference category=root-parameter field=root_parameters[0].visibility left=pixel right=vertex"
        ));
        let json = serde_json::to_value(&report).unwrap();
        assert_eq!(json["identical"], false);
        assert_eq!(json["total"], report.total);
        assert_eq!(
            json["counts"]["root_parameter"],
            report.counts.root_parameter
        );
        assert_eq!(json["differences"][0]["category"], "state");
    }

    #[test]
    fn absent_optional_structures_compare_against_present_summaries() {
        let left = DrawReport::new(1, 2, "dispatch".to_owned());
        let right = base();
        let report = state_diff(&left, &right);
        let field = |name: &str| {
            report
                .differences
                .iter()
                .find(|difference| difference.field == name)
                .unwrap_or_else(|| panic!("missing {name}"))
        };
        assert_eq!(field("rasterizer").left, "none");
        assert!(field("rasterizer").right.contains("fill=SOLID"));
        assert_eq!(field("blend").left, "none");
        assert!(field("blend").right.contains("targets=1"));
        assert_eq!(field("depth_stencil").left, "none");
        assert!(field("depth_stencil").right.contains("depth_compare=LESS"));
        assert_eq!(field("index_buffer").left, "none");
        assert!(field("index_buffer").right.contains("resource=5"));
        assert_eq!(field("depth").left, "none");
        assert!(field("depth").right.contains("label=dsv"));
        for name in [
            "viewport_rects[0]",
            "bindings[ps:cbuffer:0:0]",
            "render_targets[0]",
            "root_parameters[0]",
        ] {
            let difference = field(name);
            assert_eq!(difference.left, "<absent>", "{name}");
        }
    }

    fn catalog(entries: &[(u32, &str, &str)]) -> Catalog {
        Catalog::build(
            entries
                .iter()
                .map(|(id, kind, name)| {
                    (
                        ObjectId::from_raw(*id),
                        (*kind).to_owned(),
                        (*name).to_owned(),
                    )
                })
                .collect(),
            None,
        )
    }

    #[test]
    fn cross_capture_catalogs_normalize_object_identity_across_report_fields() {
        let mut left = base();
        left.pipeline = Some(ObjectId::from_raw(10));
        left.pipeline_detail = Some("vs=#11 ps=#12 root=#13".to_owned());
        left.state_object = Some(ObjectId::from_raw(20));
        left.facts = vec!["graphics-root #14 compute-root none descriptor-heaps #15".to_owned()];
        left.extra =
            vec!["depth-stencil-state #16 local-root-parameter root index=0 base=#15:0".to_owned()];
        left.render_targets[0].label = "view:#30(resource #2)".to_owned();
        left.bindings[0].detail = Some("root=0 descriptor=#15:2 view=#30".to_owned());
        left.root_parameters[0].detail = "base=#15:0 ranges=srv:b0[1]@0".to_owned();
        left.resources = vec![ObjectId::from_raw(2), ObjectId::from_raw(4)];

        let mut right = left.clone();
        right.pipeline = Some(ObjectId::from_raw(110));
        right.pipeline_detail = Some("vs=#111 ps=#112 root=#113".to_owned());
        right.state_object = Some(ObjectId::from_raw(120));
        right.facts = vec!["graphics-root #114 compute-root none descriptor-heaps #115".to_owned()];
        right.extra = vec![
            "depth-stencil-state #116 local-root-parameter root index=0 base=#115:0".to_owned(),
        ];
        right.render_targets[0].label = "view:#130(resource #102)".to_owned();
        right.render_targets[0].resource = Some(ObjectId::from_raw(102));
        right.depth.as_mut().unwrap().resource = Some(ObjectId::from_raw(103));
        right.vertex_buffers[0].resource = ObjectId::from_raw(104);
        right.index_buffer.as_mut().unwrap().resource = ObjectId::from_raw(105);
        right.bindings[0].resource = Some(ObjectId::from_raw(104));
        right.bindings[0].detail = Some("root=0 descriptor=#115:2 view=#130".to_owned());
        right.root_parameters[0].detail = "base=#115:0 ranges=srv:b0[1]@0".to_owned();
        right.resources = vec![ObjectId::from_raw(102), ObjectId::from_raw(104)];

        let left_entries = [
            (2, "texture", "target"),
            (3, "texture", "depth"),
            (4, "buffer", "vertex"),
            (5, "buffer", "index"),
            (10, "pipeline", ""),
            (11, "shader", "vs"),
            (12, "shader", "ps"),
            (13, "root signature", ""),
            (14, "root signature", ""),
            (15, "descriptor heap", ""),
            (16, "depth stencil state", ""),
            (20, "state object", ""),
            (30, "view", ""),
        ];
        let right_entries = [
            (102, "texture", "target"),
            (103, "texture", "depth"),
            (104, "buffer", "vertex"),
            (105, "buffer", "index"),
            (110, "pipeline", ""),
            (111, "shader", "vs"),
            (112, "shader", "ps"),
            (113, "root signature", ""),
            (114, "root signature", ""),
            (115, "descriptor heap", ""),
            (116, "depth stencil state", ""),
            (120, "state object", ""),
            (130, "view", ""),
        ];
        let options = StateDiffOptions {
            left_catalog: Some(catalog(&left_entries)),
            right_catalog: Some(catalog(&right_entries)),
            categories: None,
        };
        let report = state_diff_with(&left, &right, &options);
        assert!(report.identical, "{:?}", report.differences);
        assert_eq!(
            resource_label(options.left_catalog.as_ref(), ObjectId::from_raw(4)),
            "buffer:\"vertex\"#0"
        );
        assert!(!state_diff(&left, &right).identical);
    }

    #[test]
    fn numeric_attachment_labels_and_descriptor_indices_are_not_masked() {
        let left = base();
        let mut right = base();
        right.render_targets[0].label = "rtv 1".to_owned();
        let entries = [
            (2, "texture", "target"),
            (3, "texture", "depth"),
            (4, "buffer", "vertex"),
            (5, "buffer", "index"),
        ];
        let options = StateDiffOptions {
            left_catalog: Some(catalog(&entries)),
            right_catalog: Some(catalog(&entries)),
            categories: None,
        };
        let report = state_diff_with(&left, &right, &options);
        assert!(!report.identical);
        assert!(report.differences.iter().any(|difference| {
            difference.field == "render_targets[0].label"
                && difference.left == "rtv 0"
                && difference.right == "rtv 1"
        }));

        let mut left = base();
        left.render_targets[0].label = "view:#6:0(resource #2)".to_owned();
        let mut right = left.clone();
        right.render_targets[0].label = "view:#6:1(resource #2)".to_owned();
        let entries = [
            (2, "texture", "target"),
            (3, "texture", "depth"),
            (4, "buffer", "vertex"),
            (5, "buffer", "index"),
            (6, "view", ""),
        ];
        let options = StateDiffOptions {
            left_catalog: Some(catalog(&entries)),
            right_catalog: Some(catalog(&entries)),
            categories: None,
        };
        let report = state_diff_with(&left, &right, &options);
        assert!(!report.identical);
        assert!(report.differences.iter().any(|difference| {
            difference.field == "render_targets[0].label"
                && difference.left == "view:view#0:0(resource texture:\"target\"#0)"
                && difference.right == "view:view#0:1(resource texture:\"target\"#0)"
        }));
    }

    #[test]
    fn category_filter_recounts_and_decides_identity() {
        let left = base();
        let mut right = left.clone();
        right.command = "draw indexed".to_owned();
        right.bindings[0].offset = 96;
        let binding_only = StateDiffOptions {
            categories: Some(BTreeSet::from([StateDiffCategory::Binding])),
            ..StateDiffOptions::default()
        };
        let report = state_diff_with(&left, &right, &binding_only);
        assert!(!report.identical);
        assert_eq!(report.total, 1);
        assert_eq!(report.counts.binding, 1);
        assert_eq!(report.counts.state, 0);
        assert_eq!(
            report.differences[0].field,
            "bindings[ps:cbuffer:0:0].offset"
        );
        let attachment_only = StateDiffOptions {
            categories: Some(BTreeSet::from([StateDiffCategory::Attachment])),
            ..StateDiffOptions::default()
        };
        let report = state_diff_with(&left, &right, &attachment_only);
        assert!(report.identical);
        assert_eq!(report.total, 0);
        assert_eq!(report.counts, StateDiffCounts::default());
        assert_eq!(
            StateDiffCategory::parse("root-parameter"),
            Some(StateDiffCategory::RootParameter)
        );
        assert_eq!(StateDiffCategory::parse("bogus"), None);
    }

    fn identity_catalog(entries: &[(u32, &str, &str)]) -> Catalog {
        Catalog::build(
            entries
                .iter()
                .map(|(id, kind, name)| {
                    (
                        ObjectId::from_raw(*id),
                        (*kind).to_owned(),
                        (*name).to_owned(),
                    )
                })
                .collect(),
            None,
        )
    }

    fn independent_capture_pair() -> (DrawReport, DrawReport, Catalog, Catalog) {
        let left_entries = [
            (1, "buffer", "misc"),
            (2, "texture", "target"),
            (3, "texture", "depth"),
            (4, "buffer", "vertex"),
            (5, "buffer", "index"),
            (10, "pipeline", ""),
            (20, "state object", ""),
            (30, "descriptor heap", ""),
            (31, "root signature", ""),
            (40, "view", ""),
        ];
        let right_entries = [
            (101, "buffer", "misc"),
            (102, "texture", "target"),
            (103, "texture", "depth"),
            (104, "buffer", "vertex"),
            (105, "buffer", "index"),
            (110, "pipeline", ""),
            (120, "state object", ""),
            (130, "descriptor heap", ""),
            (131, "root signature", ""),
            (140, "view", ""),
        ];
        let mut left = base();
        left.pipeline = Some(ObjectId::from_raw(10));
        left.state_object = Some(ObjectId::from_raw(20));
        left.pipeline_kind = Some("state-object-program".to_owned());
        left.pipeline_detail = Some("root=#31 program=\"shader #1\"".to_owned());
        left.render_targets[0].label = "#30:1(resource #2)".to_owned();
        left.render_targets[0].resource = Some(ObjectId::from_raw(2));
        left.depth.as_mut().unwrap().label = "#30:2(resource #3)".to_owned();
        left.depth.as_mut().unwrap().resource = Some(ObjectId::from_raw(3));
        left.facts = vec![
            "graphics-root #31 compute-root none".to_owned(),
            "descriptor-heaps #30".to_owned(),
        ];
        left.extra = vec![
            "vertexInput 0 binding=0 resource #4".to_owned(),
            "local-root-parameter root 0 resource #2 mask=#1x".to_owned(),
        ];
        left.bindings[0].detail = Some("view=#40 resource=#4 mask=0x0000ff01".to_owned());
        left.root_parameters[0].detail = "base=#30:1 resource #2".to_owned();
        left.resources = vec![ObjectId::from_raw(2), ObjectId::from_raw(4)];

        let mut right = left.clone();
        right.pipeline = Some(ObjectId::from_raw(110));
        right.state_object = Some(ObjectId::from_raw(120));
        right.pipeline_detail = Some("root=#131 program=\"shader #1\"".to_owned());
        right.render_targets[0].label = "#130:1(resource #102)".to_owned();
        right.render_targets[0].resource = Some(ObjectId::from_raw(102));
        right.depth.as_mut().unwrap().label = "#130:2(resource #103)".to_owned();
        right.depth.as_mut().unwrap().resource = Some(ObjectId::from_raw(103));
        right.facts = vec![
            "graphics-root #131 compute-root none".to_owned(),
            "descriptor-heaps #130".to_owned(),
        ];
        right.extra = vec![
            "vertexInput 0 binding=0 resource #104".to_owned(),
            "local-root-parameter root 0 resource #102 mask=#1x".to_owned(),
        ];
        right.vertex_buffers[0].resource = ObjectId::from_raw(104);
        right.index_buffer.as_mut().unwrap().resource = ObjectId::from_raw(105);
        right.bindings[0].detail = Some("view=#140 resource=#104 mask=0x0000ff01".to_owned());
        right.bindings[0].resource = Some(ObjectId::from_raw(104));
        right.root_parameters[0].detail = "base=#130:1 resource #102".to_owned();
        right.resources = vec![ObjectId::from_raw(102), ObjectId::from_raw(104)];
        (
            left,
            right,
            identity_catalog(&left_entries),
            identity_catalog(&right_entries),
        )
    }

    #[test]
    fn independent_captures_normalize_pipeline_state_facts_details_and_labels() {
        let (left, right, left_catalog, right_catalog) = independent_capture_pair();
        let options = StateDiffOptions {
            left_catalog: Some(left_catalog),
            right_catalog: Some(right_catalog),
            categories: None,
        };
        let report = state_diff_with(&left, &right, &options);
        assert!(report.identical, "{:?}", report.differences);
        let left_rendered = options
            .left_catalog
            .as_ref()
            .unwrap()
            .canonical(left.pipeline_detail.as_deref().unwrap());
        assert_eq!(left_rendered, "root=root signature#0 program=\"shader #1\"");
        assert_eq!(
            options
                .left_catalog
                .as_ref()
                .unwrap()
                .canonical(&left.render_targets[0].label),
            "descriptor heap#0:1(resource texture:\"target\"#0)"
        );
        assert_eq!(
            options
                .right_catalog
                .as_ref()
                .unwrap()
                .canonical(right.bindings[0].detail.as_deref().unwrap()),
            "view=view#0 resource=buffer:\"vertex\"#0 mask=0x0000ff01"
        );
        assert_eq!(
            options
                .right_catalog
                .as_ref()
                .unwrap()
                .canonical(&right.extra[1]),
            "local-root-parameter root 0 resource texture:\"target\"#0 mask=#1x"
        );
    }

    #[test]
    fn normalization_preserves_numeric_masks_and_quoted_names() {
        let (left, mut right, left_catalog, right_catalog) = independent_capture_pair();
        right.blend.as_mut().unwrap().sample_mask = Some(0xffff_fffe);
        right.pipeline_detail = Some("root=#131 program=\"shader #2\"".to_owned());
        right.bindings[0].detail = Some("view=#140 resource=#104 mask=0x0000ff03".to_owned());
        let options = StateDiffOptions {
            left_catalog: Some(left_catalog),
            right_catalog: Some(right_catalog),
            categories: None,
        };
        let report = state_diff_with(&left, &right, &options);
        assert!(!report.identical);
        let has = |field: &str, left: &str, right: &str| {
            report.differences.iter().any(|difference| {
                difference.field == field && difference.left == left && difference.right == right
            })
        };
        assert!(
            has("blend.sample_mask", "0xffffffff", "0xfffffffe"),
            "{:?}",
            report.differences
        );
        assert!(has(
            "pipeline_detail",
            "root=root signature#0 program=\"shader #1\"",
            "root=root signature#0 program=\"shader #2\""
        ));
        assert!(has(
            "bindings[ps:cbuffer:0:0].detail",
            "view=view#0 resource=buffer:\"vertex\"#0 mask=0x0000ff01",
            "view=view#0 resource=buffer:\"vertex\"#0 mask=0x0000ff03"
        ));
        assert!(
            !report
                .differences
                .iter()
                .any(|difference| difference.field == "extra[1]")
        );
    }
}
