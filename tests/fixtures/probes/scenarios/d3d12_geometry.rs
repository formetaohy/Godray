use crate::d3d12_support::{
    barrier, create_command_queue, create_compute_pipeline, create_device, create_factory,
    create_render_target_views, create_swapchain, read_debug_messages, serialize_root_signature,
    swapchain_targets, upload_buffer_unnamed, wait_gpu,
};
use crate::shader;
use crate::support::{Window, pump_messages, running, wide};
use std::mem::ManuallyDrop;
use windows::Win32::Foundation::{CloseHandle, RECT};
use windows::Win32::Graphics::Direct3D::{
    D3D_PRIMITIVE_TOPOLOGY, D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST,
    D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP,
};
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
use windows::core::{Interface, PCWSTR};

const WIDTH: u32 = 64;
const HEIGHT: u32 = 64;
const FRAMES: u32 = 2;

fn bytecode(bytes: &[u8]) -> D3D12_SHADER_BYTECODE {
    D3D12_SHADER_BYTECODE {
        pShaderBytecode: if bytes.is_empty() {
            std::ptr::null()
        } else {
            bytes.as_ptr().cast()
        },
        BytecodeLength: bytes.len(),
    }
}

struct Shaders {
    vs: Vec<u8>,
    ps: Vec<u8>,
    gs: Vec<u8>,
    hs: Vec<u8>,
    ds: Vec<u8>,
    cs: Vec<u8>,
    libraries: Vec<Vec<u8>>,
}

fn load_shaders(mode: &str) -> Result<Shaders, String> {
    if mode == "indirect_missing" {
        return Ok(Shaders {
            vs: shader::bytecode("d3d12_audit_vs")?,
            ps: shader::bytecode("d3d12_audit_ps")?,
            gs: Vec::new(),
            hs: Vec::new(),
            ds: Vec::new(),
            cs: Vec::new(),
            libraries: Vec::new(),
        });
    }
    let optional = |name: &str, required: bool| -> Result<Vec<u8>, String> {
        if !required {
            return Ok(Vec::new());
        }
        shader::bytecode(name)
    };
    if mode.starts_with("generic_") {
        let names: &[&str] = match mode {
            "generic_vertex" => &["d3d12_geometry_vs_68", "d3d12_geometry_ps_68"],
            "generic_audit" | "generic_audit_stride" => &["d3d12_audit_vs", "d3d12_audit_ps"],
            "generic_geometry" => &[
                "d3d12_geometry_vs_68",
                "d3d12_geometry_gs_68",
                "d3d12_geometry_ps_68",
            ],
            "generic_tess" | "generic_cage" => &[
                "d3d12_geometry_vs_68",
                "d3d12_geometry_hs_68",
                "d3d12_geometry_ds_68",
                "d3d12_geometry_ps_68",
            ],
            "generic_tess_geometry" => &[
                "d3d12_geometry_vs_68",
                "d3d12_geometry_hs_68",
                "d3d12_geometry_ds_68",
                "d3d12_geometry_gs_68",
                "d3d12_geometry_ps_68",
            ],
            other => return Err(format!("unknown generic probe mode {other}")),
        };
        let libraries = names
            .iter()
            .map(|name| shader::bytecode(name))
            .collect::<Result<Vec<_>, _>>()?;
        return Ok(Shaders {
            vs: Vec::new(),
            ps: Vec::new(),
            gs: Vec::new(),
            hs: Vec::new(),
            ds: Vec::new(),
            cs: Vec::new(),
            libraries,
        });
    }
    let geometry = mode == "geometry" || mode == "tess_geometry";
    let tessellation = mode == "tess" || mode == "tess_geometry";
    let compute = mode == "compute";
    Ok(Shaders {
        vs: optional("d3d12_geometry_vs_60", !compute)?,
        ps: optional("d3d12_geometry_ps_60", !compute)?,
        gs: optional("d3d12_geometry_gs_60", geometry)?,
        hs: optional("d3d12_geometry_hs_60", tessellation)?,
        ds: optional("d3d12_geometry_ds_60", tessellation)?,
        cs: optional("d3d12_geometry_cs_60", compute)?,
        libraries: Vec::new(),
    })
}

