use crate::direct3d;
use crate::direct3d11;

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

#[derive(Clone, Debug, PartialEq)]
pub struct ProfileSpan {
    pub event: u32,
    pub kind: ProfileKind,
    pub depth: u32,
    pub pass: Option<u32>,
    pub label: String,
    pub nanos: Option<f64>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ProfileSample {
    pub event: u32,
    pub nanos: Option<f64>,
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
    fn gpu_profile_total_excludes_nested_spans() {
        let profile = GpuProfile::new(vec![
            ProfileSpan {
                event: 1,
                kind: ProfileKind::Pass,
                depth: 0,
                pass: None,
                label: "pass".to_owned(),
                nanos: Some(100.0),
            },
            ProfileSpan {
                event: 2,
                kind: ProfileKind::Draw,
                depth: 1,
                pass: Some(1),
                label: "draw".to_owned(),
                nanos: Some(60.0),
            },
            ProfileSpan {
                event: 3,
                kind: ProfileKind::Copy,
                depth: 0,
                pass: None,
                label: "copy".to_owned(),
                nanos: Some(30.0),
            },
            ProfileSpan {
                event: 4,
                kind: ProfileKind::Clear,
                depth: 0,
                pass: None,
                label: "clear".to_owned(),
                nanos: None,
            },
        ]);
        assert_eq!(profile.measured, 3);
        assert_eq!(profile.total_nanos, 130.0);
    }
}
