use crate::state_override::{BlendFactor, BlendOp, StateOverride, StencilFaceOverride};
use crate::vulkan::object::GraphicsPipeline;
use crate::vulkan::state::DynamicState;
use crate::vulkan::{Rect, Viewport};

fn apply_stencil_face(face: &mut crate::vulkan::StencilOpState, value: StencilFaceOverride) {
    face.fail_op = value.fail.vulkan();
    face.pass_op = value.pass.vulkan();
    face.depth_fail_op = value.zfail.vulkan();
    face.compare_op = value.compare.vulkan();
}

fn apply_blend_factor(factor: &mut u32, value: Option<BlendFactor>) {
    if let Some(value) = value {
        *factor = value.vulkan();
    }
}

fn apply_blend_op(op: &mut u32, value: Option<BlendOp>) {
    if let Some(value) = value {
        *op = value.vulkan();
    }
}

fn resolve_stencil_op(
    state: &StateOverride,
    front: bool,
    fail_op: u32,
    pass_op: u32,
    depth_fail_op: u32,
    compare_op: u32,
) -> (u32, u32, u32, u32) {
    let face = if front {
        state.stencil_front
    } else {
        state.stencil_back
    };
    match face {
        Some(face) => (
            face.fail.vulkan(),
            face.pass.vulkan(),
            face.zfail.vulkan(),
            face.compare.vulkan(),
        ),
        None => (fail_op, pass_op, depth_fail_op, compare_op),
    }
}

impl GraphicsPipeline {
    pub fn apply_state_override(&mut self, state: &StateOverride) {
        if let Some(cull) = state.cull {
            self.cull_mode = cull.vulkan();
        }
        if let Some(front) = state.front_face {
            self.front_face = front.vulkan();
        }
        if let Some(fill) = state.fill_mode {
            self.polygon_mode = fill.vulkan();
        }
        if let Some(topology) = state.topology {
            self.topology = topology.vulkan();
        }
        if let Some(discard) = state.rasterizer_discard {
            let dynamic = crate::vulkan::state::DynamicKind::RasterizerDiscardEnable
                .vulkan()
                .expect("rasterizer discard supports dynamic state");
            if !self.dynamic_states.contains(&dynamic) {
                self.dynamic_states.push(dynamic);
            }
            self.states |= crate::vulkan::object::pipeline_state::DYNAMIC;
            self.rasterizer_discard = false;
            let _ = discard;
        }
        if let Some(bias) = state.depth_bias {
            self.depth_bias_enable = true;
            self.depth_bias = [bias.constant, bias.clamp, bias.slope];
        }
        if let Some(viewport) = state.viewport {
            self.viewports = vec![Viewport {
                x: viewport.x,
                y: viewport.y,
                width: viewport.width,
                height: viewport.height,
                min_depth: viewport.min_depth,
                max_depth: viewport.max_depth,
            }];
        }
        if let Some(scissor) = state.scissor {
            self.scissors = vec![Rect {
                offset: [scissor.left, scissor.top],
                extent: [scissor.width(), scissor.height()],
            }];
        }
        if let Some(enabled) = state.depth_test {
            self.depth_test = enabled;
            if !enabled {
                self.depth_bounds_test = false;
            }
        }
        if let Some(enabled) = state.depth_write {
            self.depth_write = enabled;
        }
        if let Some(compare) = state.depth_compare {
            self.depth_compare = compare.vulkan();
        }
        if let Some(bounds) = state.depth_bounds {
            self.depth_bounds = bounds;
            self.depth_bounds_test = state.depth_test != Some(false);
        }
        if let Some(enabled) = state.stencil_test {
            self.stencil_test = enabled;
        }
        if let Some(mask) = state.stencil_read_mask {
            self.stencil_front.compare_mask = u32::from(mask);
            self.stencil_back.compare_mask = u32::from(mask);
        }
        if let Some(mask) = state.stencil_write_mask {
            self.stencil_front.write_mask = u32::from(mask);
            self.stencil_back.write_mask = u32::from(mask);
        }
        if let Some(reference) = state.stencil_reference {
            self.stencil_front.reference = reference;
            self.stencil_back.reference = reference;
        }
        if let Some(face) = state.stencil_front {
            apply_stencil_face(&mut self.stencil_front, face);
        }
        if let Some(face) = state.stencil_back {
            apply_stencil_face(&mut self.stencil_back, face);
        }
        if let Some(enabled) = state.alpha_to_coverage {
            self.alpha_to_coverage = enabled;
        }
        if let Some(mask) = state.sample_mask {
            self.sample_mask = [mask, 0];
        }
        if let Some(constants) = state.blend_constants {
            self.blend_constants = constants;
        }
        if let Some(op) = state.logic_op {
            self.logic_op_enable = true;
            self.logic_op = op.vulkan();
        }
        for (index, attachment) in self.color_attachments.iter_mut().enumerate() {
            let slot = index as u32;
            if let Some(enabled) = state.blend.resolved(slot) {
                attachment.blend_enable = enabled;
            }
            if let Some(mask) = state.write_mask.resolved(slot) {
                attachment.write_mask = u32::from(mask);
            }
            apply_blend_factor(
                &mut attachment.source_color,
                state.blend_src_color.resolved(slot),
            );
            apply_blend_factor(
                &mut attachment.destination_color,
                state.blend_dst_color.resolved(slot),
            );
            apply_blend_op(
                &mut attachment.color_op,
                state.blend_color_op.resolved(slot),
            );
            apply_blend_factor(
                &mut attachment.source_alpha,
                state.blend_src_alpha.resolved(slot),
            );
            apply_blend_factor(
                &mut attachment.destination_alpha,
                state.blend_dst_alpha.resolved(slot),
            );
            apply_blend_op(
                &mut attachment.alpha_op,
                state.blend_alpha_op.resolved(slot),
            );
        }
        if state.logic_op.is_some() {
            for attachment in &mut self.color_attachments {
                attachment.blend_enable = false;
            }
        }
    }
}

