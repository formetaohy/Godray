use crate::d3d12_support::{
    barrier, compute_pipeline_desc, create_command_queue, create_device, create_factory,
    create_render_target_views, create_swapchain, read_debug_messages, serialize_root_signature,
    swapchain_targets, upload_buffer_unnamed,
};
use crate::shader;
use crate::support::{Window, pump_messages, running, wide};
use std::ffi::c_void;
use std::mem::ManuallyDrop;
use windows::Win32::Foundation::{CloseHandle, RECT};
use windows::Win32::Graphics::Direct3D::D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
use windows::core::{Interface, PCWSTR};

const WIDTH: u32 = 64;
const HEIGHT: u32 = 64;
const FRAMES: u32 = 2;

fn create_root_signature(device: &ID3D12Device) -> Result<ID3D12RootSignature, String> {
    let desc = D3D12_ROOT_SIGNATURE_DESC {
        NumParameters: 0,
        pParameters: std::ptr::null(),
        NumStaticSamplers: 0,
        pStaticSamplers: std::ptr::null(),
        Flags: D3D12_ROOT_SIGNATURE_FLAG_NONE,
    };
    serialize_root_signature(device, &desc)
}

fn graphics_desc(
    root: &ID3D12RootSignature,
    vs: &[u8],
    ps: &[u8],
) -> D3D12_GRAPHICS_PIPELINE_STATE_DESC {
    let mut blend = D3D12_BLEND_DESC::default();
    for target in &mut blend.RenderTarget {
        target.RenderTargetWriteMask = D3D12_COLOR_WRITE_ENABLE_ALL.0 as u8;
    }
    let mut formats = [DXGI_FORMAT_UNKNOWN; 8];
    formats[0] = DXGI_FORMAT_R8G8B8A8_UNORM;
    D3D12_GRAPHICS_PIPELINE_STATE_DESC {
        pRootSignature: ManuallyDrop::new(Some(root.clone())),
        VS: D3D12_SHADER_BYTECODE {
            pShaderBytecode: vs.as_ptr().cast(),
            BytecodeLength: vs.len(),
        },
        PS: D3D12_SHADER_BYTECODE {
            pShaderBytecode: ps.as_ptr().cast(),
            BytecodeLength: ps.len(),
        },
        DS: D3D12_SHADER_BYTECODE::default(),
        HS: D3D12_SHADER_BYTECODE::default(),
        GS: D3D12_SHADER_BYTECODE::default(),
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
        InputLayout: D3D12_INPUT_LAYOUT_DESC::default(),
        IBStripCutValue: D3D12_INDEX_BUFFER_STRIP_CUT_VALUE_DISABLED,
        PrimitiveTopologyType: D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE,
        NumRenderTargets: 1,
        RTVFormats: formats,
        DSVFormat: DXGI_FORMAT_UNKNOWN,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        NodeMask: 0,
        CachedPSO: D3D12_CACHED_PIPELINE_STATE::default(),
        Flags: D3D12_PIPELINE_STATE_FLAG_NONE,
    }
}

struct StreamWriter {
    bytes: Vec<u8>,
}

impl StreamWriter {
    fn new() -> Self {
        Self { bytes: Vec::new() }
    }

    fn write_at<T: Copy>(&mut self, offset: usize, value: &T) {
        let bytes = unsafe {
            std::slice::from_raw_parts((value as *const T).cast::<u8>(), std::mem::size_of::<T>())
        };
        if self.bytes.len() < offset + bytes.len() {
            self.bytes.resize(offset + bytes.len(), 0);
        }
        self.bytes[offset..offset + bytes.len()].copy_from_slice(bytes);
    }

    fn push<T: Copy>(&mut self, kind: D3D12_PIPELINE_STATE_SUBOBJECT_TYPE, value: &T) {
        let header = self.bytes.len();
        let alignment = std::mem::align_of::<T>().max(4);
        let value_offset = (header + 4).div_ceil(alignment) * alignment;
        if self.bytes.len() < value_offset {
            self.bytes.resize(value_offset, 0);
        }
        self.write_at(header, &kind.0);
        self.write_at(value_offset, value);
        while !self.bytes.len().is_multiple_of(8) {
            self.bytes.push(0);
        }
    }

    fn root_signature(&mut self, root: &ID3D12RootSignature) {
        self.push(
            D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_ROOT_SIGNATURE,
            &root.as_raw(),
        );
    }

