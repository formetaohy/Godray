use std::ffi::{CStr, CString, c_void};

use lampas_core::ObjectId;
use lampas_model::direct3d as md;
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
        let shaders = [vs.clone(), ps.clone(), ds.clone(), hs.clone(), gs.clone()];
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
            _cs: cs.clone(),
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
