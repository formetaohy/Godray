use std::collections::BTreeMap;

use godray_core::ObjectId;
use godray_model::metal as md;

use crate::ValidationReport;
use crate::file::Capture;
use crate::layout;

const MAX_BUFFER_INDEX: u32 = 30;
const MAX_TEXTURE_INDEX: u32 = 127;
const MAX_SAMPLER_INDEX: u32 = 15;
const MAX_INLINE_BYTES: usize = 4096;

impl ValidationReport {
    pub fn error(&mut self, message: impl Into<String>) {
        self.errors += 1;
        self.messages.push(format!("error {}", message.into()));
    }

    pub fn warning(&mut self, message: impl Into<String>) {
        self.messages.push(format!("warning {}", message.into()));
    }

    pub fn merge(&mut self, other: &Self) {
        for message in &other.messages {
            if !self.messages.contains(message) {
                self.messages.push(message.clone());
            }
        }
        self.errors = self
            .messages
            .iter()
            .filter(|m| m.starts_with("error "))
            .count();
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Encoder {
    None,
    Render,
    Compute,
    Blit,
    Acceleration,
    MachineLearning,
}

#[derive(Clone, Debug, Default)]
struct ComputeState {
    pipeline: Option<ObjectId>,
}

#[derive(Clone, Debug, Default)]
struct MachineLearningState {
    pipeline: Option<ObjectId>,
    argument_table: Option<ObjectId>,
}

#[derive(Clone, Debug, Default)]
struct RenderState {
    pipeline: Option<ObjectId>,
    visibility_buffer: Option<ObjectId>,
}

struct Validator<'a> {
    capture: &'a Capture,
    frame: u32,
    report: ValidationReport,
    encoder: Encoder,
    render: RenderState,
    render_pass: Option<md::RenderPassDesc>,
    render_suspends: bool,
    suspended_render: Option<md::RenderPassDesc>,
    compute: ComputeState,
    machine_learning: MachineLearningState,
    argument_states: BTreeMap<ObjectId, md::ArgumentTableState>,
    threadgroup_lengths: BTreeMap<u32, u64>,
}

pub fn validate_frame(capture: &Capture, frame: u32, boundary: Option<u32>) -> ValidationReport {
    let mut validator = Validator {
        capture,
        frame,
        report: ValidationReport::default(),
        encoder: Encoder::None,
        render: RenderState::default(),
        render_pass: None,
        render_suspends: false,
        suspended_render: None,
        compute: ComputeState::default(),
        machine_learning: MachineLearningState::default(),
        argument_states: BTreeMap::new(),
        threadgroup_lengths: BTreeMap::new(),
    };
    validator.run(boundary);
    validator.report
}

pub fn validation_text(report: &ValidationReport) -> String {
    use std::fmt::Write as _;
    let mut text = format!("validation errors {}\n", report.errors);
    for message in &report.messages {
        let _ = writeln!(text, "validation {message}");
    }
    text
}

impl Validator<'_> {
    fn error(&mut self, event: u32, message: impl Into<String>) {
        let message = message.into();
        if event == 0 {
            self.report
                .error(format!("frame {}: {message}", self.frame));
        } else {
            self.report
                .error(format!("frame {} event {event}: {message}", self.frame));
        }
    }

    fn warning(&mut self, event: u32, message: impl Into<String>) {
        let message = message.into();
        if event == 0 {
            self.report
                .warning(format!("frame {}: {message}", self.frame));
        } else {
            self.report
                .warning(format!("frame {} event {event}: {message}", self.frame));
        }
    }

    fn run(&mut self, boundary: Option<u32>) {
        let Some(frame_data) = self.capture.frames.get(&self.frame) else {
            self.error(0, "frame is missing from the capture");
            return;
        };
        let limit = match boundary {
            Some(event) => {
                if event as usize > frame_data.commands.len() {
                    self.error(
                        0,
                        format!(
                            "replay boundary event {event} is outside {} commands",
                            frame_data.commands.len()
                        ),
                    );
                    return;
                }
                event as usize
            }
            None => frame_data.commands.len(),
        };
        for (index, command) in frame_data.commands.iter().take(limit).enumerate() {
            let event = index as u32 + 1;
            self.validate_command(event, command);
        }
        if limit == frame_data.commands.len() && self.encoder != Encoder::None {
            self.error(
                limit as u32,
                "command encoder is not ended before the command buffer finishes",
            );
        }
        if limit == frame_data.commands.len() && self.suspended_render.is_some() {
            self.error(
                limit as u32,
                "suspended render pass is not resumed before the command buffer finishes",
            );
        }
    }

    fn enter(&mut self, event: u32, encoder: Encoder, label: &str) {
        if self.encoder != Encoder::None {
            self.error(
                event,
                format!("{label} encoder begins while another encoder is active"),
            );
        }
        self.encoder = encoder;
        self.render = RenderState::default();
        self.render_pass = None;
        self.render_suspends = false;
        self.compute = ComputeState::default();
        self.machine_learning = MachineLearningState::default();
        self.threadgroup_lengths.clear();
    }

    fn require_resumed(&mut self, event: u32) {
        if self.suspended_render.take().is_some() {
            self.error(
                event,
                "suspended render pass was not resumed before the next encoder",
            );
        }
    }

    fn require_encoder(&mut self, event: u32, expected: Encoder, command: &str) -> bool {
        if self.encoder == expected {
            true
        } else {
            self.error(
                event,
                format!("{command} is not valid inside the current command encoder"),
            );
            false
        }
    }

    fn require_copy_encoder(&mut self, event: u32, command: &str) -> bool {
        if matches!(self.encoder, Encoder::Blit | Encoder::Compute) {
            true
        } else {
            self.error(
                event,
                format!("{command} is not valid inside the current command encoder"),
            );
            false
        }
    }

    fn texture(&self, id: ObjectId) -> Option<&md::TextureDesc> {
        match self
            .capture
            .resources
            .get(&id)
            .map(|entry| &entry.resource.kind)
        {
            Some(md::ResourceKind::Texture(desc)) => Some(desc),
            _ => None,
        }
    }

    fn buffer_length(&self, id: ObjectId) -> Option<u64> {
        match self
            .capture
            .resources
            .get(&id)
            .map(|entry| &entry.resource.kind)
        {
            Some(md::ResourceKind::Buffer(desc)) => Some(desc.length),
            _ => None,
        }
    }

    fn resource_kind(&self, id: ObjectId) -> Option<&md::ResourceKind> {
        self.capture
            .resources
            .get(&id)
            .map(|entry| &entry.resource.kind)
    }

    fn tensor_desc(&self, id: ObjectId) -> Option<&md::TensorDesc> {
        match self.resource_kind(id) {
            Some(md::ResourceKind::Tensor(desc)) => Some(desc),
            _ => None,
        }
    }

