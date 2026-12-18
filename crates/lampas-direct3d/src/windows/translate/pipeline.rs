use std::any::Any;
use std::ffi::{CStr, CString, c_void};

use lampas_core::ObjectId;
use lampas_model::direct3d as md;
use windows::Win32::Graphics::Direct3D12 as d3d12;
use windows::Win32::Graphics::Direct3D12::{
    D3D12_BLEND_DESC, D3D12_CACHED_PIPELINE_STATE, D3D12_COMPUTE_PIPELINE_STATE_DESC,
    D3D12_DEPTH_STENCIL_DESC, D3D12_DEPTH_STENCILOP_DESC, D3D12_GRAPHICS_PIPELINE_STATE_DESC,
    D3D12_INPUT_CLASSIFICATION, D3D12_INPUT_ELEMENT_DESC, D3D12_INPUT_LAYOUT_DESC,
    D3D12_PIPELINE_STATE_FLAGS, D3D12_RASTERIZER_DESC, D3D12_RENDER_TARGET_BLEND_DESC,
    D3D12_SHADER_BYTECODE, D3D12_SO_DECLARATION_ENTRY, D3D12_STREAM_OUTPUT_DESC,
    ID3D12RootSignature,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT, DXGI_SAMPLE_DESC};
use windows::core::{Interface, PCSTR};

fn read_bytecode(bytecode: &D3D12_SHADER_BYTECODE, stage: &str) -> Result<Vec<u8>, String> {
    if bytecode.BytecodeLength == 0 {
        return Ok(Vec::new());
    }
    if bytecode.pShaderBytecode.is_null() {
        return Err(format!("Direct3D 12 {stage} bytecode has a null pointer"));
    }
    let bytes = unsafe {
        std::slice::from_raw_parts(
            bytecode.pShaderBytecode.cast::<u8>(),
            bytecode.BytecodeLength,
        )
    };
    Ok(bytes.to_vec())
}

fn read_cached(desc: &D3D12_CACHED_PIPELINE_STATE) -> Result<Vec<u8>, String> {
    if desc.CachedBlobSizeInBytes == 0 {
        return Ok(Vec::new());
    }
    if desc.pCachedBlob.is_null() {
        return Err("Direct3D 12 cached pipeline blob has a null pointer".to_owned());
    }
    let bytes = unsafe {
        std::slice::from_raw_parts(desc.pCachedBlob.cast::<u8>(), desc.CachedBlobSizeInBytes)
    };
    Ok(bytes.to_vec())
}

fn read_cstring(pointer: PCSTR, what: &str) -> Result<String, String> {
    if pointer.0.is_null() {
        return Err(format!("Direct3D 12 {what} has a null string"));
    }
    let value = unsafe { CStr::from_ptr(pointer.0.cast()) };
    value
        .to_str()
        .map(str::to_owned)
        .map_err(|_| format!("Direct3D 12 {what} is not valid UTF-8"))
}

fn root_pointer(option: &Option<ID3D12RootSignature>) -> *mut c_void {
    option
        .as_ref()
        .map_or(std::ptr::null_mut(), Interface::as_raw)
}

pub fn graphics_from_windows(
    desc: &D3D12_GRAPHICS_PIPELINE_STATE_DESC,
    resolve_root: &mut dyn FnMut(*mut c_void) -> Result<Option<ObjectId>, String>,
) -> Result<md::PipelineDesc, String> {
    let root_pointer = root_pointer(&desc.pRootSignature);
    let root_signature = resolve_root(root_pointer)?;
    let vs = read_bytecode(&desc.VS, "vertex shader")?;
    let ps = read_bytecode(&desc.PS, "pixel shader")?;
    let ds = read_bytecode(&desc.DS, "domain shader")?;
    let hs = read_bytecode(&desc.HS, "hull shader")?;
    let gs = read_bytecode(&desc.GS, "geometry shader")?;
    let mut entries = Vec::new();
    if desc.StreamOutput.NumEntries != 0 {
        if desc.StreamOutput.pSODeclaration.is_null() {
            return Err("Direct3D 12 stream output declaration is null".to_owned());
        }
        let raw = unsafe {
            std::slice::from_raw_parts(
                desc.StreamOutput.pSODeclaration,
                desc.StreamOutput.NumEntries as usize,
            )
        };
        for entry in raw {
            entries.push(md::StreamOutputEntry {
                stream: entry.Stream,
                semantic_name: read_cstring(entry.SemanticName, "stream output semantic")?,
                semantic_index: entry.SemanticIndex,
                start_component: u32::from(entry.StartComponent),
                component_count: u32::from(entry.ComponentCount),
                output_slot: u32::from(entry.OutputSlot),
            });
        }
    }
    let mut buffer_strides = Vec::new();
    if desc.StreamOutput.NumStrides != 0 {
        if desc.StreamOutput.pBufferStrides.is_null() {
            return Err("Direct3D 12 stream output buffer strides are null".to_owned());
        }
        let raw = unsafe {
            std::slice::from_raw_parts(
                desc.StreamOutput.pBufferStrides,
                desc.StreamOutput.NumStrides as usize,
            )
        };
        buffer_strides.extend_from_slice(raw);
    }
    let stream_output = md::StreamOutput {
        entries,
        buffer_strides,
        rasterized_stream: desc.StreamOutput.RasterizedStream,
    };
    let mut render_targets = [md::RenderTargetBlend {
        blend_enable: false,
        logic_op_enable: false,
        src_blend: 0,
        dest_blend: 0,
        blend_op: 0,
        src_blend_alpha: 0,
        dest_blend_alpha: 0,
        blend_op_alpha: 0,
        logic_op: 0,
        render_target_write_mask: 0,
    }; 8];
    for (target, source) in render_targets
        .iter_mut()
        .zip(desc.BlendState.RenderTarget.iter())
    {
        *target = render_target_blend_from_windows(source);
    }
    let blend_state = md::BlendDesc {
        alpha_to_coverage_enable: desc.BlendState.AlphaToCoverageEnable.0 != 0,
        independent_blend_enable: desc.BlendState.IndependentBlendEnable.0 != 0,
        render_targets,
    };
    let rasterizer_state = md::RasterizerDesc {
        fill_mode: desc.RasterizerState.FillMode.0 as u32,
        cull_mode: desc.RasterizerState.CullMode.0 as u32,
        front_counter_clockwise: desc.RasterizerState.FrontCounterClockwise.0 != 0,
        depth_bias: desc.RasterizerState.DepthBias,
        depth_bias_clamp: desc.RasterizerState.DepthBiasClamp,
        slope_scaled_depth_bias: desc.RasterizerState.SlopeScaledDepthBias,
        depth_clip_enable: desc.RasterizerState.DepthClipEnable.0 != 0,
        multisample_enable: desc.RasterizerState.MultisampleEnable.0 != 0,
        antialiased_line_enable: desc.RasterizerState.AntialiasedLineEnable.0 != 0,
        forced_sample_count: desc.RasterizerState.ForcedSampleCount,
        conservative_raster: desc.RasterizerState.ConservativeRaster.0 as u32,
    };
    let depth_stencil_state = md::DepthStencilDesc {
        depth_enable: desc.DepthStencilState.DepthEnable.0 != 0,
        depth_write_mask: desc.DepthStencilState.DepthWriteMask.0 as u32,
        depth_func: desc.DepthStencilState.DepthFunc.0 as u32,
        stencil_enable: desc.DepthStencilState.StencilEnable.0 != 0,
        stencil_read_mask: desc.DepthStencilState.StencilReadMask,
        stencil_write_mask: desc.DepthStencilState.StencilWriteMask,
        front_face: depth_op_from_windows(desc.DepthStencilState.FrontFace),
        back_face: depth_op_from_windows(desc.DepthStencilState.BackFace),
    };
    let mut input_layout = Vec::new();
    if desc.InputLayout.NumElements != 0 {
        if desc.InputLayout.pInputElementDescs.is_null() {
            return Err("Direct3D 12 input layout is null".to_owned());
        }
        let raw = unsafe {
            std::slice::from_raw_parts(
                desc.InputLayout.pInputElementDescs,
                desc.InputLayout.NumElements as usize,
            )
        };
        for element in raw {
            input_layout.push(md::InputElement {
                semantic_name: read_cstring(element.SemanticName, "input semantic")?,
                semantic_index: element.SemanticIndex,
                format: element.Format.0 as u32,
                input_slot: element.InputSlot,
                aligned_byte_offset: element.AlignedByteOffset,
                input_slot_class: element.InputSlotClass.0 as u32,
                instance_data_step_rate: element.InstanceDataStepRate,
            });
        }
    }
    let mut rtv_formats = [0u32; 8];
    for (format, source) in rtv_formats.iter_mut().zip(desc.RTVFormats.iter()) {
        *format = source.0 as u32;
    }
    Ok(md::PipelineDesc::Graphics(Box::new(md::GraphicsPipeline {
        root_signature,
        vs,
        ps,
        ds,
        hs,
        gs,
        stream_output,
        blend_state,
        sample_mask: desc.SampleMask,
        rasterizer_state,
        depth_stencil_state,
        input_layout,
        ib_strip_cut_value: desc.IBStripCutValue.0 as u32,
        primitive_topology_type: desc.PrimitiveTopologyType.0 as u32,
        num_render_targets: desc.NumRenderTargets,
        rtv_formats,
        dsv_format: desc.DSVFormat.0 as u32,
        sample_count: desc.SampleDesc.Count,
        sample_quality: desc.SampleDesc.Quality,
        node_mask: desc.NodeMask,
        cached_pso: read_cached(&desc.CachedPSO)?,
        flags: desc.Flags.0 as u32,
    })))
}