fn create_pipeline(
    device: &ID3D12Device,
    root: &ID3D12RootSignature,
    shaders: &Shaders,
    mode: &str,
) -> Result<ID3D12PipelineState, String> {
    if mode == "compute" {
        return create_compute_pipeline(device, root, &shaders.cs);
    }
    let mut blend = D3D12_BLEND_DESC {
        AlphaToCoverageEnable: windows::core::BOOL(0),
        IndependentBlendEnable: windows::core::BOOL(0),
        RenderTarget: [D3D12_RENDER_TARGET_BLEND_DESC {
            BlendEnable: windows::core::BOOL(0),
            LogicOpEnable: windows::core::BOOL(0),
            SrcBlend: D3D12_BLEND_ONE,
            DestBlend: D3D12_BLEND_ZERO,
            BlendOp: D3D12_BLEND_OP_ADD,
            SrcBlendAlpha: D3D12_BLEND_ONE,
            DestBlendAlpha: D3D12_BLEND_ZERO,
            BlendOpAlpha: D3D12_BLEND_OP_ADD,
            LogicOp: D3D12_LOGIC_OP_NOOP,
            RenderTargetWriteMask: D3D12_COLOR_WRITE_ENABLE_ALL.0 as u8,
        }; 8],
    };
    for target in &mut blend.RenderTarget {
        target.RenderTargetWriteMask = D3D12_COLOR_WRITE_ENABLE_ALL.0 as u8;
    }
    let tessellation = mode == "tess" || mode == "tess_geometry";
    let mut rtv = [DXGI_FORMAT_UNKNOWN; 8];
    rtv[0] = DXGI_FORMAT_R8G8B8A8_UNORM;
    let position_semantic = std::ffi::CString::new("POSITION").unwrap();
    let uv_semantic = std::ffi::CString::new("TEXCOORD").unwrap();
    let input_elements = [
        D3D12_INPUT_ELEMENT_DESC {
            SemanticName: windows::core::PCSTR(position_semantic.as_ptr().cast()),
            SemanticIndex: 0,
            Format: DXGI_FORMAT_R32G32B32_FLOAT,
            InputSlot: 0,
            AlignedByteOffset: 0,
            InputSlotClass: D3D12_INPUT_CLASSIFICATION_PER_VERTEX_DATA,
            InstanceDataStepRate: 0,
        },
        D3D12_INPUT_ELEMENT_DESC {
            SemanticName: windows::core::PCSTR(uv_semantic.as_ptr().cast()),
            SemanticIndex: 0,
            Format: DXGI_FORMAT_R32G32_FLOAT,
            InputSlot: 0,
            AlignedByteOffset: 12,
            InputSlotClass: D3D12_INPUT_CLASSIFICATION_PER_VERTEX_DATA,
            InstanceDataStepRate: 0,
        },
    ];
    let desc = D3D12_GRAPHICS_PIPELINE_STATE_DESC {
        pRootSignature: ManuallyDrop::new(Some(root.clone())),
        VS: bytecode(&shaders.vs),
        PS: bytecode(&shaders.ps),
        DS: bytecode(&shaders.ds),
        HS: bytecode(&shaders.hs),
        GS: bytecode(&shaders.gs),
        StreamOutput: D3D12_STREAM_OUTPUT_DESC::default(),
        BlendState: blend,
        SampleMask: u32::MAX,
        RasterizerState: D3D12_RASTERIZER_DESC {
            FillMode: D3D12_FILL_MODE_SOLID,
            CullMode: D3D12_CULL_MODE_NONE,
            FrontCounterClockwise: windows::core::BOOL(0),
            DepthBias: 0,
            DepthBiasClamp: 0.0,
            SlopeScaledDepthBias: 0.0,
            DepthClipEnable: windows::core::BOOL(1),
            MultisampleEnable: windows::core::BOOL(0),
            AntialiasedLineEnable: windows::core::BOOL(0),
            ForcedSampleCount: 0,
            ConservativeRaster: D3D12_CONSERVATIVE_RASTERIZATION_MODE_OFF,
        },
        DepthStencilState: D3D12_DEPTH_STENCIL_DESC {
            DepthEnable: windows::core::BOOL(0),
            DepthWriteMask: D3D12_DEPTH_WRITE_MASK_ZERO,
            DepthFunc: D3D12_COMPARISON_FUNC_ALWAYS,
            StencilEnable: windows::core::BOOL(0),
            StencilReadMask: 0xff,
            StencilWriteMask: 0xff,
            FrontFace: D3D12_DEPTH_STENCILOP_DESC::default(),
            BackFace: D3D12_DEPTH_STENCILOP_DESC::default(),
        },
        InputLayout: if mode == "indirect_missing" {
            D3D12_INPUT_LAYOUT_DESC {
                pInputElementDescs: input_elements.as_ptr(),
                NumElements: input_elements.len() as u32,
            }
        } else {
            D3D12_INPUT_LAYOUT_DESC {
                pInputElementDescs: std::ptr::null(),
                NumElements: 0,
            }
        },
        IBStripCutValue: if mode == "strip" {
            D3D12_INDEX_BUFFER_STRIP_CUT_VALUE_0xFFFF
        } else {
            D3D12_INDEX_BUFFER_STRIP_CUT_VALUE_DISABLED
        },
        PrimitiveTopologyType: if tessellation {
            D3D12_PRIMITIVE_TOPOLOGY_TYPE_PATCH
        } else {
            D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE
        },
        NumRenderTargets: 1,
        RTVFormats: rtv,
        DSVFormat: DXGI_FORMAT_UNKNOWN,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        NodeMask: 0,
        CachedPSO: D3D12_CACHED_PIPELINE_STATE::default(),
        Flags: D3D12_PIPELINE_STATE_FLAG_NONE,
    };
    unsafe { device.CreateGraphicsPipelineState(&desc) }
        .map_err(|error| format!("pipeline: {error}"))
}

