use std::collections::BTreeMap;

use lampas_core::ObjectId;
use lampas_model::ResourceAccess;
use lampas_model::direct3d as md;

use crate::windows::root_signature::{RootParameterBody, RootSignatureDesc, parse_root_signature};

fn insert_access(
    out: &mut BTreeMap<ObjectId, ResourceAccess>,
    resource: ObjectId,
    access: ResourceAccess,
) {
    if resource.is_none() {
        return;
    }
    out.entry(resource)
        .and_modify(|existing| *existing = existing.combine(access))
        .or_insert(access);
}

fn descriptor_resources(descriptor: &md::Descriptor, out: &mut BTreeMap<ObjectId, ResourceAccess>) {
    match descriptor {
        md::Descriptor::ConstantBufferView { buffer, .. } => {
            if let Some(buffer) = buffer {
                insert_access(out, *buffer, ResourceAccess::Read);
            }
        }
        md::Descriptor::ShaderResourceView { resource, .. } => {
            if let Some(resource) = resource {
                insert_access(out, *resource, ResourceAccess::Read);
            }
        }
        md::Descriptor::RenderTargetView { resource, .. }
        | md::Descriptor::DepthStencilView { resource, .. } => {
            if let Some(resource) = resource {
                insert_access(out, *resource, ResourceAccess::Write);
            }
        }
        md::Descriptor::UnorderedAccessView {
            resource,
            counter_resource,
            ..
        } => {
            if let Some(resource) = resource {
                insert_access(out, *resource, ResourceAccess::Write);
            }
            if let Some(counter) = counter_resource {
                insert_access(out, *counter, ResourceAccess::Write);
            }
        }
        md::Descriptor::SamplerFeedbackUnorderedAccessView { resource, feedback } => {
            if let Some(resource) = resource {
                insert_access(out, *resource, ResourceAccess::Write);
            }
            if let Some(feedback) = feedback {
                insert_access(out, *feedback, ResourceAccess::Write);
            }
        }
        md::Descriptor::Sampler(_) => {}
    }
}

fn add_descriptor(
    descriptors: &BTreeMap<(u32, u32), md::Descriptor>,
    reference: md::DescriptorRef,
    out: &mut BTreeMap<ObjectId, ResourceAccess>,
) {
    if let Some(descriptor) = descriptors.get(&(reference.heap.raw(), reference.index)) {
        descriptor_resources(descriptor, out);
    }
}

fn add_descriptor_range(
    descriptors: &BTreeMap<(u32, u32), md::Descriptor>,
    reference: md::DescriptorRef,
    start: u32,
    end: Option<u32>,
    out: &mut BTreeMap<ObjectId, ResourceAccess>,
) {
    let heap = reference.heap.raw();
    for (&(candidate_heap, index), descriptor) in
        descriptors.range((heap, start)..=(heap, u32::MAX))
    {
        if candidate_heap != heap || end.is_some_and(|end| index >= end) {
            break;
        }
        descriptor_resources(descriptor, out);
    }
}

struct RootCache<'a> {
    blobs: &'a BTreeMap<u32, Vec<u8>>,
    parsed: BTreeMap<u32, Option<RootSignatureDesc>>,
}

impl<'a> RootCache<'a> {
    fn new(blobs: &'a BTreeMap<u32, Vec<u8>>) -> Self {
        Self {
            blobs,
            parsed: BTreeMap::new(),
        }
    }

    fn get(&mut self, root: ObjectId) -> Option<RootSignatureDesc> {
        if let Some(cached) = self.parsed.get(&root.raw()) {
            return cached.clone();
        }
        let parsed = self
            .blobs
            .get(&root.raw())
            .and_then(|blob| parse_root_signature(blob).ok());
        self.parsed.insert(root.raw(), parsed.clone());
        parsed
    }
}

fn add_table(
    descriptors: &BTreeMap<(u32, u32), md::Descriptor>,
    roots: &mut RootCache<'_>,
    root: Option<ObjectId>,
    parameter: u32,
    base: md::DescriptorRef,
    out: &mut BTreeMap<ObjectId, ResourceAccess>,
) {
    let mut expanded = false;
    if let Some(root) = root
        && let Some(signature) = roots.get(root)
        && let Some(parameter) = signature.parameters.get(parameter as usize)
        && let RootParameterBody::DescriptorTable { ranges } = &parameter.body
    {
        for range in ranges {
            let start = base.index.saturating_add(range.offset);
            let end = start.checked_add(range.count);
            add_descriptor_range(descriptors, base, start, end, out);
        }
        expanded = true;
    }
    if !expanded {
        add_descriptor_range(descriptors, base, base.index, None, out);
    }
}