    fn validate_dispatch_network(&mut self, event: u32, heap: ObjectId) {
        let Some(pipeline_id) = self.machine_learning.pipeline else {
            self.error(
                event,
                "dispatch-network has no machine learning pipeline bound",
            );
            return;
        };
        let Some(pipeline) = self
            .capture
            .machine_learning_pipelines
            .get(&pipeline_id)
            .cloned()
        else {
            self.error(
                event,
                format!(
                    "machine learning pipeline {} does not exist",
                    pipeline_id.raw()
                ),
            );
            return;
        };
        let Some(table_id) = self.machine_learning.argument_table else {
            self.error(
                event,
                "dispatch-network has no machine learning argument table bound",
            );
            return;
        };
        let Some(table_desc) = self.capture.argument_tables.get(&table_id).copied() else {
            self.error(
                event,
                format!("argument table {} does not exist", table_id.raw()),
            );
            return;
        };
        match self.resource_kind(heap).cloned() {
            Some(md::ResourceKind::Heap(desc)) => {
                if desc.heap_type != 1 {
                    self.error(
                        event,
                        format!(
                            "machine learning intermediates heap {} has type {}, expected a placement heap",
                            heap.raw(),
                            desc.heap_type
                        ),
                    );
                }
                if desc.size < pipeline.intermediates_heap_size {
                    self.error(
                        event,
                        format!(
                            "machine learning intermediates heap {} is {} bytes but pipeline {} requires {} bytes",
                            heap.raw(),
                            desc.size,
                            pipeline_id.raw(),
                            pipeline.intermediates_heap_size
                        ),
                    );
                }
            }
            _ => self.error(
                event,
                format!(
                    "machine learning intermediates resource {} is not a heap",
                    heap.raw()
                ),
            ),
        }
        for input in &pipeline.input_dimensions {
            if input.buffer_index >= table_desc.max_buffer_bind_count {
                self.error(
                    event,
                    format!(
                        "machine learning pipeline {} input dimensions target buffer index {} beyond the {} slots of argument table {}",
                        pipeline_id.raw(),
                        input.buffer_index,
                        table_desc.max_buffer_bind_count,
                        table_id.raw()
                    ),
                );
            }
        }
        let state = self
            .argument_states
            .get(&table_id)
            .cloned()
            .unwrap_or_default();
        for binding in &pipeline.bindings {
            if binding.binding_type != md::BINDING_TYPE_TENSOR {
                continue;
            }
            if binding.index >= table_desc.max_buffer_bind_count {
                self.error(
                    event,
                    format!(
                        "machine learning pipeline {} tensor binding {:?} targets buffer index {} beyond the {} slots of argument table {}",
                        pipeline_id.raw(),
                        binding.name,
                        binding.index,
                        table_desc.max_buffer_bind_count,
                        table_id.raw()
                    ),
                );
                continue;
            }
            let bound = state
                .buffers
                .iter()
                .find_map(|(slot, value)| (*slot == binding.index).then_some(value));
            let resource = match bound {
                Some(md::ArgumentBufferBinding::Resource { resource }) => *resource,
                _ => {
                    self.error(
                        event,
                        format!(
                            "machine learning pipeline {} tensor binding {:?} at buffer index {} has no tensor bound",
                            pipeline_id.raw(),
                            binding.name,
                            binding.index
                        ),
                    );
                    continue;
                }
            };
            let Some(tensor) = self.tensor_desc(resource).cloned() else {
                self.error(
                    event,
                    format!(
                        "machine learning pipeline {} tensor binding {:?} at buffer index {} binds resource {} which is not a tensor",
                        pipeline_id.raw(),
                        binding.name,
                        binding.index,
                        resource.raw()
                    ),
                );
                continue;
            };
            if let Some(data_type) = binding.tensor_data_type
                && tensor.data_type != data_type
            {
                self.error(
                    event,
                    format!(
                        "machine learning pipeline {} tensor binding {:?} expects data type {} but tensor {} has data type {}",
                        pipeline_id.raw(),
                        binding.name,
                        data_type,
                        resource.raw(),
                        tensor.data_type
                    ),
                );
            }
            if let Some(input) = pipeline
                .input_dimensions
                .iter()
                .find(|input| input.buffer_index == binding.index)
                && tensor.dimensions != input.dimensions
            {
                self.error(
                    event,
                    format!(
                        "machine learning pipeline {} input tensor {:?} at buffer index {} expects dimensions {:?} but tensor {} has {:?}",
                        pipeline_id.raw(),
                        binding.name,
                        binding.index,
                        input.dimensions,
                        resource.raw(),
                        tensor.dimensions
                    ),
                );
            }
        }
    }

    fn validate_buffer_offset(&mut self, event: u32, id: ObjectId, offset: u64, what: &str) {
        match self.buffer_length(id) {
            Some(length) if offset <= length => {}
            Some(length) => self.error(
                event,
                format!(
                    "{what} binds buffer {} at offset {offset} beyond its {length}-byte length",
                    id.raw()
                ),
            ),
            None => self.error(
                event,
                format!(
                    "{what} references resource {} which is not a buffer",
                    id.raw()
                ),
            ),
        }
    }

    fn validate_texture_id(&mut self, event: u32, id: ObjectId, what: &str) {
        if self.texture(id).is_none() {
            self.error(
                event,
                format!(
                    "{what} references resource {} which is not a texture",
                    id.raw()
                ),
            );
        }
    }

    fn validate_texture_like_id(&mut self, event: u32, id: ObjectId, what: &str) {
        if self.capture.texture_views.contains_key(&id) {
            return;
        }
        self.validate_texture_id(event, id, what);
    }

    fn validate_sampler_id(&mut self, event: u32, id: ObjectId, what: &str) {
        if !self.capture.samplers.contains_key(&id) {
            self.error(
                event,
                format!("{what} references missing sampler {}", id.raw()),
            );
        }
    }

    fn validate_bind_index(&mut self, event: u32, index: u32, max: u32, what: &str) {
        if index > max {
            self.error(
                event,
                format!("{what} slot {index} exceeds the Metal limit {max}"),
            );
        }
    }

    fn validate_inline_bytes(&mut self, event: u32, data: &[u8], what: &str) {
        if data.len() > MAX_INLINE_BYTES {
            self.error(
                event,
                format!(
                    "{what} passes {} bytes inline, exceeding the {MAX_INLINE_BYTES}-byte limit",
                    data.len()
                ),
            );
        }
    }

    fn attachment_extent(
        &mut self,
        event: u32,
        texture: md::TextureDesc,
        level: u32,
        slice: u32,
        depth_plane: u32,
        label: &str,
    ) -> Option<(u32, u32, u32)> {
        let mips = texture.mipmap_level_count.max(1);
        if level >= mips {
            self.error(
                event,
                format!(
                    "{label} attachment level {level} exceeds the {mips} mip levels of its texture"
                ),
            );
            return None;
        }
        let array = if texture.texture_type == layout::TEXTURE_TYPE_3D {
            1
        } else {
            texture.array_length.max(1)
        };
        if slice >= array {
            self.error(
                event,
                format!(
                    "{label} attachment slice {slice} exceeds the {array} layers of its texture"
                ),
            );
            return None;
        }
        let depth = if texture.texture_type == layout::TEXTURE_TYPE_3D {
            (texture.depth.max(1) >> level).max(1)
        } else {
            1
        };
        if depth_plane >= depth {
            self.error(
                event,
                format!(
                    "{label} attachment depth plane {depth_plane} exceeds the {depth} depth slices of its texture"
                ),
            );
            return None;
        }
        Some((
            (texture.width.max(1) >> level).max(1),
            (texture.height.max(1) >> level).max(1),
            depth,
        ))
    }

    fn validate_attachment(
        &mut self,
        event: u32,
        attachment: &md::RenderPassAttachment,
        label: &str,
        expected_sample_count: &mut Option<u32>,
        dimensions: &mut Vec<(u32, u32)>,
    ) {
        let Some(texture) = self.texture(attachment.texture).copied() else {
            self.error(
                event,
                format!(
                    "{label} attachment references resource {} which is not a texture",
                    attachment.texture.raw()
                ),
            );
            return;
        };
        let Some((width, height, depth)) = self.attachment_extent(
            event,
            texture,
            attachment.level,
            attachment.slice,
            attachment.depth_plane,
            label,
        ) else {
            return;
        };
        let sample_count = texture.sample_count.max(1);
        if let Some(expected) = *expected_sample_count {
            if expected != sample_count {
                self.error(
                    event,
                    format!(
                        "{label} attachment has {sample_count} samples but another attachment has {expected}"
                    ),
                );
            }
        } else {
            *expected_sample_count = Some(sample_count);
        }
        dimensions.push((width, height));
        if let Some(resolve) = attachment.resolve_texture {
            let Some(resolve_texture) = self.texture(resolve).copied() else {
                self.error(
                    event,
                    format!("{label} resolve texture {} is not a texture", resolve.raw()),
                );
                return;
            };
            if resolve_texture.sample_count.max(1) != 1 {
                self.error(
                    event,
                    format!(
                        "{label} resolve texture {} must have a sample count of 1",
                        resolve.raw()
                    ),
                );
            }
            if sample_count <= 1 {
                self.error(
                    event,
                    format!("{label} attachment has a resolve texture but is not multisampled"),
                );
            }
            if resolve_texture.pixel_format != texture.pixel_format {
                self.error(
                    event,
                    format!(
                        "{label} resolve texture {} format does not match its attachment",
                        resolve.raw()
                    ),
                );
            }
            if let Some((resolve_width, resolve_height, resolve_depth)) = self.attachment_extent(
                event,
                resolve_texture,
                attachment.resolve_level,
                attachment.resolve_slice,
                attachment.resolve_depth_plane,
                &format!("{label} resolve"),
            ) && ((resolve_width, resolve_height) != (width, height) || resolve_depth != depth)
            {
                self.error(
                    event,
                    format!(
                        "{label} resolve texture {} extent does not match its attachment",
                        resolve.raw()
                    ),
                );
            }
        }
    }