pub fn compute_from_windows(
    desc: &D3D12_COMPUTE_PIPELINE_STATE_DESC,
    resolve_root: &mut dyn FnMut(*mut c_void) -> Result<Option<ObjectId>, String>,
) -> Result<md::PipelineDesc, String> {
    let root_pointer = root_pointer(&desc.pRootSignature);
    let root_signature = resolve_root(root_pointer)?;
    Ok(md::PipelineDesc::Compute(Box::new(md::ComputePipeline {
        root_signature,
        cs: read_bytecode(&desc.CS, "compute shader")?,
        node_mask: desc.NodeMask,
        cached_pso: read_cached(&desc.CachedPSO)?,
        flags: desc.Flags.0 as u32,
    })))
}

fn render_target_blend_from_windows(
    source: &D3D12_RENDER_TARGET_BLEND_DESC,
) -> md::RenderTargetBlend {
    md::RenderTargetBlend {
        blend_enable: source.BlendEnable.0 != 0,
        logic_op_enable: source.LogicOpEnable.0 != 0,
        src_blend: source.SrcBlend.0 as u32,
        dest_blend: source.DestBlend.0 as u32,
        blend_op: source.BlendOp.0 as u32,
        src_blend_alpha: source.SrcBlendAlpha.0 as u32,
        dest_blend_alpha: source.DestBlendAlpha.0 as u32,
        blend_op_alpha: source.BlendOpAlpha.0 as u32,
        logic_op: source.LogicOp.0 as u32,
        render_target_write_mask: source.RenderTargetWriteMask,
    }
}

fn render_target_blend_to_windows(source: md::RenderTargetBlend) -> D3D12_RENDER_TARGET_BLEND_DESC {
    D3D12_RENDER_TARGET_BLEND_DESC {
        BlendEnable: windows::core::BOOL::from(source.blend_enable),
        LogicOpEnable: windows::core::BOOL::from(source.logic_op_enable),
        SrcBlend: windows::Win32::Graphics::Direct3D12::D3D12_BLEND(source.src_blend as i32),
        DestBlend: windows::Win32::Graphics::Direct3D12::D3D12_BLEND(source.dest_blend as i32),
        BlendOp: windows::Win32::Graphics::Direct3D12::D3D12_BLEND_OP(source.blend_op as i32),
        SrcBlendAlpha: windows::Win32::Graphics::Direct3D12::D3D12_BLEND(
            source.src_blend_alpha as i32,
        ),
        DestBlendAlpha: windows::Win32::Graphics::Direct3D12::D3D12_BLEND(
            source.dest_blend_alpha as i32,
        ),
        BlendOpAlpha: windows::Win32::Graphics::Direct3D12::D3D12_BLEND_OP(
            source.blend_op_alpha as i32,
        ),
        LogicOp: windows::Win32::Graphics::Direct3D12::D3D12_LOGIC_OP(source.logic_op as i32),
        RenderTargetWriteMask: source.render_target_write_mask,
    }
}

fn depth_op_from_windows(source: D3D12_DEPTH_STENCILOP_DESC) -> md::DepthStencilOp {
    md::DepthStencilOp {
        stencil_fail_op: source.StencilFailOp.0 as u32,
        stencil_depth_fail_op: source.StencilDepthFailOp.0 as u32,
        stencil_pass_op: source.StencilPassOp.0 as u32,
        stencil_func: source.StencilFunc.0 as u32,
    }
}

fn depth_op_to_windows(source: md::DepthStencilOp) -> D3D12_DEPTH_STENCILOP_DESC {
    D3D12_DEPTH_STENCILOP_DESC {
        StencilFailOp: windows::Win32::Graphics::Direct3D12::D3D12_STENCIL_OP(
            source.stencil_fail_op as i32,
        ),
        StencilDepthFailOp: windows::Win32::Graphics::Direct3D12::D3D12_STENCIL_OP(
            source.stencil_depth_fail_op as i32,
        ),
        StencilPassOp: windows::Win32::Graphics::Direct3D12::D3D12_STENCIL_OP(
            source.stencil_pass_op as i32,
        ),
        StencilFunc: windows::Win32::Graphics::Direct3D12::D3D12_COMPARISON_FUNC(
            source.stencil_func as i32,
        ),
    }
}

fn bytecode(bytes: &[u8]) -> D3D12_SHADER_BYTECODE {
    if bytes.is_empty() {
        D3D12_SHADER_BYTECODE {
            pShaderBytecode: std::ptr::null(),
            BytecodeLength: 0,
        }
    } else {
        D3D12_SHADER_BYTECODE {
            pShaderBytecode: bytes.as_ptr().cast(),
            BytecodeLength: bytes.len(),
        }
    }
}

fn sanitize_shader(bytes: Vec<u8>) -> Result<Vec<u8>, String> {
    if bytes.is_empty() {
        return Ok(bytes);
    }
    lampas_shader::dxbc::message::sanitize(&bytes)
        .map_err(|error| format!("Direct3D 12 shader message stripping failed: {error}"))
}

pub struct BuiltGraphicsPipeline {
    pub desc: D3D12_GRAPHICS_PIPELINE_STATE_DESC,
    _shaders: [Vec<u8>; 5],
    _names: Vec<CString>,
    _input: Vec<D3D12_INPUT_ELEMENT_DESC>,
    _so: Vec<D3D12_SO_DECLARATION_ENTRY>,
    _strides: Vec<u32>,
    _cached: Vec<u8>,
}