impl StateOverride {
    fn apply_vulkan_dynamic_once(&self, state: DynamicState) -> DynamicState {
        match state {
            DynamicState::CullMode(value) => {
                DynamicState::CullMode(self.cull.map_or(value, |cull| cull.vulkan()))
            }
            DynamicState::FrontFace(value) => {
                DynamicState::FrontFace(self.front_face.map_or(value, |front| front.vulkan()))
            }
            DynamicState::PolygonMode(value) => {
                DynamicState::PolygonMode(self.fill_mode.map_or(value, |fill| fill.vulkan()))
            }
            DynamicState::PrimitiveTopology(value) => DynamicState::PrimitiveTopology(
                self.topology.map_or(value, |topology| topology.vulkan()),
            ),
            DynamicState::RasterizerDiscardEnable(value) => {
                DynamicState::RasterizerDiscardEnable(self.rasterizer_discard.unwrap_or(value))
            }
            DynamicState::DepthTestEnable(value) => {
                DynamicState::DepthTestEnable(self.depth_test.unwrap_or(value))
            }
            DynamicState::DepthWriteEnable(value) => {
                DynamicState::DepthWriteEnable(self.depth_write.unwrap_or(value))
            }
            DynamicState::DepthCompareOp(value) => DynamicState::DepthCompareOp(
                self.depth_compare.map_or(value, |compare| compare.vulkan()),
            ),
            DynamicState::DepthBoundsTestEnable(value) => {
                let enabled = if self.depth_test == Some(false) {
                    false
                } else if self.depth_bounds.is_some() {
                    true
                } else {
                    value
                };
                DynamicState::DepthBoundsTestEnable(enabled)
            }
            DynamicState::DepthBounds { min, max } => match self.depth_bounds {
                Some(bounds) => DynamicState::DepthBounds {
                    min: bounds[0],
                    max: bounds[1],
                },
                None => DynamicState::DepthBounds { min, max },
            },
            DynamicState::DepthBias {
                constant,
                clamp,
                slope,
            } => match self.depth_bias {
                Some(bias) => DynamicState::DepthBias {
                    constant: bias.constant,
                    clamp: bias.clamp,
                    slope: bias.slope,
                },
                None => DynamicState::DepthBias {
                    constant,
                    clamp,
                    slope,
                },
            },
            DynamicState::DepthBias2 {
                constant,
                clamp,
                slope,
                representation,
                exact,
            } => match self.depth_bias {
                Some(bias) => DynamicState::DepthBias2 {
                    constant: bias.constant,
                    clamp: bias.clamp,
                    slope: bias.slope,
                    representation,
                    exact,
                },
                None => DynamicState::DepthBias2 {
                    constant,
                    clamp,
                    slope,
                    representation,
                    exact,
                },
            },
            DynamicState::DepthBiasEnable(value) => DynamicState::DepthBiasEnable(
                state_depth_bias_enabled(self.depth_bias.is_some(), value),
            ),
            DynamicState::StencilTestEnable(value) => {
                DynamicState::StencilTestEnable(self.stencil_test.unwrap_or(value))
            }
            DynamicState::StencilOp {
                faces,
                fail_op,
                pass_op,
                depth_fail_op,
                compare_op,
            } => {
                let front = if faces & 1 != 0 {
                    resolve_stencil_op(self, true, fail_op, pass_op, depth_fail_op, compare_op)
                } else {
                    (fail_op, pass_op, depth_fail_op, compare_op)
                };
                let back = if faces & 2 != 0 {
                    resolve_stencil_op(self, false, fail_op, pass_op, depth_fail_op, compare_op)
                } else {
                    (fail_op, pass_op, depth_fail_op, compare_op)
                };
                let selected = if faces & 1 != 0 { front } else { back };
                DynamicState::StencilOp {
                    faces,
                    fail_op: selected.0,
                    pass_op: selected.1,
                    depth_fail_op: selected.2,
                    compare_op: selected.3,
                }
            }
            DynamicState::StencilCompareMask { faces, mask } => DynamicState::StencilCompareMask {
                faces,
                mask: self.stencil_read_mask.map_or(mask, u32::from),
            },
            DynamicState::StencilWriteMask { faces, mask } => DynamicState::StencilWriteMask {
                faces,
                mask: self.stencil_write_mask.map_or(mask, u32::from),
            },
            DynamicState::StencilReference { faces, reference } => DynamicState::StencilReference {
                faces,
                reference: self.stencil_reference.unwrap_or(reference),
            },
            DynamicState::BlendConstants(values) => {
                DynamicState::BlendConstants(self.blend_constants.unwrap_or(values))
            }
            DynamicState::LogicOp(value) => {
                DynamicState::LogicOp(self.logic_op.map_or(value, |op| op.vulkan()))
            }
            DynamicState::LogicOpEnable(value) => {
                DynamicState::LogicOpEnable(self.logic_op.is_some() || value)
            }
            DynamicState::AlphaToCoverageEnable(value) => {
                DynamicState::AlphaToCoverageEnable(self.alpha_to_coverage.unwrap_or(value))
            }
            DynamicState::SampleMask { samples, masks } => {
                let masks = match self.sample_mask {
                    Some(mask) => {
                        let count = (samples.div_ceil(32).max(1)) as usize;
                        let mut words = vec![0; count];
                        words[0] = mask;
                        words
                    }
                    None => masks,
                };
                DynamicState::SampleMask { samples, masks }
            }
            DynamicState::ColorBlendEnable { first, mut masks } => {
                for (index, mask) in masks.iter_mut().enumerate() {
                    let slot = first.saturating_add(index as u32);
                    if let Some(enabled) = self.blend.resolved(slot) {
                        *mask = u32::from(enabled);
                    }
                }
                if self.logic_op.is_some() {
                    masks.fill(0);
                }
                DynamicState::ColorBlendEnable { first, masks }
            }
            DynamicState::ColorBlendEquation {
                first,
                mut equations,
            } => {
                for (index, equation) in equations.iter_mut().enumerate() {
                    let slot = first.saturating_add(index as u32);
                    apply_blend_factor(
                        &mut equation.source_color,
                        self.blend_src_color.resolved(slot),
                    );
                    apply_blend_factor(
                        &mut equation.destination_color,
                        self.blend_dst_color.resolved(slot),
                    );
                    apply_blend_op(&mut equation.color_op, self.blend_color_op.resolved(slot));
                    apply_blend_factor(
                        &mut equation.source_alpha,
                        self.blend_src_alpha.resolved(slot),
                    );
                    apply_blend_factor(
                        &mut equation.destination_alpha,
                        self.blend_dst_alpha.resolved(slot),
                    );
                    apply_blend_op(&mut equation.alpha_op, self.blend_alpha_op.resolved(slot));
                }
                DynamicState::ColorBlendEquation { first, equations }
            }
            DynamicState::ColorWriteMask { first, mut masks } => {
                for (index, mask) in masks.iter_mut().enumerate() {
                    let slot = first.saturating_add(index as u32);
                    if let Some(value) = self.write_mask.resolved(slot) {
                        *mask = u32::from(value);
                    }
                }
                DynamicState::ColorWriteMask { first, masks }
            }
            DynamicState::ColorWriteEnable { mut enables } => {
                for (index, enable) in enables.iter_mut().enumerate() {
                    if let Some(mask) = self.write_mask.resolved(index as u32) {
                        *enable = u32::from(mask != 0);
                    }
                }
                DynamicState::ColorWriteEnable { enables }
            }
            other => other,
        }
    }

