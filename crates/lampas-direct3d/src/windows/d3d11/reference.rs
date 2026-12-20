use std::collections::{BTreeMap, BTreeSet, HashMap};

use lampas_core::ObjectId;
use lampas_model::ResourceAccess;
use lampas_model::direct3d11 as md;
use lampas_shader::access::{AccessSet, Binding, BindingClass};

fn push(out: &mut Vec<(ObjectId, ResourceAccess)>, resource: ObjectId, access: ResourceAccess) {
    if !resource.is_none() {
        out.push((resource, access));
    }
}

fn push_option(
    out: &mut Vec<(ObjectId, ResourceAccess)>,
    resource: Option<ObjectId>,
    access: ResourceAccess,
) {
    if let Some(resource) = resource {
        push(out, resource, access);
    }
}

fn push_options(
    out: &mut Vec<(ObjectId, ResourceAccess)>,
    resources: &[Option<ObjectId>],
    access: ResourceAccess,
) {
    for resource in resources.iter().flatten() {
        push(out, *resource, access);
    }
}

fn push_tile_copy_access(
    out: &mut Vec<(ObjectId, ResourceAccess)>,
    tiled_resource: ObjectId,
    buffer: ObjectId,
    flags: u32,
) {
    const LINEAR_BUFFER_TO_TILED: u32 = 2;
    const TILED_TO_LINEAR_BUFFER: u32 = 4;
    match (
        flags & LINEAR_BUFFER_TO_TILED != 0,
        flags & TILED_TO_LINEAR_BUFFER != 0,
    ) {
        (true, false) => {
            push(out, buffer, ResourceAccess::Read);
            push(out, tiled_resource, ResourceAccess::Write);
        }
        (false, true) => {
            push(out, tiled_resource, ResourceAccess::Read);
            push(out, buffer, ResourceAccess::Write);
        }
        _ => {
            push(out, tiled_resource, ResourceAccess::ReadWrite);
            push(out, buffer, ResourceAccess::ReadWrite);
        }
    }
}

