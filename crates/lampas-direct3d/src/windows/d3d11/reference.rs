use std::collections::BTreeSet;

use lampas_core::ObjectId;
use lampas_model::direct3d11 as md;

fn push(out: &mut Vec<ObjectId>, resource: ObjectId) {
    if !resource.is_none() {
        out.push(resource);
    }
}

fn push_option(out: &mut Vec<ObjectId>, resource: Option<ObjectId>) {
    if let Some(resource) = resource {
        push(out, resource);
    }
}

fn push_options(out: &mut Vec<ObjectId>, resources: &[Option<ObjectId>]) {
    for resource in resources.iter().flatten() {
        push(out, *resource);
    }
}

pub(super) fn command_resources(command: &md::Command, out: &mut Vec<ObjectId>) {
    match command {
        md::Command::SetVertexBuffers { slots, .. } => {
            for slot in slots.iter().flatten() {
                push(out, slot.resource);
            }
        }
        md::Command::SetIndexBuffer { resource, .. } => push_option(out, *resource),
        md::Command::SetConstantBuffers { buffers, .. }
        | md::Command::SetConstantBufferRanges { buffers, .. } => push_options(out, buffers),
        md::Command::SetShaderResources { views, .. } => push_options(out, views),
        md::Command::SetUnorderedAccessViews { views, .. } => push_options(out, views),
        md::Command::SetRenderTargets {
            render_targets,
            depth_stencil,
        } => {
            push_options(out, render_targets);
            push_option(out, *depth_stencil);
        }
        md::Command::SetRenderTargetsAndUnorderedAccessViews {
            render_targets,
            depth_stencil,
            uavs,
            ..
        } => {
            if let Some(targets) = render_targets {
                push_options(out, targets);
            }
            push_option(out, *depth_stencil);
            if let Some(views) = uavs {
                push_options(out, views);
            }
        }
        md::Command::ClearRenderTargetView { view, .. }
        | md::Command::ClearDepthStencilView { view, .. }
        | md::Command::ClearUnorderedAccessViewUint { view, .. }
        | md::Command::ClearUnorderedAccessViewFloat { view, .. }
        | md::Command::ClearView { view, .. }
        | md::Command::DiscardView { view, .. } => push(out, *view),
        md::Command::DrawInstancedIndirect { buffer, .. }
        | md::Command::DrawIndexedInstancedIndirect { buffer, .. }
        | md::Command::DispatchIndirect { buffer, .. } => push(out, *buffer),
        md::Command::SetStreamOutputTargets { targets } => {
            for target in targets.iter().flatten() {
                push(out, target.buffer);
            }
        }
        md::Command::CopyStructureCount {
            destination,
            source,
            ..
        } => {
            push(out, *destination);
            push(out, *source);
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
            push(out, *destination);
            push(out, *source);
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
        } => push(out, *destination),
        md::Command::GenerateMips(view) => push(out, *view),
        md::Command::SetResourceMinLOD { resource, .. } => push(out, *resource),
        md::Command::UpdateTileMappings { update } => {
            push(out, update.resource);
            push_option(out, update.tile_pool);
        }
        md::Command::CopyTileMappings { copy } => {
            push(out, copy.destination);
            push(out, copy.source);
        }
        md::Command::CopyTiles {
            tiled_resource,
            buffer,
            ..
        } => {
            push(out, *tiled_resource);
            push(out, *buffer);
        }
        md::Command::UpdateTiles { destination, .. } => push(out, *destination),
        md::Command::ResizeTilePool { tile_pool, .. } => push(out, *tile_pool),
        md::Command::TiledResourceBarrier { before, after } => {
            push_option(out, *before);
            push_option(out, *after);
        }
        md::Command::AcquireKeyedMutex { resource, .. }
        | md::Command::ReleaseKeyedMutex { resource, .. } => push(out, *resource),
        md::Command::VideoDecoderBeginFrame { output_view, .. } => push(out, *output_view),
        md::Command::VideoDecoderBeginFrame1 {
            output_view,
            histogram_buffers,
            ..
        } => {
            push(out, *output_view);
            push_options(out, histogram_buffers);
        }
        md::Command::VideoDecoderExtension { extension, .. } => {
            push_options(out, &extension.resources);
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
            push(out, *source);
            push(out, *destination);
        }
        md::Command::VideoProcessorBlt {
            output_view,
            streams,
            ..
        } => {
            push(out, *output_view);
            for stream in streams {
                for view in stream.view_ids() {
                    push(out, view);
                }
            }
        }
        _ => {}
    }
}

pub(super) fn command_list_resources(
    records: &[md::Record],
    list: ObjectId,
    out: &mut Vec<ObjectId>,
) {
    let mut visited = BTreeSet::new();
    collect_list_resources(records, list, out, &mut visited);
}

fn collect_list_resources(
    records: &[md::Record],
    list: ObjectId,
    out: &mut Vec<ObjectId>,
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
        command_resources(command, out);
        if let md::Command::ExecuteCommandList { list, .. } = command {
            collect_list_resources(records, *list, out, visited);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collects_views_and_resources_from_draw_state_commands() {
        let id = |value| ObjectId::from_raw(value);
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
        let mut out = Vec::new();
        for command in &commands {
            command_resources(command, &mut out);
        }
        assert_eq!(out, vec![id(1), id(2), id(3), id(4), id(5)]);
    }

    #[test]
    fn expands_execute_command_list_resources_without_cycles() {
        let id = |value| ObjectId::from_raw(value);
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
        command_list_resources(&records, id(10), &mut out);
        assert_eq!(out, vec![id(20), id(21)]);
    }
}
