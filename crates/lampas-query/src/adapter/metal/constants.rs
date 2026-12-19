use std::collections::{BTreeMap, BTreeSet};

use lampas_core::ObjectId;
use lampas_metal::file::Capture;
use lampas_model::ContentStage;
use lampas_model::metal as md;
use lampas_shader::reflect::ShaderStage;

use crate::adapter::Error;
use crate::constants::{ConstantBinding, ConstantKind, Constants};

#[derive(Clone, Default)]
struct MetalConstantState {
    render_pipeline: Option<ObjectId>,
    compute_pipeline: Option<ObjectId>,
    vertex_buffers: BTreeMap<u32, (Option<ObjectId>, u64)>,
    fragment_buffers: BTreeMap<u32, (Option<ObjectId>, u64)>,
    compute_buffers: BTreeMap<u32, (Option<ObjectId>, u64)>,
    object_buffers: BTreeMap<u32, (Option<ObjectId>, u64)>,
    mesh_buffers: BTreeMap<u32, (Option<ObjectId>, u64)>,
    tile_buffers: BTreeMap<u32, (Option<ObjectId>, u64)>,
    vertex_bytes: BTreeMap<u32, Vec<u8>>,
    fragment_bytes: BTreeMap<u32, Vec<u8>>,
    compute_bytes: BTreeMap<u32, Vec<u8>>,
    object_bytes: BTreeMap<u32, Vec<u8>>,
    mesh_bytes: BTreeMap<u32, Vec<u8>>,
    tile_bytes: BTreeMap<u32, Vec<u8>>,
    argument_states: BTreeMap<ObjectId, md::ArgumentTableState>,
    render_arguments: [Option<ObjectId>; 5],
    compute_argument: Option<ObjectId>,
}

impl MetalConstantState {
    fn apply(&mut self, command: &md::Command) {
        match command {
            md::Command::BeginRenderPass(_) => {
                self.render_pipeline = None;
                self.vertex_buffers.clear();
                self.fragment_buffers.clear();
                self.object_buffers.clear();
                self.mesh_buffers.clear();
                self.tile_buffers.clear();
                self.vertex_bytes.clear();
                self.fragment_bytes.clear();
                self.object_bytes.clear();
                self.mesh_bytes.clear();
                self.tile_bytes.clear();
                self.render_arguments = [None; 5];
            }
            md::Command::BeginCompute => {
                self.compute_pipeline = None;
                self.compute_buffers.clear();
                self.compute_bytes.clear();
                self.compute_argument = None;
            }
            md::Command::BeginBlit => {
                self.compute_argument = None;
            }
            md::Command::SetRenderPipelineState(pipeline) => self.render_pipeline = *pipeline,
            md::Command::SetComputePipelineState(pipeline) => self.compute_pipeline = *pipeline,
            md::Command::SetRenderArgumentTable { stages, table } => {
                for (bit, slot) in self.render_arguments.iter_mut().enumerate() {
                    if stages & (1 << bit) != 0 {
                        *slot = Some(*table);
                    }
                }
            }
            md::Command::SetComputeArgumentTable(table) => {
                self.compute_argument = *table;
            }
            md::Command::SetArgumentTableState { table, state } => {
                self.argument_states.insert(*table, state.clone());
            }
            md::Command::SetVertexBuffer {
                index,
                resource,
                offset,
            } => {
                self.vertex_buffers.insert(*index, (*resource, *offset));
            }
            md::Command::SetFragmentBuffer {
                index,
                resource,
                offset,
            } => {
                self.fragment_buffers.insert(*index, (*resource, *offset));
            }
            md::Command::SetComputeBuffer {
                index,
                resource,
                offset,
            } => {
                self.compute_buffers.insert(*index, (*resource, *offset));
            }
            md::Command::SetObjectBuffer {
                index,
                resource,
                offset,
            } => {
                self.object_buffers.insert(*index, (*resource, *offset));
            }
            md::Command::SetMeshBuffer {
                index,
                resource,
                offset,
            } => {
                self.mesh_buffers.insert(*index, (*resource, *offset));
            }
            md::Command::SetTileBuffer {
                index,
                resource,
                offset,
            } => {
                self.tile_buffers.insert(*index, (*resource, *offset));
            }
            md::Command::SetVertexBytes { index, data } => {
                self.vertex_bytes.insert(*index, data.clone());
            }
            md::Command::SetFragmentBytes { index, data } => {
                self.fragment_bytes.insert(*index, data.clone());
            }
            md::Command::SetComputeBytes { index, data } => {
                self.compute_bytes.insert(*index, data.clone());
            }
            md::Command::SetObjectBytes { index, data } => {
                self.object_bytes.insert(*index, data.clone());
            }
            md::Command::SetMeshBytes { index, data } => {
                self.mesh_bytes.insert(*index, data.clone());
            }
            md::Command::SetTileBytes { index, data } => {
                self.tile_bytes.insert(*index, data.clone());
            }
            _ => {}
        }
    }
}