    fn validate_render_pass(&mut self, event: u32, desc: &md::RenderPassDesc) {
        if desc.color_attachments.iter().all(Option::is_none)
            && desc.depth_attachment.is_none()
            && desc.stencil_attachment.is_none()
        {
            self.error(event, "render pass has no attachments");
        }
        let mut sample_count = None;
        let mut format = None;
        let mut dimensions = Vec::new();
        for (index, attachment) in desc.color_attachments.iter().enumerate() {
            let Some(attachment) = attachment else {
                continue;
            };
            let label = format!("color attachment {index}");
            self.validate_attachment(
                event,
                attachment,
                &label,
                &mut sample_count,
                &mut dimensions,
            );
            if let Some(texture) = self.texture(attachment.texture).copied() {
                if let Some(previous) = format
                    && previous != texture.pixel_format
                {
                    self.warning(
                        event,
                        format!("{label} format differs from another attachment"),
                    );
                }
                format = Some(texture.pixel_format);
            }
        }
        if let Some(attachment) = &desc.depth_attachment {
            self.validate_attachment(
                event,
                attachment,
                "depth",
                &mut sample_count,
                &mut dimensions,
            );
        }
        if let Some(attachment) = &desc.stencil_attachment {
            self.validate_attachment(
                event,
                attachment,
                "stencil",
                &mut sample_count,
                &mut dimensions,
            );
        }
        if desc.default_raster_sample_count > 0
            && let Some(sample_count) = sample_count
            && desc.default_raster_sample_count != sample_count
        {
            self.error(
                event,
                format!(
                    "render pass default raster sample count {} does not match attachment sample count {sample_count}",
                    desc.default_raster_sample_count
                ),
            );
        }
        for (width, height) in dimensions {
            if desc.render_target_width > 0 && desc.render_target_width > width {
                self.error(
                    event,
                    format!(
                        "render target width {} exceeds attachment width {width}",
                        desc.render_target_width
                    ),
                );
            }
            if desc.render_target_height > 0 && desc.render_target_height > height {
                self.error(
                    event,
                    format!(
                        "render target height {} exceeds attachment height {height}",
                        desc.render_target_height
                    ),
                );
            }
        }
        if desc.render_target_array_length > 0
            && let Some(attachment) = desc
                .color_attachments
                .iter()
                .flatten()
                .next()
                .or(desc.depth_attachment.as_ref())
                .or(desc.stencil_attachment.as_ref())
            && let Some(texture) = self.texture(attachment.texture).copied()
        {
            let array = if texture.texture_type == layout::TEXTURE_TYPE_3D {
                1
            } else {
                texture.array_length.max(1)
            };
            if desc.render_target_array_length > array {
                self.error(
                    event,
                    format!(
                        "render target array length {} exceeds attachment array length {array}",
                        desc.render_target_array_length
                    ),
                );
            }
        }
        if let Some(buffer) = desc.visibility_result_buffer
            && self.buffer_length(buffer).is_none()
        {
            self.error(
                event,
                format!("visibility result buffer {} is not a buffer", buffer.raw()),
            );
        }
    }

    fn validate_render_pipeline_kind(&mut self, event: u32, pipeline: ObjectId, expected: &[&str]) {
        if let Some(desc) = self.capture.render_pipelines.get(&pipeline) {
            let kind = match desc {
                md::RenderPipelineDesc::Vertex(_) => "vertex",
                md::RenderPipelineDesc::Mesh(_) => "mesh",
                md::RenderPipelineDesc::Tile(_) => "tile",
            };
            if !expected.contains(&kind) {
                self.error(
                    event,
                    format!(
                        "render pipeline {} is a {kind} pipeline but the command requires {}",
                        pipeline.raw(),
                        expected.join(" or ")
                    ),
                );
            }
        }
    }

    fn validate_indirect_offset(&mut self, event: u32, id: ObjectId, offset: u64, what: &str) {
        if !offset.is_multiple_of(4) {
            self.error(
                event,
                format!("{what} offset {offset} is not a multiple of 4"),
            );
        }
        self.validate_buffer_offset(event, id, offset, what);
    }

