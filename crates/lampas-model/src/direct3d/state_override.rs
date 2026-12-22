use crate::state_override::{StateOverride, StencilFaceOverride};

use super::pipeline::{
    BlendDesc, DepthStencilDesc, DepthStencilDesc1, DepthStencilDesc2, DepthStencilOp,
    DepthStencilOp1, GraphicsPipeline, PipelineDesc, PipelineSubobject, RasterizerDesc,
    RasterizerDesc1, RasterizerDesc2, default_blend_state, default_depth_stencil_state,
    default_rasterizer_state,
};
use super::state_object::{StateObjectDesc, StateSubobject};

fn stream_requires_patch(subobjects: &[PipelineSubobject]) -> bool {
    subobjects.iter().any(|subobject| match subobject {
        PipelineSubobject::HullShader(bytes) | PipelineSubobject::DomainShader(bytes) => {
            !bytes.is_empty()
        }
        PipelineSubobject::PrimitiveTopology(topology) => *topology == 4,
        _ => false,
    })
}

fn graphics_requires_patch(graphics: &GraphicsPipeline) -> bool {
    !graphics.hs.is_empty() || !graphics.ds.is_empty() || graphics.primitive_topology_type == 4
}

fn stream_effective_state(
    subobjects: &[PipelineSubobject],
    state: &StateOverride,
) -> StateOverride {
    let mut effective = state.clone();
    if effective.topology.is_some() && stream_requires_patch(subobjects) {
        effective.topology = None;
    }
    effective
}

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

fn apply_blend(blend: &mut BlendDesc, state: &StateOverride) {
    if !state.has_blend_override() {
        return;
    }
    if !blend.independent_blend_enable && slot_specific(state) {
        blend.independent_blend_enable = true;
        let base = blend.render_targets[0];
        blend.render_targets = [base; 8];
    }
    if let Some(enabled) = state.alpha_to_coverage {
        blend.alpha_to_coverage_enable = enabled;
    }
    for (index, target) in blend.render_targets.iter_mut().enumerate() {
        let slot = index as u32;
        if let Some(enabled) = state.blend.resolved(slot) {
            target.blend_enable = enabled;
        }
        if let Some(mask) = state.write_mask.resolved(slot) {
            target.render_target_write_mask = mask;
        }
        if let Some(factor) = state.blend_src_color.resolved(slot) {
            target.src_blend = factor.direct3d();
        }
        if let Some(factor) = state.blend_dst_color.resolved(slot) {
            target.dest_blend = factor.direct3d();
        }
        if let Some(op) = state.blend_color_op.resolved(slot) {
            target.blend_op = op.direct3d();
        }
        if let Some(factor) = state.blend_src_alpha.resolved(slot) {
            target.src_blend_alpha = factor.direct3d();
        }
        if let Some(factor) = state.blend_dst_alpha.resolved(slot) {
            target.dest_blend_alpha = factor.direct3d();
        }
        if let Some(op) = state.blend_alpha_op.resolved(slot) {
            target.blend_op_alpha = op.direct3d();
        }
        if let Some(op) = state.logic_op {
            target.logic_op_enable = index == 0;
            target.logic_op = op.direct3d();
            target.blend_enable = false;
        }
    }
    if state.logic_op.is_some() {
        blend.independent_blend_enable = false;
    }
}