fn is_draw_or_dispatch(command: &md::Command) -> bool {
    matches!(
        command,
        md::Command::DrawPrimitives(_)
            | md::Command::DrawIndexedPrimitives(_)
            | md::Command::DrawPatches(_)
            | md::Command::DrawIndexedPatches(_)
            | md::Command::DrawPrimitivesIndirect { .. }
            | md::Command::DrawIndexedPrimitivesIndirect { .. }
            | md::Command::DrawMeshThreadgroups { .. }
            | md::Command::DrawMeshThreads { .. }
            | md::Command::DrawMeshThreadgroupsIndirect { .. }
            | md::Command::DispatchThreadgroups { .. }
            | md::Command::DispatchThreads { .. }
            | md::Command::DispatchThreadgroupsIndirect { .. }
            | md::Command::DispatchThreadsIndirect { .. }
            | md::Command::DispatchThreadsPerTile { .. }
            | md::Command::ExecuteIndirect { .. }
    )
}

fn buffer_length(capture: &Capture, resource: ObjectId) -> Option<u64> {
    match &capture.resources.get(&resource)?.resource.kind {
        md::ResourceKind::Buffer(desc) => Some(desc.length),
        _ => None,
    }
}

fn written_before(capture: &Capture, frame: u32, event: u32) -> BTreeSet<ObjectId> {
    let query = super::query_frame(capture, frame);
    let mut written = BTreeSet::new();
    for candidate in &query.events {
        if candidate.id >= event {
            continue;
        }
        for access in &candidate.accesses {
            if access.access.is_write() {
                written.insert(access.resource);
            }
        }
    }
    written
}

struct StageBuffers<'a> {
    stage: ShaderStage,
    function: Option<ObjectId>,
    buffers: BTreeMap<u32, (Option<ObjectId>, u64)>,
    bytes: &'a BTreeMap<u32, Vec<u8>>,
}

pub fn constants_text(
    capture: &Capture,
    frame: u32,
    event: u32,
    stage_filter: Option<ShaderStage>,
) -> Result<String, Error> {
    let constants = constants_report(capture, frame, event, stage_filter)?;
    Ok(crate::constants::constants_text(&constants))
}

pub fn constants_text_with_dynamic(
    capture: &Capture,
    frame: u32,
    event: u32,
    stage_filter: Option<ShaderStage>,
    dynamic: Option<&lampas_shader::access_trace::DynamicAccess>,
) -> Result<String, Error> {
    let constants = constants_report_with_dynamic(capture, frame, event, stage_filter, dynamic)?;
    Ok(crate::constants::constants_text(&constants))
}

pub fn constants_report(
    capture: &Capture,
    frame: u32,
    event: u32,
    stage_filter: Option<ShaderStage>,
) -> Result<Constants, Error> {
    constants_report_with_dynamic(capture, frame, event, stage_filter, None)
}