    fn shader(&mut self, kind: D3D12_PIPELINE_STATE_SUBOBJECT_TYPE, bytecode: &[u8]) {
        self.push(
            kind,
            &D3D12_SHADER_BYTECODE {
                pShaderBytecode: bytecode.as_ptr().cast(),
                BytecodeLength: bytecode.len(),
            },
        );
    }
}

fn create_multimip_texture(device: &ID3D12Device) -> Result<ID3D12Resource, String> {
    let heap = D3D12_HEAP_PROPERTIES {
        Type: D3D12_HEAP_TYPE_DEFAULT,
        ..Default::default()
    };
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
        Alignment: 0,
        Width: 32,
        Height: 32,
        DepthOrArraySize: 1,
        MipLevels: 2,
        Format: DXGI_FORMAT_R8G8B8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Layout: D3D12_TEXTURE_LAYOUT_UNKNOWN,
        Flags: D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET,
    };
    let mut texture: Option<ID3D12Resource> = None;
    unsafe {
        device.CreateCommittedResource(
            &heap,
            D3D12_HEAP_FLAG_NONE,
            &desc,
            D3D12_RESOURCE_STATE_COMMON,
            None,
            &mut texture,
        )
    }
    .map_err(|error| format!("multimip texture: {error}"))?;
    texture.ok_or_else(|| "multimip texture missing".to_owned())
}

fn supports_enhanced_barriers(device: &ID3D12Device) -> bool {
    let mut options = D3D12_FEATURE_DATA_D3D12_OPTIONS12::default();
    unsafe {
        device.CheckFeatureSupport(
            D3D12_FEATURE_D3D12_OPTIONS12,
            (&mut options as *mut D3D12_FEATURE_DATA_D3D12_OPTIONS12).cast(),
            std::mem::size_of::<D3D12_FEATURE_DATA_D3D12_OPTIONS12>() as u32,
        )
    }
    .is_ok()
        && options.EnhancedBarriersSupported.as_bool()
}

fn enhanced_texture_barrier(
    list: &ID3D12GraphicsCommandList7,
    resource: &ID3D12Resource,
    layout_before: D3D12_BARRIER_LAYOUT,
    layout_after: D3D12_BARRIER_LAYOUT,
    sync_before: D3D12_BARRIER_SYNC,
    sync_after: D3D12_BARRIER_SYNC,
    access_before: D3D12_BARRIER_ACCESS,
    access_after: D3D12_BARRIER_ACCESS,
) {
    let barrier = D3D12_TEXTURE_BARRIER {
        SyncBefore: sync_before,
        SyncAfter: sync_after,
        AccessBefore: access_before,
        AccessAfter: access_after,
        LayoutBefore: layout_before,
        LayoutAfter: layout_after,
        pResource: ManuallyDrop::new(Some(resource.clone())),
        Subresources: D3D12_BARRIER_SUBRESOURCE_RANGE {
            IndexOrFirstMipLevel: 0,
            NumMipLevels: 0,
            FirstArraySlice: 0,
            NumArraySlices: 0,
            FirstPlane: 0,
            NumPlanes: 0,
        },
        Flags: D3D12_TEXTURE_BARRIER_FLAGS(0),
    };
    let group = D3D12_BARRIER_GROUP {
        Type: D3D12_BARRIER_TYPE_TEXTURE,
        NumBarriers: 1,
        Anonymous: D3D12_BARRIER_GROUP_0 {
            pTextureBarriers: std::ptr::from_ref(&barrier),
        },
    };
    unsafe { list.Barrier(&[group]) };
}

