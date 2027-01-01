use std::collections::BTreeMap;

use godray_core::ObjectId;
use godray_direct3d::Error as FileError;
use godray_direct3d::d3d12::Capture;
use godray_model::d3d12 as md;

use super::super::Error;

#[derive(Clone, Debug)]
pub(crate) enum RootArgument {
    Table {
        base: md::DescriptorRef,
    },
    Constants {
        values: Vec<u32>,
    },
    Buffer {
        kind: md::RootBufferViewKind,
        resource: ObjectId,
        offset: u64,
    },
}

#[derive(Clone, Debug, Default)]
pub(crate) struct D3d12State {
    pub pipeline: Option<ObjectId>,
    pub state_object: Option<ObjectId>,
    pub program: Option<md::SetProgram>,
    pub graphics_root: Option<ObjectId>,
    pub compute_root: Option<ObjectId>,
    pub graphics_arguments: BTreeMap<u32, RootArgument>,
    pub compute_arguments: BTreeMap<u32, RootArgument>,
    pub heaps: Vec<ObjectId>,
    pub render_targets: Vec<md::DescriptorRef>,
    pub depth_stencil: Option<md::DescriptorRef>,
    pub render_pass_resolves: Vec<ObjectId>,
    pub vertex_buffers: BTreeMap<u32, md::VertexBufferView>,
    pub index_buffer: Option<md::IndexBufferView>,
    pub topology: Option<u32>,
    pub viewports: Vec<md::Viewport>,
    pub scissors: Vec<md::Rect>,
    pub stencil_ref: u32,
    pub blend_factor: Option<[f32; 4]>,
    pub descriptors: BTreeMap<md::DescriptorRef, md::Descriptor>,
}

impl D3d12State {
    pub(crate) fn new(capture: &Capture, frame: u32) -> Self {
        Self {
            descriptors: capture
                .descriptors_for_frame(frame)
                .into_iter()
                .map(|(reference, descriptor)| (reference, descriptor.clone()))
                .collect(),
            ..Self::default()
        }
    }

    pub(crate) fn state_at(capture: &Capture, frame: u32, event: u32) -> Result<Self, Error> {
        let entry = capture
            .frames
            .get(&frame)
            .ok_or(Error::Direct3D(FileError::MissingFrame { frame }))?;
        let command_count = entry.commands().count();
        if event == 0 || event as usize > command_count {
            return Err(Error::MissingEvent {
                path: capture.path.clone(),
                event,
            });
        }
        let mut remaining = event as usize - 1;
        let mut state = Self::new(capture, frame);
        for commands in entry.command_lists() {
            state.reset_command_list();
            if remaining < commands.len() {
                for command in &commands[..remaining] {
                    state.apply(command);
                }
                break;
            }
            for command in commands {
                state.apply(command);
            }
            remaining -= commands.len();
        }
        Ok(state)
    }

    pub(crate) fn reset_command_list(&mut self) {
        let descriptors = std::mem::take(&mut self.descriptors);
        *self = Self {
            descriptors,
            ..Self::default()
        };
    }

