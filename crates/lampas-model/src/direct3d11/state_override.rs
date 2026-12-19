use crate::state_override::StateOverride;

use super::pipeline::{
    BlendDesc, DepthStencilDesc, RasterizerDesc, RenderTargetBlendDesc, StateObject,
};

fn apply_blend_target(desc: &mut RenderTargetBlendDesc, state: &StateOverride, slot: u32) {
    if let Some(enabled) = state.blend.resolved(slot) {
        desc.blend_enable = enabled;
    }
    if let Some(mask) = state.write_mask.resolved(slot) {
        desc.render_target_write_mask = mask;
    }
}

impl RasterizerDesc {
    pub fn apply_state_override(&mut self, state: &StateOverride) {
        if let Some(cull) = state.cull {
            self.cull_mode = cull.direct3d();
        }
    }
}

impl DepthStencilDesc {
    pub fn apply_state_override(&mut self, state: &StateOverride) {
        if let Some(enabled) = state.depth_test {
            self.depth_enable = enabled;
        }
        if let Some(enabled) = state.depth_write {
            self.depth_write_mask = u32::from(enabled);
        }
        if let Some(compare) = state.depth_compare {
            self.depth_func = compare.direct3d();
        }
        if let Some(enabled) = state.stencil_test {
            self.stencil_enable = enabled;
        }
    }
}

impl BlendDesc {
    pub fn apply_state_override(&mut self, state: &StateOverride) {
        if state.blend.is_empty() && state.write_mask.is_empty() {
            return;
        }
        if !self.independent_blend_enable
            && (state.blend.has_slot_specific() || state.write_mask.has_slot_specific())
        {
            self.independent_blend_enable = true;
            let base = self.render_targets[0];
            self.render_targets = [base; 8];
        }
        for (index, target) in self.render_targets.iter_mut().enumerate() {
            apply_blend_target(target, state, index as u32);
        }
    }
}

impl StateObject {
    pub fn apply_state_override(&mut self, state: &StateOverride) {
        match self {
            Self::Rasterizer(desc) => desc.apply_state_override(state),
            Self::DepthStencil(desc) => desc.apply_state_override(state),
            Self::Blend(desc) => desc.apply_state_override(state),
            Self::Sampler(_) => {}
        }
    }
}