impl BuiltGraphicsPipeline {
    pub fn build(desc: &md::PipelineDesc, root_raw: *mut c_void) -> Result<Self, String> {
        let md::PipelineDesc::Graphics(graphics) = desc else {
            return Err("expected a graphics pipeline state".to_owned());
        };
        let md::GraphicsPipeline {
            vs,
            ps,
            ds,
            hs,
            gs,
            stream_output,
            blend_state,
            sample_mask,
            rasterizer_state,
            depth_stencil_state,
            input_layout,
            ib_strip_cut_value,
            primitive_topology_type,
            num_render_targets,
            rtv_formats,
            dsv_format,
            sample_count,
            sample_quality,
            node_mask,
            cached_pso,
            flags,
            ..
        } = graphics.as_ref();
        let shaders = [
            sanitize_shader(vs.clone())?,
            sanitize_shader(ps.clone())?,
            sanitize_shader(ds.clone())?,
            sanitize_shader(hs.clone())?,
            sanitize_shader(gs.clone())?,
        ];
        let mut names = Vec::new();
        let mut input = Vec::with_capacity(input_layout.len());
        for element in input_layout {
            let name = CString::new(element.semantic_name.as_str())
                .map_err(|_| "input semantic contains a NUL byte".to_owned())?;
            let pointer = PCSTR(name.as_ptr().cast());
            names.push(name);
            input.push(D3D12_INPUT_ELEMENT_DESC {
                SemanticName: pointer,
                SemanticIndex: element.semantic_index,
                Format: DXGI_FORMAT(element.format as i32),
                InputSlot: element.input_slot,
                AlignedByteOffset: element.aligned_byte_offset,
                InputSlotClass: D3D12_INPUT_CLASSIFICATION(element.input_slot_class as i32),
                InstanceDataStepRate: element.instance_data_step_rate,
            });
        }
        let mut so = Vec::with_capacity(stream_output.entries.len());
        for entry in &stream_output.entries {
            let name = CString::new(entry.semantic_name.as_str())
                .map_err(|_| "stream output semantic contains a NUL byte".to_owned())?;
            let pointer = PCSTR(name.as_ptr().cast());
            names.push(name);
            so.push(D3D12_SO_DECLARATION_ENTRY {
                Stream: entry.stream,
                SemanticName: pointer,
                SemanticIndex: entry.semantic_index,
                StartComponent: entry.start_component as u8,
                ComponentCount: entry.component_count as u8,
                OutputSlot: entry.output_slot as u8,
            });
        }
        let strides = stream_output.buffer_strides.clone();
        let cached_bytes = cached_pso.clone();
        let mut rtv = [DXGI_FORMAT(0); 8];
        for (target, format) in rtv.iter_mut().zip(rtv_formats.iter()) {
            *target = DXGI_FORMAT(*format as i32);
        }
        let mut render_targets = [D3D12_RENDER_TARGET_BLEND_DESC::default(); 8];
        for (target, source) in render_targets
            .iter_mut()
            .zip(blend_state.render_targets.iter())
        {
            *target = render_target_blend_to_windows(*source);
        }
        let root_option = if root_raw.is_null() {
            None
        } else {
            Some(unsafe { ID3D12RootSignature::from_raw(root_raw) })
        };
        let mut built = Self {
            desc: D3D12_GRAPHICS_PIPELINE_STATE_DESC::default(),
            _shaders: shaders,
            _names: names,
            _input: input,
            _so: so,
            _strides: strides,
            _cached: cached_bytes,
        };
        let input_count = built._input.len() as u32;
        let input_pointer = if built._input.is_empty() {
            std::ptr::null()
        } else {
            built._input.as_ptr()
        };
        let strides_ptr = if built._strides.is_empty() {
            std::ptr::null()
        } else {
            built._strides.as_ptr()
        };
        let so_count = built._so.len() as u32;
        let so_pointer = if built._so.is_empty() {
            std::ptr::null()
        } else {
            built._so.as_ptr()
        };
        let cached_ptr = built._cached.as_ptr();
        let cached_len = built._cached.len();
        built.desc = D3D12_GRAPHICS_PIPELINE_STATE_DESC {
            pRootSignature: std::mem::ManuallyDrop::new(root_option),
            VS: bytecode(&built._shaders[0]),
            PS: bytecode(&built._shaders[1]),
            DS: bytecode(&built._shaders[2]),
            HS: bytecode(&built._shaders[3]),
            GS: bytecode(&built._shaders[4]),
            StreamOutput: D3D12_STREAM_OUTPUT_DESC {
                pSODeclaration: so_pointer,
                NumEntries: so_count,
                pBufferStrides: strides_ptr,
                NumStrides: built._strides.len() as u32,
                RasterizedStream: stream_output.rasterized_stream,
            },
            BlendState: D3D12_BLEND_DESC {
                AlphaToCoverageEnable: windows::core::BOOL::from(
                    blend_state.alpha_to_coverage_enable,
                ),
                IndependentBlendEnable: windows::core::BOOL::from(
                    blend_state.independent_blend_enable,
                ),
                RenderTarget: render_targets,
            },
            SampleMask: *sample_mask,
            RasterizerState: D3D12_RASTERIZER_DESC {
                FillMode: windows::Win32::Graphics::Direct3D12::D3D12_FILL_MODE(
                    rasterizer_state.fill_mode as i32,
                ),
                CullMode: windows::Win32::Graphics::Direct3D12::D3D12_CULL_MODE(
                    rasterizer_state.cull_mode as i32,
                ),
                FrontCounterClockwise: windows::core::BOOL::from(
                    rasterizer_state.front_counter_clockwise,
                ),
                DepthBias: rasterizer_state.depth_bias,
                DepthBiasClamp: rasterizer_state.depth_bias_clamp,
                SlopeScaledDepthBias: rasterizer_state.slope_scaled_depth_bias,
                DepthClipEnable: windows::core::BOOL::from(rasterizer_state.depth_clip_enable),
                MultisampleEnable: windows::core::BOOL::from(rasterizer_state.multisample_enable),
                AntialiasedLineEnable: windows::core::BOOL::from(
                    rasterizer_state.antialiased_line_enable,
                ),
                ForcedSampleCount: rasterizer_state.forced_sample_count,
                ConservativeRaster:
                    windows::Win32::Graphics::Direct3D12::D3D12_CONSERVATIVE_RASTERIZATION_MODE(
                        rasterizer_state.conservative_raster as i32,
                    ),
            },
            DepthStencilState: D3D12_DEPTH_STENCIL_DESC {
                DepthEnable: windows::core::BOOL::from(depth_stencil_state.depth_enable),
                DepthWriteMask: windows::Win32::Graphics::Direct3D12::D3D12_DEPTH_WRITE_MASK(
                    depth_stencil_state.depth_write_mask as i32,
                ),
                DepthFunc: windows::Win32::Graphics::Direct3D12::D3D12_COMPARISON_FUNC(
                    depth_stencil_state.depth_func as i32,
                ),
                StencilEnable: windows::core::BOOL::from(depth_stencil_state.stencil_enable),
                StencilReadMask: depth_stencil_state.stencil_read_mask,
                StencilWriteMask: depth_stencil_state.stencil_write_mask,
                FrontFace: depth_op_to_windows(depth_stencil_state.front_face),
                BackFace: depth_op_to_windows(depth_stencil_state.back_face),
            },
            InputLayout: D3D12_INPUT_LAYOUT_DESC {
                pInputElementDescs: input_pointer,
                NumElements: input_count,
            },
            IBStripCutValue:
                windows::Win32::Graphics::Direct3D12::D3D12_INDEX_BUFFER_STRIP_CUT_VALUE(
                    *ib_strip_cut_value as i32,
                ),
            PrimitiveTopologyType:
                windows::Win32::Graphics::Direct3D12::D3D12_PRIMITIVE_TOPOLOGY_TYPE(
                    *primitive_topology_type as i32,
                ),
            NumRenderTargets: *num_render_targets,
            RTVFormats: rtv,
            DSVFormat: DXGI_FORMAT(*dsv_format as i32),
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: *sample_count,
                Quality: *sample_quality,
            },
            NodeMask: *node_mask,
            CachedPSO: if cached_len == 0 {
                D3D12_CACHED_PIPELINE_STATE {
                    pCachedBlob: std::ptr::null(),
                    CachedBlobSizeInBytes: 0,
                }
            } else {
                D3D12_CACHED_PIPELINE_STATE {
                    pCachedBlob: cached_ptr.cast(),
                    CachedBlobSizeInBytes: cached_len,
                }
            },
            Flags: D3D12_PIPELINE_STATE_FLAGS(*flags as i32),
        };
        Ok(built)
    }
}

pub struct BuiltComputePipeline {
    pub desc: D3D12_COMPUTE_PIPELINE_STATE_DESC,
    _cs: Vec<u8>,
    _cached: Vec<u8>,
}

impl BuiltComputePipeline {
    pub fn build(desc: &md::PipelineDesc, root_raw: *mut c_void) -> Result<Self, String> {
        let md::PipelineDesc::Compute(compute) = desc else {
            return Err("expected a compute pipeline state".to_owned());
        };
        let md::ComputePipeline {
            cs,
            node_mask,
            cached_pso,
            flags,
            ..
        } = compute.as_ref();
        let root_option = if root_raw.is_null() {
            None
        } else {
            Some(unsafe { ID3D12RootSignature::from_raw(root_raw) })
        };
        let mut built = Self {
            desc: D3D12_COMPUTE_PIPELINE_STATE_DESC::default(),
            _cs: sanitize_shader(cs.clone())?,
            _cached: cached_pso.clone(),
        };
        let cs_pointer = built._cs.as_ptr();
        let cs_len = built._cs.len();
        let cached_pointer = built._cached.as_ptr();
        let cached_len = built._cached.len();
        built.desc = D3D12_COMPUTE_PIPELINE_STATE_DESC {
            pRootSignature: std::mem::ManuallyDrop::new(root_option),
            CS: if cs_len == 0 {
                D3D12_SHADER_BYTECODE {
                    pShaderBytecode: std::ptr::null(),
                    BytecodeLength: 0,
                }
            } else {
                D3D12_SHADER_BYTECODE {
                    pShaderBytecode: cs_pointer.cast(),
                    BytecodeLength: cs_len,
                }
            },
            NodeMask: *node_mask,
            CachedPSO: if cached_len == 0 {
                D3D12_CACHED_PIPELINE_STATE {
                    pCachedBlob: std::ptr::null(),
                    CachedBlobSizeInBytes: 0,
                }
            } else {
                D3D12_CACHED_PIPELINE_STATE {
                    pCachedBlob: cached_pointer.cast(),
                    CachedBlobSizeInBytes: cached_len,
                }
            },
            Flags: D3D12_PIPELINE_STATE_FLAGS(*flags as i32),
        };
        Ok(built)
    }
}

fn align_up(value: usize, alignment: usize) -> Result<usize, String> {
    let mask = alignment.saturating_sub(1);
    value
        .checked_add(mask)
        .map(|value| value & !mask)
        .ok_or_else(|| "Direct3D 12 pipeline stream offset overflow".to_owned())
}