pub(super) fn command_accesses(command: &md::Command, out: &mut Vec<(ObjectId, ResourceAccess)>) {
    match command {
        md::Command::SetVertexBuffers { slots, .. } => {
            for slot in slots.iter().flatten() {
                push(out, slot.resource, ResourceAccess::Read);
            }
        }
        md::Command::SetIndexBuffer { resource, .. } => {
            push_option(out, *resource, ResourceAccess::Read);
        }
        md::Command::SetConstantBuffers { buffers, .. }
        | md::Command::SetConstantBufferRanges { buffers, .. } => {
            push_options(out, buffers, ResourceAccess::Read);
        }
        md::Command::SetShaderResources { views, .. } => {
            push_options(out, views, ResourceAccess::Read);
        }
        md::Command::SetUnorderedAccessViews { views, .. } => {
            push_options(out, views, ResourceAccess::Read);
        }
        md::Command::SetRenderTargets {
            render_targets,
            depth_stencil,
        } => {
            push_options(out, render_targets, ResourceAccess::Write);
            push_option(out, *depth_stencil, ResourceAccess::Write);
        }
        md::Command::SetRenderTargetsAndUnorderedAccessViews {
            render_targets,
            depth_stencil,
            uavs,
            ..
        } => {
            if let Some(targets) = render_targets {
                push_options(out, targets, ResourceAccess::Write);
            }
            push_option(out, *depth_stencil, ResourceAccess::Write);
            if let Some(views) = uavs {
                push_options(out, views, ResourceAccess::Read);
            }
        }
        md::Command::ClearRenderTargetView { view, .. }
        | md::Command::ClearDepthStencilView { view, .. }
        | md::Command::ClearUnorderedAccessViewUint { view, .. }
        | md::Command::ClearUnorderedAccessViewFloat { view, .. }
        | md::Command::ClearView { view, .. }
        | md::Command::DiscardView { view, .. } => push(out, *view, ResourceAccess::Write),
        md::Command::DrawInstancedIndirect { buffer, .. }
        | md::Command::DrawIndexedInstancedIndirect { buffer, .. }
        | md::Command::DispatchIndirect { buffer, .. } => {
            push(out, *buffer, ResourceAccess::Read);
        }
        md::Command::SetPredication {
            predicate: Some(predicate),
            ..
        } => push(out, *predicate, ResourceAccess::Read),
        md::Command::SetStreamOutputTargets { targets } => {
            for target in targets.iter().flatten() {
                push(out, target.buffer, ResourceAccess::Write);
            }
        }
        md::Command::CopyStructureCount {
            destination,
            source,
            ..
        } => {
            push(out, *destination, ResourceAccess::Write);
            push(out, *source, ResourceAccess::Read);
        }
        md::Command::CopyResource {
            destination,
            source,
        }
        | md::Command::CopySubresourceRegion {
            destination,
            source,
            ..
        }
        | md::Command::CopySubresourceRegion1 {
            destination,
            source,
            ..
        }
        | md::Command::ResolveSubresource {
            destination,
            source,
            ..
        } => {
            push(out, *destination, ResourceAccess::Write);
            push(out, *source, ResourceAccess::Read);
        }
        md::Command::UpdateSubresource { destination, .. }
        | md::Command::UpdateSubresource1 { destination, .. }
        | md::Command::MapWrite {
            resource: destination,
            ..
        }
        | md::Command::DiscardResource(destination)
        | md::Command::WriteSubresource {
            resource: destination,
            ..
        } => push(out, *destination, ResourceAccess::Write),
        md::Command::GenerateMips(view) => push(out, *view, ResourceAccess::Write),
        md::Command::SetResourceMinLOD { resource, .. } => {
            push(out, *resource, ResourceAccess::Read);
        }
        md::Command::UpdateTileMappings { update } => {
            push(out, update.resource, ResourceAccess::Write);
            push_option(out, update.tile_pool, ResourceAccess::Write);
        }
        md::Command::CopyTileMappings { copy } => {
            push(out, copy.destination, ResourceAccess::Write);
            push(out, copy.source, ResourceAccess::Read);
        }
        md::Command::CopyTiles {
            tiled_resource,
            buffer,
            flags,
            ..
        } => push_tile_copy_access(out, *tiled_resource, *buffer, *flags),
        md::Command::UpdateTiles { destination, .. } => {
            push(out, *destination, ResourceAccess::Write);
        }
        md::Command::ResizeTilePool { tile_pool, .. } => {
            push(out, *tile_pool, ResourceAccess::Write);
        }
        md::Command::TiledResourceBarrier { before, after } => {
            push_option(out, *before, ResourceAccess::Read);
            push_option(out, *after, ResourceAccess::Read);
        }
        md::Command::AcquireKeyedMutex { resource, .. }
        | md::Command::ReleaseKeyedMutex { resource, .. } => {
            push(out, *resource, ResourceAccess::Read);
        }
        md::Command::VideoDecoderBeginFrame { output_view, .. } => {
            push(out, *output_view, ResourceAccess::Write);
        }
        md::Command::VideoDecoderBeginFrame1 {
            output_view,
            histogram_buffers,
            ..
        } => {
            push(out, *output_view, ResourceAccess::Write);
            push_options(out, histogram_buffers, ResourceAccess::Write);
        }
        md::Command::VideoDecoderExtension { extension, .. } => {
            for resource in extension.resources.iter().flatten() {
                push(out, *resource, ResourceAccess::Write);
            }
        }
        md::Command::VideoCryptoEncryptionBlt {
            source,
            destination,
            ..
        }
        | md::Command::VideoCryptoDecryptionBlt {
            source,
            destination,
            ..
        } => {
            push(out, *source, ResourceAccess::Read);
            push(out, *destination, ResourceAccess::Write);
        }
        md::Command::VideoProcessorBlt {
            output_view,
            streams,
            ..
        } => {
            push(out, *output_view, ResourceAccess::Write);
            for stream in streams {
                for view in stream.view_ids() {
                    push(out, view, ResourceAccess::Read);
                }
            }
        }
        _ => {}
    }
}

fn shader_access(shader: &md::Shader) -> Option<AccessSet> {
    let access = lampas_shader::access::dxbc(&shader.bytecode)?;
    access.complete.then_some(access)
}

#[derive(Default)]
struct ShaderState {
    stages: [Option<u32>; 6],
    uavs: BTreeMap<u32, u32>,
}

struct ShaderWrites<'a> {
    shaders: HashMap<u32, &'a md::Shader>,
    lists: HashMap<u32, &'a md::CommandList>,
    view_resources: &'a BTreeMap<u32, u32>,
    cache: HashMap<u32, Option<AccessSet>>,
    state: ShaderState,
    out: BTreeSet<u32>,
}