fn create_generic_program(
    device: &ID3D12Device,
    root: &ID3D12RootSignature,
    libraries: &[Vec<u8>],
    mode: &str,
) -> Result<(ID3D12StateObject, D3D12_PROGRAM_IDENTIFIER), String> {
    let device5: ID3D12Device5 = device
        .cast()
        .map_err(|error| format!("device5 (generic program) unsupported: {error}"))?;
    let tessellation = matches!(
        mode,
        "generic_tess" | "generic_cage" | "generic_tess_geometry"
    );
    let export_names: Vec<&str> = match mode {
        "generic_vertex" | "generic_audit" | "generic_audit_stride" => {
            vec!["vs_main", "ps_main"]
        }
        "generic_geometry" => vec!["vs_main", "gs_main", "ps_main"],
        "generic_tess" | "generic_cage" => vec!["vs_main", "hs_main", "ds_main", "ps_main"],
        "generic_tess_geometry" => vec!["vs_main", "hs_main", "ds_main", "gs_main", "ps_main"],
        other => return Err(format!("unknown generic probe mode {other}")),
    };
    let program_name = wide("GeometryProgram");
    let export_names: Vec<Vec<u16>> = export_names.into_iter().map(wide).collect();
    let export_ptrs: Vec<PCWSTR> = export_names
        .iter()
        .map(|name| PCWSTR(name.as_ptr()))
        .collect();
    let global_root = D3D12_GLOBAL_ROOT_SIGNATURE {
        pGlobalRootSignature: ManuallyDrop::new(Some(root.clone())),
    };
    let library_descs: Vec<D3D12_DXIL_LIBRARY_DESC> = libraries
        .iter()
        .map(|library| D3D12_DXIL_LIBRARY_DESC {
            DXILLibrary: D3D12_SHADER_BYTECODE {
                pShaderBytecode: library.as_ptr().cast(),
                BytecodeLength: library.len(),
            },
            NumExports: 0,
            pExports: std::ptr::null(),
        })
        .collect();
    let mut formats = [DXGI_FORMAT_UNKNOWN; 8];
    formats[0] = DXGI_FORMAT_R8G8B8A8_UNORM;
    let render_targets = D3D12_RT_FORMAT_ARRAY {
        RTFormats: formats,
        NumRenderTargets: 1,
    };
    let primitive_topology = if tessellation {
        D3D12_PRIMITIVE_TOPOLOGY_TYPE_PATCH
    } else {
        D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE
    };
    let rasterizer = D3D12_RASTERIZER_DESC {
        FillMode: D3D12_FILL_MODE_SOLID,
        CullMode: D3D12_CULL_MODE_NONE,
        FrontCounterClockwise: windows::core::BOOL(0),
        DepthBias: 0,
        DepthBiasClamp: 0.0,
        SlopeScaledDepthBias: 0.0,
        DepthClipEnable: windows::core::BOOL(1),
        MultisampleEnable: windows::core::BOOL(0),
        AntialiasedLineEnable: windows::core::BOOL(0),
        ForcedSampleCount: 0,
        ConservativeRaster: D3D12_CONSERVATIVE_RASTERIZATION_MODE_OFF,
    };
    let mut blend = D3D12_BLEND_DESC::default();
    for target in &mut blend.RenderTarget {
        target.RenderTargetWriteMask = D3D12_COLOR_WRITE_ENABLE_ALL.0 as u8;
    }
    let depth_stencil = D3D12_DEPTH_STENCIL_DESC {
        DepthEnable: windows::core::BOOL(0),
        DepthWriteMask: D3D12_DEPTH_WRITE_MASK_ZERO,
        DepthFunc: D3D12_COMPARISON_FUNC_ALWAYS,
        StencilEnable: windows::core::BOOL(0),
        StencilReadMask: 0xff,
        StencilWriteMask: 0xff,
        FrontFace: D3D12_DEPTH_STENCILOP_DESC::default(),
        BackFace: D3D12_DEPTH_STENCILOP_DESC::default(),
    };
    let depth_format = DXGI_FORMAT_D32_FLOAT;
    let sample_desc = DXGI_SAMPLE_DESC {
        Count: 1,
        Quality: 0,
    };
    let mut subobjects = Vec::with_capacity(2 + library_descs.len() + 7 + 1);
    subobjects.push(D3D12_STATE_SUBOBJECT {
        Type: D3D12_STATE_SUBOBJECT_TYPE_GLOBAL_ROOT_SIGNATURE,
        pDesc: std::ptr::from_ref(&global_root).cast(),
    });
    for library in &library_descs {
        subobjects.push(D3D12_STATE_SUBOBJECT {
            Type: D3D12_STATE_SUBOBJECT_TYPE_DXIL_LIBRARY,
            pDesc: std::ptr::from_ref(library).cast(),
        });
    }
    let render_targets_index = subobjects.len();
    subobjects.push(D3D12_STATE_SUBOBJECT {
        Type: D3D12_STATE_SUBOBJECT_TYPE_RENDER_TARGET_FORMATS,
        pDesc: std::ptr::from_ref(&render_targets).cast(),
    });
    let graphics_start = subobjects.len();
    subobjects.push(D3D12_STATE_SUBOBJECT {
        Type: D3D12_STATE_SUBOBJECT_TYPE_PRIMITIVE_TOPOLOGY,
        pDesc: std::ptr::from_ref(&primitive_topology).cast(),
    });
    subobjects.push(D3D12_STATE_SUBOBJECT {
        Type: D3D12_STATE_SUBOBJECT_TYPE_RASTERIZER,
        pDesc: std::ptr::from_ref(&rasterizer).cast(),
    });
    subobjects.push(D3D12_STATE_SUBOBJECT {
        Type: D3D12_STATE_SUBOBJECT_TYPE_BLEND,
        pDesc: std::ptr::from_ref(&blend).cast(),
    });
    subobjects.push(D3D12_STATE_SUBOBJECT {
        Type: D3D12_STATE_SUBOBJECT_TYPE_DEPTH_STENCIL,
        pDesc: std::ptr::from_ref(&depth_stencil).cast(),
    });
    subobjects.push(D3D12_STATE_SUBOBJECT {
        Type: D3D12_STATE_SUBOBJECT_TYPE_DEPTH_STENCIL_FORMAT,
        pDesc: std::ptr::from_ref(&depth_format).cast(),
    });
    subobjects.push(D3D12_STATE_SUBOBJECT {
        Type: D3D12_STATE_SUBOBJECT_TYPE_SAMPLE_DESC,
        pDesc: std::ptr::from_ref(&sample_desc).cast(),
    });
    let position_semantic = std::ffi::CString::new("POSITION").unwrap();
    let uv_semantic = std::ffi::CString::new("TEXCOORD").unwrap();
    let input_elements = [
        D3D12_INPUT_ELEMENT_DESC {
            SemanticName: windows::core::PCSTR(position_semantic.as_ptr().cast()),
            SemanticIndex: 0,
            Format: DXGI_FORMAT_R32G32B32_FLOAT,
            InputSlot: 0,
            AlignedByteOffset: 0,
            InputSlotClass: D3D12_INPUT_CLASSIFICATION_PER_VERTEX_DATA,
            InstanceDataStepRate: 0,
        },
        D3D12_INPUT_ELEMENT_DESC {
            SemanticName: windows::core::PCSTR(uv_semantic.as_ptr().cast()),
            SemanticIndex: 0,
            Format: DXGI_FORMAT_R32G32_FLOAT,
            InputSlot: 0,
            AlignedByteOffset: 12,
            InputSlotClass: D3D12_INPUT_CLASSIFICATION_PER_VERTEX_DATA,
            InstanceDataStepRate: 0,
        },
    ];
    if mode.starts_with("generic_audit") {
        let input_layout = D3D12_INPUT_LAYOUT_DESC {
            pInputElementDescs: input_elements.as_ptr(),
            NumElements: 2,
        };
        subobjects.push(D3D12_STATE_SUBOBJECT {
            Type: D3D12_STATE_SUBOBJECT_TYPE_INPUT_LAYOUT,
            pDesc: std::ptr::from_ref(&input_layout).cast(),
        });
    }
    let mut program_subobject_ptrs: Vec<*const D3D12_STATE_SUBOBJECT> =
        Vec::with_capacity(graphics_start - render_targets_index);
    program_subobject_ptrs.push(unsafe { subobjects.as_ptr().add(render_targets_index) });
    for index in graphics_start..subobjects.len() {
        program_subobject_ptrs.push(unsafe { subobjects.as_ptr().add(index) });
    }
    let program = D3D12_GENERIC_PROGRAM_DESC {
        ProgramName: PCWSTR(program_name.as_ptr()),
        NumExports: export_ptrs.len() as u32,
        pExports: export_ptrs.as_ptr(),
        NumSubobjects: program_subobject_ptrs.len() as u32,
        ppSubobjects: program_subobject_ptrs.as_ptr(),
    };
    subobjects.push(D3D12_STATE_SUBOBJECT {
        Type: D3D12_STATE_SUBOBJECT_TYPE_GENERIC_PROGRAM,
        pDesc: std::ptr::from_ref(&program).cast(),
    });
    let desc = D3D12_STATE_OBJECT_DESC {
        Type: D3D12_STATE_OBJECT_TYPE_EXECUTABLE,
        NumSubobjects: subobjects.len() as u32,
        pSubobjects: subobjects.as_ptr(),
    };
    let state_object: ID3D12StateObject = match unsafe { device5.CreateStateObject(&desc) } {
        Ok(object) => object,
        Err(error) => {
            read_debug_messages(device);
            return Err(format!("generic program state object failed: {error}"));
        }
    };
    let properties: ID3D12StateObjectProperties1 = state_object
        .cast()
        .map_err(|error| format!("generic program properties: {error}"))?;
    let identifier = unsafe { properties.GetProgramIdentifier(PCWSTR(program_name.as_ptr())) };
    if identifier.OpaqueData.iter().all(|word| *word == 0) {
        return Err("generic program unsupported: program identifier is empty".to_owned());
    }
    Ok((state_object, identifier))
}