fn stream_subobject_layout(kind: i32) -> Result<(usize, usize), String> {
    use d3d12::*;
    let layout = match kind {
        0 => (
            std::mem::align_of::<*mut c_void>(),
            std::mem::size_of::<*mut c_void>(),
        ),
        1..=6 | 24 | 25 => (
            std::mem::align_of::<D3D12_SHADER_BYTECODE>(),
            std::mem::size_of::<D3D12_SHADER_BYTECODE>(),
        ),
        7 => (
            std::mem::align_of::<D3D12_STREAM_OUTPUT_DESC>(),
            std::mem::size_of::<D3D12_STREAM_OUTPUT_DESC>(),
        ),
        8 => (
            std::mem::align_of::<D3D12_BLEND_DESC>(),
            std::mem::size_of::<D3D12_BLEND_DESC>(),
        ),
        9 => (std::mem::align_of::<u32>(), std::mem::size_of::<u32>()),
        10 => (
            std::mem::align_of::<D3D12_RASTERIZER_DESC>(),
            std::mem::size_of::<D3D12_RASTERIZER_DESC>(),
        ),
        11 => (
            std::mem::align_of::<D3D12_DEPTH_STENCIL_DESC>(),
            std::mem::size_of::<D3D12_DEPTH_STENCIL_DESC>(),
        ),
        12 => (
            std::mem::align_of::<D3D12_INPUT_LAYOUT_DESC>(),
            std::mem::size_of::<D3D12_INPUT_LAYOUT_DESC>(),
        ),
        13 => (
            std::mem::align_of::<D3D12_INDEX_BUFFER_STRIP_CUT_VALUE>(),
            std::mem::size_of::<D3D12_INDEX_BUFFER_STRIP_CUT_VALUE>(),
        ),
        14 => (
            std::mem::align_of::<D3D12_PRIMITIVE_TOPOLOGY_TYPE>(),
            std::mem::size_of::<D3D12_PRIMITIVE_TOPOLOGY_TYPE>(),
        ),
        15 => (
            std::mem::align_of::<D3D12_RT_FORMAT_ARRAY>(),
            std::mem::size_of::<D3D12_RT_FORMAT_ARRAY>(),
        ),
        16 => (
            std::mem::align_of::<D3D12_DEPTH_STENCIL_FORMAT>(),
            std::mem::size_of::<D3D12_DEPTH_STENCIL_FORMAT>(),
        ),
        17 => (
            std::mem::align_of::<DXGI_SAMPLE_DESC>(),
            std::mem::size_of::<DXGI_SAMPLE_DESC>(),
        ),
        18 => (std::mem::align_of::<u32>(), std::mem::size_of::<u32>()),
        19 => (
            std::mem::align_of::<D3D12_CACHED_PIPELINE_STATE>(),
            std::mem::size_of::<D3D12_CACHED_PIPELINE_STATE>(),
        ),
        20 => (
            std::mem::align_of::<D3D12_PIPELINE_STATE_FLAGS>(),
            std::mem::size_of::<D3D12_PIPELINE_STATE_FLAGS>(),
        ),
        21 => (
            std::mem::align_of::<D3D12_DEPTH_STENCIL_DESC1>(),
            std::mem::size_of::<D3D12_DEPTH_STENCIL_DESC1>(),
        ),
        22 => (
            std::mem::align_of::<D3D12_VIEW_INSTANCING_DESC>(),
            std::mem::size_of::<D3D12_VIEW_INSTANCING_DESC>(),
        ),
        26 => (
            std::mem::align_of::<D3D12_DEPTH_STENCIL_DESC2>(),
            std::mem::size_of::<D3D12_DEPTH_STENCIL_DESC2>(),
        ),
        27 => (
            std::mem::align_of::<D3D12_RASTERIZER_DESC1>(),
            std::mem::size_of::<D3D12_RASTERIZER_DESC1>(),
        ),
        28 => (
            std::mem::align_of::<D3D12_RASTERIZER_DESC2>(),
            std::mem::size_of::<D3D12_RASTERIZER_DESC2>(),
        ),
        30 => (
            std::mem::align_of::<crate::windows::agility::ShaderCacheSessionSubobjectDesc>(),
            std::mem::size_of::<crate::windows::agility::ShaderCacheSessionSubobjectDesc>(),
        ),
        29 => (
            std::mem::align_of::<crate::windows::agility::SerializedRootSignature>(),
            std::mem::size_of::<crate::windows::agility::SerializedRootSignature>(),
        ),
        value => {
            return Err(format!(
                "Direct3D 12 pipeline stream subobject type {value} is not supported"
            ));
        }
    };
    Ok(layout)
}

pub(crate) fn stream_output_from_windows(
    desc: &d3d12::D3D12_STREAM_OUTPUT_DESC,
) -> Result<md::StreamOutput, String> {
    let mut entries = Vec::new();
    if desc.NumEntries != 0 {
        if desc.pSODeclaration.is_null() {
            return Err("Direct3D 12 stream output declaration is null".to_owned());
        }
        let raw =
            unsafe { std::slice::from_raw_parts(desc.pSODeclaration, desc.NumEntries as usize) };
        for entry in raw {
            entries.push(md::StreamOutputEntry {
                stream: entry.Stream,
                semantic_name: read_cstring(entry.SemanticName, "stream output semantic")?,
                semantic_index: entry.SemanticIndex,
                start_component: u32::from(entry.StartComponent),
                component_count: u32::from(entry.ComponentCount),
                output_slot: u32::from(entry.OutputSlot),
            });
        }
    }
    let mut buffer_strides = Vec::new();
    if desc.NumStrides != 0 {
        if desc.pBufferStrides.is_null() {
            return Err("Direct3D 12 stream output buffer strides are null".to_owned());
        }
        let raw =
            unsafe { std::slice::from_raw_parts(desc.pBufferStrides, desc.NumStrides as usize) };
        buffer_strides.extend_from_slice(raw);
    }
    Ok(md::StreamOutput {
        entries,
        buffer_strides,
        rasterized_stream: desc.RasterizedStream,
    })
}

pub(crate) fn blend_from_windows(desc: &d3d12::D3D12_BLEND_DESC) -> md::BlendDesc {
    let mut render_targets = [md::RenderTargetBlend {
        blend_enable: false,
        logic_op_enable: false,
        src_blend: 0,
        dest_blend: 0,
        blend_op: 0,
        src_blend_alpha: 0,
        dest_blend_alpha: 0,
        blend_op_alpha: 0,
        logic_op: 0,
        render_target_write_mask: 0,
    }; 8];
    for (target, source) in render_targets.iter_mut().zip(desc.RenderTarget.iter()) {
        *target = render_target_blend_from_windows(source);
    }
    md::BlendDesc {
        alpha_to_coverage_enable: desc.AlphaToCoverageEnable.0 != 0,
        independent_blend_enable: desc.IndependentBlendEnable.0 != 0,
        render_targets,
    }
}

pub(crate) fn blend_to_windows(desc: &md::BlendDesc) -> d3d12::D3D12_BLEND_DESC {
    let mut render_targets = [d3d12::D3D12_RENDER_TARGET_BLEND_DESC::default(); 8];
    for (target, source) in render_targets.iter_mut().zip(desc.render_targets.iter()) {
        *target = render_target_blend_to_windows(*source);
    }
    d3d12::D3D12_BLEND_DESC {
        AlphaToCoverageEnable: windows::core::BOOL::from(desc.alpha_to_coverage_enable),
        IndependentBlendEnable: windows::core::BOOL::from(desc.independent_blend_enable),
        RenderTarget: render_targets,
    }
}

pub(crate) fn rasterizer_from_windows(desc: &d3d12::D3D12_RASTERIZER_DESC) -> md::RasterizerDesc {
    md::RasterizerDesc {
        fill_mode: desc.FillMode.0 as u32,
        cull_mode: desc.CullMode.0 as u32,
        front_counter_clockwise: desc.FrontCounterClockwise.0 != 0,
        depth_bias: desc.DepthBias,
        depth_bias_clamp: desc.DepthBiasClamp,
        slope_scaled_depth_bias: desc.SlopeScaledDepthBias,
        depth_clip_enable: desc.DepthClipEnable.0 != 0,
        multisample_enable: desc.MultisampleEnable.0 != 0,
        antialiased_line_enable: desc.AntialiasedLineEnable.0 != 0,
        forced_sample_count: desc.ForcedSampleCount,
        conservative_raster: desc.ConservativeRaster.0 as u32,
    }
}

pub(crate) fn rasterizer_to_windows(desc: &md::RasterizerDesc) -> d3d12::D3D12_RASTERIZER_DESC {
    d3d12::D3D12_RASTERIZER_DESC {
        FillMode: d3d12::D3D12_FILL_MODE(desc.fill_mode as i32),
        CullMode: d3d12::D3D12_CULL_MODE(desc.cull_mode as i32),
        FrontCounterClockwise: windows::core::BOOL::from(desc.front_counter_clockwise),
        DepthBias: desc.depth_bias,
        DepthBiasClamp: desc.depth_bias_clamp,
        SlopeScaledDepthBias: desc.slope_scaled_depth_bias,
        DepthClipEnable: windows::core::BOOL::from(desc.depth_clip_enable),
        MultisampleEnable: windows::core::BOOL::from(desc.multisample_enable),
        AntialiasedLineEnable: windows::core::BOOL::from(desc.antialiased_line_enable),
        ForcedSampleCount: desc.forced_sample_count,
        ConservativeRaster: d3d12::D3D12_CONSERVATIVE_RASTERIZATION_MODE(
            desc.conservative_raster as i32,
        ),
    }
}

