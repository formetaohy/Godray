use crate::state_override::{StateOverride, StencilFaceOverride, metal_color_write_mask};

use super::pipeline::{
    BLEND_STATE_DISABLED, BLEND_STATE_ENABLED, ColorAttachmentDesc, DepthStencilDesc,
    RenderPipelineDesc, StencilDesc,
};

fn apply_color_attachments(attachments: &mut [Option<ColorAttachmentDesc>], state: &StateOverride) {
    for (index, attachment) in attachments.iter_mut().enumerate() {
        let Some(attachment) = attachment else {
            continue;
        };
        let slot = index as u32;
        if let Some(enabled) = state.blend.resolved(slot) {
            attachment.blending_state = if enabled {
                BLEND_STATE_ENABLED
            } else {
                BLEND_STATE_DISABLED
            };
        }
        if let Some(mask) = state.write_mask.resolved(slot) {
            attachment.write_mask = metal_color_write_mask(mask);
        }
        if let Some(factor) = state.blend_src_color.resolved(slot) {
            attachment.source_rgb_blend_factor = factor.metal();
        }
        if let Some(factor) = state.blend_dst_color.resolved(slot) {
            attachment.destination_rgb_blend_factor = factor.metal();
        }
        if let Some(op) = state.blend_color_op.resolved(slot) {
            attachment.rgb_blend_operation = op.metal();
        }
        if let Some(factor) = state.blend_src_alpha.resolved(slot) {
            attachment.source_alpha_blend_factor = factor.metal();
        }
        if let Some(factor) = state.blend_dst_alpha.resolved(slot) {
            attachment.destination_alpha_blend_factor = factor.metal();
        }
        if let Some(op) = state.blend_alpha_op.resolved(slot) {
            attachment.alpha_blend_operation = op.metal();
        }
    }
}

impl RenderPipelineDesc {
    pub fn apply_state_override(&mut self, state: &StateOverride) {
        match self {
            Self::Vertex(pipeline) => {
                apply_color_attachments(&mut pipeline.color_attachments, state);
                if let Some(enabled) = state.alpha_to_coverage {
                    pipeline.alpha_to_coverage_enabled = enabled;
                }
                if let Some(discard) = state.rasterizer_discard {
                    pipeline.rasterization_enabled = !discard;
                }
                if let Some(topology) = state.topology {
                    pipeline.input_primitive_topology = topology.metal_class();
                }
            }
            Self::Mesh(pipeline) => {
                apply_color_attachments(&mut pipeline.color_attachments, state);
                if let Some(enabled) = state.alpha_to_coverage {
                    pipeline.alpha_to_coverage_enabled = enabled;
                }
                if let Some(discard) = state.rasterizer_discard {
                    pipeline.rasterization_enabled = !discard;
                }
            }
            Self::Tile(_) => {}
        }
    }
}

fn neutral_stencil() -> StencilDesc {
    StencilDesc {
        stencil_compare_function: 7,
        stencil_failure_operation: 0,
        depth_failure_operation: 0,
        depth_stencil_pass_operation: 0,
        read_mask: 0,
        write_mask: 0,
    }
}

impl Default for DepthStencilDesc {
    fn default() -> Self {
        Self {
            depth_compare_function: 7,
            depth_write_enabled: false,
            front: neutral_stencil(),
            back: neutral_stencil(),
        }
    }
}

fn apply_stencil(stencil: &mut StencilDesc, face: StencilFaceOverride) {
    stencil.stencil_compare_function = face.compare.metal();
    stencil.stencil_failure_operation = face.fail.metal();
    stencil.depth_stencil_pass_operation = face.pass.metal();
    stencil.depth_failure_operation = face.zfail.metal();
}

impl DepthStencilDesc {
    pub fn apply_state_override(&mut self, state: &StateOverride) {
        let compare_always = 7u32;
        let mut compare = self.depth_compare_function;
        if let Some(value) = state.depth_compare {
            compare = value.metal();
        }
        if let Some(enabled) = state.depth_test {
            if enabled {
                if compare == compare_always {
                    compare = 1;
                }
            } else {
                compare = compare_always;
            }
        }
        self.depth_compare_function = compare;
        if let Some(enabled) = state.depth_write {
            self.depth_write_enabled = enabled;
        } else if state.depth_test == Some(false) {
            self.depth_write_enabled = false;
        }
        if let Some(mask) = state.stencil_read_mask {
            self.front.read_mask = u32::from(mask);
            self.back.read_mask = u32::from(mask);
        }
        if let Some(mask) = state.stencil_write_mask {
            self.front.write_mask = u32::from(mask);
            self.back.write_mask = u32::from(mask);
        }
        if let Some(face) = state.stencil_front {
            apply_stencil(&mut self.front, face);
        }
        if let Some(face) = state.stencil_back {
            apply_stencil(&mut self.back, face);
        }
        if let Some(enabled) = state.stencil_test {
            if enabled {
                for stencil in [&mut self.front, &mut self.back] {
                    if stencil.stencil_compare_function == compare_always {
                        stencil.stencil_compare_function = 1;
                    }
                }
            } else {
                self.front = neutral_stencil();
                self.back = neutral_stencil();
            }
        }
    }
}
