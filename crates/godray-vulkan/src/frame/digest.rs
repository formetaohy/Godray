use std::collections::{BTreeMap, BTreeSet};

use godray_core::ObjectId;
use godray_model::vulkan::{Content, ContentStage, Object};

use crate::frame::capture::Capture;
use crate::frame::graph::{DrawCall, EventAttachment, EventKind, Frame, ResourceEdge};

pub use crate::frame::diff::{
    ContentDigest, ContentDivergence, ContentSegment, ContentSlot, Difference, EventDigest,
    EventDivergence, EventMove, EventPresence, FieldDifference, FrameDigest, Limits,
    ResourceDigest, ResourceDivergence, ResourceKey,
};

fn strip_timing(label: &str) -> &str {
    let Some(index) = label.rfind(" at ") else {
        return label;
    };
    let Some(number) = label[index + 4..].strip_suffix(" ns") else {
        return label;
    };
    if number.parse::<f64>().is_ok() {
        &label[..index]
    } else {
        label
    }
}

struct Builder<'a> {
    capture: &'a Capture,
    frame: u32,
    catalog: crate::frame::diff::Catalog,
    operation_index: BTreeMap<u64, usize>,
    states: BTreeMap<usize, String>,
    referenced: BTreeSet<ObjectId>,
}

pub fn build(capture: &Capture, frame: &Frame) -> FrameDigest {
    let mut operation_index = BTreeMap::new();
    for (index, operation) in capture.frame_ops_for(frame.frame).enumerate() {
        operation_index.insert(operation.sequence(), index);
    }
    let entries = capture
        .objects
        .iter()
        .map(|entry| {
            (
                entry.id,
                entry.object.kind().name().to_owned(),
                entry.name.clone(),
            )
        })
        .collect();
    let mut builder = Builder {
        capture,
        frame: frame.frame,
        catalog: crate::frame::diff::Catalog::build(entries, capture.presented_image(frame.frame)),
        operation_index,
        states: BTreeMap::new(),
        referenced: BTreeSet::new(),
    };
    let events = frame
        .events
        .iter()
        .map(|event| builder.event(event))
        .collect();
    let resources = builder
        .catalog
        .ids()
        .into_iter()
        .map(|id| builder.resource(id))
        .collect();
    FrameDigest {
        frame: frame.frame,
        events,
        resources,
        operations: builder.operation_index.len(),
    }
}