fn apply_depth_stencil_common(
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

fn apply_stencil_face(face: &mut DepthStencilOp, value: StencilFaceOverride) {
    face.stencil_fail_op = value.fail.direct3d();
    face.stencil_pass_op = value.pass.direct3d();
    face.stencil_depth_fail_op = value.zfail.direct3d();
    face.stencil_func = value.compare.direct3d();
}

fn apply_stencil_face1(face: &mut DepthStencilOp1, value: StencilFaceOverride) {
    face.stencil_fail_op = value.fail.direct3d();
    face.stencil_pass_op = value.pass.direct3d();
    face.stencil_depth_fail_op = value.zfail.direct3d();
    face.stencil_func = value.compare.direct3d();
}

fn apply_depth_stencil(desc: &mut DepthStencilDesc, state: &StateOverride) {
    apply_depth_stencil_common(
        state,
        &mut desc.depth_enable,
        &mut desc.depth_write_mask,
        &mut desc.depth_func,
        &mut desc.stencil_enable,
    );
    if let Some(mask) = state.stencil_read_mask {
        desc.stencil_read_mask = mask;
    }
    if let Some(mask) = state.stencil_write_mask {
        desc.stencil_write_mask = mask;
    }
    if let Some(face) = state.stencil_front {
        apply_stencil_face(&mut desc.front_face, face);
    }
    if let Some(face) = state.stencil_back {
        apply_stencil_face(&mut desc.back_face, face);
    }
}

fn apply_depth_bounds_enable(enabled: &mut bool, state: &StateOverride) {
    if state.depth_test == Some(false) {
        *enabled = false;
    } else if state.depth_bounds.is_some() {
        *enabled = true;
    }
}

fn apply_depth_stencil1(desc: &mut DepthStencilDesc1, state: &StateOverride) {
    apply_depth_stencil_common(
        state,
        &mut desc.depth_enable,
        &mut desc.depth_write_mask,
        &mut desc.depth_func,
        &mut desc.stencil_enable,
    );
    if let Some(mask) = state.stencil_read_mask {
        desc.stencil_read_mask = mask;
    }
    if let Some(mask) = state.stencil_write_mask {
        desc.stencil_write_mask = mask;
    }
    if let Some(face) = state.stencil_front {
        apply_stencil_face(&mut desc.front_face, face);
    }
    if let Some(face) = state.stencil_back {
        apply_stencil_face(&mut desc.back_face, face);
    }
    apply_depth_bounds_enable(&mut desc.depth_bounds_test_enable, state);
}

fn apply_depth_stencil2(desc: &mut DepthStencilDesc2, state: &StateOverride) {
    apply_depth_stencil_common(
        state,
        &mut desc.depth_enable,
        &mut desc.depth_write_mask,
        &mut desc.depth_func,
        &mut desc.stencil_enable,
    );
    if let Some(mask) = state.stencil_read_mask {
        desc.front_face.stencil_read_mask = mask;
        desc.back_face.stencil_read_mask = mask;
    }
    if let Some(mask) = state.stencil_write_mask {
        desc.front_face.stencil_write_mask = mask;
        desc.back_face.stencil_write_mask = mask;
    }
    if let Some(face) = state.stencil_front {
        apply_stencil_face1(&mut desc.front_face, face);
    }
    if let Some(face) = state.stencil_back {
        apply_stencil_face1(&mut desc.back_face, face);
    }
    apply_depth_bounds_enable(&mut desc.depth_bounds_test_enable, state);
}

fn apply_rasterizer(desc: &mut RasterizerDesc, state: &StateOverride) {
    if let Some(cull) = state.cull {
        desc.cull_mode = cull.direct3d();
    }
    if let Some(fill) = state.fill_mode {
        desc.fill_mode = fill.direct3d();
    }
    if let Some(front) = state.front_face {
        desc.front_counter_clockwise = front.direct3d_ccw();
    }
    if let Some(bias) = state.depth_bias {
        desc.depth_bias = bias.constant.round() as i32;
        desc.depth_bias_clamp = bias.clamp;
        desc.slope_scaled_depth_bias = bias.slope;
    }
}

fn apply_rasterizer1(desc: &mut RasterizerDesc1, state: &StateOverride) {
    if let Some(cull) = state.cull {
        desc.cull_mode = cull.direct3d();
    }
    if let Some(fill) = state.fill_mode {
        desc.fill_mode = fill.direct3d();
    }
    if let Some(front) = state.front_face {
        desc.front_counter_clockwise = front.direct3d_ccw();
    }
    if let Some(bias) = state.depth_bias {
        desc.depth_bias = bias.constant;
        desc.depth_bias_clamp = bias.clamp;
        desc.slope_scaled_depth_bias = bias.slope;
    }
}

fn apply_rasterizer2(desc: &mut RasterizerDesc2, state: &StateOverride) {
    if let Some(cull) = state.cull {
        desc.cull_mode = cull.direct3d();
    }
    if let Some(fill) = state.fill_mode {
        desc.fill_mode = fill.direct3d();
    }
    if let Some(front) = state.front_face {
        desc.front_counter_clockwise = front.direct3d_ccw();
    }
    if let Some(bias) = state.depth_bias {
        desc.depth_bias = bias.constant;
        desc.depth_bias_clamp = bias.clamp;
        desc.slope_scaled_depth_bias = bias.slope;
    }
}

fn apply_subobject(
    subobject: &mut PipelineSubobject,
    state: &StateOverride,
    found: &mut [bool; 4],
) {
    match subobject {
        PipelineSubobject::Rasterizer(rasterizer) => {
            apply_rasterizer(rasterizer, state);
            found[0] = true;
        }
        PipelineSubobject::Rasterizer1(rasterizer) => {
            apply_rasterizer1(rasterizer, state);
            found[0] = true;
        }
        PipelineSubobject::Rasterizer2(rasterizer) => {
            apply_rasterizer2(rasterizer, state);
            found[0] = true;
        }
        PipelineSubobject::DepthStencil(depth) => {
            apply_depth_stencil(depth, state);
            found[1] = true;
        }
        PipelineSubobject::DepthStencil1(depth) => {
            apply_depth_stencil1(depth, state);
            found[1] = true;
        }
        PipelineSubobject::DepthStencil2(depth) => {
            apply_depth_stencil2(depth, state);
            found[1] = true;
        }
        PipelineSubobject::Blend(blend) => {
            apply_blend(blend, state);
            found[2] = true;
        }
        PipelineSubobject::SampleMask(mask) => {
            if let Some(value) = state.sample_mask {
                *mask = value;
            }
            found[3] = true;
        }
        PipelineSubobject::PrimitiveTopology(value) => {
            if let Some(topology) = state.topology {
                *value = topology.direct3d_type();
            }
        }
        _ => {}
    }
}

fn wanted_subobjects(state: &StateOverride) -> [bool; 4] {
    [
        state.has_rasterizer_override(),
        state.has_depth_override() || state.depth_bounds.is_some(),
        state.has_blend_override(),
        state.sample_mask.is_some(),
    ]
}

fn depth_stencil1_from_base(desc: DepthStencilDesc, state: &StateOverride) -> DepthStencilDesc1 {
    let mut enabled = false;
    apply_depth_bounds_enable(&mut enabled, state);
    DepthStencilDesc1 {
        depth_enable: desc.depth_enable,
        depth_write_mask: desc.depth_write_mask,
        depth_func: desc.depth_func,
        stencil_enable: desc.stencil_enable,
        stencil_read_mask: desc.stencil_read_mask,
        stencil_write_mask: desc.stencil_write_mask,
        front_face: desc.front_face,
        back_face: desc.back_face,
        depth_bounds_test_enable: enabled,
    }
}

fn upgrade_depth_stencil(subobject: &mut PipelineSubobject, state: &StateOverride) {
    if let PipelineSubobject::DepthStencil(desc) = subobject {
        *subobject = PipelineSubobject::DepthStencil1(depth_stencil1_from_base(*desc, state));
    }
}

fn default_subobject(kind: usize, state: &StateOverride) -> PipelineSubobject {
    match kind {
        0 => {
            let mut desc: RasterizerDesc = default_rasterizer_state();
            apply_rasterizer(&mut desc, state);
            PipelineSubobject::Rasterizer(desc)
        }
        1 => {
            let mut desc: DepthStencilDesc = default_depth_stencil_state();
            apply_depth_stencil(&mut desc, state);
            if state.depth_bounds.is_some() {
                let converted = depth_stencil1_from_base(desc, state);
                PipelineSubobject::DepthStencil1(converted)
            } else {
                PipelineSubobject::DepthStencil(desc)
            }
        }
        2 => {
            let mut desc: BlendDesc = default_blend_state();
            apply_blend(&mut desc, state);
            PipelineSubobject::Blend(Box::new(desc))
        }
        _ => PipelineSubobject::SampleMask(state.sample_mask.unwrap_or(u32::MAX)),
    }
}

fn graphics_stream_subobjects(
    graphics: &GraphicsPipeline,
    state: &StateOverride,
) -> Vec<PipelineSubobject> {
    let mut subobjects = vec![PipelineSubobject::RootSignature {
        root_signature: graphics.root_signature,
    }];
    if !graphics.vs.is_empty() {
        subobjects.push(PipelineSubobject::VertexShader(graphics.vs.clone()));
    }
    if !graphics.ps.is_empty() {
        subobjects.push(PipelineSubobject::PixelShader(graphics.ps.clone()));
    }
    if !graphics.ds.is_empty() {
        subobjects.push(PipelineSubobject::DomainShader(graphics.ds.clone()));
    }
    if !graphics.hs.is_empty() {
        subobjects.push(PipelineSubobject::HullShader(graphics.hs.clone()));
    }
    if !graphics.gs.is_empty() {
        subobjects.push(PipelineSubobject::GeometryShader(graphics.gs.clone()));
    }
    subobjects.push(PipelineSubobject::StreamOutput(
        graphics.stream_output.clone(),
    ));
    subobjects.push(PipelineSubobject::Blend(Box::new(
        graphics.blend_state.clone(),
    )));
    subobjects.push(PipelineSubobject::SampleMask(graphics.sample_mask));
    subobjects.push(PipelineSubobject::Rasterizer(graphics.rasterizer_state));
    subobjects.push(PipelineSubobject::DepthStencil1(depth_stencil1_from_base(
        graphics.depth_stencil_state,
        state,
    )));
    subobjects.push(PipelineSubobject::InputLayout(
        graphics.input_layout.clone(),
    ));
    subobjects.push(PipelineSubobject::IbStripCutValue(
        graphics.ib_strip_cut_value,
    ));
    subobjects.push(PipelineSubobject::PrimitiveTopology(
        graphics.primitive_topology_type,
    ));
    subobjects.push(PipelineSubobject::RenderTargetFormats {
        num_render_targets: graphics.num_render_targets,
        formats: graphics.rtv_formats,
    });
    subobjects.push(PipelineSubobject::DepthStencilFormat(graphics.dsv_format));
    subobjects.push(PipelineSubobject::SampleDesc {
        count: graphics.sample_count,
        quality: graphics.sample_quality,
    });
    subobjects.push(PipelineSubobject::NodeMask(graphics.node_mask));
    if !graphics.cached_pso.is_empty() {
        subobjects.push(PipelineSubobject::CachedPso(graphics.cached_pso.clone()));
    }
    if graphics.flags != 0 {
        subobjects.push(PipelineSubobject::Flags(graphics.flags));
    }
    subobjects
}

impl GraphicsPipeline {
    pub fn apply_state_override(&mut self, state: &StateOverride) {
        if state.is_empty() {
            return;
        }
        let mut effective = state.clone();
        if effective.topology.is_some() && graphics_requires_patch(self) {
            effective.topology = None;
        }
        apply_blend(&mut self.blend_state, &effective);
        apply_rasterizer(&mut self.rasterizer_state, &effective);
        apply_depth_stencil(&mut self.depth_stencil_state, &effective);
        if let Some(topology) = effective.topology {
            self.primitive_topology_type = topology.direct3d_type();
        }
        if let Some(mask) = effective.sample_mask {
            self.sample_mask = mask;
        }
        self.cached_pso.clear();
    }
}

impl PipelineDesc {
    pub fn requires_patch_topology(&self) -> bool {
        match self {
            Self::Graphics(graphics) => graphics_requires_patch(graphics),
            Self::Compute(_) => false,
            Self::Stream(stream) => stream_requires_patch(&stream.subobjects),
        }
    }

    pub fn apply_state_override(&mut self, state: &StateOverride) {
        if state.is_empty() {
            return;
        }
        match self {
            Self::Graphics(graphics) => {
                graphics.apply_state_override(state);
                if state.depth_bounds.is_some() {
                    let subobjects = graphics_stream_subobjects(graphics, state);
                    *self = Self::Stream(Box::new(super::pipeline::StreamPipeline { subobjects }));
                }
            }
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
                let effective = stream_effective_state(&stream.subobjects, state);
                stream
                    .subobjects
                    .retain(|subobject| !matches!(subobject, PipelineSubobject::CachedPso(_)));
                if state.depth_bounds.is_some() {
                    for subobject in &mut stream.subobjects {
                        upgrade_depth_stencil(subobject, state);
                    }
                }
                let mut found = [false; 4];
                for subobject in &mut stream.subobjects {
                    apply_subobject(subobject, &effective, &mut found);
                }
                let wanted = wanted_subobjects(&effective);
                for kind in 0..4 {
                    if wanted[kind] && !found[kind] {
                        stream.subobjects.push(default_subobject(kind, &effective));
                    }
                }
            }
        }
    }
}

