use std::collections::{BTreeMap, BTreeSet};

use godray_core::ObjectId;
use godray_model::ResourceAccess;
use godray_model::direct3d as md;
use godray_shader::HeapKind;
use godray_shader::access::{AccessSet, BindingClass};

use crate::windows::root_signature::{RootParameterBody, RootSignatureDesc, parse_root_signature};

use super::DescriptorHeaps;

fn descriptor(descriptors: &DescriptorHeaps, heap: u32, index: u32) -> Option<&md::Descriptor> {
    descriptors.get(heap)?.descriptors.get(index)
}

fn visit_descriptor_range(
    descriptors: &DescriptorHeaps,
    heap: u32,
    start: u32,
    end: Option<u32>,
    visit: impl FnMut(u32, &md::Descriptor),
) {
    let Some(live) = descriptors.get(heap) else {
        return;
    };
    let end = end
        .unwrap_or(live.desc.num_descriptors)
        .min(live.desc.num_descriptors);
    live.descriptors.visit_range(start, end, visit);
}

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
    descriptors: &DescriptorHeaps,
    reference: md::DescriptorRef,
    out: &mut BTreeMap<ObjectId, ResourceAccess>,
) {
    if let Some(descriptor) = descriptor(descriptors, reference.heap.raw(), reference.index) {
        descriptor_resources(descriptor, out);
    }
}

fn shader_access(code: &[u8]) -> Option<AccessSet> {
    crate::windows::shader_access(code)
}

fn pipeline_shader_codes(pipeline: &md::PipelineDesc) -> Vec<&[u8]> {
    match pipeline {
        md::PipelineDesc::Graphics(graphics) => [
            &graphics.vs,
            &graphics.ps,
            &graphics.ds,
            &graphics.hs,
            &graphics.gs,
        ]
        .into_iter()
        .map(Vec::as_slice)
        .filter(|code| !code.is_empty())
        .collect(),
        md::PipelineDesc::Compute(compute) => (!compute.cs.is_empty())
            .then_some(compute.cs.as_slice())
            .into_iter()
            .collect(),
        md::PipelineDesc::Stream(stream) => stream
            .subobjects
            .iter()
            .filter_map(|subobject| match subobject {
                md::PipelineSubobject::VertexShader(code)
                | md::PipelineSubobject::PixelShader(code)
                | md::PipelineSubobject::DomainShader(code)
                | md::PipelineSubobject::HullShader(code)
                | md::PipelineSubobject::GeometryShader(code)
                | md::PipelineSubobject::ComputeShader(code)
                | md::PipelineSubobject::AmplificationShader(code)
                | md::PipelineSubobject::MeshShader(code) => {
                    (!code.is_empty()).then_some(code.as_slice())
                }
                _ => None,
            })
            .collect(),
    }
}