impl Builder<'_> {
    fn reproducible_label(&self, event: &crate::frame::graph::Event) -> String {
        match event.kind {
            EventKind::Acquire | EventKind::Present => {
                let resources = event
                    .edges
                    .iter()
                    .map(|edge| self.catalog.label(edge.resource))
                    .collect::<Vec<_>>()
                    .join(",");
                format!("{} {resources}", event.kind.name())
            }
            EventKind::Query => self.catalog.canonical(strip_timing(&event.label)),
            _ => self.catalog.canonical(&event.label),
        }
    }
    fn event(&mut self, event: &crate::frame::graph::Event) -> EventDigest {
        self.referenced.extend(event.targets.iter().copied());
        if let Some(depth) = event.depth_target {
            self.referenced.insert(depth);
        }
        for edge in event.all_edges() {
            self.referenced.insert(edge.resource);
        }
        for point in event.all_syncs() {
            self.referenced.insert(point.resource);
        }
        for attachment in &event.attachments {
            self.referenced.insert(attachment.image);
            self.referenced.insert(attachment.view);
        }
        if let Some(pipeline) = event.pipeline {
            self.referenced.insert(pipeline);
        }
        let mut fields = BTreeMap::new();
        let mut insert = |name: &str, value: String| {
            fields.insert(name.to_owned(), value);
        };
        insert("kind", event.kind.name().to_owned());
        insert("depth", event.depth.to_string());
        insert("queue", event.queue.to_string());
        insert(
            "operation",
            self.operation_index
                .get(&event.submission)
                .map(usize::to_string)
                .unwrap_or_else(|| "none".to_owned()),
        );
        insert("label", self.reproducible_label(event));
        insert("renderArea", format!("{:?}", event.render_area));
        insert("viewMask", event.view_mask.to_string());
        insert("layerCount", event.layer_count.to_string());
        insert("inSecondary", event.in_secondary.to_string());
        insert("commandEnd", event.command_end.to_string());
        insert(
            "pipeline",
            event
                .pipeline
                .map(|pipeline| self.catalog.label(pipeline))
                .unwrap_or_else(|| "none".to_owned()),
        );
        insert(
            "targets",
            event
                .targets
                .iter()
                .map(|target| self.catalog.label(*target))
                .collect::<Vec<_>>()
                .join(","),
        );
        insert(
            "depthTarget",
            event
                .depth_target
                .map(|target| self.catalog.label(target))
                .unwrap_or_else(|| "none".to_owned()),
        );
        if let Some(draw) = event.draw.as_ref() {
            insert("draw", self.draw(draw));
        }
        for (index, attachment) in event.attachments.iter().enumerate() {
            insert(
                &format!("attachments[{index}]"),
                self.attachment(attachment),
            );
        }
        for (index, edge) in event.edges.iter().enumerate() {
            insert(&format!("edges[{index}]"), self.edge(edge));
        }
        for (index, edge) in event.close_edges.iter().enumerate() {
            insert(&format!("closeEdges[{index}]"), self.edge(edge));
        }
        for (index, point) in event.syncs.iter().enumerate() {
            insert(&format!("syncs[{index}]"), self.sync(point));
        }
        for (index, point) in event.close_syncs.iter().enumerate() {
            insert(&format!("closeSyncs[{index}]"), self.sync(point));
        }
        let descriptors = event.descriptors(self.capture);
        for binding in &descriptors {
            if let Some(resource) = binding.resource {
                self.referenced.insert(resource);
            }
            if let Some(secondary) = binding.secondary {
                self.referenced.insert(secondary);
            }
        }
        for (index, binding) in descriptors.iter().enumerate() {
            let resource = binding
                .resource
                .map(|resource| self.catalog.label(resource))
                .unwrap_or_else(|| "none".to_owned());
            let secondary = binding
                .secondary
                .map(|secondary| self.catalog.label(secondary))
                .unwrap_or_else(|| "none".to_owned());
            insert(
                &format!("descriptors[{index}]"),
                format!(
                    "slot={} binding={} array={} resource={resource} secondary={secondary} offset={} size={:?}",
                    binding.slot,
                    binding.binding,
                    binding.array_index,
                    binding.offset,
                    binding.size
                ),
            );
        }
        if let Some(query) = &event.query {
            insert(
                "query",
                format!(
                    "pool={} query={} kind={:?} phase={:?}",
                    self.catalog.label(query.pool),
                    query.query,
                    query.kind,
                    query.phase
                ),
            );
        }
        if let Some(state) = &event.state {
            let pointer = std::sync::Arc::as_ptr(state) as *const () as usize;
            if !self.states.contains_key(&pointer) {
                let text = self.catalog.canonical(&format!("{state:#?}"));
                self.states.insert(pointer, text);
            }
            if let Some(text) = self.states.get(&pointer) {
                insert("state", text.clone());
            }
        }
        EventDigest {
            id: event.id.raw(),
            label: event.label.clone(),
            fields: fields.into_iter().collect(),
        }
    }

    fn draw(&self, draw: &DrawCall) -> String {
        match draw {
            DrawCall::Vertices {
                vertex_count,
                instance_count,
                first_vertex,
                first_instance,
            } => format!(
                "vertices(vertexCount={vertex_count} instanceCount={instance_count} firstVertex={first_vertex} firstInstance={first_instance})"
            ),
            DrawCall::Indexed {
                index_count,
                instance_count,
                first_index,
                vertex_offset,
                first_instance,
            } => format!(
                "indexed(indexCount={index_count} instanceCount={instance_count} firstIndex={first_index} vertexOffset={vertex_offset} firstInstance={first_instance})"
            ),
            DrawCall::Indirect {
                buffer,
                offset,
                draw_count,
                stride,
                indexed,
            } => format!(
                "indirect(buffer={} offset={offset} drawCount={draw_count} stride={stride} indexed={indexed})",
                self.catalog.label(*buffer)
            ),
            DrawCall::IndirectCount {
                buffer,
                offset,
                count_buffer,
                count_offset,
                max_draw_count,
                stride,
                indexed,
            } => format!(
                "indirectCount(buffer={} offset={offset} countBuffer={} countOffset={count_offset} maxDrawCount={max_draw_count} stride={stride} indexed={indexed})",
                self.catalog.label(*buffer),
                self.catalog.label(*count_buffer)
            ),
            DrawCall::Bytes {
                instance_count,
                first_instance,
                counter,
                counter_offset,
                counter_value_offset,
                vertex_stride,
            } => format!(
                "bytes(instanceCount={instance_count} firstInstance={first_instance} counter={} counterOffset={counter_offset} counterValueOffset={counter_value_offset} vertexStride={vertex_stride})",
                self.catalog.label(*counter)
            ),
            DrawCall::Multi {
                segments,
                instances,
                first_instance,
                indexed,
            } => format!(
                "multi(draws={} instances={instances} firstInstance={first_instance} indexed={indexed} segments={})",
                segments.len(),
                segments
                    .iter()
                    .map(|segment| format!(
                        "{}:{}:{}",
                        segment.first, segment.count, segment.vertex_offset
                    ))
                    .collect::<Vec<_>>()
                    .join(",")
            ),
            DrawCall::MeshTasks { group_count } => {
                format!("meshTasks(groups={group_count:?})")
            }
            DrawCall::MeshTasksNv {
                task_count,
                first_task,
            } => format!("meshTasksNv(tasks={task_count} firstTask={first_task})"),
            DrawCall::MeshTasksIndirect {
                buffer,
                offset,
                draw_count,
                stride,
            } => format!(
                "meshTasksIndirect(buffer={} offset={offset} drawCount={draw_count} stride={stride})",
                self.catalog.label(*buffer)
            ),
            DrawCall::MeshTasksIndirectCount {
                buffer,
                offset,
                count_buffer,
                count_offset,
                max_draw_count,
                stride,
            } => format!(
                "meshTasksIndirectCount(buffer={} offset={offset} countBuffer={} countOffset={count_offset} maxDrawCount={max_draw_count} stride={stride})",
                self.catalog.label(*buffer),
                self.catalog.label(*count_buffer)
            ),
            DrawCall::Cluster { group_count } => {
                format!("cluster(groups={group_count:?})")
            }
            DrawCall::ClusterIndirect { buffer, offset } => format!(
                "clusterIndirect(buffer={} offset={offset})",
                self.catalog.label(*buffer)
            ),
            DrawCall::Generated {
                sequences,
                action,
                invocation: _,
            } => {
                format!("generated(sequences={sequences} action={})", action.name())
            }
        }
    }

    fn attachment(&self, attachment: &EventAttachment) -> String {
        format!(
            "index={} color={:?} view={} image={} resolve={} resolveMode={:?} format={:?} usage={} layout={} initial={} final={} load={} store={} stencilLoad={} stencilStore={} clear={:?}",
            attachment.index,
            attachment.color_index,
            self.catalog.label(attachment.view),
            self.catalog.label(attachment.image),
            attachment
                .resolve
                .map(|resolve| self.catalog.label(resolve))
                .unwrap_or_else(|| "none".to_owned()),
            attachment.resolve_mode,
            attachment.format,
            attachment.usage.name(),
            attachment.layout,
            attachment.initial_layout,
            attachment.final_layout,
            attachment.load_op,
            attachment.store_op,
            attachment.stencil_load_op,
            attachment.stencil_store_op,
            attachment.clear
        )
    }

    fn edge(&self, edge: &ResourceEdge) -> String {
        format!(
            "resource={} access={} span={}",
            self.catalog.label(edge.resource),
            edge.access.name(),
            edge.span.describe()
        )
    }

    fn sync(&self, point: &crate::frame::graph::SyncPoint) -> String {
        let transition = match point.transition {
            Some(transition) => format!("{}>{}", transition.previous, transition.next),
            None => "none".to_owned(),
        };
        format!(
            "resource={} span={} transition={transition}",
            self.catalog.label(point.resource),
            point.span.describe()
        )
    }

    fn resource(&mut self, id: ObjectId) -> ResourceDigest {
        let mut fields = BTreeMap::new();
        let Some(entry) = self.capture.objects.get(id) else {
            return ResourceDigest {
                id,
                key: self.catalog.key(id).cloned().unwrap_or(ResourceKey {
                    kind: "buffer".to_owned(),
                    name: String::new(),
                    occurrence: 0,
                    presented: false,
                }),
                fields: vec![("missing".to_owned(), "true".to_owned())],
                content: Vec::new(),
            };
        };
        fields.insert("kind".to_owned(), entry.object.kind().name().to_owned());
        fields.insert("name".to_owned(), entry.name.clone());
        fields.insert("destroyed".to_owned(), entry.destroyed.to_string());
        match &entry.object {
            Object::Shader(shader) => {
                let mut bytes = Vec::with_capacity(shader.code.len() * 4);
                for word in &shader.code {
                    bytes.extend_from_slice(&word.to_le_bytes());
                }
                fields.insert("code.words".to_owned(), shader.code.len().to_string());
                fields.insert(
                    "code.hash".to_owned(),
                    format!("{:016x}", crate::frame::diff::hash(&bytes)),
                );
            }
            Object::ShaderObject(shader) => {
                fields.insert("code.bytes".to_owned(), shader.code.len().to_string());
                fields.insert(
                    "code.hash".to_owned(),
                    format!("{:016x}", crate::frame::diff::hash(&shader.code)),
                );
                let mut rest = shader.clone();
                rest.code.clear();
                fields.insert(
                    "object".to_owned(),
                    self.catalog.canonical(&format!("{rest:#?}")),
                );
            }
            object => {
                fields.insert(
                    "object".to_owned(),
                    self.catalog.canonical(&format!("{object:#?}")),
                );
            }
        }
        let layouts = if self.referenced.contains(&id) {
            self.capture.image_layouts(id)
        } else {
            &[]
        };
        if !layouts.is_empty() {
            fields.insert(
                "layouts".to_owned(),
                layouts
                    .iter()
                    .map(|range| format!("{range:?}"))
                    .collect::<Vec<_>>()
                    .join(";"),
            );
        }
        if let Some(linear) = self
            .capture
            .linear_image(id)
            .filter(|_| self.referenced.contains(&id))
        {
            fields.insert(
                "linear".to_owned(),
                self.catalog.canonical(&format!("{linear:?}")),
            );
        }
        let content = self.content(id);
        ResourceDigest {
            id,
            key: self
                .catalog
                .key(id)
                .cloned()
                .expect("godray catalog covers every captured object"),
            fields: fields.into_iter().collect(),
            content,
        }
    }

    fn content(&self, id: ObjectId) -> Vec<ContentDigest> {
        let Some(content) = self.capture.resource_content(self.frame, id) else {
            return Vec::new();
        };
        let mut digests = Vec::new();
        for (stage, snapshot) in [
            (ContentStage::Start, content.start.as_ref()),
            (ContentStage::End, content.at(ContentStage::End)),
        ] {
            let Some(snapshot) = snapshot else {
                continue;
            };
            let mut segments = Vec::new();
            match &snapshot.content {
                Content::Buffer { data, .. } => segments.push(ContentSegment {
                    slot: ContentSlot::Buffer,
                    bytes: data.len() as u64,
                    hash: crate::frame::diff::hash(data),
                }),
                Content::Image { layers, .. } => {
                    for layer in layers {
                        segments.push(ContentSegment {
                            slot: ContentSlot::Image {
                                aspect: layer.aspect,
                                mip_level: layer.mip_level,
                                array_layer: layer.array_layer,
                                sample: layer.sample,
                            },
                            bytes: layer.data.len() as u64,
                            hash: crate::frame::diff::hash(&layer.data),
                        });
                    }
                }
                Content::Memory { ranges, .. } => {
                    for range in ranges {
                        segments.push(ContentSegment {
                            slot: ContentSlot::Memory {
                                offset: range.offset,
                            },
                            bytes: range.data.len() as u64,
                            hash: crate::frame::diff::hash(&range.data),
                        });
                    }
                }
                Content::Alias { .. } => {
                    unreachable!("content aliases resolve to their source before digesting")
                }
                Content::Sparse { .. } => {
                    unreachable!("sparse content materializes before digesting")
                }
            }
            digests.push(ContentDigest { stage, segments });
        }
        digests
    }
}

