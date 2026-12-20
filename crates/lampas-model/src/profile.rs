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

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CounterValue {
    pub counter: PipelineCounter,
    pub value: u64,
}

impl CounterValue {
    pub const fn new(counter: PipelineCounter, value: u64) -> Self {
        Self { counter, value }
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
}

impl GpuProfile {
    pub fn new(spans: Vec<ProfileSpan>) -> Self {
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
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lampas_core::ObjectId;

    #[test]
    fn direct3d_classifies_render_passes_and_actions() {
        assert_eq!(
            direct3d_command(&direct3d::Command::BeginRenderPass {
                render_targets: Vec::new(),
                depth_stencil: None,
                flags: 0,
            }),
            Some(ProfileCommand::PassBegin)
        );
        assert_eq!(
            direct3d_command(&direct3d::Command::EndRenderPass),
            Some(ProfileCommand::PassEnd)
        );
        assert_eq!(
            direct3d_command(&direct3d::Command::Dispatch { x: 1, y: 1, z: 1 }),
            Some(ProfileCommand::Action(ProfileKind::Dispatch))
        );
        assert_eq!(
            direct3d_command(&direct3d::Command::SetComputeRootSignature {
                root_signature: Some(ObjectId::from_raw(1)),
            }),
            None
        );
    }

    #[test]
    fn direct3d11_classifies_draw_dispatch_copy_and_clear() {
        assert_eq!(
            direct3d11_command(&direct3d11::Command::DrawAuto),
            Some(ProfileKind::Draw)
        );
        assert_eq!(
            direct3d11_command(&direct3d11::Command::Dispatch { x: 2, y: 2, z: 1 }),
            Some(ProfileKind::Dispatch)
        );
        assert_eq!(
            direct3d11_command(&direct3d11::Command::CopyResource {
                destination: ObjectId::from_raw(1),
                source: ObjectId::from_raw(2),
            }),
            Some(ProfileKind::Copy)
        );
        assert_eq!(direct3d11_command(&direct3d11::Command::ClearState), None);
    }

    #[test]
    fn metal_classifies_draws_dispatches_copies_and_render_passes() {
        assert_eq!(
            metal_command(&metal::Command::BeginRenderPass(metal::RenderPassDesc {
                color_attachments: Vec::new(),
                depth_attachment: None,
                stencil_attachment: None,
                render_target_width: 0,
                render_target_height: 0,
                render_target_array_length: 0,
                default_raster_sample_count: 0,
                visibility_result_buffer: None,
                encoder_options: 0,
                support_color_attachment_mapping: false,
            })),
            Some(ProfileCommand::PassBegin)
        );
        assert_eq!(
            metal_command(&metal::Command::EndEncoding),
            Some(ProfileCommand::PassEnd)
        );
        assert_eq!(
            metal_command(&metal::Command::DrawMeshThreadgroups {
                threadgroups: [1, 1, 1],
                threads_per_object: [1, 1, 1],
                threads_per_mesh: [1, 1, 1],
            }),
            Some(ProfileCommand::Action(ProfileKind::Draw))
        );
        assert_eq!(
            metal_command(&metal::Command::DispatchThreadsPerTile {
                threads_per_tile: [1, 1, 1],
            }),
            Some(ProfileCommand::Action(ProfileKind::Dispatch))
        );
        assert_eq!(
            metal_command(&metal::Command::CopyBufferToBuffer {
                source: ObjectId::from_raw(1),
                source_offset: 0,
                destination: ObjectId::from_raw(2),
                destination_offset: 0,
                size: 16,
            }),
            Some(ProfileCommand::Action(ProfileKind::Copy))
        );
        assert_eq!(
            metal_command(&metal::Command::FillBuffer {
                buffer: ObjectId::from_raw(1),
                location: 0,
                length: 16,
                value: 0,
            }),
            Some(ProfileCommand::Action(ProfileKind::Clear))
        );
        assert_eq!(
            metal_command(&metal::Command::SetViewport(metal::Viewport {
                origin_x: 0.0,
                origin_y: 0.0,
                width: 1.0,
                height: 1.0,
                znear: 0.0,
                zfar: 1.0,
            })),
            None
        );
    }

    #[test]
    fn gpu_profile_total_excludes_nested_spans() {
        let profile = GpuProfile::new(vec![
            ProfileSpan {
                event: 1,
                kind: ProfileKind::Pass,
                depth: 0,
                pass: None,
                label: "pass".to_owned(),
                nanos: Some(100.0),
                counters: Vec::new(),
            },
            ProfileSpan {
                event: 2,
                kind: ProfileKind::Draw,
                depth: 1,
                pass: Some(1),
                label: "draw".to_owned(),
                nanos: Some(60.0),
                counters: Vec::new(),
            },
            ProfileSpan {
                event: 3,
                kind: ProfileKind::Copy,
                depth: 0,
                pass: None,
                label: "copy".to_owned(),
                nanos: Some(30.0),
                counters: Vec::new(),
            },
            ProfileSpan {
                event: 4,
                kind: ProfileKind::Clear,
                depth: 0,
                pass: None,
                label: "clear".to_owned(),
                nanos: None,
                counters: Vec::new(),
            },
        ]);
        assert_eq!(profile.measured, 3);
        assert_eq!(profile.total_nanos, 130.0);
    }

    #[test]
    fn pipeline_statistics_select_graphics_and_compute_counters() {
        let values = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11];
        let draw = pipeline_statistics(&values, ProfileKind::Draw);
        assert_eq!(draw.len(), 10);
        for (index, counter) in draw.iter().enumerate() {
            assert_eq!(counter.counter, PIPELINE_STATISTICS[index]);
            assert_eq!(counter.value, values[index]);
        }
        assert_eq!(
            pipeline_statistics(&values, ProfileKind::Dispatch),
            vec![CounterValue::new(
                PipelineCounter::ComputeShaderInvocations,
                11
            )]
        );
        assert!(pipeline_statistics(&values, ProfileKind::Pass).is_empty());
        let metal = [1, 2, 3, 4, 5, 6, 7, 8];
        assert_eq!(metal_statistics(&metal, ProfileKind::Draw).len(), 7);
        assert_eq!(
            metal_statistics(&metal, ProfileKind::Dispatch),
            vec![CounterValue::new(
                PipelineCounter::ComputeShaderInvocations,
                8
            )]
        );
    }
}