impl ShaderWrites<'_> {
    fn access(&mut self, shader: u32) -> &Option<AccessSet> {
        if !self.cache.contains_key(&shader) {
            let access = self
                .shaders
                .get(&shader)
                .and_then(|shader| shader_access(shader));
            self.cache.insert(shader, access);
        }
        self.cache.get(&shader).expect("shader access was cached")
    }

    fn mark_view(&mut self, view: u32) {
        if let Some(resource) = self.view_resources.get(&view) {
            self.out.insert(*resource);
        }
    }

    fn mark_writes(&mut self, stage: md::ShaderStage) {
        let Some(shader) = self.state.stages[stage.code() as usize] else {
            return;
        };
        let Some(access) = self.access(shader).clone() else {
            let views: Vec<u32> = self.state.uavs.values().copied().collect();
            for view in views {
                self.mark_view(view);
            }
            return;
        };
        let written: Vec<(u32, u32)> = self
            .state
            .uavs
            .iter()
            .filter(|(slot, _)| {
                access
                    .writes
                    .contains(&Binding::new(BindingClass::UnorderedAccess, 0, **slot))
            })
            .map(|(slot, view)| (*slot, *view))
            .collect();
        for (_, view) in written {
            self.mark_view(view);
        }
    }

    fn run(&mut self, commands: &[md::Command], depth: usize) {
        if depth > 16 {
            return;
        }
        for command in commands {
            match command {
                md::Command::SetShader { stage, shader, .. } => {
                    self.state.stages[stage.code() as usize] = shader.map(ObjectId::raw);
                }
                md::Command::SetUnorderedAccessViews {
                    start_slot, views, ..
                } => {
                    for (offset, view) in views.iter().enumerate() {
                        let slot = start_slot.saturating_add(offset as u32);
                        match view {
                            Some(view) => {
                                self.state.uavs.insert(slot, view.raw());
                            }
                            None => {
                                self.state.uavs.remove(&slot);
                            }
                        }
                    }
                }
                md::Command::SetRenderTargetsAndUnorderedAccessViews {
                    uav_start_slot,
                    uavs: Some(views),
                    ..
                } => {
                    for (offset, view) in views.iter().enumerate() {
                        let slot = uav_start_slot.saturating_add(offset as u32);
                        match view {
                            Some(view) => {
                                self.state.uavs.insert(slot, view.raw());
                            }
                            None => {
                                self.state.uavs.remove(&slot);
                            }
                        }
                    }
                }
                md::Command::ClearState => self.state = ShaderState::default(),
                md::Command::ExecuteCommandList { list, .. } => {
                    if let Some(list) = self.lists.get(&list.raw()).copied() {
                        let commands = list.commands.clone();
                        self.run(&commands, depth + 1);
                    }
                }
                md::Command::Draw { .. }
                | md::Command::DrawIndexed { .. }
                | md::Command::DrawInstanced { .. }
                | md::Command::DrawIndexedInstanced { .. }
                | md::Command::DrawAuto
                | md::Command::DrawInstancedIndirect { .. }
                | md::Command::DrawIndexedInstancedIndirect { .. } => {
                    self.mark_writes(md::ShaderStage::Pixel);
                }
                md::Command::Dispatch { .. } | md::Command::DispatchIndirect { .. } => {
                    self.mark_writes(md::ShaderStage::Compute);
                }
                _ => {}
            }
        }
    }
}

pub(super) fn shader_writes(
    records: &[md::Record],
    commands: &[md::Command],
    view_resources: &BTreeMap<u32, u32>,
) -> BTreeSet<u32> {
    let mut shaders = HashMap::new();
    let mut lists = HashMap::new();
    for record in records {
        match record {
            md::Record::Shader { id, shader } => {
                shaders.insert(id.raw(), shader);
            }
            md::Record::CommandList { id, list } => {
                lists.insert(id.raw(), list);
            }
            _ => {}
        }
    }
    let mut collector = ShaderWrites {
        shaders,
        lists,
        view_resources,
        cache: HashMap::new(),
        state: ShaderState::default(),
        out: BTreeSet::new(),
    };
    collector.run(commands, 0);
    collector.out
}

pub(super) fn command_list_accesses(
    records: &[md::Record],
    list: ObjectId,
    out: &mut Vec<(ObjectId, ResourceAccess)>,
) {
    let mut visited = BTreeSet::new();
    collect_list_accesses(records, list, out, &mut visited);
}

