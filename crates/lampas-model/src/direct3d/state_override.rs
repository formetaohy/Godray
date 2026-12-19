use crate::state_override::StateOverride;

use super::pipeline::{
    BlendDesc, DepthStencilDesc, DepthStencilDesc1, DepthStencilDesc2, GraphicsPipeline,
    PipelineDesc, PipelineSubobject, RasterizerDesc, RasterizerDesc1, RasterizerDesc2,
    default_blend_state, default_depth_stencil_state, default_rasterizer_state,
};
use super::state_object::{StateObjectDesc, StateSubobject};

fn apply_blend(blend: &mut BlendDesc, state: &StateOverride) {
    if state.blend.is_empty() && state.write_mask.is_empty() {
        return;
    }
    if !blend.independent_blend_enable
        && (state.blend.has_slot_specific() || state.write_mask.has_slot_specific())
    {
        blend.independent_blend_enable = true;
        let base = blend.render_targets[0];
        blend.render_targets = [base; 8];
    }
    for (index, target) in blend.render_targets.iter_mut().enumerate() {
        let slot = index as u32;
        if let Some(enabled) = state.blend.resolved(slot) {
            target.blend_enable = enabled;
        }
        if let Some(mask) = state.write_mask.resolved(slot) {
            target.render_target_write_mask = mask;
        }
    }
}

fn apply_depth_stencil(
    state: &StateOverride,
    depth_enable: &mut bool,
    depth_write_mask: &mut u32,
    depth_func: &mut u32,
    stencil_enable: &mut bool,
) {
    if let Some(enabled) = state.depth_test {
        *depth_enable = enabled;
    }
    if let Some(enabled) = state.depth_write {
        *depth_write_mask = u32::from(enabled);
    }
    if let Some(compare) = state.depth_compare {
        *depth_func = compare.direct3d();
    }
    if let Some(enabled) = state.stencil_test {
        *stencil_enable = enabled;
    }
}

fn apply_rasterizer_cull(state: &StateOverride, cull_mode: &mut u32) {
    if let Some(cull) = state.cull {
        *cull_mode = cull.direct3d();
    }
}

fn apply_subobject(
    subobject: &mut PipelineSubobject,
    state: &StateOverride,
    found: &mut [bool; 3],
) {
    match subobject {
        PipelineSubobject::Rasterizer(rasterizer) => {
            apply_rasterizer_cull(state, &mut rasterizer.cull_mode);
            found[0] = true;
        }
        PipelineSubobject::Rasterizer1(rasterizer) => {
            apply_rasterizer_cull(state, &mut rasterizer.cull_mode);
            found[0] = true;
        }
        PipelineSubobject::Rasterizer2(rasterizer) => {
            apply_rasterizer_cull(state, &mut rasterizer.cull_mode);
            found[0] = true;
        }
        PipelineSubobject::DepthStencil(depth) => {
            apply_depth_stencil(
                state,
                &mut depth.depth_enable,
                &mut depth.depth_write_mask,
                &mut depth.depth_func,
                &mut depth.stencil_enable,
            );
            found[1] = true;
        }
        PipelineSubobject::DepthStencil1(depth) => {
            apply_depth_stencil(
                state,
                &mut depth.depth_enable,
                &mut depth.depth_write_mask,
                &mut depth.depth_func,
                &mut depth.stencil_enable,
            );
            found[1] = true;
        }
        PipelineSubobject::DepthStencil2(depth) => {
            apply_depth_stencil(
                state,
                &mut depth.depth_enable,
                &mut depth.depth_write_mask,
                &mut depth.depth_func,
                &mut depth.stencil_enable,
            );
            found[1] = true;
        }
        PipelineSubobject::Blend(blend) => {
            apply_blend(blend, state);
            found[2] = true;
        }
        _ => {}
    }
}

fn has_depth_override(state: &StateOverride) -> bool {
    state.depth_test.is_some()
        || state.depth_write.is_some()
        || state.depth_compare.is_some()
        || state.stencil_test.is_some()
}

fn has_blend_override(state: &StateOverride) -> bool {
    !state.blend.is_empty() || !state.write_mask.is_empty()
}

fn default_subobject(kind: usize, state: &StateOverride) -> PipelineSubobject {
    match kind {
        0 => {
            let mut desc: RasterizerDesc = default_rasterizer_state();
            apply_rasterizer_cull(state, &mut desc.cull_mode);
            PipelineSubobject::Rasterizer(desc)
        }
        1 => {
            let mut desc: DepthStencilDesc = default_depth_stencil_state();
            apply_depth_stencil(
                state,
                &mut desc.depth_enable,
                &mut desc.depth_write_mask,
                &mut desc.depth_func,
                &mut desc.stencil_enable,
            );
            PipelineSubobject::DepthStencil(desc)
        }
        _ => {
            let mut desc: BlendDesc = default_blend_state();
            apply_blend(&mut desc, state);
            PipelineSubobject::Blend(Box::new(desc))
        }
    }
}