fn run() -> Result<(), String> {
    let window = Window::create()?;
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
    if !supports_enhanced_barriers(&device) {
        return Err("enhanced barriers unsupported".to_owned());
    }
    let queue = create_command_queue(&device)?;
    let swapchain3 = create_swapchain(&factory, &queue, &window, WIDTH, HEIGHT, FRAMES)?;
    let targets = swapchain_targets(&swapchain3, FRAMES)?;
    let (_rtv_heap, rtvs) = create_render_target_views(&device, &targets)?;
    let root = create_root_signature(&device)?;
    let vs = shader::bytecode("d3d12_geometry_vs_60")?;
    let ps = shader::bytecode("d3d12_geometry_ps_60")?;
    let cs = shader::bytecode("d3d12_geometry_cs_60")?;
    let graphics = graphics_desc(&root, &vs, &ps);
    let compute = compute_pipeline_desc(&root, &cs, D3D12_PIPELINE_STATE_FLAG_NONE);
    let graphics_pipeline: ID3D12PipelineState =
        unsafe { device.CreateGraphicsPipelineState(&graphics) }
            .map_err(|error| format!("graphics pipeline: {error}"))?;
    let compute_pipeline: ID3D12PipelineState =
        unsafe { device.CreateComputePipelineState(&compute) }
            .map_err(|error| format!("compute pipeline: {error}"))?;
    let mut stream = StreamWriter::new();
    stream.root_signature(&root);
    stream.shader(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_CS, &cs);
    let stream_desc = D3D12_PIPELINE_STATE_STREAM_DESC {
        SizeInBytes: stream.bytes.len(),
        pPipelineStateSubobjectStream: stream.bytes.as_ptr().cast::<c_void>() as *mut _,
    };
    let device2: ID3D12Device2 = device.cast().map_err(|error| format!("device2: {error}"))?;
    let stream_pipeline: ID3D12PipelineState = unsafe { device2.CreatePipelineState(&stream_desc) }
        .map_err(|error| format!("stream pipeline: {error}"))?;
    let device1: ID3D12Device1 = device.cast().map_err(|error| format!("device1: {error}"))?;
    let library: ID3D12PipelineLibrary1 = unsafe { device1.CreatePipelineLibrary(&[]) }
        .map_err(|error| format!("pipeline library: {error}"))?;
    let graphics_name = wide("compat-graphics");
    let compute_name = wide("compat-compute");
    let stream_name = wide("compat-stream");
    unsafe {
        library
            .StorePipeline(PCWSTR(graphics_name.as_ptr()), &graphics_pipeline)
            .map_err(|error| format!("store graphics: {error}"))?;
        library
            .StorePipeline(PCWSTR(compute_name.as_ptr()), &compute_pipeline)
            .map_err(|error| format!("store compute: {error}"))?;
        library
            .StorePipeline(PCWSTR(stream_name.as_ptr()), &stream_pipeline)
            .map_err(|error| format!("store stream: {error}"))?;
    }
    let loaded_graphics: ID3D12PipelineState =
        unsafe { library.LoadGraphicsPipeline(PCWSTR(graphics_name.as_ptr()), &graphics) }
            .map_err(|error| format!("load graphics pipeline: {error}"))?;
    let loaded_compute: ID3D12PipelineState =
        unsafe { library.LoadComputePipeline(PCWSTR(compute_name.as_ptr()), &compute) }
            .map_err(|error| format!("load compute pipeline: {error}"))?;
    let loaded_stream: ID3D12PipelineState =
        unsafe { library.LoadPipeline(PCWSTR(stream_name.as_ptr()), &stream_desc) }
            .map_err(|error| format!("load stream pipeline: {error}"))?;
    let index_bytes: Vec<u8> = [0u16, 1, 2]
        .iter()
        .flat_map(|value| value.to_le_bytes())
        .collect();
    let index_buffer = upload_buffer_unnamed(&device, &index_bytes)?;
    let index_view = D3D12_INDEX_BUFFER_VIEW {
        BufferLocation: unsafe { index_buffer.GetGPUVirtualAddress() },
        SizeInBytes: index_bytes.len() as u32,
        Format: DXGI_FORMAT_R16_UINT,
    };
    let texture = create_multimip_texture(&device)?;
    let allocators: Vec<ID3D12CommandAllocator> = (0..FRAMES)
        .map(|_| {
            unsafe { device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT) }
                .map_err(|error| format!("allocator: {error}"))
        })
        .collect::<Result<_, _>>()?;
    let list: ID3D12GraphicsCommandList = unsafe {
        device.CreateCommandList(
            0,
            D3D12_COMMAND_LIST_TYPE_DIRECT,
            &allocators[0],
            None::<&ID3D12PipelineState>,
        )
    }
    .map_err(|error| format!("command list: {error}"))?;
    let list7: ID3D12GraphicsCommandList7 = list
        .cast()
        .map_err(|error| format!("command list7: {error}"))?;
    unsafe { list.Close() }.map_err(|error| format!("close: {error}"))?;
    let fence: ID3D12Fence = unsafe { device.CreateFence(0, D3D12_FENCE_FLAG_NONE) }
        .map_err(|error| format!("fence: {error}"))?;
    let fence_event = unsafe { CreateEventW(None, false, false, None) }
        .map_err(|error| format!("event: {error}"))?;
    let mut fence_value = 0u64;
    let limit = crate::support::frame_limit();
    let mut frames = 0u32;
    let result = (|| -> Result<(), String> {
        while running() {
            pump_messages();
            let index = unsafe { swapchain3.GetCurrentBackBufferIndex() } as usize;
            let allocator = &allocators[index];
            let color = [0.25f32, 0.5, 0.75, 1.0];
            unsafe {
                allocator
                    .Reset()
                    .map_err(|error| format!("allocator reset: {error}"))?;
                list.Reset(allocator, None::<&ID3D12PipelineState>)
                    .map_err(|error| format!("list reset: {error}"))?;
                list.ResourceBarrier(&[barrier(
                    &targets[index],
                    D3D12_RESOURCE_STATE_PRESENT,
                    D3D12_RESOURCE_STATE_RENDER_TARGET,
                )]);
                let handle = rtvs[index];
                list.OMSetRenderTargets(1, Some(&handle), false, None);
                list.RSSetViewports(&[D3D12_VIEWPORT {
                    TopLeftX: 0.0,
                    TopLeftY: 0.0,
                    Width: WIDTH as f32,
                    Height: HEIGHT as f32,
                    MinDepth: 0.0,
                    MaxDepth: 1.0,
                }]);
                list.RSSetScissorRects(&[RECT {
                    left: 0,
                    top: 0,
                    right: WIDTH as i32,
                    bottom: HEIGHT as i32,
                }]);
                list.ClearRenderTargetView(handle, &color, None);
                enhanced_texture_barrier(
                    &list7,
                    &texture,
                    D3D12_BARRIER_LAYOUT_COMMON,
                    D3D12_BARRIER_LAYOUT_RENDER_TARGET,
                    D3D12_BARRIER_SYNC_ALL,
                    D3D12_BARRIER_SYNC_RENDER_TARGET,
                    D3D12_BARRIER_ACCESS_COMMON,
                    D3D12_BARRIER_ACCESS_RENDER_TARGET,
                );
                enhanced_texture_barrier(
                    &list7,
                    &texture,
                    D3D12_BARRIER_LAYOUT_RENDER_TARGET,
                    D3D12_BARRIER_LAYOUT_COMMON,
                    D3D12_BARRIER_SYNC_RENDER_TARGET,
                    D3D12_BARRIER_SYNC_ALL,
                    D3D12_BARRIER_ACCESS_RENDER_TARGET,
                    D3D12_BARRIER_ACCESS_COMMON,
                );
                list.SetGraphicsRootSignature(&root);
                list.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
                list.SetPipelineState(&loaded_graphics);
                list.IASetIndexBuffer(Some(&index_view));
                list.DrawIndexedInstanced(3, 1, 0, 0, 0);
                list.IASetIndexBuffer(None);
                list.DrawInstanced(3, 1, 0, 0);
                list.SetComputeRootSignature(&root);
                list.SetPipelineState(&loaded_compute);
                list.Dispatch(1, 1, 1);
                list.SetPipelineState(&loaded_stream);
                list.Dispatch(1, 1, 1);
                list.ResourceBarrier(&[barrier(
                    &targets[index],
                    D3D12_RESOURCE_STATE_RENDER_TARGET,
                    D3D12_RESOURCE_STATE_PRESENT,
                )]);
                if let Err(error) = list.Close() {
                    read_debug_messages(&device);
                    return Err(format!("list close: {error}"));
                }
            }
            let command_list: ID3D12CommandList =
                list.cast().map_err(|error| format!("list cast: {error}"))?;
            fence_value += 1;
            unsafe {
                queue.ExecuteCommandLists(&[Some(command_list)]);
                queue
                    .Signal(&fence, fence_value)
                    .map_err(|error| format!("signal: {error}"))?;
                if fence.GetCompletedValue() < fence_value {
                    fence
                        .SetEventOnCompletion(fence_value, fence_event)
                        .map_err(|error| format!("fence wait: {error}"))?;
                    WaitForSingleObject(fence_event, 20_000);
                }
                let present = swapchain3.Present(1, DXGI_PRESENT(0));
                if present.is_err() {
                    return Err(format!("present: {present:?}"));
                }
            }
            frames += 1;
            if limit.is_some_and(|limit| frames >= limit) {
                break;
            }
        }
        Ok(())
    })();
    unsafe {
        let _ = CloseHandle(fence_event);
    }
    result
}

pub(super) fn main() -> std::process::ExitCode {
    crate::support::run(run)
}
