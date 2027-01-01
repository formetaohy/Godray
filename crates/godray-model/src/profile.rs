use std::collections::BTreeMap;

use crate::d3d11;
use crate::d3d12;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProfileKind {
    Pass,
    Draw,
    Dispatch,
    Copy,
    Clear,
}

impl ProfileKind {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Pass => "pass",
            Self::Draw => "draw",
            Self::Dispatch => "dispatch",
            Self::Copy => "copy",
            Self::Clear => "clear",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProfileCommand {
    Action(ProfileKind),
    PassBegin,
    PassEnd,
}

pub fn direct3d_command(command: &d3d12::Command) -> Option<ProfileCommand> {
    let kind = match command {
        d3d12::Command::DrawInstanced { .. } | d3d12::Command::DrawIndexedInstanced { .. } => {
            ProfileKind::Draw
        }
        d3d12::Command::Dispatch { .. }
        | d3d12::Command::DispatchMesh { .. }
        | d3d12::Command::DispatchRays { .. }
        | d3d12::Command::DispatchGraph { .. } => ProfileKind::Dispatch,
        d3d12::Command::ClearDepthStencilView { .. }
        | d3d12::Command::ClearRenderTargetView { .. }
        | d3d12::Command::ClearUnorderedAccessViewUint { .. }
        | d3d12::Command::ClearUnorderedAccessViewFloat { .. }
        | d3d12::Command::ClearBoundDepthStencilView { .. }
        | d3d12::Command::ClearBoundRenderTargetViews { .. }
        | d3d12::Command::ClearTextureSubresources { .. } => ProfileKind::Clear,
        d3d12::Command::CopyBufferRegion { .. }
        | d3d12::Command::CopyResource { .. }
        | d3d12::Command::CopyTextureRegion { .. }
        | d3d12::Command::CopyTiles { .. }
        | d3d12::Command::ResolveSubresource { .. }
        | d3d12::Command::ResolveQueryData { .. }
        | d3d12::Command::ResolveSubresourceRegion { .. }
        | d3d12::Command::AtomicCopyBuffer { .. }
        | d3d12::Command::DiscardResource { .. }
        | d3d12::Command::CopyBufferRegions { .. }
        | d3d12::Command::CopyTextureRegions { .. }
        | d3d12::Command::CopyResources { .. }
        | d3d12::Command::CopyTilesAsync { .. }
        | d3d12::Command::ResolveSubresourceRegionAsync { .. }
        | d3d12::Command::ResolveQueryDataAsync { .. }
        | d3d12::Command::FillBuffers { .. }
        | d3d12::Command::CopyDescriptors { .. } => ProfileKind::Copy,
        d3d12::Command::BeginRenderPass { .. } => return Some(ProfileCommand::PassBegin),
        d3d12::Command::EndRenderPass => return Some(ProfileCommand::PassEnd),
        _ => return None,
    };
    Some(ProfileCommand::Action(kind))
}

pub fn direct3d11_command(command: &d3d11::Command) -> Option<ProfileKind> {
    let kind = match command {
        d3d11::Command::Draw { .. }
        | d3d11::Command::DrawIndexed { .. }
        | d3d11::Command::DrawInstanced { .. }
        | d3d11::Command::DrawIndexedInstanced { .. }
        | d3d11::Command::DrawAuto
        | d3d11::Command::DrawInstancedIndirect { .. }
        | d3d11::Command::DrawIndexedInstancedIndirect { .. } => ProfileKind::Draw,
        d3d11::Command::Dispatch { .. } | d3d11::Command::DispatchIndirect { .. } => {
            ProfileKind::Dispatch
        }
        d3d11::Command::ClearRenderTargetView { .. }
        | d3d11::Command::ClearDepthStencilView { .. }
        | d3d11::Command::ClearUnorderedAccessViewUint { .. }
        | d3d11::Command::ClearUnorderedAccessViewFloat { .. }
        | d3d11::Command::ClearView { .. } => ProfileKind::Clear,
        d3d11::Command::CopyStructureCount { .. }
        | d3d11::Command::CopyResource { .. }
        | d3d11::Command::CopySubresourceRegion { .. }
        | d3d11::Command::CopySubresourceRegion1 { .. }
        | d3d11::Command::UpdateSubresource { .. }
        | d3d11::Command::UpdateSubresource1 { .. }
        | d3d11::Command::MapWrite { .. }
        | d3d11::Command::ResolveSubresource { .. }
        | d3d11::Command::GenerateMips(_)
        | d3d11::Command::CopyTiles { .. }
        | d3d11::Command::UpdateTiles { .. }
        | d3d11::Command::WriteSubresource { .. } => ProfileKind::Copy,
        _ => return None,
    };
    Some(kind)
}

#[derive(Clone, Debug, PartialEq)]
pub struct ProfileSpan {
    pub event: u32,
    pub kind: ProfileKind,
    pub depth: u32,
    pub pass: Option<u32>,
    pub label: String,
    pub nanos: Option<f64>,
    pub counters: Vec<CounterValue>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ProfileSample {
    pub event: u32,
    pub nanos: Option<f64>,
    pub counters: Vec<CounterValue>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum PipelineCounter {
    InputAssemblyVertices,
    InputAssemblyPrimitives,
    VertexShaderInvocations,
    GeometryShaderInvocations,
    GeometryShaderPrimitives,
    ClippingInvocations,
    ClippingPrimitives,
    FragmentShaderInvocations,
    TessellationControlShaderPatches,
    TessellationEvaluationShaderInvocations,
    ComputeShaderInvocations,
    FragmentsPassed,
}

impl PipelineCounter {
    pub const fn name(self) -> &'static str {
        match self {
            Self::InputAssemblyVertices => "input assembly vertices",
            Self::InputAssemblyPrimitives => "input assembly primitives",
            Self::VertexShaderInvocations => "vertex shader invocations",
            Self::GeometryShaderInvocations => "geometry shader invocations",
            Self::GeometryShaderPrimitives => "geometry shader primitives",
            Self::ClippingInvocations => "clipping invocations",
            Self::ClippingPrimitives => "clipping primitives",
            Self::FragmentShaderInvocations => "fragment shader invocations",
            Self::TessellationControlShaderPatches => "tessellation control shader patches",
            Self::TessellationEvaluationShaderInvocations => {
                "tessellation evaluation shader invocations"
            }
            Self::ComputeShaderInvocations => "compute shader invocations",
            Self::FragmentsPassed => "fragments passed",
        }
    }
}

pub const PIPELINE_STATISTICS: [PipelineCounter; 11] = [
    PipelineCounter::InputAssemblyVertices,
    PipelineCounter::InputAssemblyPrimitives,
    PipelineCounter::VertexShaderInvocations,
    PipelineCounter::GeometryShaderInvocations,
    PipelineCounter::GeometryShaderPrimitives,
    PipelineCounter::ClippingInvocations,
    PipelineCounter::ClippingPrimitives,
    PipelineCounter::FragmentShaderInvocations,
    PipelineCounter::TessellationControlShaderPatches,
    PipelineCounter::TessellationEvaluationShaderInvocations,
    PipelineCounter::ComputeShaderInvocations,
];

#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum CounterId {
    Pipeline(PipelineCounter),
    Named(String),
}

impl CounterId {
    pub fn name(&self) -> &str {
        match self {
            Self::Pipeline(counter) => counter.name(),
            Self::Named(name) => name,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CounterValue {
    pub counter: CounterId,
    pub value: u64,
}

impl CounterValue {
    pub const fn new(counter: PipelineCounter, value: u64) -> Self {
        Self {
            counter: CounterId::Pipeline(counter),
            value,
        }
    }

    pub fn named(name: impl Into<String>, value: u64) -> Self {
        Self {
            counter: CounterId::Named(name.into()),
            value,
        }
    }

    pub fn name(&self) -> &str {
        self.counter.name()
    }
}

pub fn pipeline_statistics(values: &[u64; 11], kind: ProfileKind) -> Vec<CounterValue> {
    match kind {
        ProfileKind::Draw => PIPELINE_STATISTICS[..10]
            .iter()
            .zip(values[..10].iter())
            .map(|(counter, value)| CounterValue::new(*counter, *value))
            .collect(),
        ProfileKind::Dispatch => vec![CounterValue::new(
            PipelineCounter::ComputeShaderInvocations,
            values[10],
        )],
        ProfileKind::Pass | ProfileKind::Copy | ProfileKind::Clear => Vec::new(),
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct GpuProfile {
    pub spans: Vec<ProfileSpan>,
    pub total_nanos: f64,
    pub measured: usize,
    pub diagnostics: Vec<String>,
}

impl GpuProfile {
    pub fn new(mut spans: Vec<ProfileSpan>) -> Self {
        aggregate_pass_counters(&mut spans);
        let mut total_nanos = 0.0;
        let mut measured = 0usize;
        for span in &spans {
            if let Some(nanos) = span.nanos {
                measured += 1;
                if span.pass.is_none() {
                    total_nanos += nanos;
                }
            }
        }
        Self {
            spans,
            total_nanos,
            measured,
            diagnostics: Vec::new(),
        }
    }

    pub fn with_diagnostics(mut self, diagnostics: impl IntoIterator<Item = String>) -> Self {
        self.diagnostics.extend(diagnostics);
        self
    }
}

fn aggregate_pass_counters(spans: &mut [ProfileSpan]) {
    let pass_events: BTreeMap<u32, usize> = spans
        .iter()
        .enumerate()
        .filter(|(_, span)| span.kind == ProfileKind::Pass)
        .map(|(index, span)| (span.event, index))
        .collect();
    if pass_events.is_empty() {
        return;
    }
    let mut children: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for (index, span) in spans.iter().enumerate() {
        if let Some(pass) = span.pass
            && let Some(&parent) = pass_events.get(&pass)
        {
            children.entry(parent).or_default().push(index);
        }
    }
    let mut passes: Vec<usize> = pass_events.values().copied().collect();
    passes.sort_by_key(|&index| std::cmp::Reverse(spans[index].depth));
    for index in passes {
        let mut merged = spans[index].counters.clone();
        if let Some(entries) = children.get(&index) {
            for &child in entries {
                for counter in &spans[child].counters {
                    if let Some(existing) = merged
                        .iter_mut()
                        .find(|candidate| candidate.counter == counter.counter)
                    {
                        existing.value = existing.value.saturating_add(counter.value);
                    } else {
                        merged.push(counter.clone());
                    }
                }
            }
        }
        spans[index].counters = merged;
    }
}