fn collect_list_accesses(
    records: &[md::Record],
    list: ObjectId,
    out: &mut Vec<(ObjectId, ResourceAccess)>,
    visited: &mut BTreeSet<ObjectId>,
) {
    if !visited.insert(list) {
        return;
    }
    let Some(entry) = records.iter().rev().find_map(|record| match record {
        md::Record::CommandList {
            id,
            list: command_list,
        } if *id == list => Some(command_list),
        _ => None,
    }) else {
        return;
    };
    for command in &entry.commands {
        command_accesses(command, out);
        if let md::Command::ExecuteCommandList { list, .. } = command {
            collect_list_accesses(records, *list, out, visited);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collects_views_and_resources_from_draw_state_commands() {
        let id = |value: u32| ObjectId::from_raw(value);
        let commands = vec![
            md::Command::SetRenderTargets {
                render_targets: vec![Some(id(1)), None],
                depth_stencil: Some(id(2)),
            },
            md::Command::SetShaderResources {
                stage: md::ShaderStage::Pixel,
                start_slot: 0,
                views: vec![Some(id(3))],
            },
            md::Command::CopySubresourceRegion {
                destination: id(4),
                destination_subresource: 0,
                destination_x: 0,
                destination_y: 0,
                destination_z: 0,
                source: id(5),
                source_subresource: 0,
                source_box: None,
            },
            md::Command::Draw {
                vertex_count: 3,
                start_vertex: 0,
            },
        ];
        let mut accesses = Vec::new();
        for command in &commands {
            command_accesses(command, &mut accesses);
        }
        assert_eq!(
            accesses,
            vec![
                (id(1), ResourceAccess::Write),
                (id(2), ResourceAccess::Write),
                (id(3), ResourceAccess::Read),
                (id(4), ResourceAccess::Write),
                (id(5), ResourceAccess::Read),
            ]
        );
    }

    #[test]
    fn shader_writes_follow_written_uav_registers() {
        let id = |value: u32| ObjectId::from_raw(value);
        let records = vec![md::Record::Shader {
            id: id(10),
            shader: md::Shader {
                stage: md::ShaderStage::Compute,
                bytecode: include_bytes!(
                    "../../../../lampas-shader/tests/fixtures/dxbc_uav_probe.cso"
                )
                .to_vec(),
                stream_output: None,
                class_linkage: None,
            },
        }];
        let view_resources = BTreeMap::from([(100, 500), (101, 501)]);
        let commands = vec![
            md::Command::SetShader {
                stage: md::ShaderStage::Compute,
                shader: Some(id(10)),
                class_instances: Vec::new(),
            },
            md::Command::SetUnorderedAccessViews {
                start_slot: 0,
                views: vec![Some(id(100)), Some(id(101))],
                initial_counts: Vec::new(),
            },
            md::Command::Dispatch { x: 1, y: 1, z: 1 },
        ];
        assert_eq!(
            shader_writes(&records, &commands, &view_resources),
            BTreeSet::from([500])
        );
        let mut unbound = commands.clone();
        unbound.insert(
            1,
            md::Command::SetUnorderedAccessViews {
                start_slot: 1,
                views: vec![None],
                initial_counts: Vec::new(),
            },
        );
        assert_eq!(
            shader_writes(&records, &unbound, &view_resources),
            BTreeSet::from([500])
        );
    }

    #[test]
    fn expands_execute_command_list_resources_without_cycles() {
        let id = |value: u32| ObjectId::from_raw(value);
        let records = vec![
            md::Record::CommandList {
                id: id(10),
                list: md::CommandList {
                    origin: 1,
                    restore_state: false,
                    commands: vec![md::Command::ExecuteCommandList {
                        list: id(11),
                        restore_state: false,
                    }],
                },
            },
            md::Record::CommandList {
                id: id(11),
                list: md::CommandList {
                    origin: 2,
                    restore_state: false,
                    commands: vec![md::Command::CopyResource {
                        destination: id(20),
                        source: id(21),
                    }],
                },
            },
        ];
        let mut out = Vec::new();
        command_list_accesses(&records, id(10), &mut out);
        assert_eq!(
            out,
            vec![
                (id(20), ResourceAccess::Write),
                (id(21), ResourceAccess::Read)
            ]
        );
    }

    #[test]
    fn copy_tiles_direction_follows_flags() {
        let id = |value: u32| ObjectId::from_raw(value);
        let command = |flags| md::Command::CopyTiles {
            tiled_resource: id(1),
            tile_region_start: md::TileCoordinate {
                x: 0,
                y: 0,
                z: 0,
                subresource: 0,
            },
            tile_region_size: md::TileRegionSize {
                num_tiles: 1,
                use_box: false,
                width: 0,
                height: 0,
                depth: 0,
            },
            buffer: id(2),
            buffer_start_offset: 0,
            flags,
        };
        let mut out = Vec::new();
        command_accesses(&command(2), &mut out);
        assert_eq!(
            out,
            vec![
                (id(2), ResourceAccess::Read),
                (id(1), ResourceAccess::Write)
            ]
        );
        out.clear();
        command_accesses(&command(4), &mut out);
        assert_eq!(
            out,
            vec![
                (id(1), ResourceAccess::Read),
                (id(2), ResourceAccess::Write)
            ]
        );
        out.clear();
        command_accesses(&command(0), &mut out);
        assert_eq!(
            out,
            vec![
                (id(1), ResourceAccess::ReadWrite),
                (id(2), ResourceAccess::ReadWrite)
            ]
        );
    }
}
