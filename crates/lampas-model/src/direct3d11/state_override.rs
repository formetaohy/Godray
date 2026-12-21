use crate::state_override::{StateOverride, StencilFaceOverride};

use super::pipeline::{
    BlendDesc, DepthStencilDesc, RasterizerDesc, RenderTargetBlendDesc, StateObject, StencilOpDesc,
};

fn slot_specific(state: &StateOverride) -> bool {
    state.blend.has_slot_specific()
        || state.write_mask.has_slot_specific()
        || state.blend_src_color.has_slot_specific()
        || state.blend_dst_color.has_slot_specific()
        || state.blend_color_op.has_slot_specific()
        || state.blend_src_alpha.has_slot_specific()
        || state.blend_dst_alpha.has_slot_specific()
        || state.blend_alpha_op.has_slot_specific()
}

fn apply_blend_target(desc: &mut RenderTargetBlendDesc, state: &StateOverride, slot: u32) {
    if let Some(enabled) = state.blend.resolved(slot) {
        desc.blend_enable = enabled;
    }
    if let Some(mask) = state.write_mask.resolved(slot) {
        desc.render_target_write_mask = mask;
    }
    if let Some(factor) = state.blend_src_color.resolved(slot) {
        desc.src_blend = factor.direct3d();
    }
    if let Some(factor) = state.blend_dst_color.resolved(slot) {
        desc.dest_blend = factor.direct3d();
    }
    if let Some(op) = state.blend_color_op.resolved(slot) {
        desc.blend_op = op.direct3d();
    }
    if let Some(factor) = state.blend_src_alpha.resolved(slot) {
        desc.src_blend_alpha = factor.direct3d();
    }
    if let Some(factor) = state.blend_dst_alpha.resolved(slot) {
        desc.dest_blend_alpha = factor.direct3d();
    }
    if let Some(op) = state.blend_alpha_op.resolved(slot) {
        desc.blend_op_alpha = op.direct3d();
    }
    if let Some(op) = state.logic_op {
        desc.logic_op_enable = slot == 0;
        desc.logic_op = op.direct3d();
        desc.blend_enable = false;
    }
}

fn apply_stencil_face(face: &mut StencilOpDesc, value: StencilFaceOverride) {
    face.stencil_fail_op = value.fail.direct3d();
    face.stencil_pass_op = value.pass.direct3d();
    face.stencil_depth_fail_op = value.zfail.direct3d();
    face.stencil_func = value.compare.direct3d();
}

impl RasterizerDesc {
    pub fn apply_state_override(&mut self, state: &StateOverride) {
        if let Some(cull) = state.cull {
            self.cull_mode = cull.direct3d();
        }
        if let Some(fill) = state.fill_mode {
            self.fill_mode = fill.direct3d();
        }
        if let Some(front) = state.front_face {
            self.front_counter_clockwise = front.direct3d_ccw();
        }
        if let Some(bias) = state.depth_bias {
            self.depth_bias = bias.constant.round() as i32;
            self.depth_bias_clamp = bias.clamp;
            self.slope_scaled_depth_bias = bias.slope;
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
        if let Some(mask) = state.stencil_read_mask {
            self.stencil_read_mask = mask;
        }
        if let Some(mask) = state.stencil_write_mask {
            self.stencil_write_mask = mask;
        }
        if let Some(face) = state.stencil_front {
            apply_stencil_face(&mut self.front_face, face);
        }
        if let Some(face) = state.stencil_back {
            apply_stencil_face(&mut self.back_face, face);
        }
    }
}

impl BlendDesc {
    pub fn apply_state_override(&mut self, state: &StateOverride) {
        if !state.has_blend_override() {
            return;
        }
        if !self.independent_blend_enable && slot_specific(state) {
            self.independent_blend_enable = true;
            let base = self.render_targets[0];
            self.render_targets = [base; 8];
        }
        if let Some(enabled) = state.alpha_to_coverage {
            self.alpha_to_coverage_enable = enabled;
        }
        for (index, target) in self.render_targets.iter_mut().enumerate() {
            apply_blend_target(target, state, index as u32);
        }
        if state.logic_op.is_some() {
            self.independent_blend_enable = false;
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