impl GraphicsPipeline {
    pub fn apply_state_override(&mut self, state: &StateOverride) {
        if state.is_empty() {
            return;
        }
        apply_blend(&mut self.blend_state, state);
        apply_rasterizer_cull(state, &mut self.rasterizer_state.cull_mode);
        apply_depth_stencil(
            state,
            &mut self.depth_stencil_state.depth_enable,
            &mut self.depth_stencil_state.depth_write_mask,
            &mut self.depth_stencil_state.depth_func,
            &mut self.depth_stencil_state.stencil_enable,
        );
        self.cached_pso.clear();
    }
}

impl PipelineDesc {
    pub fn apply_state_override(&mut self, state: &StateOverride) {
        if state.is_empty() {
            return;
        }
        match self {
            Self::Graphics(graphics) => graphics.apply_state_override(state),
            Self::Compute(_) => {}
            Self::Stream(stream) => {
                let compute_only = {
                    let graphics = stream.subobjects.iter().any(|subobject| {
                        matches!(
                            subobject,
                            PipelineSubobject::VertexShader(bytes)
                                | PipelineSubobject::PixelShader(bytes)
                                | PipelineSubobject::DomainShader(bytes)
                                | PipelineSubobject::HullShader(bytes)
                                | PipelineSubobject::GeometryShader(bytes)
                                | PipelineSubobject::AmplificationShader(bytes)
                                | PipelineSubobject::MeshShader(bytes)
                                if !bytes.is_empty()
                        )
                    });
                    !graphics
                        && stream.subobjects.iter().any(|subobject| {
                            matches!(subobject, PipelineSubobject::ComputeShader(bytes) if !bytes.is_empty())
                        })
                };
                if compute_only {
                    return;
                }
                stream
                    .subobjects
                    .retain(|subobject| !matches!(subobject, PipelineSubobject::CachedPso(_)));
                let mut found = [false; 3];
                for subobject in &mut stream.subobjects {
                    apply_subobject(subobject, state, &mut found);
                }
                let wanted = [
                    state.cull.is_some(),
                    has_depth_override(state),
                    has_blend_override(state),
                ];
                for kind in 0..3 {
                    if wanted[kind] && !found[kind] {
                        stream.subobjects.push(default_subobject(kind, state));
                    }
                }
            }
        }
    }
}

impl StateObjectDesc {
    pub fn apply_state_override(&mut self, state: &StateOverride) {
        if state.is_empty() {
            return;
        }
        let mut found = [false; 3];
        for subobject in &mut self.subobjects {
            if let StateSubobject::Graphics(graphics) = subobject {
                apply_subobject(graphics, state, &mut found);
            }
        }
        if !self.has_graphics_program() {
            return;
        }
        let wanted = [
            state.cull.is_some(),
            has_depth_override(state),
            has_blend_override(state),
        ];
        for kind in 0..3 {
            if wanted[kind] && !found[kind] {
                let index = self.subobjects.len() as u32;
                self.subobjects
                    .push(StateSubobject::Graphics(Box::new(default_subobject(
                        kind, state,
                    ))));
                for subobject in &mut self.subobjects {
                    match subobject {
                        StateSubobject::GenericProgram { subobjects, .. }
                        | StateSubobject::PartialGraphicsProgram { subobjects, .. } => {
                            subobjects.push(index);
                        }
                        _ => {}
                    }
                }
            }
        }
    }
}

impl RasterizerDesc1 {
    pub fn apply_state_override(&mut self, state: &StateOverride) {
        apply_rasterizer_cull(state, &mut self.cull_mode);
    }
}

impl RasterizerDesc2 {
    pub fn apply_state_override(&mut self, state: &StateOverride) {
        apply_rasterizer_cull(state, &mut self.cull_mode);
    }
}

impl DepthStencilDesc1 {
    pub fn apply_state_override(&mut self, state: &StateOverride) {
        apply_depth_stencil(
            state,
            &mut self.depth_enable,
            &mut self.depth_write_mask,
            &mut self.depth_func,
            &mut self.stencil_enable,
        );
    }
}

impl DepthStencilDesc2 {
    pub fn apply_state_override(&mut self, state: &StateOverride) {
        apply_depth_stencil(
            state,
            &mut self.depth_enable,
            &mut self.depth_write_mask,
            &mut self.depth_func,
            &mut self.stencil_enable,
        );
    }
}