    pub(crate) fn root_signature_blob<'a>(
        &self,
        capture: &'a Capture,
        graphics: bool,
    ) -> Option<&'a [u8]> {
        let bound = if graphics {
            self.graphics_root
        } else {
            self.compute_root
        };
        if let Some(id) = bound
            && let Some(root) = capture.root_signatures.get(&id)
        {
            return Some(&root.blob);
        }
        if let Some(id) = self
            .pipeline
            .and_then(|id| capture.pipelines.get(&id))
            .and_then(md::PipelineDesc::root_signature)
            && let Some(root) = capture.root_signatures.get(&id)
        {
            return Some(&root.blob);
        }
        let mut current = self.state_object;
        for _ in 0..16 {
            let Some(id) = current else {
                break;
            };
            let Some(object) = capture.state_objects.get(&id) else {
                break;
            };
            for subobject in &object.desc.subobjects {
                match subobject {
                    md::StateSubobject::GlobalRootSignature {
                        root_signature: Some(root_id),
                    } => {
                        if let Some(root) = capture.root_signatures.get(root_id) {
                            return Some(&root.blob);
                        }
                    }
                    md::StateSubobject::GlobalSerializedRootSignature { blob } => {
                        return Some(blob);
                    }
                    _ => {}
                }
            }
            current = object.base;
        }
        None
    }

    pub(crate) fn arguments(&self, graphics: bool) -> &BTreeMap<u32, RootArgument> {
        if graphics {
            &self.graphics_arguments
        } else {
            &self.compute_arguments
        }
    }

    pub(crate) fn descriptor(&self, reference: md::DescriptorRef) -> Option<&md::Descriptor> {
        self.descriptors.get(&reference)
    }

    pub(crate) fn apply(&mut self, command: &md::Command) {
        match command {
            md::Command::SetPipelineState { pipeline } => {
                self.pipeline = *pipeline;
                self.state_object = None;
                self.program = None;
            }
            md::Command::ClearState { pipeline } => {
                let descriptors = std::mem::take(&mut self.descriptors);
                *self = Self {
                    pipeline: *pipeline,
                    descriptors,
                    ..Self::default()
                };
            }
            md::Command::SetStateObject { state_object } => {
                self.state_object = *state_object;
                self.pipeline = None;
                self.program = None;
            }
            md::Command::SetProgram { program } => {
                self.program = Some(program.clone());
            }
            md::Command::SetDescriptorHeaps { heaps } => self.heaps = heaps.clone(),
            md::Command::SetGraphicsRootSignature { root_signature } => {
                self.graphics_root = *root_signature;
                self.graphics_arguments.clear();
            }
            md::Command::SetComputeRootSignature { root_signature } => {
                self.compute_root = *root_signature;
                self.compute_arguments.clear();
            }
            md::Command::SetGraphicsRootDescriptorTable {
                root_parameter,
                base,
            } => {
                self.graphics_arguments
                    .insert(*root_parameter, RootArgument::Table { base: *base });
            }
            md::Command::SetComputeRootDescriptorTable {
                root_parameter,
                base,
            } => {
                self.compute_arguments
                    .insert(*root_parameter, RootArgument::Table { base: *base });
            }
            md::Command::SetGraphicsRoot32BitConstant {
                root_parameter,
                value,
                offset,
            } => set_constant(
                &mut self.graphics_arguments,
                *root_parameter,
                &[*value],
                *offset,
            ),
            md::Command::SetComputeRoot32BitConstant {
                root_parameter,
                value,
                offset,
            } => set_constant(
                &mut self.compute_arguments,
                *root_parameter,
                &[*value],
                *offset,
            ),
            md::Command::SetGraphicsRoot32BitConstants {
                root_parameter,
                values,
                offset,
            } => set_constant(
                &mut self.graphics_arguments,
                *root_parameter,
                values,
                *offset,
            ),
            md::Command::SetComputeRoot32BitConstants {
                root_parameter,
                values,
                offset,
            } => set_constant(
                &mut self.compute_arguments,
                *root_parameter,
                values,
                *offset,
            ),
            md::Command::SetGraphicsRootBufferView {
                root_parameter,
                kind,
                resource,
                offset,
            } => {
                if resource.is_none() {
                    self.graphics_arguments.remove(root_parameter);
                } else {
                    self.graphics_arguments.insert(
                        *root_parameter,
                        RootArgument::Buffer {
                            kind: *kind,
                            resource: *resource,
                            offset: *offset,
                        },
                    );
                }
            }
            md::Command::SetComputeRootBufferView {
                root_parameter,
                kind,
                resource,
                offset,
            } => {
                if resource.is_none() {
                    self.compute_arguments.remove(root_parameter);
                } else {
                    self.compute_arguments.insert(
                        *root_parameter,
                        RootArgument::Buffer {
                            kind: *kind,
                            resource: *resource,
                            offset: *offset,
                        },
                    );
                }
            }
            md::Command::IASetVertexBuffers { start_slot, views } => {
                if views.is_empty() {
                    self.vertex_buffers.retain(|slot, _| *slot < *start_slot);
                } else {
                    for (offset, view) in views.iter().enumerate() {
                        self.vertex_buffers
                            .insert(*start_slot + offset as u32, *view);
                    }
                }
            }
            md::Command::IASetIndexBuffer { view } => self.index_buffer = *view,
            md::Command::IASetPrimitiveTopology { topology } => self.topology = Some(*topology),
            md::Command::RSSetViewports { viewports } => self.viewports = viewports.clone(),
            md::Command::RSSetScissorRects { rects } => self.scissors = rects.clone(),
            md::Command::OMSetStencilRef { value } => self.stencil_ref = *value,
            md::Command::OMSetBlendFactor { factor } => self.blend_factor = Some(*factor),
            md::Command::OMSetRenderTargets {
                render_targets,
                depth_stencil,
            } => {
                self.render_targets = render_targets.clone();
                self.depth_stencil = *depth_stencil;
            }
            md::Command::BeginRenderPass {
                render_targets,
                depth_stencil,
                ..
            } => {
                self.render_targets = render_targets.iter().map(|target| target.view).collect();
                self.depth_stencil = depth_stencil.as_ref().map(|depth| depth.view);
                self.render_pass_resolves.clear();
                for target in render_targets {
                    if let md::RenderPassEndingAccess::Resolve(resolve) = &target.ending {
                        self.render_pass_resolves.push(resolve.destination);
                    }
                }
                if let Some(depth) = depth_stencil {
                    for ending in [&depth.depth_ending, &depth.stencil_ending] {
                        if let md::RenderPassEndingAccess::Resolve(resolve) = ending {
                            self.render_pass_resolves.push(resolve.destination);
                        }
                    }
                }
            }
            md::Command::EndRenderPass => {
                self.render_targets.clear();
                self.depth_stencil = None;
                self.render_pass_resolves.clear();
            }
            md::Command::DescriptorWrites { writes } => {
                for write in writes {
                    match &write.descriptor {
                        Some(descriptor) => {
                            self.descriptors.insert(write.reference, descriptor.clone());
                        }
                        None => {
                            self.descriptors.remove(&write.reference);
                        }
                    }
                }
            }
            md::Command::CopyDescriptors { ranges, .. } => {
                for range in ranges {
                    let mut values = Vec::with_capacity(range.num_descriptors as usize);
                    for offset in 0..range.num_descriptors {
                        let source = md::DescriptorRef {
                            heap: range.source.heap,
                            index: range.source.index.saturating_add(offset),
                        };
                        values.push(self.descriptors.get(&source).cloned());
                    }
                    for (offset, value) in values.into_iter().enumerate() {
                        let destination = md::DescriptorRef {
                            heap: range.destination.heap,
                            index: range.destination.index.saturating_add(offset as u32),
                        };
                        match value {
                            Some(value) => {
                                self.descriptors.insert(destination, value);
                            }
                            None => {
                                self.descriptors.remove(&destination);
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }
}

fn set_constant(
    arguments: &mut BTreeMap<u32, RootArgument>,
    root_parameter: u32,
    values: &[u32],
    offset: u32,
) {
    let argument = arguments
        .entry(root_parameter)
        .or_insert_with(|| RootArgument::Constants { values: Vec::new() });
    let RootArgument::Constants { values: existing } = argument else {
        *argument = RootArgument::Constants { values: Vec::new() };
        let RootArgument::Constants { values: existing } = argument else {
            unreachable!("root constants were just installed");
        };
        let end = (offset as usize).saturating_add(values.len());
        existing.resize(end, 0);
        existing[offset as usize..end].copy_from_slice(values);
        return;
    };
    let end = (offset as usize).saturating_add(values.len());
    existing.resize(end.max(existing.len()), 0);
    existing[offset as usize..end].copy_from_slice(values);
}