pub(crate) fn depth_stencil_from_windows(
    desc: &d3d12::D3D12_DEPTH_STENCIL_DESC,
) -> md::DepthStencilDesc {
    md::DepthStencilDesc {
        depth_enable: desc.DepthEnable.0 != 0,
        depth_write_mask: desc.DepthWriteMask.0 as u32,
        depth_func: desc.DepthFunc.0 as u32,
        stencil_enable: desc.StencilEnable.0 != 0,
        stencil_read_mask: desc.StencilReadMask,
        stencil_write_mask: desc.StencilWriteMask,
        front_face: depth_op_from_windows(desc.FrontFace),
        back_face: depth_op_from_windows(desc.BackFace),
    }
}

pub(crate) fn depth_stencil_to_windows(
    desc: &md::DepthStencilDesc,
) -> d3d12::D3D12_DEPTH_STENCIL_DESC {
    d3d12::D3D12_DEPTH_STENCIL_DESC {
        DepthEnable: windows::core::BOOL::from(desc.depth_enable),
        DepthWriteMask: d3d12::D3D12_DEPTH_WRITE_MASK(desc.depth_write_mask as i32),
        DepthFunc: d3d12::D3D12_COMPARISON_FUNC(desc.depth_func as i32),
        StencilEnable: windows::core::BOOL::from(desc.stencil_enable),
        StencilReadMask: desc.stencil_read_mask,
        StencilWriteMask: desc.stencil_write_mask,
        FrontFace: depth_op_to_windows(desc.front_face),
        BackFace: depth_op_to_windows(desc.back_face),
    }
}

pub(crate) fn depth_stencil_from_windows1(
    desc: &d3d12::D3D12_DEPTH_STENCIL_DESC1,
) -> md::DepthStencilDesc1 {
    md::DepthStencilDesc1 {
        depth_enable: desc.DepthEnable.0 != 0,
        depth_write_mask: desc.DepthWriteMask.0 as u32,
        depth_func: desc.DepthFunc.0 as u32,
        stencil_enable: desc.StencilEnable.0 != 0,
        stencil_read_mask: desc.StencilReadMask,
        stencil_write_mask: desc.StencilWriteMask,
        front_face: depth_op_from_windows(desc.FrontFace),
        back_face: depth_op_from_windows(desc.BackFace),
        depth_bounds_test_enable: desc.DepthBoundsTestEnable.0 != 0,
    }
}

pub(crate) fn depth_stencil_to_windows1(
    desc: &md::DepthStencilDesc1,
) -> d3d12::D3D12_DEPTH_STENCIL_DESC1 {
    d3d12::D3D12_DEPTH_STENCIL_DESC1 {
        DepthEnable: windows::core::BOOL::from(desc.depth_enable),
        DepthWriteMask: d3d12::D3D12_DEPTH_WRITE_MASK(desc.depth_write_mask as i32),
        DepthFunc: d3d12::D3D12_COMPARISON_FUNC(desc.depth_func as i32),
        StencilEnable: windows::core::BOOL::from(desc.stencil_enable),
        StencilReadMask: desc.stencil_read_mask,
        StencilWriteMask: desc.stencil_write_mask,
        FrontFace: depth_op_to_windows(desc.front_face),
        BackFace: depth_op_to_windows(desc.back_face),
        DepthBoundsTestEnable: windows::core::BOOL::from(desc.depth_bounds_test_enable),
    }
}

fn depth_op1_from_windows(desc: d3d12::D3D12_DEPTH_STENCILOP_DESC1) -> md::DepthStencilOp1 {
    md::DepthStencilOp1 {
        stencil_fail_op: desc.StencilFailOp.0 as u32,
        stencil_depth_fail_op: desc.StencilDepthFailOp.0 as u32,
        stencil_pass_op: desc.StencilPassOp.0 as u32,
        stencil_func: desc.StencilFunc.0 as u32,
        stencil_read_mask: desc.StencilReadMask,
        stencil_write_mask: desc.StencilWriteMask,
    }
}

fn depth_op1_to_windows(desc: md::DepthStencilOp1) -> d3d12::D3D12_DEPTH_STENCILOP_DESC1 {
    d3d12::D3D12_DEPTH_STENCILOP_DESC1 {
        StencilFailOp: d3d12::D3D12_STENCIL_OP(desc.stencil_fail_op as i32),
        StencilDepthFailOp: d3d12::D3D12_STENCIL_OP(desc.stencil_depth_fail_op as i32),
        StencilPassOp: d3d12::D3D12_STENCIL_OP(desc.stencil_pass_op as i32),
        StencilFunc: d3d12::D3D12_COMPARISON_FUNC(desc.stencil_func as i32),
        StencilReadMask: desc.stencil_read_mask,
        StencilWriteMask: desc.stencil_write_mask,
    }
}

pub(crate) fn depth_stencil_from_windows2(
    desc: &d3d12::D3D12_DEPTH_STENCIL_DESC2,
) -> md::DepthStencilDesc2 {
    md::DepthStencilDesc2 {
        depth_enable: desc.DepthEnable.0 != 0,
        depth_write_mask: desc.DepthWriteMask.0 as u32,
        depth_func: desc.DepthFunc.0 as u32,
        stencil_enable: desc.StencilEnable.0 != 0,
        front_face: depth_op1_from_windows(desc.FrontFace),
        back_face: depth_op1_from_windows(desc.BackFace),
        depth_bounds_test_enable: desc.DepthBoundsTestEnable.0 != 0,
    }
}

pub(crate) fn depth_stencil_to_windows2(
    desc: &md::DepthStencilDesc2,
) -> d3d12::D3D12_DEPTH_STENCIL_DESC2 {
    d3d12::D3D12_DEPTH_STENCIL_DESC2 {
        DepthEnable: windows::core::BOOL::from(desc.depth_enable),
        DepthWriteMask: d3d12::D3D12_DEPTH_WRITE_MASK(desc.depth_write_mask as i32),
        DepthFunc: d3d12::D3D12_COMPARISON_FUNC(desc.depth_func as i32),
        StencilEnable: windows::core::BOOL::from(desc.stencil_enable),
        FrontFace: depth_op1_to_windows(desc.front_face),
        BackFace: depth_op1_to_windows(desc.back_face),
        DepthBoundsTestEnable: windows::core::BOOL::from(desc.depth_bounds_test_enable),
    }
}

pub(crate) fn input_layout_from_windows(
    desc: &d3d12::D3D12_INPUT_LAYOUT_DESC,
) -> Result<Vec<md::InputElement>, String> {
    let mut elements = Vec::new();
    if desc.NumElements != 0 {
        if desc.pInputElementDescs.is_null() {
            return Err("Direct3D 12 input layout is null".to_owned());
        }
        let raw = unsafe {
            std::slice::from_raw_parts(desc.pInputElementDescs, desc.NumElements as usize)
        };
        for element in raw {
            elements.push(md::InputElement {
                semantic_name: read_cstring(element.SemanticName, "input semantic")?,
                semantic_index: element.SemanticIndex,
                format: element.Format.0 as u32,
                input_slot: element.InputSlot,
                aligned_byte_offset: element.AlignedByteOffset,
                input_slot_class: element.InputSlotClass.0 as u32,
                instance_data_step_rate: element.InstanceDataStepRate,
            });
        }
    }
    Ok(elements)
}

