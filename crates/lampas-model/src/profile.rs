use std::collections::BTreeMap;

use crate::direct3d;
use crate::direct3d11;
use crate::metal;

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

pub fn direct3d_command(command: &direct3d::Command) -> Option<ProfileCommand> {
    let kind = match command {
        direct3d::Command::DrawInstanced { .. }
        | direct3d::Command::DrawIndexedInstanced { .. } => ProfileKind::Draw,
        direct3d::Command::Dispatch { .. }
        | direct3d::Command::DispatchMesh { .. }
        | direct3d::Command::DispatchRays { .. }
        | direct3d::Command::DispatchGraph { .. } => ProfileKind::Dispatch,
        direct3d::Command::ClearDepthStencilView { .. }
        | direct3d::Command::ClearRenderTargetView { .. }
        | direct3d::Command::ClearUnorderedAccessViewUint { .. }
        | direct3d::Command::ClearUnorderedAccessViewFloat { .. }
        | direct3d::Command::ClearBoundDepthStencilView { .. }
        | direct3d::Command::ClearBoundRenderTargetViews { .. }
        | direct3d::Command::ClearTextureSubresources { .. } => ProfileKind::Clear,
        direct3d::Command::CopyBufferRegion { .. }
        | direct3d::Command::CopyResource { .. }
        | direct3d::Command::CopyTextureRegion { .. }
        | direct3d::Command::CopyTiles { .. }
        | direct3d::Command::ResolveSubresource { .. }
        | direct3d::Command::ResolveQueryData { .. }
        | direct3d::Command::ResolveSubresourceRegion { .. }
        | direct3d::Command::AtomicCopyBuffer { .. }
        | direct3d::Command::DiscardResource { .. }
        | direct3d::Command::CopyBufferRegions { .. }
        | direct3d::Command::CopyTextureRegions { .. }
        | direct3d::Command::CopyResources { .. }
        | direct3d::Command::CopyTilesAsync { .. }
        | direct3d::Command::ResolveSubresourceRegionAsync { .. }
        | direct3d::Command::ResolveQueryDataAsync { .. }
        | direct3d::Command::FillBuffers { .. }
        | direct3d::Command::CopyDescriptors { .. } => ProfileKind::Copy,
        direct3d::Command::BeginRenderPass { .. } => return Some(ProfileCommand::PassBegin),
        direct3d::Command::EndRenderPass => return Some(ProfileCommand::PassEnd),
        _ => return None,
    };
    Some(ProfileCommand::Action(kind))
}

pub fn direct3d11_command(command: &direct3d11::Command) -> Option<ProfileKind> {
    let kind = match command {
        direct3d11::Command::Draw { .. }
        | direct3d11::Command::DrawIndexed { .. }
        | direct3d11::Command::DrawInstanced { .. }
        | direct3d11::Command::DrawIndexedInstanced { .. }
        | direct3d11::Command::DrawAuto
        | direct3d11::Command::DrawInstancedIndirect { .. }
        | direct3d11::Command::DrawIndexedInstancedIndirect { .. } => ProfileKind::Draw,
        direct3d11::Command::Dispatch { .. } | direct3d11::Command::DispatchIndirect { .. } => {
            ProfileKind::Dispatch
        }
        direct3d11::Command::ClearRenderTargetView { .. }
        | direct3d11::Command::ClearDepthStencilView { .. }
        | direct3d11::Command::ClearUnorderedAccessViewUint { .. }
        | direct3d11::Command::ClearUnorderedAccessViewFloat { .. }
        | direct3d11::Command::ClearView { .. } => ProfileKind::Clear,
        direct3d11::Command::CopyStructureCount { .. }
        | direct3d11::Command::CopyResource { .. }
        | direct3d11::Command::CopySubresourceRegion { .. }
        | direct3d11::Command::CopySubresourceRegion1 { .. }
        | direct3d11::Command::UpdateSubresource { .. }
        | direct3d11::Command::UpdateSubresource1 { .. }
        | direct3d11::Command::MapWrite { .. }
        | direct3d11::Command::ResolveSubresource { .. }
        | direct3d11::Command::GenerateMips(_)
        | direct3d11::Command::CopyTiles { .. }
        | direct3d11::Command::UpdateTiles { .. }
        | direct3d11::Command::WriteSubresource { .. } => ProfileKind::Copy,
        _ => return None,
    };
    Some(kind)
}