impl StateObjectDesc {
    pub fn requires_patch_topology(&self) -> bool {
        self.subobjects.iter().any(|subobject| {
            let StateSubobject::Graphics(graphics) = subobject else {
                return false;
            };
            match graphics.as_ref() {
                PipelineSubobject::HullShader(bytes) | PipelineSubobject::DomainShader(bytes) => {
                    !bytes.is_empty()
                }
                PipelineSubobject::PrimitiveTopology(topology) => *topology == 4,
                _ => false,
            }
        })
    }

    pub fn apply_state_override(&mut self, state: &StateOverride) {
        if state.is_empty() {
            return;
        }
        let mut effective = state.clone();
        if effective.topology.is_some() && self.requires_patch_topology() {
            effective.topology = None;
        }
        let state = &effective;
        if state.depth_bounds.is_some() {
            for subobject in &mut self.subobjects {
                if let StateSubobject::Graphics(graphics) = subobject {
                    upgrade_depth_stencil(graphics, state);
                }
            }
        }
        let mut found = [false; 4];
        for subobject in &mut self.subobjects {
            if let StateSubobject::Graphics(graphics) = subobject {
                apply_subobject(graphics, state, &mut found);
            }
        }
        if !self.has_graphics_program() {
            return;
        }
        let wanted = wanted_subobjects(state);
        for kind in 0..4 {
            if wanted[kind] && !found[kind] {
                let index = self.subobjects.len() as u32;
                self.subobjects
                    .push(StateSubobject::Graphics(Box::new(default_subobject(
                        kind, state,
                    ))));
                self.roots.push(index);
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
        apply_rasterizer1(self, state);
    }
}

impl RasterizerDesc2 {
    pub fn apply_state_override(&mut self, state: &StateOverride) {
        apply_rasterizer2(self, state);
    }
}

impl DepthStencilDesc1 {
    pub fn apply_state_override(&mut self, state: &StateOverride) {
        apply_depth_stencil1(self, state);
    }
}

impl DepthStencilDesc2 {
    pub fn apply_state_override(&mut self, state: &StateOverride) {
        apply_depth_stencil2(self, state);
    }
}