fn run(mode: &str) -> Result<(), String> {
    let trace_env = std::env::var_os("GODRAY_PROBE_TRACE").is_some();
    if trace_env {
        eprintln!("start");
    }
    let instances = std::env::var("GODRAY_PROBE_INSTANCES")
        .ok()
        .and_then(|value| value.parse::<u32>().ok())
        .unwrap_or(3);
    let window = Window::create()?;
    let shaders = load_shaders(mode)?;
    if std::env::var_os("GODRAY_PROBE_DEBUG_LAYER").is_some() {
        let mut debug: Option<ID3D12Debug1> = None;
        if unsafe { D3D12GetDebugInterface(&mut debug) }.is_ok()
            && let Some(debug) = debug
        {
            unsafe { debug.EnableDebugLayer() };
        }
    }
    let factory = create_factory()?;
    let device = create_device()?;
    if trace_env {
        eprintln!("device");
    }
    let queue = create_command_queue(&device)?;
    let swapchain3 = create_swapchain(&factory, &queue, &window, WIDTH, HEIGHT, FRAMES)?;
    let targets = swapchain_targets(&swapchain3, FRAMES)?;
    let (_rtv_heap, rtvs) = create_render_target_views(&device, &targets)?;
    let root_desc = D3D12_ROOT_SIGNATURE_DESC {
        NumParameters: 0,
        pParameters: std::ptr::null(),
        NumStaticSamplers: 0,
        pStaticSamplers: std::ptr::null(),
        Flags: if mode == "indirect_missing" || mode.starts_with("generic_audit") {
            D3D12_ROOT_SIGNATURE_FLAG_ALLOW_INPUT_ASSEMBLER_INPUT_LAYOUT
        } else {
            D3D12_ROOT_SIGNATURE_FLAG_NONE
        },
    };
    let root = serialize_root_signature(&device, &root_desc)?;
    if trace_env {
        eprintln!("root signature");
    }
    let trace = std::env::var_os("GODRAY_PROBE_TRACE").is_some();
    let generic_mode = mode.starts_with("generic_");
    let pipeline = if generic_mode {
        None
    } else {
        Some(match create_pipeline(&device, &root, &shaders, mode) {
            Ok(pipeline) => pipeline,
            Err(message) => {
                read_debug_messages(&device);
                return Err(message);
            }
        })
    };
    let generic_program = if generic_mode {
        Some(create_generic_program(
            &device,
            &root,
            &shaders.libraries,
            mode,
        )?)
    } else {
        None
    };
    let index_buffer = if mode == "strip" || mode == "indirect" || mode == "indirect_missing" {
        let indices: Vec<u16> = match mode {
            "strip" => vec![0, 1, 2, 3, 0xffff, 2, 3, 4, 5, 6, 0xffff, 1, 3, 5, 2, 4],
            _ => vec![0, 1, 2, 2, 3, 4, 1, 2, 3, 3, 4, 5, 0, 2, 4, 1, 3, 5],
        };
        let bytes: Vec<u8> = indices
            .iter()
            .flat_map(|value| value.to_le_bytes())
            .collect();
        Some(upload_buffer_unnamed(&device, &bytes)?)
    } else {
        None
    };
    let indirect = if mode == "indirect" || mode == "indirect_missing" {
        let words: [u32; 5] = [9, instances, 3, 1, 1];
        let bytes: Vec<u8> = words.iter().flat_map(|value| value.to_le_bytes()).collect();
        let arguments = upload_buffer_unnamed(&device, &bytes)?;
        let argument = D3D12_INDIRECT_ARGUMENT_DESC {
            Type: D3D12_INDIRECT_ARGUMENT_TYPE_DRAW_INDEXED,
            ..Default::default()
        };
        let arguments_desc = [argument];
        let signature_desc = D3D12_COMMAND_SIGNATURE_DESC {
            ByteStride: 20,
            NumArgumentDescs: 1,
            pArgumentDescs: arguments_desc.as_ptr(),
            NodeMask: 0,
        };
        let mut signature_out: Option<ID3D12CommandSignature> = None;
        unsafe {
            device.CreateCommandSignature(
                &signature_desc,
                None::<&ID3D12RootSignature>,
                &mut signature_out,
            )
        }
        .map_err(|error| format!("command signature: {error}"))?;
        let signature = signature_out.ok_or_else(|| "command signature missing".to_owned())?;
        Some((arguments, signature))
    } else {
        None
    };
    let vertex_buffer = if mode == "generic_audit_stride" {
        Some(upload_buffer_unnamed(&device, &[0u8; 64])?)
    } else {
        None
    };
    let allocators: Vec<ID3D12CommandAllocator> = (0..FRAMES)
        .map(|_| {
            unsafe { device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT) }
                .map_err(|error| format!("allocator: {error}"))
        })
        .collect::<Result<_, String>>()?;
    if trace {
        eprintln!("allocators done");
    }
    let list: ID3D12GraphicsCommandList = unsafe {
        device.CreateCommandList(
            0,
            D3D12_COMMAND_LIST_TYPE_DIRECT,
            &allocators[0],
            pipeline.as_ref(),
        )
    }
    .map_err(|error| format!("command list: {error}"))?;
    let list10: Option<ID3D12GraphicsCommandList10> = if generic_program.is_some() {
        Some(
            list.cast()
                .map_err(|error| format!("command list10: {error}"))?,
        )
    } else {
        None
    };
    if trace {
        eprintln!("list done");
    }
    unsafe { list.Close() }.map_err(|error| format!("close: {error}"))?;
    let bundle = if mode == "bundle" {
        let bundle_allocator: ID3D12CommandAllocator =
            unsafe { device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_BUNDLE) }
                .map_err(|error| format!("bundle allocator: {error}"))?;
        let bundle: ID3D12GraphicsCommandList = unsafe {
            device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_BUNDLE, &bundle_allocator, None)
        }
        .map_err(|error| format!("bundle list: {error}"))?;
        let pipeline = pipeline.as_ref().expect("graphics pipeline");
        unsafe {
            bundle.SetPipelineState(pipeline);
            bundle.SetGraphicsRootSignature(&root);
            bundle.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            bundle.DrawInstanced(6, instances, 2, 1);
        }
        unsafe { bundle.Close() }.map_err(|error| format!("bundle close: {error}"))?;
        Some((bundle, bundle_allocator))
    } else {
        None
    };
    let fence: ID3D12Fence = unsafe { device.CreateFence(0, D3D12_FENCE_FLAG_NONE) }
        .map_err(|error| format!("fence: {error}"))?;
    let fence_event = unsafe { CreateEventW(None, false, false, None) }
        .map_err(|error| format!("fence event: {error}"))?;
    let mut fence_value = 0u64;
    if trace {
        eprintln!("setup complete");
    }
    let limit = crate::support::frame_limit();
    let mut frames = 0u32;
    while running() {
        if trace {
            eprintln!("loop frame {frames}");
        }
        pump_messages();
        let index = unsafe { swapchain3.GetCurrentBackBufferIndex() };
        let allocator = &allocators[index as usize];
        unsafe {
            allocator
                .Reset()
                .map_err(|error| format!("allocator reset: {error}"))?;
            if trace {
                eprintln!("allocator reset");
            }
            list.Reset(allocator, pipeline.as_ref())
                .map_err(|error| format!("list reset: {error}"))?;
            if trace {
                eprintln!("list reset");
            }
        }
        let to_render = barrier(
            &targets[index as usize],
            D3D12_RESOURCE_STATE_PRESENT,
            D3D12_RESOURCE_STATE_RENDER_TARGET,
        );
        unsafe {
            list.ResourceBarrier(&[to_render]);
            let handle = rtvs[index as usize];
            list.OMSetRenderTargets(1, Some(&handle), false, None);
            let viewport = D3D12_VIEWPORT {
                TopLeftX: 0.0,
                TopLeftY: 0.0,
                Width: WIDTH as f32,
                Height: HEIGHT as f32,
                MinDepth: 0.0,
                MaxDepth: 1.0,
            };
            list.RSSetViewports(&[viewport]);
            let scissor = RECT {
                left: 0,
                top: 0,
                right: WIDTH as i32,
                bottom: HEIGHT as i32,
            };
            list.RSSetScissorRects(&[scissor]);
            if let Some((_state_object, identifier)) = &generic_program {
                let list10 = list10.as_ref().expect("generic command list10");
                list.SetGraphicsRootSignature(&root);
                let program = D3D12_SET_PROGRAM_DESC {
                    Type: D3D12_PROGRAM_TYPE_GENERIC_PIPELINE,
                    Anonymous: D3D12_SET_PROGRAM_DESC_0 {
                        GenericPipeline: D3D12_SET_GENERIC_PIPELINE_DESC {
                            ProgramIdentifier: *identifier,
                        },
                    },
                };
                list10.SetProgram(&program);
                if trace {
                    eprintln!("drawing generic");
                }
                match mode {
                    "generic_vertex" => {
                        list.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
                        list.DrawInstanced(6, instances, 2, 1);
                    }
                    "generic_audit" => {
                        list.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
                        list.DrawInstanced(3, 1, 0, 0);
                    }
                    "generic_audit_stride" => {
                        list.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
                        let buffer = vertex_buffer.as_ref().expect("audit vertex buffer");
                        let view = D3D12_VERTEX_BUFFER_VIEW {
                            BufferLocation: buffer.GetGPUVirtualAddress(),
                            SizeInBytes: 64,
                            StrideInBytes: if mode == "generic_audit_stride" {
                                8
                            } else {
                                20
                            },
                        };
                        list.IASetVertexBuffers(0, Some(std::slice::from_ref(&view)));
                        list.DrawInstanced(3, 1, 0, 0);
                    }
                    "generic_geometry" => {
                        list.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
                        list.DrawInstanced(6, instances, 1, 0);
                    }
                    "generic_tess" | "generic_cage" | "generic_tess_geometry" => {
                        list.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY(36));
                        list.DrawInstanced(16, instances, 0, 0);
                    }
                    other => return Err(format!("unknown probe mode {other}")),
                }
            } else if mode == "bundle" {
                let (bundle, _allocator) = bundle.as_ref().expect("bundle list");
                list.ExecuteBundle(bundle);
            } else if mode == "compute" {
                let pipeline = pipeline.as_ref().expect("compute pipeline");
                list.SetPipelineState(pipeline);
                list.SetComputeRootSignature(&root);
                list.Dispatch(2, 1, 1);
            } else {
                let pipeline = pipeline.as_ref().expect("graphics pipeline");
                list.SetPipelineState(pipeline);
                list.SetGraphicsRootSignature(&root);
                if trace {
                    eprintln!("drawing");
                }
                match mode {
                    "vertex" => {
                        list.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
                        list.DrawInstanced(6, instances, 2, 1);
                    }
                    "strip" => {
                        list.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);
                        let buffer = index_buffer.as_ref().expect("index buffer");
                        let view = D3D12_INDEX_BUFFER_VIEW {
                            BufferLocation: buffer.GetGPUVirtualAddress(),
                            SizeInBytes: 32,
                            Format: DXGI_FORMAT_R16_UINT,
                        };
                        list.IASetIndexBuffer(Some(&view));
                        list.DrawIndexedInstanced(15, instances, 1, 1, 0);
                    }
                    "indirect" | "indirect_missing" => {
                        list.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
                        let buffer = index_buffer.as_ref().expect("index buffer");
                        let view = D3D12_INDEX_BUFFER_VIEW {
                            BufferLocation: buffer.GetGPUVirtualAddress(),
                            SizeInBytes: 36,
                            Format: DXGI_FORMAT_R16_UINT,
                        };
                        list.IASetIndexBuffer(Some(&view));
                        let (arguments, signature) = indirect.as_ref().expect("indirect arguments");
                        list.ExecuteIndirect(signature, 1, arguments, 0, None, 0);
                    }
                    "geometry" => {
                        list.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
                        list.DrawInstanced(6, instances, 1, 0);
                    }
                    "tess" | "tess_geometry" => {
                        list.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY(36));
                        list.DrawInstanced(16, instances, 0, 0);
                    }
                    other => return Err(format!("unknown probe mode {other}")),
                }
            }
        }
        let to_present = barrier(
            &targets[index as usize],
            D3D12_RESOURCE_STATE_RENDER_TARGET,
            D3D12_RESOURCE_STATE_PRESENT,
        );
        if trace {
            eprintln!("closing");
        }
        unsafe {
            list.ResourceBarrier(&[to_present]);
            if let Err(error) = list.Close() {
                read_debug_messages(&device);
                return Err(format!("close: {error}"));
            }
            if trace {
                eprintln!("closed");
            }
            let command_list: ID3D12CommandList =
                list.cast().map_err(|error| format!("cast: {error}"))?;
            queue.ExecuteCommandLists(&[Some(command_list)]);
        }
        fence_value += 1;
        unsafe {
            queue
                .Signal(&fence, fence_value)
                .map_err(|error| format!("signal: {error}"))?;
            if fence.GetCompletedValue() < fence_value {
                fence
                    .SetEventOnCompletion(fence_value, fence_event)
                    .map_err(|error| format!("fence wait: {error}"))?;
                WaitForSingleObject(fence_event, 10_000);
            }
            if trace {
                eprintln!("presenting");
            }
            let result = swapchain3.Present(1, DXGI_PRESENT(0));
            if result.is_err() {
                return Err(format!("present: {result:?}"));
            }
            if trace {
                eprintln!("presented");
            }
        }
        frames += 1;
        if limit.is_some_and(|limit| frames >= limit) {
            break;
        }
    }
    wait_gpu(&device, &queue);
    unsafe {
        let _ = CloseHandle(fence_event);
    }
    Ok(())
}

pub(super) fn main() -> std::process::ExitCode {
    let mode = std::env::var("GODRAY_PROBE_MODE").unwrap_or_else(|_| "vertex".to_owned());
    crate::support::run(|| run(&mode))
}