pub fn compare(
    left: &FrameDigest,
    right: &FrameDigest,
    left_capture: &Capture,
    right_capture: &Capture,
    limits: Limits,
) -> Difference {
    crate::frame::diff::compare(left, right, left_capture, right_capture, limits)
}

impl crate::frame::diff::ContentSource for Capture {
    fn segment_bytes(
        &self,
        resource: ObjectId,
        frame: u32,
        stage: ContentStage,
        slot: ContentSlot,
    ) -> Option<crate::frame::diff::ContentData<'_>> {
        segment_bytes(self, resource, frame, stage, slot)
            .map(crate::frame::diff::ContentData::Borrowed)
    }

    fn segment_image(
        &self,
        resource: ObjectId,
        frame: u32,
        stage: ContentStage,
        slot: ContentSlot,
    ) -> Option<crate::frame::diff::ImageShape> {
        let snapshot = self.resource_content(frame, resource)?.at(stage)?;
        let Content::Image {
            format,
            extent,
            layers,
            ..
        } = &snapshot.content
        else {
            return None;
        };
        let ContentSlot::Image {
            aspect,
            mip_level,
            array_layer,
            sample,
        } = slot
        else {
            return None;
        };
        let layer = layers.iter().find(|layer| {
            layer.aspect == aspect
                && layer.mip_level == mip_level
                && layer.array_layer == array_layer
                && layer.sample == sample
        })?;
        Some(crate::frame::diff::ImageShape {
            format: *format,
            aspect,
            extent: format.level_extent(*extent, mip_level),
            row_pitch: layer.row_pitch,
        })
    }
}

fn segment_bytes(
    capture: &Capture,
    resource: ObjectId,
    frame: u32,
    stage: ContentStage,
    slot: ContentSlot,
) -> Option<&[u8]> {
    let snapshot = capture.resource_content(frame, resource)?.at(stage)?;
    match (&snapshot.content, slot) {
        (Content::Buffer { data, .. }, ContentSlot::Buffer) => Some(data),
        (
            Content::Image { layers, .. },
            ContentSlot::Image {
                aspect,
                mip_level,
                array_layer,
                sample,
            },
        ) => layers
            .iter()
            .find(|layer| {
                layer.aspect == aspect
                    && layer.mip_level == mip_level
                    && layer.array_layer == array_layer
                    && layer.sample == sample
            })
            .map(|layer| layer.data.as_slice()),
        (Content::Memory { ranges, .. }, ContentSlot::Memory { offset }) => ranges
            .iter()
            .find(|range| range.offset == offset)
            .map(|range| range.data.as_slice()),
        _ => None,
    }
}
