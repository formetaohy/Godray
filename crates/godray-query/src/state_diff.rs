use std::collections::{BTreeMap, BTreeSet};
use std::fmt::{Display, Formatter, Write as _};

use godray_core::ObjectId;
use godray_vulkan::frame::diff::Catalog;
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