pub fn stream_from_windows(
    desc: &d3d12::D3D12_PIPELINE_STATE_STREAM_DESC,
    resolve_root: &mut dyn FnMut(*mut c_void) -> Result<Option<ObjectId>, String>,
    resolve_session: &mut dyn FnMut(*mut c_void) -> Result<Option<ObjectId>, String>,
) -> Result<md::PipelineDesc, String> {
    use d3d12::*;
    if desc.SizeInBytes != 0 && desc.pPipelineStateSubobjectStream.is_null() {
        return Err("Direct3D 12 pipeline stream pointer is null".to_owned());
    }
    let base = desc.pPipelineStateSubobjectStream.cast::<u8>();
    let mut offset = 0usize;
    let mut subobjects = Vec::new();
    while offset < desc.SizeInBytes {
        if offset
            .checked_add(4)
            .is_none_or(|end| end > desc.SizeInBytes)
        {
            return Err("Direct3D 12 pipeline stream ends before a subobject type".to_owned());
        }
        let kind = unsafe { std::ptr::read_unaligned(base.add(offset).cast::<i32>()) };
        let (alignment, size) = stream_subobject_layout(kind)?;
        let data_offset = align_up(
            offset
                .checked_add(4)
                .ok_or_else(|| "Direct3D 12 pipeline stream offset overflow".to_owned())?,
            alignment,
        )?;
        let end = data_offset
            .checked_add(size)
            .ok_or_else(|| "Direct3D 12 pipeline stream size overflow".to_owned())?;
        if end > desc.SizeInBytes {
            return Err(format!(
                "Direct3D 12 pipeline stream subobject {kind} is truncated"
            ));
        }
        let pointer = unsafe { base.add(data_offset) };
        let subobject = match kind {
            0 => {
                let raw = unsafe { std::ptr::read_unaligned(pointer.cast::<*mut c_void>()) };
                md::PipelineSubobject::RootSignature {
                    root_signature: resolve_root(raw)?,
                }
            }
            1..=6 | 24 | 25 => {
                let bytecode =
                    unsafe { std::ptr::read_unaligned(pointer.cast::<D3D12_SHADER_BYTECODE>()) };
                let bytes = read_bytecode(&bytecode, "pipeline shader")?;
                match kind {
                    1 => md::PipelineSubobject::VertexShader(bytes),
                    2 => md::PipelineSubobject::PixelShader(bytes),
                    3 => md::PipelineSubobject::DomainShader(bytes),
                    4 => md::PipelineSubobject::HullShader(bytes),
                    5 => md::PipelineSubobject::GeometryShader(bytes),
                    6 => md::PipelineSubobject::ComputeShader(bytes),
                    24 => md::PipelineSubobject::AmplificationShader(bytes),
                    _ => md::PipelineSubobject::MeshShader(bytes),
                }
            }
            7 => {
                let value =
                    unsafe { std::ptr::read_unaligned(pointer.cast::<D3D12_STREAM_OUTPUT_DESC>()) };
                md::PipelineSubobject::StreamOutput(stream_output_from_windows(&value)?)
            }
            8 => {
                let value = unsafe { std::ptr::read_unaligned(pointer.cast::<D3D12_BLEND_DESC>()) };
                md::PipelineSubobject::Blend(Box::new(blend_from_windows(&value)))
            }
            9 => {
                let value = unsafe { std::ptr::read_unaligned(pointer.cast::<u32>()) };
                md::PipelineSubobject::SampleMask(value)
            }
            10 => {
                let value =
                    unsafe { std::ptr::read_unaligned(pointer.cast::<D3D12_RASTERIZER_DESC>()) };
                md::PipelineSubobject::Rasterizer(rasterizer_from_windows(&value))
            }
            11 => {
                let value =
                    unsafe { std::ptr::read_unaligned(pointer.cast::<D3D12_DEPTH_STENCIL_DESC>()) };
                md::PipelineSubobject::DepthStencil(depth_stencil_from_windows(&value))
            }
            12 => {
                let value =
                    unsafe { std::ptr::read_unaligned(pointer.cast::<D3D12_INPUT_LAYOUT_DESC>()) };
                md::PipelineSubobject::InputLayout(input_layout_from_windows(&value)?)
            }
            13 => {
                let value = unsafe {
                    std::ptr::read_unaligned(pointer.cast::<D3D12_INDEX_BUFFER_STRIP_CUT_VALUE>())
                };
                md::PipelineSubobject::IbStripCutValue(value.0 as u32)
            }
            14 => {
                let value = unsafe {
                    std::ptr::read_unaligned(pointer.cast::<D3D12_PRIMITIVE_TOPOLOGY_TYPE>())
                };
                md::PipelineSubobject::PrimitiveTopology(value.0 as u32)
            }
            15 => {
                let value =
                    unsafe { std::ptr::read_unaligned(pointer.cast::<D3D12_RT_FORMAT_ARRAY>()) };
                let mut formats = [0u32; 8];
                for (format, source) in formats.iter_mut().zip(value.RTFormats.iter()) {
                    *format = source.0 as u32;
                }
                md::PipelineSubobject::RenderTargetFormats {
                    num_render_targets: value.NumRenderTargets,
                    formats,
                }
            }
            16 => {
                let value = unsafe {
                    std::ptr::read_unaligned(pointer.cast::<D3D12_DEPTH_STENCIL_FORMAT>())
                };
                md::PipelineSubobject::DepthStencilFormat(value.DepthStencilFormat.0 as u32)
            }
            17 => {
                let value = unsafe { std::ptr::read_unaligned(pointer.cast::<DXGI_SAMPLE_DESC>()) };
                md::PipelineSubobject::SampleDesc {
                    count: value.Count,
                    quality: value.Quality,
                }
            }
            18 => {
                let value = unsafe { std::ptr::read_unaligned(pointer.cast::<u32>()) };
                md::PipelineSubobject::NodeMask(value)
            }
            19 => {
                let value = unsafe {
                    std::ptr::read_unaligned(pointer.cast::<D3D12_CACHED_PIPELINE_STATE>())
                };
                md::PipelineSubobject::CachedPso(read_cached(&value)?)
            }
            20 => {
                let value = unsafe {
                    std::ptr::read_unaligned(pointer.cast::<D3D12_PIPELINE_STATE_FLAGS>())
                };
                md::PipelineSubobject::Flags(value.0 as u32)
            }
            21 => {
                let value = unsafe {
                    std::ptr::read_unaligned(pointer.cast::<D3D12_DEPTH_STENCIL_DESC1>())
                };
                md::PipelineSubobject::DepthStencil1(depth_stencil_from_windows1(&value))
            }
            22 => {
                let value = unsafe {
                    std::ptr::read_unaligned(pointer.cast::<D3D12_VIEW_INSTANCING_DESC>())
                };
                let mut locations = Vec::with_capacity(value.ViewInstanceCount as usize);
                if value.ViewInstanceCount != 0 {
                    if value.pViewInstanceLocations.is_null() {
                        return Err("Direct3D 12 view instancing locations are null".to_owned());
                    }
                    for location in unsafe {
                        std::slice::from_raw_parts(
                            value.pViewInstanceLocations,
                            value.ViewInstanceCount as usize,
                        )
                    } {
                        locations.push(md::ViewInstanceLocation {
                            viewport_array_index: location.ViewportArrayIndex,
                            render_target_array_index: location.RenderTargetArrayIndex,
                        });
                    }
                }
                md::PipelineSubobject::ViewInstancing {
                    locations,
                    flags: value.Flags.0 as u32,
                }
            }
            26 => {
                let value = unsafe {
                    std::ptr::read_unaligned(pointer.cast::<D3D12_DEPTH_STENCIL_DESC2>())
                };
                md::PipelineSubobject::DepthStencil2(depth_stencil_from_windows2(&value))
            }
            27 => {
                let value =
                    unsafe { std::ptr::read_unaligned(pointer.cast::<D3D12_RASTERIZER_DESC1>()) };
                md::PipelineSubobject::Rasterizer1(md::RasterizerDesc1 {
                    fill_mode: value.FillMode.0 as u32,
                    cull_mode: value.CullMode.0 as u32,
                    front_counter_clockwise: value.FrontCounterClockwise.0 != 0,
                    depth_bias: value.DepthBias,
                    depth_bias_clamp: value.DepthBiasClamp,
                    slope_scaled_depth_bias: value.SlopeScaledDepthBias,
                    depth_clip_enable: value.DepthClipEnable.0 != 0,
                    multisample_enable: value.MultisampleEnable.0 != 0,
                    antialiased_line_enable: value.AntialiasedLineEnable.0 != 0,
                    forced_sample_count: value.ForcedSampleCount,
                    conservative_raster: value.ConservativeRaster.0 as u32,
                })
            }
            28 => {
                let value =
                    unsafe { std::ptr::read_unaligned(pointer.cast::<D3D12_RASTERIZER_DESC2>()) };
                md::PipelineSubobject::Rasterizer2(md::RasterizerDesc2 {
                    fill_mode: value.FillMode.0 as u32,
                    cull_mode: value.CullMode.0 as u32,
                    front_counter_clockwise: value.FrontCounterClockwise.0 != 0,
                    depth_bias: value.DepthBias,
                    depth_bias_clamp: value.DepthBiasClamp,
                    slope_scaled_depth_bias: value.SlopeScaledDepthBias,
                    depth_clip_enable: value.DepthClipEnable.0 != 0,
                    line_rasterization_mode: value.LineRasterizationMode.0 as u32,
                    forced_sample_count: value.ForcedSampleCount,
                    conservative_raster: value.ConservativeRaster.0 as u32,
                })
            }
            30 => {
                let value = unsafe {
                    std::ptr::read_unaligned(
                        pointer.cast::<crate::windows::agility::ShaderCacheSessionSubobjectDesc>(),
                    )
                };
                md::PipelineSubobject::Psdb {
                    session: resolve_session(value.session)?,
                    flags: value.flags,
                }
            }
            29 => {
                let value = unsafe {
                    std::ptr::read_unaligned(
                        pointer.cast::<crate::windows::agility::SerializedRootSignature>(),
                    )
                };
                if value.size_in_bytes != 0 && value.blob.is_null() {
                    return Err(
                        "Direct3D 12 pipeline serialized root signature blob is null".to_owned(),
                    );
                }
                let blob = if value.size_in_bytes == 0 {
                    Vec::new()
                } else {
                    unsafe {
                        std::slice::from_raw_parts(value.blob.cast::<u8>(), value.size_in_bytes)
                    }
                    .to_vec()
                };
                md::PipelineSubobject::SerializedRootSignature(blob)
            }
            value => {
                return Err(format!(
                    "Direct3D 12 pipeline stream subobject type {value} is not supported"
                ));
            }
        };
        subobjects.push(subobject);
        offset = align_up(end, 8)?;
    }
    Ok(md::PipelineDesc::Stream(Box::new(md::StreamPipeline {
        subobjects,
    })))
}