pub(super) fn pipeline_access(pipeline: &md::PipelineDesc) -> Option<AccessSet> {
    let mut reads = BTreeSet::new();
    let mut writes = BTreeSet::new();
    let mut read_ranges = BTreeSet::new();
    let mut write_ranges = BTreeSet::new();
    let mut heap_reads = BTreeSet::new();
    let mut heap_writes = BTreeSet::new();
    let mut any = false;
    for code in pipeline_shader_codes(pipeline) {
        any = true;
        let access = shader_access(code)?;
        if !access.complete {
            return None;
        }
        reads.extend(access.reads);
        writes.extend(access.writes);
        read_ranges.extend(access.read_ranges);
        write_ranges.extend(access.write_ranges);
        heap_reads.extend(access.heap_reads);
        heap_writes.extend(access.heap_writes);
    }
    any.then_some(AccessSet {
        reads,
        writes,
        read_ranges,
        write_ranges,
        write_layers: std::collections::BTreeMap::new(),
        heap_reads,
        heap_writes,
        elements: std::collections::BTreeMap::new(),
        complete: true,
        atomics: false,
        push_indexed: false,
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum UavRole {
    Unknown,
    Write,
    Read,
    Unused,
}

fn uav_role(
    pipeline_access: &BTreeMap<u32, Option<AccessSet>>,
    pipeline: Option<ObjectId>,
    space: u32,
    register: u32,
) -> UavRole {
    let Some(access) = pipeline
        .and_then(|pipeline| pipeline_access.get(&pipeline.raw()))
        .and_then(Option::as_ref)
        .filter(|access| access.complete)
    else {
        return UavRole::Unknown;
    };
    let Some(role) = access.access(BindingClass::UnorderedAccess, space, register) else {
        return UavRole::Unknown;
    };
    if role.write {
        UavRole::Write
    } else if role.read {
        UavRole::Read
    } else {
        UavRole::Unused
    }
}

fn descriptor_uav_access(
    descriptor: &md::Descriptor,
    access: ResourceAccess,
    out: &mut BTreeMap<ObjectId, ResourceAccess>,
) {
    match descriptor {
        md::Descriptor::UnorderedAccessView {
            resource,
            counter_resource,
            ..
        } => {
            if let Some(resource) = resource {
                insert_access(out, *resource, access);
            }
            if let Some(counter) = counter_resource {
                insert_access(out, *counter, access);
            }
        }
        md::Descriptor::SamplerFeedbackUnorderedAccessView { resource, feedback } => {
            if let Some(resource) = resource {
                insert_access(out, *resource, access);
            }
            if let Some(feedback) = feedback {
                insert_access(out, *feedback, access);
            }
        }
        _ => descriptor_resources(descriptor, out),
    }
}

fn add_descriptor_range(
    descriptors: &DescriptorHeaps,
    reference: md::DescriptorRef,
    start: u32,
    end: Option<u32>,
    out: &mut BTreeMap<ObjectId, ResourceAccess>,
) {
    if end.is_some_and(|end| end <= start) {
        return;
    }
    let heap = reference.heap.raw();
    visit_descriptor_range(descriptors, heap, start, end, |_, descriptor| {
        descriptor_resources(descriptor, out);
    });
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
    descriptors: &DescriptorHeaps,
    roots: &mut RootCache<'_>,
    root: Option<ObjectId>,
    parameter: u32,
    base: md::DescriptorRef,
    pipeline: Option<ObjectId>,
    pipeline_access: &BTreeMap<u32, Option<AccessSet>>,
    out: &mut BTreeMap<ObjectId, ResourceAccess>,
) {
    if let Some(root) = root
        && let Some(signature) = roots.get(root)
        && let Some(parameter) = signature.parameters.get(parameter as usize)
        && let RootParameterBody::DescriptorTable { ranges } = &parameter.body
    {
        for range in ranges {
            if range.range_type == 3 || range.count == 0 {
                continue;
            }
            let start = base.index.saturating_add(range.offset);
            let end = (range.count != u32::MAX).then(|| start.saturating_add(range.count));
            if end.is_some_and(|end| end <= start) {
                continue;
            }
            let heap = base.heap.raw();
            visit_descriptor_range(descriptors, heap, start, end, |index, descriptor| {
                if range.range_type != 1 {
                    descriptor_resources(descriptor, out);
                    return;
                }
                let register = range
                    .base_register
                    .saturating_add(index.saturating_sub(start));
                let access = match uav_role(pipeline_access, pipeline, range.space, register) {
                    UavRole::Unknown | UavRole::Write => Some(ResourceAccess::Write),
                    UavRole::Read => Some(ResourceAccess::Read),
                    UavRole::Unused => None,
                };
                if let Some(access) = access {
                    descriptor_uav_access(descriptor, access, out);
                }
            });
        }
        return;
    }
    add_descriptor_range(descriptors, base, base.index, None, out);
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct IndirectRoots {
    graphics: bool,
    compute: bool,
}

fn indirect_roots(
    signatures: &BTreeMap<u32, md::CommandSignature>,
    signature: ObjectId,
) -> Option<IndirectRoots> {
    let signature = signatures.get(&signature.raw())?;
    let mut roots = IndirectRoots::default();
    for argument in &signature.arguments {
        match argument {
            md::IndirectArgument::Draw
            | md::IndirectArgument::DrawIndexed
            | md::IndirectArgument::DispatchMesh => roots.graphics = true,
            md::IndirectArgument::Dispatch | md::IndirectArgument::DispatchRays => {
                roots.compute = true;
            }
            _ => {}
        }
    }
    if !roots.graphics && !roots.compute && !signature.arguments.is_empty() {
        roots = IndirectRoots {
            graphics: true,
            compute: true,
        };
    }
    Some(roots)
}

#[derive(Default)]
struct RootSlot {
    root: Option<ObjectId>,
    pipeline: Option<ObjectId>,
    tables: BTreeMap<u32, md::DescriptorRef>,
    views: BTreeMap<u32, (ObjectId, ResourceAccess)>,
}

fn heap_kind(descriptors: &DescriptorHeaps, heap: ObjectId) -> Option<HeapKind> {
    descriptors
        .get(heap.raw())?
        .descriptors
        .iter()
        .next()
        .map(|(_, descriptor)| match descriptor {
            md::Descriptor::Sampler(_) => HeapKind::Sampler,
            _ => HeapKind::Resource,
        })
}

fn heap_descriptor_access(
    descriptor: &md::Descriptor,
    read: bool,
    write: bool,
    out: &mut BTreeMap<ObjectId, ResourceAccess>,
) {
    if !read && !write {
        return;
    }
    let access = match (read, write) {
        (true, true) => ResourceAccess::ReadWrite,
        (true, false) => ResourceAccess::Read,
        (false, true) => ResourceAccess::Write,
        (false, false) => return,
    };
    match descriptor {
        md::Descriptor::UnorderedAccessView {
            resource,
            counter_resource,
            ..
        } => {
            if let Some(resource) = resource {
                insert_access(out, *resource, access);
            }
            if let Some(counter) = counter_resource {
                insert_access(
                    out,
                    *counter,
                    if write {
                        ResourceAccess::Write
                    } else {
                        ResourceAccess::Read
                    },
                );
            }
        }
        md::Descriptor::SamplerFeedbackUnorderedAccessView { resource, feedback } => {
            if let Some(resource) = resource {
                insert_access(out, *resource, access);
            }
            if let Some(feedback) = feedback {
                insert_access(out, *feedback, access);
            }
        }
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
        md::Descriptor::Sampler(_) => {}
    }
}

fn resolve_heap_binding(
    descriptors: &DescriptorHeaps,
    heaps: &[ObjectId],
    heap: HeapKind,
    index: Option<u32>,
    read: bool,
    write: bool,
    out: &mut BTreeMap<ObjectId, ResourceAccess>,
) {
    if heap == HeapKind::Sampler {
        return;
    }
    let Some(bound) = heaps
        .iter()
        .copied()
        .find(|heap_id| heap_kind(descriptors, *heap_id) == Some(HeapKind::Resource))
    else {
        return;
    };
    match index {
        Some(index) => {
            if let Some(descriptor) = descriptor(descriptors, bound.raw(), index) {
                heap_descriptor_access(descriptor, read, write, out);
            }
        }
        None => {
            if let Some(live) = descriptors.get(bound.raw()) {
                for (_, descriptor) in live.descriptors.iter() {
                    heap_descriptor_access(descriptor, read, write, out);
                }
            }
        }
    }
}

impl RootSlot {
    fn reset(&mut self) {
        self.root = None;
        self.tables.clear();
        self.views.clear();
    }

    fn reset_all(&mut self) {
        self.reset();
        self.pipeline = None;
    }

    fn resolve_heaps(
        &self,
        descriptors: &DescriptorHeaps,
        heaps: &[ObjectId],
        pipeline_access: &BTreeMap<u32, Option<AccessSet>>,
        out: &mut BTreeMap<ObjectId, ResourceAccess>,
    ) {
        let Some(pipeline) = self.pipeline else {
            return;
        };
        let Some(Some(access)) = pipeline_access.get(&pipeline.raw()) else {
            return;
        };
        if !access.complete {
            return;
        }
        for entry in &access.heap_reads {
            let write = access
                .heap_writes
                .iter()
                .any(|candidate| candidate.heap == entry.heap && candidate.index == entry.index);
            resolve_heap_binding(
                descriptors,
                heaps,
                entry.heap,
                entry.index,
                true,
                write,
                out,
            );
        }
        for entry in &access.heap_writes {
            if access
                .heap_reads
                .iter()
                .any(|candidate| candidate.heap == entry.heap && candidate.index == entry.index)
            {
                continue;
            }
            resolve_heap_binding(
                descriptors,
                heaps,
                entry.heap,
                entry.index,
                false,
                true,
                out,
            );
        }
    }

    fn resolve(
        &self,
        descriptors: &DescriptorHeaps,
        roots: &mut RootCache<'_>,
        pipeline_access: &BTreeMap<u32, Option<AccessSet>>,
        out: &mut BTreeMap<ObjectId, ResourceAccess>,
    ) {
        for (&parameter, base) in &self.tables {
            add_table(
                descriptors,
                roots,
                self.root,
                parameter,
                *base,
                self.pipeline,
                pipeline_access,
                out,
            );
        }
        for (&parameter, &(resource, access)) in &self.views {
            if access == ResourceAccess::Write
                && let Some(root) = self.root
                && let Some(signature) = roots.get(root)
                && let Some(parameter) = signature.parameters.get(parameter as usize)
                && let RootParameterBody::Descriptor {
                    kind: crate::windows::root_signature::RootDescriptorKind::Uav,
                    register,
                    space,
                } = &parameter.body
            {
                match uav_role(pipeline_access, self.pipeline, *space, *register) {
                    UavRole::Unknown | UavRole::Write => {
                        insert_access(out, resource, ResourceAccess::Write);
                    }
                    UavRole::Read => {
                        insert_access(out, resource, ResourceAccess::Read);
                    }
                    UavRole::Unused => {}
                }
                continue;
            }
            insert_access(out, resource, access);
        }
    }
}

#[derive(Default)]
struct BoundTargets {
    render_targets: Vec<md::DescriptorRef>,
    depth_stencil: Option<md::DescriptorRef>,
}

impl BoundTargets {
    fn clear(&mut self) {
        self.render_targets.clear();
        self.depth_stencil = None;
    }

    fn write(&self, descriptors: &DescriptorHeaps, out: &mut BTreeMap<ObjectId, ResourceAccess>) {
        for target in &self.render_targets {
            add_descriptor(descriptors, *target, out);
        }
        if let Some(depth) = self.depth_stencil {
            add_descriptor(descriptors, depth, out);
        }
    }
}

fn root_view_access(kind: md::RootBufferViewKind) -> ResourceAccess {
    match kind {
        md::RootBufferViewKind::UnorderedAccess => ResourceAccess::Write,
        md::RootBufferViewKind::ConstantBuffer | md::RootBufferViewKind::ShaderResource => {
            ResourceAccess::Read
        }
    }
}

fn action_roots(
    command: &md::Command,
    signatures: &BTreeMap<u32, md::CommandSignature>,
) -> Option<(bool, bool, bool)> {
    match command {
        md::Command::DrawInstanced { .. }
        | md::Command::DrawIndexedInstanced { .. }
        | md::Command::DispatchMesh { .. } => Some((true, false, true)),
        md::Command::Dispatch { .. } | md::Command::DispatchRays { .. } => {
            Some((false, true, false))
        }
        md::Command::DispatchGraph { .. } => Some((true, true, true)),
        md::Command::ExecuteIndirect {
            command_signature, ..
        } => {
            let roots = indirect_roots(signatures, *command_signature).unwrap_or(IndirectRoots {
                graphics: true,
                compute: true,
            });
            Some((roots.graphics, roots.compute, roots.graphics))
        }
        _ => None,
    }
}

fn skip_direct_references(command: &md::Command) -> bool {
    matches!(
        command,
        md::Command::SetGraphicsRootBufferView { .. }
            | md::Command::SetComputeRootBufferView { .. }
    )
}

pub(super) fn collect_submission_accesses(
    descriptors: &DescriptorHeaps,
    root_blobs: &BTreeMap<u32, Vec<u8>>,
    command_signatures: &BTreeMap<u32, md::CommandSignature>,
    pipeline_access: &BTreeMap<u32, Option<AccessSet>>,
    commands: &[md::Command],
) -> BTreeMap<ObjectId, ResourceAccess> {
    let mut out = BTreeMap::new();
    let mut roots = RootCache::new(root_blobs);
    let mut graphics = RootSlot::default();
    let mut compute = RootSlot::default();
    let mut targets = BoundTargets::default();
    let mut heaps: Vec<ObjectId> = Vec::new();
    for command in commands {
        if !skip_direct_references(command) {
            let mut references = md::CommandReferences::default();
            md::collect_command_references(command, &mut references);
            for (reference, access) in references.into_accesses() {
                if let md::CommandReference::Resource(resource) = reference {
                    insert_access(&mut out, resource, access);
                }
            }
        }
        match command {
            md::Command::SetPipelineState { pipeline } => {
                graphics.pipeline = *pipeline;
                compute.pipeline = *pipeline;
            }
            md::Command::SetDescriptorHeaps { heaps: bound } => {
                heaps = bound.clone();
            }
            md::Command::SetGraphicsRootSignature { root_signature } => {
                graphics.reset();
                graphics.root = *root_signature;
            }
            md::Command::SetComputeRootSignature { root_signature } => {
                compute.reset();
                compute.root = *root_signature;
            }
            md::Command::SetGraphicsRootDescriptorTable {
                root_parameter,
                base,
            } => {
                graphics.tables.insert(*root_parameter, *base);
            }
            md::Command::SetComputeRootDescriptorTable {
                root_parameter,
                base,
            } => {
                compute.tables.insert(*root_parameter, *base);
            }
            md::Command::SetGraphicsRootBufferView {
                root_parameter,
                kind,
                resource,
                ..
            } => {
                if resource.is_none() {
                    graphics.views.remove(root_parameter);
                } else {
                    graphics
                        .views
                        .insert(*root_parameter, (*resource, root_view_access(*kind)));
                }
            }
            md::Command::SetComputeRootBufferView {
                root_parameter,
                kind,
                resource,
                ..
            } => {
                if resource.is_none() {
                    compute.views.remove(root_parameter);
                } else {
                    compute
                        .views
                        .insert(*root_parameter, (*resource, root_view_access(*kind)));
                }
            }
            md::Command::OMSetRenderTargets {
                render_targets,
                depth_stencil,
            } => {
                targets.render_targets = render_targets.clone();
                targets.depth_stencil = *depth_stencil;
            }
            md::Command::ClearDepthStencilView { view, .. }
            | md::Command::ClearRenderTargetView { view, .. } => {
                add_descriptor(descriptors, *view, &mut out);
            }
            md::Command::ClearUnorderedAccessViewUint { gpu_view, .. }
            | md::Command::ClearUnorderedAccessViewFloat { gpu_view, .. } => {
                add_descriptor(descriptors, *gpu_view, &mut out);
            }
            md::Command::ClearState { .. } => {
                graphics.reset_all();
                compute.reset_all();
                targets.clear();
            }
            md::Command::SetStateObject { .. } => {
                graphics.reset_all();
                compute.reset_all();
            }
            md::Command::BeginRenderPass {
                render_targets,
                depth_stencil,
                ..
            } => {
                targets.render_targets = render_targets.iter().map(|target| target.view).collect();
                targets.depth_stencil = depth_stencil.as_ref().map(|depth| depth.view);
                for target in &targets.render_targets {
                    add_descriptor(descriptors, *target, &mut out);
                }
                if let Some(depth) = targets.depth_stencil {
                    add_descriptor(descriptors, depth, &mut out);
                }
            }
            md::Command::EndRenderPass => targets.clear(),
            md::Command::ClearBoundDepthStencilView { .. } => {
                if let Some(depth) = targets.depth_stencil {
                    add_descriptor(descriptors, depth, &mut out);
                }
            }
            md::Command::ClearBoundRenderTargetViews { targets: clears } => {
                for target in clears {
                    if let Some(reference) = targets.render_targets.get(target.slot as usize) {
                        add_descriptor(descriptors, *reference, &mut out);
                    }
                }
            }
            md::Command::DispatchGraph {
                input: md::DispatchGraphInput::MlirProgram(bindings),
            } => {
                for binding in bindings {
                    if let md::MlirProgramBindingValue::GpuDescriptor(reference) = &binding.value {
                        add_descriptor(descriptors, *reference, &mut out);
                    }
                }
            }
            _ => {}
        }
        if let Some((use_graphics, use_compute, write_targets)) =
            action_roots(command, command_signatures)
        {
            if use_graphics {
                graphics.resolve(descriptors, &mut roots, pipeline_access, &mut out);
                graphics.resolve_heaps(descriptors, &heaps, pipeline_access, &mut out);
            }
            if use_compute {
                compute.resolve(descriptors, &mut roots, pipeline_access, &mut out);
                compute.resolve_heaps(descriptors, &heaps, pipeline_access, &mut out);
            }
            if write_targets {
                targets.write(descriptors, &mut out);
            }
        }
    }
    out.retain(|resource, _| !resource.is_none());
    out
}
