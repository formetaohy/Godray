use crate::state_override::StateOverride;
use crate::vulkan::object::GraphicsPipeline;
use crate::vulkan::state::DynamicState;

impl GraphicsPipeline {
    pub fn apply_state_override(&mut self, state: &StateOverride) {
        if let Some(cull) = state.cull {
            self.cull_mode = cull.vulkan();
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
        if let Some(enabled) = state.stencil_test {
            self.stencil_test = enabled;
        }
        for (index, attachment) in self.color_attachments.iter_mut().enumerate() {
            let slot = index as u32;
            if let Some(enabled) = state.blend.resolved(slot) {
                attachment.blend_enable = enabled;
            }
            if let Some(mask) = state.write_mask.resolved(slot) {
                attachment.write_mask = u32::from(mask);
            }
        }
    }
}

impl StateOverride {
    pub fn apply_vulkan_dynamic(&self, state: DynamicState) -> DynamicState {
        match state {
            DynamicState::CullMode(value) => {
                DynamicState::CullMode(self.cull.map_or(value, |cull| cull.vulkan()))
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
                } else {
                    value
                };
                DynamicState::DepthBoundsTestEnable(enabled)
            }
            DynamicState::StencilTestEnable(value) => {
                DynamicState::StencilTestEnable(self.stencil_test.unwrap_or(value))
            }
            DynamicState::ColorBlendEnable { first, mut masks } => {
                for (index, mask) in masks.iter_mut().enumerate() {
                    let slot = first.saturating_add(index as u32);
                    if let Some(enabled) = self.blend.resolved(slot) {
                        *mask = u32::from(enabled);
                    }
                }
                DynamicState::ColorBlendEnable { first, masks }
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
}