    pub fn apply_vulkan_dynamic(&self, state: DynamicState) -> DynamicState {
        self.apply_vulkan_dynamic_once(state)
    }

    pub fn apply_vulkan_dynamic_states(&self, state: DynamicState) -> Vec<DynamicState> {
        if let DynamicState::StencilOp {
            faces,
            fail_op,
            pass_op,
            depth_fail_op,
            compare_op,
        } = state
            && faces == 3
            && (self.stencil_front.is_some() || self.stencil_back.is_some())
        {
            let front = resolve_stencil_op(self, true, fail_op, pass_op, depth_fail_op, compare_op);
            let back = resolve_stencil_op(self, false, fail_op, pass_op, depth_fail_op, compare_op);
            if front != back {
                return vec![
                    DynamicState::StencilOp {
                        faces: 1,
                        fail_op: front.0,
                        pass_op: front.1,
                        depth_fail_op: front.2,
                        compare_op: front.3,
                    },
                    DynamicState::StencilOp {
                        faces: 2,
                        fail_op: back.0,
                        pass_op: back.1,
                        depth_fail_op: back.2,
                        compare_op: back.3,
                    },
                ];
            }
        }
        vec![self.apply_vulkan_dynamic_once(state)]
    }
}

fn state_depth_bias_enabled(overridden: bool, value: bool) -> bool {
    overridden || value
}