struct StreamWriter {
    words: Vec<u64>,
    len: usize,
    arena: Vec<Box<dyn Any>>,
}

impl StreamWriter {
    fn new() -> Self {
        Self {
            words: Vec::new(),
            len: 0,
            arena: Vec::new(),
        }
    }

    fn ensure(&mut self, bytes: usize) {
        let words = bytes.div_ceil(8);
        if self.words.len() < words {
            self.words.resize(words, 0);
        }
    }

    fn as_mut_bytes(&mut self) -> *mut u8 {
        self.words.as_mut_ptr().cast::<u8>()
    }

    fn push<T: 'static>(&mut self, kind: i32, value: T) {
        let alignment = std::mem::align_of::<T>();
        let size = std::mem::size_of::<T>();
        let data_offset = align_up(self.len + 4, alignment).expect("stream layout fits");
        let end = align_up(data_offset + size, 8).expect("stream layout fits");
        self.ensure(end);
        let base = self.as_mut_bytes();
        unsafe {
            std::ptr::write(base.add(self.len).cast::<i32>(), kind);
            std::ptr::copy_nonoverlapping(
                std::ptr::from_ref(&value).cast::<u8>(),
                base.add(data_offset),
                size,
            );
        }
        self.len = end;
    }

    fn keep<T: 'static>(&mut self, value: T) -> *mut T {
        let boxed = Box::new(value);
        let pointer = (&*boxed) as *const T as *mut T;
        self.arena.push(boxed);
        pointer
    }
}

impl StreamWriter {
    fn cstr_pointer(&mut self, value: &str) -> *const u8 {
        let mut bytes = value.as_bytes().to_vec();
        bytes.push(0);
        let pointer = bytes.as_ptr();
        let _ = self.keep(bytes);
        pointer
    }

    fn slice<T: 'static>(&mut self, values: Vec<T>) -> (*const T, usize) {
        let length = values.len();
        if values.is_empty() {
            return (std::ptr::null(), 0);
        }
        let data = values.into_boxed_slice();
        let pointer = data.as_ptr();
        self.arena.push(Box::new(data));
        (pointer, length)
    }

    fn bytes(&mut self, bytes: &[u8]) -> *const c_void {
        if bytes.is_empty() {
            return std::ptr::null();
        }
        let data = bytes.to_vec().into_boxed_slice();
        let pointer = data.as_ptr();
        self.arena.push(Box::new(data));
        pointer.cast()
    }

    fn bytecode(&mut self, bytes: &[u8]) -> d3d12::D3D12_SHADER_BYTECODE {
        if bytes.is_empty() {
            d3d12::D3D12_SHADER_BYTECODE {
                pShaderBytecode: std::ptr::null(),
                BytecodeLength: 0,
            }
        } else {
            d3d12::D3D12_SHADER_BYTECODE {
                pShaderBytecode: self.bytes(bytes),
                BytecodeLength: bytes.len(),
            }
        }
    }
}

fn stream_output_to_windows(
    writer: &mut StreamWriter,
    desc: &md::StreamOutput,
) -> d3d12::D3D12_STREAM_OUTPUT_DESC {
    let mut entries = Vec::with_capacity(desc.entries.len());
    for entry in &desc.entries {
        entries.push(d3d12::D3D12_SO_DECLARATION_ENTRY {
            Stream: entry.stream,
            SemanticName: windows::core::PCSTR(writer.cstr_pointer(&entry.semantic_name)),
            SemanticIndex: entry.semantic_index,
            StartComponent: entry.start_component as u8,
            ComponentCount: entry.component_count as u8,
            OutputSlot: entry.output_slot as u8,
        });
    }
    let (declaration, count) = writer.slice(entries);
    let (strides, stride_count) = writer.slice(desc.buffer_strides.clone());
    d3d12::D3D12_STREAM_OUTPUT_DESC {
        pSODeclaration: declaration,
        NumEntries: count as u32,
        pBufferStrides: strides,
        NumStrides: stride_count as u32,
        RasterizedStream: desc.rasterized_stream,
    }
}

fn input_layout_to_windows(
    writer: &mut StreamWriter,
    elements: &[md::InputElement],
) -> d3d12::D3D12_INPUT_LAYOUT_DESC {
    let mut converted = Vec::with_capacity(elements.len());
    for element in elements {
        converted.push(d3d12::D3D12_INPUT_ELEMENT_DESC {
            SemanticName: windows::core::PCSTR(writer.cstr_pointer(&element.semantic_name)),
            SemanticIndex: element.semantic_index,
            Format: DXGI_FORMAT(element.format as i32),
            InputSlot: element.input_slot,
            AlignedByteOffset: element.aligned_byte_offset,
            InputSlotClass: D3D12_INPUT_CLASSIFICATION(element.input_slot_class as i32),
            InstanceDataStepRate: element.instance_data_step_rate,
        });
    }
    let (pointer, count) = writer.slice(converted);
    d3d12::D3D12_INPUT_LAYOUT_DESC {
        pInputElementDescs: pointer,
        NumElements: count as u32,
    }
}

fn rasterizer1_to_windows(desc: &md::RasterizerDesc1) -> d3d12::D3D12_RASTERIZER_DESC1 {
    d3d12::D3D12_RASTERIZER_DESC1 {
        FillMode: d3d12::D3D12_FILL_MODE(desc.fill_mode as i32),
        CullMode: d3d12::D3D12_CULL_MODE(desc.cull_mode as i32),
        FrontCounterClockwise: windows::core::BOOL::from(desc.front_counter_clockwise),
        DepthBias: desc.depth_bias,
        DepthBiasClamp: desc.depth_bias_clamp,
        SlopeScaledDepthBias: desc.slope_scaled_depth_bias,
        DepthClipEnable: windows::core::BOOL::from(desc.depth_clip_enable),
        MultisampleEnable: windows::core::BOOL::from(desc.multisample_enable),
        AntialiasedLineEnable: windows::core::BOOL::from(desc.antialiased_line_enable),
        ForcedSampleCount: desc.forced_sample_count,
        ConservativeRaster: d3d12::D3D12_CONSERVATIVE_RASTERIZATION_MODE(
            desc.conservative_raster as i32,
        ),
    }
}

fn rasterizer2_to_windows(desc: &md::RasterizerDesc2) -> d3d12::D3D12_RASTERIZER_DESC2 {
    d3d12::D3D12_RASTERIZER_DESC2 {
        FillMode: d3d12::D3D12_FILL_MODE(desc.fill_mode as i32),
        CullMode: d3d12::D3D12_CULL_MODE(desc.cull_mode as i32),
        FrontCounterClockwise: windows::core::BOOL::from(desc.front_counter_clockwise),
        DepthBias: desc.depth_bias,
        DepthBiasClamp: desc.depth_bias_clamp,
        SlopeScaledDepthBias: desc.slope_scaled_depth_bias,
        DepthClipEnable: windows::core::BOOL::from(desc.depth_clip_enable),
        LineRasterizationMode: d3d12::D3D12_LINE_RASTERIZATION_MODE(
            desc.line_rasterization_mode as i32,
        ),
        ForcedSampleCount: desc.forced_sample_count,
        ConservativeRaster: d3d12::D3D12_CONSERVATIVE_RASTERIZATION_MODE(
            desc.conservative_raster as i32,
        ),
    }
}

pub struct BuiltStreamPipeline {
    pub desc: d3d12::D3D12_PIPELINE_STATE_STREAM_DESC,
    _words: Vec<u64>,
    _arena: Vec<Box<dyn Any>>,
}

impl BuiltStreamPipeline {
    pub fn build(
        desc: &md::PipelineDesc,
        resolve_root: &mut dyn FnMut(ObjectId) -> *mut c_void,
        resolve_session: &mut dyn FnMut(ObjectId) -> *mut c_void,
    ) -> Result<Self, String> {
        Self::build_inner(desc, None, resolve_root, resolve_session)
    }

    pub fn build_with_root(
        desc: &md::PipelineDesc,
        root_override: *mut c_void,
        resolve_root: &mut dyn FnMut(ObjectId) -> *mut c_void,
        resolve_session: &mut dyn FnMut(ObjectId) -> *mut c_void,
    ) -> Result<Self, String> {
        Self::build_inner(desc, Some(root_override), resolve_root, resolve_session)
    }