fn is_draw_or_dispatch(command: &md::Command) -> bool {
    matches!(
        command,
        md::Command::DrawInstanced { .. }
            | md::Command::DrawIndexedInstanced { .. }
            | md::Command::Dispatch { .. }
            | md::Command::DispatchMesh { .. }
            | md::Command::DispatchRays { .. }
            | md::Command::DispatchGraph { .. }
            | md::Command::ExecuteIndirect { .. }
            | md::Command::SetProgram { .. }
    )
}

pub(super) fn collect_submission_accesses(
    descriptors: &BTreeMap<(u32, u32), md::Descriptor>,
    root_blobs: &BTreeMap<u32, Vec<u8>>,
    commands: &[md::Command],
) -> BTreeMap<ObjectId, ResourceAccess> {
    let mut out = BTreeMap::new();
    let mut roots = RootCache::new(root_blobs);
    let mut graphics_root = None;
    let mut compute_root = None;
    let mut graphics_tables: BTreeMap<u32, md::DescriptorRef> = BTreeMap::new();
    let mut compute_tables: BTreeMap<u32, md::DescriptorRef> = BTreeMap::new();
    let mut render_targets: Vec<md::DescriptorRef> = Vec::new();
    let mut depth_stencil: Option<md::DescriptorRef> = None;
    for command in commands {
        let table_binding = matches!(
            command,
            md::Command::SetGraphicsRootDescriptorTable { .. }
                | md::Command::SetComputeRootDescriptorTable { .. }
        );
        let mut references = md::CommandReferences::default();
        md::collect_command_references(command, &mut references);
        for (reference, access) in references.into_accesses() {
            match reference {
                md::CommandReference::Resource(resource) => {
                    insert_access(&mut out, resource, access);
                }
                md::CommandReference::Descriptor(descriptor) if !table_binding => {
                    add_descriptor(descriptors, descriptor, &mut out);
                }
                md::CommandReference::Descriptor(_) => {}
            }
        }
        match command {
            md::Command::SetGraphicsRootSignature { root_signature } => {
                graphics_root = *root_signature;
                graphics_tables.clear();
            }
            md::Command::SetComputeRootSignature { root_signature } => {
                compute_root = *root_signature;
                compute_tables.clear();
            }
            md::Command::SetGraphicsRootDescriptorTable {
                root_parameter,
                base,
            } => {
                graphics_tables.insert(*root_parameter, *base);
                add_table(
                    descriptors,
                    &mut roots,
                    graphics_root,
                    *root_parameter,
                    *base,
                    &mut out,
                );
            }
            md::Command::SetComputeRootDescriptorTable {
                root_parameter,
                base,
            } => {
                compute_tables.insert(*root_parameter, *base);
                add_table(
                    descriptors,
                    &mut roots,
                    compute_root,
                    *root_parameter,
                    *base,
                    &mut out,
                );
            }
            md::Command::ClearState { .. } => {
                graphics_root = None;
                compute_root = None;
                graphics_tables.clear();
                compute_tables.clear();
                render_targets.clear();
                depth_stencil = None;
            }
            md::Command::SetStateObject { .. } => {
                graphics_root = None;
                compute_root = None;
            }
            md::Command::OMSetRenderTargets {
                render_targets: targets,
                depth_stencil: depth,
            } => {
                render_targets = targets.clone();
                depth_stencil = *depth;
            }
            md::Command::BeginRenderPass {
                render_targets: targets,
                depth_stencil: depth,
                ..
            } => {
                render_targets = targets.iter().map(|target| target.view).collect();
                depth_stencil = depth.as_ref().map(|depth| depth.view);
            }
            md::Command::EndRenderPass => {
                render_targets.clear();
                depth_stencil = None;
            }
            md::Command::ClearBoundDepthStencilView { .. } => {
                if let Some(depth) = depth_stencil {
                    add_descriptor(descriptors, depth, &mut out);
                }
            }
            md::Command::ClearBoundRenderTargetViews { targets } => {
                for target in targets {
                    if let Some(reference) = render_targets.get(target.slot as usize) {
                        add_descriptor(descriptors, *reference, &mut out);
                    }
                }
            }
            _ => {}
        }
        if is_draw_or_dispatch(command) {
            for (parameter, base) in &graphics_tables {
                add_table(
                    descriptors,
                    &mut roots,
                    graphics_root,
                    *parameter,
                    *base,
                    &mut out,
                );
            }
            for (parameter, base) in &compute_tables {
                add_table(
                    descriptors,
                    &mut roots,
                    compute_root,
                    *parameter,
                    *base,
                    &mut out,
                );
            }
            for target in &render_targets {
                add_descriptor(descriptors, *target, &mut out);
            }
            if let Some(depth) = depth_stencil {
                add_descriptor(descriptors, depth, &mut out);
            }
        }
    }
    out.retain(|resource, _| !resource.is_none());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table_root_signature() -> Vec<u8> {
        let words: &[u32] = &[1, 1, 24, 0, 0, 0, 0, 0, 36, 1, 44, 2, 2, 0, 0, 1];
        words.iter().flat_map(|word| word.to_le_bytes()).collect()
    }

    fn buffer(id: u32) -> ObjectId {
        ObjectId::from_raw(id)
    }

    fn descriptors() -> BTreeMap<(u32, u32), md::Descriptor> {
        [
            (0, buffer(100)),
            (1, buffer(101)),
            (2, buffer(102)),
            (3, buffer(103)),
            (4, buffer(104)),
        ]
        .into_iter()
        .map(|(index, resource)| {
            (
                (10, index),
                md::Descriptor::ShaderResourceView {
                    resource: Some(resource),
                    desc: Some(md::SrvDesc {
                        format: 0,
                        component_mapping: 0,
                        dimension: md::SrvDimension::Texture2DMs,
                    }),
                },
            )
        })
        .collect()
    }

    #[test]
    fn expands_descriptor_table_ranges_through_root_signature() {
        let descriptors = descriptors();
        let root_blobs = BTreeMap::from([(5, table_root_signature())]);
        let commands = vec![
            md::Command::SetGraphicsRootSignature {
                root_signature: Some(buffer(5)),
            },
            md::Command::SetGraphicsRootDescriptorTable {
                root_parameter: 0,
                base: md::DescriptorRef {
                    heap: buffer(10),
                    index: 2,
                },
            },
        ];
        let accesses = collect_submission_accesses(&descriptors, &root_blobs, &commands);
        assert_eq!(
            accesses,
            BTreeMap::from([
                (buffer(103), ResourceAccess::Read),
                (buffer(104), ResourceAccess::Read),
            ])
        );
    }

    #[test]
    fn falls_back_to_the_descriptor_heap_range_without_root_signature() {
        let descriptors = descriptors();
        let commands = vec![md::Command::SetGraphicsRootDescriptorTable {
            root_parameter: 0,
            base: md::DescriptorRef {
                heap: buffer(10),
                index: 2,
            },
        }];
        let accesses = collect_submission_accesses(&descriptors, &BTreeMap::new(), &commands);
        assert_eq!(
            accesses,
            BTreeMap::from([
                (buffer(102), ResourceAccess::Read),
                (buffer(103), ResourceAccess::Read),
                (buffer(104), ResourceAccess::Read),
            ])
        );
    }

    #[test]
    fn collects_bound_render_targets_and_clears_resolved_descriptors() {
        let mut descriptors = descriptors();
        descriptors.insert(
            (10, 8),
            md::Descriptor::RenderTargetView {
                resource: Some(buffer(200)),
                desc: Some(md::RtvDesc {
                    format: 0,
                    dimension: md::RtvDimension::Texture2D {
                        mip_slice: 0,
                        plane_slice: 0,
                    },
                }),
            },
        );
        let commands = vec![
            md::Command::OMSetRenderTargets {
                render_targets: vec![md::DescriptorRef {
                    heap: buffer(10),
                    index: 8,
                }],
                depth_stencil: None,
            },
            md::Command::DrawInstanced {
                vertex_count_per_instance: 3,
                instance_count: 1,
                start_vertex_location: 0,
                start_instance_location: 0,
            },
            md::Command::ClearBoundRenderTargetViews {
                targets: vec![md::BoundRenderTargetClear {
                    slot: 0,
                    clear_value: [0; 16],
                    regions: None,
                }],
            },
        ];
        let accesses = collect_submission_accesses(&descriptors, &BTreeMap::new(), &commands);
        assert_eq!(
            accesses,
            BTreeMap::from([(buffer(200), ResourceAccess::Write)])
        );
    }

    #[test]
    fn classifies_copy_sources_as_readable_and_destinations_as_written() {
        let commands = vec![md::Command::CopyBufferRegion {
            destination: buffer(2),
            destination_offset: 0,
            source: buffer(1),
            source_offset: 0,
            size: 64,
        }];
        let accesses = collect_submission_accesses(&BTreeMap::new(), &BTreeMap::new(), &commands);
        assert_eq!(
            accesses,
            BTreeMap::from([
                (buffer(1), ResourceAccess::Read),
                (buffer(2), ResourceAccess::Write),
            ])
        );
    }
}