pub fn metal_command(command: &metal::Command) -> Option<ProfileCommand> {
    let kind = match command {
        metal::Command::DrawPrimitives(_)
        | metal::Command::DrawIndexedPrimitives(_)
        | metal::Command::DrawPatches(_)
        | metal::Command::DrawIndexedPatches(_)
        | metal::Command::DrawPrimitivesIndirect { .. }
        | metal::Command::DrawIndexedPrimitivesIndirect { .. }
        | metal::Command::DrawMeshThreadgroups { .. }
        | metal::Command::DrawMeshThreads { .. }
        | metal::Command::DrawMeshThreadgroupsIndirect { .. } => ProfileKind::Draw,
        metal::Command::DispatchThreadgroups { .. }
        | metal::Command::DispatchThreads { .. }
        | metal::Command::DispatchThreadgroupsIndirect { .. }
        | metal::Command::DispatchThreadsIndirect { .. }
        | metal::Command::DispatchThreadsPerTile { .. } => ProfileKind::Dispatch,
        metal::Command::CopyBufferToBuffer { .. }
        | metal::Command::CopyTextureToTexture { .. }
        | metal::Command::CopyTextureToBuffer { .. }
        | metal::Command::CopyBufferToTexture { .. }
        | metal::Command::CopyTextureWhole { .. }
        | metal::Command::CopyTextureSlices { .. }
        | metal::Command::GenerateMipmaps { .. } => ProfileKind::Copy,
        metal::Command::FillBuffer { .. } => ProfileKind::Clear,
        metal::Command::BeginRenderPass(_) => return Some(ProfileCommand::PassBegin),
        metal::Command::EndEncoding => return Some(ProfileCommand::PassEnd),
        _ => return None,
    };
    Some(ProfileCommand::Action(kind))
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

pub const METAL_STATISTICS: [PipelineCounter; 8] = [
    PipelineCounter::TessellationControlShaderPatches,
    PipelineCounter::VertexShaderInvocations,
    PipelineCounter::TessellationEvaluationShaderInvocations,
    PipelineCounter::ClippingInvocations,
    PipelineCounter::ClippingPrimitives,
    PipelineCounter::FragmentShaderInvocations,
    PipelineCounter::FragmentsPassed,
    PipelineCounter::ComputeShaderInvocations,
];

pub fn metal_statistics(values: &[u64; 8], kind: ProfileKind) -> Vec<CounterValue> {
    match kind {
        ProfileKind::Draw => METAL_STATISTICS[..7]
            .iter()
            .zip(values[..7].iter())
            .map(|(counter, value)| CounterValue::new(*counter, *value))
            .collect(),
        ProfileKind::Dispatch => vec![CounterValue::new(
            PipelineCounter::ComputeShaderInvocations,
            values[7],
        )],
        ProfileKind::Pass | ProfileKind::Copy | ProfileKind::Clear => Vec::new(),
    }
}

pub fn metal_stage_utilization(values: &[u64; 6]) -> Vec<CounterValue> {
    const NAMES: [&str; 6] = [
        "stage total cycles",
        "stage vertex cycles",
        "stage tessellation cycles",
        "stage post-tessellation vertex cycles",
        "stage fragment cycles",
        "stage render target cycles",
    ];
    NAMES
        .iter()
        .zip(values.iter())
        .map(|(name, value)| CounterValue::named(*name, *value))
        .collect()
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