    fn build_inner(
        desc: &md::PipelineDesc,
        root_override: Option<*mut c_void>,
        resolve_root: &mut dyn FnMut(ObjectId) -> *mut c_void,
        resolve_session: &mut dyn FnMut(ObjectId) -> *mut c_void,
    ) -> Result<Self, String> {
        use d3d12::*;
        let md::PipelineDesc::Stream(stream) = desc else {
            return Err("expected a pipeline state stream".to_owned());
        };
        let mut writer = StreamWriter::new();
        for subobject in &stream.subobjects {
            match subobject {
                md::PipelineSubobject::RootSignature { root_signature } => {
                    let raw = match root_override {
                        Some(raw) => raw,
                        None => root_signature.map_or(std::ptr::null_mut(), &mut *resolve_root),
                    };
                    writer.push(0, raw);
                }
                md::PipelineSubobject::VertexShader(bytes) => {
                    let sanitized = sanitize_shader(bytes.clone())?;
                    let bytecode = writer.bytecode(&sanitized);
                    writer.push(1, bytecode);
                }
                md::PipelineSubobject::PixelShader(bytes) => {
                    let sanitized = sanitize_shader(bytes.clone())?;
                    let bytecode = writer.bytecode(&sanitized);
                    writer.push(2, bytecode);
                }
                md::PipelineSubobject::DomainShader(bytes) => {
                    let sanitized = sanitize_shader(bytes.clone())?;
                    let bytecode = writer.bytecode(&sanitized);
                    writer.push(3, bytecode);
                }
                md::PipelineSubobject::HullShader(bytes) => {
                    let sanitized = sanitize_shader(bytes.clone())?;
                    let bytecode = writer.bytecode(&sanitized);
                    writer.push(4, bytecode);
                }
                md::PipelineSubobject::GeometryShader(bytes) => {
                    let sanitized = sanitize_shader(bytes.clone())?;
                    let bytecode = writer.bytecode(&sanitized);
                    writer.push(5, bytecode);
                }
                md::PipelineSubobject::ComputeShader(bytes) => {
                    let sanitized = sanitize_shader(bytes.clone())?;
                    let bytecode = writer.bytecode(&sanitized);
                    writer.push(6, bytecode);
                }
                md::PipelineSubobject::StreamOutput(output) => {
                    let value = stream_output_to_windows(&mut writer, output);
                    writer.push(7, value);
                }
                md::PipelineSubobject::Blend(blend) => {
                    let value = blend_to_windows(blend);
                    writer.push(8, value);
                }
                md::PipelineSubobject::SampleMask(value) => writer.push(9, *value),
                md::PipelineSubobject::Rasterizer(rasterizer) => {
                    let value = rasterizer_to_windows(rasterizer);
                    writer.push(10, value);
                }
                md::PipelineSubobject::DepthStencil(state) => {
                    let value = depth_stencil_to_windows(state);
                    writer.push(11, value);
                }
                md::PipelineSubobject::InputLayout(elements) => {
                    let value = input_layout_to_windows(&mut writer, elements);
                    writer.push(12, value);
                }
                md::PipelineSubobject::IbStripCutValue(value) => {
                    writer.push(13, D3D12_INDEX_BUFFER_STRIP_CUT_VALUE(*value as i32));
                }
                md::PipelineSubobject::PrimitiveTopology(value) => {
                    writer.push(14, D3D12_PRIMITIVE_TOPOLOGY_TYPE(*value as i32));
                }
                md::PipelineSubobject::RenderTargetFormats {
                    num_render_targets,
                    formats,
                } => {
                    let mut rt_formats = [DXGI_FORMAT(0); 8];
                    for (target, format) in rt_formats.iter_mut().zip(formats.iter()) {
                        *target = DXGI_FORMAT(*format as i32);
                    }
                    writer.push(
                        15,
                        D3D12_RT_FORMAT_ARRAY {
                            RTFormats: rt_formats,
                            NumRenderTargets: *num_render_targets,
                        },
                    );
                }
                md::PipelineSubobject::DepthStencilFormat(format) => {
                    writer.push(
                        16,
                        D3D12_DEPTH_STENCIL_FORMAT {
                            DepthStencilFormat: DXGI_FORMAT(*format as i32),
                        },
                    );
                }
                md::PipelineSubobject::SampleDesc { count, quality } => {
                    writer.push(
                        17,
                        DXGI_SAMPLE_DESC {
                            Count: *count,
                            Quality: *quality,
                        },
                    );
                }
                md::PipelineSubobject::NodeMask(value) => writer.push(18, *value),
                md::PipelineSubobject::CachedPso(bytes) => {
                    let pointer = writer.bytes(bytes);
                    writer.push(
                        19,
                        D3D12_CACHED_PIPELINE_STATE {
                            pCachedBlob: pointer,
                            CachedBlobSizeInBytes: bytes.len(),
                        },
                    );
                }
                md::PipelineSubobject::Flags(value) => {
                    writer.push(20, D3D12_PIPELINE_STATE_FLAGS(*value as i32));
                }
                md::PipelineSubobject::DepthStencil1(state) => {
                    let value = depth_stencil_to_windows1(state);
                    writer.push(21, value);
                }
                md::PipelineSubobject::ViewInstancing { locations, flags } => {
                    let mut converted = Vec::with_capacity(locations.len());
                    for location in locations {
                        converted.push(D3D12_VIEW_INSTANCE_LOCATION {
                            ViewportArrayIndex: location.viewport_array_index,
                            RenderTargetArrayIndex: location.render_target_array_index,
                        });
                    }
                    let (pointer, count) = writer.slice(converted);
                    writer.push(
                        22,
                        D3D12_VIEW_INSTANCING_DESC {
                            ViewInstanceCount: count as u32,
                            pViewInstanceLocations: pointer,
                            Flags: D3D12_VIEW_INSTANCING_FLAGS(*flags as i32),
                        },
                    );
                }
                md::PipelineSubobject::AmplificationShader(bytes) => {
                    let sanitized = sanitize_shader(bytes.clone())?;
                    let bytecode = writer.bytecode(&sanitized);
                    writer.push(24, bytecode);
                }
                md::PipelineSubobject::MeshShader(bytes) => {
                    let sanitized = sanitize_shader(bytes.clone())?;
                    let bytecode = writer.bytecode(&sanitized);
                    writer.push(25, bytecode);
                }
                md::PipelineSubobject::DepthStencil2(state) => {
                    let value = depth_stencil_to_windows2(state);
                    writer.push(26, value);
                }
                md::PipelineSubobject::Rasterizer1(rasterizer) => {
                    let value = rasterizer1_to_windows(rasterizer);
                    writer.push(27, value);
                }
                md::PipelineSubobject::Rasterizer2(rasterizer) => {
                    let value = rasterizer2_to_windows(rasterizer);
                    writer.push(28, value);
                }
                md::PipelineSubobject::Psdb { session, flags } => {
                    let session = session.map_or(std::ptr::null_mut(), &mut *resolve_session);
                    writer.push(
                        30,
                        crate::windows::agility::ShaderCacheSessionSubobjectDesc {
                            session,
                            flags: *flags,
                        },
                    );
                }
                md::PipelineSubobject::SerializedRootSignature(blob) => {
                    let pointer = writer.bytes(blob);
                    writer.push(
                        29,
                        crate::windows::agility::SerializedRootSignature {
                            blob: pointer,
                            size_in_bytes: blob.len(),
                        },
                    );
                }
            }
        }
        let size = writer.len;
        let pointer = writer.words.as_mut_ptr().cast::<c_void>();
        Ok(Self {
            desc: D3D12_PIPELINE_STATE_STREAM_DESC {
                SizeInBytes: size,
                pPipelineStateSubobjectStream: pointer,
            },
            _words: writer.words,
            _arena: writer.arena,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serialized_root_signature_builds_and_parses() {
        let desc = md::PipelineDesc::Stream(Box::new(md::StreamPipeline {
            subobjects: vec![
                md::PipelineSubobject::SerializedRootSignature(vec![1, 2, 3, 4]),
                md::PipelineSubobject::VertexShader(vec![5, 6, 7]),
            ],
        }));
        let mut resolve_root = |_: ObjectId| std::ptr::null_mut();
        let mut resolve_session = |_: ObjectId| std::ptr::null_mut();
        let built =
            BuiltStreamPipeline::build(&desc, &mut resolve_root, &mut resolve_session).unwrap();
        let first = unsafe {
            std::ptr::read_unaligned(built.desc.pPipelineStateSubobjectStream.cast::<i32>())
        };
        assert_eq!(first, 29);
        let mut resolve_root = |_: *mut c_void| Ok(None);
        let mut resolve_session = |_: *mut c_void| Ok(None);
        let parsed =
            stream_from_windows(&built.desc, &mut resolve_root, &mut resolve_session).unwrap();
        assert_eq!(parsed, desc);
    }
}
