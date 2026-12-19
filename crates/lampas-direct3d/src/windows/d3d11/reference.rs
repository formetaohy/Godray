use std::collections::BTreeSet;

use lampas_core::ObjectId;
use lampas_model::ResourceAccess;
use lampas_model::direct3d11 as md;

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
            push_options(out, views, ResourceAccess::Write);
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
                push_options(out, views, ResourceAccess::Write);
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
            ..
        } => {
            push(out, *tiled_resource, ResourceAccess::Read);
            push(out, *buffer, ResourceAccess::Write);
        }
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
}