    fn validate_command(&mut self, event: u32, command: &md::Command) {
        match command {
            md::Command::BeginRenderPass(desc) => {
                if desc.encoder_options
                    & !(md::RENDER_ENCODER_OPTION_SUSPENDING | md::RENDER_ENCODER_OPTION_RESUMING)
                    != 0
                {
                    self.error(
                        event,
                        format!(
                            "render encoder options 0x{:x} contain unknown flags",
                            desc.encoder_options
                        ),
                    );
                }
                if desc.resumes() {
                    match &self.suspended_render {
                        Some(previous) if !previous.same_pass(desc) => self.error(
                            event,
                            "resuming render pass does not match the suspended render pass",
                        ),
                        Some(_) => {}
                        None => {
                            self.error(event, "resuming render pass has no suspended render pass")
                        }
                    }
                    self.suspended_render = None;
                } else {
                    self.require_resumed(event);
                }
                self.enter(event, Encoder::Render, "render");
                self.validate_render_pass(event, desc);
                self.render.visibility_buffer = desc.visibility_result_buffer;
                self.encoder = Encoder::Render;
                self.render_pass = Some(desc.clone());
                self.render_suspends = desc.suspends();
            }
            md::Command::BeginCompute => {
                self.require_resumed(event);
                self.enter(event, Encoder::Compute, "compute");
                self.encoder = Encoder::Compute;
            }
            md::Command::BeginBlit => {
                self.require_resumed(event);
                self.enter(event, Encoder::Blit, "blit");
                self.encoder = Encoder::Blit;
            }
            md::Command::EndEncoding => {
                if self.encoder == Encoder::None {
                    self.error(event, "end-encoding has no active encoder");
                } else {
                    if self.encoder == Encoder::Render && self.render_suspends {
                        self.suspended_render = self.render_pass.take();
                    } else {
                        self.render_pass = None;
                    }
                    self.render_suspends = false;
                    self.encoder = Encoder::None;
                    self.render = RenderState::default();
                    self.compute = ComputeState::default();
                    self.machine_learning = MachineLearningState::default();
                    self.threadgroup_lengths.clear();
                }
            }
            md::Command::SetRenderPipelineState(pipeline) => {
                if self.require_encoder(event, Encoder::Render, "set-render-pipeline-state") {
                    if let Some(id) = pipeline {
                        if self.capture.render_pipelines.contains_key(id) {
                            self.render.pipeline = Some(*id);
                        } else {
                            self.error(
                                event,
                                format!("render pipeline {} does not exist", id.raw()),
                            );
                        }
                    } else {
                        self.error(event, "binds an uncaptured render pipeline");
                    }
                }
            }
            md::Command::SetComputePipelineState(pipeline) => {
                if self.require_encoder(event, Encoder::Compute, "set-compute-pipeline-state") {
                    if let Some(id) = pipeline {
                        if self.capture.compute_pipelines.contains_key(id) {
                            self.compute.pipeline = Some(*id);
                        } else {
                            self.error(
                                event,
                                format!("compute pipeline {} does not exist", id.raw()),
                            );
                        }
                    } else {
                        self.error(event, "binds an uncaptured compute pipeline");
                    }
                }
            }
            md::Command::SetVertexBuffer {
                index,
                resource,
                offset,
            } => {
                if self.require_encoder(event, Encoder::Render, "set-vertex-buffer") {
                    self.validate_bind_index(event, *index, MAX_BUFFER_INDEX, "vertex buffer");
                    if let Some(id) = resource {
                        self.validate_buffer_offset(event, *id, *offset, "vertex buffer");
                    }
                }
            }
            md::Command::SetFragmentBuffer {
                index,
                resource,
                offset,
            } => {
                if self.require_encoder(event, Encoder::Render, "set-fragment-buffer") {
                    self.validate_bind_index(event, *index, MAX_BUFFER_INDEX, "fragment buffer");
                    if let Some(id) = resource {
                        self.validate_buffer_offset(event, *id, *offset, "fragment buffer");
                    }
                }
            }
            md::Command::SetObjectBuffer {
                index,
                resource,
                offset,
            } => {
                if self.require_encoder(event, Encoder::Render, "set-object-buffer") {
                    self.validate_bind_index(event, *index, MAX_BUFFER_INDEX, "object buffer");
                    if let Some(id) = resource {
                        self.validate_buffer_offset(event, *id, *offset, "object buffer");
                    }
                }
            }
            md::Command::SetMeshBuffer {
                index,
                resource,
                offset,
            } => {
                if self.require_encoder(event, Encoder::Render, "set-mesh-buffer") {
                    self.validate_bind_index(event, *index, MAX_BUFFER_INDEX, "mesh buffer");
                    if let Some(id) = resource {
                        self.validate_buffer_offset(event, *id, *offset, "mesh buffer");
                    }
                }
            }
            md::Command::SetTileBuffer {
                index,
                resource,
                offset,
            } => {
                if self.require_encoder(event, Encoder::Render, "set-tile-buffer") {
                    self.validate_bind_index(event, *index, MAX_BUFFER_INDEX, "tile buffer");
                    if let Some(id) = resource {
                        self.validate_buffer_offset(event, *id, *offset, "tile buffer");
                    }
                }
            }
            md::Command::SetComputeBuffer {
                index,
                resource,
                offset,
            } => {
                if self.require_encoder(event, Encoder::Compute, "set-compute-buffer") {
                    self.validate_bind_index(event, *index, MAX_BUFFER_INDEX, "compute buffer");
                    if let Some(id) = resource {
                        self.validate_buffer_offset(event, *id, *offset, "compute buffer");
                    }
                }
            }
            md::Command::SetVertexBytes { index, data } => {
                if self.require_encoder(event, Encoder::Render, "set-vertex-bytes") {
                    self.validate_bind_index(event, *index, MAX_BUFFER_INDEX, "vertex bytes");
                    self.validate_inline_bytes(event, data, "set-vertex-bytes");
                }
            }
            md::Command::SetFragmentBytes { index, data } => {
                if self.require_encoder(event, Encoder::Render, "set-fragment-bytes") {
                    self.validate_bind_index(event, *index, MAX_BUFFER_INDEX, "fragment bytes");
                    self.validate_inline_bytes(event, data, "set-fragment-bytes");
                }
            }
            md::Command::SetObjectBytes { index, data } => {
                if self.require_encoder(event, Encoder::Render, "set-object-bytes") {
                    self.validate_bind_index(event, *index, MAX_BUFFER_INDEX, "object bytes");
                    self.validate_inline_bytes(event, data, "set-object-bytes");
                }
            }
            md::Command::SetMeshBytes { index, data } => {
                if self.require_encoder(event, Encoder::Render, "set-mesh-bytes") {
                    self.validate_bind_index(event, *index, MAX_BUFFER_INDEX, "mesh bytes");
                    self.validate_inline_bytes(event, data, "set-mesh-bytes");
                }
            }
            md::Command::SetTileBytes { index, data } => {
                if self.require_encoder(event, Encoder::Render, "set-tile-bytes") {
                    self.validate_bind_index(event, *index, MAX_BUFFER_INDEX, "tile bytes");
                    self.validate_inline_bytes(event, data, "set-tile-bytes");
                }
            }
            md::Command::SetComputeBytes { index, data } => {
                if self.require_encoder(event, Encoder::Compute, "set-compute-bytes") {
                    self.validate_bind_index(event, *index, MAX_BUFFER_INDEX, "compute bytes");
                    self.validate_inline_bytes(event, data, "set-compute-bytes");
                }
            }
            md::Command::SetVertexTexture { index, texture } => {
                if self.require_encoder(event, Encoder::Render, "set-vertex-texture") {
                    self.validate_bind_index(event, *index, MAX_TEXTURE_INDEX, "vertex texture");
                    if let Some(id) = texture {
                        self.validate_texture_id(event, *id, "vertex texture");
                    }
                }
            }
            md::Command::SetFragmentTexture { index, texture } => {
                if self.require_encoder(event, Encoder::Render, "set-fragment-texture") {
                    self.validate_bind_index(event, *index, MAX_TEXTURE_INDEX, "fragment texture");
                    if let Some(id) = texture {
                        self.validate_texture_id(event, *id, "fragment texture");
                    }
                }
            }
            md::Command::SetObjectTexture { index, texture } => {
                if self.require_encoder(event, Encoder::Render, "set-object-texture") {
                    self.validate_bind_index(event, *index, MAX_TEXTURE_INDEX, "object texture");
                    if let Some(id) = texture {
                        self.validate_texture_id(event, *id, "object texture");
                    }
                }
            }
            md::Command::SetMeshTexture { index, texture } => {
                if self.require_encoder(event, Encoder::Render, "set-mesh-texture") {
                    self.validate_bind_index(event, *index, MAX_TEXTURE_INDEX, "mesh texture");
                    if let Some(id) = texture {
                        self.validate_texture_id(event, *id, "mesh texture");
                    }
                }
            }
            md::Command::SetTileTexture { index, texture } => {
                if self.require_encoder(event, Encoder::Render, "set-tile-texture") {
                    self.validate_bind_index(event, *index, MAX_TEXTURE_INDEX, "tile texture");
                    if let Some(id) = texture {
                        self.validate_texture_id(event, *id, "tile texture");
                    }
                }
            }
            md::Command::SetComputeTexture { index, texture } => {
                if self.require_encoder(event, Encoder::Compute, "set-compute-texture") {
                    self.validate_bind_index(event, *index, MAX_TEXTURE_INDEX, "compute texture");
                    if let Some(id) = texture {
                        self.validate_texture_id(event, *id, "compute texture");
                    }
                }
            }
            md::Command::SetVertexSampler { index, sampler } => {
                if self.require_encoder(event, Encoder::Render, "set-vertex-sampler") {
                    self.validate_bind_index(event, *index, MAX_SAMPLER_INDEX, "vertex sampler");
                    if let Some(id) = sampler {
                        self.validate_sampler_id(event, *id, "vertex sampler");
                    }
                }
            }
            md::Command::SetFragmentSampler { index, sampler } => {
                if self.require_encoder(event, Encoder::Render, "set-fragment-sampler") {
                    self.validate_bind_index(event, *index, MAX_SAMPLER_INDEX, "fragment sampler");
                    if let Some(id) = sampler {
                        self.validate_sampler_id(event, *id, "fragment sampler");
                    }
                }
            }
            md::Command::SetObjectSampler { index, sampler } => {
                if self.require_encoder(event, Encoder::Render, "set-object-sampler") {
                    self.validate_bind_index(event, *index, MAX_SAMPLER_INDEX, "object sampler");
                    if let Some(id) = sampler {
                        self.validate_sampler_id(event, *id, "object sampler");
                    }
                }
            }
            md::Command::SetMeshSampler { index, sampler } => {
                if self.require_encoder(event, Encoder::Render, "set-mesh-sampler") {
                    self.validate_bind_index(event, *index, MAX_SAMPLER_INDEX, "mesh sampler");
                    if let Some(id) = sampler {
                        self.validate_sampler_id(event, *id, "mesh sampler");
                    }
                }
            }
            md::Command::SetTileSampler { index, sampler } => {
                if self.require_encoder(event, Encoder::Render, "set-tile-sampler") {
                    self.validate_bind_index(event, *index, MAX_SAMPLER_INDEX, "tile sampler");
                    if let Some(id) = sampler {
                        self.validate_sampler_id(event, *id, "tile sampler");
                    }
                }
            }
            md::Command::SetComputeSampler { index, sampler } => {
                if self.require_encoder(event, Encoder::Compute, "set-compute-sampler") {
                    self.validate_bind_index(event, *index, MAX_SAMPLER_INDEX, "compute sampler");
                    if let Some(id) = sampler {
                        self.validate_sampler_id(event, *id, "compute sampler");
                    }
                }
            }
            md::Command::SetViewport(_)
            | md::Command::SetScissorRect(_)
            | md::Command::SetBlendColor(_)
            | md::Command::SetCullMode(_)
            | md::Command::SetFrontFacingWinding(_)
            | md::Command::SetTriangleFillMode(_) => {
                let name = match command {
                    md::Command::SetViewport(_) => "set-viewport",
                    md::Command::SetScissorRect(_) => "set-scissor-rect",
                    md::Command::SetBlendColor(_) => "set-blend-color",
                    md::Command::SetCullMode(_) => "set-cull-mode",
                    md::Command::SetFrontFacingWinding(_) => "set-front-facing-winding",
                    _ => "set-triangle-fill-mode",
                };
                self.require_encoder(event, Encoder::Render, name);
            }
            md::Command::SetDepthStencilState(state) => {
                if self.require_encoder(event, Encoder::Render, "set-depth-stencil-state")
                    && let Some(id) = state
                    && !self.capture.depth_stencil_states.contains_key(id)
                {
                    self.error(
                        event,
                        format!("depth stencil state {} does not exist", id.raw()),
                    );
                }
            }
            md::Command::DrawPrimitives(_) => {
                if self.require_encoder(event, Encoder::Render, "draw-primitives") {
                    self.validate_draw_pipeline(event, &["vertex"], "draw-primitives");
                }
            }
            md::Command::DrawIndexedPrimitives(draw) => {
                if self.require_encoder(event, Encoder::Render, "draw-indexed-primitives") {
                    self.validate_draw_pipeline(event, &["vertex"], "draw-indexed-primitives");
                    if let Some(buffer) = draw.index_buffer {
                        self.validate_buffer_offset(
                            event,
                            buffer,
                            draw.index_buffer_offset,
                            "indexed draw",
                        );
                    } else {
                        self.error(event, "indexed draw has no index buffer");
                    }
                }
            }
            md::Command::DrawPatches(draw) => {
                if self.require_encoder(event, Encoder::Render, "draw-patches") {
                    self.validate_draw_pipeline(event, &["vertex"], "draw-patches");
                    if let Some(buffer) = draw.patch_index_buffer {
                        self.validate_buffer_offset(
                            event,
                            buffer,
                            draw.patch_index_buffer_offset,
                            "patch draw",
                        );
                    }
                    if draw.tessellation_factor_buffer != ObjectId::NONE {
                        self.validate_buffer_offset(
                            event,
                            draw.tessellation_factor_buffer,
                            draw.tessellation_factor_buffer_offset,
                            "tessellation factor buffer",
                        );
                    }
                }
            }
            md::Command::DrawIndexedPatches(draw) => {
                if self.require_encoder(event, Encoder::Render, "draw-indexed-patches") {
                    self.validate_draw_pipeline(event, &["vertex"], "draw-indexed-patches");
                    if let Some(buffer) = draw.patch_index_buffer {
                        self.validate_buffer_offset(
                            event,
                            buffer,
                            draw.patch_index_buffer_offset,
                            "indexed patch draw",
                        );
                    }
                    self.validate_buffer_offset(
                        event,
                        draw.control_point_index_buffer,
                        draw.control_point_index_buffer_offset,
                        "control point index buffer",
                    );
                    if draw.tessellation_factor_buffer != ObjectId::NONE {
                        self.validate_buffer_offset(
                            event,
                            draw.tessellation_factor_buffer,
                            draw.tessellation_factor_buffer_offset,
                            "tessellation factor buffer",
                        );
                    }
                }
            }
            md::Command::DrawPrimitivesIndirect {
                indirect_buffer,
                indirect_buffer_offset,
                ..
            } => {
                if self.require_encoder(event, Encoder::Render, "draw-primitives-indirect") {
                    self.validate_draw_pipeline(event, &["vertex"], "draw-primitives-indirect");
                    self.validate_indirect_offset(
                        event,
                        *indirect_buffer,
                        *indirect_buffer_offset,
                        "indirect draw",
                    );
                }
            }
            md::Command::DrawIndexedPrimitivesIndirect {
                index_buffer,
                index_buffer_offset,
                indirect_buffer,
                indirect_buffer_offset,
                ..
            } => {
                if self.require_encoder(event, Encoder::Render, "draw-indexed-primitives-indirect")
                {
                    self.validate_draw_pipeline(
                        event,
                        &["vertex"],
                        "draw-indexed-primitives-indirect",
                    );
                    match index_buffer {
                        Some(buffer) => self.validate_buffer_offset(
                            event,
                            *buffer,
                            *index_buffer_offset,
                            "indirect indexed draw",
                        ),
                        None => self.error(event, "indirect indexed draw has no index buffer"),
                    }
                    self.validate_indirect_offset(
                        event,
                        *indirect_buffer,
                        *indirect_buffer_offset,
                        "indirect indexed draw",
                    );
                }
            }
            md::Command::DrawMeshThreadgroups { .. } | md::Command::DrawMeshThreads { .. } => {
                if self.require_encoder(event, Encoder::Render, "draw-mesh") {
                    self.validate_draw_pipeline(event, &["mesh"], "draw-mesh");
                }
            }
            md::Command::DrawMeshThreadgroupsIndirect {
                indirect_buffer,
                indirect_buffer_offset,
                ..
            } => {
                if self.require_encoder(event, Encoder::Render, "draw-mesh-threadgroups-indirect") {
                    self.validate_draw_pipeline(
                        event,
                        &["mesh"],
                        "draw-mesh-threadgroups-indirect",
                    );
                    self.validate_indirect_offset(
                        event,
                        *indirect_buffer,
                        *indirect_buffer_offset,
                        "indirect mesh draw",
                    );
                }
            }
            md::Command::DispatchThreadsPerTile { .. } => {
                if self.require_encoder(event, Encoder::Render, "dispatch-threads-per-tile") {
                    self.validate_draw_pipeline(event, &["tile"], "dispatch-threads-per-tile");
                }
            }
            md::Command::DispatchThreadgroups { .. } | md::Command::DispatchThreads { .. } => {
                if self.require_encoder(event, Encoder::Compute, "dispatch") {
                    self.validate_compute_pipeline(event);
                }
            }
            md::Command::DispatchThreadgroupsIndirect {
                indirect_buffer,
                indirect_buffer_offset,
                ..
            } => {
                if self.require_encoder(event, Encoder::Compute, "dispatch-threadgroups-indirect") {
                    self.validate_compute_pipeline(event);
                    self.validate_indirect_offset(
                        event,
                        *indirect_buffer,
                        *indirect_buffer_offset,
                        "indirect dispatch",
                    );
                }
            }
            md::Command::DispatchThreadsIndirect {
                indirect_buffer,
                indirect_buffer_offset,
            } => {
                if self.require_encoder(event, Encoder::Compute, "dispatch-threads-indirect") {
                    self.validate_compute_pipeline(event);
                    self.validate_indirect_offset(
                        event,
                        *indirect_buffer,
                        *indirect_buffer_offset,
                        "indirect dispatch",
                    );
                }
            }
            md::Command::ExecuteIndirect { buffer, range } => {
                if self.encoder != Encoder::Render && self.encoder != Encoder::Compute {
                    self.error(
                        event,
                        "execute-indirect is not valid inside the current command encoder",
                    );
                }
                match self.resource_kind(*buffer) {
                    Some(md::ResourceKind::IndirectCommandBuffer(desc)) => match range {
                        md::IndirectRange::Range { location, length } => {
                            if location
                                .checked_add(*length)
                                .is_none_or(|end| end > desc.max_command_count)
                            {
                                self.error(
                                    event,
                                    format!(
                                        "indirect command range {location}+{length} exceeds the {} commands of buffer {}",
                                        desc.max_command_count,
                                        buffer.raw()
                                    ),
                                );
                            }
                        }
                        md::IndirectRange::Buffer { buffer, offset } => {
                            if offset.checked_add(8).is_none() {
                                self.error(event, "indirect command range offset overflows");
                            }
                            if !offset.is_multiple_of(8) {
                                self.error(
                                    event,
                                    format!("indirect command range offset {offset} is not a multiple of 8"),
                                );
                            }
                            self.validate_buffer_offset(
                                event,
                                *buffer,
                                *offset,
                                "indirect command range",
                            );
                        }
                    },
                    _ => self.error(
                        event,
                        format!(
                            "execute-indirect buffer {} is not an indirect command buffer",
                            buffer.raw()
                        ),
                    ),
                }
            }
            md::Command::CopyBufferToBuffer {
                source,
                source_offset,
                destination,
                destination_offset,
                size,
            } => {
                if self.require_copy_encoder(event, "copy-buffer") {
                    let source_length = self.buffer_length(*source);
                    let destination_length = self.buffer_length(*destination);
                    match source_length {
                        Some(length) if source_offset.saturating_add(*size) > length => self.error(
                            event,
                            format!(
                                "buffer copy exceeds source buffer {} length {length}",
                                source.raw()
                            ),
                        ),
                        None => self.error(
                            event,
                            format!("copy source {} is not a buffer", source.raw()),
                        ),
                        _ => {}
                    }
                    match destination_length {
                        Some(length) if destination_offset.saturating_add(*size) > length => self
                            .error(
                                event,
                                format!(
                                    "buffer copy exceeds destination buffer {} length {length}",
                                    destination.raw()
                                ),
                            ),
                        None => self.error(
                            event,
                            format!("copy destination {} is not a buffer", destination.raw()),
                        ),
                        _ => {}
                    }
                }
            }
            md::Command::FillBuffer {
                buffer,
                location,
                length,
                ..
            } => {
                if self.require_copy_encoder(event, "fill-buffer") {
                    match self.buffer_length(*buffer) {
                        Some(buffer_length) if location.saturating_add(*length) > buffer_length => {
                            self.error(
                                event,
                                format!(
                                    "buffer fill exceeds buffer {} length {buffer_length}",
                                    buffer.raw()
                                ),
                            );
                        }
                        None => self.error(
                            event,
                            format!("fill buffer {} is not a buffer", buffer.raw()),
                        ),
                        _ => {}
                    }
                }
            }
            md::Command::CopyTextureToTexture {
                source,
                destination,
                ..
            } => {
                if self.require_copy_encoder(event, "copy-texture-to-texture") {
                    if self.texture(*source).is_none() {
                        self.error(
                            event,
                            format!("copy source {} is not a texture", source.raw()),
                        );
                    }
                    if self.texture(*destination).is_none() {
                        self.error(
                            event,
                            format!("copy destination {} is not a texture", destination.raw()),
                        );
                    }
                }
            }
            md::Command::CopyTextureToBuffer {
                source,
                destination,
                ..
            } => {
                if self.require_copy_encoder(event, "copy-texture-to-buffer") {
                    if self.texture(*source).is_none() {
                        self.error(
                            event,
                            format!("copy source {} is not a texture", source.raw()),
                        );
                    }
                    if self.buffer_length(*destination).is_none() {
                        self.error(
                            event,
                            format!("copy destination {} is not a buffer", destination.raw()),
                        );
                    }
                }
            }
            md::Command::CopyBufferToTexture {
                source,
                destination,
                ..
            } => {
                if self.require_copy_encoder(event, "copy-buffer-to-texture") {
                    if self.buffer_length(*source).is_none() {
                        self.error(
                            event,
                            format!("copy source {} is not a buffer", source.raw()),
                        );
                    }
                    if self.texture(*destination).is_none() {
                        self.error(
                            event,
                            format!("copy destination {} is not a texture", destination.raw()),
                        );
                    }
                }
            }
            md::Command::CopyTextureWhole {
                source,
                destination,
            } => {
                if self.require_copy_encoder(event, "copy-texture") {
                    if self.texture(*source).is_none() {
                        self.error(
                            event,
                            format!("copy source {} is not a texture", source.raw()),
                        );
                    }
                    if self.texture(*destination).is_none() {
                        self.error(
                            event,
                            format!("copy destination {} is not a texture", destination.raw()),
                        );
                    }
                }
            }
            md::Command::CopyTextureSlices {
                source,
                destination,
                ..
            } => {
                if self.require_copy_encoder(event, "copy-texture-slices") {
                    if self.texture(*source).is_none() {
                        self.error(
                            event,
                            format!("copy source {} is not a texture", source.raw()),
                        );
                    }
                    if self.texture(*destination).is_none() {
                        self.error(
                            event,
                            format!("copy destination {} is not a texture", destination.raw()),
                        );
                    }
                }
            }
            md::Command::GenerateMipmaps { texture } => {
                if self.require_copy_encoder(event, "generate-mipmaps")
                    && self.texture(*texture).is_none()
                {
                    self.error(
                        event,
                        format!("mipmap texture {} is not a texture", texture.raw()),
                    );
                }
            }
            md::Command::BeginAccelerationStructure => {
                self.require_resumed(event);
                self.enter(event, Encoder::Acceleration, "acceleration structure");
                self.encoder = Encoder::Acceleration;
            }
            md::Command::BeginMachineLearning => {
                self.require_resumed(event);
                self.enter(event, Encoder::MachineLearning, "machine learning");
                self.encoder = Encoder::MachineLearning;
            }
            md::Command::SetMachineLearningPipelineState(pipeline) => {
                if self.require_encoder(
                    event,
                    Encoder::MachineLearning,
                    "set-machine-learning-pipeline-state",
                ) {
                    if let Some(id) = pipeline {
                        if self.capture.machine_learning_pipelines.contains_key(id) {
                            self.machine_learning.pipeline = Some(*id);
                        } else {
                            self.error(
                                event,
                                format!("machine learning pipeline {} does not exist", id.raw()),
                            );
                        }
                    } else {
                        self.error(event, "binds an uncaptured machine learning pipeline");
                    }
                }
            }
            md::Command::SetMachineLearningArgumentTable(table) => {
                if self.require_encoder(
                    event,
                    Encoder::MachineLearning,
                    "set-machine-learning-argument-table",
                ) {
                    match table {
                        Some(id) if self.capture.argument_tables.contains_key(id) => {
                            self.machine_learning.argument_table = Some(*id);
                        }
                        Some(id) => {
                            self.error(event, format!("argument table {} does not exist", id.raw()))
                        }
                        None => {
                            self.error(event, "binds an uncaptured machine learning argument table")
                        }
                    }
                }
            }
            md::Command::DispatchNetwork { intermediates_heap } => {
                if self.require_encoder(event, Encoder::MachineLearning, "dispatch-network") {
                    self.validate_dispatch_network(event, *intermediates_heap);
                }
            }
            md::Command::CopyTensor {
                source,
                source_origin,
                source_dimensions,
                destination,
                destination_origin,
                destination_dimensions,
            } => {
                if self.require_encoder(event, Encoder::Compute, "copy-tensor") {
                    let valid = |id: ObjectId,
                                 origin: &[u64],
                                 dimensions: &[u64],
                                 what: &str,
                                 validator: &mut Self|
                     -> Option<md::TensorDesc> {
                        let Some(desc) = validator.tensor_desc(id).cloned() else {
                            validator.error(event, format!("{what} {} is not a tensor", id.raw()));
                            return None;
                        };
                        if !desc.contains_slice(origin, dimensions) {
                            validator
                                .error(event, format!("{what} slice exceeds tensor {}", id.raw()));
                            return None;
                        }
                        Some(desc)
                    };
                    let Some(source_desc) = valid(
                        *source,
                        source_origin,
                        source_dimensions,
                        "copy tensor source",
                        self,
                    ) else {
                        return;
                    };
                    let Some(destination_desc) = valid(
                        *destination,
                        destination_origin,
                        destination_dimensions,
                        "copy tensor destination",
                        self,
                    ) else {
                        return;
                    };
                    if source_desc.data_type != destination_desc.data_type {
                        self.error(
                            event,
                            format!(
                                "copy tensor data types {} and {} differ",
                                source_desc.data_type, destination_desc.data_type
                            ),
                        );
                    }
                    let source_elements = md::TensorDesc::slice_elements(source_dimensions);
                    let destination_elements =
                        md::TensorDesc::slice_elements(destination_dimensions);
                    if source_elements.is_none()
                        || destination_elements.is_none()
                        || source_elements != destination_elements
                    {
                        self.error(
                            event,
                            format!(
                                "copy tensor elements {:?} do not match destination elements {:?}",
                                source_elements, destination_elements
                            ),
                        );
                    }
                }
            }
            md::Command::BuildAccelerationStructure {
                destination,
                scratch_buffer,
                scratch_offset,
                ..
            } => {
                if !matches!(self.encoder, Encoder::Acceleration | Encoder::Compute) {
                    self.error(
                        event,
                        "build-acceleration-structure is not valid inside the current command encoder",
                    );
                }
                if !matches!(
                    self.resource_kind(*destination),
                    Some(md::ResourceKind::AccelerationStructure(_))
                ) {
                    self.error(
                        event,
                        format!(
                            "build target {} is not an acceleration structure",
                            destination.raw()
                        ),
                    );
                }
                self.validate_buffer_offset(
                    event,
                    *scratch_buffer,
                    *scratch_offset,
                    "acceleration build scratch buffer",
                );
            }
            md::Command::RefitAccelerationStructure {
                source,
                destination,
                scratch_buffer,
                scratch_offset,
                ..
            } => {
                if !matches!(self.encoder, Encoder::Acceleration | Encoder::Compute) {
                    self.error(
                        event,
                        "refit-acceleration-structure is not valid inside the current command encoder",
                    );
                }
                if !matches!(
                    self.resource_kind(*source),
                    Some(md::ResourceKind::AccelerationStructure(_))
                ) {
                    self.error(
                        event,
                        format!(
                            "refit source {} is not an acceleration structure",
                            source.raw()
                        ),
                    );
                }
                if let Some(destination) = destination
                    && !matches!(
                        self.resource_kind(*destination),
                        Some(md::ResourceKind::AccelerationStructure(_))
                    )
                {
                    self.error(
                        event,
                        format!(
                            "refit destination {} is not an acceleration structure",
                            destination.raw()
                        ),
                    );
                }
                if let Some(scratch_buffer) = scratch_buffer {
                    self.validate_buffer_offset(
                        event,
                        *scratch_buffer,
                        *scratch_offset,
                        "acceleration refit scratch buffer",
                    );
                }
            }
            md::Command::CopyAccelerationStructure {
                source,
                destination,
            }
            | md::Command::CopyAndCompactAccelerationStructure {
                source,
                destination,
            } => {
                if !matches!(self.encoder, Encoder::Acceleration | Encoder::Compute) {
                    self.error(
                        event,
                        "acceleration structure copy is not valid inside the current command encoder",
                    );
                }
                for (label, id) in [("copy source", *source), ("copy destination", *destination)] {
                    if !matches!(
                        self.resource_kind(id),
                        Some(md::ResourceKind::AccelerationStructure(_))
                    ) {
                        self.error(
                            event,
                            format!("{label} {} is not an acceleration structure", id.raw()),
                        );
                    }
                }
            }
            md::Command::WriteCompactedAccelerationStructureSize {
                acceleration_structure,
                buffer,
                offset,
                ..
            } => {
                if !matches!(self.encoder, Encoder::Acceleration | Encoder::Compute) {
                    self.error(
                        event,
                        "write-compacted-acceleration-structure-size is not valid inside the current command encoder",
                    );
                }
                if !matches!(
                    self.resource_kind(*acceleration_structure),
                    Some(md::ResourceKind::AccelerationStructure(_))
                ) {
                    self.error(
                        event,
                        format!(
                            "compacted size source {} is not an acceleration structure",
                            acceleration_structure.raw()
                        ),
                    );
                }
                self.validate_buffer_offset(event, *buffer, *offset, "compacted size buffer");
            }
            md::Command::SetThreadgroupMemoryLength { length, index } => {
                if self.require_encoder(event, Encoder::Compute, "set-threadgroup-memory-length") {
                    self.threadgroup_lengths.insert(*index, *length);
                }
            }
            md::Command::SetRenderThreadgroupMemoryLength {
                length,
                offset,
                index,
            } => {
                if self.require_encoder(event, Encoder::Render, "set-render-threadgroup-memory") {
                    self.threadgroup_lengths
                        .insert(*index, offset.saturating_add(*length));
                }
            }
            md::Command::SetObjectThreadgroupMemoryLength { length, index } => {
                if self.require_encoder(event, Encoder::Render, "set-object-threadgroup-memory") {
                    self.threadgroup_lengths.insert(*index, *length);
                }
            }
            md::Command::SetTessellationFactorScale(_) => {
                self.require_encoder(event, Encoder::Render, "set-tessellation-factor-scale");
            }
            md::Command::SetVisibilityResultMode { mode, offset } => {
                if self.require_encoder(event, Encoder::Render, "set-visibility-result-mode") {
                    if *mode > 2 {
                        self.error(event, format!("visibility result mode {mode} is invalid"));
                    }
                    if !offset.is_multiple_of(8) {
                        self.error(
                            event,
                            format!("visibility result offset {offset} is not a multiple of 8"),
                        );
                    }
                    if *mode != 0 {
                        if let Some(buffer) = self.render.visibility_buffer {
                            match self.buffer_length(buffer) {
                                Some(length) if offset.saturating_add(8) > length => self.error(
                                    event,
                                    format!(
                                        "visibility result offset {offset} exceeds buffer {} length {length}",
                                        buffer.raw()
                                    ),
                                ),
                                None => self.error(
                                    event,
                                    format!("visibility result buffer {} is not a buffer", buffer.raw()),
                                ),
                                _ => {}
                            }
                        } else {
                            self.error(
                                event,
                                "visibility result mode is enabled without a visibility result buffer",
                            );
                        }
                    }
                }
            }
            md::Command::SetRenderAccelerationStructure {
                stage,
                index,
                acceleration_structure,
            } => {
                if self.require_encoder(event, Encoder::Render, "set-render-acceleration-structure")
                {
                    if !md::is_render_binding_stage(*stage) {
                        self.error(event, format!("render binding stage {stage} is invalid"));
                    }
                    self.validate_bind_index(
                        event,
                        *index,
                        MAX_BUFFER_INDEX,
                        "acceleration structure",
                    );
                    if let Some(id) = acceleration_structure
                        && !matches!(
                            self.resource_kind(*id),
                            Some(md::ResourceKind::AccelerationStructure(_))
                        )
                    {
                        self.error(
                            event,
                            format!("resource {} is not an acceleration structure", id.raw()),
                        );
                    }
                }
            }
            md::Command::SetComputeAccelerationStructure {
                index,
                acceleration_structure,
            } => {
                if self.require_encoder(
                    event,
                    Encoder::Compute,
                    "set-compute-acceleration-structure",
                ) {
                    self.validate_bind_index(
                        event,
                        *index,
                        MAX_BUFFER_INDEX,
                        "acceleration structure",
                    );
                    if let Some(id) = acceleration_structure
                        && !matches!(
                            self.resource_kind(*id),
                            Some(md::ResourceKind::AccelerationStructure(_))
                        )
                    {
                        self.error(
                            event,
                            format!("resource {} is not an acceleration structure", id.raw()),
                        );
                    }
                }
            }
            md::Command::SetRenderVisibleFunctionTable {
                stage,
                index,
                table,
            } => {
                if self.require_encoder(event, Encoder::Render, "set-render-visible-function-table")
                {
                    if !md::is_render_binding_stage(*stage) {
                        self.error(event, format!("render binding stage {stage} is invalid"));
                    }
                    self.validate_bind_index(
                        event,
                        *index,
                        MAX_BUFFER_INDEX,
                        "visible function table",
                    );
                    if let Some(id) = table
                        && !matches!(
                            self.resource_kind(*id),
                            Some(md::ResourceKind::VisibleFunctionTable(_))
                        )
                    {
                        self.error(
                            event,
                            format!("resource {} is not a visible function table", id.raw()),
                        );
                    }
                }
            }
            md::Command::SetRenderIntersectionFunctionTable {
                stage,
                index,
                table,
            } => {
                if self.require_encoder(
                    event,
                    Encoder::Render,
                    "set-render-intersection-function-table",
                ) {
                    if !md::is_render_binding_stage(*stage) {
                        self.error(event, format!("render binding stage {stage} is invalid"));
                    }
                    self.validate_bind_index(
                        event,
                        *index,
                        MAX_BUFFER_INDEX,
                        "intersection function table",
                    );
                    if let Some(id) = table
                        && !matches!(
                            self.resource_kind(*id),
                            Some(md::ResourceKind::IntersectionFunctionTable(_))
                        )
                    {
                        self.error(
                            event,
                            format!(
                                "resource {} is not an intersection function table",
                                id.raw()
                            ),
                        );
                    }
                }
            }
            md::Command::SetComputeVisibleFunctionTable { index, table } => {
                if self.require_encoder(
                    event,
                    Encoder::Compute,
                    "set-compute-visible-function-table",
                ) {
                    self.validate_bind_index(
                        event,
                        *index,
                        MAX_BUFFER_INDEX,
                        "visible function table",
                    );
                    if let Some(id) = table
                        && !matches!(
                            self.resource_kind(*id),
                            Some(md::ResourceKind::VisibleFunctionTable(_))
                        )
                    {
                        self.error(
                            event,
                            format!("resource {} is not a visible function table", id.raw()),
                        );
                    }
                }
            }
            md::Command::SetComputeIntersectionFunctionTable { index, table } => {
                if self.require_encoder(
                    event,
                    Encoder::Compute,
                    "set-compute-intersection-function-table",
                ) {
                    self.validate_bind_index(
                        event,
                        *index,
                        MAX_BUFFER_INDEX,
                        "intersection function table",
                    );
                    if let Some(id) = table
                        && !matches!(
                            self.resource_kind(*id),
                            Some(md::ResourceKind::IntersectionFunctionTable(_))
                        )
                    {
                        self.error(
                            event,
                            format!(
                                "resource {} is not an intersection function table",
                                id.raw()
                            ),
                        );
                    }
                }
            }
            md::Command::SetRenderArgumentTable { stages, table } => {
                if *stages == 0 || *stages & !0x1f != 0 {
                    self.error(
                        event,
                        format!("render argument table stages mask 0x{stages:x} is invalid"),
                    );
                }
                if !self.capture.argument_tables.contains_key(table) {
                    self.error(
                        event,
                        format!("argument table {} does not exist", table.raw()),
                    );
                }
            }
            md::Command::SetComputeArgumentTable(table) => {
                if let Some(table) = table
                    && !self.capture.argument_tables.contains_key(table)
                {
                    self.error(
                        event,
                        format!("argument table {} does not exist", table.raw()),
                    );
                }
            }
            md::Command::SetArgumentTableState { table, state } => {
                let Some(desc) = self.capture.argument_tables.get(table) else {
                    self.error(
                        event,
                        format!("argument table {} does not exist", table.raw()),
                    );
                    return;
                };
                for (index, binding) in &state.buffers {
                    if *index >= desc.max_buffer_bind_count {
                        self.error(
                            event,
                            format!(
                                "argument table {} buffer slot {index} exceeds {} slots",
                                table.raw(),
                                desc.max_buffer_bind_count
                            ),
                        );
                    }
                    match binding {
                        md::ArgumentBufferBinding::Cleared => {}
                        md::ArgumentBufferBinding::Resource { resource } => match self
                            .resource_kind(*resource)
                        {
                            Some(md::ResourceKind::Buffer(desc)) => {
                                if desc.length == 0 {
                                    self.error(
                                        event,
                                        format!(
                                            "argument table binds empty buffer {}",
                                            resource.raw()
                                        ),
                                    );
                                }
                            }
                            Some(md::ResourceKind::AccelerationStructure(_))
                            | Some(md::ResourceKind::IndirectCommandBuffer(_))
                            | Some(md::ResourceKind::VisibleFunctionTable(_))
                            | Some(md::ResourceKind::IntersectionFunctionTable(_))
                            | Some(md::ResourceKind::Tensor(_)) => {}
                            _ => self.error(
                                event,
                                format!(
                                    "argument table binds resource {} that cannot occupy a buffer slot",
                                    resource.raw()
                                ),
                            ),
                        },
                        md::ArgumentBufferBinding::Address { buffer, .. } => {
                            if !matches!(
                                self.resource_kind(*buffer),
                                Some(md::ResourceKind::Buffer(_))
                            ) {
                                self.error(
                                    event,
                                    format!(
                                        "argument table binds resource {} that is not a buffer",
                                        buffer.raw()
                                    ),
                                );
                            }
                        }
                    }
                }
                for (index, texture) in &state.textures {
                    if *index >= desc.max_texture_bind_count {
                        self.error(
                            event,
                            format!(
                                "argument table {} texture slot {index} exceeds {} slots",
                                table.raw(),
                                desc.max_texture_bind_count
                            ),
                        );
                    }
                    if let Some(id) = texture {
                        self.validate_texture_like_id(event, *id, "argument table texture");
                    }
                }
                for (index, sampler) in &state.samplers {
                    if *index >= desc.max_sampler_state_bind_count {
                        self.error(
                            event,
                            format!(
                                "argument table {} sampler slot {index} exceeds {} slots",
                                table.raw(),
                                desc.max_sampler_state_bind_count
                            ),
                        );
                    }
                    if let Some(id) = sampler {
                        self.validate_sampler_id(event, *id, "argument table sampler");
                    }
                }
                self.argument_states.insert(*table, state.clone());
            }
            md::Command::SetColorAttachmentMap(mapping) => {
                if self.require_encoder(event, Encoder::Render, "set-color-attachment-map")
                    && let Some(mapping) = mapping
                {
                    if mapping
                        .physical
                        .iter()
                        .any(|value| *value as usize >= md::MAX_COLOR_ATTACHMENTS)
                    {
                        self.error(
                            event,
                            format!(
                                "color attachment map exceeds {} attachments",
                                md::MAX_COLOR_ATTACHMENTS
                            ),
                        );
                    }
                    if self
                        .render_pass
                        .as_ref()
                        .is_some_and(|pass| !pass.support_color_attachment_mapping)
                    {
                        self.error(
                            event,
                            "color attachment map requires a render pass with supportColorAttachmentMapping",
                        );
                    }
                }
            }
            md::Command::SetColorStoreAction { action, index } => {
                if self.require_encoder(event, Encoder::Render, "set-color-store-action") {
                    if *action > 5 {
                        self.error(event, format!("color store action {action} is invalid"));
                    }
                    if *index as usize >= md::MAX_COLOR_ATTACHMENTS {
                        self.error(
                            event,
                            format!(
                                "color store action index {index} exceeds {} attachments",
                                md::MAX_COLOR_ATTACHMENTS
                            ),
                        );
                    }
                }
            }
            md::Command::SetDepthStoreAction(action)
            | md::Command::SetStencilStoreAction(action) => {
                if self.require_encoder(event, Encoder::Render, "set-store-action") && *action > 5 {
                    self.error(
                        event,
                        format!("depth or stencil store action {action} is invalid"),
                    );
                }
            }
            md::Command::MemoryBarrier(barrier) => {
                if barrier.resources.is_empty() {
                    if !md::barrier_scope_valid(barrier.scope) {
                        self.error(
                            event,
                            format!("memory barrier scope {:#x} is invalid", barrier.scope),
                        );
                    }
                } else {
                    if barrier.scope != 0 {
                        self.error(
                            event,
                            format!("resource memory barrier carries scope {:#x}", barrier.scope),
                        );
                    }
                    for resource in &barrier.resources {
                        match self.resource_kind(*resource) {
                            Some(md::ResourceKind::Buffer(_) | md::ResourceKind::Texture(_)) => {}
                            _ => self.error(
                                event,
                                format!(
                                    "memory barrier resource {} is not a buffer or texture",
                                    resource.raw()
                                ),
                            ),
                        }
                    }
                }
                match self.encoder {
                    Encoder::Render => {
                        if !md::render_stages_valid(barrier.after_stages)
                            || !md::render_stages_valid(barrier.before_stages)
                        {
                            self.error(
                                event,
                                format!(
                                    "memory barrier stages 0x{:x}->0x{:x} are invalid",
                                    barrier.after_stages, barrier.before_stages
                                ),
                            );
                        }
                    }
                    Encoder::Compute => {
                        if barrier.after_stages != 0 || barrier.before_stages != 0 {
                            self.error(
                                event,
                                "compute memory barrier must not carry render stages",
                            );
                        }
                    }
                    _ => self.error(
                        event,
                        "memory barrier is not valid outside a render or compute encoder",
                    ),
                }
            }
            md::Command::UpdateFence { fence, stages }
            | md::Command::WaitForFence { fence, stages } => {
                if !matches!(self.resource_kind(*fence), Some(md::ResourceKind::Fence)) {
                    self.error(
                        event,
                        format!("fence {} is not a fence resource", fence.raw()),
                    );
                }
                match (self.encoder, stages) {
                    (Encoder::Render, Some(stages)) if md::render_stages_valid(*stages) => {}
                    (Encoder::Render, _) => self.error(
                        event,
                        "render encoder fence command requires valid render stages",
                    ),
                    (Encoder::Compute | Encoder::Blit, None) => {}
                    (Encoder::Compute | Encoder::Blit, Some(_)) => self.error(
                        event,
                        "compute or blit fence command must not carry render stages",
                    ),
                    _ => self.error(
                        event,
                        "fence command is not valid outside a command encoder",
                    ),
                }
            }
            md::Command::SignalEvent { event: id, .. }
            | md::Command::WaitEvent { event: id, .. } => {
                if self.encoder != Encoder::None {
                    self.error(
                        event,
                        "command buffer event command is not valid inside an encoder",
                    );
                }
                if !matches!(self.resource_kind(*id), Some(md::ResourceKind::Event(_))) {
                    self.error(
                        event,
                        format!("event {} is not an event resource", id.raw()),
                    );
                }
            }
            md::Command::Barrier(barrier) => {
                if self.encoder == Encoder::None {
                    self.error(event, "barrier is not valid outside a command encoder");
                }
                if barrier.kind > md::BARRIER_ENCODER {
                    self.error(event, format!("barrier kind {} is invalid", barrier.kind));
                }
                if barrier.visibility & !0x3 != 0 {
                    self.error(
                        event,
                        format!(
                            "barrier visibility options 0x{:x} are invalid",
                            barrier.visibility
                        ),
                    );
                }
                if !md::barrier_stages_valid(barrier.after_stages)
                    || !md::barrier_stages_valid(barrier.before_stages)
                {
                    self.error(
                        event,
                        format!(
                            "barrier stages 0x{:x}->0x{:x} are invalid",
                            barrier.after_stages, barrier.before_stages
                        ),
                    );
                }
            }
            md::Command::SetDepthBias { .. }
            | md::Command::SetDepthClipMode(_)
            | md::Command::SetStencilReferenceValue(_)
            | md::Command::SetStencilFrontBackReferenceValue { .. } => {
                self.require_encoder(event, Encoder::Render, "render state command");
            }
            md::Command::PushDebugGroup { .. } | md::Command::PopDebugGroup => {}
        }
    }

    fn validate_draw_pipeline(&mut self, event: u32, expected: &[&str], command: &str) {
        match self.render.pipeline {
            Some(pipeline) => {
                if self.capture.render_pipelines.contains_key(&pipeline) {
                    self.validate_render_pipeline_kind(event, pipeline, expected);
                } else {
                    self.error(
                        event,
                        format!("{command} uses missing render pipeline {}", pipeline.raw()),
                    );
                }
            }
            None => self.error(event, format!("{command} has no render pipeline bound")),
        }
    }

    fn validate_compute_pipeline(&mut self, event: u32) {
        match self.compute.pipeline {
            Some(pipeline) => {
                if !self.capture.compute_pipelines.contains_key(&pipeline) {
                    self.error(
                        event,
                        format!("dispatch uses missing compute pipeline {}", pipeline.raw()),
                    );
                }
            }
            None => self.error(event, "dispatch has no compute pipeline bound"),
        }
    }
}