pub fn constants_report_with_dynamic(
    capture: &Capture,
    frame: u32,
    event: u32,
    stage_filter: Option<ShaderStage>,
    dynamic: Option<&lampas_shader::access_trace::DynamicAccess>,
) -> Result<Constants, Error> {
    let entry = capture.frames.get(&frame).ok_or(Error::Metal(
        lampas_metal::file::Error::MissingFrame { frame },
    ))?;
    let command = entry
        .commands
        .get(event.saturating_sub(1) as usize)
        .filter(|_| event != 0)
        .ok_or_else(|| Error::MissingEvent {
            path: capture.path.clone(),
            event,
        })?;
    if !is_draw_or_dispatch(command) {
        return Err(Error::UnsupportedQuery(format!(
            "event {event} is not a draw or dispatch"
        )));
    }
    let mut state = MetalConstantState::default();
    for command in entry.commands.iter().take(event as usize - 1) {
        state.apply(command);
    }
    let compute = matches!(
        command,
        md::Command::DispatchThreadgroups { .. }
            | md::Command::DispatchThreads { .. }
            | md::Command::DispatchThreadgroupsIndirect { .. }
            | md::Command::DispatchThreadsIndirect { .. }
            | md::Command::DispatchThreadsPerTile { .. }
    ) && state.compute_pipeline.is_some()
        && state.render_pipeline.is_none();
    let written = written_before(capture, frame, event);
    let effective_buffers = |direct: &BTreeMap<u32, (Option<ObjectId>, u64)>,
                             table: Option<ObjectId>| {
        let mut buffers = direct.clone();
        if let Some(state) = table.and_then(|table| state.argument_states.get(&table)) {
            for (index, binding) in &state.buffers {
                let entry = match binding {
                    md::ArgumentBufferBinding::Cleared => (None, 0),
                    md::ArgumentBufferBinding::Resource { resource } => {
                        match capture
                            .resources
                            .get(resource)
                            .map(|entry| &entry.resource.kind)
                        {
                            Some(md::ResourceKind::Buffer(_)) => (Some(*resource), 0),
                            _ => (None, 0),
                        }
                    }
                    md::ArgumentBufferBinding::Address { buffer, offset, .. } => {
                        (Some(*buffer), *offset)
                    }
                };
                buffers.insert(*index, entry);
            }
        }
        buffers
    };
    let mut bindings = Vec::new();
    let mut stages: Vec<StageBuffers<'_>> = Vec::new();
    if compute {
        if let Some(pipeline) = state.compute_pipeline
            && let Some(desc) = capture.compute_pipelines.get(&pipeline)
        {
            stages.push(StageBuffers {
                stage: ShaderStage::Compute,
                function: Some(desc.function),
                buffers: effective_buffers(&state.compute_buffers, state.compute_argument),
                bytes: &state.compute_bytes,
            });
        }
    } else if let Some(pipeline) = state.render_pipeline
        && let Some(desc) = capture.render_pipelines.get(&pipeline)
    {
        match desc {
            md::RenderPipelineDesc::Vertex(desc) => {
                stages.push(StageBuffers {
                    stage: ShaderStage::Vertex,
                    function: Some(desc.vertex_function),
                    buffers: effective_buffers(&state.vertex_buffers, state.render_arguments[0]),
                    bytes: &state.vertex_bytes,
                });
                stages.push(StageBuffers {
                    stage: ShaderStage::Fragment,
                    function: desc.fragment_function,
                    buffers: effective_buffers(&state.fragment_buffers, state.render_arguments[1]),
                    bytes: &state.fragment_bytes,
                });
            }
            md::RenderPipelineDesc::Mesh(desc) => {
                stages.push(StageBuffers {
                    stage: ShaderStage::Object,
                    function: desc.object_function,
                    buffers: effective_buffers(&state.object_buffers, state.render_arguments[3]),
                    bytes: &state.object_bytes,
                });
                stages.push(StageBuffers {
                    stage: ShaderStage::Mesh,
                    function: desc.mesh_function,
                    buffers: effective_buffers(&state.mesh_buffers, state.render_arguments[4]),
                    bytes: &state.mesh_bytes,
                });
                stages.push(StageBuffers {
                    stage: ShaderStage::Fragment,
                    function: desc.fragment_function,
                    buffers: effective_buffers(&state.fragment_buffers, state.render_arguments[1]),
                    bytes: &state.fragment_bytes,
                });
            }
            md::RenderPipelineDesc::Tile(desc) => {
                stages.push(StageBuffers {
                    stage: ShaderStage::Tile,
                    function: Some(desc.tile_function),
                    buffers: effective_buffers(&state.tile_buffers, state.render_arguments[2]),
                    bytes: &state.tile_bytes,
                });
            }
        }
    }
    let mut resolved = Vec::new();
    let mut stage_access = BTreeMap::new();
    for StageBuffers {
        stage,
        function,
        buffers,
        bytes,
    } in stages
    {
        if stage_filter.is_some_and(|requested| requested != stage) {
            continue;
        }
        let Some(function_id) = function else {
            continue;
        };
        let Some(function) = capture.functions.get(&function_id) else {
            continue;
        };
        let Some(library) = capture.libraries.get(&function.library) else {
            continue;
        };
        stage_access.insert(
            stage.name().to_owned(),
            lampas_metal::access::function_access(library, function)
                .filter(|access| access.complete),
        );
        let reflection = match super::reflection::library_reflection(library, &function.name) {
            Ok(Some(reflection)) => reflection,
            Ok(None) => {
                bindings.push(ConstantBinding {
                    stage: stage.name().to_owned(),
                    kind: ConstantKind::ConstantBuffer,
                    set: None,
                    binding: None,
                    bank: None,
                    node: None,
                    name: String::new(),
                    resource: None,
                    offset: 0,
                    size: 0,
                    layout: None,
                    bytes: None,
                    issue: Some(format!(
                        "Metal library has no reflection for entry function {}",
                        function.name
                    )),
                    access: None,
                });
                continue;
            }
            Err(error) => {
                bindings.push(ConstantBinding {
                    stage: stage.name().to_owned(),
                    kind: ConstantKind::ConstantBuffer,
                    set: None,
                    binding: None,
                    bank: None,
                    node: None,
                    name: String::new(),
                    resource: None,
                    offset: 0,
                    size: 0,
                    layout: None,
                    bytes: None,
                    issue: Some(error),
                    access: None,
                });
                continue;
            }
        };
        for buffer in &reflection.constant_buffers {
            let layout = buffer.layout.clone();
            let index = buffer.register;
            if let Some((Some(resource), offset)) = buffers.get(&index).copied() {
                let requested = u64::from(layout.size());
                let limit = buffer_length(capture, resource).unwrap_or(0);
                let effective = if offset >= limit {
                    0
                } else {
                    offset.saturating_add(requested).min(limit) - offset
                };
                if effective > 0 {
                    resolved.push((bindings.len(), resource, offset, effective));
                }
                bindings.push(ConstantBinding {
                    stage: stage.name().to_owned(),
                    kind: ConstantKind::ConstantBuffer,
                    set: None,
                    binding: Some(index),
                    bank: None,
                    node: None,
                    name: buffer.name.clone(),
                    resource: Some(resource),
                    offset,
                    size: requested,
                    layout: Some(layout),
                    bytes: None,
                    issue: (effective < requested).then(|| {
                        format!(
                            "buffer {} holds {limit} bytes, shorter than the constant buffer",
                            resource.raw()
                        )
                    }),
                    access: None,
                });
            } else if let Some(data) = bytes.get(&index) {
                let requested = layout.size() as usize;
                let mut raw = data.clone();
                let issue = (raw.len() < requested).then(|| {
                    format!(
                        "inline constant bytes hold {} bytes, smaller than the {requested} byte layout",
                        raw.len()
                    )
                });
                raw.truncate(requested);
                bindings.push(ConstantBinding {
                    stage: stage.name().to_owned(),
                    kind: ConstantKind::Inline,
                    set: None,
                    binding: Some(index),
                    bank: None,
                    node: None,
                    name: buffer.name.clone(),
                    resource: None,
                    offset: 0,
                    size: u64::from(layout.size()),
                    layout: Some(layout),
                    bytes: Some(raw),
                    issue,
                    access: None,
                });
            } else {
                bindings.push(ConstantBinding {
                    stage: stage.name().to_owned(),
                    kind: ConstantKind::ConstantBuffer,
                    set: None,
                    binding: Some(index),
                    bank: None,
                    node: None,
                    name: buffer.name.clone(),
                    resource: None,
                    offset: 0,
                    size: u64::from(layout.size()),
                    layout: Some(layout),
                    bytes: None,
                    issue: Some("buffer slot is not bound".to_owned()),
                    access: None,
                });
            }
        }
    }
    for (binding_index, resource, offset, effective) in resolved {
        let data = if written.contains(&resource) {
            if event <= 1 {
                if bindings[binding_index].issue.is_none() {
                    bindings[binding_index].issue = Some(
                        "buffer was written before the event, so constants cannot read its value"
                            .to_owned(),
                    );
                }
                continue;
            }
            match lampas_metal::event_content(capture, frame, event - 1, resource, false) {
                Ok(data) => Some(data),
                Err(error) => {
                    if bindings[binding_index].issue.is_none() {
                        bindings[binding_index].issue =
                            Some(format!("buffer content replay failed: {error}"));
                    }
                    continue;
                }
            }
        } else {
            capture
                .content(frame, resource, ContentStage::Start)
                .map(Vec::from)
        };
        let Some(data) = data else {
            if bindings[binding_index].issue.is_none() {
                bindings[binding_index].issue =
                    Some("buffer content is unavailable in the capture".to_owned());
            }
            continue;
        };
        let start = usize::try_from(offset).unwrap_or(usize::MAX);
        let end = start.saturating_add(usize::try_from(effective).unwrap_or(usize::MAX));
        if let Some(bytes) = data.get(start..end) {
            bindings[binding_index].bytes = Some(bytes.to_vec());
        }
    }
    crate::adapter::shader_access::annotate_constants(
        &mut bindings,
        &stage_access,
        lampas_shader::access::BindingClass::Buffer,
    );
    let mut elements = Vec::new();
    if let Some(dynamic) = dynamic {
        let validated = super::access::validated_stages(dynamic);
        for binding in &mut bindings {
            if !matches!(binding.kind, ConstantKind::ConstantBuffer) {
                continue;
            }
            let Some(slot) = binding.binding else {
                continue;
            };
            let Some(shader_stage) = super::access::stage_by_name(&binding.stage) else {
                continue;
            };
            let Some(stage_access) = validated.iter().find(|entry| entry.stage == shader_stage)
            else {
                continue;
            };
            let role = stage_access.bindings.iter().find(|entry| {
                entry.binding.class == lampas_shader::access::BindingClass::Buffer
                    && entry.binding.binding.checked_add(entry.element) == Some(slot)
            });
            binding.access = Some(
                role.map(|entry| crate::BindingAccess::from_shader(entry.access))
                    .unwrap_or(crate::BindingAccess::Unused),
            );
        }
        for stage_access in validated {
            for entry in &stage_access.bindings {
                if entry.binding.class != lampas_shader::access::BindingClass::Buffer {
                    continue;
                }
                elements.push(crate::constants::ConstantElementAccess {
                    stage: stage_access.stage.name().to_owned(),
                    set: entry.binding.space,
                    binding: entry.binding.binding,
                    element: entry.element,
                    access: crate::BindingAccess::from_shader(entry.access),
                });
            }
        }
    }
    Ok(Constants {
        frame,
        event,
        bindings,
        elements,
    })
}
